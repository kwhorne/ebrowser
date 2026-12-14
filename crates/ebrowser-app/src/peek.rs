//! Peek, after Cra: a link from a pinned tab to another site (or Shift-clicked) opens on a card
//! over the page. The card grows out of the click, the page behind it fades, and Close, Expand
//! (⌘O) and Add To Split sit beside it. A click beside the card, Esc or ⌘W closes it.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::time::Instant;

use block2::RcBlock;
use ebrowser_core::Id;
use ebrowser_core::peek::{Rect, layout};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use ebrowser_core::peek::close_hold;
use objc2_app_kit::{NSApplication, NSAutoresizingMaskOptions, NSEvent, NSView, NSWindowOrderingMode};
use objc2_foundation::{NSPoint, NSRect, NSTimer};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

use crate::AppDelegate;
use crate::ui::{self, rect};

pub struct PeekIvars {
    state: RefCell<Option<PeekState>>,
    /// The last left click in the window: where and when, for the card to grow from.
    last_click: Cell<Option<(Instant, NSPoint)>>,
    /// The link last pressed on a page, in the window's content: the card grows from it.
    last_link: Cell<Option<(Instant, NSRect)>>,
    /// Arc's two-finger swipe over the page around the card.
    swipe: Cell<ebrowser_core::peek::swipe::Swipe>,
    swipe_timer: RefCell<Option<Retained<NSTimer>>>,
    /// Esc over the Peek: the page has it first (Cra's PeekEscapePresses).
    escape: Cell<ebrowser_core::peek::escape::Presses>,
    /// The press the page has: Esc's menu item leaves it alone.
    escape_event: Cell<Option<f64>>,
}

impl Default for PeekIvars {
    fn default() -> Self {
        PeekIvars {
            state: RefCell::default(),
            last_click: Cell::new(None),
            last_link: Cell::new(None),
            swipe: Cell::new(Default::default()),
            swipe_timer: RefCell::default(),
            escape: Cell::new(Default::default()),
            escape_event: Cell::new(None),
        }
    }
}

/// Arc's red for a close that waits for a second one (DestructiveButtonFace).
const HOLD_FILL: ebrowser_core::palette::Rgba = ebrowser_core::palette::Rgba { r: 0.961, g: 0.216, b: 0.078, a: 1.0 };
/// The pill's width with "Confirm" after the glyph.
const HOLD_WIDTH: f64 = 104.0;

struct PeekState {
    page: Retained<WKWebView>,
    card: Retained<NSView>,
    /// Arc's Peek card bar, over the page at the card's top.
    bar: Retained<crate::ui::FlippedView>,
    column: Retained<NSView>,
    veil: Retained<PeekVeil>,
    source_tab: Option<Id>,
    /// Where it grew from, and the card it grew to (the content view's points, y up).
    source: Rect,
    card_rect: Rect,
    timer: Option<Retained<NSTimer>>,
    closing: bool,
    /// Hidden with its page alive while another tab shows (Cra's PeekPresence.parked).
    parked: bool,
    /// The Close button and its pill, which widen into Arc's red "Confirm".
    close_pill: Retained<objc2_app_kit::NSBox>,
    close_button: Retained<objc2_app_kit::NSButton>,
    /// The button column where it rests.
    column_rest: Rect,
    /// A close waits for a second one until then (Arc's Confirm pill).
    hold: Option<(close_hold::Hold, Instant)>,
}

fn app_delegate(mtm: MainThreadMarker) -> Option<Retained<AppDelegate>> {
    let delegate = NSApplication::sharedApplication(mtm).delegate()?;
    let any: &AnyObject = ProtocolObject::as_ref(&*delegate);
    Some(any.downcast_ref::<AppDelegate>()?.retain())
}

define_class!(
    /// Over the page beside the card: a click there closes the Peek.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBPeekVeil"]
    pub struct PeekVeil;

    impl PeekVeil {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            if let Some(app) = app_delegate(self.mtm()) {
                app.try_close_peek(close_hold::Attempt::Background);
            }
        }

        /// Two fingers over the page around the card: Arc's swipe to dismiss.
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            if let Some(app) = app_delegate(self.mtm()) {
                app.peek_swipe(event);
            }
        }
    }
);

impl PeekVeil {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

fn ns(r: Rect) -> NSRect {
    rect(r.x, r.y, r.width, r.height)
}

impl AppDelegate {
    /// A Peek on screen: not closing, not waiting behind another tab.
    pub(crate) fn peek_is_open(&self) -> bool {
        self.ivars().peek.state.borrow().as_ref().is_some_and(|s| !s.closing && !s.parked)
    }

    /// The page of the Peek on screen.
    pub(crate) fn peek_page(&self) -> Option<Retained<WKWebView>> {
        self.ivars().peek.state.borrow().as_ref().filter(|s| !s.parked).map(|s| s.page.clone())
    }

    /// The Peek's page, on screen or waiting.
    fn any_peek_page(&self) -> Option<Retained<WKWebView>> {
        self.ivars().peek.state.borrow().as_ref().map(|s| s.page.clone())
    }

    /// Arc keeps a Peek per tab (Cra's PeekPresence): it waits hidden, page and scroll kept, while
    /// another tab shows, is there again with its tab, and goes when its tab does. A Peek from no
    /// tab goes at once.
    pub(crate) fn peek_follows_tab(&self, shown: Option<Id>) {
        let (source, parked) = {
            let state = self.ivars().peek.state.borrow();
            let Some(s) = state.as_ref().filter(|s| !s.closing) else { return };
            (s.source_tab, s.parked)
        };
        let Some(source) = source else {
            if shown.is_some() || !parked {
                self.close_peek(false);
            }
            return;
        };
        if !self.with_doc(|d| d.item(source).is_some_and(|i| i.is_tab())) {
            self.close_peek(false);
            return;
        }
        let on_screen = shown.is_some_and(|t| t == source || self.with_doc(|d| d.pane_tabs(t).contains(&source)));
        if on_screen == !parked {
            return;
        }
        let state = self.ivars().peek.state.borrow_mut().take();
        let Some(mut s) = state else { return };
        s.parked = !on_screen;
        for v in [&s.card, &s.column] {
            v.setHidden(!on_screen);
        }
        s.veil.setHidden(!on_screen);
        let page = s.page.clone();
        *self.ivars().peek.state.borrow_mut() = Some(s);
        if let Some(area) = self.ivars().page_area.borrow().as_ref() {
            let fills = ebrowser_core::full_screen::page_fills_window(self.full_screen(), self.sidebar_visible());
            area.setAlphaValue(if on_screen { layout::PAGE_ALPHA } else { 1.0 });
            scale_page_area(area, if on_screen && !fills { layout::PAGE_SCALE } else { 1.0 });
        }
        if on_screen && let Some(window) = self.ivars().window.borrow().as_ref() {
            window.makeFirstResponder(Some(&page));
        }
    }

    /// A left click somewhere in the window, for the next Peek to grow from.
    pub(crate) fn note_click(&self, at: NSPoint) {
        self.ivars().peek.last_click.set(Some((Instant::now(), at)));
    }

    /// A link pressed on `page` at its CSS rectangle: kept, in the window's content, for a Peek
    /// opened in the next second to grow from (Cra's PeekPage.sourceRect).
    pub(crate) fn note_link_rect(&self, page: &WKWebView, x: f64, y: f64, w: f64, h: f64) {
        let zoom = unsafe { page.pageZoom() };
        let bounds = page.bounds();
        let (x, y, w, h) = (x * zoom, y * zoom, w * zoom, h * zoom);
        let r = if page.isFlipped() { rect(x, y, w, h) } else { rect(x, bounds.size.height - y - h, w, h) };
        let Some(content) = self.ivars().window.borrow().as_ref().and_then(|w| w.contentView()) else { return };
        let in_content = page.convertRect_toView(r, Some(&content));
        self.ivars().peek.last_link.set(Some((Instant::now(), in_content)));
    }

    /// The page area as the Peek sees it: the window's content beside a docked sidebar, on
    /// whichever side it is.
    fn peek_area(&self) -> Option<(Rect, Rect)> {
        let window = self.ivars().window.borrow().clone()?;
        let content = window.contentView()?;
        let b = content.bounds().size;
        let side = if self.sidebar_visible() { self.ivars().sidebar.borrow().as_ref().map_or(0.0, |s| s.frame().size.width) } else { 0.0 };
        let (min_x, max_x) = if self.sidebar_on_right() { (0.0, Some(b.width - side)) } else { (side, None) };
        let area = layout::area(b.width, b.height, min_x, max_x);
        let dismiss = layout::dismiss_area(Rect::new(0.0, 0.0, b.width, b.height), min_x, max_x);
        Some((area, dismiss))
    }

    /// Opens `url` on a card over the page; with `configuration`, WebKit's pop-up loads into the
    /// page this returns.
    pub(crate) fn open_peek(&self, url: &str, source_tab: Option<Id>, configuration: Option<&WKWebViewConfiguration>) -> Option<Retained<WKWebView>> {
        self.close_peek(false);
        let mtm = self.mtm();
        let window = self.ivars().window.borrow().clone()?;
        let content = window.contentView()?;
        let (area, dismiss) = self.peek_area()?;
        let card_rect = layout::card(area);
        let page_frame = self.ivars().page_area.borrow().as_ref().map(|p| p.frame())?;
        let page_rect = Rect::new(page_frame.origin.x, page_frame.origin.y, page_frame.size.width, page_frame.size.height);
        let since = self.ivars().peek.last_click.get();
        let pointer = since.map(|(_, p)| (p.x, p.y));
        let age = since.map_or(f64::MAX, |(t, _)| t.elapsed().as_secs_f64());
        // The link pressed, if it was just now and on the page; else around the click.
        let link = self.ivars().peek.last_link.take().filter(|(t, _)| t.elapsed().as_secs_f64() < layout::CLICK_RECENCY).map(|(_, r)| Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height));
        let link = link.filter(|r| r.width > 0.0 && r.height > 0.0 && page_rect.contains(r.x + r.width / 2.0, r.y + r.height / 2.0));
        let source = link.or_else(|| layout::click_origin(pointer, age, page_rect)).unwrap_or(area);

        let page = match configuration {
            Some(config) => unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), NSRect::ZERO, config) },
            None => {
                let config = self.page_configuration();
                // The Peek opens in its source tab's profile.
                if let Some(tab) = source_tab {
                    unsafe { config.setWebsiteDataStore(&self.data_store(self.profile_of_tab(tab))) };
                }
                unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), NSRect::ZERO, &config) }
            }
        };
        self.attach_page(&page);
        unsafe { page.setAllowsBackForwardNavigationGestures(true) };
        if configuration.is_none() {
            crate::load(&page, url);
        }

        let veil = PeekVeil::new(mtm, ns(dismiss));
        let card = NSView::initWithFrame(NSView::alloc(mtm), ns(source));
        card.setWantsLayer(true);
        if let Some(layer) = card.layer() {
            layer.setCornerRadius(layout::CORNER_RADIUS);
            layer.setMasksToBounds(true);
        }
        let cb = card.bounds();
        let bar_height = ebrowser_core::toolbar::HEIGHT;
        page.setFrame(rect(0.0, 0.0, cb.size.width, (cb.size.height - bar_height).max(0.0)));
        page.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        card.addSubview(&page);
        // Laid out for the card it grows to; its views keep their places as it grows.
        let bar = crate::ui::FlippedView::new(mtm, rect(0.0, (cb.size.height - bar_height).max(0.0), cb.size.width, bar_height));
        bar.setWantsLayer(true);
        bar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin);
        card.addSubview(&bar);

        // Close, Expand and Add To Split: dark pills with white glyphs.
        let buttons = layout::buttons(card_rect);
        let col = buttons.iter().fold(None::<Rect>, |acc, b| {
            Some(match acc {
                None => *b,
                Some(a) => {
                    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
                    Rect::new(x0, y0, a.max_x().max(b.max_x()) - x0, a.max_y().max(b.max_y()) - y0)
                }
            })
        })?;
        let column = NSView::initWithFrame(NSView::alloc(mtm), ns(col));
        let specs = [
            ("xmark", "Close (⌘W)", sel!(peekClose:)),
            ("arrow.up.left.and.arrow.down.right", "Expand (⌘O)", sel!(expandPeek:)),
            ("square.split.2x1", "Add To Split", sel!(peekAddToSplit:)),
        ];
        let mut close_parts = None;
        for (b, (symbol, help, action)) in buttons.iter().zip(specs) {
            let button = ui::row_button(mtm, "", Some(symbol), ebrowser_core::palette::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, &objc2_app_kit::NSFont::systemFontOfSize(13.0), self.as_any(), action);
            let frame = rect(b.x - col.x, b.y - col.y, b.width, b.height);
            // A dark pill under a white glyph.
            let pill = ui::fill_box(mtm, frame, Some(ebrowser_core::palette::Rgba { r: 0.08, g: 0.08, b: 0.08, a: 0.72 }), 10.0);
            column.addSubview(&pill);
            button.setFrame(frame);
            button.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
            button.setToolTip(Some(&objc2_foundation::NSString::from_str(help)));
            column.addSubview(&button);
            if close_parts.is_none() {
                close_parts = Some((pill.clone(), button.clone()));
            }
        }
        let (close_pill, close_button) = close_parts?;
        column.setAlphaValue(0.0);

        content.addSubview(&veil);
        content.addSubview(&card);
        content.addSubview(&column);
        // The command bar and toasts stay over it.
        if let Some(bar) = self.ivars().bar.borrow().as_ref() {
            content.addSubview_positioned_relativeTo(bar, NSWindowOrderingMode::Above, None);
        }
        window.makeFirstResponder(Some(&page));
        *self.ivars().peek.state.borrow_mut() =
            Some(PeekState {
                page: page.clone(),
                card,
                bar,
                column,
                veil,
                source_tab,
                source,
                card_rect,
                timer: None,
                closing: false,
                parked: false,
                close_pill,
                close_button,
                column_rest: col,
                hold: None,
            });
        self.refresh_peek_bar();
        self.animate_peek(false);
        Some(page)
    }

    /// Steps the opening or closing at 60 frames a second.
    fn animate_peek(&self, closing: bool) {
        let start = Instant::now();
        let block = RcBlock::new(move |_: NonNull<NSTimer>| {
            if let Some(app) = MainThreadMarker::new().and_then(app_delegate) {
                app.peek_frame(start.elapsed().as_secs_f64(), closing);
            }
        });
        let timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 60.0, true, &block) };
        match self.ivars().peek.state.borrow_mut().as_mut() {
            Some(s) => {
                if let Some(old) = s.timer.replace(timer) {
                    old.invalidate();
                }
            }
            // No Peek to step: the timer would run on its own forever.
            None => timer.invalidate(),
        }
        self.peek_frame(0.0, closing);
    }

    fn peek_frame(&self, t: f64, closing: bool) {
        let page_area = self.ivars().page_area.borrow().clone();
        let done = {
            let state = self.ivars().peek.state.borrow();
            let Some(s) = state.as_ref() else { return };
            let to_area = s.source.width > layout::CLICK_SOURCE;
            let (moment, veil, end) = if closing {
                let duration = if to_area { layout::CLOSE_TO_AREA_DURATION } else { layout::CLOSE_SCALE_DURATION };
                let m = layout::closing(s.card_rect, s.source, t, duration);
                let v = (t / layout::CLOSE_VEIL_DURATION).min(1.0);
                (m, 1.0 - v, layout::close_duration(duration).max(layout::CLOSE_VEIL_DURATION))
            } else {
                let m = layout::opening(s.source, s.card_rect, t);
                (m, (t / layout::OPEN_VEIL_DURATION).min(1.0), layout::open_duration().max(layout::OPEN_VEIL_DURATION))
            };
            s.card.setFrame(ns(moment.frame));
            s.column.setAlphaValue(moment.buttons_opacity);
            if closing && t >= layout::CLOSE_FADE_DELAY {
                s.card.setAlphaValue(1.0 - ((t - layout::CLOSE_FADE_DELAY) / layout::CLOSE_FADE_DURATION).min(1.0));
            }
            // The page behind fades to Arc's 28 % and draws back to 98.5 % (not when it fills the
            // window: Cra's PeekLayout.behind).
            if let Some(area) = page_area.as_ref() {
                area.setAlphaValue(1.0 - (1.0 - layout::PAGE_ALPHA) * veil);
                let fills = ebrowser_core::full_screen::page_fills_window(self.full_screen(), self.sidebar_visible());
                scale_page_area(area, if fills { 1.0 } else { 1.0 - (1.0 - layout::PAGE_SCALE) * veil });
            }
            t >= end
        };
        if done {
            if let Some(timer) = self.ivars().peek.state.borrow_mut().as_mut().and_then(|s| s.timer.take()) {
                timer.invalidate();
            }
            if closing {
                self.remove_peek();
            } else {
                // Its groups and address placed for the card it grew to.
                self.refresh_peek_bar();
            }
        }
    }

    fn remove_peek(&self) {
        let Some(s) = self.ivars().peek.state.borrow_mut().take() else { return };
        if let Some(t) = s.timer {
            t.invalidate();
        }
        self.retire_page(&s.page);
        s.card.removeFromSuperview();
        s.column.removeFromSuperview();
        s.veil.removeFromSuperview();
        if let Some(area) = self.ivars().page_area.borrow().as_ref() {
            area.setAlphaValue(1.0);
            scale_page_area(area, 1.0);
        }
        // The page of the tab shown takes the keys again.
        let selected = self.ivars().selected.get().and_then(|id| self.ivars().pages.borrow().get(&id).cloned());
        if let (Some(window), Some(page)) = (self.ivars().window.borrow().as_ref(), selected) {
            window.makeFirstResponder(Some(&page));
        }
    }

    /// Esc as the key monitor sees it: over a Peek whose page has the keys, the first press goes to
    /// the page (Esc's menu item stands aside for it); a second one, or one while the pill shows,
    /// is the menu's and closes the Peek.
    /// True when the press closed the Peek and goes no further: Esc again while Arc's pill holds it.
    pub(crate) fn peek_escape_pressed(&self, event: &NSEvent) -> bool {
        use ebrowser_core::peek::escape::{ANSWER_TIME, Presses};
        let mods = event.modifierFlags().0 as u64;
        if event.r#type() != objc2_app_kit::NSEventType::KeyDown || !Presses::is_escape(event.keyCode(), mods) || !self.peek_is_open() || self.bar_is_open() {
            self.ivars().peek.escape_event.set(None);
            return false;
        }
        // The page didn't use the press, and WebKit hands it back to the app: the page left it and
        // the Peek closes (Cra's handleUnhandledKeyEvent).
        if self.ivars().peek.escape_event.get() == Some(event.timestamp()) {
            self.ivars().peek.escape_event.set(None);
            let mut presses = self.ivars().peek.escape.get();
            presses.page_left();
            self.ivars().peek.escape.set(presses);
            self.try_close_peek(close_hold::Attempt::Escape { prefers_confirmation: false });
            return true;
        }
        self.ivars().peek.escape_event.set(None);
        let Some(page) = self.peek_page() else { return false };
        let in_page = event.window(self.mtm()).and_then(|w| w.firstResponder()).and_then(|r| r.downcast::<NSView>().ok()).is_some_and(|v| v.isDescendantOf(&page));
        if !in_page {
            return false;
        }
        let holding = self.ivars().peek.state.borrow().as_ref().is_some_and(|s| s.hold.is_some_and(|(_, t)| Instant::now() < t));
        let mut presses = self.ivars().peek.escape.get();
        let now = crate::keys::now();
        let closes = presses.before_page(now, holding, event.isARepeat());
        self.ivars().peek.escape.set(presses);
        if closes {
            // The pill is up (or a second press came before the page answered the first): close.
            self.try_close_peek(close_hold::Attempt::Escape { prefers_confirmation: false });
            return true;
        }
        if !presses.waiting() {
            return false;
        }
        self.ivars().peek.escape_event.set(Some(event.timestamp()));
        // A page that never answers counts as having left it.
        let block = RcBlock::new(|_: NonNull<NSTimer>| {
            if let Some(app) = MainThreadMarker::new().and_then(app_delegate) {
                let mut presses = app.ivars().peek.escape.get();
                if presses.page_left() {
                    app.ivars().peek.escape.set(presses);
                    app.try_close_peek(close_hold::Attempt::Escape { prefers_confirmation: false });
                }
            }
        });
        let _ = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(ANSWER_TIME + 0.05, false, &block) };
        false
    }

    /// Whether Esc's menu item stands aside for the press now dispatched: the Peek's page has it.
    pub(crate) fn escape_goes_to_peek_page(&self) -> bool {
        let Some(at) = self.ivars().peek.escape_event.get() else { return false };
        NSApplication::sharedApplication(self.mtm()).currentEvent().is_some_and(|e| e.timestamp() == at)
    }

    /// The page's answer to an Esc: kept, Arc's pill holds the Peek for a second; left, it closes.
    pub(crate) fn peek_escape_answered(&self, kept: bool) {
        let mut presses = self.ivars().peek.escape.get();
        if !presses.waiting() {
            return;
        }
        let holding = self.ivars().peek.state.borrow().as_ref().is_some_and(|s| s.hold.is_some_and(|(_, t)| Instant::now() < t));
        let hold = kept && presses.page_kept(holding);
        if !kept {
            presses.page_left();
        }
        self.ivars().peek.escape.set(presses);
        self.try_close_peek(close_hold::Attempt::Escape { prefers_confirmation: hold });
    }

    /// A close by its button, ⌘W, Esc, a click around it or a swipe, by Arc's rule (Cra's
    /// PeekCloseHold): during a call the first one turns Close into Arc's red "Confirm" pill for
    /// 10 s. False when it waits.
    pub(crate) fn try_close_peek(&self, attempt: close_hold::Attempt) -> bool {
        let (page, holding) = {
            let state = self.ivars().peek.state.borrow();
            let Some(s) = state.as_ref().filter(|s| !s.closing) else { return true };
            (s.page.clone(), s.hold.filter(|(_, until)| Instant::now() < *until).map(|(h, _)| h))
        };
        let capturing = unsafe {
            page.cameraCaptureState() != objc2_web_kit::WKMediaCaptureState::None
                || page.microphoneCaptureState() != objc2_web_kit::WKMediaCaptureState::None
        };
        let Some(next) = close_hold::after(attempt, holding, capturing) else {
            self.close_peek(true);
            return true;
        };
        if holding == Some(next) {
            return false;
        }
        self.show_close_hold(Some(next));
        let block = RcBlock::new(|_: NonNull<NSTimer>| {
            if let Some(app) = MainThreadMarker::new().and_then(app_delegate) {
                let over = app.ivars().peek.state.borrow().as_ref().is_some_and(|s| s.hold.is_some_and(|(_, t)| Instant::now() >= t));
                if over {
                    app.show_close_hold(None);
                }
            }
        });
        let _ = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(next.timeout() + 0.05, false, &block) };
        false
    }

    /// Close as Arc's red pill, the glyph where it was and "Confirm" after it; or round again.
    fn show_close_hold(&self, hold: Option<close_hold::Hold>) {
        let mut state = self.ivars().peek.state.borrow_mut();
        let Some(s) = state.as_mut() else { return };
        s.hold = hold.map(|h| (h, Instant::now() + std::time::Duration::from_secs_f64(h.timeout())));
        let mut f = s.close_pill.frame();
        f.size.width = if hold.is_some() { HOLD_WIDTH } else { layout::BUTTON_WIDTH };
        s.close_pill.setFrame(f);
        s.close_button.setFrame(f);
        let dark = ebrowser_core::palette::Rgba { r: 0.08, g: 0.08, b: 0.08, a: 0.72 };
        s.close_pill.setFillColor(&ui::ns_color(if hold.is_some() { HOLD_FILL } else { dark }));
        let (title, symbol, help) = match hold {
            Some(h) => ("Confirm", h.symbol(), h.help()),
            None => ("", "xmark", "Close (⌘W)"),
        };
        s.close_button.setTitle(&objc2_foundation::NSString::from_str(title));
        s.close_button.setImage(objc2_app_kit::NSImage::imageWithSystemSymbolName_accessibilityDescription(&objc2_foundation::NSString::from_str(symbol), None).as_deref());
        s.close_button.setImagePosition(if hold.is_some() { objc2_app_kit::NSCellImagePosition::ImageLeading } else { objc2_app_kit::NSCellImagePosition::ImageOnly });
        s.close_button.setToolTip(Some(&objc2_foundation::NSString::from_str(help)));
        // The column wide enough for the pill.
        let mut c = s.column.frame();
        c.size.width = c.size.width.max(f.origin.x + f.size.width);
        s.column.setFrame(c);
    }

    /// One scroll event over the page around the card (Cra's PeekSwipe).
    pub(crate) fn peek_swipe(&self, event: &NSEvent) {
        use ebrowser_core::peek::swipe;
        use objc2_app_kit::NSEventPhase;
        if event.momentumPhase() != NSEventPhase::None || !self.peek_is_open() {
            return;
        }
        let phase = event.phase();
        let mut sw = self.ivars().peek.swipe.get();
        if phase.contains(NSEventPhase::MayBegin) || phase.contains(NSEventPhase::Began) {
            if let Some(t) = self.ivars().peek.swipe_timer.borrow_mut().take() {
                t.invalidate();
            }
            sw.begin();
        }
        if (phase.contains(NSEventPhase::Changed) || phase.contains(NSEventPhase::Began))
            && sw.move_by(event.scrollingDeltaX(), event.scrollingDeltaY(), event.isDirectionInvertedFromDevice())
        {
            self.place_swiped_card(sw.progress());
        }
        let ended = phase.contains(NSEventPhase::Ended) || phase.contains(NSEventPhase::Cancelled);
        let progress = sw.progress();
        let outcome = if ended { sw.end(phase.contains(NSEventPhase::Cancelled)) } else { None };
        self.ivars().peek.swipe.set(sw);
        match outcome {
            Some(swipe::Outcome::Close) => {
                // It closes from where the swipe left it, unless a call holds it.
                let rest = {
                    let mut state = self.ivars().peek.state.borrow_mut();
                    let Some(s) = state.as_mut() else { return };
                    let rest = s.card_rect;
                    let c = s.card.frame();
                    s.card_rect = Rect::new(c.origin.x, c.origin.y, c.size.width, c.size.height);
                    rest
                };
                if !self.try_close_peek(close_hold::Attempt::Swipe) {
                    if let Some(s) = self.ivars().peek.state.borrow_mut().as_mut() {
                        s.card_rect = rest;
                    }
                    self.settle_peek_card(progress);
                }
            }
            Some(swipe::Outcome::Settle) => self.settle_peek_card(progress),
            None => {}
        }
    }

    /// The card and the buttons where the swipe has them at `progress`.
    fn place_swiped_card(&self, progress: f64) {
        use ebrowser_core::peek::swipe;
        let state = self.ivars().peek.state.borrow();
        let Some(s) = state.as_ref() else { return };
        s.card.setFrame(ns(swipe::card(s.card_rect, progress)));
        s.column.setFrame(ns(swipe::column(s.column_rest, s.card_rect, progress)));
    }

    /// The card back to its place in 0.19 s.
    fn settle_peek_card(&self, from: f64) {
        use ebrowser_core::peek::swipe;
        let start = Instant::now();
        let block = RcBlock::new(move |timer: NonNull<NSTimer>| {
            let Some(app) = MainThreadMarker::new().and_then(app_delegate) else { return };
            let t = start.elapsed().as_secs_f64();
            app.place_swiped_card(swipe::settling(from, t));
            if t >= swipe::SETTLE_DURATION {
                unsafe { timer.as_ref() }.invalidate();
                app.ivars().peek.swipe_timer.borrow_mut().take();
            }
        });
        let timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 60.0, true, &block) };
        if let Some(old) = self.ivars().peek.swipe_timer.borrow_mut().replace(timer) {
            old.invalidate();
        }
    }

    /// Closes the Peek: shrinking back into where it came from, or at once.
    pub(crate) fn close_peek(&self, animated: bool) {
        let open = {
            let mut state = self.ivars().peek.state.borrow_mut();
            match state.as_mut() {
                Some(s) if !s.closing => {
                    s.closing = true;
                    s.veil.removeFromSuperview();
                    unsafe { s.page.stopLoading() };
                    true
                }
                Some(_) => true,
                None => false,
            }
        };
        if !open {
            return;
        }
        if animated {
            self.animate_peek(true);
        } else {
            self.remove_peek();
        }
    }

    /// Takes the Peek's page out of its card, to become a tab.
    fn take_peek_page(&self) -> Option<(Retained<WKWebView>, Option<Id>)> {
        let s = self.ivars().peek.state.borrow_mut().take()?;
        if let Some(t) = s.timer {
            t.invalidate();
        }
        s.page.removeFromSuperview();
        s.card.removeFromSuperview();
        s.column.removeFromSuperview();
        s.veil.removeFromSuperview();
        if let Some(area) = self.ivars().page_area.borrow().as_ref() {
            area.setAlphaValue(1.0);
        }
        Some((s.page, s.source_tab))
    }

    /// Expand (⌘O): the page becomes a tab at the top of Today, as it is (Arc's default; "Expand
    /// in the tab it came from" is Cra's ⌘-click option).
    pub(crate) fn expand_peek(&self) -> Option<Id> {
        let (page, _) = self.take_peek_page()?;
        let id = self.adopt_page(page, None)?;
        self.select(id);
        Some(id)
    }

    /// Add To Split: the page and the tab it came from, side by side.
    pub(crate) fn peek_add_to_split(&self) {
        // The tab it came from may have closed since the Peek opened: then it opens as a tab.
        let source = self.ivars().peek.state.borrow().as_ref().and_then(|s| s.source_tab);
        let source = source.filter(|t| self.with_doc(|d| d.item(*t).is_some_and(|i| i.is_tab())));
        let Some(id) = self.expand_peek() else { return };
        if let Some(source) = source {
            self.select(source);
            self.join_split(id);
        }
    }

    /// A page from a Peek or a Little Window as a tab at the top of Today in `space` (the space
    /// shown when None), keeping its page as it is.
    pub(crate) fn adopt_page(&self, page: Retained<WKWebView>, space: Option<Id>) -> Option<Id> {
        // A page WebKit is about to load has no address yet: about:blank until it commits one.
        let url = unsafe { page.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).filter(|u| !u.is_empty()).unwrap_or_else(|| "about:blank".into());
        let title = unsafe { page.title() }.map(|s| s.to_string()).unwrap_or_default();
        let today = space.or(self.ivars().space.get()).and_then(|space| self.with_doc(|d| d.space(space).map(|s| s.today_container_id)));
        let id = today.and_then(|today| {
            self.with_doc(|d| {
                let id = d.add_tab(today, &url, true)?;
                if let Some(item) = d.item_mut(id) {
                    item.note_page_title(&title, false, false);
                }
                Some(id)
            })
        });
        let Some(id) = id else {
            // No tab for it: the page stops here rather than being kept by its observer.
            self.retire_page(&page);
            return None;
        };
        self.attach_page(&page);
        page.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        self.ivars().pages.borrow_mut().insert(id, page);
        self.save();
        Some(id)
    }

    /// Re-lays the Peek out after the window or sidebar changed.
    pub(crate) fn layout_peek(&self) {
        let Some((area, dismiss)) = self.peek_area() else { return };
        let mut state = self.ivars().peek.state.borrow_mut();
        let Some(s) = state.as_mut().filter(|s| !s.closing && s.timer.is_none()) else { return };
        s.card_rect = layout::card(area);
        s.card.setFrame(ns(s.card_rect));
        s.veil.setFrame(ns(dismiss));
        let b = layout::buttons(s.card_rect);
        if let (Some(first), Some(last)) = (b.first(), b.last()) {
            s.column.setFrame(rect(first.x, last.y, first.width, first.max_y() - last.y));
        }
        drop(state);
        self.refresh_peek_bar();
        self.place_find_bars();
    }

    /// The Peek's bar and page, while it is open and not on its way out.
    pub(crate) fn peek_bar(&self) -> Option<(Retained<crate::ui::FlippedView>, Retained<WKWebView>)> {
        let state = self.ivars().peek.state.try_borrow().ok()?;
        let s = state.as_ref().filter(|s| !s.closing)?;
        Some((s.bar.clone(), s.page.clone()))
    }
}

impl AppDelegate {
    /// The tab a page shows, if it is a tab's.
    pub(crate) fn tab_of_page(&self, page: &WKWebView) -> Option<Id> {
        self.ivars().pages.borrow().iter().find(|(_, p)| &***p == page).map(|(id, _)| *id)
    }

    /// A link clicked in a tab that opens elsewhere: a ⌥⌘-click in a Little Window (with the
    /// setting on), a pinned tab's link to another host or a Shift-click in a Peek. True when it
    /// was taken, and the tab stays where it is.
    pub(crate) fn link_goes_elsewhere(&self, web_view: &WKWebView, action: &objc2_web_kit::WKNavigationAction) -> bool {
        if unsafe { action.navigationType() } != objc2_web_kit::WKNavigationType::LinkActivated {
            return false;
        }
        // Links in frames, and those asking for a new window, are left to WebKit and the UI delegate.
        if !unsafe { action.targetFrame() }.is_some_and(|f| unsafe { f.isMainFrame() }) {
            return false;
        }
        let Some(tab) = self.tab_of_page(web_view) else { return false };
        let Some(url) = unsafe { action.request().URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()) else { return false };
        let page = unsafe { web_view.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
        let flags = unsafe { action.modifierFlags() };
        use objc2_app_kit::NSEventModifierFlags as M;
        let (shift, control, option, command) = (flags.contains(M::Shift), flags.contains(M::Control), flags.contains(M::Option), flags.contains(M::Command));
        let settings = self.ivars().settings.borrow().clone();
        if ebrowser_core::peek::little_window_opens(&url, shift, control, option, command, 0.0, settings.little_window_on_option_command_click) {
            self.open_little_window(Some(&url), None);
            return true;
        }
        // ⌥-click (or ⌘⌥) opens the link in Split View beside the page, as in Arc (Cra's LinkSplitClick).
        if ebrowser_core::split_layouts::link_opens_split(&url, shift, control, option, command) {
            self.open_link_in_pane(tab, &url);
            return true;
        }
        // A middle click in a pane of a split adds a pane, with Links ▸ "Middle-click a link in a
        // split to add a pane" on (Cra's own).
        let panes = self.with_doc(|d| d.pane_tabs(tab).len());
        if unsafe { action.buttonNumber() } == 2
            && ebrowser_core::split_layouts::middle_click_adds_pane(&url, settings.split_middle_click_adds_pane, panes, self.pane_limit(), shift || control || option || command)
        {
            self.open_link_in_pane(tab, &url);
            return true;
        }
        if command || option || control {
            return false;
        }
        let pinned = self.with_doc(|d| d.is_pinned(tab));
        if ebrowser_core::peek::trigger::opens(&url, &page, shift, false, pinned, &settings) {
            self.open_peek(&url, Some(tab), None);
            return true;
        }
        false
    }

    /// A page's pop-up or target=_blank link: a Peek from a pinned tab, a Little Window on a
    /// ⌥⌘-click, else a new tab. WebKit makes each page with the configuration it gives and loads
    /// it itself, so the opener keeps its handle (sign-in pop-ups answer through it) and WebKit's
    /// own rules on what a page may open apply; ebrowser never loads the address for it.
    pub(crate) fn new_window_page(&self, web_view: &WKWebView, configuration: &WKWebViewConfiguration, action: &objc2_web_kit::WKNavigationAction) -> Option<Retained<WKWebView>> {
        let url = unsafe { action.request().URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
        let page = unsafe { web_view.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
        let flags = unsafe { action.modifierFlags() };
        use objc2_app_kit::NSEventModifierFlags as M;
        let (shift, control, option, command) = (flags.contains(M::Shift), flags.contains(M::Control), flags.contains(M::Option), flags.contains(M::Command));
        let settings = self.ivars().settings.borrow().clone();
        let clicked = unsafe { action.navigationType() } == objc2_web_kit::WKNavigationType::LinkActivated;
        if clicked && ebrowser_core::peek::little_window_opens(&url, shift, control, option, command, 0.0, settings.little_window_on_option_command_click) {
            return self.open_little_window(Some(&url), Some(configuration));
        }
        if let Some(tab) = self.tab_of_page(web_view) {
            let pinned = self.with_doc(|d| d.is_pinned(tab));
            // ⌘ opens it behind: no Peek then.
            if ebrowser_core::peek::trigger::pop_up_peeks(&url, &page, command, false, pinned, &settings) {
                return self.open_peek(&url, Some(tab), Some(configuration));
            }
        } else if self.any_peek_page().is_some_and(|p| &*p == web_view) {
            // A new-tab link in the Peek leaves it for a tab; a Shift-click stays out.
            if !ebrowser_core::peek::trigger::leaves_peek(&url, shift, true) {
                return None;
            }
            self.close_peek(false);
        }
        // ⌘-clicked, the link opens behind the page, as Chromium does in Arc and Cra; ⇧⌘ in front.
        let behind = clicked && command && !shift;
        let source = self.tab_of_page(web_view);
        // Air Traffic Control (Cra #868): a link to an address a route sends to another space
        // opens there, at the top of its Today, and the window follows it unless it opens behind.
        let current = source.and_then(|s| self.with_doc(|d| d.space_of_item(s))).or(self.ivars().space.get());
        let routed = settings.space_for_link_url(&url, current, |id| self.with_doc(|d| d.space(id).is_some()));
        self.open_popup_tab(configuration, source, behind, routed)
    }

    /// A tab for a page WebKit opens, at the top of the focused space's Today: shown, or left
    /// behind unread. It remembers the tab whose link opened it (Arc's referrerID), so a close
    /// hands over between the two (Cra's CloseSuccessor).
    fn open_popup_tab(&self, configuration: &WKWebViewConfiguration, source: Option<Id>, behind: bool, routed: Option<Id>) -> Option<Retained<WKWebView>> {
        let mtm = self.mtm();
        let page = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), NSRect::ZERO, configuration) };
        unsafe { page.setAllowsBackForwardNavigationGestures(true) };
        let space = routed.or_else(|| source.and_then(|s| self.with_doc(|d| d.space_of_item(s))));
        // Cra's LinkTabPlacement: in front of the page right below its source, behind it only
        // with "Open background tabs below the current tab" on, else in the source's Tidy Tabs group.
        let (below_current, at_top) = {
            let s = self.ivars().settings.borrow();
            (s.background_tabs_below_current, s.new_tabs_at_top)
        };
        let slot = source.filter(|_| routed.is_none()).and_then(|src| {
            self.with_doc(|d| {
                let today = space.and_then(|sp| d.spaces.iter().find(|x| x.id == sp)).map(|x| x.today_container_id);
                let slots = ebrowser_core::link_tab_placement::popup_slots(behind, below_current);
                ebrowser_core::link_tab_placement::first_slot(d, src, &slots, today, at_top)
            })
        });
        let id = self.adopt_page(page.clone(), space)?;
        self.with_doc(|d| {
            if let Some(slot) = slot {
                let old = d.item(id).and_then(|i| i.parent_id);
                if let Some(old) = old.and_then(|o| d.item_mut(o)) {
                    old.children.retain(|c| *c != id);
                }
                if let Some(parent) = d.item_mut(slot.parent) {
                    let at = slot.index.min(parent.children.len());
                    parent.children.insert(at, id);
                    if let Some(item) = d.item_mut(id) {
                        item.parent_id = Some(slot.parent);
                    }
                }
            }
            if let Some(item) = d.item_mut(id) {
                item.is_unread = behind;
                if let Some(tab) = item.tab_mut() {
                    tab.referrer_id = source;
                }
            }
        });
        self.save();
        if behind {
            self.reload_sidebar();
        } else {
            if let Some(space) = routed
                && self.ivars().space.get() != Some(space)
            {
                self.focus_space(space);
            }
            self.select(id);
        }
        Some(page)
    }

    /// A page closed itself (`window.close()`, as a sign-in pop-up does when it is done).
    pub(crate) fn page_closed_itself(&self, web_view: &WKWebView) {
        if self.any_peek_page().is_some_and(|p| &*p == web_view) {
            self.close_peek(true);
        } else if let Some(i) = self.is_little_page(web_view) {
            let window = self.ivars().little.windows.borrow().get(i).map(|l| l.window.clone());
            if let Some(w) = window {
                w.performClose(None);
            }
        } else if let Some(tab) = self.tab_of_page(web_view) {
            self.close(tab);
        }
    }

    /// The page the keys go to: a Little Window's when one has them, the Peek's, else the tab's.
    pub(crate) fn active_page(&self) -> Option<Retained<WKWebView>> {
        if let Some(i) = self.key_little() {
            return self.little_page(i);
        }
        if self.peek_is_open() {
            return self.peek_page();
        }
        self.selected_page()
    }
}

/// The page area drawn at `scale` about its centre, without an animation of its own.
fn scale_page_area(area: &NSView, scale: f64) {
    use objc2_quartz_core::{CATransaction, CATransform3D};
    area.setWantsLayer(true);
    let Some(layer) = area.layer() else { return };
    let b = area.bounds().size;
    let (cx, cy) = (b.width / 2.0, b.height / 2.0);
    let t = if (scale - 1.0).abs() < 1e-6 {
        CATransform3D::new_scale(1.0, 1.0, 1.0)
    } else {
        CATransform3D::new_translation(cx, cy, 0.0).scale(scale, scale, 1.0).translate(-cx, -cy, 0.0)
    };
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    layer.setTransform(t);
    CATransaction::commit();
}

