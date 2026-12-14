//! Settings (⌘,), after Cra's settings window: General (search engine, archiving), Links (Peek and
//! Little Windows), Passwords (what is saved, to remove) and Import (Arc's spaces, pinned tabs,
//! folders and favorites, Today, archive and passwords).

use std::cell::{Cell, RefCell};

use ebrowser_core::import::{self, ImportChoice};
use ebrowser_core::chromium_history::{self, ChromiumPage};
use ebrowser_core::cookies::{self, PlainCookie};
use ebrowser_core::default_browser;
use ebrowser_core::passwords;
use ebrowser_core::search_engines;
use ebrowser_core::settings::{AutoArchiveThreshold, TabSleepThreshold};
use ebrowser_core::typed::SearchEngine;
use ebrowser_core::{Id, Timestamp};
use objc2::rc::Retained;
use objc2::sel;
use objc2::{DefinedClass, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSFont, NSPopUpButton, NSScrollView,
    NSTabView, NSTabViewItem, NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::NSString;

use crate::ui::{FlippedView, label, rect};
use crate::{AppDelegate, data_folder, home_directory};

pub(crate) const WIDTH: f64 = 620.0;
pub(crate) const HEIGHT: f64 = 720.0;
pub(crate) const LEFT: f64 = 32.0;

pub const ENGINES: [SearchEngine; 5] = [SearchEngine::Google, SearchEngine::Duckduckgo, SearchEngine::Bing, SearchEngine::Kagi, SearchEngine::Startpage];
pub(crate) const ARCHIVE_LABELS: [&str; 6] = ["12 hours", "24 hours", "7 days", "30 days", "90 days", "180 days"];
const SLEEP_LABELS: [&str; 6] = ["15 minutes", "30 minutes", "1 hour", "2 hours", "4 hours", "8 hours"];

/// The switches, by tag.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    AutoArchive = 1,
    PeekPinned = 2,
    PeekShift = 3,
    LittleOptionCommand = 4,
    AutoHideToolbar = 5,
    AutoHidePeekBar = 6,
    AutoHideLittleStrip = 7,
    MoreFolderIcons = 8,
    ShowLoadedTabsInClosedFolders = 9,
    TabSleep = 10,
    TabSleepOnPressure = 11,
    FadePinned = 12,
    FadeToday = 13,
    TidyTabs = 14,
    SearchSuggestions = 15,
    BackgroundTabsBelow = 16,
}

impl Switch {
    const ALL: [Switch; 16] = [
        Switch::AutoArchive,
        Switch::PeekPinned,
        Switch::PeekShift,
        Switch::LittleOptionCommand,
        Switch::AutoHideToolbar,
        Switch::AutoHidePeekBar,
        Switch::AutoHideLittleStrip,
        Switch::MoreFolderIcons,
        Switch::ShowLoadedTabsInClosedFolders,
        Switch::TabSleep,
        Switch::TabSleepOnPressure,
        Switch::FadePinned,
        Switch::FadeToday,
        Switch::SearchSuggestions,
        Switch::TidyTabs,
        Switch::BackgroundTabsBelow,
    ];
    fn from_tag(tag: isize) -> Option<Switch> {
        Switch::ALL.into_iter().find(|s| *s as isize == tag)
    }
}

/// What Import brings, by tag.
const IMPORT_SPACES: isize = 10;
const IMPORT_TODAY: isize = 11;
const IMPORT_ARCHIVE: isize = 12;
const IMPORT_PASSWORDS: isize = 13;
const IMPORT_COOKIES: isize = 14;
const IMPORT_HISTORY: isize = 15;
const IMPORT_ENGINES: isize = 16;
/// How Remove on a "Never saved" row is marked: this, then the site.
const NEVER_MARK: &str = "never:";

pub struct SettingsViews {
    pub window: Retained<NSWindow>,
    /// Settings ▸ Profiles, drawn again after each change.
    pub profiles: Retained<FlippedView>,
    logins: Retained<FlippedView>,
    logins_scroll: Retained<NSScrollView>,
    logins_count: Retained<NSTextField>,
    import_status: Retained<NSTextField>,
    import_result: Retained<NSTextField>,
    import_button: Retained<NSButton>,
    today_box: Retained<NSButton>,
    default_note: Retained<NSTextField>,
    default_button: Retained<NSButton>,
    pub keep_active_detail: Retained<NSTextField>,
    /// Settings ▸ Search's list of keywords.
    pub keywords: Retained<FlippedView>,
    pub keywords_scroll: Retained<NSScrollView>,
    /// Settings ▸ Links ▸ "Links from Other Apps".
    from_apps: Retained<NSPopUpButton>,
}

#[derive(Default)]
pub struct SettingsIvars {
    pub views: RefCell<Option<SettingsViews>>,
    /// "Always keep these sites active", while its sheet is open.
    pub sites: RefCell<Option<crate::keep_active::SitesSheet>>,
    /// Air Traffic Control, while its sheet is open.
    pub routes: RefCell<Option<crate::air_traffic::RoutesSheet>>,
    /// Import's checkboxes: spaces, Today, archive, passwords, cookies, history, search engines.
    choices: Cell<[bool; 7]>,
    /// What the last look at Arc's files found; None before the first.
    scan: RefCell<Option<ArcScan>>,
    /// An import is running on its own thread.
    importing: Cell<bool>,
    /// Show and Copy on saved passwords.
    pub owner: crate::owner::OwnerIvars,
}

/// What a look at Arc's files, off the main thread, found.
#[derive(Clone, Debug)]
enum ArcScan {
    Looking,
    Missing,
    /// What it holds, as the pane says it.
    Found(String),
    /// Its sidebar can't be read; its passwords may still be.
    Unreadable(String),
}

/// Arc's files read on the import thread, for the main thread to apply.
struct ArcRead {
    plan: Option<Result<import::ImportPlan, String>>,
    /// Each by Arc's Chromium profile folder ("Default", "Profile 1").
    logins: Option<Result<(ByFolder<passwords::PlainLogin>, passwords::LoginKey), String>>,
    cookies: Option<Result<ByFolder<PlainCookie>, String>>,
    history: Option<Result<ByFolder<ChromiumPage>, String>>,
    engines: Option<Result<search_engines::ChromiumEngines, String>>,
    /// Local State's name for each profile folder.
    profile_names: std::collections::HashMap<String, String>,
}

/// What each Chromium profile folder held.
type ByFolder<T> = Vec<(String, Vec<T>)>;

/// Groups what each source profile held by the profile it goes on, in the order first seen.
fn by_profile<T>(found: ByFolder<T>, profile: impl Fn(&str) -> Option<Id>) -> Vec<(Option<Id>, Vec<T>)> {
    let mut out: Vec<(Option<Id>, Vec<T>)> = Vec::new();
    for (folder, items) in found {
        let p = profile(&folder);
        match out.iter_mut().find(|(q, _)| *q == p) {
            Some((_, have)) => have.extend(items),
            None => out.push((p, items)),
        }
    }
    out
}

/// Looks at Arc's files: whether it is here, and what its sidebar holds. Any thread.
fn scan_arc_files(dir: &std::path::Path) -> ArcScan {
    if !import::arc_is_available(dir) {
        return ArcScan::Missing;
    }
    match import::arc_plan_from(dir) {
        Ok(plan) => {
            let n = plan.counts();
            let logins = passwords::chromium_profiles(&dir.join("User Data")).len();
            let cookies = cookies::count_chromium_cookies(&dir.join("User Data"), cookies::chromium_now());
            let pages = chromium_history::count_chromium_history(&dir.join("User Data"));
            let engines = search_engines::count_chromium_engines(&dir.join("User Data"));
            let mut more: Vec<String> = Vec::new();
            if logins > 0 {
                more.push("saved passwords".into());
            }
            if cookies > 0 {
                more.push(format!("{cookies} {}", plural(cookies, "cookie", "cookies")));
            }
            if pages > 0 {
                more.push(format!("{pages} history {}", plural(pages, "page", "pages")));
            }
            if engines > 0 {
                more.push(format!("{engines} search {}", plural(engines, "engine", "engines")));
            }
            let routes = plan.routing.as_ref().map_or(0, |r| r.routes.len());
            if routes > 0 {
                more.push(format!("{routes} Air Traffic Control {}", plural(routes, "route", "routes")));
            }
            let extras = match more.split_last() {
                None => String::new(),
                Some((last, [])) => format!(", and {last}"),
                Some((last, rest)) => format!(", {} and {last}", rest.join(", ")),
            };
            ArcScan::Found(format!(
                "Found in Arc: {} {}, {} pinned {}, {} {}, {} {} in Today and {} archived {}{}.",
                n.spaces,
                plural(n.spaces, "space", "spaces"),
                n.pinned,
                plural(n.pinned, "tab", "tabs"),
                n.favorites,
                plural(n.favorites, "favorite", "favorites"),
                n.today,
                plural(n.today, "tab", "tabs"),
                n.archived,
                plural(n.archived, "tab", "tabs"),
                extras
            ))
        }
        Err(e) => ArcScan::Unreadable(e.to_string()),
    }
}

/// Arc's key, from its "Arc Safe Storage" secret: macOS asks the user. Any thread.
fn arc_key() -> Result<zeroize::Zeroizing<passwords::Key>, String> {
    let secret = crate::passwords::arc_secret()?;
    Ok(zeroize::Zeroizing::new(passwords::chromium_key(&secret).ok_or("Arc's Keychain secret is unusable.")?))
}

/// Arc's cookies that are still good, decrypted with Arc's key. Any thread.
fn read_arc_cookies(dir: &std::path::Path, arc: &passwords::Key) -> Result<ByFolder<PlainCookie>, String> {
    match cookies::read_chromium_cookies_by_profile(&dir.join("User Data"), arc, cookies::chromium_now()) {
        Ok(found) => Ok(found),
        Err(passwords::ReadError::NotFound) => Err("No cookies in Arc.".into()),
        Err(passwords::ReadError::Unreadable(e)) => Err(format!("Could not read Arc's cookies ({e}).")),
    }
}

/// Arc's search engines with a keyword, and its choice of Space or Tab. Any thread.
fn read_arc_engines(dir: &std::path::Path) -> Result<search_engines::ChromiumEngines, String> {
    match search_engines::read_chromium_engines(&dir.join("User Data")) {
        Ok(found) => Ok(found),
        Err(passwords::ReadError::NotFound) => Err("No search engines in Arc.".into()),
        Err(passwords::ReadError::Unreadable(e)) => Err(format!("Could not read Arc's search engines ({e}).")),
    }
}

/// Arc's most typed and most recent pages. Any thread; no key is needed.
fn read_arc_history(dir: &std::path::Path) -> Result<ByFolder<ChromiumPage>, String> {
    match chromium_history::read_chromium_history_by_profile(&dir.join("User Data")) {
        Ok(found) => Ok(found),
        Err(passwords::ReadError::NotFound) => Err("No history in Arc.".into()),
        Err(passwords::ReadError::Unreadable(e)) => Err(format!("Could not read Arc's history ({e}).")),
    }
}

/// Arc's passwords, decrypted, and ebrowser's key to keep them under. Any thread: the Keychain
/// read may wait on macOS asking the user.
fn read_arc_logins(dir: &std::path::Path, own: Option<passwords::LoginKey>, arc: &passwords::Key) -> Result<(ByFolder<passwords::PlainLogin>, passwords::LoginKey), String> {
    let own = own.or_else(crate::passwords::read_own_key).ok_or("Passwords: ebrowser could not use its Keychain item.")?;
    match passwords::read_chromium_logins_by_profile(&dir.join("User Data"), arc) {
        Ok(found) => Ok((found, own)),
        Err(passwords::ReadError::NotFound) => Err("No saved passwords in Arc.".into()),
        Err(passwords::ReadError::Unreadable(e)) => Err(format!("Could not read Arc's passwords ({e}).")),
    }
}

fn flipped(mtm: objc2::MainThreadMarker) -> Retained<FlippedView> {
    FlippedView::new(mtm, rect(0.0, 0.0, WIDTH - 20.0, HEIGHT - 60.0))
}

pub(crate) fn checkbox(mtm: objc2::MainThreadMarker, title: &str, on: bool, tag: isize, target: &AnyObject, action: objc2::runtime::Sel, y: f64) -> Retained<NSButton> {
    let b = unsafe { NSButton::checkboxWithTitle_target_action(&NSString::from_str(title), Some(target), Some(action), mtm) };
    b.setFrame(rect(LEFT, y, WIDTH - 2.0 * LEFT, 22.0));
    b.setTag(tag);
    b.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
    b
}

use objc2::runtime::AnyObject;

pub(crate) fn heading(mtm: objc2::MainThreadMarker, text: &str, y: f64) -> Retained<NSTextField> {
    let l = label(mtm, text, &NSFont::boldSystemFontOfSize(13.0), &NSColor::labelColor());
    l.setFrame(rect(LEFT, y, WIDTH - 2.0 * LEFT, 18.0));
    l
}

pub(crate) fn note(mtm: objc2::MainThreadMarker, text: &str, y: f64, height: f64) -> Retained<NSTextField> {
    let l = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(&NSFont::systemFontOfSize(11.5)));
    l.setTextColor(Some(&NSColor::secondaryLabelColor()));
    l.setFrame(rect(LEFT, y, WIDTH - 2.0 * LEFT - 20.0, height));
    l
}

fn popup(mtm: objc2::MainThreadMarker, items: &[&str], selected: usize, target: &AnyObject, action: objc2::runtime::Sel, x: f64, y: f64) -> Retained<NSPopUpButton> {
    let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), rect(x, y, 180.0, 26.0), false);
    for i in items {
        p.addItemWithTitle(&NSString::from_str(i));
    }
    p.selectItemAtIndex(selected as isize);
    unsafe {
        p.setTarget(Some(target));
        p.setAction(Some(action));
    }
    p
}

impl AppDelegate {
    pub(crate) fn settings_is_key(&self) -> bool {
        let views = self.ivars().settings_ui.views.borrow();
        views.as_ref().is_some_and(|v| v.window.isKeyWindow())
    }

    /// ⌘,: the window, made the first time.
    pub(crate) fn show_settings(&self) {
        if let Some(w) = self.ivars().settings_ui.views.borrow().as_ref().map(|v| v.window.clone()) {
            self.refresh_logins();
            self.refresh_default_browser();
            self.scan_arc();
            w.makeKeyAndOrderFront(None);
            return;
        }
        let mtm = self.mtm();
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(0.0, 0.0, WIDTH, HEIGHT),
                NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        // Its close hides a shown password (windowWillClose:).
        window.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(self)));
        window.setTitle(&NSString::from_str("Settings"));
        window.center();
        let Some(content) = window.contentView() else { return };
        let tabs = NSTabView::new(mtm);
        tabs.setFrame(rect(10.0, 10.0, WIDTH - 20.0, HEIGHT - 20.0));
        content.addSubview(&tabs);
        let target = self.as_any();
        let settings = self.ivars().settings.borrow().clone();

        // General
        let general = flipped(mtm);
        general.addSubview(&heading(mtm, "Search", 20.0));
        let engine_label = label(mtm, "Search engine", &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
        engine_label.setFrame(rect(LEFT, 50.0, 160.0, 20.0));
        general.addSubview(&engine_label);
        let engine = ENGINES.iter().position(|e| *e == settings.search_engine).unwrap_or(0);
        let labels: Vec<&str> = ENGINES.iter().map(|e| e.label()).collect();
        general.addSubview(&popup(mtm, &labels, engine, target, sel!(settingsSearchEngine:), LEFT + 170.0, 46.0));
        // Cra's Profiles ▸ "Include search engine suggestions": what is typed in the command bar
        // goes to the engine.
        general.addSubview(&checkbox(mtm, "Include search engine suggestions", settings.search_suggestions, Switch::SearchSuggestions as isize, target, sel!(settingsToggle:), 80.0));
        general.addSubview(&heading(mtm, "Default Browser", 124.0));
        let default_note = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
        default_note.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        default_note.setFrame(rect(LEFT, 150.0, WIDTH - 2.0 * LEFT - 20.0, 34.0));
        general.addSubview(&default_note);
        let default_button = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Make Default"), Some(target), Some(sel!(settingsMakeDefault:)), mtm) };
        default_button.setFrame(rect(LEFT - 6.0, 188.0, 220.0, 32.0));
        general.addSubview(&default_button);
        // Arc Max's Tidy Tabs, with Apple Intelligence on this Mac (Cra's Max pane).
        general.addSubview(&heading(mtm, "Apple Intelligence", 252.0));
        general.addSubview(&checkbox(mtm, "Tidy Tabs", settings.tidy_tabs, Switch::TidyTabs as isize, target, sel!(settingsToggle:), 280.0));
        general.addSubview(&note(mtm, crate::tidy::ModelStatus::now().note(), 304.0, 34.0));
        add_tab(mtm, &tabs, "General", &general);

        // Search: the keywords Tab scopes the command bar to.
        let (search, keywords, keywords_scroll) = self.search_pane(target);
        add_tab(mtm, &tabs, "Search", &search);

        // Tabs (Cra's own pane)
        let tab_pane = flipped(mtm);
        tab_pane.addSubview(&heading(mtm, "Tabs", 20.0));
        tab_pane.addSubview(&checkbox(mtm, "Archive Today's tabs automatically", settings.auto_archive_enabled, Switch::AutoArchive as isize, target, sel!(settingsToggle:), 48.0));
        let after_label = label(mtm, "Archive tabs after", &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
        after_label.setFrame(rect(LEFT, 82.0, 160.0, 20.0));
        tab_pane.addSubview(&after_label);
        let after = AutoArchiveThreshold::ALL.iter().position(|t| *t == settings.auto_archive).unwrap_or(0);
        tab_pane.addSubview(&popup(mtm, &ARCHIVE_LABELS, after, target, sel!(settingsArchiveAfter:), LEFT + 170.0, 78.0));
        tab_pane.addSubview(&note(mtm, "Tabs in Today that you haven't looked at for this long go to the Archive, as in Arc. Pinned tabs and favorites stay.", 112.0, 34.0));
        // Cra's own, not in Arc (Discussion #915).
        tab_pane.addSubview(&checkbox(mtm, "More folder icons", settings.more_folder_icons, Switch::MoreFolderIcons as isize, target, sel!(settingsToggle:), 152.0));
        tab_pane.addSubview(&note(mtm, "A folder's Change Icon… offers emoji too, and its icon can take the folder's place instead of sitting inside it.", 176.0, 34.0));
        // Cra's own, not in Arc (Discussion #1031).
        tab_pane.addSubview(&checkbox(mtm, "Show loaded tabs in closed folders", settings.show_loaded_tabs_in_closed_folders, Switch::ShowLoadedTabsInClosedFolders as isize, target, sel!(settingsToggle:), 216.0));
        tab_pane.addSubview(&note(mtm, "A closed folder keeps every tab whose page is loaded in sight under it, not only the tab you're on. Off, as in Arc, it shows only the tab you're on.", 240.0, 34.0));
        // Cra's own, not in Arc (UnloadedTabFade).
        tab_pane.addSubview(&checkbox(mtm, "Fade pinned tabs that aren't loaded", settings.fade_unloaded_pinned_tabs, Switch::FadePinned as isize, target, sel!(settingsToggle:), 280.0));
        tab_pane.addSubview(&checkbox(mtm, "Fade Today tabs that aren't loaded", settings.fade_unloaded_today_tabs, Switch::FadeToday as isize, target, sel!(settingsToggle:), 304.0));
        tab_pane.addSubview(&note(mtm, "A tab whose page isn't open, because it hasn't loaded since you opened ebrowser or was put to sleep, shows its icon and name faded. It loads when you open it.", 328.0, 34.0));
        // Tab sleeping (Cra #153): Arc's 4 hours and nothing more unless you ask.
        tab_pane.addSubview(&heading(mtm, "Memory", 380.0));
        tab_pane.addSubview(&checkbox(mtm, "Free memory from unused tabs", settings.tab_sleep_timer_enabled, Switch::TabSleep as isize, target, sel!(settingsToggle:), 408.0));
        let sleep_label = label(mtm, "After", &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
        sleep_label.setFrame(rect(LEFT + 20.0, 442.0, 150.0, 20.0));
        tab_pane.addSubview(&sleep_label);
        let sleep_after = TabSleepThreshold::ALL.iter().position(|t| *t == settings.tab_sleep_after).unwrap_or(4);
        tab_pane.addSubview(&popup(mtm, &SLEEP_LABELS, sleep_after, target, sel!(settingsSleepAfter:), LEFT + 170.0, 438.0));
        tab_pane.addSubview(&note(mtm, "A tab you haven't used for a while is forced out of memory and reloads when you open it, with its back and forward history. Tabs playing sound, recording or loading stay in memory; at 4 hours or more, so do the 10 tabs you used last.", 472.0, 48.0));
        tab_pane.addSubview(&checkbox(mtm, "Free memory when the Mac runs short", settings.tab_sleep_on_memory_pressure, Switch::TabSleepOnPressure as isize, target, sel!(settingsToggle:), 528.0));
        tab_pane.addSubview(&note(mtm, "While macOS is short of memory, the tabs hidden longest are forced out of it, a few at a time, the 10 you used last too, but none you left in the last 5 minutes.", 552.0, 34.0));
        // Arc's list at arc://settings/performance (Cra #458).
        let keep_label = label(mtm, "Always keep these sites active", &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
        keep_label.setFrame(rect(LEFT, 600.0, 300.0, 20.0));
        tab_pane.addSubview(&keep_label);
        let sites_button = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Sites…"), Some(target), Some(sel!(settingsKeepActiveSites:)), mtm) };
        sites_button.setFrame(rect(WIDTH - 2.0 * LEFT - 100.0, 594.0, 100.0, 28.0));
        tab_pane.addSubview(&sites_button);
        let keep_active_detail = note(mtm, &crate::keep_active::detail(settings.keep_active_sites.len()), 624.0, 34.0);
        tab_pane.addSubview(&keep_active_detail);
        add_tab(mtm, &tabs, "Tabs", &tab_pane);

        // Links
        let links = flipped(mtm);
        links.addSubview(&heading(mtm, "Peek", 20.0));
        links.addSubview(&checkbox(mtm, "Open links to other sites from pinned tabs in Peek", settings.peek_links_to_other_sites, Switch::PeekPinned as isize, target, sel!(settingsToggle:), 48.0));
        links.addSubview(&checkbox(mtm, "Shift-click a link to open it in Peek", settings.peek_on_shift_click, Switch::PeekShift as isize, target, sel!(settingsToggle:), 76.0));
        links.addSubview(&heading(mtm, "Little Windows", 120.0));
        links.addSubview(&checkbox(mtm, "⌥⌘-click a link to open it in a Little Window", settings.little_window_on_option_command_click, Switch::LittleOptionCommand as isize, target, sel!(settingsToggle:), 148.0));
        links.addSubview(&heading(mtm, "Links from Other Apps", 192.0));
        let from_apps_label = label(mtm, "With ebrowser as your default browser", &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
        from_apps_label.setFrame(rect(LEFT, 222.0, 260.0, 20.0));
        links.addSubview(&from_apps_label);
        let from_apps = popup(mtm, &default_browser::LINK_CHOICES, default_browser::link_choice(&settings), target, sel!(settingsLinksFromApps:), LEFT + 270.0, 218.0);
        from_apps.setFrame(rect(LEFT + 270.0, 218.0, 220.0, 26.0));
        links.addSubview(&from_apps);
        links.addSubview(&note(mtm, "As in Arc, links you click in other apps open in a Little Window, where ⌘O moves them into a space. Air Traffic Control's routes come first.", 252.0, 34.0));
        let routes_button = unsafe {
            NSButton::buttonWithTitle_target_action(&NSString::from_str("Air Traffic Control…"), Some(target), Some(sel!(settingsAirTraffic:)), mtm)
        };
        routes_button.setFrame(rect(WIDTH - 2.0 * LEFT - 170.0, 186.0, 170.0, 28.0));
        links.addSubview(&routes_button);
        // Cra's own (GitHub #532), off as in Cra.
        links.addSubview(&heading(mtm, "New Tabs", 300.0));
        links.addSubview(&checkbox(mtm, "Open background tabs below the current tab", settings.background_tabs_below_current, Switch::BackgroundTabsBelow as isize, target, sel!(settingsToggle:), 328.0));
        links.addSubview(&note(mtm, "A link you ⌘-click goes right below the tab it came from, after the ones that tab opened before. Off, it goes where new tabs go. A page's own new tab in front always goes below it.", 352.0, 34.0));
        add_tab(mtm, &tabs, "Links", &links);

        // Profiles (Arc's pane)
        let profiles = flipped(mtm);
        profiles.setFrame(rect(0.0, 0.0, WIDTH - 40.0, HEIGHT - 60.0));
        self.fill_profiles_pane(&profiles);
        add_tab(mtm, &tabs, "Profiles", &profiles);

        // Toolbar
        let bars = flipped(mtm);
        bars.addSubview(&heading(mtm, "Toolbar", 20.0));
        bars.addSubview(&checkbox(mtm, "Hide the toolbar until the pointer reaches the top of the page", settings.auto_hide_toolbar, Switch::AutoHideToolbar as isize, target, sel!(settingsToggle:), 48.0));
        bars.addSubview(&note(mtm, "The toolbar shows with View ▸ Show Toolbar (⇧⌘D). Hidden, it floats over the page's top edge; a split's panes keep their bars.", 76.0, 34.0));
        bars.addSubview(&heading(mtm, "Peek", 128.0));
        bars.addSubview(&checkbox(mtm, "Hide Peek's bar until the pointer reaches its top", settings.auto_hide_peek_toolbar, Switch::AutoHidePeekBar as isize, target, sel!(settingsToggle:), 156.0));
        bars.addSubview(&heading(mtm, "Little Windows", 200.0));
        bars.addSubview(&checkbox(mtm, "Hide a Little Window's bar until the pointer reaches its top", settings.auto_hide_little_window_toolbar, Switch::AutoHideLittleStrip as isize, target, sel!(settingsToggle:), 228.0));
        add_tab(mtm, &tabs, "Toolbar", &bars);

        // Passwords
        let pw = flipped(mtm);
        let logins_count = label(mtm, "", &NSFont::boldSystemFontOfSize(13.0), &NSColor::labelColor());
        logins_count.setFrame(rect(LEFT, 20.0, WIDTH - 2.0 * LEFT, 18.0));
        pw.addSubview(&logins_count);
        pw.addSubview(&note(mtm, "They fill in when you click into a site's sign-in field, and ebrowser offers to save the ones you sign in with. Each is encrypted with a key kept in your macOS Keychain.", 42.0, 32.0));
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(LEFT, 82.0, WIDTH - 2.0 * LEFT - 20.0, HEIGHT - 170.0));
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
        let list = FlippedView::new(mtm, rect(0.0, 0.0, WIDTH - 2.0 * LEFT - 24.0, 10.0));
        scroll.setDocumentView(Some(&list));
        pw.addSubview(&scroll);
        add_tab(mtm, &tabs, "Passwords", &pw);

        // Import
        let imp = flipped(mtm);
        imp.addSubview(&heading(mtm, "Import from Arc", 20.0));
        let import_status = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
        import_status.setFrame(rect(LEFT, 44.0, WIDTH - 2.0 * LEFT - 20.0, 34.0));
        imp.addSubview(&import_status);
        let choices = [true, true, true, true, true, true, true];
        self.ivars().settings_ui.choices.set(choices);
        imp.addSubview(&checkbox(mtm, "Spaces, pinned tabs, folders, favorites and link routes", choices[0], IMPORT_SPACES, target, sel!(settingsImportChoice:), 88.0));
        let today_box = checkbox(mtm, "Today's tabs", choices[1], IMPORT_TODAY, target, sel!(settingsImportChoice:), 114.0);
        today_box.setFrame(rect(LEFT + 20.0, 114.0, WIDTH - 2.0 * LEFT - 20.0, 22.0));
        imp.addSubview(&today_box);
        imp.addSubview(&checkbox(mtm, "Archived tabs", choices[2], IMPORT_ARCHIVE, target, sel!(settingsImportChoice:), 140.0));
        imp.addSubview(&checkbox(mtm, "Passwords", choices[3], IMPORT_PASSWORDS, target, sel!(settingsImportChoice:), 166.0));
        imp.addSubview(&checkbox(mtm, "Cookies, to stay signed in to sites", choices[4], IMPORT_COOKIES, target, sel!(settingsImportChoice:), 192.0));
        imp.addSubview(&checkbox(mtm, "History", choices[5], IMPORT_HISTORY, target, sel!(settingsImportChoice:), 218.0));
        imp.addSubview(&checkbox(mtm, "Search engines and their keywords", choices[6], IMPORT_ENGINES, target, sel!(settingsImportChoice:), 244.0));
        imp.addSubview(&note(mtm, "macOS asks for your password to let ebrowser read Arc's saved passwords and cookies. Arc's spaces come in as new spaces next to yours; nothing in Arc changes.", 272.0, 34.0));
        let import_button = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Import from Arc"), Some(target), Some(sel!(settingsImport:)), mtm) };
        import_button.setFrame(rect(LEFT - 6.0, 314.0, 160.0, 32.0));
        import_button.setKeyEquivalent(&NSString::from_str("\r"));
        imp.addSubview(&import_button);
        let import_result = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
        import_result.setFrame(rect(LEFT, 354.0, WIDTH - 2.0 * LEFT - 20.0, 90.0));
        imp.addSubview(&import_result);
        add_tab(mtm, &tabs, "Import", &imp);

        *self.ivars().settings_ui.views.borrow_mut() = Some(SettingsViews {
            window: window.clone(),
            profiles,
            logins: list,
            logins_scroll: scroll,
            logins_count,
            import_status,
            import_result,
            import_button,
            today_box,
            default_note,
            default_button,
            keep_active_detail,
            keywords,
            keywords_scroll,
            from_apps: from_apps.clone(),
        });
        self.refresh_logins();
        self.refresh_search_pane();
        self.refresh_default_browser();
        self.scan_arc();
        window.makeKeyAndOrderFront(None);
    }

    pub(crate) fn save_settings(&self) {
        crate::save_file(&data_folder().join("settings.json"), &*self.ivars().settings.borrow());
    }

    pub(crate) fn settings_search_engine(&self, index: isize) {
        let Some(engine) = usize::try_from(index).ok().and_then(|i| ENGINES.get(i)) else { return };
        self.ivars().settings.borrow_mut().search_engine = *engine;
        self.save_settings();
    }

    /// The Links pane's "Links from Other Apps" popup, after the default changed elsewhere.
    pub(crate) fn refresh_links_from_apps(&self) {
        let choice = default_browser::link_choice(&self.ivars().settings.borrow());
        if let Some(v) = self.ivars().settings_ui.views.borrow().as_ref() {
            v.from_apps.selectItemAtIndex(choice as isize);
        }
    }

    /// Settings ▸ Links ▸ "Links from Other Apps".
    pub(crate) fn settings_links_from_apps(&self, index: isize) {
        let now = self.ivars().settings.borrow().default_link_destination;
        let Some(d) = usize::try_from(index).ok().and_then(|i| default_browser::destination_for_choice(i, now)) else { return };
        self.ivars().settings.borrow_mut().default_link_destination = d;
        self.save_settings();
    }

    /// Settings ▸ General ▸ Default Browser, as macOS answers now.
    pub(crate) fn refresh_default_browser(&self) {
        let views = self.ivars().settings_ui.views.borrow();
        let Some(v) = views.as_ref() else { return };
        let now = crate::system::default_browser();
        v.default_note.setStringValue(&NSString::from_str(&now.note()));
        let asking = self.asking_default_browser();
        v.default_button.setHidden(now == default_browser::DefaultBrowser::Ebrowser);
        v.default_button.setEnabled(now.can_be_made_default() && !asking);
        v.default_button.setTitle(&NSString::from_str(if asking { "Confirm in the Dialog…" } else { "Make Default" }));
    }

    pub(crate) fn settings_archive_after(&self, index: isize) {
        let Some(t) = usize::try_from(index).ok().and_then(|i| AutoArchiveThreshold::ALL.get(i)) else { return };
        self.ivars().settings.borrow_mut().set_auto_archive(*t);
        self.save_settings();
    }

    pub(crate) fn settings_sleep_after(&self, index: isize) {
        let Some(t) = usize::try_from(index).ok().and_then(|i| TabSleepThreshold::ALL.get(i)) else { return };
        self.ivars().settings.borrow_mut().tab_sleep_after = *t;
        self.save_settings();
    }

    pub(crate) fn settings_toggle(&self, tag: isize, on: bool) {
        let Some(switch) = Switch::from_tag(tag) else { return };
        {
            let mut s = self.ivars().settings.borrow_mut();
            match switch {
                Switch::AutoArchive => s.auto_archive_enabled = on,
                Switch::PeekPinned => s.peek_links_to_other_sites = on,
                Switch::PeekShift => s.peek_on_shift_click = on,
                Switch::BackgroundTabsBelow => s.background_tabs_below_current = on,
                Switch::LittleOptionCommand => s.little_window_on_option_command_click = on,
                Switch::AutoHideToolbar => s.auto_hide_toolbar = on,
                Switch::AutoHidePeekBar => s.auto_hide_peek_toolbar = on,
                Switch::AutoHideLittleStrip => s.auto_hide_little_window_toolbar = on,
                Switch::MoreFolderIcons => s.more_folder_icons = on,
                Switch::ShowLoadedTabsInClosedFolders => s.show_loaded_tabs_in_closed_folders = on,
                Switch::TabSleep => s.tab_sleep_timer_enabled = on,
                Switch::TabSleepOnPressure => s.tab_sleep_on_memory_pressure = on,
                Switch::FadePinned => s.fade_unloaded_pinned_tabs = on,
                Switch::FadeToday => s.fade_unloaded_today_tabs = on,
                Switch::TidyTabs => s.tidy_tabs = on,
                Switch::SearchSuggestions => s.search_suggestions = on,
            }
        }
        self.save_settings();
        if matches!(switch, Switch::MoreFolderIcons | Switch::ShowLoadedTabsInClosedFolders | Switch::FadePinned | Switch::FadeToday | Switch::TidyTabs) {
            // A folder's emoji and Replace Folder show, or go, at once.
            self.reload_sidebar();
        }
        if matches!(switch, Switch::AutoHideToolbar | Switch::AutoHidePeekBar | Switch::AutoHideLittleStrip) {
            // The bars float, or take their room again, at once.
            self.refresh_toolbars();
            self.round_panes();
            self.layout_panes();
            // Counted first: a borrow in the loop's head would last the whole loop.
            let count = self.ivars().little.windows.borrow().len();
            for i in 0..count {
                self.layout_little_strip(i);
            }
            self.update_auto_hide_watch();
        }
    }

    pub(crate) fn settings_import_choice(&self, tag: isize, on: bool) {
        let mut c = self.ivars().settings_ui.choices.get();
        let Some(i) = [IMPORT_SPACES, IMPORT_TODAY, IMPORT_ARCHIVE, IMPORT_PASSWORDS, IMPORT_COOKIES, IMPORT_HISTORY, IMPORT_ENGINES].iter().position(|t| *t == tag) else { return };
        c[i] = on;
        self.ivars().settings_ui.choices.set(c);
        self.refresh_import_status();
    }

    /// Looks at Arc's files on a worker thread; the pane says what it found when it is back.
    fn scan_arc(&self) {
        *self.ivars().settings_ui.scan.borrow_mut() = Some(ArcScan::Looking);
        self.refresh_import_status();
        let home = home_directory();
        crate::work::background(move || {
            let scan = scan_arc_files(&import::arc_support_dir(std::path::Path::new(&home)));
            crate::work::on_main(move |app| {
                *app.ivars().settings_ui.scan.borrow_mut() = Some(scan);
                app.refresh_import_status();
            });
        });
    }

    /// The pane from what was found and what is chosen: no file is read here.
    fn refresh_import_status(&self) {
        let views = self.ivars().settings_ui.views.borrow();
        let Some(v) = views.as_ref() else { return };
        let c = self.ivars().settings_ui.choices.get();
        let importing = self.ivars().settings_ui.importing.get();
        let scan = self.ivars().settings_ui.scan.borrow().clone().unwrap_or(ArcScan::Looking);
        let (text, found) = match scan {
            ArcScan::Looking => ("Looking for Arc…".to_string(), false),
            ArcScan::Missing => ("Arc was not found on this Mac.".to_string(), false),
            ArcScan::Found(t) => (t, true),
            ArcScan::Unreadable(e) => (e, true),
        };
        v.today_box.setEnabled(c[0] && !importing);
        // Today's tabs come only with the spaces: alone, they are nothing to import.
        v.import_button.setEnabled(found && !importing && (c[0] || c[2] || c[3] || c[4] || c[5] || c[6]));
        v.import_status.setStringValue(&NSString::from_str(&text));
    }

    /// Import: Arc's files and Keychain secrets are read on a thread of their own, so the
    /// window goes on while macOS asks and the passwords are decrypted; what was read goes into
    /// the sidebar, the Archive and logins.json back on the main thread.
    pub(crate) fn import_from_arc(&self) {
        if self.ivars().settings_ui.importing.replace(true) {
            return;
        }
        let [spaces, today, archive, logins, cookies, history, engines] = self.ivars().settings_ui.choices.get();
        if let Some(v) = self.ivars().settings_ui.views.borrow().as_ref() {
            v.import_result.setStringValue(&NSString::from_str("Importing from Arc…"));
        }
        self.refresh_import_status();
        let home = home_directory();
        let key = self.cached_own_key();
        let started = crate::work::alone("arc-import", move || {
            // Whatever happens here, the main thread hears back, so the Import button comes back.
            let read = std::panic::catch_unwind(move || {
                let dir = import::arc_support_dir(std::path::Path::new(&home));
                // One Keychain read for both: macOS asks once.
                let arc = if logins || cookies { arc_key() } else { Err(String::new()) };
                ArcRead {
                    plan: (spaces || archive).then(|| import::arc_plan_from(&dir).map_err(|e| e.to_string())),
                    logins: logins.then(|| arc.clone().and_then(|k| read_arc_logins(&dir, key, &k))),
                    cookies: cookies.then(|| arc.clone().and_then(|k| read_arc_cookies(&dir, &k))),
                    history: history.then(|| read_arc_history(&dir)),
                    engines: engines.then(|| read_arc_engines(&dir)),
                    profile_names: import::chromium_profile_names(&dir.join("User Data")),
                }
            });
            crate::work::on_main(move |app| match read {
                Ok(read) => app.arc_read(read, spaces, today, archive),
                Err(_) => app.import_failed("The import stopped on an error. Nothing was imported."),
            });
        });
        if !started {
            self.import_failed("The import could not start.");
        }
    }

    fn import_failed(&self, why: &str) {
        self.ivars().settings_ui.importing.set(false);
        if let Some(v) = self.ivars().settings_ui.views.borrow().as_ref() {
            v.import_result.setStringValue(&NSString::from_str(why));
        }
        self.refresh_import_status();
    }

    /// The import thread is back with what it read.
    fn arc_read(&self, read: ArcRead, spaces: bool, today: bool, archive: bool) {
        let mut lines: Vec<String> = Vec::new();
        // Where each of Arc's profile folders goes: the profile its spaces went on, else one
        // already called what Arc called it, else Default.
        let mut folders: std::collections::HashMap<String, Option<Id>> = std::collections::HashMap::new();
        match read.plan {
            Some(Ok(mut plan)) => {
                if !spaces {
                    plan.spaces.clear();
                }
                let r = {
                    let mut arch = self.ivars().archive.borrow_mut();
                    self.with_doc(|d| import::apply(d, &mut arch, &plan, ImportChoice { today: spaces && today, archive }, Timestamp::now()))
                };
                folders = r.profiles_by_folder.clone();
                if r.profiles_made > 0 {
                    lines.push(format!("{} {} for Arc's.", r.profiles_made, plural(r.profiles_made, "profile", "profiles")));
                }
                // Air Traffic Control comes with the spaces it routes to: Arc's routes replace
                // these, as in Cra, and a space Arc named goes to the one made for it.
                if spaces && let Some(routing) = &plan.routing {
                    let (default, routes) = self.with_doc(|d| routing.resolved(|t| r.space_called(d, t)));
                    let n = routes.len();
                    {
                        let mut s = self.ivars().settings.borrow_mut();
                        s.default_link_destination = default;
                        s.link_routes = routes;
                    }
                    self.save_settings();
                    self.refresh_links_from_apps();
                    lines.push(format!("{n} Air Traffic Control {}.", plural(n, "route", "routes")));
                }
                if spaces {
                    lines.push(format!(
                        "{} {} with {} {} and {} {}.",
                        r.spaces,
                        plural(r.spaces, "space", "spaces"),
                        r.tabs,
                        plural(r.tabs, "tab", "tabs"),
                        r.folders,
                        plural(r.folders, "folder", "folders")
                    ));
                }
                if archive {
                    lines.push(format!("{} archived {}.", r.archived, plural(r.archived, "tab", "tabs")));
                }
                self.save();
                self.save_archive();
                self.reload_sidebar();
            }
            Some(Err(e)) => lines.push(e),
            None => {}
        }
        let names = read.profile_names;
        let profile_for = |folder: &str| -> Option<Id> {
            if let Some(p) = folders.get(folder) {
                return *p;
            }
            let name = names.get(folder)?;
            self.with_doc(|d| d.profile_list().iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.id))
        };
        match read.logins {
            Some(Ok((found, key))) => {
                let own = self.adopt_own_key(key);
                let mut r = passwords::LoginImport::default();
                for (profile, logins) in by_profile(found, profile_for) {
                    let one = self.ivars().logins.store.borrow_mut().import(&logins, &own, "Arc", profile);
                    r.added += one.added;
                    r.kept += one.kept;
                    r.failed += one.failed;
                }
                self.save_logins();
                let mut text = format!("{} {}", r.added, plural(r.added, "password", "passwords"));
                if r.kept > 0 {
                    text += &format!(" ({} already saved)", r.kept);
                }
                if r.failed > 0 {
                    text += &format!("; {} could not be encrypted", r.failed);
                }
                lines.push(text + ".");
            }
            Some(Err(e)) => lines.push(e),
            None => {}
        }
        match read.history {
            Some(Ok(found)) => {
                let mut r = chromium_history::HistoryImport::default();
                for (profile, pages) in by_profile(found, profile_for) {
                    let one = self.ivars().history.borrow_mut().import_pages(&chromium_history::merge_pages(pages), profile);
                    r.added += one.added;
                    r.updated += one.updated;
                }
                self.save_history();
                let mut text = format!("{} history {} added", r.added, plural(r.added, "page", "pages"));
                if r.updated > 0 {
                    text += &format!(", {} updated", r.updated);
                }
                lines.push(text + ".");
                if self.library_page().is_some() {
                    self.reload_library();
                }
            }
            Some(Err(e)) => lines.push(e),
            None => {}
        }
        match read.engines {
            Some(Ok(found)) => {
                let added = self.ivars().search_engines.borrow_mut().import(&found);
                self.save_search_engines();
                self.refresh_search_pane();
                lines.push(format!("{added} search {} added.", plural(added, "engine", "engines")));
            }
            Some(Err(e)) => lines.push(e),
            None => {}
        }
        let finish = |app: &AppDelegate, lines: Vec<String>| {
            app.ivars().settings_ui.importing.set(false);
            let text = format!("Imported from Arc:\n{}", lines.join("\n"));
            if let Some(v) = app.ivars().settings_ui.views.borrow().as_ref() {
                v.import_result.setStringValue(&NSString::from_str(&text));
            }
            app.refresh_import_status();
            app.refresh_logins();
        };
        match read.cookies {
            // Done when WebKit has stored them all.
            Some(Ok(found)) => {
                // Each profile's go into its own WebKit store.
                let found: Vec<(Option<Id>, Vec<PlainCookie>)> = by_profile(found, profile_for).into_iter().map(|(p, c)| (p, cookies::merge_cookies(c))).collect();
                let sites = found.iter().flat_map(|(_, c)| c.iter().map(|c| c.site().to_string())).collect::<std::collections::HashSet<_>>().len();
                self.put_cookies(found, move |app, stored, refused| {
                    let mut lines = lines;
                    let mut text = format!("{stored} {} for {sites} {}", plural(stored, "cookie", "cookies"), plural(sites, "site", "sites"));
                    if refused > 0 {
                        text += &format!("; {refused} could not be used");
                    }
                    lines.push(text + ".");
                    finish(app, lines);
                });
            }
            Some(Err(e)) => {
                lines.push(e);
                finish(self, lines);
            }
            None => finish(self, lines),
        }
    }

    pub(crate) fn refresh_settings_logins(&self) {
        self.refresh_logins();
    }

    /// Passwords: a row per login, site and user, with Remove.
    pub(crate) fn refresh_logins(&self) {
        let mtm = self.mtm();
        let views = self.ivars().settings_ui.views.borrow();
        let Some(v) = views.as_ref() else { return };
        for s in v.logins.subviews().to_vec() {
            s.removeFromSuperview();
        }
        let store = self.ivars().logins.store.borrow();
        let n = store.logins.len();
        v.logins_count.setStringValue(&NSString::from_str(&format!("{n} saved {}", plural(n, "password", "passwords"))));
        let width = v.logins_scroll.contentSize().width;
        let row_h = 40.0;
        let shown = self.ivars().settings_ui.owner.shown.borrow();
        let text_w = width - 300.0;
        for (i, l) in store.logins.iter().enumerate() {
            let y = i as f64 * row_h;
            let site = label(mtm, &l.site(), &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
            site.setFrame(rect(12.0, y + 4.0, text_w, 17.0));
            v.logins.addSubview(&site);
            let mut who = if l.username.is_empty() { "No user name".to_string() } else { l.username.clone() };
            // A login on another profile than Default says which.
            if l.profile.is_some() {
                who = format!("{who} · {}", self.with_doc(|d| d.profile_name(l.profile)));
            }
            let user = label(mtm, &who, &NSFont::systemFontOfSize(11.0), &NSColor::secondaryLabelColor());
            user.setFrame(rect(12.0, y + 21.0, text_w, 15.0));
            v.logins.addSubview(&user);
            // Shown: the password follows the user name, selectable, until it hides again.
            let showing = shown.as_ref().filter(|(id, _)| *id == l.id);
            if let Some((_, password)) = showing {
                // The width the name needs, up to half the room.
                let need = user.cell().map_or(text_w / 2.0, |c| c.cellSize().width.ceil());
                let after = (need + 12.0).min(text_w / 2.0);
                user.setFrame(rect(12.0, y + 21.0, after - 4.0, 15.0));
                let font = NSFont::monospacedSystemFontOfSize_weight(11.0, unsafe { objc2_app_kit::NSFontWeightRegular });
                let pw = label(mtm, password, &font, &NSColor::labelColor());
                pw.setSelectable(true);
                pw.setFrame(rect(12.0 + after, y + 21.0, (text_w - after).max(40.0), 15.0));
                v.logins.addSubview(&pw);
            }
            let button = |title: &str, action, x: f64| {
                let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(self.as_any()), Some(action), mtm) };
                b.setFrame(rect(x, y + 6.0, 84.0, 28.0));
                crate::ui::mark_control(&b, &l.id.to_string());
                v.logins.addSubview(&b);
            };
            button(if showing.is_some() { "Hide" } else { "Show" }, sel!(settingsShowLogin:), width - 276.0);
            button("Copy", sel!(settingsCopyLogin:), width - 186.0);
            button("Remove", sel!(settingsRemoveLogin:), width - 96.0);
        }
        drop(shown);
        let empty = n == 0;
        let mut y = n as f64 * row_h;
        if empty {
            let none = label(mtm, "No saved passwords. Import them from Arc under Import, or save them as you sign in.", &NSFont::systemFontOfSize(12.0), &NSColor::secondaryLabelColor());
            none.setFrame(rect(12.0, 12.0, width - 24.0, 18.0));
            v.logins.addSubview(&none);
            y = 40.0;
        }
        // Sites answered "Never": Remove offers them again.
        if !store.never_save.is_empty() {
            let h = label(mtm, "Never saved", &NSFont::boldSystemFontOfSize(12.0), &NSColor::secondaryLabelColor());
            h.setFrame(rect(12.0, y + 10.0, width - 24.0, 16.0));
            v.logins.addSubview(&h);
            y += 32.0;
            for realm in &store.never_save {
                let site = label(mtm, realm.trim_end_matches('/'), &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
                site.setFrame(rect(12.0, y + 6.0, width - 120.0, 17.0));
                v.logins.addSubview(&site);
                let remove = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Remove"), Some(self.as_any()), Some(sel!(settingsRemoveLogin:)), mtm) };
                remove.setFrame(rect(width - 96.0, y + 2.0, 84.0, 28.0));
                crate::ui::mark_control(&remove, &format!("{NEVER_MARK}{realm}"));
                v.logins.addSubview(&remove);
                y += 32.0;
            }
        }
        let height = y.max(v.logins_scroll.contentSize().height);
        v.logins.setFrameSize(objc2_foundation::NSSize::new(width, height));
    }

    /// A line under the count, for a moment (a copy's notice); empty puts the count back.
    pub(crate) fn set_logins_note(&self, note: &str) {
        let views = self.ivars().settings_ui.views.borrow();
        let Some(v) = views.as_ref() else { return };
        let text = if note.is_empty() {
            let n = self.ivars().logins.store.borrow().logins.len();
            format!("{n} saved {}", plural(n, "password", "passwords"))
        } else {
            note.to_string()
        };
        v.logins_count.setStringValue(&NSString::from_str(&text));
    }

    pub(crate) fn is_settings_window(&self, window: &NSWindow) -> bool {
        self.ivars().settings_ui.views.borrow().as_ref().is_some_and(|v| &*v.window == window)
    }

    /// Remove on a row: the button is marked with the login's id, or with the site never saved.
    pub(crate) fn remove_login(&self, button: &NSButton) {
        let Some(mark) = crate::ui::mark_of(button) else { return };
        if let Some(realm) = mark.strip_prefix(NEVER_MARK) {
            if self.ivars().logins.store.borrow_mut().forget_never(realm) {
                self.save_logins();
            }
            self.refresh_logins();
            return;
        }
        let Ok(id) = mark.parse::<Id>() else { return };
        if !self.ivars().logins.store.borrow().logins.iter().any(|l| l.id == id) {
            return;
        }
        let site = self.ivars().logins.store.borrow().logins.iter().find(|l| l.id == id).map(|l| l.site()).unwrap_or_default();
        let ok = crate::ui::ask(self.mtm(), &format!("Remove the saved password for {site}?"), "It is removed from ebrowser only.", "Remove", &[]);
        if ok.is_none() {
            return;
        }
        if self.ivars().logins.store.borrow_mut().remove(id) {
            self.save_logins();
        }
        self.refresh_logins();
    }
}

fn add_tab(mtm: objc2::MainThreadMarker, tabs: &NSTabView, title: &str, view: &NSView) {
    let _ = mtm;
    let item = NSTabViewItem::new();
    item.setLabel(&NSString::from_str(title));
    item.setView(Some(view));
    tabs.addTabViewItem(&item);
}

fn plural<'a>(n: usize, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}
