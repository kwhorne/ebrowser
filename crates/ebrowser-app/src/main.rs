//! ebrowser's macOS app: an AppKit window with Arc's sidebar on the left and a WKWebView page.
//! Decisions live in ebrowser-core; this crate only wires them to AppKit and WebKit.

// The app delegate's define_class! has outgrown the default macro recursion limit.
#![recursion_limit = "256"]

mod air_traffic;
mod content_blocking;
mod global_hotkey;
mod key_ring;
mod picks;
mod shortcuts;
mod keys;
mod library_filter;
mod find_bar;
mod page_view;
mod space_swipe;
mod tab_switcher;
mod secure;
mod settings_more;
mod link_rect;
mod command_bar;
mod cookies;
mod favicons;
mod floating;
mod full_screen;
mod header;
mod toolbar;
mod icon_fetch;
mod drag;
mod library;
mod little;
mod little_menu;
mod folder_glyph;
mod icon_picker;
mod keep_active;
mod owner;
mod passwords;
mod peek;
mod settings;
mod sidebar;
mod split;
mod system;
mod tab_sleep;
mod tidy;
mod broom;
mod ui;
mod work;
mod suggest;
mod page_dialogs;
mod downloads;
mod profiles;
mod icon_sandbox;
mod search_keywords;
mod site_menu;
mod menu_bar;
mod app_icon;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use ebrowser_core::full_screen::FullScreenEvent;
use ebrowser_core::archive::{ArchiveReason, AutoArchiveNotice, HistoryEntry, RankingData};
use ebrowser_core::command_bar::History;
use ebrowser_core::spaces::renamed_title;
use ebrowser_core::store::{self, Loaded};
use ebrowser_core::typed;
use ebrowser_core::windows::{FrameRect, WindowPrefs};
use ebrowser_core::{AppSettings, Id, SidebarDocument, SpaceTheme, Timestamp};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSPopoverDelegate, NSSegmentedControl, NSPopUpButton, 
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSAutoresizingMaskOptions, NSBackingStoreType,
    NSBox, NSButton, NSControl, NSControlTextEditingDelegate, NSEventModifierFlags, NSPasteboard, NSPasteboardTypeString,
    NSTextFieldDelegate, NSTextView, NSFocusRingType, NSMenu, NSMenuDelegate, NSMenuItem, NSTableColumn, NSTableView,
    NSTableViewDataSource, NSTableViewDelegate, NSScrollView, NSTextField, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow, NSWindowDelegate,
    NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2::Message;
use objc2_foundation::{NSArray, NSObjectNSKeyValueObserverRegistration, NSKeyValueObservingOptions, NSNotification, NSString, NSURL, NSURLRequest};
use objc2_web_kit::{
    WKDownloadDelegate, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate, WKUIDelegate, WKWebView, WKWebViewConfiguration, WKWindowFeatures,
};

use command_bar::{BarMode, BarState};
use sidebar::{DOCK_HEIGHT, RowTarget};
use ui::{FlippedView, GradientView, ScrimView, add_item, rect, submenu};

/// Room for the traffic lights above the sidebar's contents.
const TITLEBAR_INSET: f64 = 38.0;
/// The sidebar's address field and its gap, above the list.
const ADDRESS_ROW: f64 = 44.0;
/// The gap around the page, where the space's colour shows.
pub(crate) const PAGE_INSET: f64 = 8.0;
const NEW_TAB_URL: &str = "about:blank";

pub(crate) fn data_folder() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/Application Support/ebrowser")
}

fn home_directory() -> String {
    std::env::var("HOME").unwrap_or_default()
}

/// Arc's View ▸ Show Toolbar (`topBarURLEnabled` in its preferences, Cra's
/// ArcImporter.showsToolbar); None without Arc or without the key. Read from the file under
/// $HOME, so a test copy's home answers instead of this Mac's Arc.
fn arc_shows_toolbar() -> Option<bool> {
    let path = PathBuf::from(home_directory()).join("Library/Preferences/company.thebrowser.Browser.plist");
    let bytes = std::fs::read(path).ok()?;
    let data = objc2_foundation::NSData::with_bytes(&bytes);
    let list = unsafe {
        objc2_foundation::NSPropertyListSerialization::propertyListWithData_options_format_error(
            &data,
            objc2_foundation::NSPropertyListMutabilityOptions::Immutable,
            std::ptr::null_mut(),
        )
    }
    .ok()?;
    let dict = list.downcast::<objc2_foundation::NSDictionary>().ok()?;
    let value = dict.objectForKey(&NSString::from_str("topBarURLEnabled"))?;
    value.downcast::<objc2_foundation::NSNumber>().ok().map(|n| n.boolValue())
}

#[derive(Default)]
struct Ivars {
    sidebar_path: RefCell<PathBuf>,
    doc: RefCell<Option<SidebarDocument>>,
    settings: RefCell<AppSettings>,
    prefs: RefCell<WindowPrefs>,
    archive: RefCell<ebrowser_core::archive::Archive>,
    /// This window's entry in windows.json.
    window_id: Cell<Option<Id>>,
    /// The focused space.
    space: Cell<Option<Id>>,
    /// A menu is open (a row's, a space's, the menu bar's). Rebuilding the sidebar then would take
    /// away the view a context menu belongs to, and AppKit closes the menu; it waits until the
    /// menu closes, and `sidebar_stale` says one is owed.
    menu_open: Cell<bool>,
    sidebar_stale: Cell<bool>,
    selected: Cell<Option<Id>>,
    window: RefCell<Option<Retained<NSWindow>>>,
    material: RefCell<Option<Retained<NSVisualEffectView>>>,
    gradient: RefCell<Option<Retained<GradientView>>>,
    sidebar: RefCell<Option<Retained<FlippedView>>>,
    sidebar_scroll: RefCell<Option<Retained<NSScrollView>>>,
    sidebar_list: RefCell<Option<Retained<FlippedView>>>,
    dock: RefCell<Option<Retained<FlippedView>>>,
    page_area: RefCell<Option<Retained<NSView>>>,
    address_box: RefCell<Option<Retained<NSBox>>>,
    address: RefCell<Option<Retained<NSTextField>>>,
    /// The site menu's sliders at the end of the address field.
    site_button: RefCell<Option<Retained<objc2_app_kit::NSButton>>>,
    /// The sidebar's rows as laid out, and the views made for those in view.
    sidebar_rows: RefCell<crate::sidebar::SidebarRows>,
    pages: RefCell<HashMap<Id, Retained<WKWebView>>>,
    /// Tab sleeping: when pages went out of sight, and the lists of those put to sleep.
    sleep: tab_sleep::SleepState,
    /// Tidy Tabs: what each space's last run saw, and the runs waiting for the model.
    tidy: tidy::TidyState,
    /// Folders and groups taken away whole, as they were, for ⇧⌘T and ⌘Z (Cra's closedGroups). In
    /// memory only.
    closed_groups: RefCell<ebrowser_core::reopen_group::Records>,
    /// The tabs the window showed before the one on screen, newest first: where a close goes back
    /// to (Cra's ShownTabs, #1443). In memory only.
    shown_tabs: RefCell<ebrowser_core::close_successor::ShownTabs<Id>>,
    /// The sites allowed the camera or microphone until the app quits.
    granted: RefCell<ebrowser_core::permission::Granted>,
    /// Favorites ⌘W deselected whose pages run on (#740): a close doesn't go back to them until
    /// they're picked again. In memory only.
    favorites_closed: RefCell<std::collections::HashSet<Id>>,
    /// Each profile's WebKit store, made once.
    data_stores: RefCell<std::collections::HashMap<Id, Retained<objc2_web_kit::WKWebsiteDataStore>>>,
    /// This run's downloads, newest last.
    downloads: RefCell<Vec<downloads::Download>>,
    /// Finished downloads, as downloads.json keeps them.
    download_entries: RefCell<Vec<ebrowser_core::downloads::Entry>>,
    next_download: Cell<u64>,
    /// The search engines with a keyword ("yt"), as search_engines.json keeps them.
    search_engines: RefCell<ebrowser_core::search_engines::SearchEngines>,
    /// The favorite Remove Favorite took off last, for ⌘Z (Cra #806). In memory only.
    removed_favorite: RefCell<Option<ebrowser_core::remove_favorite::RemovedFavorite>>,
    /// Pages whose title is observed (attach_page), until retire_page lets them go.
    watched_pages: RefCell<Vec<Retained<WKWebView>>>,
    history: RefCell<History>,
    ranking: RefCell<RankingData>,
    /// The command bar while it is open: the dimmed window, the panel, its field and rows.
    bar: RefCell<Option<Retained<ScrimView>>>,
    bar_panel: RefCell<Option<Retained<FlippedView>>>,
    bar_field: RefCell<Option<Retained<NSTextField>>>,
    bar_rows: RefCell<Option<Retained<FlippedView>>>,
    bar_state: RefCell<BarState>,
    favicons: favicons::FaviconCache,
    icon_queue: RefCell<ebrowser_core::favicon::SiteIconQueue>,
    icon_pump_queued: Cell<bool>,
    library: RefCell<library::LibraryState>,
    library_views: RefCell<Option<library::LibraryViews>>,
    toast: RefCell<Option<(Retained<NSButton>, Option<library::ToastAction>)>>,
    toast_generation: Cell<u64>,
    auto_archive_notice: RefCell<AutoArchiveNotice>,
    /// While a count waits with ebrowser in front: the first key, click, scroll or move there
    /// means someone is back (Cra's autoArchiveReturnMonitor).
    auto_archive_return: RefCell<Option<Retained<AnyObject>>>,
    /// Always use secure connections: the plain-http address each page was sent to https for,
    /// while that load is under way, and the hosts let through over http this session.
    https_pending: RefCell<HashMap<usize, String>>,
    http_allowed: RefCell<std::collections::HashSet<String>>,
    /// Settings ▸ Privacy ▸ Clear browsing data's time range, and Settings ▸ Icon's preview and
    /// default button.
    clear_range: Cell<usize>,
    /// Find in page: each window's bar (⌘F).
    find: find_bar::FindIvars,
    switcher: tab_switcher::SwitcherIvars,
    icon_views: RefCell<Option<(Retained<objc2_app_kit::NSImageView>, Retained<NSButton>)>>,
    /// Settings ▸ Icon's Mark and Background.
    icon_popups: RefCell<Option<(Retained<NSPopUpButton>, Retained<NSPopUpButton>)>>,
    /// The icon set last, None for the app's own.
    icon_shown: RefCell<Option<Retained<objc2_app_kit::NSImage>>>,
    /// Settings ▸ Privacy's My filters: the text and the line that counts its rules.
    filter_views: RefCell<Option<(Retained<NSTextView>, Retained<NSTextField>)>>,
    /// Settings ▸ Advanced ▸ Keep ebrowser in the menu bar.
    menu_bar: menu_bar::MenuBarState,
    /// Rows dragged in the sidebar and its edge dragged to resize it.
    drag: drag::DragIvars,
    split: split::SplitIvars,
    float: floating::FloatIvars,
    peek: peek::PeekIvars,
    little: little::LittleIvars,
    /// A Little Window's "Open in" menu while it is open.
    little_menu: little_menu::MenuIvars,
    icon_picker: icon_picker::PickerIvars,
    /// The sidebar header's button: what Change Space Icon… hangs its picker from.
    space_header: RefCell<Option<Retained<NSButton>>>,
    /// Whether each folder's glyph was last drawn open, so a rebuilt row turns it.
    folder_glyphs: RefCell<std::collections::HashMap<Id, bool>>,
    /// Tabs picked with ⌘/⇧-click (Cra's multiSelection).
    picks: RefCell<ebrowser_core::picks::Picks>,
    /// Settings ▸ Shortcuts: the menu bar's commands and keybindings.json.
    shortcuts: shortcuts::ShortcutState,
    keys: keys::KeyState,
    /// Each folder row's glyph as last built, to redraw it in place.
    folder_glyph_views: RefCell<std::collections::HashMap<Id, Retained<folder_glyph::FolderGlyph>>>,
    logins: passwords::LoginIvars,
    blocking: content_blocking::BlockingIvars,
    key_ring: key_ring::KeyRingIvars,
    settings_ui: settings::SettingsIvars,
    /// Links from other apps, and the default browser.
    links: system::LinkIvars,
    /// macOS full screen.
    full: full_screen::FullScreenIvars,
    header: header::HeaderIvars,
    toolbar: toolbar::ToolbarIvars,
    auto_hide: toolbar::AutoHideIvars,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBAppDelegate"]
    #[ivars = Ivars]
    struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _notification: &NSNotification) {
            self.apply_app_icon();
            // Before the pages load: the lists the last run compiled, then today's.
            self.start_content_blocking();
            self.launch();
            self.start_tab_sleep();
            // Settings ▸ Advanced ▸ Keep ebrowser in the menu bar.
            self.update_menu_bar_item();
            // Links another app opened to start ebrowser come now that there is a window.
            self.ready_for_links();
        }

        /// Web links other apps open, with ebrowser as the default browser.
        #[unsafe(method(application:openURLs:))]
        fn open_urls(&self, _app: &NSApplication, urls: &NSArray<NSURL>) {
            let urls: Vec<String> = urls.iter().filter_map(|u| u.absoluteString()).map(|s| s.to_string()).collect();
            self.links_from_other_app(urls);
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window_closed(&self, _app: &NSApplication) -> bool {
            // In the menu bar, closing the window leaves ebrowser there.
            !self.ivars().settings.borrow().keep_in_menu_bar
        }

        /// ⌘Q with Keep ebrowser in the menu bar on: the windows go away, ebrowser stays.
        #[unsafe(method(applicationShouldTerminate:))]
        fn should_terminate(&self, _app: &NSApplication) -> objc2_app_kit::NSApplicationTerminateReply {
            if self.quit_outcome() == ebrowser_core::menu_bar::QuitOutcome::StayInMenuBar {
                self.stay_in_menu_bar();
                objc2_app_kit::NSApplicationTerminateReply::TerminateCancel
            } else {
                objc2_app_kit::NSApplicationTerminateReply::TerminateNow
            }
        }


        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            // A copied password still on the clipboard goes too: no timer runs after this.
            self.forget_revealed(true);
            self.save();
            self.save_windows();
            // Files are written on the disk thread: the last of them before the process ends.
            if !work::finish_disk(std::time::Duration::from_secs(10)) {
                eprintln!("ebrowser: quit before every file was written");
            }
        }

        /// Coming back to the app is when Arc's archive pass catches up with idle Today tabs.
        /// A click on the Dock icon with no window open brings the browser window back.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn should_handle_reopen(&self, _app: &NSApplication, visible: bool) -> bool {
            if !visible {
                self.show_main_window();
            }
            true
        }

        #[unsafe(method(applicationDidResignActive:))]
        fn did_resign_active(&self, _notification: &NSNotification) {
            self.update_edge_watch();
            self.switcher_cancel();
        }

        #[unsafe(method(applicationDidBecomeActive:))]
        fn did_become_active(&self, _notification: &NSNotification) {
            self.update_edge_watch();
            // The default browser may have changed in System Settings meanwhile.
            self.refresh_default_browser();
            if self.ivars().doc.borrow().is_some() {
                let archived = self.auto_archive();
                if archived > 0 {
                    self.reload_sidebar();
                }
                self.note_auto_archived(archived);
            }
            // Coming to ebrowser counts as being back.
            self.show_auto_archive_notice(true);
        }
    }

    unsafe impl NSWindowDelegate for AppDelegate {
        /// Minimized, the window isn't shown: the watch on its left edge stops, and starts again
        /// when it comes back.
        #[unsafe(method(windowWillEnterFullScreen:))]
        fn window_will_enter_full_screen(&self, note: &NSNotification) {
            self.full_screen_note(note, FullScreenEvent::WillEnter);
        }

        #[unsafe(method(windowDidEnterFullScreen:))]
        fn window_did_enter_full_screen(&self, note: &NSNotification) {
            self.full_screen_note(note, FullScreenEvent::DidEnter);
        }

        #[unsafe(method(windowDidFailToEnterFullScreen:))]
        fn window_did_fail_to_enter_full_screen(&self, window: &NSWindow) {
            self.window_full_screen(window, FullScreenEvent::DidFailToEnter);
        }

        #[unsafe(method(windowWillExitFullScreen:))]
        fn window_will_exit_full_screen(&self, note: &NSNotification) {
            self.full_screen_note(note, FullScreenEvent::WillExit);
        }

        #[unsafe(method(windowDidExitFullScreen:))]
        fn window_did_exit_full_screen(&self, note: &NSNotification) {
            self.full_screen_note(note, FullScreenEvent::DidExit);
        }

        #[unsafe(method(windowDidFailToExitFullScreen:))]
        fn window_did_fail_to_exit_full_screen(&self, window: &NSWindow) {
            self.window_full_screen(window, FullScreenEvent::DidFailToExit);
        }

        /// A window lost the keys: a Little Window's "Open in" menu closes, as a click elsewhere
        /// closes Arc's.
        /// AppKit lays the title bar out again as the window resizes: a right-hand sidebar's
        /// window buttons go back to it.
        #[unsafe(method(windowDidResize:))]
        fn window_did_resize(&self, _note: &NSNotification) {
            if self.sidebar_on_right() {
                self.place_window_buttons();
            }
        }

        #[unsafe(method(windowDidResignKey:))]
        fn window_did_resign_key(&self, notification: &NSNotification) {
            if let Some(window) = notification.object().and_then(|o| o.downcast::<objc2_app_kit::NSWindow>().ok()) {
                self.little_menu_resigned(&window);
                self.little_left(&window);
            }
        }

        #[unsafe(method(windowShouldClose:))]
        fn window_should_close_action(&self, window: &NSWindow) -> bool {
            self.window_should_close(window)
        }

        #[unsafe(method(windowDidMiniaturize:))]
        fn window_did_miniaturize(&self, _note: &NSNotification) {
            self.update_edge_watch();
        }

        #[unsafe(method(windowDidDeminiaturize:))]
        fn window_did_deminiaturize(&self, _note: &NSNotification) {
            self.update_edge_watch();
        }

        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, notification: &NSNotification) {
            let window = notification.object().and_then(|o| o.downcast::<NSWindow>().ok());
            if window.as_ref().is_some_and(|w| self.little_window_closed(w)) {
                return;
            }
            // Settings closed: a shown password hides, and the next Show or Copy asks again.
            // A copy stays on the clipboard until its timer: it was copied to be pasted.
            if window.as_ref().is_some_and(|w| self.is_settings_window(w)) {
                self.forget_revealed(false);
                return;
            }
            let main = window.as_ref().is_some_and(|w| self.ivars().window.borrow().as_ref().is_some_and(|m| m == w));
            if main {
                // Nothing to show it over while it is closed.
                self.close_peek(false);
                self.dismiss_save_prompt();
                self.close_command_bar();
                self.watch_edge(false);
            }
            self.save_windows();
        }
    }

    unsafe impl NSControlTextEditingDelegate for AppDelegate {
        /// The command bar's text changed.
        #[unsafe(method(controlTextDidChange:))]
        fn control_text_did_change(&self, notification: &NSNotification) {
            let field = notification.object().and_then(|o| o.downcast::<NSTextField>().ok());
            if let Some(f) = field.as_ref().filter(|f| self.is_find_field(f)) {
                self.find_typed(f);
            } else if field.as_ref().is_some_and(|f| self.is_icon_picker_field(f)) {
                self.icon_picker_typed();
            } else if field.as_ref().is_some_and(|f| self.is_little_menu_field(f)) {
                self.little_menu_typed();
            } else if field.is_some_and(|f| self.is_library_search(&f)) {
                self.library_search_changed();
            } else {
                self.command_bar_typed();
            }
        }

        /// The command bar's keys: ↑ ↓ move, Return opens, Esc closes, Tab takes the completion.
        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, control: &NSControl, text_view: &NSTextView, command: Sel) -> bool {
            if let Some(f) = control.downcast_ref::<NSTextField>().filter(|f| self.is_find_field(f)) {
                self.find_key(f, command)
            } else if control.downcast_ref::<NSTextField>().is_some_and(|f| self.is_icon_picker_field(f)) {
                self.icon_picker_key(command)
            } else if control.downcast_ref::<NSTextField>().is_some_and(|f| self.is_little_menu_field(f)) {
                self.little_menu_key(command)
            } else if control.downcast_ref::<NSTextField>().is_some_and(|f| self.is_library_search(f)) {
                // Esc in the Library's search leaves the Library.
                let esc = command == sel!(cancelOperation:);
                if esc {
                    self.close_library();
                }
                esc
            } else if command == sel!(moveUp:) {
                self.move_bar_selection(-1);
                true
            } else if command == sel!(moveDown:) {
                self.move_bar_selection(1);
                true
            } else if command == sel!(insertNewline:) {
                let selected = self.ivars().bar_state.borrow().selected;
                self.run_bar_row(selected);
                true
            } else if command == sel!(cancelOperation:) {
                // In a scope, Esc returns the bar to how it opened (Arc).
                if !self.escape_bar_scope() {
                    self.close_command_bar();
                }
                true
            } else if command == sel!(deleteBackward:) {
                // Backspace on the empty field leaves the scope.
                self.leave_bar_scope()
            } else if command == sel!(insertTab:) && self.enter_bar_scope() {
                // Tab on text that offers a site or "%": the bar searches there.
                true
            } else if command == sel!(insertTab:) {
                let end = text_view.string().length();
                text_view.setSelectedRange(objc2_foundation::NSRange::new(end, 0));
                // The completion taken is what is typed now: list for it, not for the address shown.
                self.ivars().bar_state.borrow_mut().showing_address = false;
                let text = text_view.string().to_string();
                self.refresh_command_bar(&text);
                true
            } else {
                false
            }
        }
    }

    unsafe impl NSTextFieldDelegate for AppDelegate {}

    unsafe impl NSPopoverDelegate for AppDelegate {
        /// The space icon picker closed: a click elsewhere, or Esc in it.
        #[unsafe(method(popoverDidClose:))]
        fn popover_did_close(&self, notification: &NSNotification) {
            if let Some(popover) = notification.object().and_then(|o| o.downcast::<objc2_app_kit::NSPopover>().ok()) {
                self.icon_picker_closed(&popover);
            }
        }
    }

    unsafe impl NSTableViewDataSource for AppDelegate {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn number_of_rows(&self, _table: &NSTableView) -> isize {
            self.ivars().library.borrow().rows.len() as isize
        }
    }

    unsafe impl NSTableViewDelegate for AppDelegate {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for_row(&self, _table: &NSTableView, _column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
            self.library_row_view(row)
        }

        #[unsafe(method(tableView:heightOfRow:))]
        fn height_of_row(&self, _table: &NSTableView, row: isize) -> f64 {
            self.library_row_height(row)
        }
    }

    unsafe impl NSMenuDelegate for AppDelegate {
        /// The Library's right-click menu, for the row clicked.
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            self.fill_library_menu(menu);
        }
    }

    unsafe impl WKNavigationDelegate for AppDelegate {
        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.page_changed(web_view);
            self.find_page_committed(web_view);
            // A sign-in sent from this page: the page it led to asks to save it.
            self.offer_pending(web_view);
            if let Some(i) = self.is_little_page(web_view) {
                self.refresh_little_bar(i);
            }
        }

        /// A link clicked in a tab: into a Peek or a Little Window when Cra's rules say so.
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_policy(&self, web_view: &WKWebView, action: &WKNavigationAction, handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            let policy = if unsafe { action.shouldPerformDownload() } {
                WKNavigationActionPolicy::Download
            } else if self.link_goes_elsewhere(web_view, action) {
                WKNavigationActionPolicy::Cancel
            } else if let Some(secure) = self.secure_upgrade(web_view, action) {
                // Over https instead (Settings ▸ Privacy ▸ Always use secure connections).
                crate::load(web_view, &secure);
                WKNavigationActionPolicy::Cancel
            } else {
                WKNavigationActionPolicy::Allow
            };
            handler.call((policy,));
        }

        /// A response marked as an attachment, or one WebKit can't show, is saved (Cra).
        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(
            &self,
            _web_view: &WKWebView,
            response: &objc2_web_kit::WKNavigationResponse,
            handler: &block2::DynBlock<dyn Fn(objc2_web_kit::WKNavigationResponsePolicy)>,
        ) {
            let answer = unsafe { response.response() };
            let disposition = answer
                .downcast_ref::<objc2_foundation::NSHTTPURLResponse>()
                .and_then(|h| h.valueForHTTPHeaderField(&NSString::from_str("Content-Disposition")))
                .map(|d| d.to_string());
            let saves = ebrowser_core::downloads::saves(disposition.as_deref(), unsafe { response.canShowMIMEType() });
            handler.call((if saves { objc2_web_kit::WKNavigationResponsePolicy::Download } else { objc2_web_kit::WKNavigationResponsePolicy::Allow },));
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_became_download(&self, _web_view: &WKWebView, _action: &WKNavigationAction, download: &objc2_web_kit::WKDownload) {
            self.adopt_download(download);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_became_download(&self, _web_view: &WKWebView, _response: &objc2_web_kit::WKNavigationResponse, download: &objc2_web_kit::WKDownload) {
            self.adopt_download(download);
        }

        /// A page sent to https that wouldn't load over it: Cra's warning before the plain-http site.
        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>, error: &objc2_foundation::NSError) {
            self.secure_load_failed(web_view, error);
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.ivars().https_pending.borrow_mut().remove(&(web_view as *const WKWebView as usize));
            self.find_page_loaded(web_view);
            self.page_changed(web_view);
            if let Some(i) = self.is_little_page(web_view) {
                self.refresh_little_bar(i);
            }
            self.record_visit(web_view);
            let tab = self.ivars().pages.borrow().iter().find(|(_, p)| &***p == web_view).map(|(id, _)| *id);
            if let Some(tab) = tab {
                self.load_page_icon(web_view, tab);
            }
        }
    }

    unsafe impl WKDownloadDelegate for AppDelegate {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn download_destination_for(
            &self,
            download: &objc2_web_kit::WKDownload,
            response: &objc2_foundation::NSURLResponse,
            suggested: &NSString,
            handler: &block2::DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            self.download_destination(download, response, suggested, handler.copy());
        }

        #[unsafe(method(downloadDidFinish:))]
        fn download_did_finish(&self, download: &objc2_web_kit::WKDownload) {
            self.download_finished(download, ebrowser_core::downloads::DownloadState::Complete);
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn download_did_fail(&self, download: &objc2_web_kit::WKDownload, error: &objc2_foundation::NSError, _resume: Option<&objc2_foundation::NSData>) {
            self.download_failed(download, error);
        }
    }

    unsafe impl WKUIDelegate for AppDelegate {
        /// A link with target=_blank or window.open: a new tab beside the page, as in Arc.
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_web_view(
            &self,
            web_view: &WKWebView,
            configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            self.new_window_page(web_view, configuration, action)
        }

        #[unsafe(method(webViewDidClose:))]
        fn web_view_did_close(&self, web_view: &WKWebView) {
            self.page_closed_itself(web_view);
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn run_alert(&self, web_view: &WKWebView, message: &NSString, frame: &objc2_web_kit::WKFrameInfo, handler: &block2::DynBlock<dyn Fn()>) {
            self.js_alert(web_view, message, frame, handler.copy());
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn run_confirm(&self, web_view: &WKWebView, message: &NSString, frame: &objc2_web_kit::WKFrameInfo, handler: &block2::DynBlock<dyn Fn(objc2::runtime::Bool)>) {
            self.js_confirm(web_view, message, frame, handler.copy());
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn run_prompt(
            &self,
            web_view: &WKWebView,
            prompt: &NSString,
            default_text: Option<&NSString>,
            frame: &objc2_web_kit::WKFrameInfo,
            handler: &block2::DynBlock<dyn Fn(*mut NSString)>,
        ) {
            self.js_prompt(web_view, prompt, default_text, frame, handler.copy());
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn run_open_panel(
            &self,
            web_view: &WKWebView,
            parameters: &objc2_web_kit::WKOpenPanelParameters,
            _frame: &objc2_web_kit::WKFrameInfo,
            handler: &block2::DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            self.open_panel(web_view, parameters, handler.copy());
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn request_media_capture(
            &self,
            web_view: &WKWebView,
            origin: &objc2_web_kit::WKSecurityOrigin,
            _frame: &objc2_web_kit::WKFrameInfo,
            kind: objc2_web_kit::WKMediaCaptureType,
            handler: &block2::DynBlock<dyn Fn(objc2_web_kit::WKPermissionDecision)>,
        ) {
            self.media_capture(web_view, origin, kind, handler.copy());
        }
    }

    impl AppDelegate {
        /// A page's title changed (key-value observing, attach_page). WebKit often has it only
        /// after the navigation finished, and pages change it as they go (unread counts).
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(&self, key_path: Option<&NSString>, object: Option<&AnyObject>, _change: Option<&AnyObject>, _context: *mut std::ffi::c_void) {
            let Some(page) = object.and_then(|o| o.downcast_ref::<WKWebView>()) else { return };
            match key_path.map(|k| k.to_string()).as_deref() {
                Some("title") => self.title_changed(page),
                // A page that moves itself (history.pushState, a sign-in that routes in script)
                // changes its address without a navigation: the tab, the field and the bars follow.
                Some("URL") => self.url_changed(page),
                Some("fullscreenState") => self.page_full_screen_changed(page),
                // The toolbar's ↻ is an ✕ while the page loads.
                Some("loading") => {
                    if !unsafe { page.isLoading() } {
                        self.sample_toolbar_colour(page);
                    }
                    self.refresh_toolbars();
                }
                // ← and → as WebKit's list changes: it can come after the load ends.
                Some("canGoBack" | "canGoForward") => {
                    self.refresh_toolbars();
                    self.refresh_sidebar_header(&self.palette());
                }
                _ => {}
            }
        }

        #[unsafe(method(addressEntered:))]
        fn address_entered(&self, sender: &NSTextField) {
            let text = sender.stringValue().to_string();
            if text.trim().is_empty() {
                return;
            }
            let engine = self.search_engine();
            let url = typed::destination(&text, engine, &home_directory());
            match self.ivars().selected.get() {
                Some(id) => self.navigate(id, &url),
                None => self.open_tab(&url),
            }
        }

        #[unsafe(method(rowClicked:))]
        fn row_clicked(&self, sender: &NSButton) {
            match RowTarget::of(sender) {
                Some(RowTarget::NewTab) => self.open_command_bar(BarMode::NewTab),
                Some(RowTarget::Item(id)) => {
                    // ⌘-click picks a tab, ⇧-click the run of tabs to it (Cra's pick).
                    let flags = objc2_app_kit::NSEvent::modifierFlags_class();
                    let range = flags.contains(objc2_app_kit::NSEventModifierFlags::Shift);
                    let toggle = flags.contains(objc2_app_kit::NSEventModifierFlags::Command);
                    if (range || toggle) && self.with_doc(|d| d.item(id).is_some_and(|i| i.is_tab())) {
                        self.pick_row(id, range);
                    } else {
                        self.ivars().picks.borrow_mut().clear(Some(id));
                        self.open_row(id);
                    }
                }
                None => {}
            }
        }

        #[unsafe(method(settingsShortcutSearch:))]
        fn settings_shortcut_search(&self, sender: &objc2_app_kit::NSSearchField) {
            self.shortcut_search(&sender.stringValue().to_string());
        }

        #[unsafe(method(settingsRecordShortcut:))]
        fn settings_record_shortcut(&self, sender: &AnyObject) {
            self.record_shortcut(sender);
        }

        #[unsafe(method(settingsAddShortcut:))]
        fn settings_add_shortcut(&self, sender: &AnyObject) {
            self.add_shortcut(sender);
        }

        #[unsafe(method(settingsShortcutPriority:))]
        fn settings_shortcut_priority(&self, sender: &AnyObject) {
            self.shortcut_priority(sender);
        }

        #[unsafe(method(settingsResetShortcut:))]
        fn settings_reset_shortcut(&self, sender: &AnyObject) {
            self.reset_shortcut(sender);
        }

        #[unsafe(method(copyPickedLinks:))]
        fn copy_picked_links(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender) {
                self.copy_picks(id);
            }
        }

        #[unsafe(method(splitPicked:))]
        fn split_picked(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender) {
                self.split_picks(id);
            }
        }

        #[unsafe(method(movePickedToSpace:))]
        fn move_picked_to_space(&self, sender: &NSMenuItem) {
            let mark = ui::mark_of(sender).unwrap_or_default();
            let mut parts = mark.split(' ').filter_map(|s| s.parse::<Id>().ok());
            if let (Some(id), Some(space)) = (parts.next(), parts.next()) {
                self.move_picks_to_space(id, space);
            }
        }

        #[unsafe(method(newFolderWithPicks:))]
        fn new_folder_with_picks(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender) {
                self.folder_picks(id);
            }
        }

        /// ⌃Space.
        #[unsafe(method(revealTab:))]
        fn reveal_tab(&self, _sender: Option<&AnyObject>) {
            self.reveal_current_tab();
        }

        #[unsafe(method(sharePicked:))]
        fn share_picked(&self, sender: &AnyObject) {
            if let Some(id) = ui::marked_id(sender) {
                self.share_picks(id);
            }
        }

        #[unsafe(method(mutePicked:))]
        fn mute_picked(&self, sender: &AnyObject) {
            if let Some(id) = ui::marked_id(sender) {
                self.mute_picks(id);
            }
        }

        #[unsafe(method(duplicatePicked:))]
        fn duplicate_picked(&self, sender: &AnyObject) {
            if let Some(id) = ui::marked_id(sender) {
                self.duplicate_picks(id);
            }
        }

        #[unsafe(method(archivePicked:))]
        fn archive_picked(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender) {
                self.archive_picks(id);
            }
        }

        #[unsafe(method(togglePinnedSection:))]
        fn toggle_pinned_section(&self, _sender: Option<&AnyObject>) {
            if let Some(space) = self.ivars().space.get() {
                self.ivars().prefs.borrow_mut().toggle_pinned_collapsed(space);
                self.reload_sidebar();
            }
        }

        #[unsafe(method(togglePinRow:))]
        fn toggle_pin_row(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender) {
                self.toggle_pinned(id);
            }
        }

        #[unsafe(method(removeFavoriteRow:))]
        fn remove_favorite_row(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender) {
                self.remove_favorite(id);
            }
        }

        #[unsafe(method(unfavoriteRow:))]
        fn unfavorite_row(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender)
                && self.with_doc(|d| d.unfavorite_to_pinned(id))
            {
                self.save();
                self.reload_sidebar();
            }
        }

        #[unsafe(method(tidyToday:))]
        fn tidy_today_action(&self, sender: &AnyObject) {
            if let Some(space) = ui::marked_id(sender) {
                self.tidy_space(space);
            }
        }

        #[unsafe(method(moveRowToFolder:))]
        fn move_row_to_folder_action(&self, sender: &NSMenuItem) {
            let Some(mark) = ui::mark_of(sender) else { return };
            let mut ids = mark.split(' ').filter_map(|s| s.parse::<Id>().ok());
            if let (Some(tab), Some(folder)) = (ids.next(), ids.next()) {
                self.move_row_to_folder(tab, folder);
            }
        }

        #[unsafe(method(newFolderWithRow:))]
        fn new_folder_with_row_action(&self, sender: &NSMenuItem) {
            if let Some(tab) = ui::marked_id(sender) {
                self.new_folder_with_row(tab);
            }
        }

        #[unsafe(method(favoriteRow:))]
        fn favorite_row(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender) {
                self.add_to_favorites(id);
            }
        }

        #[unsafe(method(closeRow:))]
        fn close_row(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender).and_then(|id| self.with_doc(|d| d.tab_for_row(id))) {
                self.close(id);
            }
        }

        #[unsafe(method(unloadRow:))]
        fn unload_row(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender).and_then(|id| self.with_doc(|d| d.tab_for_row(id))) {
                self.unload_tab(id);
            }
        }

        #[unsafe(method(renameRow:))]
        fn rename_row(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender) {
                self.rename_folder(id);
            }
        }

        #[unsafe(method(deleteRow:))]
        fn delete_row(&self, sender: &NSMenuItem) {
            let Some(id) = ui::marked_id(sender) else { return };
            self.forget_tidy_undo();
            // Read before its tabs go, so ⇧⌘T and ⌘Z can build it again (Cra #1207).
            let record = self.with_doc(|d| {
                let prefs = self.ivars().prefs.borrow();
                ebrowser_core::reopen_group::closing(d, id, true, |f| prefs.is_expanded(f))
            });
            if let Some(record) = record {
                self.ivars().closed_groups.borrow_mut().keep(record);
            }
            let gone: Vec<Id> = self.with_doc(|d| d.tabs_under(id).iter().map(|t| t.id).collect());
            {
                let mut archive = self.ivars().archive.borrow_mut();
                self.with_doc(|d| d.delete_folder(id, &mut archive, Timestamp::now()));
            }
            self.forget_pages(&gone);
            // The Archive first: cut short between the two, a tab is at worst in both, never in neither.
            self.save_archive();
            self.save();
            if self.ivars().selected.get().is_some_and(|s| gone.contains(&s)) {
                self.show_no_tab();
            } else {
                self.reload_sidebar();
            }
        }

        /// ⌘D on the tab shown.
        #[unsafe(method(togglePin:))]
        fn toggle_pin(&self, _sender: Option<&AnyObject>) {
            if let Some(id) = self.ivars().selected.get() {
                self.toggle_pinned(id);
            }
        }

        #[unsafe(method(addFavorite:))]
        fn add_favorite(&self, _sender: Option<&AnyObject>) {
            if let Some(id) = self.ivars().selected.get() {
                self.add_to_favorites(id);
            }
        }

        #[unsafe(method(newFolder:))]
        fn new_folder(&self, _sender: Option<&AnyObject>) {
            let Some(space) = self.ivars().space.get() else { return };
            let Some(answer) = ui::ask(self.mtm(), "New Folder", "The folder goes at the top of Pinned.", "Create", &[("Name", "New Folder")])
            else {
                return;
            };
            let name = if answer[0].is_empty() { "New Folder".to_string() } else { answer[0].clone() };
            let folder = self.with_doc(|d| {
                let pinned = d.space(space)?.pinned_container_id;
                d.create_folder(&name, pinned, Some(0))
            });
            if let Some(f) = folder {
                // Opened, and Pinned too, so the new folder is in sight (Cra's createFolder).
                let item = self.with_doc(|d| d.item(f).cloned());
                let mut prefs = self.ivars().prefs.borrow_mut();
                if let Some(item) = item {
                    prefs.set_expanded(&item, true);
                }
                prefs.collapsed_pinned_spaces.remove(&space);
            }
            self.save();
            self.reload_sidebar();
        }

        /// ⌘T: the command bar, for a new tab.
        #[unsafe(method(newTab:))]
        fn new_tab(&self, _sender: Option<&AnyObject>) {
            // In a Little Window, its own bar, as ⌘L (Cra's CommandBarOpening).
            if let Some(i) = self.key_little() {
                self.edit_little_address(i);
                return;
            }
            self.open_command_bar(BarMode::NewTab);
        }

        /// ⇧⌘L: the Library, or away.
        #[unsafe(method(openLibrary:))]
        fn open_library(&self, _sender: Option<&AnyObject>) {
            self.toggle_library();
        }

        /// ⌘Y: History in the Library (Cra's is Chromium's own page).
        #[unsafe(method(viewHistory:))]
        fn view_history(&self, _sender: Option<&AnyObject>) {
            self.toggle_library_page(ebrowser_core::library::LibraryPage::History);
        }

        /// ⌥⌘L, as in Safari and Chrome: Library ▸ Downloads.
        #[unsafe(method(viewDownloads:))]
        fn view_downloads(&self, _sender: Option<&AnyObject>) {
            self.toggle_library_page(ebrowser_core::library::LibraryPage::Downloads);
        }

        /// An item of a download row's menu: its tag is the action, its mark the row.
        #[unsafe(method(libraryDownloadAction:))]
        fn library_download_action(&self, sender: &NSMenuItem) {
            let actions = [
                ebrowser_core::downloads::Action::Open,
                ebrowser_core::downloads::Action::Copy,
                ebrowser_core::downloads::Action::ShowInFinder,
                ebrowser_core::downloads::Action::Cancel,
                ebrowser_core::downloads::Action::Hide,
                ebrowser_core::downloads::Action::MoveToTrash,
            ];
            if let (Some(library::LibraryRow::Download(key)), Some(action)) = (library::LibraryRow::of(sender), usize::try_from(sender.tag()).ok().and_then(|t| actions.get(t))) {
                self.download_action(&key, *action);
            }
        }

        #[unsafe(method(openDownloadsFolder:))]
        fn open_downloads_folder_action(&self, _sender: Option<&AnyObject>) {
            self.open_downloads_folder();
        }

        #[unsafe(method(viewArchive:))]
        fn view_archive(&self, _sender: Option<&AnyObject>) {
            self.toggle_library_page(ebrowser_core::library::LibraryPage::Archive);
        }

        /// Edit ▸ Find (Cra's FindCommand).
        #[unsafe(method(find:))]
        fn find_action(&self, _sender: Option<&AnyObject>) {
            self.find_command(ebrowser_core::find::FindCommand::Show);
        }

        #[unsafe(method(findNext:))]
        fn find_next_action(&self, _sender: Option<&AnyObject>) {
            self.find_command(ebrowser_core::find::FindCommand::Step { forward: true });
        }

        #[unsafe(method(findPrevious:))]
        fn find_previous_action(&self, _sender: Option<&AnyObject>) {
            self.find_command(ebrowser_core::find::FindCommand::Step { forward: false });
        }

        #[unsafe(method(useSelectionForFind:))]
        fn use_selection_for_find_action(&self, _sender: Option<&AnyObject>) {
            self.find_command(ebrowser_core::find::FindCommand::UseSelection);
        }

        /// The bar's own ▲ ▼ ✕.
        #[unsafe(method(findBarPrevious:))]
        fn find_bar_previous(&self, sender: &NSButton) {
            if let Some(w) = sender.window() {
                self.find_step(&w, -1);
            }
        }

        #[unsafe(method(findBarNext:))]
        fn find_bar_next(&self, sender: &NSButton) {
            if let Some(w) = sender.window() {
                self.find_step(&w, 1);
            }
        }

        #[unsafe(method(findBarField:))]
        fn find_bar_field(&self, sender: &NSTextField) {
            self.find_typed(sender);
        }

        #[unsafe(method(findBarClose:))]
        fn find_bar_close(&self, sender: &NSButton) {
            self.close_find_bar_of(sender);
        }

        #[unsafe(method(closeLibrary:))]
        fn close_library_action(&self, _sender: Option<&AnyObject>) {
            // Esc closes what is in front: the command bar, then the Peek, then the Library.
            if self.bar_is_open() {
                self.close_command_bar();
            } else if self.peek_is_open() {
                self.try_close_peek(ebrowser_core::peek::close_hold::Attempt::Escape { prefers_confirmation: false });
            } else if self.library_filtering() {
                // Esc is the panel's Done (Arc's .cancelAction).
                self.set_library_filtering(false);
            } else {
                self.close_library();
            }
        }

        #[unsafe(method(libraryPageClicked:))]
        fn library_page_clicked(&self, sender: &NSButton) {
            let pages = ebrowser_core::library::LibraryPage::ALL;
            if let Some(page) = usize::try_from(sender.tag()).ok().and_then(|i| pages.get(i)) {
                self.show_library(*page);
            }
        }

        /// A click on a row, or Restore / Open in its menu.
        #[unsafe(method(libraryRowClicked:))]
        fn library_row_clicked_action(&self, sender: &AnyObject) {
            // A row's own button and the right-click menu's items are marked with the entry; a
            // click on the table between rows is read from the table at once.
            let row = match sender.downcast_ref::<NSTableView>() {
                Some(table) => self.library_row(table.clickedRow()),
                None => library::LibraryRow::of(sender),
            };
            self.library_row_clicked(row);
        }

        #[unsafe(method(libraryCopyLink:))]
        fn library_copy_link(&self, sender: &NSMenuItem) {
            if let Some(url) = library::LibraryRow::of(sender).and_then(|r| self.library_row_url(&r)) {
                let board = NSPasteboard::generalPasteboard();
                board.clearContents();
                unsafe { board.setString_forType(&NSString::from_str(&url), NSPasteboardTypeString) };
            }
        }

        #[unsafe(method(libraryRemoveRow:))]
        fn library_remove_row(&self, sender: &NSMenuItem) {
            if let Some(row) = library::LibraryRow::of(sender) {
                self.library_remove(&row);
            }
        }

        #[unsafe(method(libraryMoreClicked:))]
        fn library_more_clicked(&self, _sender: Option<&AnyObject>) {
            self.show_library_menu();
        }

        #[unsafe(method(libraryFilterToggled:))]
        fn library_filter_toggled_action(&self, sender: &NSMenuItem) {
            self.library_filter_toggled(sender);
        }

        #[unsafe(method(libraryClear:))]
        fn library_clear_action(&self, _sender: Option<&AnyObject>) {
            self.library_clear();
        }

        /// Archived Tabs' right-click on its page button.
        #[unsafe(method(libraryClearArchive:))]
        fn library_clear_archive(&self, _sender: Option<&AnyObject>) {
            self.library_clear_page(ebrowser_core::library::LibraryPage::Archive);
        }

        /// A chip in Arc's Filter panel.
        #[unsafe(method(libraryChipToggled:))]
        fn library_chip_toggled_action(&self, sender: &NSButton) {
            self.library_chip_toggled(sender);
        }

        /// The Filter panel's Done: the search row back.
        #[unsafe(method(libraryFilterDone:))]
        fn library_filter_done(&self, _sender: Option<&AnyObject>) {
            self.set_library_filtering(false);
        }

        /// The Filter menu's headings, never enabled. (Not `noop:`: the text system sends that for
        /// keys it has no command for, and answering it kept ⌘T from the menu in page text fields.)
        #[unsafe(method(libraryMenuHeading:))]
        fn library_menu_heading(&self, _sender: Option<&AnyObject>) {}

        #[unsafe(method(toastClicked:))]
        fn toast_clicked_action(&self, _sender: Option<&AnyObject>) {
            self.toast_clicked();
        }

        #[unsafe(method(downloadTick:))]
        fn download_tick_action(&self, _sender: Option<&AnyObject>) {
            self.download_tick();
        }

        #[unsafe(method(toastTimedOut:))]
        fn toast_timed_out_action(&self, generation: &objc2_foundation::NSNumber) {
            self.toast_timed_out(generation.as_u64());
        }

        /// Esc leaves the Library: its menu item only works while the Library shows, so pages
        /// keep the key otherwise.
        #[unsafe(method(validateMenuItem:))]
        fn validate_menu_item(&self, item: &NSMenuItem) -> bool {
            self.menu_item_enabled(item)
        }

        /// ⌘,.
        #[unsafe(method(showSettings:))]
        fn show_settings_action(&self, _sender: Option<&AnyObject>) {
            self.show_settings();
        }

        #[unsafe(method(settingsMakeDefault:))]
        fn settings_make_default_action(&self, _sender: Option<&AnyObject>) {
            self.make_default_browser();
        }

        #[unsafe(method(settingsLinksFromApps:))]
        fn settings_links_from_apps_action(&self, sender: &NSPopUpButton) {
            self.settings_links_from_apps(sender.indexOfSelectedItem());
        }

        #[unsafe(method(settingsSearchEngine:))]
        fn settings_search_engine_action(&self, sender: &NSPopUpButton) {
            self.settings_search_engine(sender.indexOfSelectedItem());
        }

        #[unsafe(method(settingsArchiveAfter:))]
        fn settings_archive_after_action(&self, sender: &NSPopUpButton) {
            self.settings_archive_after(sender.indexOfSelectedItem());
        }

        #[unsafe(method(settingsRecentRows:))]
        fn settings_recent_rows_action(&self, sender: &NSPopUpButton) {
            self.settings_rows(false, sender.indexOfSelectedItem());
        }

        #[unsafe(method(settingsResultRows:))]
        fn settings_result_rows_action(&self, sender: &NSPopUpButton) {
            self.settings_rows(true, sender.indexOfSelectedItem());
        }

        #[unsafe(method(settingsClearRange:))]
        fn settings_clear_range_action(&self, sender: &NSPopUpButton) {
            self.settings_clear_range(sender.indexOfSelectedItem());
        }

        #[unsafe(method(settingsClearData:))]
        fn settings_clear_data_action(&self, _sender: Option<&AnyObject>) {
            self.settings_clear_data();
        }

        #[unsafe(method(settingsExportBookmarks:))]
        fn settings_export_bookmarks_action(&self, _sender: Option<&AnyObject>) {
            self.settings_export_bookmarks();
        }

        /// The menu bar item's Quit.
        #[unsafe(method(quitFromMenuBar:))]
        fn quit_from_menu_bar_action(&self, _sender: Option<&AnyObject>) {
            self.quit_from_menu_bar();
        }

        /// Settings ▸ Privacy ▸ My filters' Save Changes.
        #[unsafe(method(settingsSaveFilters:))]
        fn settings_save_filters_action(&self, _sender: Option<&AnyObject>) {
            self.settings_save_filters();
        }

        /// Settings ▸ Icon's Mark and Background.
        #[unsafe(method(settingsIconMark:))]
        fn settings_icon_mark_action(&self, sender: &NSPopUpButton) {
            self.settings_icon_compose(Some(sender.indexOfSelectedItem()), None);
        }

        #[unsafe(method(settingsIconBackground:))]
        fn settings_icon_background_action(&self, sender: &NSPopUpButton) {
            self.settings_icon_compose(None, Some(sender.indexOfSelectedItem()));
        }

        #[unsafe(method(settingsIconChoose:))]
        fn settings_icon_choose_action(&self, _sender: Option<&AnyObject>) {
            self.settings_icon_choose();
        }

        #[unsafe(method(settingsIconRemove:))]
        fn settings_icon_remove_action(&self, _sender: Option<&AnyObject>) {
            self.settings_icon_remove();
        }

        #[unsafe(method(settingsLittleArchive:))]
        fn settings_little_archive_action(&self, sender: &NSPopUpButton) {
            self.settings_little_archive(sender.indexOfSelectedItem());
        }

        #[unsafe(method(settingsSleepAfter:))]
        fn settings_sleep_after_action(&self, sender: &NSPopUpButton) {
            self.settings_sleep_after(sender.indexOfSelectedItem());
        }

        #[unsafe(method(settingsKeepActiveSites:))]
        fn settings_keep_active_sites_action(&self, _sender: Option<&AnyObject>) {
            self.show_keep_active_sites();
        }

        #[unsafe(method(keepActiveAdd:))]
        fn keep_active_add_action(&self, sender: &NSPopUpButton) {
            self.keep_active_add(sender);
        }

        #[unsafe(method(keepActiveHost:))]
        fn keep_active_host_action(&self, sender: &NSTextField) {
            self.keep_active_host(sender);
        }

        #[unsafe(method(keepActiveScope:))]
        fn keep_active_scope_action(&self, sender: &NSPopUpButton) {
            self.keep_active_scope(sender);
        }

        #[unsafe(method(keepActiveRemove:))]
        fn keep_active_remove_action(&self, sender: &AnyObject) {
            self.keep_active_remove(sender);
        }

        #[unsafe(method(keepActiveDone:))]
        fn keep_active_done_action(&self, _sender: Option<&AnyObject>) {
            self.keep_active_done();
        }

        #[unsafe(method(settingsAirTraffic:))]
        fn settings_air_traffic_action(&self, _sender: Option<&AnyObject>) {
            self.show_air_traffic_control();
        }

        #[unsafe(method(routeAdd:))]
        fn route_add_action(&self, _sender: Option<&AnyObject>) {
            self.route_add();
        }

        #[unsafe(method(routeText:))]
        fn route_text_action(&self, sender: &NSTextField) {
            self.route_text(sender);
        }

        #[unsafe(method(routeStyle:))]
        fn route_style_action(&self, sender: &NSPopUpButton) {
            self.route_style(sender);
        }

        #[unsafe(method(routeDestination:))]
        fn route_destination_action(&self, sender: &NSPopUpButton) {
            self.route_destination(sender);
        }

        #[unsafe(method(routeLittleSpace:))]
        fn route_little_space_action(&self, sender: &NSPopUpButton) {
            self.route_little_space(sender);
        }

        #[unsafe(method(routeRemove:))]
        fn route_remove_action(&self, sender: &AnyObject) {
            self.route_remove(sender);
        }

        #[unsafe(method(routesDone:))]
        fn routes_done_action(&self, _sender: Option<&AnyObject>) {
            self.routes_done();
        }

        #[unsafe(method(profileCreate:))]
        fn profile_create_action(&self, _sender: Option<&AnyObject>) {
            self.profile_create();
        }

        #[unsafe(method(profileRename:))]
        fn profile_rename_action(&self, sender: &NSButton) {
            self.profile_rename(sender.tag());
        }

        #[unsafe(method(profileDelete:))]
        fn profile_delete_action(&self, sender: &NSButton) {
            self.profile_delete(sender.tag());
        }

        #[unsafe(method(profileSearchEngine:))]
        fn profile_search_engine_action(&self, sender: &objc2_app_kit::NSPopUpButton) {
            self.profile_search_engine_chosen(sender);
        }

        #[unsafe(method(profileArchiveAfter:))]
        fn profile_archive_after_action(&self, sender: &objc2_app_kit::NSPopUpButton) {
            self.profile_archive_chosen(sender);
        }

        #[unsafe(method(spaceProfileChosen:))]
        fn space_profile_chosen_action(&self, sender: &objc2_app_kit::NSPopUpButton) {
            self.space_profile_chosen(sender.tag(), sender.indexOfSelectedItem());
        }

        #[unsafe(method(settingsKeywordSpace:))]
        fn settings_keyword_space_action(&self, sender: &NSButton) {
            self.keyword_space_toggled(sender.state() == objc2_app_kit::NSControlStateValueOn);
        }

        #[unsafe(method(settingsAddKeyword:))]
        fn settings_add_keyword_action(&self, _sender: Option<&AnyObject>) {
            self.keyword_add();
        }

        #[unsafe(method(settingsRemoveKeyword:))]
        fn settings_remove_keyword_action(&self, sender: &AnyObject) {
            self.keyword_remove(sender);
        }

        #[unsafe(method(settingsToggle:))]
        fn settings_toggle_action(&self, sender: &NSButton) {
            self.settings_toggle(sender.tag(), sender.state() == objc2_app_kit::NSControlStateValueOn);
        }

        #[unsafe(method(settingsImportChoice:))]
        fn settings_import_choice_action(&self, sender: &NSButton) {
            self.settings_import_choice(sender.tag(), sender.state() == objc2_app_kit::NSControlStateValueOn);
        }

        #[unsafe(method(settingsImportSource:))]
        fn settings_import_source_action(&self, sender: &objc2_app_kit::NSPopUpButton) {
            self.settings_import_source(sender);
        }

        #[unsafe(method(settingsImportCSV:))]
        fn settings_import_csv_action(&self, _sender: Option<&AnyObject>) {
            self.import_password_csv();
        }

        #[unsafe(method(settingsImport:))]
        fn settings_import_action(&self, _sender: Option<&AnyObject>) {
            self.import_from_arc();
        }

        #[unsafe(method(savePasswordAnswer:))]
        fn save_password_answer_action(&self, sender: &NSButton) {
            self.save_password_answer(sender.tag());
        }

        #[unsafe(method(settingsRemoveLogin:))]
        fn settings_remove_login_action(&self, sender: &NSButton) {
            self.remove_login(sender);
        }

        /// Show or Hide on a saved password, behind the owner check.
        #[unsafe(method(settingsShowLogin:))]
        fn settings_show_login_action(&self, sender: &NSButton) {
            self.toggle_shown_password(sender);
        }

        /// Copy on a saved password, behind the owner check.
        #[unsafe(method(settingsCopyLogin:))]
        fn settings_copy_login_action(&self, sender: &NSButton) {
            self.copy_password(sender);
        }

        /// ⌥⌘N.
        #[unsafe(method(newLittleWindow:))]
        fn new_little_window(&self, _sender: Option<&AnyObject>) {
            self.open_little_window(None, None);
        }

        /// A click on a Little Window's address: its own command bar.
        #[unsafe(method(littleOpenBar:))]
        fn little_open_bar(&self, sender: &NSButton) {
            if let Some(i) = sender.window().and_then(|w| self.little_index_of(&w)) {
                sender.window().inspect(|w| w.makeKeyAndOrderFront(None));
                self.edit_little_address(i);
            }
        }

        #[unsafe(method(littleAddressEntered:))]
        fn little_address_entered_action(&self, sender: &NSTextField) {
            self.little_address_entered(sender);
        }

        /// ⌘O: a Little Window's page into its space, else the Peek's into a tab.
        #[unsafe(method(expandPeek:))]
        fn expand_peek_action(&self, _sender: Option<&AnyObject>) {
            if let Some(i) = self.key_little() {
                self.promote_little(i, None);
            } else {
                self.expand_peek();
            }
        }

        #[unsafe(method(promoteLittleWindow:))]
        fn promote_little_action(&self, sender: &NSButton) {
            let window = sender.window();
            let i = window.and_then(|w| self.ivars().little.windows.borrow().iter().position(|l| *l.window == *w));
            if let Some(i) = i {
                self.promote_little(i, None);
            }
        }

        /// The ⌄ beside "Open in", or ⇧⌘O: the Little Window's spaces to move its page to.
        #[unsafe(method(littleSpacesMenu:))]
        fn little_spaces_menu(&self, sender: Option<&AnyObject>) {
            let from_button = sender.and_then(|s| s.downcast_ref::<NSButton>()).and_then(|b| b.window());
            let index = match from_button {
                Some(w) => self.ivars().little.windows.borrow().iter().position(|l| *l.window == *w),
                None => self.key_little(),
            };
            if self.little_menu_is_open() {
                self.close_little_menu(true);
            } else if let Some(i) = index {
                self.toggle_little_menu(i);
            }
        }

        #[unsafe(method(peekClose:))]
        fn peek_close_action(&self, _sender: Option<&AnyObject>) {
            self.try_close_peek(ebrowser_core::peek::close_hold::Attempt::CloseButton);
        }

        #[unsafe(method(peekAddToSplit:))]
        fn peek_add_to_split_action(&self, _sender: Option<&AnyObject>) {
            self.peek_add_to_split();
        }

        /// ⌘S.
        #[unsafe(method(toolbarButton:))]
        fn toolbar_button(&self, sender: &AnyObject) {
            self.toolbar_pressed(sender);
        }

        #[unsafe(method(toggleToolbar:))]
        fn toggle_toolbar_action(&self, _sender: Option<&AnyObject>) {
            self.toggle_toolbar();
        }

        #[unsafe(method(sidebarMore:))]
        fn sidebar_more(&self, sender: &AnyObject) {
            self.show_sidebar_more(sender);
        }

        #[unsafe(method(hideOrShowSidebar:))]
        fn toggle_sidebar_action(&self, _sender: Option<&AnyObject>) {
            self.toggle_sidebar();
        }

        #[unsafe(method(addSplitView:))]
        fn add_split_view_action(&self, _sender: Option<&AnyObject>) {
            self.add_split_view();
        }

        #[unsafe(method(closeSplitPane:))]
        fn close_split_pane_action(&self, _sender: Option<&AnyObject>) {
            self.close_split_pane();
        }

        #[unsafe(method(separateFromSplit:))]
        fn separate_from_split_action(&self, _sender: Option<&AnyObject>) {
            if let Some(tab) = self.ivars().selected.get() {
                self.separate_from_split(tab);
            }
        }

        #[unsafe(method(expandSplitPane:))]
        fn expand_split_pane_action(&self, _sender: Option<&AnyObject>) {
            self.expand_split_pane();
        }

        #[unsafe(method(flipSplitOrientation:))]
        fn flip_split_orientation_action(&self, _sender: Option<&AnyObject>) {
            if let Some(tab) = self.ivars().selected.get() {
                self.flip_split(tab);
            }
        }

        #[unsafe(method(nextSplitPane:))]
        fn next_split_pane(&self, _sender: Option<&AnyObject>) {
            self.step_split_pane(1);
        }

        #[unsafe(method(previousSplitPane:))]
        fn previous_split_pane(&self, _sender: Option<&AnyObject>) {
            self.step_split_pane(-1);
        }

        /// ⌃⇧1–4: that pane of the split shown.
        #[unsafe(method(splitPane:))]
        fn split_pane(&self, sender: &NSMenuItem) {
            let n = sender.tag().max(1) as usize;
            let tab = self.ivars().split.shown.borrow().get(n - 1).copied();
            if let Some(tab) = tab {
                self.select(tab);
            }
        }

        /// A row's "Open in Split View".
        #[unsafe(method(openRowInSplit:))]
        fn open_row_in_split_action(&self, sender: &NSMenuItem) {
            if let Some(tab) = ui::marked_id(sender).and_then(|id| self.with_doc(|d| d.tab_for_row(id))) {
                self.open_row_in_split(tab);
            }
        }

        /// A split row's "Add Tab…": the command bar, for a new pane in that split.
        #[unsafe(method(addTabToSplitRow:))]
        fn add_tab_to_split_row(&self, sender: &NSMenuItem) {
            // The menu is marked with its row's first pane, gone if the row was archived meanwhile.
            let Some(pane) = ui::marked_id(sender) else { return };
            if !self.with_doc(|d| d.item(pane).is_some_and(|i| i.tab().is_some())) {
                return;
            }
            let panes = self.with_doc(|d| d.pane_tabs(pane));
            if !self.ivars().selected.get().is_some_and(|t| panes.contains(&t))
                && let Some(first) = panes.first() {
                    self.select(*first);
                }
            self.add_split_view();
        }

        /// A split row's "Separate All Tabs".
        #[unsafe(method(separateAllRow:))]
        fn separate_all_row(&self, sender: &NSMenuItem) {
            if let Some(tab) = ui::marked_id(sender).and_then(|id| self.with_doc(|d| d.tab_for_row(id))) {
                self.separate_all(tab);
            }
        }

        /// A split row's "Convert to Vertical/Horizontal Split View".
        #[unsafe(method(flipSplitRow:))]
        fn flip_split_row(&self, sender: &NSMenuItem) {
            if let Some(tab) = ui::marked_id(sender).and_then(|id| self.with_doc(|d| d.tab_for_row(id))) {
                self.flip_split(tab);
            }
        }

        /// A split row's Layout ▸ row: "<pane> <preset>".
        #[unsafe(method(splitLayoutRow:))]
        fn split_layout_row(&self, sender: &NSMenuItem) {
            let Some(mark) = ui::mark_of(sender) else { return };
            let mut parts = mark.split(' ');
            let (Some(pane), Some(preset)) = (parts.next().and_then(|p| p.parse::<Id>().ok()), parts.next().and_then(ebrowser_core::split_layouts::LayoutPreset::from_id)) else { return };
            self.apply_split_layout(pane, preset);
        }

        /// Swap Panes, or a Swap With ▸ row: "<pane> <other>".
        #[unsafe(method(swapPanesRow:))]
        fn swap_panes_row(&self, sender: &NSMenuItem) {
            let Some(mark) = ui::mark_of(sender) else { return };
            let ids: Vec<Id> = mark.split(' ').filter_map(|p| p.parse().ok()).collect();
            if let [a, b] = ids[..] {
                self.swap_panes(a, b);
            }
        }

        /// A pane of a split row: its "Separate from Split View"; the menu item's object is the tab.
        /// A muted tab's speaker in its row: sound back on.
        #[unsafe(method(unmuteRow:))]
        fn unmute_row(&self, sender: &AnyObject) {
            if let Some(id) = ui::marked_id(sender) {
                self.with_doc(|d| d.set_muted(&[id], false));
                if let Some(page) = self.ivars().pages.borrow().get(&id) {
                    picks::set_page_muted(page, false);
                }
                self.save();
                self.reload_sidebar();
            }
        }

        #[unsafe(method(separatePaneRow:))]
        fn separate_pane_row(&self, sender: &NSMenuItem) {
            if let Some(id) = ui::marked_id(sender) {
                self.separate_from_split(id);
            }
        }

        /// ⌘L: the command bar, on the tab shown.
        #[unsafe(method(openLocation:))]
        fn open_location(&self, _sender: Option<&AnyObject>) {
            if let Some(i) = self.key_little() {
                self.edit_little_address(i);
                return;
            }
            self.open_command_bar(BarMode::CurrentTab);
        }

        /// The (i) at the end of the command bar's field.
        #[unsafe(method(commandBarNotice:))]
        fn command_bar_notice(&self, _sender: Option<&AnyObject>) {
            self.show_suggestions_notice();
        }

        #[unsafe(method(commandBarDismissNotice:))]
        fn command_bar_dismiss_notice(&self, _sender: Option<&AnyObject>) {
            self.dismiss_suggestions_notice();
        }

        /// The banner's Search Settings…: Settings, where the engine and its suggestions are.
        #[unsafe(method(commandBarSearchSettings:))]
        fn command_bar_search_settings(&self, _sender: Option<&AnyObject>) {
            self.close_command_bar();
            self.show_settings();
        }

        #[unsafe(method(commandRowClicked:))]
        fn command_row_clicked(&self, sender: &NSButton) {
            if let Ok(i) = usize::try_from(sender.tag()) {
                self.run_bar_row(i);
            }
        }

        #[unsafe(method(closeCommandBar:))]
        fn close_command_bar_action(&self, _sender: Option<&AnyObject>) {
            self.close_command_bar();
        }

        /// ⇧⌘C: the page's address on the clipboard.
        #[unsafe(method(showMainWindow:))]
        fn show_main_window_action(&self, _sender: Option<&AnyObject>) {
            self.show_main_window();
        }

        /// The sidebar list scrolled: rows coming into view get their views.
        #[unsafe(method(menuTrackingBegan:))]
        fn menu_tracking_began(&self, _notification: &NSNotification) {
            self.ivars().menu_open.set(true);
        }

        #[unsafe(method(menuTrackingEnded:))]
        fn menu_tracking_ended(&self, _notification: &NSNotification) {
            self.ivars().menu_open.set(false);
            if self.ivars().sidebar_stale.replace(false) {
                self.reload_sidebar();
            }
        }

        #[unsafe(method(sidebarScrolled:))]
        fn sidebar_scrolled(&self, _notification: &NSNotification) {
            self.fill_sidebar_rows();
        }

        #[unsafe(method(nextTab:))]
        fn next_tab(&self, _sender: Option<&AnyObject>) {
            self.cycle_tab(1);
        }

        #[unsafe(method(previousTab:))]
        fn previous_tab(&self, _sender: Option<&AnyObject>) {
            self.cycle_tab(-1);
        }

        #[unsafe(method(recentTab:))]
        fn recent_tab_forward(&self, _sender: Option<&AnyObject>) {
            self.recent_tab(true);
        }

        #[unsafe(method(recentTabBackward:))]
        fn recent_tab_backward(&self, _sender: Option<&AnyObject>) {
            self.recent_tab(false);
        }

        /// ⌃⌥⇥ and ⌃⌥⇧⇥: the switcher over every space's tabs (Cra's, #467; not in Arc).
        #[unsafe(method(recentTabAllSpaces:))]
        fn recent_tab_all_spaces(&self, _sender: Option<&AnyObject>) {
            self.cycle_recent_tabs(true, true);
        }

        #[unsafe(method(recentTabAllSpacesBackward:))]
        fn recent_tab_all_spaces_backward(&self, _sender: Option<&AnyObject>) {
            self.cycle_recent_tabs(false, true);
        }

        #[unsafe(method(selectItem:))]
        fn select_item_n(&self, sender: &NSMenuItem) {
            self.select_item(sender.tag().max(1) as usize);
        }

        #[unsafe(method(zoomIn:))]
        fn zoom_in(&self, _sender: Option<&AnyObject>) {
            self.zoom_page(Some(true));
        }

        #[unsafe(method(zoomOut:))]
        fn zoom_out(&self, _sender: Option<&AnyObject>) {
            self.zoom_page(Some(false));
        }

        #[unsafe(method(resetZoom:))]
        fn reset_zoom(&self, _sender: Option<&AnyObject>) {
            self.zoom_page(None);
        }

        #[unsafe(method(stop:))]
        fn stop_loading(&self, _sender: Option<&AnyObject>) {
            if let Some(page) = self.front_page() {
                unsafe { page.stopLoading() };
            }
        }

        #[unsafe(method(hardReload:))]
        fn hard_reload(&self, _sender: Option<&AnyObject>) {
            if let Some(page) = self.front_page() {
                unsafe { page.reloadFromOrigin() };
            }
        }

        #[unsafe(method(copyURLMarkdown:))]
        fn copy_url_as_markdown(&self, _sender: Option<&AnyObject>) {
            self.copy_url_markdown();
        }

        #[unsafe(method(copyURL:))]
        fn copy_url(&self, _sender: Option<&AnyObject>) {
            // The page in front: a Little Window's, the Peek's, else the tab's.
            let page_url = |p: &WKWebView| unsafe { p.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string());
            let little = self.key_little().and_then(|i| self.ivars().little.windows.borrow().get(i).and_then(|l| l.page.clone()));
            let url = match (little, self.peek_page()) {
                (Some(page), _) => page_url(&page),
                (None, Some(page)) => page_url(&page),
                _ => self.ivars().selected.get().and_then(|id| self.with_doc(|d| d.item(id).and_then(|i| i.tab()).map(|t| t.url.clone()))),
            };
            if let Some(url) = url.filter(|u| !u.is_empty()) {
                ui::copy_text(&url);
            }
        }

        #[unsafe(method(closeTab:))]
        fn close_tab(&self, _sender: Option<&AnyObject>) {
            if self.settings_is_key() {
                let window = self.ivars().settings_ui.views.borrow().as_ref().map(|v| v.window.clone());
                if let Some(w) = window {
                    w.performClose(None);
                }
                return;
            }
            // ⌘W: the Little Window with the keys, else the Peek, else the tab.
            if let Some(i) = self.key_little() {
                // Not borrowed while it closes: closing takes it off the list.
                let window = self.ivars().little.windows.borrow().get(i).map(|l| l.window.clone());
                if let Some(w) = window {
                    w.performClose(None);
                }
                return;
            }
            if self.peek_is_open() {
                self.try_close_peek(ebrowser_core::peek::close_hold::Attempt::CloseShortcut);
                return;
            }
            if let Some(id) = self.ivars().selected.get() {
                self.close_with_command_w(id);
            }
        }

        /// ⇧⌘T: the tab closed last, back at its place.
        #[unsafe(method(reopenClosedTab:))]
        fn reopen_closed_tab(&self, _sender: Option<&AnyObject>) {
            self.reopen_last_closed(false);
        }

        #[unsafe(method(focusAddress:))]
        fn focus_address_action(&self, _sender: Option<&AnyObject>) {
            self.focus_address();
        }

        #[unsafe(method(reloadPage:))]
        fn reload_page(&self, _sender: Option<&AnyObject>) {
            if let Some(page) = self.active_page() {
                unsafe { page.reload() };
            }
        }

        /// View ▸ Ad Blocking on This Site, and the site menu's Ad Blocking.
        #[unsafe(method(toggleSiteBlocking:))]
        fn toggle_site_blocking_action(&self, _sender: Option<&AnyObject>) {
            self.toggle_site_blocking();
        }

        /// The sliders at the end of the address field: the site menu.
        #[unsafe(method(siteControls:))]
        fn site_controls(&self, _sender: Option<&AnyObject>) {
            self.show_site_menu();
        }

        #[unsafe(method(siteDeveloperMode:))]
        fn site_developer_mode(&self, _sender: Option<&AnyObject>) {
            self.toggle_site_developer_mode();
        }

        #[unsafe(method(sitePictureInPicture:))]
        fn site_picture_in_picture(&self, _sender: Option<&AnyObject>) {
            self.toggle_site_picture_in_picture();
        }

        #[unsafe(method(clearSiteCache:))]
        fn clear_site_cache(&self, _sender: Option<&AnyObject>) {
            self.clear_site(site_menu::Clear::Cache);
        }

        #[unsafe(method(clearSiteCookies:))]
        fn clear_site_cookies(&self, _sender: Option<&AnyObject>) {
            self.clear_site(site_menu::Clear::Cookies);
        }

        #[unsafe(method(clearSiteData:))]
        fn clear_site_data(&self, _sender: Option<&AnyObject>) {
            self.clear_site(site_menu::Clear::Everything);
        }

        #[unsafe(method(goBack:))]
        fn go_back(&self, _sender: Option<&AnyObject>) {
            if let Some(page) = self.active_page() {
                unsafe { page.goBack() };
            }
        }

        #[unsafe(method(goForward:))]
        fn go_forward(&self, _sender: Option<&AnyObject>) {
            if let Some(page) = self.active_page() {
                unsafe { page.goForward() };
            }
        }

        // MARK: Spaces

        #[unsafe(method(spaceClicked:))]
        fn space_clicked(&self, sender: &NSButton) {
            if let Some(id) = ui::marked_id(sender).filter(|s| self.with_doc(|d| d.space(*s).is_some())) {
                self.focus_space(id);
            }
        }

        #[unsafe(method(nextSpace:))]
        fn next_space(&self, _sender: Option<&AnyObject>) {
            self.focus_space_offset(1);
        }

        #[unsafe(method(previousSpace:))]
        fn previous_space(&self, _sender: Option<&AnyObject>) {
            self.focus_space_offset(-1);
        }

        /// ⌃1–⌃9.
        #[unsafe(method(goToSpace:))]
        fn go_to_space(&self, sender: &NSMenuItem) {
            if let Some(id) = self.with_doc(|d| d.space_number(sender.tag() as usize)) {
                self.focus_space(id);
            }
        }

        #[unsafe(method(newSpace:))]
        fn new_space(&self, _sender: Option<&AnyObject>) {
            let fields = [("Name", ""), ("Emoji (optional)", "")];
            let Some(answer) = ui::ask(self.mtm(), "New Space", "A space keeps its own tabs, pinned tabs and colours.", "Create", &fields)
            else {
                return;
            };
            if answer[0].is_empty() {
                return;
            }
            let emoji: String = answer[1].chars().take(4).collect();
            let focused = self.ivars().space.get();
            let id = self.with_doc(|d| {
                // On the profile of the space it was made from, as in Arc (Cra's SpaceProfiles).
                let profile = ebrowser_core::profiles::for_new_space(focused.and_then(|f| d.spaces.iter().find(|s| s.id == f)), d.profile_list());
                let id = d.create_space(&answer[0], &emoji, None, Timestamp::now());
                d.set_space_profile(id, profile);
                id
            });
            self.save();
            self.refresh_profiles_pane();
            self.focus_space(id);
        }

        #[unsafe(method(renameSpace:))]
        fn rename_space(&self, _sender: Option<&AnyObject>) {
            if let Some(space) = self.ivars().space.get() {
                self.rename_space_dialog(space);
            }
        }

        /// Change Space Icon… from the Spaces menu: the picker under the header's icon.
        #[unsafe(method(changeSpaceIcon:))]
        fn change_space_icon(&self, _sender: Option<&AnyObject>) {
            let header = self.ivars().space_header.borrow().clone();
            if let (Some(space), Some(header)) = (self.ivars().space.get(), header)
                && header.window().is_some()
            {
                self.show_icon_picker(space, icon_picker::Anchor::Header(Retained::into_super(Retained::into_super(header))));
            }
        }

        /// Change Space Icon… from a space's menu, in the header ("header:<id>") or the dock ("dock:<id>").
        #[unsafe(method(changeSpaceIconAt:))]
        fn change_space_icon_at(&self, sender: &NSMenuItem) {
            let Some(mark) = ui::mark_of(sender) else { return };
            let Some((place, id)) = mark.split_once(':') else { return };
            let Some(space) = id.parse::<Id>().ok().filter(|s| self.with_doc(|d| d.space(*s).is_some())) else { return };
            let anchor = if place == "dock" {
                self.dock_button(space).map(icon_picker::Anchor::Dock)
            } else {
                self.ivars().space_header.borrow().clone().filter(|h| h.window().is_some()).map(|h| icon_picker::Anchor::Header(Retained::into_super(Retained::into_super(h))))
            };
            if let Some(anchor) = anchor {
                self.show_icon_picker(space, anchor);
            }
        }

        #[unsafe(method(changeRowIcon:))]
        fn change_row_icon(&self, sender: &NSMenuItem) {
            let Some(id) = ui::mark_of(sender).and_then(|m| m.parse::<Id>().ok()) else { return };
            let (folder, tab, favorite) = self.with_doc(|d| {
                let item = d.item(id);
                (
                    item.is_some_and(|i| i.is_folder()),
                    item.is_some_and(|i| i.is_tab()),
                    matches!(d.root_container(id), Some(ebrowser_core::ContainerKind::Favorites { .. })),
                )
            });
            let target = if folder {
                icon_picker::Target::Folder(id)
            } else if tab {
                icon_picker::Target::Tab(id)
            } else {
                return;
            };
            let Some(view) = self.row_view(id) else { return };
            let anchor = if favorite { icon_picker::Anchor::Tile(view) } else { icon_picker::Anchor::Row(view) };
            self.show_icon_picker_for(target, anchor);
        }

        #[unsafe(method(resetRowIcon:))]
        fn reset_row_icon(&self, sender: &NSMenuItem) {
            let Some(id) = ui::mark_of(sender).and_then(|m| m.parse::<Id>().ok()) else { return };
            self.reset_tab_icon(id);
        }

        #[unsafe(method(iconPickerTab:))]
        fn icon_picker_tab(&self, sender: &NSSegmentedControl) {
            self.icon_picker_tab_chosen(sender.selectedSegment());
        }

        #[unsafe(method(iconPickerPlace:))]
        fn icon_picker_place_chosen(&self, sender: &NSSegmentedControl) {
            self.icon_picker_place(sender.selectedSegment() == 1);
        }

        #[unsafe(method(iconPickerRemove:))]
        fn icon_picker_remove(&self, _sender: Option<&AnyObject>) {
            self.set_space_icon(icon_picker::NewIcon::None);
        }

        #[unsafe(method(iconPickerCategory:))]
        fn icon_picker_category_chosen(&self, sender: &NSButton) {
            self.icon_picker_category(sender.tag().max(0) as usize);
        }

        #[unsafe(method(iconPickerScopeMenu:))]
        fn icon_picker_scope_button(&self, sender: &NSButton) {
            self.icon_picker_scope_menu(sender);
        }

        #[unsafe(method(iconPickerScope:))]
        fn icon_picker_scope(&self, sender: &NSMenuItem) {
            if let Some(mark) = ui::mark_of(sender) {
                self.icon_picker_scope_chosen(&mark);
            }
        }

        #[unsafe(method(iconPickerChooseImage:))]
        fn icon_picker_choose(&self, _sender: Option<&AnyObject>) {
            self.icon_picker_choose_image();
        }

        #[unsafe(method(renameSpaceAt:))]
        fn rename_space_at(&self, sender: &NSMenuItem) {
            if let Some(space) = ui::marked_id(sender).filter(|s| self.with_doc(|d| d.space(*s).is_some())) {
                self.rename_space_dialog(space);
            }
        }

        #[unsafe(method(deleteSpace:))]
        fn delete_space(&self, _sender: Option<&AnyObject>) {
            if let Some(space) = self.ivars().space.get() {
                self.delete_space_dialog(space);
            }
        }

        #[unsafe(method(deleteSpaceAt:))]
        fn delete_space_at(&self, sender: &NSMenuItem) {
            if let Some(space) = ui::marked_id(sender).filter(|s| self.with_doc(|d| d.space(*s).is_some())) {
                self.delete_space_dialog(space);
            }
        }

        /// The menu bar's Theme: the focused space takes preset `tag` (999: Auto).
        #[unsafe(method(setTheme:))]
        fn set_theme(&self, sender: &NSMenuItem) {
            if let Some(space) = self.ivars().space.get() {
                self.apply_theme(space, sender.tag() as usize);
            }
        }

        /// A space's menu: the item is marked with the space, and its tag is the preset.
        #[unsafe(method(setSpaceTheme:))]
        fn set_space_theme(&self, sender: &NSMenuItem) {
            if let Some(space) = ui::marked_id(sender).filter(|s| self.with_doc(|d| d.space(*s).is_some())) {
                self.apply_theme(space, sender.tag() as usize);
            }
        }

        /// macOS turned light or dark: Auto themes follow.
        #[unsafe(method(appearanceChanged:))]
        fn appearance_changed(&self, _sender: Option<&AnyObject>) {
            if self.ivars().sidebar_list.borrow().is_some() {
                self.reload_sidebar();
            }
            // An Auto icon: sand in Light, midnight in Dark.
            if app_icon::saved_pick().is_some_and(|p| p.ends_with("-auto")) {
                self.apply_app_icon();
                self.refresh_icon_pane();
            }
        }
    }
);

impl AppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars::default());
        unsafe { msg_send![super(this), init] }
    }

    fn mtm(&self) -> MainThreadMarker {
        MainThreadMarker::from(self)
    }

    // MARK: Model

    fn launch(&self) {
        // What a write cut short by the process ending left behind; nothing is being saved yet.
        store::remove_leftovers(&data_folder());
        let path = data_folder().join("sidebar.json");
        let (mut doc, _) = load_file(&path, SidebarDocument::fresh);
        let settings_path = data_folder().join("settings.json");
        let (mut settings, fresh) = load_file(&settings_path, AppSettings::default);
        // Settings from before the mark take the toolbar from Arc's View ▸ Show Toolbar, once
        // (Cra's migrateToolbarDefault); read only then.
        let unmarked = !settings.toolbar_default_migrated;
        settings.migrate_toolbar_default(arc_shows_toolbar);
        if fresh || unmarked {
            save_file(&settings_path, &settings);
        }
        *self.ivars().settings.borrow_mut() = settings;
        self.load_logins();
        let (mut prefs, _) = load_file(&data_folder().join("windows.json"), WindowPrefs::default);
        // Whole before anything reads it, as Cra does on every load; a copy of a shared favorite
        // takes the place of the original in a window's selection and open folders.
        let focused = prefs.windows.iter().find(|w| !w.is_incognito).and_then(|w| w.focused_space_id);
        let repaired = doc.repair(focused);
        for (space, copies) in &repaired.favorite_copies {
            for w in &mut prefs.windows {
                if let Some(sel) = w.selected_tab_per_space.get_mut(space)
                    && let Some(copy) = copies.get(sel) {
                        *sel = *copy;
                    }
            }
            let open: Vec<Id> = copies.iter().filter(|(old, _)| prefs.expanded_folders.contains(*old)).map(|(_, new)| *new).collect();
            prefs.expanded_folders.extend(open);
        }
        if repaired.changed {
            save_file(&path, &doc);
            save_file(&data_folder().join("windows.json"), &prefs.without_incognito());
        }
        let (archive, _) = load_file(&data_folder().join("archive.json"), ebrowser_core::archive::Archive::new);
        let (history, _) = load_file::<Vec<HistoryEntry>>(&data_folder().join("history.json"), Vec::new);
        let (ranking, _) = load_file(&data_folder().join("commandbar.json"), RankingData::default);
        let (finished, _) = load_file::<Vec<ebrowser_core::downloads::Entry>>(&data_folder().join("downloads.json"), Vec::new);
        *self.ivars().download_entries.borrow_mut() = finished;
        let (engines, _) = load_file(&data_folder().join("search_engines.json"), ebrowser_core::search_engines::SearchEngines::default);
        *self.ivars().search_engines.borrow_mut() = engines;
        *self.ivars().history.borrow_mut() = History::from_entries(history);
        *self.ivars().ranking.borrow_mut() = ranking;

        // One window for now: the first one saved, in the space it showed.
        let window = prefs.windows.iter().find(|w| !w.is_incognito).cloned().unwrap_or_default();
        let space = window
            .focused_space_id
            .filter(|s| doc.space(*s).is_some())
            .or_else(|| doc.ordered_spaces().first().map(|s| s.id));
        let remembered = space
            .and_then(|s| window.selected_tab_per_space.get(&s).copied())
            .filter(|t| doc.item(*t).is_some_and(|i| i.is_tab()));
        if !prefs.windows.iter().any(|w| w.id == window.id) {
            prefs.windows.insert(0, window.clone());
        }
        let frame = window.frame.as_deref().and_then(FrameRect::parse);
        let sidebar_width = ebrowser_core::drag::width::clamped(prefs.sidebar_width);
        *self.ivars().sidebar_path.borrow_mut() = path;
        *self.ivars().doc.borrow_mut() = Some(doc);
        *self.ivars().archive.borrow_mut() = archive;
        *self.ivars().prefs.borrow_mut() = prefs;
        self.ivars().window_id.set(Some(window.id));
        self.ivars().space.set(space);
        // The tabs windows show count as selected, so the pass at launch keeps them.
        let archived = self.auto_archive();

        self.build_menu();
        self.build_window(frame, sidebar_width);
        // Settings ▸ Advanced ▸ Start on a new tab (Cra's LaunchStart): no tab shown, and ⌘T's bar.
        let new_tab_start = self.ivars().settings.borrow().start_on_new_tab;
        match remembered.filter(|t| !new_tab_start && self.with_doc(|d| d.item(*t).is_some())) {
            Some(id) => self.select(id),
            None => self.show_no_tab(),
        }
        NSApplication::sharedApplication(self.mtm()).activate();
        if new_tab_start {
            self.open_command_bar(BarMode::NewTab);
        }
        self.restore_full_screen(window.full_screen);
        // The pass at launch is announced once the window shows.
        self.note_auto_archived(archived);
    }

    fn save(&self) {
        let path = self.ivars().sidebar_path.borrow().clone();
        if let Some(doc) = self.ivars().doc.borrow_mut().as_mut() {
            doc.prune_empty_tab_groups();
            save_file(&path, doc);
        }
    }

    pub(crate) fn save_history(&self) {
        save_file(&data_folder().join("history.json"), &self.ivars().history.borrow().entries());
        if self.library_page() == Some(ebrowser_core::library::LibraryPage::History) {
            self.reload_library();
        }
    }

    /// The tab sidebar's own width, which the Library widens while it shows.
    fn tab_sidebar_width(&self) -> f64 {
        ebrowser_core::drag::width::clamped(self.ivars().prefs.borrow().sidebar_width)
    }

    /// The sidebar `width` wide, and the page beside it.
    fn set_sidebar_width(&self, width: f64) {
        let sidebar = self.ivars().sidebar.borrow().clone();
        let page_area = self.ivars().page_area.borrow().clone();
        let window = self.ivars().window.borrow().clone();
        let (Some(sidebar), Some(page_area), Some(window)) = (sidebar, page_area, window) else { return };
        let Some(content) = window.contentView() else { return };
        let (w, h) = (content.bounds().size.width, content.bounds().size.height);
        let mut f = sidebar.frame();
        f.size.width = width;
        let m = ebrowser_core::floating::geometry::MARGIN;
        // Laid out as on the left, then mirrored for a right-hand sidebar. Hidden and tucked away,
        // it stays wholly off as it widens.
        f.origin.x = if self.sidebar_visible() {
            0.0
        } else if self.ivars().float.out.get() {
            m
        } else {
            floating::tucked_x(width)
        };
        sidebar.setFrame(self.on_side(f, w));
        if self.sidebar_visible() {
            page_area.setFrame(self.on_side(rect(width, PAGE_INSET, (w - width - PAGE_INSET).max(0.0), (h - 2.0 * PAGE_INSET).max(0.0)), w));
        }
        self.place_window_buttons();
        // The sidebar's own parts span it.
        let inner = width - 16.0;
        let resize = |view: &NSView, x: f64, w: f64| {
            let mut f = view.frame();
            f.origin.x = x;
            f.size.width = w.max(0.0);
            view.setFrame(f);
        };
        if let Some(b) = self.ivars().address_box.borrow().as_ref() {
            resize(b, 8.0, inner);
        }
        if let Some(a) = self.ivars().address.borrow().as_ref() {
            resize(a, 18.0, width - 36.0 - site_menu::BUTTON);
        }
        if let Some(b) = self.ivars().site_button.borrow().as_ref() {
            resize(b, width - 8.0 - site_menu::BUTTON_GAP - site_menu::BUTTON, site_menu::BUTTON);
        }
        if let Some(s) = self.ivars().sidebar_scroll.borrow().as_ref() {
            resize(s, 8.0, inner);
        }
        if let Some(l) = self.ivars().sidebar_list.borrow().as_ref() {
            resize(l, 0.0, inner);
        }
        if let Some(d) = self.ivars().dock.borrow().as_ref() {
            resize(d, 8.0, inner);
        }
        self.place_resize_handle(width);
        if let Some(handle) = self.ivars().drag.handle.borrow().as_ref() {
            // On a docked sidebar or one out over the page, as apply_sidebar_layout has it.
            handle.setHidden(!(self.sidebar_visible() || self.ivars().float.out.get()) || self.library_page().is_some());
        }
        self.layout_sidebar_header();
    }

    fn save_ranking(&self) {
        save_file(&data_folder().join("commandbar.json"), &*self.ivars().ranking.borrow());
    }

    /// The focused space's profile; None is the Default profile.
    fn current_profile(&self) -> Option<Id> {
        let space = self.ivars().space.get()?;
        self.with_doc(|d| d.space(space).and_then(|s| s.profile_id))
    }

    /// The space's own search engine, else Settings'.
    fn search_engine(&self) -> ebrowser_core::typed::SearchEngine {
        let own = self.ivars().space.get().and_then(|s| self.with_doc(|d| d.space(s).and_then(|s| s.search_engine.clone())));
        // Then the space's profile's, then Settings' (Cra's ProfileSearchEngine).
        own.and_then(|e| serde_json::from_value(serde_json::Value::String(e)).ok()).unwrap_or_else(|| self.ivars().settings.borrow().search_engine_for(self.current_profile()))
    }

    /// A page finished loading: history counts the visit.
    fn record_visit(&self, web_view: &WKWebView) {
        let url = unsafe { web_view.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string());
        let Some(url) = url else { return };
        let title = unsafe { web_view.title() }.map(|s| s.to_string()).unwrap_or_default();
        // The profile of the tab's own space (a background tab's may not be the focused one's).
        let own = self.tab_of_page(web_view).and_then(|id| {
            self.with_doc(|d| {
                let favorite = matches!(d.root_container(id), Some(ebrowser_core::sidebar::ContainerKind::Favorites { .. }));
                (!favorite).then(|| d.space_of_item(id).and_then(|s| d.space(s)).map(|s| s.profile_id)).flatten()
            })
        });
        let profile = match own {
            Some(p) => p,
            None => self.current_profile(),
        };
        self.ivars().history.borrow_mut().record_visit(&url, &title, profile, Timestamp::now());
        self.save_history();
    }

    fn save_archive(&self) {
        save_file(&data_folder().join("archive.json"), &*self.ivars().archive.borrow());
        if self.library_page() == Some(ebrowser_core::library::LibraryPage::Archive) {
            self.reload_library();
        }
    }

    /// windows.json, with the window's frame as it is now.
    fn save_windows(&self) {
        let frame = self.ivars().window.borrow().as_ref().map(|w| self.frame_to_save(w.frame()));
        let full_screen = self.full_screen();
        let id = self.ivars().window_id.get();
        let mut prefs = self.ivars().prefs.borrow_mut();
        if let (Some(frame), Some(window)) = (frame, id.and_then(|id| prefs.window_mut(id))) {
            window.full_screen = full_screen;
            window.frame = Some(
                FrameRect { x: frame.origin.x, y: frame.origin.y, width: frame.size.width, height: frame.size.height }.to_ns_string(),
            );
        }
        save_file(&data_folder().join("windows.json"), &prefs.without_incognito());
    }

    /// Archives the Today tabs idle past "Archive tabs after"; the tabs windows show stay.
    /// Returns how many reached the Archive.
    fn auto_archive(&self) -> usize {
        let selected: BTreeSet<Id> = self
            .ivars()
            .prefs
            .borrow()
            .windows
            .iter()
            .flat_map(|w| w.selected_tab_per_space.values().copied())
            .chain(self.ivars().selected.get())
            .chain(self.ivars().split.shown.borrow().iter().copied())
            .collect();
        // A tab shown in a split shows its whole split: every pane stays.
        let settings = self.ivars().settings.borrow().clone();
        let (count, gone) = {
            let mut archive = self.ivars().archive.borrow_mut();
            let mut doc = self.ivars().doc.borrow_mut();
            let Some(doc) = doc.as_mut() else { return 0 };
            // A tab shown in a split shows its whole split: every pane stays.
            let selected: BTreeSet<Id> = selected
                .iter()
                .flat_map(|id| {
                    let split = doc.item(*id).and_then(|i| i.parent_id).filter(|p| doc.item(*p).is_some_and(|p| p.is_split()));
                    std::iter::once(*id).chain(split.and_then(|p| doc.item(p)).map(|p| p.children.clone()).unwrap_or_default())
                })
                .collect();
            let before: BTreeSet<Id> = doc.items.iter().map(|i| i.id).collect();
            let count = doc.run_auto_archive(&mut archive, &settings, &selected, Timestamp::now());
            let after: BTreeSet<Id> = doc.items.iter().map(|i| i.id).collect();
            (count, before.difference(&after).copied().collect::<Vec<_>>())
        };
        if gone.is_empty() {
            return 0;
        }
        self.forget_pages(&gone);
        // The Archive first: cut short between the two, a tab is at worst in both, never in neither.
        self.save_archive();
        self.save();
        count
    }

    /// ⇧⌘T, and ⌘Z (`undo`) with nothing else to undo: the tab closed last, at its place. A tab of a
    /// folder or group taken away whole brings it back too: all of it on ⌘Z and for a Tidy Tabs
    /// group, and for ⇧⌘T after Delete Folder the folder first, then a tab a press (Cra #1207).
    pub(crate) fn reopen_last_closed(&self, undo: bool) {
        self.forget_tidy_undo();
        let Some(space) = self.ivars().space.get() else { return };
        let newest = self.ivars().archive.borrow().front().map(|a| a.id());
        let Some(id) = newest else { return };
        let group = {
            let archive = self.ivars().archive.borrow();
            self.with_doc(|d| self.ivars().closed_groups.borrow_mut().reopening(id, undo, space, d, &archive))
        };
        if let Some((back, open)) = group {
            let restored = {
                let mut archive = self.ivars().archive.borrow_mut();
                self.with_doc(|d| {
                    let restored = d.apply_reopened(&back, &mut archive, Timestamp::now());
                    // Each folder open or closed as it was.
                    let mut prefs = self.ivars().prefs.borrow_mut();
                    for f in back.frames.iter().filter(|f| f.is_folder()) {
                        prefs.set_expanded(f, open.contains(&f.id));
                    }
                    restored
                })
            };
            self.save_archive();
            self.save();
            self.save_windows();
            if restored.contains(&id) {
                self.select(id);
            } else {
                self.reload_sidebar();
            }
            return;
        }
        let restored = {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.restore_archived(&mut archive, id, space, true, Timestamp::now()))
        };
        if let Some(id) = restored {
            self.save();
            self.save_archive();
            // Back in its own space, which comes forward with it.
            self.select(id);
        }
    }

    fn with_doc<R>(&self, f: impl FnOnce(&mut SidebarDocument) -> R) -> R {
        let mut doc = self.ivars().doc.borrow_mut();
        f(doc.as_mut().expect("sidebar loaded at launch"))
    }

    fn today_container(&self) -> Option<Id> {
        let space = self.ivars().space.get()?;
        self.with_doc(|d| d.space(space).map(|s| s.today_container_id))
    }

    /// Esc leaves the Library only while it shows; the split commands want a split.
    fn menu_item_enabled(&self, item: &NSMenuItem) -> bool {
        let action = item.action();
        if action == Some(sel!(changeSpaceIcon:)) {
            return self.ivars().space.get().is_some() && self.ivars().space_header.borrow().as_ref().is_some_and(|h| h.window().is_some());
        }
        // Unload Tab: dimmed while the tab has no page (never loaded, or asleep).
        if action == Some(sel!(unloadRow:)) {
            return ui::marked_id(item).and_then(|id| self.with_doc(|d| d.tab_for_row(id))).is_some_and(|t| self.is_awake(t));
        }
        if action == Some(sel!(closeLibrary:)) {
            // Esc in the find bar's field is the bar's own; the Peek's page has the first Esc.
            if self.find_has_keys() || self.escape_goes_to_peek_page() {
                return false;
            }
            return self.library_page().is_some() || self.peek_is_open() || self.bar_is_open();
        }
        if action == Some(sel!(expandPeek:)) {
            let little = self.key_little();
            let title = match little {
                Some(_) => "Open in Space",
                None => "Expand Peek",
            };
            item.setTitle(&NSString::from_str(title));
            return little.is_some() || self.peek_is_open();
        }
        if action == Some(sel!(littleSpacesMenu:)) {
            let spaces = self.with_doc(|d| d.ordered_spaces().len());
            return self.little_menu_is_open() || (self.key_little().is_some() && ebrowser_core::toolbar::move_menu::shows_chevron(spaces));
        }
        if action == Some(sel!(toggleSiteBlocking:)) {
            let state = self.site_blocking_state();
            item.setState(if state == Some(true) { objc2_app_kit::NSControlStateValueOn } else { objc2_app_kit::NSControlStateValueOff });
            return state.is_some();
        }
        if action == Some(sel!(toggleToolbar:)) {
            item.setTitle(&NSString::from_str(if self.toolbar_shown() { "Hide Toolbar" } else { "Show Toolbar" }));
            return true;
        }
        if action == Some(sel!(hideOrShowSidebar:)) {
            item.setTitle(&NSString::from_str(self.sidebar_menu_title()));
            return true;
        }
        let panes = self.ivars().split.shown.borrow().len();
        if action == Some(sel!(splitPane:)) {
            return panes > 1 && (item.tag().max(1) as usize) <= panes;
        }
        let split_only = [
            sel!(closeSplitPane:),
            sel!(separateFromSplit:),
            sel!(expandSplitPane:),
            sel!(flipSplitOrientation:),
            sel!(nextSplitPane:),
            sel!(previousSplitPane:),
        ];
        if action.is_some_and(|a| split_only.contains(&a)) {
            return panes > 1;
        }
        if action == Some(sel!(addSplitView:)) {
            return self.ivars().selected.get().is_some();
        }
        true
    }

    /// A click on a row: a folder opens or closes, a tab or split is shown.
    fn open_row(&self, id: Id) {
        let folder = self.with_doc(|d| d.item(id).filter(|i| i.is_folder()).cloned());
        if let Some(folder) = folder {
            let selected = self.ivars().selected.get();
            self.with_doc(|d| {
                let mut prefs = self.ivars().prefs.borrow_mut();
                let open = prefs.is_expanded(&folder);
                prefs.set_folder_expanded(d, &folder, !open, selected);
            });
            self.reload_sidebar();
        } else if let Some(tab) = self.with_doc(|d| d.tab_for_row(id)) {
            self.select(tab);
        }
    }

    fn open_tab(&self, url: &str) {
        let Some(today) = self.today_container() else { return };
        let at_top = self.ivars().settings.borrow().new_tabs_at_top;
        let id = self.with_doc(|d| d.add_tab(today, url, at_top));
        if let Some(id) = id {
            self.save();
            self.select(id);
        }
    }

    fn navigate(&self, id: Id, url: &str) {
        self.with_doc(|d| {
            if let Some(tab) = d.tab_mut(id) {
                tab.url = url.to_string();
            }
        });
        let page = self.page(id);
        load(&page, url);
        self.save();
        self.reload_sidebar();
    }

    fn toggle_pinned(&self, id: Id) {
        if self.with_doc(|d| d.toggle_pinned(id)) {
            self.save();
            self.reload_sidebar();
        }
    }

    fn add_to_favorites(&self, id: Id) {
        if self.with_doc(|d| d.add_to_favorites(id)) {
            self.save();
            self.reload_sidebar();
        }
    }

    fn rename_folder(&self, id: Id) {
        let current = self.with_doc(|d| d.item(id).map(|i| i.display_title())).unwrap_or_default();
        let message = format!("Rename “{current}”");
        if let Some(answer) = ui::ask(self.mtm(), &message, "", "Rename", &[("Name", &current)])
            && !answer[0].is_empty() && answer[0] != current {
                self.with_doc(|d| d.rename_item(id, &answer[0]));
                self.save();
                self.reload_sidebar();
            }
    }

    /// Pages that left the sidebar stop.
    pub(crate) fn forget_pages(&self, ids: &[Id]) {
        // Closed or gone, a tab no longer shows under a closed folder.
        {
            let mut prefs = self.ivars().prefs.borrow_mut();
            for id in ids {
                prefs.unpeek(*id);
            }
        }
        self.forget_sleep(ids);
        let gone: Vec<Retained<WKWebView>> = {
            let mut pages = self.ivars().pages.borrow_mut();
            ids.iter().filter_map(|id| pages.remove(id)).collect()
        };
        // Panes on screen stay laid out unless one of them went.
        if ids.iter().any(|id| self.ivars().split.shown.borrow().contains(id)) {
            self.ivars().split.shown.borrow_mut().clear();
        }
        for page in gone {
            self.retire_page(&page);
        }
    }

    /// Makes ebrowser the page's navigation and UI delegate, and observes its title. Once per
    /// page: a page handed from a Peek or a Little Window to a tab is attached again, harmlessly.
    pub(crate) fn attach_page(&self, page: &WKWebView) {
        unsafe {
            page.setNavigationDelegate(Some(ProtocolObject::from_ref(self)));
            page.setUIDelegate(Some(ProtocolObject::from_ref(self)));
        }
        let mut watched = self.ivars().watched_pages.borrow_mut();
        if !watched.iter().any(|p| &**p == page) {
            let observer: &NSObject = self;
            unsafe {
                page.addObserver_forKeyPath_options_context(observer, &NSString::from_str("title"), NSKeyValueObservingOptions::New, std::ptr::null_mut());
                page.addObserver_forKeyPath_options_context(observer, &NSString::from_str("fullscreenState"), NSKeyValueObservingOptions::New, std::ptr::null_mut());
                for key in ["loading", "canGoBack", "canGoForward", "URL"] {
                    page.addObserver_forKeyPath_options_context(observer, &NSString::from_str(key), NSKeyValueObservingOptions::New, std::ptr::null_mut());
                }
            }
            watched.push(page.retain());
        }
    }

    /// The title of `page` changed: its tab keeps it and its row shows it; a Little Window's bar too.
    /// A page's address changed, with or without a navigation.
    fn url_changed(&self, page: &WKWebView) {
        let url = unsafe { page.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
        if url.is_empty() || url == "about:blank" {
            return;
        }
        let tab = self.ivars().pages.borrow().iter().find(|(_, p)| &***p == page).map(|(id, _)| *id);
        if let Some(id) = tab {
            let known = self.with_doc(|d| d.item(id).and_then(|i| i.tab()).map(|t| t.url.clone()));
            if known.as_deref() != Some(url.as_str()) {
                self.page_changed(page);
                self.refresh_toolbars();
            }
        } else if let Some(i) = self.is_little_page(page) {
            self.refresh_little_bar(i);
        }
    }

    fn title_changed(&self, page: &WKWebView) {
        let title = unsafe { page.title() }.map(|s| s.to_string()).unwrap_or_default();
        if title.is_empty() {
            return;
        }
        let id = self.ivars().pages.borrow().iter().find(|(_, p)| &***p == page).map(|(id, _)| *id);
        if let Some(id) = id {
            let changed = self.with_doc(|d| {
                let pinned = d.is_pinned(id);
                match d.item_mut(id) {
                    Some(item) if item.tab().is_some_and(|t| t.saved_title != title) => {
                        item.note_page_title(&title, false, pinned);
                        true
                    }
                    _ => false,
                }
            });
            if changed {
                self.save();
                self.reload_sidebar();
            }
        } else if let Some(i) = self.is_little_page(page) {
            self.refresh_little_bar(i);
        }
    }

    /// A page leaving for good: stopped, cut off from ebrowser's delegates, taken off screen, and
    /// anything it had pending about a password dropped.
    pub(crate) fn retire_page(&self, page: &WKWebView) {
        self.forget_find_page(page);
        unsafe {
            page.stopLoading();
            page.setNavigationDelegate(None);
            page.setUIDelegate(None);
        }
        let watched = {
            let mut list = self.ivars().watched_pages.borrow_mut();
            list.iter().position(|p| &**p == page).map(|i| list.swap_remove(i))
        };
        if watched.is_some() {
            let observer: &NSObject = self;
            unsafe {
                page.removeObserver_forKeyPath(observer, &NSString::from_str("title"));
                page.removeObserver_forKeyPath(observer, &NSString::from_str("fullscreenState"));
                for key in ["loading", "canGoBack", "canGoForward", "URL"] {
                    page.removeObserver_forKeyPath(observer, &NSString::from_str(key));
                }
            }
        }
        page.removeFromSuperview();
        self.forget_logins_for_page(page);
    }

    /// ⌘W. A Today tab goes to the Archive and the tab below it (else above) is shown. A pinned
    /// tab or favorite stays in the sidebar: its page is unloaded, as in Arc.
    /// ⌘W: a silent favorite is only deselected and its page runs on, as in Arc (Cra #740, #803,
    /// #804); one away from its pinned page goes back there in the background. Everything else
    /// closes as from its menu.
    fn close_with_command_w(&self, id: Id) {
        use ebrowser_core::close_successor::{PinnedClose, after_pinned, pinned_close};
        let (favorite, away) = self.with_doc(|d| {
            let away = d.item(id).and_then(|i| i.tab()).is_some_and(|t| !t.saved_url.is_empty() && t.url != t.saved_url);
            (d.is_favorite(id), away)
        });
        let page = self.ivars().pages.borrow().get(&id).cloned();
        let audible = page.as_ref().is_some_and(|p| {
            let knows: bool = unsafe { msg_send![&**p, respondsToSelector: sel!(_isPlayingAudio)] };
            knows && unsafe { msg_send![&**p, _isPlayingAudio] }
        });
        let other_pane = self.with_doc(|d| d.pane_tabs(id).into_iter().any(|t| t != id));
        match pinned_close(favorite && !other_pane, false, audible, away) {
            PinnedClose::UnloadToPinnedPage => self.close(id),
            how => {
                self.forget_tidy_undo();
                self.ivars().favorites_closed.borrow_mut().insert(id);
                if how == PinnedClose::DeselectGoingHome {
                    let home = self.with_doc(|d| d.item(id).and_then(|i| i.tab()).map(|t| t.saved_url.clone()));
                    if let (Some(page), Some(home)) = (page, home) {
                        crate::load(&page, &home);
                    }
                }
                let shown = self.ivars().shown_tabs.borrow().newest_first().to_vec();
                let next = after_pinned(id, false, &shown, |t| self.can_go_back_to(t, id));
                self.ivars().selected.set(None);
                self.ivars().shown_tabs.borrow_mut().left(id);
                match next {
                    Some(next) => self.select(next),
                    None => self.show_no_tab(),
                }
            }
        }
    }

    pub(crate) fn close(&self, id: Id) {
        self.forget_tidy_undo();
        let pinned = self.with_doc(|d| d.is_pinned(id));
        let selected = self.ivars().selected.get();
        let shown = self.ivars().split.shown.borrow().clone();
        // A tab not on screen (closed from its row's menu) goes without the window moving.
        if selected != Some(id) && !shown.contains(&id) {
            if !pinned {
                let mut archive = self.ivars().archive.borrow_mut();
                self.with_doc(|d| d.archive_tab(&mut archive, id, ArchiveReason::Manual, Timestamp::now()));
                drop(archive);
                self.save_archive();
            }
            self.forget_pages(&[id]);
            self.save();
            self.reload_sidebar();
            return;
        }
        // A pane of the split on screen: the split shows on with another of its panes.
        let other_pane = self.with_doc(|d| d.pane_tabs(id).into_iter().find(|t| *t != id));
        // A pinned tab or favorite goes back to the tab shown before that still has its page, else
        // to nothing (Cra's CloseSuccessor.afterPinned, #1443).
        let next = if other_pane.is_none() && pinned {
            let shown = self.ivars().shown_tabs.borrow().newest_first().to_vec();
            ebrowser_core::close_successor::after_pinned(id, false, &shown, |t| self.can_go_back_to(t, id))
        } else if other_pane.is_some() {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.archive_tab(&mut archive, id, ArchiveReason::Manual, Timestamp::now()));
            drop(archive);
            self.save_archive();
            other_pane.filter(|t| self.with_doc(|d| d.item(*t).is_some()))
        } else {
            // Cra's CloseSuccessor: the tab a link in it opened, else the one whose link opened it,
            // then back through the tabs shown before, then a Today row in sight beside it, the one
            // above first; never a tab hidden in a closed folder (Arc).
            let loaded = self.loaded_tabs_in_sight();
            let (list, opened, opened_from) = self.with_doc(|d| {
                let list = if d.is_in_today(id) {
                    d.tabs_in_sight_around(id, &self.ivars().prefs.borrow(), loaded.as_ref().map(|l| l as &dyn Fn(Id) -> bool))
                } else {
                    Vec::new()
                };
                (list, d.tabs_opened_by(id), d.item(id).and_then(|i| i.tab()).and_then(|t| t.referrer_id))
            });
            let shown = self.ivars().shown_tabs.borrow().newest_first().to_vec();
            let next = ebrowser_core::close_successor::next(id, &opened, opened_from, &shown, |t| self.can_go_back_to(t, id), &list);
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.archive_tab(&mut archive, id, ArchiveReason::Manual, Timestamp::now()));
            drop(archive);
            self.save_archive();
            next
        };
        self.forget_pages(&[id]);
        self.ivars().selected.set(None);
        self.save();
        match next {
            Some(next) => self.select(next),
            None => self.show_no_tab(),
        }
    }

    /// A tab a close of `closing` can go back to: still a tab, in the same space, with its page.
    fn can_go_back_to(&self, tab: Id, closing: Id) -> bool {
        let has_page = self.ivars().pages.borrow().contains_key(&tab);
        ebrowser_core::close_successor::counts(has_page, self.ivars().favorites_closed.borrow().contains(&tab))
            && self.with_doc(|d| d.item(tab).is_some_and(|i| i.is_tab()) && d.space_of_item(tab) == d.space_of_item(closing))
    }

    /// Shows tab `id`, bringing its space forward.
    fn select(&self, id: Id) {
        // Only a tab there is: an id from a menu or a row may name one archived meanwhile, and
        // selecting it would make a blank page for nothing.
        if !self.with_doc(|d| d.item(id).is_some_and(|i| i.tab().is_some())) {
            return;
        }

        // So does the "Save password?" card.
        if self.ivars().selected.get() != Some(id) {
            self.dismiss_save_prompt();
        }
        if let Some(space) = self.with_doc(|d| d.space_of_item(id)) {
            self.ivars().space.set(Some(space));
        }
        // The tab left behind is the newest one a close goes back to (a space switch too, as Arc).
        if let Some(old) = self.ivars().selected.get().filter(|old| *old != id) {
            self.ivars().shown_tabs.borrow_mut().left(old);
            // Its last look, for the tab switcher's card.
            for pane in self.with_doc(|d| d.pane_tabs(old)) {
                self.switcher_capture(pane);
            }
        }
        self.ivars().selected.set(Some(id));
        // Picked again, a favorite ⌘W deselected counts as a tab to go back to.
        self.ivars().favorites_closed.borrow_mut().remove(&id);
        if let (Some(space), Some(window)) = (self.ivars().space.get(), self.ivars().window_id.get())
            && let Some(w) = self.ivars().prefs.borrow_mut().window_mut(window) {
                w.focused_space_id = Some(space);
                w.selected_tab_per_space.insert(space, id);
            }
        self.note_shown(id);
        self.with_doc(|d| {
            if let Some(tab) = d.tab_mut(id) {
                tab.time_last_active_at = Some(Timestamp::now());
            }
        });
        // In a closed folder the tab shows under the outermost closed one (Arc).
        self.with_doc(|d| self.ivars().prefs.borrow_mut().peek_shown_tab(d, id));
        // In a split, the pane with the keyboard; the split shows with it.
        self.with_doc(|d| d.set_split_focus(id));
        let leaving = self.ivars().split.shown.borrow().clone();
        self.show_panes(id);
        // A video playing in a page left behind goes on in its own window (Arc's automatic
        // Picture in Picture).
        let shown = self.ivars().split.shown.borrow().clone();
        for left in leaving.iter().filter(|t| !shown.contains(t)) {
            self.auto_picture_in_picture(*left);
        }
        // A page back on screen takes its video home.
        for back in shown.iter().filter(|t| !leaving.contains(t)) {
            self.picture_in_picture_home(*back);
        }
        if let Some(page) = self.ivars().pages.borrow().get(&id).cloned()
            && let Some(window) = self.ivars().window.borrow().as_ref()
                && !self.ivars().split.shown.borrow().is_empty() && self.ivars().bar.borrow().is_none() {
                    window.makeFirstResponder(Some(&page));
                }
        let url = self.with_doc(|d| d.item(id).and_then(|i| i.tab()).map(|t| t.url.clone())).unwrap_or_default();
        self.show_address(if url == NEW_TAB_URL { "" } else { &url });
        self.reload_sidebar();
        // A Peek waits behind another tab and is there again with its own.
        self.peek_follows_tab(Some(id));
    }

    /// No tab shown in this space: an empty page and the address field ready.
    fn show_no_tab(&self) {
        // A Peek waits for its tab; the card has nothing to sit over.
        self.peek_follows_tab(None);
        self.dismiss_save_prompt();
        if let Some(old) = self.ivars().selected.get() {
            self.ivars().shown_tabs.borrow_mut().left(old);
        }
        self.ivars().selected.set(None);
        self.clear_panes();
        // A hidden sidebar comes out: with no tab, there is nothing else to show.
        if !self.sidebar_visible() {
            self.apply_sidebar_layout(true);
        }
        self.show_address("");
        self.reload_sidebar();
        self.focus_address();
    }

    /// Switches the window to `space`, showing the tab it showed there last.
    pub(crate) fn focus_space(&self, space: Id) {
        if self.ivars().space.get() == Some(space) {
            return;
        }
        self.ivars().picks.borrow_mut().clear(None);
        self.ivars().space.set(Some(space));
        let remembered = {
            let mut prefs = self.ivars().prefs.borrow_mut();
            let window = self.ivars().window_id.get().and_then(|w| prefs.window_mut(w));
            window.and_then(|w| {
                w.focused_space_id = Some(space);
                w.selected_tab_per_space.get(&space).copied()
            })
        };
        // The remembered tab must still be in this space (it may have moved to another since);
        // a favorite belongs to every space.
        let in_space = |t: &Id| {
            self.with_doc(|d| {
                d.item(*t).is_some_and(|i| i.is_tab())
                    && matches!(d.root_container(*t), Some(k) if k.space_id() == space || matches!(k, ebrowser_core::sidebar::ContainerKind::Favorites { .. }))
            })
        };
        match remembered.filter(in_space) {
            Some(tab) => self.select(tab),
            None => self.show_no_tab(),
        }
        self.save_windows();
    }

    fn focus_space_offset(&self, offset: isize) {
        let Some(current) = self.ivars().space.get() else { return };
        if let Some(next) = self.with_doc(|d| d.space_at_offset(current, offset)) {
            self.focus_space(next);
        }
    }

    fn rename_space_dialog(&self, space: Id) {
        let Some(current) = self.with_doc(|d| d.space(space).map(|s| s.title.clone())) else { return };
        let message = format!("Rename “{current}”");
        let Some(answer) = ui::ask(self.mtm(), &message, "", "Rename", &[("Name", &current)]) else { return };
        if let Some(name) = renamed_title(&answer[0], &current) {
            self.with_doc(|d| {
                if let Some(s) = d.space_mut(space) {
                    s.title = name;
                }
            });
            self.save();
            self.reload_sidebar();
        }
    }

    fn delete_space_dialog(&self, space: Id) {
        let Some(title) = self.with_doc(|d| (d.space_order.len() > 1).then(|| d.space(space).map(|s| s.title.clone())).flatten()) else {
            return;
        };
        let message = format!("Delete “{title}”?");
        if ui::ask(self.mtm(), &message, "Its tabs go to the Archive.", "Delete", &[]).is_none() {
            return;
        }
        let gone: Vec<Id> = self.with_doc(|d| {
            let s = d.space(space).cloned();
            s.map(|s| {
                [s.favorites_container_id, s.pinned_container_id, s.today_container_id]
                    .iter()
                    .flat_map(|c| d.tabs_under(*c))
                    .map(|t| t.id)
                    .collect()
            })
            .unwrap_or_default()
        });
        let deleted = {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.delete_space(space, &mut archive, Timestamp::now()))
        };
        if !deleted {
            return;
        }
        self.forget_pages(&gone);
        let fallback = self.with_doc(|d| d.ordered_spaces().first().map(|s| s.id));
        self.ivars().prefs.borrow_mut().forget_space(space, fallback);
        // The Archive first: cut short between the two, a tab is at worst in both, never in neither.
        self.save_archive();
        self.save();
        if self.ivars().space.get() == Some(space) {
            self.ivars().space.set(None);
            if let Some(f) = fallback {
                self.focus_space(f);
            }
        } else {
            self.reload_sidebar();
        }
    }

    /// Preset `index` of Cra's list, or 999 for the first space's Auto pair.
    fn apply_theme(&self, space: Id, index: usize) {
        let theme = if index == 999 {
            Some(SpaceTheme::first_space())
        } else {
            SpaceTheme::presets().get(index).map(|(_, t)| t.clone())
        };
        let Some(theme) = theme else { return };
        self.with_doc(|d| {
            if let Some(s) = d.space_mut(space) {
                s.theme = theme;
            }
        });
        self.save();
        self.reload_sidebar();
    }

    /// The tab's page, made and loaded the first time it is shown.
    fn page(&self, id: Id) -> Retained<WKWebView> {
        if let Some(p) = self.ivars().pages.borrow().get(&id) {
            return p.clone();
        }
        let mtm = self.mtm();
        let config = self.page_configuration();
        // The space's profile keeps its own cookies and site data.
        unsafe { config.setWebsiteDataStore(&self.data_store(self.profile_of_tab(id))) };
        let page = crate::page_view::PageView::make(mtm, &config);
        page.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        self.attach_page(&page);
        unsafe { page.setAllowsBackForwardNavigationGestures(true) };
        // A page put to sleep comes back with its back and forward list; another loads its address.
        let url = self.with_doc(|d| d.item(id).and_then(|i| i.tab()).map(|t| t.url.clone()));
        if !self.wake_page(id, &page)
            && let Some(url) = url {
                load(&page, &url);
            }
        // A muted tab's page starts without sound.
        if self.with_doc(|d| d.item(id).and_then(|i| i.tab()).is_some_and(|t| t.muted)) {
            picks::set_page_muted(&page, true);
        }
        self.ivars().pages.borrow_mut().insert(id, page.clone());
        page
    }

    fn selected_page(&self) -> Option<Retained<WKWebView>> {
        let id = self.ivars().selected.get()?;
        self.ivars().pages.borrow().get(&id).cloned()
    }

    /// A page committed or finished: its tab takes the page's address and title.
    fn page_changed(&self, web_view: &WKWebView) {
        let id = self.ivars().pages.borrow().iter().find(|(_, p)| &***p == web_view).map(|(id, _)| *id);
        let Some(id) = id else { return };
        let url = unsafe { web_view.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string());
        let title = unsafe { web_view.title() }.map(|s| s.to_string());
        self.with_doc(|d| {
            let pinned = d.is_pinned(id);
            if let Some(item) = d.item_mut(id) {
                if let (Some(url), Some(tab)) = (&url, item.tab_mut()) {
                    tab.navigated(url, pinned);
                }
                if let Some(title) = title.as_ref().filter(|t| !t.is_empty()) {
                    item.note_page_title(title, false, pinned);
                }
            }
        });
        if self.ivars().selected.get() == Some(id) {
            // Not over what the user is typing, and not a blank page's placeholder.
            let editing = self.ivars().address.borrow().as_ref().is_some_and(|f| f.currentEditor().is_some());
            if let Some(url) = url.as_ref().filter(|u| !editing && u.as_str() != "about:blank") {
                self.show_address(url);
            }
        }
        self.save();
        self.reload_sidebar();
    }

    // MARK: Views

    fn build_window(&self, saved_frame: Option<FrameRect>, sw: f64) {
        let mtm = self.mtm();
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(120.0, 120.0, 1280.0, 820.0),
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str("ebrowser"));
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setMinSize(objc2_foundation::NSSize::new(640.0, 400.0));
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        if let Some(f) = saved_frame {
            window.setFrame_display(rect(f.x, f.y, f.width, f.height), false);
        }

        let content = window.contentView().expect("a window has a content view");
        let bounds = content.bounds();
        let (w, h) = (bounds.size.width, bounds.size.height);
        let fill = NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable;

        // Under everything: the window's material, which see-through themes let show.
        let material = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), bounds);
        material.setMaterial(NSVisualEffectMaterial::UnderWindowBackground);
        material.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        material.setState(NSVisualEffectState::FollowsWindowActiveState);
        material.setAutoresizingMask(fill);
        content.addSubview(&material);

        // The space's colour over the whole window, as in Arc.
        let gradient = GradientView::new(mtm, bounds);
        gradient.setAutoresizingMask(fill);
        content.addSubview(&gradient);

        // The sidebar, laid out from the top.
        let sidebar = FlippedView::new(mtm, rect(0.0, 0.0, sw, h));
        // Links, text and files dragged in from other apps open as tabs where they are let go.
        drag::accept_links(&sidebar);
        sidebar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        content.addSubview(&sidebar);

        let address_box = ui::fill_box(mtm, rect(8.0, TITLEBAR_INSET, sw - 16.0, 34.0), None, 10.0);
        sidebar.addSubview(&address_box);
        let address = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        address.setFrame(rect(18.0, TITLEBAR_INSET + 8.0, sw - 36.0 - site_menu::BUTTON, 18.0));
        address.setBezeled(false);
        address.setDrawsBackground(false);
        address.setFocusRingType(NSFocusRingType::None);
        address.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        address.setPlaceholderString(Some(&NSString::from_str("Search or Enter URL…")));
        unsafe {
            address.setTarget(Some(self));
            address.setAction(Some(sel!(addressEntered:)));
            // Return only: a field ends editing whenever focus moves (another tab clicked, ⌘W, a click in
            // the page), and its text would be loaded into whichever tab is selected by then.
            if let Some(cell) = address.cell() {
                cell.setSendsActionOnEndEditing(false);
            }
        }
        sidebar.addSubview(&address);
        self.build_site_button(mtm, &sidebar, sw - 8.0 - site_menu::BUTTON_GAP, TITLEBAR_INSET);
        self.build_sidebar_header(&sidebar);

        let list_top = TITLEBAR_INSET + ADDRESS_ROW;
        let scroll = space_swipe::ListScrollView::make(mtm, rect(8.0, list_top, sw - 16.0, h - list_top - DOCK_HEIGHT - 12.0));
        scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        let list = FlippedView::new(mtm, rect(0.0, 0.0, sw - 16.0, 10.0));
        scroll.setDocumentView(Some(&list));
        sidebar.addSubview(&scroll);
        // Rows are made as they scroll into view (see fill_sidebar_rows).
        let clip = scroll.contentView();
        clip.setPostsBoundsChangedNotifications(true);
        unsafe {
            objc2_foundation::NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                self.as_any(),
                sel!(sidebarScrolled:),
                Some(objc2_app_kit::NSViewBoundsDidChangeNotification),
                Some(&clip),
            )
        };

        let dock = FlippedView::new(mtm, rect(8.0, h - DOCK_HEIGHT - 6.0, sw - 16.0, DOCK_HEIGHT));
        // Flipped: a flexible top margin keeps it at the bottom.
        dock.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
        sidebar.addSubview(&dock);

        // The page, inset so the space's colour frames it, with Arc's rounded corners.
        // Each pane has the corners: a split shows the colour between its panes.
        let page_area = split::SplitArea::new(mtm, rect(sw, PAGE_INSET, (w - sw - PAGE_INSET).max(0.0), (h - 2.0 * PAGE_INSET).max(0.0)));
        page_area.setAutoresizingMask(fill);
        // A link over the drop region, a gap or a pane's bar goes where one over a page goes.
        drag::accept_links(&page_area);
        content.addSubview(&page_area);

        window.makeKeyAndOrderFront(None);

        *self.ivars().window.borrow_mut() = Some(window);
        *self.ivars().material.borrow_mut() = Some(material);
        *self.ivars().gradient.borrow_mut() = Some(gradient);
        *self.ivars().sidebar.borrow_mut() = Some(sidebar);
        *self.ivars().sidebar_scroll.borrow_mut() = Some(scroll);
        *self.ivars().sidebar_list.borrow_mut() = Some(list);
        *self.ivars().dock.borrow_mut() = Some(dock);
        *self.ivars().page_area.borrow_mut() = Some(page_area.into_super());
        *self.ivars().address_box.borrow_mut() = Some(address_box);
        *self.ivars().address.borrow_mut() = Some(address);
        // Over the page's edge, so the sidebar's edge can be dragged.
        self.add_resize_handle(sw);
        self.watch_pane_clicks();
        self.watch_little_keys();
        // ⌥⌘N from every app (Settings ▸ Links), and idle Little Windows to the Archive.
        global_hotkey::set(self.ivars().settings.borrow().little_window_shortcut_everywhere);
        self.start_little_archive();
        self.watch_key_ring_clicks();
        self.watch_escape();
        self.watch_undo();
        // As windows.json left it: hidden, the page fills the window.
        self.apply_sidebar_layout(false);
    }

    fn show_address(&self, text: &str) {
        if let Some(field) = self.ivars().address.borrow().as_ref() {
            field.setStringValue(&NSString::from_str(text));
        }
        self.update_site_button(text);
    }

    fn focus_address(&self) {
        let window = self.ivars().window.borrow().clone();
        let field = self.ivars().address.borrow().clone();
        if let (Some(window), Some(field)) = (window, field) {
            window.makeFirstResponder(Some(&field));
        }
    }

    fn build_menu(&self) {
        let center = objc2_foundation::NSNotificationCenter::defaultCenter();
        unsafe {
            center.addObserver_selector_name_object(self.as_any(), sel!(menuTrackingBegan:), Some(objc2_app_kit::NSMenuDidBeginTrackingNotification), None);
            center.addObserver_selector_name_object(self.as_any(), sel!(menuTrackingEnded:), Some(objc2_app_kit::NSMenuDidEndTrackingNotification), None);
        }
        let mtm = self.mtm();
        let bar = NSMenu::new(mtm);
        let cmd = NSEventModifierFlags::Command;
        let shift_cmd = cmd | NSEventModifierFlags::Shift;

        let app_menu = submenu(mtm, &bar, "ebrowser");
        add_item(mtm, &app_menu, "Settings…", Some(sel!(showSettings:)), ",", cmd);
        app_menu.addItem(&NSMenuItem::separatorItem(mtm));
        add_item(mtm, &app_menu, "Hide ebrowser", Some(sel!(hide:)), "h", cmd);
        add_item(mtm, &app_menu, "Hide Others", Some(sel!(hideOtherApplications:)), "h", cmd | NSEventModifierFlags::Option);
        add_item(mtm, &app_menu, "Show All", Some(sel!(unhideAllApplications:)), "", NSEventModifierFlags::empty());
        app_menu.addItem(&NSMenuItem::separatorItem(mtm));
        add_item(mtm, &app_menu, "Quit ebrowser", Some(sel!(terminate:)), "q", cmd);

        let file = submenu(mtm, &bar, "File");
        add_item(mtm, &file, "New Tab", Some(sel!(newTab:)), "t", cmd);
        add_item(mtm, &file, "New Little Window", Some(sel!(newLittleWindow:)), "n", cmd | NSEventModifierFlags::Option);
        add_item(mtm, &file, "New Space…", Some(sel!(newSpace:)), "", NSEventModifierFlags::empty());
        add_item(mtm, &file, "New Folder", Some(sel!(newFolder:)), "", NSEventModifierFlags::empty());
        add_item(mtm, &file, "Open Location", Some(sel!(openLocation:)), "l", cmd);
        add_item(mtm, &file, "Close Tab", Some(sel!(closeTab:)), "w", cmd);
        // Cra's Close Window ⇧⌘W: the key window's own close, so a window in full screen leaves
        // it first (windowShouldClose:).
        let close_window = add_item(mtm, &file, "Close Window", Some(sel!(performClose:)), "w", shift_cmd);
        unsafe { close_window.setTarget(None) };
        add_item(mtm, &file, "Reopen Closed Tab", Some(sel!(reopenClosedTab:)), "t", shift_cmd);

        // Without an Edit menu, ⌘C, ⌘V and the rest don't reach text fields.
        let edit = submenu(mtm, &bar, "Edit");
        add_item(mtm, &edit, "Undo", Some(sel!(undo:)), "z", cmd);
        add_item(mtm, &edit, "Redo", Some(sel!(redo:)), "z", shift_cmd);
        add_item(mtm, &edit, "Cut", Some(sel!(cut:)), "x", cmd);
        add_item(mtm, &edit, "Copy", Some(sel!(copy:)), "c", cmd);
        add_item(mtm, &edit, "Paste", Some(sel!(paste:)), "v", cmd);
        add_item(mtm, &edit, "Select All", Some(sel!(selectAll:)), "a", cmd);
        edit.addItem(&NSMenuItem::separatorItem(mtm));
        // Cra's Edit ▸ Find (FindCommand), by Cra's ids.
        add_item(mtm, &edit, "Find…", Some(sel!(find:)), "f", cmd);
        add_item(mtm, &edit, "Find Next", Some(sel!(findNext:)), "g", cmd);
        add_item(mtm, &edit, "Find Previous", Some(sel!(findPrevious:)), "g", shift_cmd);
        add_item(mtm, &edit, "Use Selection for Find", Some(sel!(useSelectionForFind:)), "e", cmd);

        let view = submenu(mtm, &bar, "View");
        add_item(mtm, &view, "Hide Sidebar", Some(sel!(hideOrShowSidebar:)), "s", cmd);
        add_item(mtm, &view, "Show Toolbar", Some(sel!(toggleToolbar:)), "d", shift_cmd);
        view.addItem(&NSMenuItem::separatorItem(mtm));
        // macOS's own action: the key window answers, and names it Enter or Exit Full Screen.
        let full = add_item(mtm, &view, "Enter Full Screen", Some(sel!(toggleFullScreen:)), "f", cmd | NSEventModifierFlags::Control);
        unsafe { full.setTarget(None) };
        view.addItem(&NSMenuItem::separatorItem(mtm));
        add_item(mtm, &view, "Reload Page", Some(sel!(reloadPage:)), "r", cmd);
        // Also the site menu's Ad Blocking row (Settings ▸ Privacy ▸ Block ads and trackers).
        add_item(mtm, &view, "Ad Blocking on This Site", Some(sel!(toggleSiteBlocking:)), "", NSEventModifierFlags::empty());
        add_item(mtm, &view, "Force Reload Page", Some(sel!(hardReload:)), "r", shift_cmd);
        add_item(mtm, &view, "Stop Loading", Some(sel!(stop:)), ".", cmd);
        add_item(mtm, &view, "Back", Some(sel!(goBack:)), "[", cmd);
        add_item(mtm, &view, "Forward", Some(sel!(goForward:)), "]", cmd);
        view.addItem(&NSMenuItem::separatorItem(mtm));
        add_item(mtm, &view, "Zoom In", Some(sel!(zoomIn:)), "=", cmd);
        add_item(mtm, &view, "Zoom Out", Some(sel!(zoomOut:)), "-", cmd);
        add_item(mtm, &view, "Actual Size", Some(sel!(resetZoom:)), "0", cmd);
        view.addItem(&NSMenuItem::separatorItem(mtm));
        // Arc's View menu: Add Split View ⌃⇧=, Close this Split Pane ⌃⇧-, and ⌃⇧1–4 for the panes.
        let ctrl_shift = NSEventModifierFlags::Control | NSEventModifierFlags::Shift;
        let none = NSEventModifierFlags::empty();
        add_item(mtm, &view, "Add Split View", Some(sel!(addSplitView:)), "=", ctrl_shift);
        add_item(mtm, &view, "Close this Split Pane", Some(sel!(closeSplitPane:)), "-", ctrl_shift);
        add_item(mtm, &view, "Separate Page from Split View", Some(sel!(separateFromSplit:)), "", none);
        add_item(mtm, &view, "Expand Current Split", Some(sel!(expandSplitPane:)), "", none);
        add_item(mtm, &view, "Flip Split View Orientation", Some(sel!(flipSplitOrientation:)), "", none);
        add_item(mtm, &view, "Switch to Next Split View", Some(sel!(nextSplitPane:)), "", none);
        add_item(mtm, &view, "Switch to Previous Split View", Some(sel!(previousSplitPane:)), "", none);
        for n in 1..=4 {
            let item = add_item(mtm, &view, &format!("Switch to Split View {n}"), Some(sel!(splitPane:)), &n.to_string(), ctrl_shift);
            item.setTag(n);
        }
        view.addItem(&NSMenuItem::separatorItem(mtm));
        add_item(mtm, &view, "Open Library", Some(sel!(openLibrary:)), "l", shift_cmd);
        add_item(mtm, &view, "Downloads", Some(sel!(viewDownloads:)), "l", cmd | NSEventModifierFlags::Option);
        add_item(mtm, &view, "Archived Tabs", Some(sel!(viewArchive:)), "", NSEventModifierFlags::empty());
        add_item(mtm, &view, "View History", Some(sel!(viewHistory:)), "y", cmd);
        add_item(mtm, &view, "Close Library", Some(sel!(closeLibrary:)), "\u{1b}", NSEventModifierFlags::empty());

        let tabs = submenu(mtm, &bar, "Tabs");
        add_item(mtm, &tabs, "Pin/Unpin Tab", Some(sel!(togglePin:)), "d", cmd);
        add_item(mtm, &tabs, "Add to Favorites", Some(sel!(addFavorite:)), "", NSEventModifierFlags::empty());
        add_item(mtm, &tabs, "Copy URL", Some(sel!(copyURL:)), "c", shift_cmd);
        add_item(mtm, &tabs, "Copy URL as Markdown", Some(sel!(copyURLMarkdown:)), "c", shift_cmd | NSEventModifierFlags::Option);
        tabs.addItem(&NSMenuItem::separatorItem(mtm));
        // Cra's keys: ⌥⌘↓ and ⌥⌘↑ (also ⇧⌘] and ⇧⌘[), ⌃⇥ and ⌃⇧⇥, ⌘1–⌘9.
        let down = char::from_u32(0xF701).map(String::from).unwrap_or_default();
        let up = char::from_u32(0xF700).map(String::from).unwrap_or_default();
        add_item(mtm, &tabs, "Next Tab", Some(sel!(nextTab:)), &down, cmd | NSEventModifierFlags::Option);
        add_item(mtm, &tabs, "Previous Tab", Some(sel!(previousTab:)), &up, cmd | NSEventModifierFlags::Option);
        add_item(mtm, &tabs, "Reveal Tab in Sidebar", Some(sel!(revealTab:)), " ", NSEventModifierFlags::Control);
        add_item(mtm, &tabs, "Next Recent Tab", Some(sel!(recentTab:)), "\t", NSEventModifierFlags::Control);
        add_item(mtm, &tabs, "Previous Recent Tab", Some(sel!(recentTabBackward:)), "\t", NSEventModifierFlags::Control | NSEventModifierFlags::Shift);
        add_item(mtm, &tabs, "Next Recent Tab in All Spaces", Some(sel!(recentTabAllSpaces:)), "\t", NSEventModifierFlags::Control | NSEventModifierFlags::Option);
        add_item(
            mtm,
            &tabs,
            "Previous Recent Tab in All Spaces",
            Some(sel!(recentTabAllSpacesBackward:)),
            "\t",
            NSEventModifierFlags::Control | NSEventModifierFlags::Option | NSEventModifierFlags::Shift,
        );
        let go_to = submenu(mtm, &tabs, "Go to Tab");
        for n in 1..=9 {
            let title = if n == 9 { "Last Tab".to_string() } else { format!("Tab {n}") };
            let item = add_item(mtm, &go_to, &title, Some(sel!(selectItem:)), &n.to_string(), cmd);
            item.setTag(n);
        }
        tabs.addItem(&NSMenuItem::separatorItem(mtm));
        add_item(mtm, &tabs, "Expand Peek", Some(sel!(expandPeek:)), "o", cmd);
        // Arc: Show Little Arc "Open In" Menu ⇧⌘O.
        add_item(mtm, &tabs, "Show \"Open In\" Menu", Some(sel!(littleSpacesMenu:)), "o", shift_cmd);

        // Cra's keys: ⌘⌥→ and ⌘⌥← step through spaces, ⌃1–⌃9 go to one.
        let spaces = submenu(mtm, &bar, "Spaces");
        let cmd_opt = cmd | NSEventModifierFlags::Option;
        add_item(mtm, &spaces, "Next Space", Some(sel!(nextSpace:)), &ui::arrow(true), cmd_opt);
        add_item(mtm, &spaces, "Previous Space", Some(sel!(previousSpace:)), &ui::arrow(false), cmd_opt);
        spaces.addItem(&NSMenuItem::separatorItem(mtm));
        for n in 1..=9 {
            let item = add_item(mtm, &spaces, &format!("Go to Space {n}"), Some(sel!(goToSpace:)), &n.to_string(), NSEventModifierFlags::Control);
            item.setTag(n);
        }
        spaces.addItem(&NSMenuItem::separatorItem(mtm));
        add_item(mtm, &spaces, "Rename Space…", Some(sel!(renameSpace:)), "", NSEventModifierFlags::empty());
        add_item(mtm, &spaces, "Change Space Icon…", Some(sel!(changeSpaceIcon:)), "", NSEventModifierFlags::empty());
        let themes = submenu(mtm, &spaces, "Theme");
        for (i, (name, _)) in SpaceTheme::presets().iter().enumerate() {
            add_item(mtm, &themes, name, Some(sel!(setTheme:)), "", NSEventModifierFlags::empty()).setTag(i as isize);
        }
        add_item(mtm, &themes, "Auto (follows macOS)", Some(sel!(setTheme:)), "", NSEventModifierFlags::empty()).setTag(999);
        add_item(mtm, &spaces, "Delete Space…", Some(sel!(deleteSpace:)), "", NSEventModifierFlags::empty());

        let window_menu = submenu(mtm, &bar, "Window");
        add_item(mtm, &window_menu, "Minimize", Some(sel!(performMiniaturize:)), "m", cmd);
        add_item(mtm, &window_menu, "Zoom", Some(sel!(performZoom:)), "", NSEventModifierFlags::empty());
        window_menu.addItem(&NSMenuItem::separatorItem(mtm));
        add_item(mtm, &window_menu, "Browser Window", Some(sel!(showMainWindow:)), "", NSEventModifierFlags::empty());

        let app = NSApplication::sharedApplication(mtm);
        app.setMainMenu(Some(&bar));
        self.load_shortcuts(&bar);
        app.setWindowsMenu(Some(&window_menu));
    }

    /// The browser window, back on screen after it was closed.
    fn show_main_window(&self) {
        self.come_back_from_menu_bar();
        let Some(window) = self.ivars().window.borrow().clone() else { return };
        window.makeKeyAndOrderFront(None);
        self.update_edge_watch();
    }
}

/// A data-folder file, or what `fresh` makes when there is none or it can't be read (it is then
/// set aside, never overwritten). True when it was made fresh.
pub(crate) fn load_file<T: serde::de::DeserializeOwned>(path: &std::path::Path, fresh: impl FnOnce() -> T) -> (T, bool) {
    match store::load(path, fresh) {
        Ok(Loaded::Read(v)) => (v, false),
        Ok(Loaded::Fresh(v)) => (v, true),
        Ok(Loaded::SetAside(v, aside)) => {
            eprintln!("ebrowser: {} couldn't be read; set aside as {}", path.display(), aside.display());
            (v, true)
        }
        Err(e) => {
            // Starting fresh here could overwrite the file once it reads again: stop instead.
            eprintln!("ebrowser: reading {}: {e}", path.display());
            std::process::exit(1);
        }
    }
}

/// The value is copied here, as it is now, and the disk thread makes the file's text and writes
/// it, in the order the saves came. Copying is a fraction of making the JSON (some 1.5 ms against
/// 25 ms for a full Archive), so the window doesn't wait on either that or the disk.
pub(crate) fn save_file<T: serde::Serialize + Clone + Send + 'static>(path: &std::path::Path, value: &T) {
    let value = value.clone();
    let path = path.to_path_buf();
    work::on_disk(move || {
        if let Err(e) = store::text_of(&value).and_then(|text| store::save_text(&path, &text)) {
            eprintln!("ebrowser: saving {}: {e}", path.display());
        }
    });
}

/// Loads `url` in `page`. A file on this Mac needs WebKit's file loading, with read access granted:
/// to its folder, so the images and styles saved next to it come too (as Safari does). Pages never
/// get here with a file: their links and pop-ups are left to WebKit, which keeps web pages off
/// files; only the address bar, a restored tab and a link from another app load one.
fn load(page: &WKWebView, url: &str) {
    let Some(nsurl) = NSURL::URLWithString(&NSString::from_str(url)) else {
        eprintln!("ebrowser: not a URL: {url}");
        return;
    };
    if nsurl.isFileURL() {
        let folder = nsurl.URLByDeletingLastPathComponent().unwrap_or_else(|| nsurl.clone());
        unsafe { page.loadFileURL_allowingReadAccessToURL(&nsurl, &folder) };
        return;
    }
    let request = NSURLRequest::requestWithURL(&nsurl);
    unsafe { page.loadRequest(&request) };
}

fn main() {
    // Started again as the icon decoder: decodes in its sandbox and never comes back.
    if std::env::args().nth(1).as_deref() == Some(icon_sandbox::FLAG) {
        icon_sandbox::run_helper();
    }
    let mtm = MainThreadMarker::new().expect("ebrowser starts on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let delegate = AppDelegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
