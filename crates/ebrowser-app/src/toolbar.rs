//! Arc's toolbar above the page (View ▸ Show Toolbar, ⇧⌘D): one bar per pane, ← → ↻ on the left,
//! the site in the middle, Split View or close on the right (ebrowser-core::toolbar decides which).
//! A Peek's card has the same bar always (Arc's Peek card bar), and a Little Window's strip takes its
//! page's colour too. Each bar takes its page's colour, read off the page's top-right corner.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use block2::RcBlock;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, Message, sel};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSApplication, NSEvent, NSView, NSWindow,
    NSAccessibility, NSAutoresizingMaskOptions, NSBitmapImageRep, NSButton, NSColor, NSColorSpace, NSImage, NSFont, NSFontWeightMedium, NSImageSymbolConfiguration, NSLineBreakMode,
    NSTextAlignment,
};
use objc2_foundation::{NSString, NSTimer};
use objc2_quartz_core::CACornerMask;
use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};

use ebrowser_core::Id;
use ebrowser_core::palette::Rgba;
use ebrowser_core::peek::Rect;
use ebrowser_core::toolbar::{self, Composition, Item, Kind, Pane, auto_hide};

use crate::AppDelegate;
use crate::ui::{self, FlippedView, rect};

objc2::define_class!(
    /// A pane's bar. It lies in the hidden title bar's band, so macOS would move the window on a
    /// press there; it moves the window itself instead, or in a split carries its pane (the press
    /// is taken by the split's monitor first), and a double click on it zooms the window as macOS
    /// is set to (Cra's PaneToolbarView).
    #[unsafe(super(FlippedView, NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "EBPaneBar"]
    pub struct PaneBar;

    impl PaneBar {
        #[unsafe(method(mouseDownCanMoveWindow))]
        fn mouse_down_can_move_window(&self) -> bool {
            false
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let Some(window) = self.window() else { return };
            if event.clickCount() == 2 {
                title_double_click(&window);
            } else {
                window.performWindowDragWithEvent(event);
            }
        }
    }
);

impl PaneBar {
    pub fn new(mtm: MainThreadMarker, frame: objc2_foundation::NSRect) -> Retained<Self> {
        unsafe { objc2::msg_send![<Self as objc2::MainThreadOnly>::alloc(mtm), initWithFrame: frame] }
    }
}

/// A double click on the window's top: zoom, minimize or nothing, as System Settings ▸ Desktop &
/// Dock ▸ "Double-click a window's title bar to" says (AppleActionOnDoubleClick).
pub(crate) fn title_double_click(window: &NSWindow) {
    let defaults = objc2_foundation::NSUserDefaults::standardUserDefaults();
    let action = defaults.stringForKey(&NSString::from_str("AppleActionOnDoubleClick")).map(|s| s.to_string());
    match action.as_deref() {
        Some("Minimize") => window.miniaturize(None),
        Some("None") => {}
        _ => window.zoom(None),
    }
}

#[derive(Default)]
pub struct ToolbarIvars {
    /// The shown panes' bars.
    bars: RefCell<HashMap<Id, Retained<PaneBar>>>,
    /// Each page's bar colour, read off it once it loaded, by the page's address in memory: tabs',
    /// the Peek's and Little Windows' alike.
    colours: RefCell<HashMap<usize, Retained<NSColor>>>,
}

/// What a press on the Peek's bar names instead of a tab.
const PEEK_MARK: &str = "peek";

fn page_key(page: &WKWebView) -> usize {
    page as *const WKWebView as usize
}

/// The button tags: what a press does.
const TOGGLE: isize = 0;
const BACK: isize = 1;
const FORWARD: isize = 2;
const RELOAD: isize = 3;
const STOP: isize = 4;
const ADD_SPLIT: isize = 5;
const CLOSE_PANE: isize = 6;
const ADDRESS: isize = 7;
const COPY: isize = 8;
const SPLIT_OPTIONS: isize = 9;

/// The bar's top corners, in a flipped view's layer.
fn top_corners() -> CACornerMask {
    CACornerMask::LayerMinXMinYCorner | CACornerMask::LayerMaxXMinYCorner
}

fn bottom_corners() -> CACornerMask {
    CACornerMask::LayerMinXMaxYCorner | CACornerMask::LayerMaxXMaxYCorner
}

fn all_corners() -> CACornerMask {
    top_corners() | bottom_corners()
}

/// The colour at a snapshot's middle. WebKit's snapshot holds the page's sRGB values but is tagged
/// Generic RGB: read as tagged, the bar drew a shade lighter than the page (#0f6b6b came out #428c8f).
/// So its components are taken as the sRGB they are.
fn snapshot_colour(image: &NSImage) -> Option<Retained<NSColor>> {
    let cg = unsafe { image.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None) }?;
    let rep = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), &cg);
    let (w, h) = (rep.pixelsWide(), rep.pixelsHigh());
    if w < 1 || h < 1 {
        return None;
    }
    let c = rep.colorAtX_y(w / 2, h / 2)?;
    if c.numberOfComponents() < 3 {
        return None;
    }
    Some(NSColor::colorWithSRGBRed_green_blue_alpha(c.redComponent(), c.greenComponent(), c.blueComponent(), 1.0))
}

/// sRGB components, for the ink's lightness.
fn components(colour: &NSColor) -> (f64, f64, f64) {
    colour
        .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
        .map(|c| (c.redComponent(), c.greenComponent(), c.blueComponent()))
        .unwrap_or((1.0, 1.0, 1.0))
}

impl AppDelegate {
    /// Arc's bar colour: the page's top-right corner, read once the load ends (Cra's ToolbarSample, a
    /// 2 × 12 pt patch). Arc ignores theme-color, and doesn't read again on scroll.
    pub(crate) fn sample_toolbar_colour(&self, page: &WKWebView) {
        let key = page_key(page);
        let width = page.frame().size.width;
        if width < toolbar::SAMPLE_WIDTH {
            return;
        }
        let config = unsafe { WKSnapshotConfiguration::new(self.mtm()) };
        unsafe {
            config.setRect(rect(width - toolbar::SAMPLE_WIDTH, 0.0, toolbar::SAMPLE_WIDTH, toolbar::SAMPLE_HEIGHT));
            config.setAfterScreenUpdates(true);
        }
        let this = self.retain();
        let block = RcBlock::new(move |image: *mut NSImage, _error: *mut objc2_foundation::NSError| {
            let Some(image) = (unsafe { image.as_ref() }) else { return };
            let Some(colour) = snapshot_colour(image) else { return };
            this.ivars().toolbar.colours.borrow_mut().insert(key, colour);
            this.refresh_toolbars();
        });
        unsafe { page.takeSnapshotWithConfiguration_completionHandler(Some(&config), &block) };
    }

    pub(crate) fn toolbar_shown(&self) -> bool {
        self.ivars().settings.borrow().show_toolbar
    }

    /// ⇧⌘D.
    pub(crate) fn toggle_toolbar(&self) {
        {
            let mut settings = self.ivars().settings.borrow_mut();
            settings.show_toolbar = !settings.show_toolbar;
        }
        self.save_settings();
        self.layout_sidebar_header();
        self.refresh_toolbars();
        self.round_panes();
        self.layout_panes();
    }

    /// A page's bar colour: white until it has been read, as Arc's bar is.
    pub(crate) fn page_bar_colour(&self, page: &WKWebView) -> Option<Retained<NSColor>> {
        self.ivars().toolbar.colours.borrow().get(&page_key(page)).cloned()
    }

    /// Every bar: the panes', the Peek's and the Little Windows' strips.
    /// The address a bar shows: the site, or the whole address with "Show full URL" on.
    fn bar_address(&self, url: Option<&str>) -> String {
        if self.ivars().settings.borrow().toolbar_shows_full_url {
            toolbar::full_address_text(url)
        } else {
            toolbar::address_text(url)
        }
    }

    pub(crate) fn refresh_toolbars(&self) {
        {
            // Closed pages' colours go with them.
            let watched: Vec<usize> = self.ivars().watched_pages.borrow().iter().map(|p| page_key(p)).collect();
            self.ivars().toolbar.colours.borrow_mut().retain(|k, _| watched.contains(k));
        }
        self.refresh_pane_bars();
        self.refresh_peek_bar();
        self.refresh_little_strips();
        self.update_auto_hide_watch();
    }

    /// Makes, fills and colours the shown panes' bars; takes away the rest.
    fn refresh_pane_bars(&self) {
        let Some(area) = self.ivars().page_area.borrow().clone() else { return };
        let shown = if self.toolbar_shown() { self.ivars().split.shown.borrow().clone() } else { Vec::new() };
        let mut bars = self.ivars().toolbar.bars.borrow_mut();
        bars.retain(|id, bar| {
            let keep = shown.contains(id) && unsafe { bar.superview() }.is_some_and(|s| *s == *area);
            if !keep {
                bar.removeFromSuperview();
            }
            keep
        });
        let mtm = self.mtm();
        let selected = self.ivars().selected.get();
        let in_split = shown.len() > 1;
        let sidebar_visible = self.sidebar_visible();
        for id in &shown {
            let Some(page) = self.ivars().pages.borrow().get(id).cloned() else { continue };
            let bar = bars
                .entry(*id)
                .or_insert_with(|| {
                    let bar = PaneBar::new(mtm, rect(0.0, 0.0, 100.0, toolbar::HEIGHT));
                    bar.setWantsLayer(true);
                    area.addSubview(&bar);
                    bar
                })
                .clone();
            let url = unsafe { page.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string());
            let blank = url.as_deref().is_none_or(|u| u.is_empty() || u == "about:blank");
            let pane = Pane {
                kind: if blank && in_split { Kind::EmptyPane } else { Kind::Normal },
                in_split,
                sidebar_visible,
                focused: Some(*id) == selected,
                can_go_back: unsafe { page.canGoBack() },
                can_go_forward: unsafe { page.canGoForward() },
                loading: unsafe { page.isLoading() },
            };
            let colour = self.page_bar_colour(&page).unwrap_or_else(NSColor::whiteColor);
            self.fill_bar(&bar, &id.to_string(), &Composition::new(pane), &self.bar_address(url.as_deref()), colour, false);
        }
    }

    /// Fills a bar for the page `mark` names (a tab's id, or the Peek). `copy`: Arc's copy-link glyph
    /// before the address, as the Peek card has it.
    pub(crate) fn fill_bar(&self, bar: &FlippedView, mark: &str, c: &Composition, address: &str, colour: Retained<NSColor>, copy: bool) {
        let mtm = self.mtm();
        for sub in bar.subviews().iter() {
            sub.removeFromSuperview();
        }
        if let Some(layer) = bar.layer() {
            layer.setBackgroundColor(Some(&colour.CGColor()));
        }
        let (r, g, b) = components(&colour);
        let light = toolbar::is_light(r, g, b);
        let ink = if light { Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.78 } } else { Rgba { r: 1.0, g: 1.0, b: 1.0, a: 0.88 } };
        let dim = Rgba { a: 0.3, ..ink };
        let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(15.5, unsafe { NSFontWeightMedium });
        let width = bar.frame().size.width;
        let mark = mark.to_string();
        let button = |item: &Item, x: f64, size: f64| -> Option<Retained<NSButton>> {
            let (symbol, tag, enabled, label) = match *item {
                Item::ToggleSidebar => ("sidebar.left", TOGGLE, true, "Show Sidebar"),
                Item::Back { enabled } => ("arrow.left", BACK, enabled, "Go Back"),
                Item::Forward { enabled } => ("arrow.right", FORWARD, enabled, "Go Forward"),
                Item::Reload { loading: true, enabled } => ("xmark", STOP, enabled, "Stop"),
                Item::Reload { loading: false, enabled } => ("arrow.clockwise", RELOAD, enabled, "Reload"),
                Item::AddSplit => ("square.split.2x1", ADD_SPLIT, true, "Add Split View"),
                Item::SplitOptions => ("rectangle.split.2x1", SPLIT_OPTIONS, true, "Split View Options"),
                Item::ClosePane => ("xmark", CLOSE_PANE, true, "Close this Split Pane"),
                Item::CopyLink => ("link", COPY, true, "Copy Link"),
            };
            let image = ui::symbol(symbol).and_then(|i| i.imageWithSymbolConfiguration(&config))?;
            let b = unsafe { NSButton::buttonWithImage_target_action(&image, Some(self.as_any()), Some(sel!(toolbarButton:)), mtm) };
            b.setBordered(false);
            b.setTag(tag);
            b.setEnabled(enabled);
            b.setContentTintColor(Some(&ui::ns_color(if enabled { ink } else { dim })));
            b.setToolTip(Some(&NSString::from_str(label)));
            b.setAccessibilityLabel(Some(&NSString::from_str(label)));
            ui::mark_control(&b, &mark);
            b.setFrame(rect(x, (toolbar::HEIGHT - size) / 2.0, size, size));
            bar.addSubview(&b);
            Some(b)
        };
        for (i, item) in c.left.iter().enumerate() {
            let x = toolbar::LEFT_START + i as f64 * toolbar::LEFT_PITCH + (toolbar::LEFT_PITCH - toolbar::BUTTON) / 2.0;
            button(item, x, toolbar::BUTTON);
        }
        let right_start = c.right_start(width);
        for (i, item) in c.right.iter().enumerate() {
            let x = right_start + i as f64 * (toolbar::RIGHT_BOX + toolbar::RIGHT_GAP);
            button(item, x + (toolbar::RIGHT_BOX - toolbar::BUTTON) / 2.0, toolbar::BUTTON);
        }
        // The site in the middle: a click edits the address (⌘L).
        let font = NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightMedium });
        let placeholder = address == toolbar::PLACEHOLDER;
        let field = ui::row_button(mtm, address, None, if placeholder { dim } else { ink }, &font, self.as_any(), sel!(toolbarButton:));
        // As wide as its text, at most the room between the groups.
        let room = (right_start - c.left_end() - 2.0 * toolbar::ADDRESS_GAP).max(40.0);
        let text_width = (field.fittingSize().width + 16.0).min(room);
        let x = toolbar::address_x(text_width, width, c.left_end(), right_start, toolbar::ADDRESS_GAP);
        field.setAlignment(NSTextAlignment::Center);
        field.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        field.setTag(ADDRESS);
        field.setAccessibilityLabel(Some(&NSString::from_str("Address")));
        ui::mark_control(&field, &mark);
        field.setFrame(rect(x, (toolbar::HEIGHT - 22.0) / 2.0, text_width, 22.0));
        // Kept centred while the bar grows (a Peek's card opening).
        let centred = NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMaxXMargin;
        field.setAutoresizingMask(centred);
        bar.addSubview(&field);
        if copy
            && !placeholder
            && let Some(b) = button(&Item::CopyLink, x - toolbar::BUTTON + 4.0, toolbar::BUTTON)
        {
            b.setAutoresizingMask(centred);
        }
    }

    /// Lays a pane out under its bar: `card` is the pane's whole place. Returns the page's frame.
    /// The pane whose bar `view` is, or lies in off its buttons and fields.
    pub(crate) fn pane_of_bar(&self, view: &objc2_app_kit::NSView) -> Option<Id> {
        let bars = self.ivars().toolbar.bars.borrow();
        let (id, bar) = bars.iter().find(|(_, b)| view.isDescendantOf(b))?;
        let on_bar = std::ptr::eq(view, &****bar as &objc2_app_kit::NSView);
        // The address carries the pane too (Cra's ToolbarURLButton); a press that never moved is its click.
        let address = view.downcast_ref::<NSButton>().is_some_and(|b| b.tag() == ADDRESS);
        let control = view.downcast_ref::<NSButton>().is_some() || view.downcast_ref::<objc2_app_kit::NSTextField>().is_some_and(|f| f.isEditable());
        (on_bar || address || !control).then_some(*id)
    }

    pub(crate) fn place_toolbar(&self, id: Id, card: objc2_foundation::NSRect, radius: f64) -> objc2_foundation::NSRect {
        let bars = self.ivars().toolbar.bars.borrow();
        let page = self.ivars().pages.borrow().get(&id).cloned();
        let Some(bar) = bars.get(&id) else {
            if let Some(layer) = page.as_ref().and_then(|p| p.layer()) {
                layer.setMaskedCorners(all_corners());
            }
            return card;
        };
        let resized = bar.frame().size.width != card.size.width;
        bar.setFrame(rect(card.origin.x, card.origin.y, card.size.width, toolbar::HEIGHT));
        if let Some(layer) = bar.layer() {
            layer.setCornerRadius(radius);
            layer.setMaskedCorners(top_corners());
        }
        let floats = self.pane_bar_floats();
        if let Some(layer) = page.as_ref().and_then(|p| p.layer()) {
            layer.setMaskedCorners(if floats { all_corners() } else { bottom_corners() });
        }
        // Over the page's top edge and out of sight until the pointer brings it, or above the page.
        let out = !floats || self.pane_bar_out();
        if bar.isHidden() == out || (out && bar.alphaValue() < 1.0 && !floats) {
            fade_bar(bar, out, false);
        }
        if let Some(area) = self.ivars().page_area.borrow().as_ref() {
            // Over the page it lies on.
            area.addSubview_positioned_relativeTo(bar, objc2_app_kit::NSWindowOrderingMode::Above, None);
        }
        if resized {
            // Its groups and address are placed for its width.
            drop(bars);
            self.refresh_toolbars();
        }
        if floats {
            return card;
        }
        rect(card.origin.x, card.origin.y + toolbar::HEIGHT, card.size.width, (card.size.height - toolbar::HEIGHT).max(0.0))
    }

    /// A press on a bar: its pane takes the focus first, as a click in the page would.
    pub(crate) fn toolbar_pressed(&self, sender: &AnyObject) {
        let Some(button) = sender.downcast_ref::<NSButton>() else { return };
        let tag = button.tag();
        if ui::mark_of(sender).as_deref() == Some(PEEK_MARK) {
            self.peek_bar_pressed(tag);
            return;
        }
        let Some(id) = ui::marked_id(sender) else { return };
        if tag == TOGGLE {
            self.toggle_sidebar();
            return;
        }
        if self.ivars().selected.get() != Some(id) && self.ivars().split.shown.borrow().contains(&id) {
            self.select(id);
        }
        let page = self.ivars().pages.borrow().get(&id).cloned();
        if !page.as_deref().is_some_and(|p| navigate(p, tag)) {
            match tag {
                ADD_SPLIT => self.add_split_view(),
                CLOSE_PANE => self.close_split_pane(),
                SPLIT_OPTIONS => {
                    // Under the button, as Cra's showSplitMenu: the pane has the focus, so Copy Link
                    // and Flip act on it.
                    if let Some(menu) = self.pane_bar_menu(id) {
                        let at = objc2_foundation::NSPoint::new(0.0, button.bounds().size.height + 4.0);
                        menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(button));
                    }
                }
                ADDRESS => self.open_command_bar(crate::command_bar::BarMode::CurrentTab),
                _ => {}
            }
        }
    }

    // MARK: Peek

    /// The Peek card's bar: ← → ↻ from its edge and the address centred with its copy-link glyph, in
    /// the page's colour (Arc 1.171's Peek card). Always shown, toolbar or not.
    pub(crate) fn refresh_peek_bar(&self) {
        let Some((bar, page)) = self.peek_bar() else { return };
        let url = unsafe { page.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string());
        let c = Composition {
            left: vec![
                Item::Back { enabled: unsafe { page.canGoBack() } },
                Item::Forward { enabled: unsafe { page.canGoForward() } },
                Item::Reload { loading: unsafe { page.isLoading() }, enabled: true },
            ],
            right: Vec::new(),
        };
        let colour = self.page_bar_colour(&page).unwrap_or_else(NSColor::whiteColor);
        self.fill_bar(&bar, PEEK_MARK, &c, &self.bar_address(url.as_deref()), colour, true);
        if let Some(card) = unsafe { bar.superview() } {
            let b = card.bounds();
            let floats = self.peek_bar_floats();
            let top = if floats { 0.0 } else { toolbar::HEIGHT };
            page.setFrame(rect(0.0, 0.0, b.size.width, (b.size.height - top).max(0.0)));
            bar.setFrame(rect(0.0, (b.size.height - toolbar::HEIGHT).max(0.0), b.size.width, toolbar::HEIGHT));
            let out = !floats || self.peek_bar_out();
            if bar.isHidden() == out {
                fade_bar(&bar, out, false);
            }
        }
    }

    fn peek_bar_pressed(&self, tag: isize) {
        let Some(page) = self.peek_page() else { return };
        if navigate(&page, tag) {
            return;
        }
        match tag {
            ADDRESS => self.open_command_bar(crate::command_bar::BarMode::Peek),
            COPY => {
                if let Some(url) = unsafe { page.URL() }.and_then(|u| u.absoluteString()) {
                    ui::copy_text(&url.to_string());
                    self.show_toast("Copied Link", None);
                }
            }
            _ => {}
        }
    }

    // MARK: Little Windows

    /// Each Little Window's strip in its page's colour, with ink that reads on it; the window's own
    /// colours until the page has been read.
    fn refresh_little_strips(&self) {
        let count = self.ivars().little.windows.borrow().len();
        for i in 0..count {
            self.colour_little_strip(i);
        }
    }
}

/// ← → ↻ and ✕ on a page; false for any other button.
fn navigate(page: &WKWebView, tag: isize) -> bool {
    unsafe {
        match tag {
            BACK => drop(page.goBack()),
            FORWARD => drop(page.goForward()),
            RELOAD => drop(page.reload()),
            STOP => page.stopLoading(),
            _ => return false,
        }
    }
    true
}

/// The floating bars' watch: which are out, and the clock their samples are timed by.
pub struct AutoHideIvars {
    pane: RefCell<auto_hide::Tracker>,
    peek: RefCell<auto_hide::Tracker>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    clock: std::time::Instant,
}

impl Default for AutoHideIvars {
    fn default() -> Self {
        AutoHideIvars {
            pane: RefCell::default(),
            peek: RefCell::default(),
            timer: RefCell::default(),
            clock: std::time::Instant::now(),
        }
    }
}

/// A view's frame in its window's coordinates (y up).
pub(crate) fn in_window(view: &NSView) -> Rect {
    let f = view.convertRect_toView(view.bounds(), None);
    Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height)
}

/// Shows or hides a floating bar, fading as Cra's slides: hidden at the end, so it takes no clicks.
pub(crate) fn fade_bar(bar: &FlippedView, out: bool, animated: bool) {
    if out {
        bar.setHidden(false);
    }
    if !animated {
        bar.setAlphaValue(if out { 1.0 } else { 0.0 });
        bar.setHidden(!out);
        return;
    }
    let target = bar.retain();
    let duration = if out { auto_hide::REVEAL_DURATION } else { auto_hide::HIDE_DURATION };
    let animate = target.clone();
    let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
        unsafe { ctx.as_ref() }.setDuration(duration);
        animate.animator().setAlphaValue(if out { 1.0 } else { 0.0 });
    });
    let done = RcBlock::new(move || {
        // Unless it came out again meanwhile.
        if !out && target.alphaValue() < 0.5 {
            target.setHidden(true);
        }
    });
    NSAnimationContext::runAnimationGroup_completionHandler(&block, Some(&done));
}

impl AppDelegate {
    /// The pane's bar floats over a page shown alone (Settings ▸ Toolbar).
    pub(crate) fn pane_bar_floats(&self) -> bool {
        let s = self.ivars().settings.borrow();
        auto_hide::floats(s.auto_hide_toolbar, s.show_toolbar, self.ivars().split.shown.borrow().len(), false)
    }

    pub(crate) fn peek_bar_floats(&self) -> bool {
        auto_hide::peek_floats(self.ivars().settings.borrow().auto_hide_peek_toolbar, false)
    }

    /// Whether a floating pane bar is out now.
    pub(crate) fn pane_bar_out(&self) -> bool {
        self.ivars().auto_hide.pane.borrow().shown
    }

    pub(crate) fn peek_bar_out(&self) -> bool {
        self.ivars().auto_hide.peek.borrow().shown
    }

    /// The pointer is watched at 60 Hz only while a bar floats in the window in front of the app in
    /// front: no ticks in the background.
    pub(crate) fn update_auto_hide_watch(&self) {
        let active = NSApplication::sharedApplication(self.mtm()).isActive();
        let shown = self.ivars().window.borrow().as_ref().is_some_and(|w| w.isVisible() && !w.isMiniaturized());
        let floating = self.pane_bar_floats() || (self.peek_is_open() && self.peek_bar_floats());
        let little = self.little_strips_float() && self.ivars().little.windows.borrow().iter().any(|l| l.page.is_some());
        let on = active && ((shown && floating) || little);
        if !floating {
            self.ivars().auto_hide.pane.borrow_mut().reset();
            self.ivars().auto_hide.peek.borrow_mut().reset();
        }
        let running = self.ivars().auto_hide.timer.borrow().is_some();
        if on == running {
            return;
        }
        if let Some(t) = self.ivars().auto_hide.timer.borrow_mut().take() {
            t.invalidate();
        }
        if on {
            let block = RcBlock::new(|_: NonNull<NSTimer>| {
                if let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate) {
                    app.auto_hide_tick();
                }
            });
            let timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 60.0, true, &block) };
            *self.ivars().auto_hide.timer.borrow_mut() = Some(timer);
        }
    }

    fn auto_hide_tick(&self) {
        let now = self.ivars().auto_hide.clock.elapsed().as_secs_f64();
        self.little_strips_tick(now);
        let Some(window) = self.ivars().window.borrow().clone() else { return };
        if !window.isVisible() {
            return;
        }
        let Some(content) = window.contentView() else { return };
        let p = window.mouseLocationOutsideOfEventStream();
        // Only the pointer over this window counts, not over another window in front of it.
        let screen = NSEvent::mouseLocation();
        let over = NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(screen, 0, self.mtm()) == window.windowNumber();
        let held = NSEvent::pressedMouseButtons() & 1 != 0;
        let container = in_window(&content);
        let bar_height = toolbar::HEIGHT;
        // The Peek's bar first: while it is open, the pane under it is veiled.
        if self.peek_is_open() {
            if self.peek_bar_floats()
                && let Some((bar, _)) = self.peek_bar()
                && let Some(card) = unsafe { bar.superview() }
            {
                let card = in_window(&card);
                let shown = self.peek_bar_out();
                let pointer = if over { auto_hide::classify(p.x, p.y, &card, &container, bar_height, shown) } else { auto_hide::Pointer::Away };
                if self.ivars().auto_hide.peek.borrow_mut().sample(pointer, held && shown, now) {
                    fade_bar(&bar, self.peek_bar_out(), true);
                }
            }
            return;
        }
        if !self.pane_bar_floats() {
            return;
        }
        let Some(id) = self.ivars().split.shown.borrow().first().copied() else { return };
        let Some(bar) = self.ivars().toolbar.bars.borrow().get(&id).cloned() else { return };
        let Some(page) = self.ivars().pages.borrow().get(&id).cloned() else { return };
        let card = in_window(&page);
        let shown = self.pane_bar_out();
        let pointer = if over { auto_hide::classify(p.x, p.y, &card, &container, bar_height, shown) } else { auto_hide::Pointer::Away };
        if self.ivars().auto_hide.pane.borrow_mut().sample(pointer, held && shown, now) {
            fade_bar(&bar, self.pane_bar_out(), true);
        }
    }
}
