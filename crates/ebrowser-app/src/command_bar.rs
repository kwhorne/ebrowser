//! The command bar over the window: ⌘T opens it for a new tab, ⌘L for the tab shown. What it
//! lists comes from ebrowser-core's `command_bar`; this file draws it and runs the row picked.

use ebrowser_core::command_bar::{self, CommandSpec, Context, SearchIndex, Suggestion, SuggestionKind, SuggestionResult, VISIBLE_ROWS};
use ebrowser_core::favicon::IconRow;
use ebrowser_core::{Id, Timestamp};
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::{
    NSApplication, NSAutoresizingMaskOptions, NSColor, NSFocusRingType, NSFont, NSFontWeightSemibold, NSTextField,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{NSRange, NSString};

use crate::AppDelegate;
use crate::ui::{self, FlippedView, ScrimView, rect};

const WIDTH: f64 = 680.0;
const FIELD_HEIGHT: f64 = 56.0;
const ROW_HEIGHT: f64 = 48.0;

/// Where the picked row goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BarMode {
    /// ⌘T: a page opens in a new tab.
    #[default]
    NewTab,
    /// ⌘L: a page opens in the tab shown.
    CurrentTab,
    /// ⌃⇧=: a page opens in a new pane beside the tab shown; a tab chosen joins it.
    Split,
    /// The Peek bar's address: a page opens in the Peek.
    Peek,
}

#[derive(Default)]
pub struct BarState {
    pub mode: BarMode,
    /// What the person typed, without the completion.
    pub typed: String,
    pub result: SuggestionResult,
    pub selected: usize,
    pub first: usize,
    /// The bar shows the tab's address untouched: it lists what the empty bar lists.
    pub showing_address: bool,
    /// The keys every keystroke is scored against, made at the first one and kept while the bar
    /// is open: with a long history, making them is most of a keystroke's work.
    pub index: Option<SearchIndex>,
}

/// The commands the bar finds by name: menu actions with Cra's names and words.
pub fn commands() -> Vec<CommandSpec> {
    let c = |id: &str, name: &str, triggers: &[&str], shortcut: Option<&str>, symbol: &str| CommandSpec {
        id: id.into(),
        name: name.into(),
        triggers: triggers.iter().map(|t| t.to_string()).collect(),
        shortcut: shortcut.map(str::to_string),
        symbol: Some(symbol.into()),
    };
    vec![
        c("closeTab", "Close Tab", &["close", "archive"], Some("⌘W"), "xmark"),
        c("reopenClosedTab", "Reopen Closed Tab", &["reopen", "undo close", "restore"], Some("⇧⌘T"), "arrow.uturn.backward"),
        c("togglePin", "Pin/Unpin Tab", &["pin", "unpin"], Some("⌘D"), "pin"),
        c("addFavorite", "Add to Favorites", &["favorite", "top app"], None, "star"),
        c("copyURL", "Copy URL", &["copy link", "url", "link"], Some("⇧⌘C"), "link"),
        c("reloadPage", "Reload Page", &["refresh", "reload"], Some("⌘R"), "arrow.clockwise"),
        c("newSpace", "New Space…", &["space"], None, "plus.rectangle.on.rectangle"),
        c("newFolder", "New Folder", &["folder"], None, "folder.badge.plus"),
        c("renameSpace", "Rename Space", &["rename space", "space name", "edit space"], None, "pencil"),
        c("deleteSpace", "Delete Space…", &["delete space", "remove space"], None, "trash"),
        c("openLibrary", "Open Library…", &["library"], Some("⇧⌘L"), "books.vertical"),
        c("viewHistory", "View History", &["history", "show history", "browsing history"], Some("⌘Y"), "clock"),
        c("viewArchive", "Archived Tabs", &["archive", "archived tabs", "show archive"], None, "archivebox"),
        c("addSplitView", "Add Split View", &["split", "split view", "add split"], Some("⌃⇧="), "rectangle.split.2x1"),
        c("closeSplitPane", "Close this Split Pane", &["close split", "close pane"], Some("⌃⇧-"), "xmark.rectangle"),
        c("separateFromSplit", "Separate Page from Split View", &["separate", "unsplit"], None, "rectangle"),
        c("expandSplitPane", "Expand Current Split", &["expand", "expand split view", "maximize"], None, "arrow.up.left.and.arrow.down.right"),
        c("flipSplitOrientation", "Flip Split View Orientation", &["vertical split", "horizontal split", "flip split"], None, "rectangle.split.1x2"),
    ]
}

/// The selector a command runs, sent down the responder chain.
fn command_selector(id: &str) -> Option<objc2::runtime::Sel> {
    Some(match id {
        "closeTab" => sel!(closeTab:),
        "reopenClosedTab" => sel!(reopenClosedTab:),
        "togglePin" => sel!(togglePin:),
        "addFavorite" => sel!(addFavorite:),
        "copyURL" => sel!(copyURL:),
        "reloadPage" => sel!(reloadPage:),
        "newSpace" => sel!(newSpace:),
        "newFolder" => sel!(newFolder:),
        "renameSpace" => sel!(renameSpace:),
        "deleteSpace" => sel!(deleteSpace:),
        "openLibrary" => sel!(openLibrary:),
        "viewHistory" => sel!(viewHistory:),
        "viewArchive" => sel!(viewArchive:),
        "addSplitView" => sel!(addSplitView:),
        "closeSplitPane" => sel!(closeSplitPane:),
        "separateFromSplit" => sel!(separateFromSplit:),
        "expandSplitPane" => sel!(expandSplitPane:),
        "flipSplitOrientation" => sel!(flipSplitOrientation:),
        _ => return None,
    })
}

impl AppDelegate {
    pub(crate) fn bar_is_open(&self) -> bool {
        self.ivars().bar.borrow().is_some()
    }

    /// Opens the bar. ⌘L shows the tab's address, selected, as Arc does.
    pub(crate) fn open_command_bar(&self, mode: BarMode) {
        if self.bar_is_open() {
            self.close_command_bar();
        }
        let mtm = self.mtm();
        let Some(window) = self.ivars().window.borrow().clone() else { return };
        let Some(content) = window.contentView() else { return };
        let bounds = content.bounds();

        let scrim = ScrimView::new(mtm, bounds);
        scrim.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        let width = WIDTH.min(bounds.size.width - 40.0);
        let x = ((bounds.size.width - width) / 2.0).max(0.0);
        let y = (bounds.size.height * 0.16).max(40.0);
        let panel = FlippedView::new(mtm, rect(x, y, width, FIELD_HEIGHT));
        panel.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMaxXMargin);
        panel.setWantsLayer(true);
        if let Some(layer) = panel.layer() {
            layer.setCornerRadius(12.0);
            layer.setMasksToBounds(true);
        }
        let blur = NSVisualEffectView::initWithFrame(NSVisualEffectView::alloc(mtm), panel.bounds());
        blur.setMaterial(NSVisualEffectMaterial::Popover);
        blur.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        blur.setState(NSVisualEffectState::Active);
        blur.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        panel.addSubview(&blur);

        let field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        field.setFrame(rect(20.0, 16.0, width - 40.0, 26.0));
        field.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        field.setBezeled(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(NSFocusRingType::None);
        field.setFont(Some(&NSFont::systemFontOfSize(20.0)));
        field.setPlaceholderString(Some(&NSString::from_str("Search or Enter URL…")));
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(self))) };
        panel.addSubview(&field);

        let rows = FlippedView::new(mtm, rect(0.0, FIELD_HEIGHT, width, 0.0));
        rows.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        panel.addSubview(&rows);
        scrim.addSubview(&panel);
        content.addSubview(&scrim);

        let address = match mode {
            BarMode::CurrentTab => self
                .ivars()
                .selected
                .get()
                .and_then(|id| self.with_doc(|d| d.item(id).and_then(|i| i.tab()).map(|t| t.url.clone()))),
            BarMode::Peek => self.peek_page().and_then(|p| unsafe { p.URL() }).and_then(|u| u.absoluteString()).map(|s| s.to_string()),
            _ => None,
        }
        .filter(|u| u != crate::NEW_TAB_URL);
        let mode = if address.is_some() || !matches!(mode, BarMode::CurrentTab | BarMode::Peek) { mode } else { BarMode::NewTab };
        *self.ivars().bar_state.borrow_mut() = BarState { mode, showing_address: address.is_some(), ..Default::default() };
        *self.ivars().bar.borrow_mut() = Some(scrim);
        *self.ivars().bar_panel.borrow_mut() = Some(panel);
        *self.ivars().bar_field.borrow_mut() = Some(field.clone());
        *self.ivars().bar_rows.borrow_mut() = Some(rows);
        window.makeFirstResponder(Some(&field));
        if let Some(address) = address {
            field.setStringValue(&NSString::from_str(&address));
            unsafe { field.selectText(None) };
        }
        self.refresh_command_bar("");
    }

    pub(crate) fn close_command_bar(&self) {
        let scrim = self.ivars().bar.borrow_mut().take();
        self.ivars().bar_state.borrow_mut().index = None;
        self.ivars().bar_panel.borrow_mut().take();
        self.ivars().bar_rows.borrow_mut().take();
        if let Some(field) = self.ivars().bar_field.borrow_mut().take() {
            unsafe { field.setDelegate(None) };
        }
        if let Some(scrim) = scrim {
            scrim.removeFromSuperview();
        }
        // The page takes the keys again.
        let window = self.ivars().window.borrow().clone();
        if let (Some(window), Some(page)) = (window, self.selected_page()) {
            window.makeFirstResponder(Some(&page));
        }
    }

    /// The field's text changed: list again, and complete the text inline unless it was shortened.
    pub(crate) fn command_bar_typed(&self) {
        let Some(field) = self.ivars().bar_field.borrow().clone() else { return };
        let text = field.stringValue().to_string();
        let shortened = {
            let state = self.ivars().bar_state.borrow();
            // Equal: the completed rest was deleted (Backspace), which must not complete again.
            text.len() <= state.typed.len() && state.typed.starts_with(&text)
        };
        self.ivars().bar_state.borrow_mut().showing_address = false;
        self.refresh_command_bar(&text);
        if shortened {
            return;
        }
        let completion = self.ivars().bar_state.borrow().result.inline_completion.clone();
        if let Some(c) = completion {
            // Completed past what was typed, the rest selected so typing on replaces it.
            if c.to_lowercase().starts_with(&text.to_lowercase()) && c.len() > text.len() && c.is_char_boundary(text.len()) {
                let shown = format!("{text}{}", &c[text.len()..]);
                field.setStringValue(&NSString::from_str(&shown));
                if let Some(editor) = field.currentEditor() {
                    let start = text.encode_utf16().count();
                    let len = shown.encode_utf16().count() - start;
                    editor.setSelectedRange(NSRange::new(start, len));
                }
            }
        }
    }

    /// Lists what `typed` finds and redraws the rows.
    pub(crate) fn refresh_command_bar(&self, typed: &str) {
        let query = if self.ivars().bar_state.borrow().showing_address { "" } else { typed };
        let result = self.command_bar_result(query);
        {
            let mut state = self.ivars().bar_state.borrow_mut();
            state.typed = typed.to_string();
            state.result = result;
            state.selected = 0;
            state.first = 0;
        }
        self.draw_command_bar_rows();
    }

    fn command_bar_result(&self, query: &str) -> SuggestionResult {
        let Some(space) = self.ivars().space.get() else { return SuggestionResult::default() };
        // Read before the sidebar is borrowed below: it borrows the sidebar too.
        let engine = self.search_engine();
        let doc = self.ivars().doc.borrow();
        let Some(doc) = doc.as_ref() else { return SuggestionResult::default() };
        let archive = self.ivars().archive.borrow();
        let history = self.ivars().history.borrow();
        let ranking = self.ivars().ranking.borrow();
        let settings = self.ivars().settings.borrow();
        let commands = commands();
        let home = crate::home_directory();
        let ctx = Context {
            doc,
            archive: &archive,
            history: &history,
            ranking: &ranking,
            settings: &settings,
            commands: &commands,
            // Neither ⌘T nor ⌘L offers the tab already in front.
            current_tab: self.ivars().selected.get(),
            focused_space: space,
            engine,
            home: &home,
            now: Timestamp::now(),
        };
        if query.trim().is_empty() {
            return ctx.suggestions(query);
        }
        let index = self.ivars().bar_state.borrow_mut().index.take().unwrap_or_else(|| ctx.index());
        let result = ctx.suggestions_in(query, &index);
        self.ivars().bar_state.borrow_mut().index = Some(index);
        result
    }

    pub(crate) fn draw_command_bar_rows(&self) {
        let mtm = self.mtm();
        let Some(rows) = self.ivars().bar_rows.borrow().clone() else { return };
        let Some(panel) = self.ivars().bar_panel.borrow().clone() else { return };
        for v in rows.subviews().iter() {
            v.removeFromSuperview();
        }
        let state = self.ivars().bar_state.borrow();
        let items = &state.result.items;
        let shown = items.len().min(VISIBLE_ROWS);
        let width = panel.frame().size.width;
        let label = NSColor::labelColor();
        let secondary = NSColor::secondaryLabelColor();
        for (n, item) in items.iter().enumerate().skip(state.first).take(shown) {
            let y = (n - state.first) as f64 * ROW_HEIGHT;
            let frame = rect(8.0, y, width - 16.0, ROW_HEIGHT - 4.0);
            if n == state.selected {
                let fill = ui::fill_box(mtm, frame, None, 8.0);
                fill.setFillColor(&label.colorWithAlphaComponent(0.1));
                rows.addSubview(&fill);
            }
            let favicon = self.favicon(item.favicon_key.as_deref(), ui::system_dark(mtm), 18.0);
            if favicon.is_none()
                && let Some(url) = &item.url {
                    let row = IconRow { url: url.clone(), icon_key: item.favicon_key.clone(), preset: item.is_preset_site(), visible: true, incognito: false };
                    self.want_site_icon(row);
                }
            if let Some((image, ink)) = favicon {
                let view = objc2_app_kit::NSImageView::imageViewWithImage(&image, mtm);
                view.setContentTintColor(ink.as_deref());
                view.setFrame(rect(20.0, y + 13.0, 18.0, 18.0));
                rows.addSubview(&view);
            } else if let Some(image) = ui::symbol(row_symbol(item)) {
                let view = objc2_app_kit::NSImageView::imageViewWithImage(&image, mtm);
                view.setFrame(rect(20.0, y + 13.0, 18.0, 18.0));
                view.setContentTintColor(Some(&secondary));
                rows.addSubview(&view);
            }
            let trailing_w = if item.trailing.is_some() { 140.0 } else { 0.0 };
            let title_font = NSFont::systemFontOfSize_weight(14.0, unsafe { NSFontWeightSemibold });
            let title = ui::label(mtm, &item.title, &title_font, &label);
            title.setFrame(rect(50.0, y + 5.0, width - 70.0 - trailing_w, 18.0));
            rows.addSubview(&title);
            if !item.subtitle.is_empty() {
                let sub = ui::label(mtm, &item.subtitle, &NSFont::systemFontOfSize(11.5), &secondary);
                sub.setFrame(rect(50.0, y + 24.0, width - 70.0 - trailing_w, 15.0));
                rows.addSubview(&sub);
            }
            if let Some(t) = &item.trailing {
                let tr = ui::label(mtm, t, &NSFont::systemFontOfSize(12.0), &secondary);
                tr.setAlignment(objc2_app_kit::NSTextAlignment::Right);
                tr.setFrame(rect(width - 24.0 - trailing_w, y + 14.0, trailing_w, 16.0));
                rows.addSubview(&tr);
            }
            // The whole row takes the click.
            let hit = objc2_app_kit::NSButton::new(mtm);
            hit.setFrame(frame);
            hit.setBordered(false);
            hit.setTitle(&NSString::from_str(""));
            hit.setTransparent(true);
            hit.setTag(n as isize);
            unsafe {
                hit.setTarget(Some(self.as_any()));
                hit.setAction(Some(sel!(commandRowClicked:)));
            }
            rows.addSubview(&hit);
        }
        let rows_h = if shown > 0 { shown as f64 * ROW_HEIGHT + 6.0 } else { 0.0 };
        let mut r = rows.frame();
        r.size.height = rows_h;
        rows.setFrame(r);
        let mut p = panel.frame();
        p.size.height = FIELD_HEIGHT + rows_h;
        panel.setFrame(p);
    }

    /// ↑ and ↓.
    pub(crate) fn move_bar_selection(&self, by: isize) {
        {
            let mut state = self.ivars().bar_state.borrow_mut();
            let count = state.result.items.len();
            if count == 0 {
                return;
            }
            let next = (state.selected as isize + by).clamp(0, count as isize - 1) as usize;
            state.selected = next;
            state.first = command_bar::first_shown_row(next, count, VISIBLE_ROWS, state.first);
        }
        self.draw_command_bar_rows();
    }

    /// Return, or a click on row `index`.
    pub(crate) fn run_bar_row(&self, index: usize) {
        let (item, typed, mode) = {
            let state = self.ivars().bar_state.borrow();
            let Some(item) = state.result.items.get(index).cloned() else { return };
            (item, state.typed.clone(), state.mode)
        };
        self.close_command_bar();
        let now = Timestamp::now();
        // What was typed led here: the next time it ranks first.
        if let Some(url) = item.url.as_ref().filter(|_| !typed.trim().is_empty() && item.id != "typed") {
            self.ivars().ranking.borrow_mut().record_query(&typed, url);
        }
        match &item.kind {
            SuggestionKind::SwitchToTab(id) if mode == BarMode::Split => self.join_split(*id),
            SuggestionKind::SwitchToTab(id) => {
                self.ivars().ranking.borrow_mut().record_switch(*id, now);
                self.select(*id);
            }
            SuggestionKind::Archived(id) => self.restore_from_archive(*id),
            SuggestionKind::Navigate | SuggestionKind::Search | SuggestionKind::History | SuggestionKind::TopDomain => {
                let Some(url) = item.url.clone() else { return };
                if item.kind == SuggestionKind::Navigate {
                    let profile = self.current_profile();
                    self.ivars().history.borrow_mut().record_typed(&url, profile, now);
                    self.save_history();
                }
                self.open_url(&url, mode);
            }
            SuggestionKind::Command(id) => {
                self.ivars().ranking.borrow_mut().record_command(id);
                if let Some(action) = command_selector(id) {
                    unsafe { NSApplication::sharedApplication(self.mtm()).sendAction_to_from(action, None, None) };
                }
            }
            SuggestionKind::SwitchSpace(space) => self.focus_space(*space),
            SuggestionKind::MoveToSpace(space) => {
                if let Some(tab) = self.ivars().selected.get()
                    && self.with_doc(|d| d.move_to_space(tab, *space)) {
                        self.save();
                        self.select(tab);
                    }
            }
        }
        self.save_ranking();
    }

    /// A page from the bar: in the tab shown for ⌘L, else in a new tab.
    fn open_url(&self, url: &str, mode: BarMode) {
        if mode == BarMode::Peek
            && let Some(page) = self.peek_page()
        {
            crate::load(&page, url);
            return;
        }
        match (mode, self.ivars().selected.get()) {
            (BarMode::CurrentTab, Some(tab)) => self.navigate(tab, url),
            (BarMode::Split, Some(_)) => self.open_in_new_pane(url),
            _ => self.open_tab(url),
        }
    }

    fn restore_from_archive(&self, id: Id) {
        let Some(space) = self.ivars().space.get() else { return };
        let restored = {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.restore_archived(&mut archive, id, space, false, Timestamp::now()))
        };
        if let Some(id) = restored {
            self.save();
            self.save_archive();
            self.select(id);
        }
    }
}

fn row_symbol(item: &Suggestion) -> &str {
    if let Some(s) = &item.symbol {
        return s;
    }
    match item.kind {
        SuggestionKind::SwitchToTab(_) => "macwindow",
        SuggestionKind::Archived(_) => "archivebox",
        SuggestionKind::SwitchSpace(_) => "square.stack",
        _ => "globe",
    }
}
