//! The Library in the sidebar's place, wider, as in Arc and Cra: Archived Tabs and History, with
//! search, day headings, Arc's filter on the archive, and the toasts that lead into it. What it
//! lists and how is ebrowser-core's `library`.

use chrono::Local;
use ebrowser_core::archive::AutoArchiveNotice;
use ebrowser_core::Id;
use ebrowser_core::Timestamp;
use ebrowser_core::command_bar::human_url;
use ebrowser_core::favicon::{IconRow, key};
use ebrowser_core::library::{self, Closed, LibraryPage, Place, ShortcutStep};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadOnly, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSAutoresizingMaskOptions, NSButton, NSColor, NSFocusRingType, NSFont, NSFontWeightSemibold, NSImageView, NSMenu,
    NSScrollView, NSTableColumn, NSTableView, NSTableViewSelectionHighlightStyle, NSTableViewStyle, NSTextAlignment,
    NSTextField, NSView,
};
use objc2_foundation::{NSPoint, NSSize, NSString};

use crate::AppDelegate;
use crate::ui::{self, FlippedView, fill_box, rect};

const HEADER_ROW: f64 = 40.0;
const ITEM_ROW: f64 = 52.0;
/// Arc's toast stays 4.85 s.
pub(crate) const TOAST_SECONDS: f64 = 4.85;

/// A row of the Library's list.
#[derive(Clone, Debug, PartialEq)]
pub enum LibraryRow {
    Header(String),
    Archived(Id),
    History(String),
    /// A download: its entry's id, or "live-<n>" for one of this session's.
    Download(String),
}

impl LibraryRow {
    /// How a row's button and menu items are marked (`ui::mark_control`, `ui::mark_item`), so a
    /// click finds the entry it was made for even if the list was made again meanwhile.
    pub fn mark(&self) -> Option<String> {
        match self {
            LibraryRow::Header(_) => None,
            LibraryRow::Archived(id) => Some(format!("archived:{id}")),
            LibraryRow::History(url) => Some(format!("history:{url}")),
            LibraryRow::Download(key) => Some(format!("download:{key}")),
        }
    }

    pub fn from_mark(mark: &str) -> Option<LibraryRow> {
        if let Some(id) = mark.strip_prefix("archived:") {
            return id.parse().ok().map(LibraryRow::Archived);
        }
        if let Some(key) = mark.strip_prefix("download:") {
            return Some(LibraryRow::Download(key.to_string()));
        }
        mark.strip_prefix("history:").map(|url| LibraryRow::History(url.to_string()))
    }

    /// The row a menu item or a row's button was marked with.
    pub fn of(sender: &objc2::runtime::AnyObject) -> Option<LibraryRow> {
        LibraryRow::from_mark(&ui::mark_of(sender)?)
    }
}

/// The tag of a space's item in the Archive's filter menu.
const SPACE_FILTER: isize = 100;

/// What a click on the toast does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastAction {
    OpenArchive,
    ShowTab(Id),
    /// A finished download, shown in Finder.
    RevealDownload(u64),
}

#[derive(Default)]
pub struct LibraryState {
    pub page: Option<LibraryPage>,
    pub last_page: Option<LibraryPage>,
    pub query: String,
    pub filter: library::ArchiveFilter,
    pub download_filter: library::DownloadFilter,
    /// Arc's Filter panel is up in the search row's place.
    pub filtering: bool,
    pub rows: Vec<LibraryRow>,
}

pub struct LibraryViews {
    pub root: Retained<FlippedView>,
    pub search: Retained<NSTextField>,
    pub table: Retained<NSTableView>,
    pub scroll: Retained<NSScrollView>,
    pub empty: Retained<NSTextField>,
    pub tabs: Vec<(LibraryPage, Retained<NSButton>)>,
    pub more: Retained<NSButton>,
    /// The search row (its box, glass, field, and the Filter button with its box): Arc's Filter
    /// panel takes its place.
    pub search_row: Vec<Retained<NSView>>,
    pub panel: Option<Retained<FlippedView>>,
    /// Where the list starts under the search row.
    pub list_top: f64,
}

impl AppDelegate {
    pub(crate) fn library_page(&self) -> Option<LibraryPage> {
        self.ivars().library.borrow().page
    }

    /// ⇧⌘L: the Library, on the page it showed last, or away.
    pub(crate) fn toggle_library(&self) {
        if self.library_page().is_some() {
            self.close_library();
        } else {
            let page = self.ivars().library.borrow().last_page.unwrap_or(LibraryPage::Archive);
            self.show_library(page);
        }
    }

    /// ⌘Y and the like: that page, or away when it shows.
    pub(crate) fn toggle_library_page(&self, page: LibraryPage) {
        match library::shortcut_step(Some(page), self.library_page()) {
            ShortcutStep::Show => self.show_library(page),
            ShortcutStep::Close => self.close_library(),
        }
    }

    pub(crate) fn show_library(&self, page: LibraryPage) {
        if self.bar_is_open() {
            self.close_command_bar();
        }
        let opening = self.library_page().is_none();
        {
            let mut state = self.ivars().library.borrow_mut();
            if state.page != Some(page) {
                state.query.clear();
            }
            let changed = state.page != Some(page);
            state.page = Some(page);
            state.last_page = Some(page);
            // Another page: the search row again.
            if changed {
                state.filtering = false;
            }
        }
        if !opening && !self.library_filtering() && self.ivars().library_views.borrow().as_ref().is_some_and(|v| v.panel.is_some()) {
            self.set_library_filtering(false);
        }
        if opening {
            self.build_library();
        }
        // A hidden sidebar comes out for it: the Library lives in the sidebar. After it is built,
        // so the sidebar slides out at the Library's width, not its own.
        self.bring_sidebar_out();
        if let Some(v) = self.ivars().library_views.borrow().as_ref() {
            v.search.setStringValue(&NSString::from_str(""));
            v.search.setPlaceholderString(Some(&NSString::from_str(page.search_prompt())));
        }
        self.reload_library();
        let field = self.ivars().library_views.borrow().as_ref().map(|v| v.search.clone());
        if let (Some(window), Some(field)) = (self.ivars().window.borrow().clone(), field) {
            window.makeFirstResponder(Some(&field));
        }
    }

    pub(crate) fn close_library(&self) {
        if self.ivars().library.borrow_mut().page.take().is_none() {
            return;
        }
        if let Some(v) = self.ivars().library_views.borrow_mut().take() {
            unsafe {
                v.search.setDelegate(None);
                v.table.setDataSource(None);
                v.table.setDelegate(None);
            }
            v.root.removeFromSuperview();
        }
        for view in self.sidebar_contents() {
            view.setHidden(false);
        }
        let width = self.tab_sidebar_width();
        self.set_sidebar_width(width);
        let window = self.ivars().window.borrow().clone();
        if let (Some(window), Some(page)) = (window, self.selected_page()) {
            window.makeFirstResponder(Some(&page));
        }
    }

    /// The sidebar's own views, which the Library covers.
    fn sidebar_contents(&self) -> Vec<Retained<NSView>> {
        let i = self.ivars();
        let mut out: Vec<Retained<NSView>> = Vec::new();
        if let Some(v) = i.address_box.borrow().as_ref() {
            out.push(v.clone().into_super());
        }
        if let Some(v) = i.address.borrow().as_ref() {
            out.push(v.clone().into_super().into_super());
        }
        if let Some(v) = i.sidebar_scroll.borrow().as_ref() {
            out.push(v.clone().into_super());
        }
        if let Some(v) = i.dock.borrow().as_ref() {
            out.push(v.clone().into_super());
        }
        out
    }

    fn build_library(&self) {
        let mtm = self.mtm();
        let Some(sidebar) = self.ivars().sidebar.borrow().clone() else { return };
        let Some(window) = self.ivars().window.borrow().clone() else { return };
        let width = library::width::sidebar(window.frame().size.width);
        self.set_sidebar_width(width);
        for view in self.sidebar_contents() {
            view.setHidden(true);
        }
        let h = sidebar.frame().size.height;
        let p = self.palette();
        let root = FlippedView::new(mtm, rect(0.0, 0.0, width, h));
        root.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        let inner = width - 16.0;

        // The pages, as tabs across the top, and the way out.
        let mut tabs = Vec::new();
        let tab_w = ((inner - 36.0) / LibraryPage::ALL.len() as f64).floor();
        for (i, page) in LibraryPage::ALL.into_iter().enumerate() {
            let font = NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold });
            let b = ui::row_button(mtm, &format!(" {}", page.title()), Some(page.symbol()), p.text_primary, &font, self.as_any(), sel!(libraryPageClicked:));
            b.setFrame(rect(8.0 + i as f64 * tab_w, crate::TITLEBAR_INSET - 4.0, tab_w, 30.0));
            b.setAlignment(NSTextAlignment::Center);
            b.setImageHugsTitle(true);
            b.setTag(i as isize);
            root.addSubview(&b);
            tabs.push((page, b));
        }
        let close = ui::row_button(mtm, "", Some("xmark"), p.text_secondary, &NSFont::systemFontOfSize(13.0), self.as_any(), sel!(closeLibrary:));
        close.setFrame(rect(width - 36.0, crate::TITLEBAR_INSET - 4.0, 28.0, 30.0));
        close.setToolTip(Some(&NSString::from_str("Close Library (Esc)")));
        root.addSubview(&close);

        // The search, and the page's menu (Arc's Filter on the archive).
        let top = crate::TITLEBAR_INSET + 34.0;
        let more_w = 73.0;
        let mut search_row: Vec<Retained<NSView>> = Vec::new();
        let search_box = fill_box(mtm, rect(8.0, top, inner - more_w - 6.0, 34.0), Some(p.pill_fill), 10.0);
        root.addSubview(&search_box);
        search_row.push(search_box.into_super());
        if let Some(glass) = ui::symbol("magnifyingglass") {
            let v = NSImageView::imageViewWithImage(&glass, mtm);
            v.setFrame(rect(18.0, top + 9.0, 16.0, 16.0));
            v.setContentTintColor(Some(&ui::ns_color(p.text_secondary)));
            root.addSubview(&v);
            search_row.push(v.into_super().into_super());
        }
        let search = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        search.setFrame(rect(40.0, top + 8.0, inner - more_w - 44.0, 18.0));
        search.setBezeled(false);
        search.setDrawsBackground(false);
        search.setFocusRingType(NSFocusRingType::None);
        search.setTextColor(Some(&ui::ns_color(p.text_primary)));
        unsafe { search.setDelegate(Some(ProtocolObject::from_ref(self))) };
        root.addSubview(&search);
        let more = ui::row_button(mtm, " Filter", Some("line.3.horizontal.decrease"), p.text_primary, &NSFont::systemFontOfSize(13.0), self.as_any(), sel!(libraryMoreClicked:));
        more.setFrame(rect(width - 8.0 - more_w, top, more_w, 34.0));
        let more_box = fill_box(mtm, more.frame(), Some(p.pill_fill), 10.0);
        root.addSubview(&more_box);
        root.addSubview(&more);
        search_row.push(search.clone().into_super().into_super());
        search_row.push(more_box.into_super());
        search_row.push(more.clone().into_super().into_super());
        // A page's right-click: what Cra's ⋯ held before Arc's Filter took its place.
        for (page, b) in &tabs {
            let item = match page {
                LibraryPage::Archive => Some(("Clear Archive…", sel!(libraryClearArchive:))),
                LibraryPage::Downloads => Some(("Open Downloads Folder", sel!(openDownloadsFolder:))),
                LibraryPage::History => None,
            };
            if let Some((title, action)) = item {
                let menu = NSMenu::new(mtm);
                ui::context_item(mtm, &menu, title, action, self.as_any(), 0);
                unsafe { b.setMenu(Some(&menu)) };
            }
        }

        // The list.
        let list_top = top + 42.0;
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(0.0, list_top, width, h - list_top));
        scroll.setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        let table = NSTableView::initWithFrame(NSTableView::alloc(mtm), rect(0.0, 0.0, width, 10.0));
        let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &NSString::from_str("item"));
        column.setWidth(width - 4.0);
        table.addTableColumn(&column);
        table.setHeaderView(None);
        table.setStyle(NSTableViewStyle::Plain);
        table.setIntercellSpacing(NSSize::new(0.0, 0.0));
        table.setBackgroundColor(&NSColor::clearColor());
        table.setSelectionHighlightStyle(NSTableViewSelectionHighlightStyle::None);
        unsafe {
            table.setDataSource(Some(ProtocolObject::from_ref(self)));
            table.setDelegate(Some(ProtocolObject::from_ref(self)));
            table.setTarget(Some(self.as_any()));
            table.setAction(Some(sel!(libraryRowClicked:)));
        }
        let menu = NSMenu::new(mtm);
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        unsafe { table.setMenu(Some(&menu)) };
        scroll.setDocumentView(Some(&table));
        root.addSubview(&scroll);

        let empty = ui::label(mtm, "", &NSFont::systemFontOfSize(13.0), &ui::ns_color(p.text_secondary));
        empty.setAlignment(NSTextAlignment::Center);
        empty.setMaximumNumberOfLines(3);
        empty.setFrame(rect(16.0, list_top + 60.0, width - 32.0, 44.0));
        root.addSubview(&empty);

        sidebar.addSubview(&root);
        *self.ivars().library_views.borrow_mut() = Some(LibraryViews { root, search, table, scroll, empty, tabs, more, search_row, panel: None, list_top });
        self.ivars().library.borrow_mut().filtering = false;
    }

    /// The list again: after a search, a filter, or a change to the archive or history.
    pub(crate) fn reload_library(&self) {
        let Some(page) = self.library_page() else { return };
        let now = Timestamp::now();
        let offset = *Local::now().offset();
        let (rows, nothing_at_all) = {
            let state = self.ivars().library.borrow();
            match page {
                LibraryPage::Downloads => {
                    let shown: Vec<_> = self.listed_downloads(&state.query).into_iter().filter(|r| state.download_filter.shows(r.profile())).collect();
                    let nothing = if state.query.trim().is_empty() { shown.is_empty() } else { self.listed_downloads("").is_empty() };
                    let groups = library::grouped(shown, |r| r.date(), now, offset);
                    let key = |r: &ebrowser_core::downloads::Listed| match r {
                        ebrowser_core::downloads::Listed::Finished(e) => LibraryRow::Download(e.id.to_string()),
                        ebrowser_core::downloads::Listed::Live(l) => LibraryRow::Download(format!("live-{}", l.id)),
                    };
                    (flatten(groups, key), nothing)
                }
                LibraryPage::Archive => {
                    let archive = self.ivars().archive.borrow();
                    let shown: Vec<_> = library::archive_shown(archive.iter(), &state.query, &state.filter);
                    let groups = library::grouped(shown, |e| e.archived_at, now, offset);
                    (flatten(groups, |e| LibraryRow::Archived(e.id())), archive.is_empty())
                }
                LibraryPage::History => {
                    let history = self.ivars().history.borrow();
                    let shown = library::history_shown(history.by_url.values(), &state.query);
                    let groups = library::grouped(shown, |h| h.last_visit, now, offset);
                    (flatten(groups, |h| LibraryRow::History(h.url.clone())), history.by_url.is_empty())
                }
            }
        };
        let empty = rows.is_empty();
        self.ivars().library.borrow_mut().rows = rows;
        let views = self.ivars().library_views.borrow();
        let Some(v) = views.as_ref() else { return };
        let p = self.palette();
        for (tab_page, button) in &v.tabs {
            let color = if *tab_page == page { p.text_primary } else { p.text_tertiary };
            button.setAttributedTitle(&ui::attributed(&format!(" {}", tab_page.title()), color, &NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold })));
            button.setContentTintColor(Some(&ui::ns_color(color)));
        }
        let filtering = match page {
            LibraryPage::Archive => !self.ivars().library.borrow().filter.is_empty(),
            LibraryPage::Downloads => !self.ivars().library.borrow().download_filter.is_empty(),
            LibraryPage::History => false,
        };
        let more_title = if page == LibraryPage::History { " More" } else if filtering { " Filter •" } else { " Filter" };
        v.more.setAttributedTitle(&ui::attributed(more_title, p.text_primary, &NSFont::systemFontOfSize(13.0)));
        let (title, detail) = page.empty_text(nothing_at_all);
        v.empty.setStringValue(&NSString::from_str(&match detail {
            Some(d) => format!("{title}\n{d}"),
            None => title.to_string(),
        }));
        v.empty.setHidden(!empty);
        v.scroll.setHidden(empty);
        v.table.reloadData();
    }

    pub(crate) fn library_search_changed(&self) {
        let text = self.ivars().library_views.borrow().as_ref().map(|v| v.search.stringValue().to_string()).unwrap_or_default();
        self.ivars().library.borrow_mut().query = text;
        self.reload_library();
    }

    pub(crate) fn is_library_search(&self, field: &NSTextField) -> bool {
        self.ivars().library_views.borrow().as_ref().is_some_and(|v| &*v.search == field)
    }

    pub(crate) fn library_row(&self, row: isize) -> Option<LibraryRow> {
        usize::try_from(row).ok().and_then(|r| self.ivars().library.borrow().rows.get(r).cloned())
    }

    /// Asked of every row when the table loads, so it reads the row without copying it.
    pub(crate) fn library_row_height(&self, row: isize) -> f64 {
        let library = self.ivars().library.borrow();
        match usize::try_from(row).ok().and_then(|r| library.rows.get(r)) {
            Some(LibraryRow::Header(_)) => HEADER_ROW,
            _ => ITEM_ROW,
        }
    }

    /// The view of row `row`: a day's heading, or a page with its icon, title and address.
    pub(crate) fn library_row_view(&self, row: isize) -> Option<Retained<NSView>> {
        let mtm = self.mtm();
        let width = self.ivars().library_views.borrow().as_ref()?.table.frame().size.width;
        let p = self.palette();
        let view = FlippedView::new(mtm, rect(0.0, 0.0, width, self.library_row_height(row)));
        if let Some(LibraryRow::Download(key)) = self.library_row(row) {
            return self.download_row_view(row, &key, width);
        }
        let (title, url, icon_key) = match self.library_row(row)? {
            LibraryRow::Header(label) => {
                let l = ui::label(mtm, &label, &NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold }), &ui::ns_color(p.text_secondary));
                l.setFrame(rect(16.0, 18.0, width - 24.0, 16.0));
                view.addSubview(&l);
                return Some(view.into_super());
            }
            LibraryRow::Download(_) => return None,
            LibraryRow::Archived(id) => {
                let archive = self.ivars().archive.borrow();
                let e = archive.iter().find(|e| e.id() == id)?;
                let t = e.item.tab()?;
                (e.item.display_title(), t.url.clone(), t.icon_key().map(str::to_string))
            }
            LibraryRow::History(url) => {
                let history = self.ivars().history.borrow();
                let h = history.by_url.get(&url)?;
                let title = if h.title.is_empty() { human_url(&h.url) } else { h.title.clone() };
                (title, h.url.clone(), key::section(&h.url))
            }
        };
        view.addSubview(&fill_box(mtm, rect(8.0, 3.0, width - 16.0, ITEM_ROW - 6.0), Some(p.pill_fill), 10.0));
        let tile = fill_box(mtm, rect(16.0, 11.0, 30.0, 30.0), Some(p.hover_fill), 8.0);
        view.addSubview(&tile);
        match self.favicon(icon_key.as_deref(), p.is_dark, 18.0) {
            Some((image, ink)) => {
                let v = NSImageView::imageViewWithImage(&image, mtm);
                v.setContentTintColor(ink.as_deref());
                v.setFrame(rect(22.0, 17.0, 18.0, 18.0));
                view.addSubview(&v);
            }
            None => {
                self.want_site_icon(IconRow { url: url.clone(), icon_key: icon_key.clone(), preset: false, visible: true, incognito: false });
                if let Some(globe) = ui::symbol("globe") {
                    let v = NSImageView::imageViewWithImage(&globe, mtm);
                    v.setContentTintColor(Some(&ui::ns_color(p.text_tertiary)));
                    v.setFrame(rect(22.0, 17.0, 18.0, 18.0));
                    view.addSubview(&v);
                }
            }
        }
        let t = ui::label(mtm, &title, &NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold }), &ui::ns_color(p.text_primary));
        t.setFrame(rect(56.0, 9.0, width - 72.0, 17.0));
        view.addSubview(&t);
        let d = ui::label(mtm, &human_url(&url), &NSFont::systemFontOfSize(11.5), &ui::ns_color(p.text_secondary));
        d.setFrame(rect(56.0, 27.0, width - 72.0, 15.0));
        view.addSubview(&d);
        // The whole row is a button, as in Cra, so VoiceOver (and the keyboard) can press it; the
        // table's right-click menu still finds the row under it.
        let press = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(self.as_any()), Some(sel!(libraryRowClicked:)), mtm) };
        press.setBordered(false);
        press.setTransparent(true);
        if let Some(mark) = self.library_row(row).as_ref().and_then(LibraryRow::mark) {
            ui::mark_control(&press, &mark);
        }
        press.setFrame(rect(8.0, 3.0, width - 16.0, ITEM_ROW - 6.0));
        press.setAccessibilityLabel(Some(&NSString::from_str(&title)));
        press.setToolTip(Some(&NSString::from_str(&url)));
        view.addSubview(&press);
        Some(view.into_super())
    }

    /// A download row's menu (Arc's "Download Context Menu"); each item marked with the row.
    fn fill_download_menu(&self, menu: &NSMenu, key: &str) {
        use ebrowser_core::downloads::Action;
        let mtm = self.mtm();
        let Some(listed) = self.download_listed(key) else { return };
        let Some(mark) = LibraryRow::Download(key.to_string()).mark() else { return };
        let name = listed.name().to_string();
        let order = [Action::Open, Action::Copy, Action::ShowInFinder, Action::Cancel, Action::Hide, Action::MoveToTrash];
        for (i, group) in ebrowser_core::downloads::menu(&listed, |p| std::path::Path::new(p).exists()).iter().enumerate() {
            if i > 0 {
                menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
            }
            for action in group {
                let tag = order.iter().position(|a| a == action).unwrap_or(0) as isize;
                let it = ui::context_item(mtm, menu, &ebrowser_core::downloads::menu_title(*action, &name), sel!(libraryDownloadAction:), self.as_any(), tag);
                ui::mark_item(&it, &mark);
            }
        }
    }

    /// A download's row: the file's own icon (a download symbol while it has none), its name,
    /// and its kind and site, or how far it has got.
    fn download_row_view(&self, row: isize, key: &str, width: f64) -> Option<Retained<NSView>> {
        let mtm = self.mtm();
        let p = self.palette();
        let listed = self.download_listed(key)?;
        let view = FlippedView::new(mtm, rect(0.0, 0.0, width, ITEM_ROW));
        view.addSubview(&fill_box(mtm, rect(8.0, 3.0, width - 16.0, ITEM_ROW - 6.0), Some(p.pill_fill), 10.0));
        let icon = match &listed {
            ebrowser_core::downloads::Listed::Finished(e) => Some(objc2_app_kit::NSWorkspace::sharedWorkspace().iconForFile(&NSString::from_str(&e.path))),
            ebrowser_core::downloads::Listed::Live(_) => None,
        };
        let v = match icon {
            Some(image) => NSImageView::imageViewWithImage(&image, mtm),
            None => {
                let v = NSImageView::imageViewWithImage(&*ui::symbol("arrow.down.circle")?, mtm);
                v.setContentTintColor(Some(&ui::ns_color(p.text_secondary)));
                v
            }
        };
        v.setFrame(rect(16.0, 10.0, 32.0, 32.0));
        view.addSubview(&v);
        let name = listed.name().to_string();
        let t = ui::label(mtm, &name, &NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold }), &ui::ns_color(p.text_primary));
        t.setFrame(rect(56.0, 9.0, width - 72.0, 17.0));
        view.addSubview(&t);
        let d = ui::label(mtm, &self.download_detail(&listed), &NSFont::systemFontOfSize(11.5), &ui::ns_color(p.text_secondary));
        d.setFrame(rect(56.0, 27.0, width - 72.0, 15.0));
        view.addSubview(&d);
        let press = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(self.as_any()), Some(sel!(libraryRowClicked:)), mtm) };
        press.setBordered(false);
        press.setTransparent(true);
        if let Some(mark) = self.library_row(row).as_ref().and_then(LibraryRow::mark) {
            ui::mark_control(&press, &mark);
        }
        press.setFrame(rect(8.0, 3.0, width - 16.0, ITEM_ROW - 6.0));
        press.setAccessibilityLabel(Some(&NSString::from_str(&name)));
        if let ebrowser_core::downloads::Listed::Finished(e) = &listed {
            press.setToolTip(Some(&NSString::from_str(&e.path)));
        }
        // Its own menu too, so VoiceOver's "show menu" reaches it as a right-click does; the row is
        // made again whenever the download changes, and the menu with it.
        let own = NSMenu::new(mtm);
        self.fill_download_menu(&own, key);
        unsafe { press.setMenu(Some(&own)) };
        view.addSubview(&press);
        Some(view.into_super())
    }

    /// A click on a row: an archived tab comes back (the Library stays, a toast offers it), a
    /// page from history opens in a new tab, a downloaded file opens.
    pub(crate) fn library_row_clicked(&self, row: Option<LibraryRow>) {
        match row {
            Some(LibraryRow::Download(key)) => self.open_download(&key),
            Some(LibraryRow::Archived(id)) => self.library_restore(id),
            Some(LibraryRow::History(url)) => {
                self.close_library();
                self.open_tab(&url);
            }
            _ => {}
        }
    }

    pub(crate) fn library_restore(&self, id: Id) {
        let Some(space) = self.ivars().space.get() else { return };
        let restored = {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.restore_archived(&mut archive, id, space, false, Timestamp::now()))
        };
        let Some(tab) = restored else { return };
        self.save();
        self.save_archive();
        self.reload_sidebar();
        let title = self.with_doc(|d| d.space_of_item(tab).and_then(|s| d.space(s)).map(|s| s.title.clone())).unwrap_or_default();
        self.show_toast(&library::tab_restored_text(&title), Some(ToastAction::ShowTab(tab)));
    }

    pub(crate) fn library_remove(&self, row: &LibraryRow) {
        match row {
            LibraryRow::Archived(id) => {
                self.ivars().archive.borrow_mut().retain(|e| e.id() != *id);
                self.save_archive();
            }
            LibraryRow::History(url) => {
                self.ivars().history.borrow_mut().by_url.remove(url);
                self.save_history();
            }
            LibraryRow::Download(key) => return self.download_action(key, ebrowser_core::downloads::Action::Hide),
            LibraryRow::Header(_) => return,
        }
        self.reload_library();
    }

    pub(crate) fn library_row_url(&self, row: &LibraryRow) -> Option<String> {
        match row {
            LibraryRow::Archived(id) => self.ivars().archive.borrow().iter().find(|e| e.id() == *id)?.item.tab().map(|t| t.url.clone()),
            LibraryRow::History(url) => Some(url.clone()),
            LibraryRow::Header(_) | LibraryRow::Download(_) => None,
        }
    }

    /// The right-click menu of the row under the pointer.
    pub(crate) fn fill_library_menu(&self, menu: &NSMenu) {
        menu.removeAllItems();
        let row = self.ivars().library_views.borrow().as_ref().map_or(-1, |v| v.table.clickedRow());
        let mtm = self.mtm();
        // Each item names the entry, not the row: the list may be made again before it is chosen.
        let shown = self.library_row(row);
        let mark = shown.as_ref().and_then(LibraryRow::mark).unwrap_or_default();
        let item = |title: &str, action: objc2::runtime::Sel| {
            ui::marked_item(mtm, menu, title, action, self.as_any(), &mark);
        };
        match shown {
            Some(LibraryRow::Archived(_)) => {
                item("Restore", sel!(libraryRowClicked:));
                item("Copy Link", sel!(libraryCopyLink:));
                menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
                item("Remove from Archive", sel!(libraryRemoveRow:));
            }
            Some(LibraryRow::History(_)) => {
                item("Open in New Tab", sel!(libraryRowClicked:));
                item("Copy Link", sel!(libraryCopyLink:));
                menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
                item("Delete from History", sel!(libraryRemoveRow:));
            }
            Some(LibraryRow::Download(key)) => self.fill_download_menu(menu, &key),
            _ => {}
        }
    }

    /// The Filter button: Arc's Filter panel on Archived Tabs and Downloads; History's Clear.
    pub(crate) fn show_library_menu(&self) {
        let Some(page) = self.library_page() else { return };
        if page != LibraryPage::History {
            self.set_library_filtering(true);
            return;
        }
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let header = |title: &str| {
            let i = ui::context_item(mtm, &menu, title, sel!(libraryMenuHeading:), self.as_any(), 0);
            i.setEnabled(false);
        };
        let check = |title: &str, tag: isize, on: bool| {
            let i = ui::context_item(mtm, &menu, title, sel!(libraryFilterToggled:), self.as_any(), tag);
            i.setState(if on { objc2_app_kit::NSControlStateValueOn } else { objc2_app_kit::NSControlStateValueOff });
            i
        };
        if page == LibraryPage::Archive {
            let filter = self.ivars().library.borrow().filter.clone();
            header("How was the tab closed?");
            check("Auto-Closed", 0, filter.closed.contains(&Closed::Auto));
            check("Manually Closed", 1, filter.closed.contains(&Closed::Manual));
            menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
            header("Where was the tab?");
            check("Little Window", 2, filter.places.contains(&Place::LittleWindow));
            let spaces = self.with_doc(|d| d.ordered_spaces().iter().map(|s| (s.id, s.title.clone())).collect::<Vec<_>>());
            // A space's item is marked with the space, not its place in a list that may change.
            for (id, title) in &spaces {
                ui::mark_item(&check(title, SPACE_FILTER, filter.places.contains(&Place::Space(*id))), &id.to_string());
            }
            menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
        }
        if page == LibraryPage::Downloads {
            // Cra's page menu: the folder downloads go to.
            ui::context_item(mtm, &menu, "Open Downloads Folder", sel!(openDownloadsFolder:), self.as_any(), 0);
            let Some(more) = self.ivars().library_views.borrow().as_ref().map(|v| v.more.clone()) else { return };
            let at = NSPoint::new(0.0, more.frame().size.height + 4.0);
            menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(&more));
            return;
        }
        let clear = if page == LibraryPage::Archive { "Clear Archive…" } else { "Clear History…" };
        let i = ui::context_item(mtm, &menu, clear, sel!(libraryClear:), self.as_any(), 0);
        let empty = match page {
            LibraryPage::Archive => self.ivars().archive.borrow().is_empty(),
            LibraryPage::History => self.ivars().history.borrow().by_url.is_empty(),
            LibraryPage::Downloads => true,
        };
        i.setEnabled(!empty);
        let Some(more) = self.ivars().library_views.borrow().as_ref().map(|v| v.more.clone()) else { return };
        let at = NSPoint::new(0.0, more.frame().size.height + 4.0);
        menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(&more));
    }

    /// A filter item chosen: its tag says which; a space's item is marked with the space.
    pub(crate) fn library_filter_toggled(&self, item: &objc2_app_kit::NSMenuItem) {
        {
            let mut state = self.ivars().library.borrow_mut();
            match item.tag() {
                0 => state.filter.toggle_closed(Closed::Auto),
                1 => state.filter.toggle_closed(Closed::Manual),
                2 => state.filter.toggle_place(Place::LittleWindow),
                SPACE_FILTER => {
                    if let Some(id) = ui::marked_id(item) {
                        state.filter.toggle_place(Place::Space(id));
                    }
                }
                _ => {}
            }
        }
        self.reload_library();
    }

    pub(crate) fn library_clear(&self) {
        let Some(page) = self.library_page() else { return };
        self.library_clear_page(page);
    }

    pub(crate) fn library_clear_page(&self, page: LibraryPage) {
        let (title, detail) = match page {
            LibraryPage::Archive => ("Clear Archive?", "Every archived tab is removed. This can’t be undone."),
            LibraryPage::History => ("Clear History?", "Every page in ebrowser’s history is removed. This can’t be undone."),
            LibraryPage::Downloads => return,
        };
        if ui::ask(self.mtm(), title, detail, "Clear", &[]).is_none() {
            return;
        }
        match page {
            LibraryPage::Archive => {
                self.ivars().archive.borrow_mut().clear();
                self.save_archive();
            }
            LibraryPage::History => {
                self.ivars().history.borrow_mut().by_url.clear();
                self.save_history();
            }
            LibraryPage::Downloads => {}
        }
        self.reload_library();
    }

    // MARK: Toast

    /// Arc's toast at the bottom of the page: a click does `action`.
    pub(crate) fn show_toast(&self, text: &str, action: Option<ToastAction>) {
        self.place_toast(text, action, false);
    }

    /// Arc's hints in full screen ("To exit full screen, press ⎋."), at the top right of the page.
    pub(crate) fn show_hint(&self, text: &str) {
        self.place_toast(text, None, true);
    }

    /// The text of the toast on the screen, if one is.
    pub(crate) fn toast_text(&self) -> Option<String> {
        self.ivars().toast.borrow().as_ref().map(|(button, _)| button.title().to_string())
    }

    fn place_toast(&self, text: &str, action: Option<ToastAction>, top_right: bool) {
        let mtm = self.mtm();
        self.hide_toast();
        let Some(window) = self.ivars().window.borrow().clone() else { return };
        let Some(content) = window.contentView() else { return };
        let Some(page_area) = self.ivars().page_area.borrow().clone() else { return };
        let font = NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold });
        let button = ui::row_button(mtm, text, None, ebrowser_core::palette::Rgba::white(1.0), &font, self.as_any(), sel!(toastClicked:));
        button.setAlignment(NSTextAlignment::Center);
        let width = (text.chars().count() as f64 * 7.4 + 40.0).min(page_area.frame().size.width - 40.0);
        let area = page_area.frame();
        let frame = if top_right {
            rect(area.origin.x + area.size.width - width - 16.0, area.origin.y + area.size.height - 36.0 - 16.0, width, 36.0)
        } else {
            rect(area.origin.x + (area.size.width - width) / 2.0, area.origin.y + 20.0, width, 36.0)
        };
        button.setFrame(frame);
        button.setWantsLayer(true);
        if let Some(layer) = button.layer() {
            layer.setCornerRadius(18.0);
            let fill = NSColor::colorWithWhite_alpha(0.12, 0.92);
            layer.setBackgroundColor(Some(&fill.CGColor()));
        }
        button.setAutoresizingMask(if top_right {
            NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMinYMargin
        } else {
            NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMaxXMargin
        });
        content.addSubview(&button);
        let generation = self.ivars().toast_generation.get() + 1;
        self.ivars().toast_generation.set(generation);
        *self.ivars().toast.borrow_mut() = Some((button, action));
        let number = objc2_foundation::NSNumber::new_u64(generation);
        let _: () = unsafe {
            msg_send![self, performSelector: sel!(toastTimedOut:), withObject: &*number, afterDelay: TOAST_SECONDS]
        };
    }

    pub(crate) fn hide_toast(&self) {
        if let Some((button, _)) = self.ivars().toast.borrow_mut().take() {
            button.removeFromSuperview();
        }
    }

    pub(crate) fn toast_timed_out(&self, generation: u64) {
        if self.ivars().toast_generation.get() == generation {
            self.hide_toast();
        }
    }

    pub(crate) fn toast_clicked(&self) {
        let action = self.ivars().toast.borrow().as_ref().and_then(|(_, a)| *a);
        self.hide_toast();
        match action {
            Some(ToastAction::OpenArchive) => self.show_library(LibraryPage::Archive),
            Some(ToastAction::ShowTab(tab)) if self.with_doc(|d| d.item(tab).is_some_and(|i| i.is_tab())) => {
                self.close_library();
                self.select(tab);
            }
            Some(ToastAction::RevealDownload(id)) => self.reveal_download(id),
            _ => {}
        }
    }

    /// Archives made while the person was away show as one toast once they're back.
    pub(crate) fn note_auto_archived(&self, count: usize) {
        if count == 0 {
            return;
        }
        let toast_on = self.ivars().settings.borrow().auto_archive_toast;
        self.ivars().auto_archive_notice.borrow_mut().archived(count, toast_on);
        self.show_auto_archive_notice(false);
    }

    /// The waiting count as Arc's toast once someone is there (Cra's AutoArchiveNotice): ebrowser
    /// active with input in the last minute, or just come to the front. Otherwise the first key,
    /// click, scroll or move in ebrowser shows it.
    pub(crate) fn show_auto_archive_notice(&self, became_active: bool) {
        if self.ivars().auto_archive_notice.borrow().pending() == 0 || self.ivars().window.borrow().is_none() {
            return;
        }
        let toast_on = self.ivars().settings.borrow().auto_archive_toast;
        let active = objc2_app_kit::NSApplication::sharedApplication(self.mtm()).isActive();
        let present = became_active || AutoArchiveNotice::user_present(active, seconds_since_input());
        let text = self.ivars().auto_archive_notice.borrow_mut().take(present, toast_on);
        let Some(text) = text else {
            self.watch_for_return();
            return;
        };
        if let Some(m) = self.ivars().auto_archive_return.borrow_mut().take() {
            unsafe { objc2_app_kit::NSEvent::removeMonitor(&m) };
        }
        self.show_toast(&text, Some(ToastAction::OpenArchive));
    }

    fn watch_for_return(&self) {
        if self.ivars().auto_archive_return.borrow().is_some() || self.ivars().auto_archive_notice.borrow().pending() == 0 {
            return;
        }
        use objc2_app_kit::{NSEvent, NSEventMask};
        let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            // After the event, so a click keeps its target and the toast comes up beside it.
            crate::work::on_main(|app| app.show_auto_archive_notice(false));
            event.as_ptr()
        });
        let mask = NSEventMask::KeyDown | NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::ScrollWheel | NSEventMask::MouseMoved;
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) };
        *self.ivars().auto_archive_return.borrow_mut() = monitor;
    }
}

/// Seconds since the last key, click or move anywhere in the session (CGEventSource).
fn seconds_since_input() -> f64 {
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }
    // kCGEventSourceStateCombinedSessionState, kCGAnyInputEventType.
    unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) }
}

fn flatten<T>(groups: Vec<(String, Vec<T>)>, row: impl Fn(&T) -> LibraryRow) -> Vec<LibraryRow> {
    let mut out = Vec::new();
    for (label, items) in groups {
        out.push(LibraryRow::Header(label));
        out.extend(items.iter().map(&row));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_marks_name_their_entry() {
        let id = Id::new();
        let url = "https://example.com/a?b=c:d#archived:x".to_string();
        for row in [LibraryRow::Archived(id), LibraryRow::History(url)] {
            assert_eq!(LibraryRow::from_mark(&row.mark().unwrap()), Some(row));
        }
        assert_eq!(LibraryRow::Header("Today".into()).mark(), None);
        assert_eq!(LibraryRow::from_mark("archived:not-an-id"), None);
    }
}
