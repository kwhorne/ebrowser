//! The command bar over the window: ⌘T opens it for a new tab, ⌘L for the tab shown. What it
//! lists comes from ebrowser-core's `command_bar`; this file draws it and runs the row picked.

use ebrowser_core::command_bar::{self, CommandSpec, Context, SearchIndex, Suggestion, SuggestionKind, SuggestionResult, VISIBLE_ROWS};
use ebrowser_core::favicon::IconRow;
use ebrowser_core::palette::Rgba;
use ebrowser_core::site_search::{self, RemoteSuggestions, Scope};
use ebrowser_core::{Id, Timestamp};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::{
    NSApplication, NSAutoresizingMaskOptions, NSButton, NSColor, NSFocusRingType, NSFont, NSFontWeightSemibold, NSTextField,
    NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{NSRange, NSString};

use crate::AppDelegate;
use crate::ui::{self, FlippedView, ScrimView, rect};

const WIDTH: f64 = 680.0;
const FIELD_HEIGHT: f64 = 56.0;
const ROW_HEIGHT: f64 = 48.0;
/// The notice's banner at the bottom of the bar: Arc's 60 pt, in the last row's place.
const BANNER_HEIGHT: f64 = 60.0;
/// The field's inset from the bar's sides.
const FIELD_X: f64 = 20.0;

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
    /// A Little Window's own bar, in that window (Little Arc, Cra's LittleWindowController): a
    /// page opens in the Little Window; a tab or the Archive's page in the browser window.
    Little,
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
    /// The scope Tab entered: a site, or the space's tabs.
    pub scope: Option<Scope>,
    /// What was typed when Tab entered the scope; Backspace on the empty field puts it back.
    pub scope_typed: String,
    /// The address the bar opened with (⌘L), which Esc in a scope goes back to.
    pub opened_address: Option<String>,
    /// The search engine's answers while the bar is open.
    pub remote: RemoteSuggestions,
    /// The suggestions notice's banner, opened from the (i) in this ⌘T.
    pub banner: bool,
    /// Which opening of the bar this is: an answer to an earlier one is dropped.
    pub serial: u64,
    /// The scope's pill, the hint for the scope offered, and the (i): drawn again with each list.
    pub chrome: Vec<Retained<NSView>>,
    /// The Little Window the bar is open in.
    pub little: Option<Retained<objc2_app_kit::NSWindow>>,
}

static BAR_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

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
        // A Little Window's bar opens in it, 500 pt wide at most (Cra's LittleMetrics.commandBarWidth).
        let little = if mode == BarMode::Little { self.key_little().and_then(|i| self.little_window(i)) } else { None };
        if mode == BarMode::Little && little.is_none() {
            return;
        }
        let Some(window) = little.clone().or_else(|| self.ivars().window.borrow().clone()) else { return };
        let Some(content) = window.contentView() else { return };
        let bounds = content.bounds();

        let scrim = ScrimView::new(mtm, bounds);
        scrim.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        let width = if little.is_some() { 500f64.min(bounds.size.width - 40.0) } else { WIDTH.min(bounds.size.width - 40.0) };
        let x = ((bounds.size.width - width) / 2.0).max(0.0);
        let y = if little.is_some() { 44.0 } else { (bounds.size.height * 0.16).max(40.0) };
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
        field.setFrame(rect(FIELD_X, 16.0, width - 2.0 * FIELD_X, 26.0));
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
            BarMode::Little => self.key_little().and_then(|i| self.little_page(i)).and_then(|p| unsafe { p.URL() }).and_then(|u| u.absoluteString()).map(|s| s.to_string()),
            _ => None,
        }
        .filter(|u| u != crate::NEW_TAB_URL);
        let mode = if address.is_some() || !matches!(mode, BarMode::CurrentTab | BarMode::Peek) { mode } else { BarMode::NewTab };
        let serial = BAR_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        *self.ivars().bar_state.borrow_mut() =
            BarState { mode, showing_address: address.is_some(), opened_address: address.clone(), serial, little, ..Default::default() };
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
        // The page takes the keys again: the Little Window's own, or the tab's.
        if let Some(little) = self.ivars().bar_state.borrow_mut().little.take() {
            if let Some(page) = self.little_index_of(&little).and_then(|i| self.little_page(i)) {
                little.makeFirstResponder(Some(&page));
            }
            return;
        }
        let window = self.ivars().window.borrow().clone();
        if let (Some(window), Some(page)) = (window, self.selected_page()) {
            window.makeFirstResponder(Some(&page));
        }
    }

    /// Space typed after a keyword typed out in full, where Space starts one as Tab does: the bar
    /// searches there (Chromium's omnibox, Cra #944). Backspace gives back the keyword and its space.
    fn space_after_keyword(&self, field: &NSTextField, text: &str) -> bool {
        let before = {
            let state = self.ivars().bar_state.borrow();
            if state.scope.is_some() || state.showing_address {
                return false;
            }
            state.typed.clone()
        };
        // Typed, not pasted: the key in hand is the space bar.
        let typed = objc2_app_kit::NSApplication::sharedApplication(self.mtm())
            .currentEvent()
            .is_some_and(|e| e.r#type() == objc2_app_kit::NSEventType::KeyDown && e.characters().is_some_and(|c| c.to_string() == " "));
        let site = {
            let engines = self.ivars().search_engines.borrow();
            site_search::SiteSearch::space_match(&before, text, typed, &engines.keywords, engines.space_triggers)
        };
        let Some(site) = site else { return false };
        {
            let mut state = self.ivars().bar_state.borrow_mut();
            state.scope = Some(Scope::Site(site));
            state.scope_typed = text.to_string();
            state.banner = false;
        }
        field.setStringValue(&NSString::from_str(""));
        self.refresh_command_bar("");
        true
    }

    /// The field's text changed: list again, and complete the text inline unless it was shortened.
    pub(crate) fn command_bar_typed(&self) {
        let Some(field) = self.ivars().bar_field.borrow().clone() else { return };
        let text = field.stringValue().to_string();
        if self.space_after_keyword(&field, &text) {
            return;
        }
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

    /// Lists what `typed` finds and redraws the rows; asks the engine about it.
    /// The open bar's field holds `text`, the cursor after it, and its rows follow.
    pub(crate) fn type_in_command_bar(&self, text: &str) {
        let Some(field) = self.ivars().bar_field.borrow().clone() else { return };
        field.setStringValue(&NSString::from_str(text));
        if let Some(editor) = field.currentEditor() {
            let end = text.encode_utf16().count();
            editor.setSelectedRange(objc2_foundation::NSRange::new(end, 0));
        }
        self.refresh_command_bar(text);
    }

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
        self.draw_bar_chrome();
        self.ask_for_search_suggestions(query);
    }

    /// Lists again for the same text (an answer came in), the row picked staying picked.
    fn relist_command_bar(&self) {
        let (query, picked) = {
            let state = self.ivars().bar_state.borrow();
            let query = if state.showing_address { String::new() } else { state.typed.clone() };
            (query, state.result.items.get(state.selected).map(|s| s.id.clone()))
        };
        let result = self.command_bar_result(&query);
        {
            let mut state = self.ivars().bar_state.borrow_mut();
            let selected = picked.and_then(|id| result.items.iter().position(|s| s.id == id)).unwrap_or(0);
            let count = result.items.len();
            state.result = result;
            state.selected = selected;
            state.first = command_bar::first_shown_row(selected, count, VISIBLE_ROWS, state.first);
        }
        self.draw_command_bar_rows();
        self.draw_bar_chrome();
    }

    /// The engine's suggestions for `query`, unless they are off, kept, or the bar is in a scope.
    fn ask_for_search_suggestions(&self, query: &str) {
        if !self.ivars().settings.borrow().search_suggestions {
            return;
        }
        let (q, serial) = {
            let mut state = self.ivars().bar_state.borrow_mut();
            if state.scope.is_some() {
                return;
            }
            let Some(q) = state.remote.begin(query) else { return };
            (q, state.serial)
        };
        // A test asks a server of its own in place of the engine.
        let url = match std::env::var("EBROWSER_TEST_SUGGEST_URL") {
            Ok(template) => site_search::expand(&template, &q),
            Err(_) => self.search_engine().suggest_url(&q),
        };
        crate::suggest::ask(serial, q, url, crate::suggest::accept_language());
    }

    /// The engine answered `query` for the bar opened as `serial`; None for no answer.
    pub(crate) fn search_suggestions_arrived(&self, serial: u64, query: String, items: Option<Vec<site_search::RemoteItem>>) {
        if !self.bar_is_open() {
            return;
        }
        let shown = {
            let mut state = self.ivars().bar_state.borrow_mut();
            if state.serial != serial {
                return;
            }
            state.remote.answered(&query, items)
        };
        if shown {
            self.relist_command_bar();
        }
    }

    /// Tab on text that offers a scope: the bar searches there, its pill before the field. Tab on
    /// the empty field: the browser's actions (Arc's `typeTravel`, Cra #195).
    pub(crate) fn enter_bar_scope(&self) -> bool {
        let Some(field) = self.ivars().bar_field.borrow().clone() else { return false };
        let empty = field.stringValue().to_string().trim().is_empty();
        {
            let mut state = self.ivars().bar_state.borrow_mut();
            if state.scope.is_some() || state.showing_address {
                return false;
            }
            let scope = match state.result.scope.clone() {
                Some(scope) => scope,
                None if empty => Scope::Actions,
                None => return false,
            };
            state.scope = Some(scope);
            state.scope_typed = state.typed.clone();
            state.banner = false;
        }
        field.setStringValue(&NSString::from_str(""));
        self.refresh_command_bar("");
        let colour = match self.ivars().bar_state.borrow().scope.as_ref() {
            Some(ebrowser_core::site_search::Scope::Site(site)) => site.color.as_deref().and_then(ebrowser_core::palette::hex::components),
            _ => None,
        };
        self.scope_changed(colour);
        true
    }

    /// Tab into a scope and Backspace out of it: the bar dips and comes back, and a site's colour
    /// washes through it and fades (Arc's arc_commandBarBounce and SplashView, as Cra plays them).
    fn scope_changed(&self, colour: Option<ebrowser_core::palette::Rgba>) {
        use objc2_app_kit::NSAnimatablePropertyContainer;
        use objc2_quartz_core::{CABasicAnimation, CAMediaTiming, CAMediaTimingFunction, CATransform3D, NSValueCATransform3DAdditions};
        let Some(panel) = self.ivars().bar_panel.borrow().clone() else { return };
        panel.setWantsLayer(true);
        if let Some(layer) = panel.layer() {
            // About 1 % smaller and back within 0.2 s, about the bar's centre.
            let b = panel.bounds();
            let (cx, cy) = (b.size.width / 2.0, b.size.height / 2.0);
            let t = CATransform3D::new_translation(cx, cy, 0.0).scale(0.99, 0.99, 1.0).translate(-cx, -cy, 0.0);
            let dip = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform")));
            unsafe { dip.setToValue(Some(&<objc2_foundation::NSValue as NSValueCATransform3DAdditions>::valueWithCATransform3D(t))) };
            dip.setDuration(0.1);
            dip.setAutoreverses(true);
            dip.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe { objc2_quartz_core::kCAMediaTimingFunctionEaseOut })));
            layer.addAnimation_forKey(&dip, Some(&NSString::from_str("arc_commandBarBounce")));
        }
        let Some(colour) = colour.filter(|_| self.ivars().settings.borrow().command_bar_site_color) else { return };
        // The colour over the bar's ground, under its field and rows, fading out over 1.2 s.
        let mtm = self.mtm();
        let wash = crate::ui::fill_box(mtm, panel.bounds(), Some(ebrowser_core::palette::Rgba::new(colour.r, colour.g, colour.b, 0.45)), 12.0);
        let first = panel.subviews().firstObject();
        panel.addSubview_positioned_relativeTo(&wash, objc2_app_kit::NSWindowOrderingMode::Below, first.as_deref());
        let fading = wash.clone();
        objc2_app_kit::NSAnimationContext::runAnimationGroup_completionHandler(
            &block2::RcBlock::new(move |ctx: std::ptr::NonNull<objc2_app_kit::NSAnimationContext>| {
                let ctx = unsafe { ctx.as_ref() };
                ctx.setDuration(1.2);
                ctx.setTimingFunction(Some(&CAMediaTimingFunction::functionWithName(unsafe { objc2_quartz_core::kCAMediaTimingFunctionEaseOut })));
                fading.animator().setAlphaValue(0.0);
            }),
            Some(&block2::RcBlock::new({
                let wash = wash.clone();
                move || wash.removeFromSuperview()
            })),
        );
    }

    /// Backspace on the empty field in a scope: the text it had, and the hint offering it again.
    pub(crate) fn leave_bar_scope(&self) -> bool {
        let Some(field) = self.ivars().bar_field.borrow().clone() else { return false };
        if !field.stringValue().to_string().is_empty() {
            return false;
        }
        let typed = {
            let mut state = self.ivars().bar_state.borrow_mut();
            if state.scope.take().is_none() {
                return false;
            }
            std::mem::take(&mut state.scope_typed)
        };
        field.setStringValue(&NSString::from_str(&typed));
        if let Some(editor) = field.currentEditor() {
            editor.setSelectedRange(NSRange::new(typed.encode_utf16().count(), 0));
        }
        self.refresh_command_bar(&typed);
        self.scope_changed(None);
        true
    }

    /// Esc in a scope: the bar as it opened, rather than closed (Arc).
    pub(crate) fn escape_bar_scope(&self) -> bool {
        let Some(field) = self.ivars().bar_field.borrow().clone() else { return false };
        let opened = {
            let mut state = self.ivars().bar_state.borrow_mut();
            if state.scope.take().is_none() {
                return false;
            }
            state.scope_typed.clear();
            state.showing_address = state.opened_address.is_some();
            state.opened_address.clone()
        };
        field.setStringValue(&NSString::from_str(opened.as_deref().unwrap_or("")));
        if opened.is_some() {
            unsafe { field.selectText(None) };
        }
        self.refresh_command_bar(opened.as_deref().unwrap_or(""));
        true
    }

    /// The (i): the notice's banner in the bar's last row.
    pub(crate) fn show_suggestions_notice(&self) {
        self.ivars().bar_state.borrow_mut().banner = true;
        self.draw_command_bar_rows();
        self.draw_bar_chrome();
        let window = self.ivars().window.borrow().clone();
        if let (Some(window), Some(field)) = (window, self.ivars().bar_field.borrow().clone()) {
            window.makeFirstResponder(Some(&field));
        }
    }

    /// The banner's Dismiss: no (i) again, on any later ⌘T (windows.json, as Cra keeps it).
    pub(crate) fn dismiss_suggestions_notice(&self) {
        self.ivars().prefs.borrow_mut().search_suggestions_notice_dismissed = true;
        self.save_windows();
        self.ivars().bar_state.borrow_mut().banner = false;
        self.draw_command_bar_rows();
        self.draw_bar_chrome();
    }

    /// The pill of the scope the bar is in, or the hint for the one Tab would enter, and the (i).
    fn draw_bar_chrome(&self) {
        let mtm = self.mtm();
        let Some(panel) = self.ivars().bar_panel.borrow().clone() else { return };
        let Some(field) = self.ivars().bar_field.borrow().clone() else { return };
        let (scope, offered, badge) = {
            let settings = self.ivars().settings.borrow();
            let dismissed = self.ivars().prefs.borrow().search_suggestions_notice_dismissed;
            let mut state = self.ivars().bar_state.borrow_mut();
            for v in state.chrome.drain(..) {
                v.removeFromSuperview();
            }
            let offered = if state.scope.is_none() && !state.showing_address { state.result.scope.clone() } else { None };
            let badge = site_search::shows_notice_badge(
                settings.search_suggestions,
                dismissed,
                state.banner,
                state.scope.is_some(),
                offered.is_some(),
            );
            (state.scope.clone(), offered, badge)
        };
        let width = panel.frame().size.width;
        let mut left = FIELD_X;
        let mut right = width - FIELD_X;
        let mut chrome: Vec<Retained<NSView>> = Vec::new();
        let semibold = NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold });
        if let Some(scope) = &scope {
            let text = ui::label(mtm, scope.name(), &semibold, &NSColor::whiteColor());
            let w = text.fittingSize().width.ceil() + 20.0;
            let pill = FlippedView::new(mtm, rect(16.0, 15.0, w, 26.0));
            pill.setWantsLayer(true);
            let fill = scope.color().and_then(ebrowser_core::palette::hex::components).map(ui::ns_color).unwrap_or_else(NSColor::controlAccentColor);
            if let Some(layer) = pill.layer() {
                layer.setCornerRadius(7.0);
                layer.setBackgroundColor(Some(&fill.CGColor()));
            }
            text.setFrame(rect(10.0, 4.0, w - 20.0, 18.0));
            pill.addSubview(&text);
            panel.addSubview(&pill);
            left = 16.0 + w + 8.0;
            chrome.push(Retained::into_super(pill));
        }
        if let Some(offered) = offered {
            let cap = ui::fill_box(mtm, rect(right - 36.0, 17.0, 36.0, 22.0), None, 5.0);
            cap.setFillColor(&NSColor::labelColor().colorWithAlphaComponent(0.1));
            let key = ui::label(mtm, "Tab", &NSFont::systemFontOfSize_weight(11.0, unsafe { NSFontWeightSemibold }), &NSColor::secondaryLabelColor());
            key.setAlignment(objc2_app_kit::NSTextAlignment::Center);
            key.setFrame(rect(right - 36.0, 20.0, 36.0, 16.0));
            let hint = ui::label(mtm, &offered.hint(), &semibold, &NSColor::labelColor().colorWithAlphaComponent(0.33));
            let hw = hint.fittingSize().width.ceil();
            hint.setFrame(rect(right - 36.0 - 10.0 - hw, 19.0, hw, 18.0));
            let views: [Retained<NSView>; 3] =
                [Retained::into_super(cap), Retained::into_super(Retained::into_super(key)), Retained::into_super(Retained::into_super(hint))];
            for v in views {
                panel.addSubview(&v);
                chrome.push(v);
            }
            right -= 36.0 + 10.0 + hw + 8.0;
        } else if badge
            && let Some(image) = ui::symbol("info.circle")
        {
            let button = unsafe { NSButton::buttonWithImage_target_action(&image, Some(self.as_any()), Some(sel!(commandBarNotice:)), mtm) };
            button.setBordered(false);
            button.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            button.setFrame(rect(right - 20.0, 18.0, 20.0, 20.0));
            button.setToolTip(Some(&NSString::from_str("Search suggestions")));
            panel.addSubview(&button);
            chrome.push(Retained::into_super(Retained::into_super(button)));
            right -= 28.0;
        }
        field.setFrame(rect(left, 16.0, (right - left).max(40.0), 26.0));
        let placeholder = if scope.is_some() { "Search…" } else { "Search or Enter URL…" };
        field.setPlaceholderString(Some(&NSString::from_str(placeholder)));
        self.ivars().bar_state.borrow_mut().chrome = chrome;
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
        let (scope, remote) = {
            let state = self.ivars().bar_state.borrow();
            (state.scope.clone(), if state.scope.is_none() { state.remote.items(query) } else { Vec::new() })
        };
        let engines = self.ivars().search_engines.borrow();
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
            remote: &remote,
            keywords: &engines.keywords,
            // ⌘T lists the space's folders to show in the sidebar; ⌘L and the others don't.
            folder_space: (self.ivars().bar_state.borrow().mode == BarMode::NewTab).then_some(space),
        };
        match scope {
            Some(Scope::Site(site)) => return ctx.suggestions_in_site(query, &site),
            Some(Scope::Tabs) => return ctx.suggestions_in_tabs(query),
            Some(Scope::Actions) => return ctx.suggestions_in_actions(query),
            None => {}
        }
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
        let banner = state.banner;
        // The banner takes the last of the rows' places (Arc lists four rows, not five).
        let shown = items.len().min(if banner { VISIBLE_ROWS - 1 } else { VISIBLE_ROWS });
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
        let mut rows_h = if shown > 0 { shown as f64 * ROW_HEIGHT + 6.0 } else { 0.0 };
        if banner {
            let bar = ui::fill_box(mtm, rect(0.0, rows_h, width, BANNER_HEIGHT), Some(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), 0.0);
            rows.addSubview(&bar);
            let text = ui::label(mtm, site_search::NOTICE_TEXT, &NSFont::systemFontOfSize(12.5), &NSColor::whiteColor());
            text.setFrame(rect(20.0, rows_h + 21.0, width - 260.0, 18.0));
            rows.addSubview(&text);
            let target = self.as_any();
            let settings = unsafe {
                NSButton::buttonWithTitle_target_action(&NSString::from_str("Search Settings…"), Some(target), Some(sel!(commandBarSearchSettings:)), mtm)
            };
            settings.setFrame(rect(width - 236.0, rows_h + 15.0, 130.0, 30.0));
            rows.addSubview(&settings);
            let dismiss =
                unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Dismiss"), Some(target), Some(sel!(commandBarDismissNotice:)), mtm) };
            dismiss.setFrame(rect(width - 100.0, rows_h + 15.0, 84.0, 30.0));
            rows.addSubview(&dismiss);
            rows_h += BANNER_HEIGHT;
        }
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
            let visible = if state.banner { VISIBLE_ROWS - 1 } else { VISIBLE_ROWS };
            state.first = command_bar::first_shown_row(next, count, visible, state.first);
        }
        self.draw_command_bar_rows();
    }

    /// Return, or a click on row `index`.
    pub(crate) fn run_bar_row(&self, index: usize) {
        let (item, typed, mode, little) = {
            let state = self.ivars().bar_state.borrow();
            let Some(item) = state.result.items.get(index).cloned() else { return };
            (item, state.typed.clone(), state.mode, state.little.clone())
        };
        self.close_command_bar();
        // From a Little Window, what isn't a page for it is the browser window's: it comes forward.
        if little.is_some() && !matches!(item.kind, SuggestionKind::Navigate | SuggestionKind::Search | SuggestionKind::History | SuggestionKind::TopDomain)
            && let Some(window) = self.ivars().window.borrow().clone()
        {
            window.makeKeyAndOrderFront(None);
        }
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
                self.open_url(&url, mode, little.as_deref());
            }
            SuggestionKind::Command(id) => {
                self.ivars().ranking.borrow_mut().record_command(id);
                if let Some(action) = command_selector(id) {
                    unsafe { NSApplication::sharedApplication(self.mtm()).sendAction_to_from(action, None, None) };
                }
            }
            SuggestionKind::SwitchSpace(space) => self.focus_space(*space),
            SuggestionKind::RevealFolder(folder) => self.reveal_folder(*folder),
            SuggestionKind::MoveToFolder(folder) => {
                if let Some(tab) = self.ivars().selected.get() {
                    self.move_row_to_folder(tab, *folder);
                }
            }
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
    fn open_url(&self, url: &str, mode: BarMode, little: Option<&objc2_app_kit::NSWindow>) {
        if mode == BarMode::Peek
            && let Some(page) = self.peek_page()
        {
            crate::load(&page, url);
            return;
        }
        if mode == BarMode::Little {
            if let Some(page) = little.and_then(|w| self.little_index_of(w)).and_then(|i| self.little_page(i)) {
                crate::load(&page, url);
            }
            return;
        }
        match (mode, self.ivars().selected.get()) {
            (BarMode::CurrentTab, Some(tab)) => self.navigate(tab, url),
            (BarMode::Split, Some(_)) => self.open_in_new_pane(url),
            _ => {
                // Air Traffic Control for ⌘T (Arc 1.173): a route to a space opens the new tab
                // there, and the window goes along.
                let routed = self.ivars().settings.borrow().space_for_typed_url(url);
                if let Some(space) = routed
                    && self.ivars().space.get() != Some(space)
                    && self.with_doc(|d| d.space(space).is_some())
                {
                    self.focus_space(space);
                }
                self.open_tab(url)
            }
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
