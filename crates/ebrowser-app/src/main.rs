//! ebrowser's macOS app: an AppKit window with Arc's sidebar on the left and a WKWebView page.
//! Decisions live in ebrowser-core; this file only wires them to AppKit and WebKit.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use ebrowser_core::archive::{ArchiveReason, ArchivedItem};
use ebrowser_core::store::{self, Loaded};
use ebrowser_core::typed;
use ebrowser_core::windows::{FrameRect, WindowPrefs};
use ebrowser_core::{AppSettings, Id, SidebarDocument, Timestamp};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSAutoresizingMaskOptions, NSBackingStoreType,
    NSButton, NSEventModifierFlags, NSFont, NSLayoutAttribute, NSLineBreakMode,
    NSMenu, NSMenuItem, NSStackView, NSStackViewGravity, NSTextField, NSUserInterfaceLayoutOrientation,
    NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView, NSWindow,
    NSWindowDelegate, NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{NSNotification, NSPoint, NSRect, NSSize, NSString, NSURL, NSURLRequest};
use objc2_web_kit::{
    WKNavigation, WKNavigationAction, WKNavigationDelegate, WKUIDelegate, WKWebView, WKWebViewConfiguration,
    WKWindowFeatures,
};

/// The narrowest and widest sidebar a saved width may give.
const SIDEBAR_WIDTHS: (f64, f64) = (200.0, 480.0);
/// Room for the traffic lights above the sidebar's contents.
const TITLEBAR_INSET: f64 = 38.0;
const NEW_TAB_URL: &str = "about:blank";

fn data_folder() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/Application Support/ebrowser")
}

fn home_directory() -> String {
    std::env::var("HOME").unwrap_or_default()
}

#[derive(Default)]
struct Ivars {
    sidebar_path: RefCell<PathBuf>,
    doc: RefCell<Option<SidebarDocument>>,
    settings: RefCell<AppSettings>,
    prefs: RefCell<WindowPrefs>,
    archive: RefCell<Vec<ArchivedItem>>,
    /// This window's entry in windows.json.
    window_id: Cell<Option<Id>>,
    space: Cell<Option<Id>>,
    selected: Cell<Option<Id>>,
    window: RefCell<Option<Retained<NSWindow>>>,
    page_area: RefCell<Option<Retained<NSView>>>,
    address: RefCell<Option<Retained<NSTextField>>>,
    tab_list: RefCell<Option<Retained<NSStackView>>>,
    /// The sidebar row buttons' tags, mapped to their tabs.
    row_ids: RefCell<Vec<Id>>,
    pages: RefCell<HashMap<Id, Retained<WKWebView>>>,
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
            self.launch();
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn should_terminate_after_last_window_closed(&self, _app: &NSApplication) -> bool {
            true
        }

        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _notification: &NSNotification) {
            self.save();
            self.save_windows();
        }

        /// Coming back to the app is when Arc's archive pass catches up with idle Today tabs.
        #[unsafe(method(applicationDidBecomeActive:))]
        fn did_become_active(&self, _notification: &NSNotification) {
            if self.ivars().doc.borrow().is_some() && self.auto_archive() > 0 {
                self.reload_sidebar();
            }
        }
    }

    unsafe impl NSWindowDelegate for AppDelegate {
        #[unsafe(method(windowWillClose:))]
        fn window_will_close(&self, _notification: &NSNotification) {
            self.save_windows();
        }
    }

    unsafe impl WKNavigationDelegate for AppDelegate {
        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.page_changed(web_view);
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, web_view: &WKWebView, _navigation: Option<&WKNavigation>) {
            self.page_changed(web_view);
        }
    }

    unsafe impl WKUIDelegate for AppDelegate {
        /// A link with target=_blank or window.open: a new tab beside the page, as in Arc.
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn create_web_view(
            &self,
            _web_view: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            let url = unsafe { action.request().URL() }.and_then(|u| u.absoluteString());
            if let Some(url) = url {
                self.open_tab(&url.to_string());
            }
            None
        }
    }

    impl AppDelegate {
        #[unsafe(method(addressEntered:))]
        fn address_entered(&self, sender: &NSTextField) {
            let text = sender.stringValue().to_string();
            if text.trim().is_empty() {
                return;
            }
            let engine = self.ivars().settings.borrow().search_engine;
            let url = typed::destination(&text, engine, &home_directory());
            match self.ivars().selected.get() {
                Some(id) => self.navigate(id, &url),
                None => self.open_tab(&url),
            }
        }

        #[unsafe(method(rowClicked:))]
        fn row_clicked(&self, sender: &NSButton) {
            let tag = sender.tag();
            let id = self.ivars().row_ids.borrow().get(tag as usize).copied();
            if let Some(id) = id {
                self.select(id);
            }
        }

        #[unsafe(method(newTab:))]
        fn new_tab(&self, _sender: Option<&AnyObject>) {
            self.open_tab(NEW_TAB_URL);
            self.focus_address();
        }

        #[unsafe(method(closeTab:))]
        fn close_tab(&self, _sender: Option<&AnyObject>) {
            if let Some(id) = self.ivars().selected.get() {
                self.close(id);
            }
        }

        /// ⇧⌘T: the tab closed last, back at its place.
        #[unsafe(method(reopenClosedTab:))]
        fn reopen_closed_tab(&self, _sender: Option<&AnyObject>) {
            self.reopen_last_closed();
        }

        #[unsafe(method(focusAddress:))]
        fn focus_address_action(&self, _sender: Option<&AnyObject>) {
            self.focus_address();
        }

        #[unsafe(method(reloadPage:))]
        fn reload_page(&self, _sender: Option<&AnyObject>) {
            if let Some(page) = self.selected_page() {
                unsafe { page.reload() };
            }
        }

        #[unsafe(method(goBack:))]
        fn go_back(&self, _sender: Option<&AnyObject>) {
            if let Some(page) = self.selected_page() {
                unsafe { page.goBack() };
            }
        }

        #[unsafe(method(goForward:))]
        fn go_forward(&self, _sender: Option<&AnyObject>) {
            if let Some(page) = self.selected_page() {
                unsafe { page.goForward() };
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
        let path = data_folder().join("sidebar.json");
        let (doc, _) = load_file(&path, SidebarDocument::fresh);
        let settings_path = data_folder().join("settings.json");
        let (mut settings, fresh) = load_file(&settings_path, AppSettings::default);
        // Cra takes the toolbar from Arc's own preference here; until Arc import is ported, it starts off.
        let unmarked = !settings.toolbar_default_migrated;
        settings.migrate_toolbar_default(|| None);
        if fresh || unmarked {
            save_file(&settings_path, &settings);
        }
        *self.ivars().settings.borrow_mut() = settings;
        let (prefs, _) = load_file(&data_folder().join("windows.json"), WindowPrefs::default);
        let (archive, _) = load_file(&data_folder().join("archive.json"), Vec::new);

        // One window for now: the first one saved, in the space it showed.
        let window = prefs.windows.iter().find(|w| !w.is_incognito).cloned().unwrap_or_default();
        let space = window
            .focused_space_id
            .filter(|s| doc.space(*s).is_some())
            .or_else(|| doc.space_order.first().copied())
            .or_else(|| doc.spaces.first().map(|s| s.id));
        let remembered = space
            .and_then(|s| window.selected_tab_per_space.get(&s).copied())
            .filter(|t| doc.item(*t).is_some_and(|i| i.is_tab()));
        *self.ivars().sidebar_path.borrow_mut() = path;
        *self.ivars().doc.borrow_mut() = Some(doc);
        *self.ivars().archive.borrow_mut() = archive;
        self.ivars().window_id.set(Some(window.id));
        self.ivars().space.set(space);
        let frame = window.frame.as_deref().and_then(FrameRect::parse);
        let sidebar_width = prefs.sidebar_width.clamp(SIDEBAR_WIDTHS.0, SIDEBAR_WIDTHS.1);
        if !prefs.windows.iter().any(|w| w.id == window.id) {
            let mut prefs = prefs.clone();
            prefs.windows.insert(0, window.clone());
            *self.ivars().prefs.borrow_mut() = prefs;
        } else {
            *self.ivars().prefs.borrow_mut() = prefs;
        }
        // The remembered tab counts as selected, so the pass at launch keeps it.
        let archived = self.auto_archive();
        if archived > 0 {
            eprintln!("ebrowser: {}", ebrowser_core::archive::AutoArchiveNotice::text(archived));
        }

        self.build_menu();
        self.build_window(frame, sidebar_width);
        let first = remembered.filter(|t| self.with_doc(|d| d.item(*t).is_some())).or_else(|| self.today_tabs().first().copied());
        match first {
            Some(id) => self.select(id),
            None => {
                self.reload_sidebar();
                self.focus_address();
            }
        }
        let app = NSApplication::sharedApplication(self.mtm());
        app.activate();
    }

    fn save(&self) {
        let path = self.ivars().sidebar_path.borrow().clone();
        if let Some(doc) = self.ivars().doc.borrow().as_ref() {
            save_file(&path, doc);
        }
    }

    fn save_archive(&self) {
        save_file(&data_folder().join("archive.json"), &*self.ivars().archive.borrow());
    }

    /// windows.json, with the window's frame as it is now.
    fn save_windows(&self) {
        let frame = self.ivars().window.borrow().as_ref().map(|w| w.frame());
        let id = self.ivars().window_id.get();
        let mut prefs = self.ivars().prefs.borrow_mut();
        if let (Some(frame), Some(window)) = (frame, id.and_then(|id| prefs.window_mut(id))) {
            window.frame = Some(
                FrameRect { x: frame.origin.x, y: frame.origin.y, width: frame.size.width, height: frame.size.height }
                    .to_ns_string(),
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
            .collect();
        let settings = self.ivars().settings.borrow().clone();
        let count = {
            let mut archive = self.ivars().archive.borrow_mut();
            let before = archive.len();
            let mut doc = self.ivars().doc.borrow_mut();
            let Some(doc) = doc.as_mut() else { return 0 };
            let items_before = doc.items.len();
            let count = doc.run_auto_archive(&mut archive, &settings, &selected, Timestamp::now());
            if doc.items.len() == items_before && archive.len() == before {
                return 0;
            }
            count
        };
        self.save();
        self.save_archive();
        count
    }

    fn reopen_last_closed(&self) {
        let Some(space) = self.ivars().space.get() else { return };
        let newest = self.ivars().archive.borrow().first().map(|a| a.id());
        let Some(id) = newest else { return };
        let restored = {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.restore_archived(&mut archive, id, space, true, Timestamp::now()))
        };
        if let Some(id) = restored {
            self.save();
            self.save_archive();
            // Back in another space than this one: the sidebar shows only this space for now.
            if self.today_tabs().contains(&id) {
                self.select(id);
            } else {
                self.reload_sidebar();
            }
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

    fn today_tabs(&self) -> Vec<Id> {
        let Some(today) = self.today_container() else { return Vec::new() };
        self.with_doc(|d| d.children(today).iter().filter(|i| i.is_tab()).map(|i| i.id).collect())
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

    fn close(&self, id: Id) {
        let Some(today) = self.today_container() else { return };
        let next = self.with_doc(|d| d.close_successor(today, id));
        // ⌘W on a Today tab sends it to the Archive, where ⇧⌘T finds it.
        {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.archive_tab(&mut archive, id, ArchiveReason::Manual, Timestamp::now()));
        }
        self.save_archive();
        if let Some(page) = self.ivars().pages.borrow_mut().remove(&id) {
            page.removeFromSuperview();
        }
        self.ivars().selected.set(None);
        self.save();
        match next {
            Some(next) => self.select(next),
            None => {
                self.reload_sidebar();
                self.show_address("");
                self.focus_address();
            }
        }
    }

    fn select(&self, id: Id) {
        self.ivars().selected.set(Some(id));
        if let (Some(space), Some(window)) = (self.ivars().space.get(), self.ivars().window_id.get()) {
            if let Some(w) = self.ivars().prefs.borrow_mut().window_mut(window) {
                w.focused_space_id = Some(space);
                w.selected_tab_per_space.insert(space, id);
            }
        }
        self.with_doc(|d| {
            if let Some(tab) = d.tab_mut(id) {
                tab.time_last_active_at = Some(Timestamp::now());
            }
        });
        let page = self.page(id);
        if let Some(area) = self.ivars().page_area.borrow().as_ref() {
            for sub in area.subviews().iter() {
                sub.removeFromSuperview();
            }
            page.setFrame(area.bounds());
            area.addSubview(&page);
        }
        let url = self.with_doc(|d| d.item(id).and_then(|i| i.tab()).map(|t| t.url.clone()));
        let url = url.unwrap_or_default();
        self.show_address(if url == NEW_TAB_URL { "" } else { &url });
        self.reload_sidebar();
    }

    /// The tab's page, made and loaded the first time it is shown.
    fn page(&self, id: Id) -> Retained<WKWebView> {
        if let Some(p) = self.ivars().pages.borrow().get(&id) {
            return p.clone();
        }
        let mtm = self.mtm();
        let config = unsafe { WKWebViewConfiguration::new(mtm) };
        let page = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), NSRect::ZERO, &config) };
        page.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        unsafe {
            page.setNavigationDelegate(Some(ProtocolObject::from_ref(self)));
            page.setUIDelegate(Some(ProtocolObject::from_ref(self)));
            page.setAllowsBackForwardNavigationGestures(true);
        }
        let url = self.with_doc(|d| d.item(id).and_then(|i| i.tab()).map(|t| t.url.clone()));
        if let Some(url) = url {
            load(&page, &url);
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
            if let Some(item) = d.item_mut(id) {
                if let Some(url) = &url {
                    if let Some(tab) = item.tab_mut() {
                        tab.url = url.clone();
                    }
                }
                if let Some(title) = title.as_ref().filter(|t| !t.is_empty()) {
                    item.note_page_title(title, false, false);
                }
            }
        });
        if self.ivars().selected.get() == Some(id) {
            if let Some(url) = &url {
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
        let frame = NSRect::new(NSPoint::new(120.0, 120.0), NSSize::new(1280.0, 820.0));
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str("ebrowser"));
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setMinSize(NSSize::new(640.0, 400.0));
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        if let Some(f) = saved_frame {
            window.setFrame_display(NSRect::new(NSPoint::new(f.x, f.y), NSSize::new(f.width, f.height)), false);
        }

        let content = window.contentView().expect("a window has a content view");
        let bounds = content.bounds();
        let height = bounds.size.height;

        // The sidebar: the window's own material, as Arc's sits on the space's colour.
        let sidebar = NSVisualEffectView::initWithFrame(
            NSVisualEffectView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(sw, height)),
        );
        sidebar.setMaterial(NSVisualEffectMaterial::Sidebar);
        sidebar.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
        sidebar.setState(NSVisualEffectState::FollowsWindowActiveState);
        sidebar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        content.addSubview(&sidebar);

        let address = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        address.setFrame(NSRect::new(
            NSPoint::new(10.0, height - TITLEBAR_INSET - 28.0),
            NSSize::new(sw - 20.0, 26.0),
        ));
        address.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
        address.setPlaceholderString(Some(&NSString::from_str("Search or Enter URL…")));
        address.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        unsafe {
            address.setTarget(Some(self));
            address.setAction(Some(sel!(addressEntered:)));
        }
        sidebar.addSubview(&address);

        let new_tab = row_button(mtm, "+  New Tab", self, sel!(newTab:));
        new_tab.setFrame(NSRect::new(
            NSPoint::new(8.0, height - TITLEBAR_INSET - 64.0),
            NSSize::new(sw - 16.0, 28.0),
        ));
        new_tab.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
        sidebar.addSubview(&new_tab);

        let list = NSStackView::new(mtm);
        list.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        list.setAlignment(NSLayoutAttribute::Leading);
        list.setSpacing(2.0);
        list.setFrame(NSRect::new(
            NSPoint::new(8.0, 8.0),
            NSSize::new(sw - 16.0, height - TITLEBAR_INSET - 72.0),
        ));
        list.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        sidebar.addSubview(&list);

        let page_area = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(sw, 0.0), NSSize::new(bounds.size.width - sw, height)),
        );
        page_area.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        content.addSubview(&page_area);

        window.makeKeyAndOrderFront(None);

        *self.ivars().window.borrow_mut() = Some(window);
        *self.ivars().page_area.borrow_mut() = Some(page_area);
        *self.ivars().address.borrow_mut() = Some(address);
        *self.ivars().tab_list.borrow_mut() = Some(list);
    }

    /// Rebuilds the sidebar's rows from the model: the space's Today tabs, the selected one marked.
    fn reload_sidebar(&self) {
        let mtm = self.mtm();
        let Some(list) = self.ivars().tab_list.borrow().clone() else { return };
        for view in list.arrangedSubviews().iter() {
            list.removeView(&view);
        }
        let selected = self.ivars().selected.get();
        let rows: Vec<(Id, String)> = {
            let Some(today) = self.today_container() else { return };
            self.with_doc(|d| d.children(today).iter().filter(|i| i.is_tab()).map(|i| (i.id, i.display_title())).collect())
        };
        let mut ids = Vec::with_capacity(rows.len());
        for (tag, (id, title)) in rows.into_iter().enumerate() {
            let button = row_button(mtm, &title, self, sel!(rowClicked:));
            button.setTag(tag as isize);
            if Some(id) == selected {
                button.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
            }
            list.addView_inGravity(&button, NSStackViewGravity::Top);
            ids.push(id);
        }
        *self.ivars().row_ids.borrow_mut() = ids;
    }

    fn show_address(&self, text: &str) {
        if let Some(field) = self.ivars().address.borrow().as_ref() {
            field.setStringValue(&NSString::from_str(text));
        }
    }

    fn focus_address(&self) {
        let window = self.ivars().window.borrow().clone();
        let field = self.ivars().address.borrow().clone();
        if let (Some(window), Some(field)) = (window, field) {
            window.makeFirstResponder(Some(&field));
        }
    }

    fn build_menu(&self) {
        let mtm = self.mtm();
        let bar = NSMenu::new(mtm);

        let app_menu = submenu(mtm, &bar, "ebrowser");
        add_item(mtm, &app_menu, "Quit ebrowser", Some(sel!(terminate:)), "q", NSEventModifierFlags::Command);

        let file = submenu(mtm, &bar, "File");
        add_item(mtm, &file, "New Tab", Some(sel!(newTab:)), "t", NSEventModifierFlags::Command);
        add_item(mtm, &file, "Open Location", Some(sel!(focusAddress:)), "l", NSEventModifierFlags::Command);
        add_item(mtm, &file, "Close Tab", Some(sel!(closeTab:)), "w", NSEventModifierFlags::Command);
        add_item(
            mtm,
            &file,
            "Reopen Closed Tab",
            Some(sel!(reopenClosedTab:)),
            "t",
            NSEventModifierFlags::Command | NSEventModifierFlags::Shift,
        );

        // Without an Edit menu, ⌘C, ⌘V and the rest don't reach text fields.
        let edit = submenu(mtm, &bar, "Edit");
        add_item(mtm, &edit, "Undo", Some(sel!(undo:)), "z", NSEventModifierFlags::Command);
        add_item(mtm, &edit, "Redo", Some(sel!(redo:)), "z", NSEventModifierFlags::Command | NSEventModifierFlags::Shift);
        add_item(mtm, &edit, "Cut", Some(sel!(cut:)), "x", NSEventModifierFlags::Command);
        add_item(mtm, &edit, "Copy", Some(sel!(copy:)), "c", NSEventModifierFlags::Command);
        add_item(mtm, &edit, "Paste", Some(sel!(paste:)), "v", NSEventModifierFlags::Command);
        add_item(mtm, &edit, "Select All", Some(sel!(selectAll:)), "a", NSEventModifierFlags::Command);

        let view = submenu(mtm, &bar, "View");
        add_item(mtm, &view, "Reload Page", Some(sel!(reloadPage:)), "r", NSEventModifierFlags::Command);
        add_item(mtm, &view, "Back", Some(sel!(goBack:)), "[", NSEventModifierFlags::Command);
        add_item(mtm, &view, "Forward", Some(sel!(goForward:)), "]", NSEventModifierFlags::Command);

        let app = NSApplication::sharedApplication(mtm);
        app.setMainMenu(Some(&bar));
    }
}

/// A data-folder file, or what `fresh` makes when there is none or it can't be read (it is then
/// set aside, never overwritten). True when it was made fresh.
fn load_file<T: serde::de::DeserializeOwned>(path: &std::path::Path, fresh: impl FnOnce() -> T) -> (T, bool) {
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

fn save_file<T: serde::Serialize>(path: &std::path::Path, value: &T) {
    if let Err(e) = store::save(path, value) {
        eprintln!("ebrowser: saving {}: {e}", path.display());
    }
}

fn load(page: &WKWebView, url: &str) {
    let Some(nsurl) = NSURL::URLWithString(&NSString::from_str(url)) else {
        eprintln!("ebrowser: not a URL: {url}");
        return;
    };
    let request = NSURLRequest::requestWithURL(&nsurl);
    unsafe { page.loadRequest(&request) };
}

fn row_button(mtm: MainThreadMarker, title: &str, target: &AppDelegate, action: Sel) -> Retained<NSButton> {
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(target), Some(action), mtm)
    };
    button.setBordered(false);
    button.setAlignment(objc2_app_kit::NSTextAlignment::Left);
    button.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    button
}

fn submenu(mtm: MainThreadMarker, bar: &NSMenu, title: &str) -> Retained<NSMenu> {
    let title = NSString::from_str(title);
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &title);
    let item = NSMenuItem::new(mtm);
    item.setSubmenu(Some(&menu));
    bar.addItem(&item);
    menu
}

fn add_item(mtm: MainThreadMarker, menu: &NSMenu, title: &str, action: Option<Sel>, key: &str, mods: NSEventModifierFlags) {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            action,
            &NSString::from_str(key),
        )
    };
    item.setKeyEquivalentModifierMask(mods);
    menu.addItem(&item);
}

fn main() {
    let mtm = MainThreadMarker::new().expect("ebrowser starts on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let delegate = AppDelegate::new(mtm);
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    app.run();
}
