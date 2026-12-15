//! Settings (⌘,), after Cra's settings window: General (search engine, archiving), Links (Peek and
//! Little Windows), Passwords (what is saved, to remove) and Import (Arc's spaces, pinned tabs,
//! folders and favorites, Today, archive and passwords).

use std::cell::{Cell, RefCell};

use ebrowser_core::browser_import::{self, BrowserSource, SourceKind};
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

pub(crate) const WIDTH: f64 = 900.0;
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
    SidebarOnRight = 17,
    CommandBarSiteColor = 18,
    CommandBarCurrentSpaceOnly = 19,
    StartOnNewTab = 20,
    HttpsOnly = 21,
    SplitMiddleClick = 22,
    SplitMorePanes = 23,
    SplitGrid = 24,
    SplitStacks = 25,
    BlockAdsAndTrackers = 26,
    LittleShortcutEverywhere = 27,
    PersonalFilters = 28,
    KeepInMenuBar = 29,
    ToolbarFullUrl = 30,
}

impl Switch {
    const ALL: [Switch; 30] = [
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
        Switch::SidebarOnRight,
        Switch::CommandBarSiteColor,
        Switch::CommandBarCurrentSpaceOnly,
        Switch::StartOnNewTab,
        Switch::HttpsOnly,
        Switch::SplitMiddleClick,
        Switch::SplitMorePanes,
        Switch::SplitGrid,
        Switch::SplitStacks,
        Switch::BlockAdsAndTrackers,
        Switch::LittleShortcutEverywhere,
        Switch::PersonalFilters,
        Switch::KeepInMenuBar,
        Switch::ToolbarFullUrl,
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
    /// Import's browser, its checkboxes (in `choices`' order), its note and the .csv button.
    import_source: Retained<NSPopUpButton>,
    import_boxes: Vec<Retained<NSButton>>,
    import_note: Retained<NSTextField>,
    csv_button: Retained<NSButton>,
    default_note: Retained<NSTextField>,
    default_button: Retained<NSButton>,
    pub keep_active_detail: Retained<NSTextField>,
    /// Settings ▸ Search's list of keywords.
    pub keywords: Retained<FlippedView>,
    /// Settings ▸ Shortcuts' list and its scroll view.
    pub shortcuts: Retained<FlippedView>,
    pub shortcuts_scroll: Retained<NSScrollView>,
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
    /// What the last look at the chosen browser's files found; None before the first.
    scan: RefCell<Option<ArcScan>>,
    /// The browser Import reads, by its id ("arc", "chrome").
    source: RefCell<String>,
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

/// A browser's files read on the import thread, for the main thread to apply.
struct ArcRead {
    /// The browser's name, for what the pane says.
    name: String,
    plan: Option<Result<import::ImportPlan, String>>,
    /// Each by the browser's Chromium profile folder ("Default", "Profile 1").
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

/// "a, b and c".
fn listed(items: &[String]) -> String {
    match items.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// Looks at a browser's files: whether it is here, and what it holds. Any thread. A browser
/// read from a file it exported says what to choose instead.
fn scan_source(source: &BrowserSource, home: &std::path::Path) -> ArcScan {
    let name = source.name;
    match source.kind {
        SourceKind::Safari => return ArcScan::Found("In Safari, choose File ▸ Export Browsing Data to File…, then choose the .zip it made here. Its bookmarks, passwords and history come in.".into()),
        SourceKind::BookmarksFile => return ArcScan::Found("Choose a bookmarks .html file exported from any browser. Its bookmarks come in as a space.".into()),
        _ => {}
    }
    if !source.is_available(home) {
        return ArcScan::Missing;
    }
    let dir = source.data_dir(home);
    let ud = source.user_data(home);
    let plan = match source.kind {
        SourceKind::Arc if !import::arc_is_available(&dir) => return ArcScan::Missing,
        SourceKind::Arc => import::arc_plan_from(&dir),
        SourceKind::Firefox => browser_import::firefox_plan(&dir),
        _ => browser_import::chromium_plan(name, &ud),
    };
    let plan = match plan {
        Ok(p) => p,
        Err(e) => return ArcScan::Unreadable(e.to_string()),
    };
    let n = plan.counts();
    let mut more: Vec<String> = Vec::new();
    if source.kind != SourceKind::Firefox {
        if !passwords::chromium_profiles(&ud).is_empty() {
            more.push("saved passwords".into());
        }
        let cookies = cookies::count_chromium_cookies(&ud, cookies::chromium_now());
        if cookies > 0 {
            more.push(format!("{cookies} {}", plural(cookies, "cookie", "cookies")));
        }
        let pages = chromium_history::count_chromium_history(&ud);
        if pages > 0 {
            more.push(format!("{pages} history {}", plural(pages, "page", "pages")));
        }
        let engines = search_engines::count_chromium_engines(&ud);
        if engines > 0 {
            more.push(format!("{engines} search {}", plural(engines, "engine", "engines")));
        }
    } else if browser_import::firefox_history(&dir).is_ok_and(|p| !p.is_empty()) {
        more.push("history".into());
    }
    let routes = plan.routing.as_ref().map_or(0, |r| r.routes.len());
    if routes > 0 {
        more.push(format!("{routes} Air Traffic Control {}", plural(routes, "route", "routes")));
    }
    let mut parts = vec![
        format!("{} {}", n.spaces, plural(n.spaces, "space", "spaces")),
        format!("{} pinned {}", n.pinned, plural(n.pinned, "tab", "tabs")),
    ];
    if source.kind == SourceKind::Arc {
        parts.push(format!("{} {}", n.favorites, plural(n.favorites, "favorite", "favorites")));
    }
    parts.push(format!("{} {} in Today", n.today, plural(n.today, "tab", "tabs")));
    if source.kind == SourceKind::Arc {
        parts.push(format!("{} archived {}", n.archived, plural(n.archived, "tab", "tabs")));
    }
    parts.extend(more);
    ArcScan::Found(format!("Found in {name}: {}.", listed(&parts)))
}

/// A browser's key, from its "<Name> Safe Storage" secret: macOS asks the user. Any thread.
fn source_key(source: &BrowserSource) -> Result<zeroize::Zeroizing<passwords::Key>, String> {
    let secret = match source.kind {
        SourceKind::Arc => crate::passwords::arc_secret()?,
        SourceKind::Chromium { service, account } => crate::passwords::browser_secret(service, account, source.name)?,
        _ => return Err(format!("{} keeps no passwords ebrowser can read.", source.name)),
    };
    Ok(zeroize::Zeroizing::new(passwords::chromium_key(&secret).ok_or_else(|| format!("{}'s Keychain secret is unusable.", source.name))?))
}

/// A browser's cookies that are still good, decrypted with its key. Any thread.
fn read_cookies(ud: &std::path::Path, key: &passwords::Key, name: &str) -> Result<ByFolder<PlainCookie>, String> {
    match cookies::read_chromium_cookies_by_profile(ud, key, cookies::chromium_now()) {
        Ok(found) => Ok(found),
        Err(passwords::ReadError::NotFound) => Err(format!("No cookies in {name}.")),
        Err(passwords::ReadError::Unreadable(e)) => Err(format!("Could not read {name}'s cookies ({e}).")),
    }
}

/// A browser's search engines with a keyword, and its choice of Space or Tab. Any thread.
fn read_engines(ud: &std::path::Path, name: &str) -> Result<search_engines::ChromiumEngines, String> {
    match search_engines::read_chromium_engines(ud) {
        Ok(found) => Ok(found),
        Err(passwords::ReadError::NotFound) => Err(format!("No search engines in {name}.")),
        Err(passwords::ReadError::Unreadable(e)) => Err(format!("Could not read {name}'s search engines ({e}).")),
    }
}

/// A browser's most typed and most recent pages. Any thread; no key is needed.
fn read_history(ud: &std::path::Path, name: &str) -> Result<ByFolder<ChromiumPage>, String> {
    match chromium_history::read_chromium_history_by_profile(ud) {
        Ok(found) => Ok(found),
        Err(passwords::ReadError::NotFound) => Err(format!("No history in {name}.")),
        Err(passwords::ReadError::Unreadable(e)) => Err(format!("Could not read {name}'s history ({e}).")),
    }
}

/// A browser's passwords, decrypted, and ebrowser's key to keep them under. Any thread: the
/// Keychain read may wait on macOS asking the user.
fn read_logins(ud: &std::path::Path, own: Option<passwords::LoginKey>, key: &passwords::Key, name: &str) -> Result<(ByFolder<passwords::PlainLogin>, passwords::LoginKey), String> {
    let own = own.or_else(crate::passwords::read_own_key).ok_or("Passwords: ebrowser could not use its Keychain item.")?;
    match passwords::read_chromium_logins_by_profile(ud, key) {
        Ok(found) => Ok((found, own)),
        Err(passwords::ReadError::NotFound) => Err(format!("No saved passwords in {name}.")),
        Err(passwords::ReadError::Unreadable(e)) => Err(format!("Could not read {name}'s passwords ({e}).")),
    }
}

/// Unpacks Safari's .zip into a folder of ebrowser's own (removed with the guard), or takes the
/// folder it unpacked to.
fn safari_folder(file: &std::path::Path) -> Result<(std::path::PathBuf, Option<TempFolder>), String> {
    if file.is_dir() {
        return Ok((file.to_path_buf(), None));
    }
    if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        return Err("Please select a folder or zip file.".into());
    }
    let dest = std::env::temp_dir().join(format!("ebrowser-safari-{}", Id::new()));
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(&dest).map_err(|e| e.to_string())?;
    }
    let guard = TempFolder(dest.clone());
    let ok = std::process::Command::new("/usr/bin/ditto").arg("-x").arg("-k").arg(file).arg(&dest).status().is_ok_and(|s| s.success());
    if !ok {
        return Err("The selected file is invalid. Please try again.".into());
    }
    Ok((dest, Some(guard)))
}

struct TempFolder(std::path::PathBuf);
impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Reads what was chosen from `source` on the import thread.
fn read_source(source: &BrowserSource, home: &std::path::Path, file: Option<&std::path::Path>, own: Option<passwords::LoginKey>, want: [bool; 7]) -> ArcRead {
    let [spaces, _today, archive, logins, cookies, history, engines] = want;
    let name = source.name.to_string();
    let dir = source.data_dir(home);
    let ud = source.user_data(home);
    let mut read = ArcRead { name: name.clone(), plan: None, logins: None, cookies: None, history: None, engines: None, profile_names: std::collections::HashMap::new() };
    fn one<T>(v: Vec<T>) -> ByFolder<T> {
        vec![("Default".to_string(), v)]
    }
    match source.kind {
        SourceKind::Arc | SourceKind::Chromium { .. } => {
            // One Keychain read for both: macOS asks once.
            let key = if logins || cookies { source_key(source) } else { Err(String::new()) };
            read.plan = (spaces || archive).then(|| match source.kind {
                SourceKind::Arc => import::arc_plan_from(&dir).map_err(|e| e.to_string()),
                _ => browser_import::chromium_plan(&name, &ud).map_err(|e| e.to_string()),
            });
            read.logins = logins.then(|| key.clone().and_then(|k| read_logins(&ud, own, &k, &name)));
            read.cookies = cookies.then(|| key.clone().and_then(|k| read_cookies(&ud, &k, &name)));
            read.history = history.then(|| read_history(&ud, &name));
            read.engines = engines.then(|| read_engines(&ud, &name));
            read.profile_names = import::chromium_profile_names(&ud);
        }
        SourceKind::Firefox => {
            read.plan = spaces.then(|| browser_import::firefox_plan(&dir).map_err(|e| e.to_string()));
            read.history = history.then(|| browser_import::firefox_history(&dir).map(one).map_err(|_| "No history in Firefox.".to_string()));
        }
        SourceKind::Safari => {
            let export = file.ok_or_else(|| "No file was chosen.".to_string()).and_then(safari_folder).and_then(|(folder, _guard)| {
                browser_import::safari_export(&folder, cookies::chromium_now()).map_err(|_| "The folder is missing required files. Please try again.".to_string())
            });
            match export {
                Ok(e) => {
                    read.plan = spaces.then_some(Ok(e.plan));
                    read.logins = (logins && !e.logins.is_empty()).then(|| {
                        let own = own.or_else(crate::passwords::read_own_key).ok_or("Passwords: ebrowser could not use its Keychain item.".to_string())?;
                        Ok((one(e.logins), own))
                    });
                    read.history = (history && !e.pages.is_empty()).then_some(Ok(one(e.pages)));
                }
                Err(e) => read.plan = Some(Err(e)),
            }
        }
        SourceKind::BookmarksFile => {
            let html = file.ok_or_else(|| "No file was chosen.".to_string()).and_then(|f| std::fs::read_to_string(f).map_err(|e| format!("Could not read the file ({e}).")));
            read.plan = Some(html.map(|h| browser_import::bookmarks_file_plan(&h, "Bookmarks")));
        }
    }
    read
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
        // Arc's "Open Little Arc when I press ⌥⌘N" and "Archive Little Arcs after:".
        links.addSubview(&checkbox(mtm, "Open a Little Window with ⌥⌘N from any app", settings.little_window_shortcut_everywhere, Switch::LittleShortcutEverywhere as isize, target, sel!(settingsToggle:), 174.0));
        let archive_label = label(mtm, "Archive Little Windows after", &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
        archive_label.setFrame(rect(LEFT, 206.0, 200.0, 20.0));
        links.addSubview(&archive_label);
        let archive_labels: Vec<&str> = ebrowser_core::settings::LittleWindowArchive::ALL.iter().map(|a| a.label()).collect();
        let archive_at = ebrowser_core::settings::LittleWindowArchive::ALL.iter().position(|a| *a == settings.little_window_archive_after).unwrap_or(1);
        links.addSubview(&popup(mtm, &archive_labels, archive_at, target, sel!(settingsLittleArchive:), LEFT + 200.0, 202.0));
        let d = 52.0;
        links.addSubview(&heading(mtm, "Links from Other Apps", 192.0 + d));
        let from_apps_label = label(mtm, "With ebrowser as your default browser", &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
        from_apps_label.setFrame(rect(LEFT, 222.0 + d, 260.0, 20.0));
        links.addSubview(&from_apps_label);
        let from_apps = popup(mtm, &default_browser::LINK_CHOICES, default_browser::link_choice(&settings), target, sel!(settingsLinksFromApps:), LEFT + 270.0, 218.0 + d);
        from_apps.setFrame(rect(LEFT + 270.0, 218.0 + d, 220.0, 26.0));
        links.addSubview(&from_apps);
        links.addSubview(&note(mtm, "As in Arc, links you click in other apps open in a Little Window, where ⌘O moves them into a space. Air Traffic Control's routes come first.", 252.0 + d, 34.0));
        let routes_button = unsafe {
            NSButton::buttonWithTitle_target_action(&NSString::from_str("Air Traffic Control…"), Some(target), Some(sel!(settingsAirTraffic:)), mtm)
        };
        routes_button.setFrame(rect(WIDTH - 2.0 * LEFT - 170.0, 186.0 + d, 170.0, 28.0));
        links.addSubview(&routes_button);
        // Cra's own (GitHub #532), off as in Cra.
        links.addSubview(&heading(mtm, "New Tabs", 300.0 + d));
        links.addSubview(&checkbox(mtm, "Open background tabs below the current tab", settings.background_tabs_below_current, Switch::BackgroundTabsBelow as isize, target, sel!(settingsToggle:), 328.0 + d));
        links.addSubview(&note(mtm, "A link you ⌘-click goes right below the tab it came from, after the ones that tab opened before. Off, it goes where new tabs go. A page's own new tab in front always goes below it.", 352.0 + d, 34.0));
        // Cra's own (GitHub #498, Discussion #1050), not in Arc.
        links.addSubview(&heading(mtm, "Split View", 400.0 + d));
        links.addSubview(&checkbox(mtm, "Middle-click a link in a split to add a pane", settings.split_middle_click_adds_pane, Switch::SplitMiddleClick as isize, target, sel!(settingsToggle:), 428.0 + d));
        links.addSubview(&checkbox(mtm, "More than four panes in a split", settings.split_more_panes, Switch::SplitMorePanes as isize, target, sel!(settingsToggle:), 456.0 + d));
        links.addSubview(&checkbox(mtm, "Show four panes as a grid", settings.split_grid, Switch::SplitGrid as isize, target, sel!(settingsToggle:), 484.0 + d));
        links.addSubview(&checkbox(mtm, "Stack panes in a split", settings.split_stacks, Switch::SplitStacks as isize, target, sel!(settingsToggle:), 512.0 + d));
        links.addSubview(&note(mtm, "A tab dropped on a pane's top or bottom edge goes above or below that pane, and a split's menu offers its layouts. A split holds up to eight panes with more panes on; a grid shows four two by two.", 536.0 + d, 34.0));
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
        bars.addSubview(&checkbox(mtm, "Show full URL when Toolbar is enabled", settings.toolbar_shows_full_url, Switch::ToolbarFullUrl as isize, target, sel!(settingsToggle:), 116.0));
        bars.addSubview(&note(mtm, "The bar shows the page's whole address, path and query included, instead of the site only.", 140.0, 20.0));
        bars.addSubview(&heading(mtm, "Peek", 180.0));
        bars.addSubview(&checkbox(mtm, "Hide Peek's bar until the pointer reaches its top", settings.auto_hide_peek_toolbar, Switch::AutoHidePeekBar as isize, target, sel!(settingsToggle:), 208.0));
        bars.addSubview(&heading(mtm, "Little Windows", 252.0));
        bars.addSubview(&checkbox(mtm, "Hide a Little Window's bar until the pointer reaches its top", settings.auto_hide_little_window_toolbar, Switch::AutoHideLittleStrip as isize, target, sel!(settingsToggle:), 280.0));
        // Cra's own, not in Arc (GitHub #464).
        bars.addSubview(&heading(mtm, "Sidebar", 324.0));
        bars.addSubview(&checkbox(mtm, "Sidebar on the right", settings.sidebar_side == ebrowser_core::settings::SidebarSide::Right, Switch::SidebarOnRight as isize, target, sel!(settingsToggle:), 352.0));
        bars.addSubview(&note(mtm, "The window laid out in a mirror: the sidebar, its window buttons and the hidden sidebar's edge on the right.", 376.0, 34.0));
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
        let (shortcut_pane, shortcuts, shortcuts_scroll) = self.shortcuts_pane(target);
        add_tab(mtm, &tabs, "Shortcuts", &shortcut_pane);

        // Import (Cra's import sheet: Arc, the Chromium browsers, Firefox, Safari's export, a
        // bookmarks file)
        let imp = flipped(mtm);
        imp.addSubview(&heading(mtm, "Import", 20.0));
        let from = label(mtm, "Import from", &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
        from.setFrame(rect(LEFT, 48.0, 100.0, 20.0));
        imp.addSubview(&from);
        let home = home_directory();
        let offered: Vec<BrowserSource> = browser_import::sources().into_iter().filter(|s| s.is_available(std::path::Path::new(&home))).collect();
        let import_source = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), rect(LEFT + 100.0, 44.0, 220.0, 26.0), false);
        for src in &offered {
            import_source.addItemWithTitle(&NSString::from_str(src.name));
            if let Some(item) = import_source.lastItem() {
                crate::ui::mark_item(&item, src.id);
            }
        }
        let chosen = self.ivars().settings_ui.source.borrow().clone();
        let at = offered.iter().position(|s| s.id == chosen).unwrap_or(0);
        import_source.selectItemAtIndex(at as isize);
        *self.ivars().settings_ui.source.borrow_mut() = offered.get(at).map_or_else(|| "arc".to_string(), |s| s.id.to_string());
        unsafe {
            import_source.setTarget(Some(target));
            import_source.setAction(Some(sel!(settingsImportSource:)));
        }
        imp.addSubview(&import_source);
        let import_status = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
        import_status.setFrame(rect(LEFT, 78.0, WIDTH - 2.0 * LEFT - 20.0, 34.0));
        imp.addSubview(&import_status);
        let choices = [true, true, true, true, true, true, true];
        self.ivars().settings_ui.choices.set(choices);
        let titles = ["Spaces, pinned tabs, folders, favorites and link routes", "Today's tabs", "Archived tabs", "Passwords", "Cookies, to stay signed in to sites", "History", "Search engines and their keywords"];
        let tags = [IMPORT_SPACES, IMPORT_TODAY, IMPORT_ARCHIVE, IMPORT_PASSWORDS, IMPORT_COOKIES, IMPORT_HISTORY, IMPORT_ENGINES];
        let import_boxes: Vec<Retained<NSButton>> = (0..7)
            .map(|i| {
                let b = checkbox(mtm, titles[i], choices[i], tags[i], target, sel!(settingsImportChoice:), 120.0 + 26.0 * i as f64);
                if i == 1 {
                    b.setFrame(rect(LEFT + 20.0, 146.0, WIDTH - 2.0 * LEFT - 20.0, 22.0));
                }
                imp.addSubview(&b);
                b
            })
            .collect();
        let import_note = note(mtm, "", 304.0, 34.0);
        imp.addSubview(&import_note);
        let import_button = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Import"), Some(target), Some(sel!(settingsImport:)), mtm) };
        import_button.setFrame(rect(LEFT - 6.0, 346.0, 190.0, 32.0));
        import_button.setKeyEquivalent(&NSString::from_str("\r"));
        imp.addSubview(&import_button);
        // Any password manager's or browser's export (Cra's PasswordCSV).
        let csv_button = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Passwords from a .csv File…"), Some(target), Some(sel!(settingsImportCSV:)), mtm) };
        csv_button.setFrame(rect(LEFT + 190.0, 346.0, 220.0, 32.0));
        imp.addSubview(&csv_button);
        let import_result = NSTextField::wrappingLabelWithString(&NSString::from_str(""), mtm);
        import_result.setFrame(rect(LEFT, 386.0, WIDTH - 2.0 * LEFT - 20.0, 90.0));
        imp.addSubview(&import_result);
        add_tab(mtm, &tabs, "Import", &imp);
        let advanced = self.advanced_pane(target);
        add_tab(mtm, &tabs, "Advanced", &advanced);
        let privacy = self.privacy_pane(target);
        add_tab(mtm, &tabs, "Privacy", &privacy);
        let icon = self.icon_pane(target);
        add_tab(mtm, &tabs, "Icon", &icon);

        *self.ivars().settings_ui.views.borrow_mut() = Some(SettingsViews {
            window: window.clone(),
            profiles,
            logins: list,
            logins_scroll: scroll,
            logins_count,
            import_status,
            import_result,
            import_button,
            import_source,
            import_boxes,
            import_note,
            csv_button,
            default_note,
            default_button,
            keep_active_detail,
            keywords,
            shortcuts,
            shortcuts_scroll,
            keywords_scroll,
            from_apps: from_apps.clone(),
        });
        self.refresh_logins();
        self.refresh_search_pane();
        self.refresh_shortcuts_pane();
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

    pub(crate) fn settings_little_archive(&self, index: isize) {
        let Some(a) = usize::try_from(index).ok().and_then(|i| ebrowser_core::settings::LittleWindowArchive::ALL.get(i)) else { return };
        self.ivars().settings.borrow_mut().little_window_archive_after = *a;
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
                Switch::CommandBarSiteColor => s.command_bar_site_color = on,
                Switch::CommandBarCurrentSpaceOnly => s.command_bar_current_space_only = on,
                Switch::StartOnNewTab => s.start_on_new_tab = on,
                Switch::HttpsOnly => s.https_only = on,
                Switch::SplitMiddleClick => s.split_middle_click_adds_pane = on,
                Switch::SplitMorePanes => s.split_more_panes = on,
                Switch::SplitGrid => s.split_grid = on,
                Switch::SplitStacks => s.split_stacks = on,
                Switch::BlockAdsAndTrackers => s.set_block_ads_and_trackers(on),
                Switch::LittleShortcutEverywhere => s.little_window_shortcut_everywhere = on,
                Switch::PersonalFilters => s.personal_filters_enabled = on,
                Switch::KeepInMenuBar => s.keep_in_menu_bar = on,
                Switch::ToolbarFullUrl => s.toolbar_shows_full_url = on,
                Switch::SidebarOnRight => {
                    s.sidebar_side = if on { ebrowser_core::settings::SidebarSide::Right } else { ebrowser_core::settings::SidebarSide::Left }
                }
            }
        }
        self.save_settings();
        if matches!(switch, Switch::MoreFolderIcons | Switch::ShowLoadedTabsInClosedFolders | Switch::FadePinned | Switch::FadeToday | Switch::TidyTabs) {
            // A folder's emoji and Replace Folder show, or go, at once.
            self.reload_sidebar();
        }
        if switch == Switch::KeepInMenuBar {
            self.update_menu_bar_item();
        }
        if switch == Switch::ToolbarFullUrl {
            self.refresh_toolbars();
        }
        if switch == Switch::LittleShortcutEverywhere {
            crate::global_hotkey::set(on);
        }
        if matches!(switch, Switch::BlockAdsAndTrackers | Switch::PersonalFilters) {
            // Open pages block, or stop, from their next load.
            self.update_content_blocking();
        }
        if matches!(switch, Switch::SplitGrid | Switch::SplitStacks) {
            // The split on screen takes its new shape, and its row's menu its layouts.
            self.layout_panes();
            self.reload_sidebar();
        }
        if switch == Switch::SidebarOnRight {
            // The window laid out in a mirror at once (Cra's SidebarSide).
            self.apply_sidebar_layout(false);
            self.layout_panes();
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

    /// The browser Import is set to.
    fn import_source(&self) -> BrowserSource {
        let id = self.ivars().settings_ui.source.borrow().clone();
        let all = browser_import::sources();
        all.iter().find(|s| s.id == id).cloned().unwrap_or_else(|| all[0].clone())
    }

    /// Import ▸ "Import from": another browser.
    pub(crate) fn settings_import_source(&self, sender: &NSPopUpButton) {
        let Some(id) = sender.selectedItem().and_then(|i| crate::ui::mark_of(&i)) else { return };
        *self.ivars().settings_ui.source.borrow_mut() = id;
        if let Some(v) = self.ivars().settings_ui.views.borrow().as_ref() {
            v.import_result.setStringValue(&NSString::from_str(""));
        }
        self.scan_arc();
    }

    /// Looks at the chosen browser's files on a worker thread; the pane says what it found when
    /// it is back, unless another browser was chosen meanwhile.
    fn scan_arc(&self) {
        *self.ivars().settings_ui.scan.borrow_mut() = Some(ArcScan::Looking);
        self.refresh_import_status();
        let home = home_directory();
        let source = self.import_source();
        crate::work::background(move || {
            let scan = scan_source(&source, std::path::Path::new(&home));
            crate::work::on_main(move |app| {
                if *app.ivars().settings_ui.source.borrow() != source.id {
                    return;
                }
                *app.ivars().settings_ui.scan.borrow_mut() = Some(scan);
                app.refresh_import_status();
            });
        });
    }

    /// The pane from what was found and what is chosen: no file is read here.
    fn refresh_import_status(&self) {
        let views = self.ivars().settings_ui.views.borrow();
        let Some(v) = views.as_ref() else { return };
        let source = self.import_source();
        let brings = source.brings();
        let c = self.ivars().settings_ui.choices.get();
        let importing = self.ivars().settings_ui.importing.get();
        let scan = self.ivars().settings_ui.scan.borrow().clone().unwrap_or(ArcScan::Looking);
        let (text, found) = match scan {
            ArcScan::Looking => (format!("Looking for {}…", source.name), false),
            ArcScan::Missing => (format!("{} was not found on this Mac.", source.name), false),
            ArcScan::Found(t) => (t, true),
            ArcScan::Unreadable(e) => (e, true),
        };
        let offered = [brings.spaces, brings.today, brings.archive, brings.passwords, brings.cookies, brings.history, brings.engines];
        let spaces_title = match source.kind {
            SourceKind::Arc => "Spaces, pinned tabs, folders, favorites and link routes",
            SourceKind::Chromium { .. } => "Bookmarks, as a space for each profile",
            _ => "Bookmarks, as a space",
        };
        v.import_boxes[0].setTitle(&NSString::from_str(spaces_title));
        v.import_boxes[1].setTitle(&NSString::from_str(if source.kind == SourceKind::Arc { "Today's tabs" } else { "Open tabs, in Today" }));
        for (i, b) in v.import_boxes.iter().enumerate() {
            b.setHidden(!offered[i]);
            b.setEnabled(!importing && (i != 1 || c[0]));
        }
        let note = match source.kind {
            SourceKind::Arc => "macOS asks for your password to let ebrowser read Arc's saved passwords and cookies. Arc's spaces come in as new spaces next to yours; nothing in Arc changes.".to_string(),
            SourceKind::Chromium { .. } => format!("macOS asks for your password to let ebrowser read {}'s saved passwords and cookies. Quit {} first for its newest tabs. Nothing in it changes.", source.name, source.name),
            SourceKind::Firefox => "Firefox's passwords come in from its own export: about:logins ▸ ⋯ ▸ Export Passwords…, then Passwords from a .csv File… here.".into(),
            SourceKind::Safari => "Nothing in Safari changes. Passwords come in only if Safari's export holds them.".into(),
            SourceKind::BookmarksFile => "Chrome, Edge, Firefox and Safari all export one: look for Export Bookmarks.".into(),
        };
        v.import_note.setStringValue(&NSString::from_str(&note));
        let title = if source.takes_file() { "Choose File…".to_string() } else { format!("Import from {}", source.name) };
        v.import_button.setTitle(&NSString::from_str(&title));
        // Today's tabs come only with the spaces: alone, they are nothing to import.
        let any = (0..7).any(|i| offered[i] && c[i] && i != 1);
        v.import_button.setEnabled(found && !importing && any);
        v.csv_button.setEnabled(!importing);
        v.import_source.setEnabled(!importing);
        v.import_status.setStringValue(&NSString::from_str(&text));
    }

    /// A file for a browser read from its export; None when the panel was cancelled.
    fn pick_import_file(&self, source: &BrowserSource) -> Option<std::path::PathBuf> {
        if let Some(f) = crate::passwords::test_import_file() {
            return Some(f);
        }
        let panel = objc2_app_kit::NSOpenPanel::openPanel(self.mtm());
        panel.setAllowsMultipleSelection(false);
        panel.setCanChooseFiles(true);
        panel.setCanChooseDirectories(source.kind == SourceKind::Safari);
        let (types, message): (&[&str], String) = match source.kind {
            SourceKind::Safari => (&["zip"], "Choose the .zip (or its folder) Safari exported".into()),
            SourceKind::BookmarksFile => (&["html", "htm"], "Choose a bookmarks file".into()),
            _ => (&["csv"], "Choose a passwords .csv file".into()),
        };
        #[allow(deprecated)]
        {
            let types: Vec<Retained<NSString>> = types.iter().map(|t| NSString::from_str(t)).collect();
            panel.setAllowedFileTypes(Some(&objc2_foundation::NSArray::from_retained_slice(&types)));
        }
        panel.setMessage(Some(&NSString::from_str(&message)));
        panel.setPrompt(Some(&NSString::from_str("Import")));
        if panel.runModal() != objc2_app_kit::NSModalResponseOK {
            return None;
        }
        panel.URL().and_then(|u| u.path()).map(|p| std::path::PathBuf::from(p.to_string()))
    }

    /// Import: the browser's files and Keychain secrets are read on a thread of their own, so the
    /// window goes on while macOS asks and the passwords are decrypted; what was read goes into
    /// the sidebar, the Archive and logins.json back on the main thread.
    pub(crate) fn import_from_arc(&self) {
        if self.ivars().settings_ui.importing.get() {
            return;
        }
        let source = self.import_source();
        let file = if source.takes_file() {
            match self.pick_import_file(&source) {
                Some(f) => Some(f),
                None => return,
            }
        } else {
            None
        };
        self.ivars().settings_ui.importing.set(true);
        let want = self.ivars().settings_ui.choices.get();
        let b = source.brings();
        let offered = [b.spaces, b.today, b.archive, b.passwords, b.cookies, b.history, b.engines];
        let want: [bool; 7] = std::array::from_fn(|i| want[i] && offered[i]);
        let [spaces, today, archive, ..] = want;
        if let Some(v) = self.ivars().settings_ui.views.borrow().as_ref() {
            v.import_result.setStringValue(&NSString::from_str(&format!("Importing from {}…", source.name)));
        }
        self.refresh_import_status();
        let home = home_directory();
        let key = self.cached_own_key();
        let started = crate::work::alone("import", move || {
            // Whatever happens here, the main thread hears back, so the Import button comes back.
            let read = std::panic::catch_unwind(move || read_source(&source, std::path::Path::new(&home), file.as_deref(), key, want));
            crate::work::on_main(move |app| match read {
                Ok(read) => app.arc_read(read, spaces, today, archive),
                Err(_) => app.import_failed("The import stopped on an error. Nothing was imported."),
            });
        });
        if !started {
            self.import_failed("The import could not start.");
        }
    }

    /// Passwords from a .csv file (any browser's or password manager's export), onto Default.
    pub(crate) fn import_password_csv(&self) {
        if self.ivars().settings_ui.importing.get() {
            return;
        }
        let file = match crate::passwords::test_import_file() {
            Some(f) => f,
            None => {
                let panel = objc2_app_kit::NSOpenPanel::openPanel(self.mtm());
                panel.setAllowsMultipleSelection(false);
                panel.setCanChooseFiles(true);
                panel.setCanChooseDirectories(false);
                #[allow(deprecated)]
                panel.setAllowedFileTypes(Some(&objc2_foundation::NSArray::from_retained_slice(&[NSString::from_str("csv")])));
                panel.setMessage(Some(&NSString::from_str("Choose a passwords .csv file exported from a browser or password manager")));
                panel.setPrompt(Some(&NSString::from_str("Import")));
                if panel.runModal() != objc2_app_kit::NSModalResponseOK {
                    return;
                }
                match panel.URL().and_then(|u| u.path()) {
                    Some(p) => std::path::PathBuf::from(p.to_string()),
                    None => return,
                }
            }
        };
        let shown = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "the file".into());
        let text = match std::fs::read(&file) {
            Ok(b) => zeroize::Zeroizing::new(String::from_utf8_lossy(&b).into_owned()),
            Err(e) => {
                self.import_failed(&format!("Could not read {shown} ({e})."));
                return;
            }
        };
        let logins = browser_import::password_csv(&text, cookies::chromium_now());
        drop(text);
        if logins.is_empty() {
            self.import_failed(&format!("{shown} holds no web passwords ebrowser can use: it needs url, username and password columns."));
            return;
        }
        self.with_own_key(move |app, key| {
            let r = app.ivars().logins.store.borrow_mut().import(&logins, key, "CSV", None);
            app.save_logins();
            let mut text = format!("Imported from {shown}: {} {}", r.added, plural(r.added, "password", "passwords"));
            if r.kept > 0 {
                text += &format!(" ({} already saved)", r.kept);
            }
            if r.failed > 0 {
                text += &format!("; {} could not be encrypted", r.failed);
            }
            if let Some(v) = app.ivars().settings_ui.views.borrow().as_ref() {
                v.import_result.setStringValue(&NSString::from_str(&(text + ".")));
            }
            app.refresh_logins();
        });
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
        let name = read.name.clone();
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
                    lines.push(format!("{} {} for {}'s.", r.profiles_made, plural(r.profiles_made, "profile", "profiles"), read.name));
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
                    let one = self.ivars().logins.store.borrow_mut().import(&logins, &own, &read.name, profile);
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
        let finish = move |app: &AppDelegate, lines: Vec<String>| {
            app.ivars().settings_ui.importing.set(false);
            let text = format!("Imported from {name}:\n{}", lines.join("\n"));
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
