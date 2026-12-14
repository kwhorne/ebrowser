//! Little Windows, after Cra (Arc's Little Arc): one page in a small window of its own. ⌥⌘N opens
//! a card in the screen's top-right corner to type an address in; the window grows from that
//! corner to the page. Its bar shows the page's host, and "Open in <space>" (⌘O) moves the page
//! into that space as a tab. Closed, its page goes to the Archive marked as from a Little Window.
//! A ⌥⌘-clicked link opens in one when Settings say so.

use std::cell::RefCell;

use ebrowser_core::Timestamp;
use ebrowser_core::peek::{self, LittleWindowTarget, Rect, card};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSBackingStoreType, NSButton, NSFont, NSScreen, NSTextField, NSWindow,
    NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{NSRect, NSSize, NSString};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration};

use crate::AppDelegate;
use crate::ui::{self, FlippedView, rect};

/// Arc's Little Arc bar, measured at 2x.
const BAR_HEIGHT: f64 = card::BAR_HEIGHT;
const CONTROL_HEIGHT: f64 = 30.0;
const PILL_LEFT: f64 = 83.0;
const PILL_GAP: f64 = 10.0;
const RIGHT_MARGIN: f64 = 7.0;
const EDGE_INSET: f64 = 1.0;
const OPEN_BUTTON_WIDTH: f64 = 170.0;
/// The ⌄ after "Open in", which opens the spaces menu (Arc's LittleBrowserMoveMenu).
const CHEVRON_WIDTH: f64 = 22.0;
/// The profile chip's height (Cra's LittleProfileChip).
const CHIP_HEIGHT: f64 = 22.0;

pub struct Little {
    pub window: Retained<NSWindow>,
    pub(crate) page: Option<Retained<WKWebView>>,
    /// The strip, the pill under the address, and the address: the host, or the whole address while
    /// it is edited.
    bar: Retained<FlippedView>,
    pill: Retained<objc2_app_kit::NSBox>,
    field: Retained<NSTextField>,
    /// Over the address while there is a page: a click opens the window's command bar (Cra's
    /// LittleToolbarView, actions.openCommandBar).
    cover: Retained<NSButton>,
    /// The profile the page is on, before the address, once there is a profile besides Default
    /// (Arc's shouldShowProfileIndicators, Cra's LittleProfileChip).
    profile_chip: Retained<objc2_app_kit::NSBox>,
    profile_name: Retained<NSTextField>,
    open_in: Retained<NSButton>,
    /// The ⌄ that opens the spaces menu; hidden with one space.
    chevron: Retained<NSButton>,
    pub(crate) target: LittleWindowTarget,
    /// Moved into a space: its page is a tab now, not archived.
    promoted: bool,
    /// The strip's ground: Little Arc's gradient, or the page's colour from end to end.
    gradient: Retained<objc2_quartz_core::CAGradientLayer>,
    /// The appearance the window opened in, which Arc keeps for its strip while the window is open.
    pub(crate) opened_dark: bool,
    /// Whether its floating strip is out (Settings ▸ Toolbar, `autoHideLittleWindowToolbar`).
    pub(crate) tracker: ebrowser_core::toolbar::auto_hide::Tracker,
    /// When it was last in use: opened, or last left with the keys (Arc's idle archive).
    last_used: std::time::Instant,
}

#[derive(Default)]
pub struct LittleIvars {
    pub windows: RefCell<Vec<Little>>,
}

fn screen_visible(window: Option<&NSWindow>) -> Option<Rect> {
    let mtm = objc2::MainThreadMarker::new()?;
    let screen = window.and_then(|w| w.screen()).or_else(|| NSScreen::mainScreen(mtm))?;
    let f = screen.visibleFrame();
    Some(Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height))
}

/// The page inside the window's rim: under the strip, or under where a floating strip comes out.
fn little_page_frame(b: NSRect, floats: bool) -> NSRect {
    let top = if floats { EDGE_INSET } else { BAR_HEIGHT };
    rect(EDGE_INSET, EDGE_INSET, b.size.width - 2.0 * EDGE_INSET, (b.size.height - top - EDGE_INSET).max(0.0))
}

/// The window's buttons sit in the strip: they fade with it.
fn little_window_buttons(window: &NSWindow, shown: bool, animated: bool) {
    use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext, NSWindowButton};
    let buttons: Vec<_> = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton]
        .into_iter()
        .filter_map(|b| window.standardWindowButton(b))
        .collect();
    if !animated {
        for b in &buttons {
            b.setHidden(!shown);
            b.setAlphaValue(1.0);
        }
        return;
    }
    if shown {
        for b in &buttons {
            b.setAlphaValue(0.0);
            b.setHidden(false);
        }
    }
    let duration = if shown { ebrowser_core::toolbar::auto_hide::REVEAL_DURATION } else { ebrowser_core::toolbar::auto_hide::HIDE_DURATION };
    let animate = buttons.clone();
    let block = block2::RcBlock::new(move |ctx: std::ptr::NonNull<NSAnimationContext>| {
        unsafe { ctx.as_ref() }.setDuration(duration);
        for b in &animate {
            b.animator().setAlphaValue(if shown { 1.0 } else { 0.0 });
        }
    });
    let done = block2::RcBlock::new(move || {
        // Unless they came back meanwhile.
        if !shown && buttons.first().is_some_and(|b| b.alphaValue() < 0.5) {
            for b in &buttons {
                b.setHidden(true);
                b.setAlphaValue(1.0);
            }
        }
    });
    NSAnimationContext::runAnimationGroup_completionHandler(&block, Some(&done));
}

fn ns(r: Rect) -> NSRect {
    rect(r.x, r.y, r.width, r.height)
}

impl AppDelegate {
    fn little_index(&self, window: &NSWindow) -> Option<usize> {
        self.ivars().little.windows.borrow().iter().position(|l| &*l.window == window)
    }

    /// The Little Window with the keys, if one has them.
    pub(crate) fn key_little(&self) -> Option<usize> {
        let mtm = self.mtm();
        let key = objc2_app_kit::NSApplication::sharedApplication(mtm).keyWindow()?;
        self.little_index(&key)
    }

    pub(crate) fn little_index_of(&self, window: &NSWindow) -> Option<usize> {
        self.little_index(window)
    }

    pub(crate) fn little_window(&self, index: usize) -> Option<Retained<NSWindow>> {
        self.ivars().little.windows.borrow().get(index).map(|l| l.window.clone())
    }

    pub(crate) fn little_page(&self, index: usize) -> Option<Retained<WKWebView>> {
        self.ivars().little.windows.borrow().get(index).and_then(|l| l.page.clone())
    }

    pub(crate) fn is_little_page(&self, page: &WKWebView) -> Option<usize> {
        self.ivars().little.windows.borrow().iter().position(|l| l.page.as_deref() == Some(page))
    }

    /// ⌥⌘N: the card to type an address in, or with `url` the page at once.
    pub(crate) fn open_little_window(&self, url: Option<&str>, configuration: Option<&WKWebViewConfiguration>) -> Option<Retained<WKWebView>> {
        let mtm = self.mtm();
        let main = self.ivars().window.borrow().clone();
        let visible = screen_visible(main.as_deref())?;
        let card_frame = card::frame(visible);
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), ns(card_frame), style, NSBackingStoreType::Buffered, false) };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        window.setTitle(&NSString::from_str("Little Window"));
        window.setMinSize(NSSize::new(card::MIN_SIZE.0, card::MIN_SIZE.1));
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        let content = window.contentView()?;
        let b = content.bounds();

        let bar = FlippedView::new(mtm, rect(0.0, b.size.height - BAR_HEIGHT, b.size.width, BAR_HEIGHT));
        bar.setWantsLayer(true);
        bar.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewMinYMargin);
        content.addSubview(&bar);
        // Left to right, under everything in the strip, and as wide as the strip.
        let gradient = objc2_quartz_core::CAGradientLayer::new();
        gradient.setStartPoint(objc2_foundation::NSPoint::new(0.0, 0.5));
        gradient.setEndPoint(objc2_foundation::NSPoint::new(1.0, 0.5));
        gradient.setFrame(bar.bounds());
        gradient.setAutoresizingMask(objc2_quartz_core::CAAutoresizingMask::LayerWidthSizable | objc2_quartz_core::CAAutoresizingMask::LayerHeightSizable);
        if let Some(layer) = bar.layer() {
            layer.insertSublayer_atIndex(&gradient, 0);
        }
        let opened_dark = ui::system_dark(mtm);
        let pill_w = (b.size.width - PILL_LEFT - PILL_GAP - OPEN_BUTTON_WIDTH - RIGHT_MARGIN).max(80.0);
        let pill = ui::fill_box(mtm, rect(PILL_LEFT, 8.0, pill_w, CONTROL_HEIGHT), Some(self.palette().selected_fill), 8.0);
        pill.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        bar.addSubview(&pill);
        let field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        field.setFrame(rect(PILL_LEFT + 10.0, 14.0, pill_w - 20.0, 18.0));
        field.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        field.setBezeled(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        field.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        field.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        field.setPlaceholderString(Some(&NSString::from_str("Search or Enter URL…")));
        unsafe {
            field.setTarget(Some(self));
            field.setAction(Some(sel!(littleAddressEntered:)));
            // Return only: a field ends editing whenever focus moves (another tab clicked, ⌘W, a click in
            // the page), and its text would be loaded into whichever tab is selected by then.
            if let Some(cell) = field.cell() {
                cell.setSendsActionOnEndEditing(false);
            }
        }
        bar.addSubview(&field);
        let cover = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(""), Some(self.as_any()), Some(sel!(littleOpenBar:)), mtm) };
        cover.setTransparent(true);
        cover.setFrame(field.frame());
        cover.setHidden(true);
        cover.setToolTip(Some(&NSString::from_str("Search or Enter URL (⌘L)")));
        bar.addSubview(&cover);
        let profile_chip = ui::fill_box(mtm, rect(PILL_LEFT + 5.0, 8.0 + (CONTROL_HEIGHT - CHIP_HEIGHT) / 2.0, 60.0, CHIP_HEIGHT), None, CHIP_HEIGHT / 2.0);
        profile_chip.setHidden(true);
        let profile_name = ui::label(mtm, "", &NSFont::systemFontOfSize_weight(11.0, unsafe { objc2_app_kit::NSFontWeightMedium }), &objc2_app_kit::NSColor::labelColor());
        profile_name.setHidden(true);
        bar.addSubview(&profile_chip);
        // Beside the chip, not in it: the strip is flipped, a box's content isn't.
        bar.addSubview(&profile_name);
        let open_in = ui::row_button(mtm, "Open in Space", Some("arrow.up.forward.app"), self.palette().text_primary, &NSFont::systemFontOfSize(12.0), self.as_any(), sel!(promoteLittleWindow:));
        open_in.setFrame(rect(b.size.width - RIGHT_MARGIN - OPEN_BUTTON_WIDTH, 8.0, OPEN_BUTTON_WIDTH - CHEVRON_WIDTH, CONTROL_HEIGHT));
        open_in.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        bar.addSubview(&open_in);
        let chevron = ui::row_button(mtm, "", Some("chevron.down"), self.palette().text_primary, &NSFont::systemFontOfSize(12.0), self.as_any(), sel!(littleSpacesMenu:));
        chevron.setFrame(rect(b.size.width - RIGHT_MARGIN - CHEVRON_WIDTH, 8.0, CHEVRON_WIDTH, CONTROL_HEIGHT));
        chevron.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin);
        chevron.setToolTip(Some(&NSString::from_str("Open in Another Space")));
        bar.addSubview(&chevron);

        let target = LittleWindowTarget::new(None, None);
        self.ivars().little.windows.borrow_mut().push(Little { window: window.clone(), page: None, bar, pill, field: field.clone(), cover, profile_chip, profile_name, open_in, chevron, target, promoted: false, gradient, opened_dark, tracker: Default::default(), last_used: std::time::Instant::now() });
        let index = self.ivars().little.windows.borrow().len() - 1;
        self.refresh_little_bar(index);
        window.makeKeyAndOrderFront(None);
        match url {
            Some(url) => self.little_load(index, url, configuration),
            None => {
                window.makeFirstResponder(Some(&field));
                None
            }
        }
    }

    /// A link from another app routed to a Little Window over `space`: "Open in" names it.
    pub(crate) fn pick_little_space(&self, page: &WKWebView, space: ebrowser_core::Id) {
        let Some(index) = self.ivars().little.windows.borrow().iter().position(|l| l.page.as_deref() == Some(page)) else { return };
        if let Some(l) = self.ivars().little.windows.borrow_mut().get_mut(index) {
            l.target.pick(space);
        }
        self.refresh_little_bar(index);
    }

    /// The page for `url` in Little Window `index`, the card grown to a window first.
    fn little_load(&self, index: usize, url: &str, configuration: Option<&WKWebViewConfiguration>) -> Option<Retained<WKWebView>> {
        let mtm = self.mtm();
        let (window, existing, target) = {
            let windows = self.ivars().little.windows.borrow();
            let l = windows.get(index)?;
            (l.window.clone(), l.page.clone(), self.ivars().space.get().map(|s| l.target.space(s)))
        };
        if let Some(page) = existing {
            crate::load(&page, url);
            return Some(page);
        }
        // Grows from the card's top-right corner to the size Little Windows have.
        if let Some(visible) = screen_visible(Some(&window)) {
            let saved = self.ivars().prefs.borrow().little_window_size.as_deref().and_then(parse_size);
            let f = window.frame();
            let grown = card::expanded(Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height), card::open_size(saved), visible);
            window.setFrame_display_animate(ns(grown), true, true);
        }
        // The animation runs events: Little Windows may have closed meanwhile, so this one's place
        // is looked up again (and if it closed, no page is made for it).
        let index = self.little_index(&window)?;
        let content = window.contentView()?;
        let b = content.bounds();
        let page = match configuration {
            Some(c) => unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), NSRect::ZERO, c) },
            None => {
                // On the profile of the space it would open in, as Little Arc is (Cra's
                // LittleWindowState.profileID): its sign-ins are the ones that space has.
                let c = self.page_configuration();
                let profile = target.and_then(|s| self.with_doc(|d| d.profile_of_space(s)));
                unsafe { c.setWebsiteDataStore(&self.data_store(profile)) };
                unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), NSRect::ZERO, &c) }
            }
        };
        page.setFrame(little_page_frame(b, false));
        page.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        page.setWantsLayer(true);
        if let Some(layer) = page.layer() {
            layer.setCornerRadius(9.0);
            layer.setMasksToBounds(true);
        }
        self.attach_page(&page);
        unsafe { page.setAllowsBackForwardNavigationGestures(true) };
        content.addSubview(&page);
        if configuration.is_none() {
            crate::load(&page, url);
        }
        window.makeFirstResponder(Some(&page));
        if let Some(l) = self.ivars().little.windows.borrow_mut().get_mut(index) {
            l.page = Some(page.clone());
        }
        self.refresh_little_bar(index);
        self.layout_little_strip(index);
        self.update_auto_hide_watch();
        Some(page)
    }

    /// Whether Little Windows' strips float over their pages (Settings ▸ Toolbar).
    pub(crate) fn little_strips_float(&self) -> bool {
        self.ivars().settings.borrow().auto_hide_little_window_toolbar
    }

    /// The page under the strip, or under where a floating strip comes out: the strip then lies over
    /// its top, put away until the pointer brings it, and the window's buttons go and come with it,
    /// since they sit in the strip (Cra's syncTrafficLights).
    pub(crate) fn layout_little_strip(&self, index: usize) {
        let floats = self.little_strips_float();
        let (window, page, bar, out) = {
            let mut windows = self.ivars().little.windows.borrow_mut();
            let Some(l) = windows.get_mut(index) else { return };
            if !floats {
                l.tracker.reset();
            }
            let Some(page) = l.page.clone() else { return };
            (l.window.clone(), page, l.bar.clone(), !floats || l.tracker.shown)
        };
        let Some(content) = window.contentView() else { return };
        page.setFrame(little_page_frame(content.bounds(), floats));
        // Over the page while it floats.
        content.addSubview_positioned_relativeTo(&bar, objc2_app_kit::NSWindowOrderingMode::Above, None);
        if bar.isHidden() == out {
            crate::toolbar::fade_bar(&bar, out, false);
            little_window_buttons(&window, out, false);
        }
        self.place_find_bars();
    }

    /// One pointer sample for each Little Window whose strip floats: the pointer over the window, not
    /// over another window in front of it.
    pub(crate) fn little_strips_tick(&self, now: f64) {
        if !self.little_strips_float() {
            return;
        }
        let held = objc2_app_kit::NSEvent::pressedMouseButtons() & 1 != 0;
        let screen = objc2_app_kit::NSEvent::mouseLocation();
        let under = NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(screen, 0, self.mtm());
        let count = self.ivars().little.windows.borrow().len();
        for index in 0..count {
            let changed = {
                let mut windows = self.ivars().little.windows.borrow_mut();
                let Some(l) = windows.get_mut(index) else { continue };
                let Some(page) = l.page.clone() else { continue };
                let Some(content) = l.window.contentView() else { continue };
                if !l.window.isVisible() || l.window.isMiniaturized() {
                    continue;
                }
                let p = l.window.mouseLocationOutsideOfEventStream();
                let card = crate::toolbar::in_window(&page);
                let container = crate::toolbar::in_window(&content);
                let shown = l.tracker.shown;
                use ebrowser_core::toolbar::auto_hide;
                let pointer = if under == l.window.windowNumber() {
                    auto_hide::classify(p.x, p.y, &card, &container, BAR_HEIGHT, shown)
                } else {
                    auto_hide::Pointer::Away
                };
                // The address being edited, or the "Open in" menu open over it, keeps it out.
                let editing = l.field.currentEditor().is_some() || self.little_menu_over(&l.window);
                if editing && !shown {
                    l.tracker.bring_out();
                    true
                } else {
                    l.tracker.sample(pointer, (held || editing) && shown, now)
                }
                .then(|| (l.window.clone(), l.bar.clone(), l.tracker.shown))
            };
            if let Some((window, bar, out)) = changed {
                crate::toolbar::fade_bar(&bar, out, true);
                little_window_buttons(&window, out, true);
            }
        }
    }

    /// The bar: the page's host in the pill (an open padlock for plain http), "Open in <space>".
    pub(crate) fn refresh_little_bar(&self, index: usize) {
        let windows = self.ivars().little.windows.borrow();
        let Some(l) = windows.get(index) else { return };
        let url = l.page.as_ref().and_then(|p| unsafe { p.URL() }).and_then(|u| u.absoluteString()).map(|s| s.to_string());
        let editing = l.window.firstResponder().is_some_and(|r| l.field.currentEditor().is_some_and(|e| std::ptr::eq(objc2::rc::Retained::as_ptr(&e).cast::<AnyObject>(), (&*r as *const objc2_app_kit::NSResponder).cast::<AnyObject>())));
        if !editing {
            let shown = url.as_deref().map(|u| {
                let host = peek::little_address_host(u)
                    .or_else(|| ebrowser_core::default_browser::local_file_name(u))
                    .unwrap_or_else(|| u.to_string());
                if peek::little_address_insecure(u) { format!("⚠︎ {host}") } else { host }
            });
            l.field.setStringValue(&NSString::from_str(shown.as_deref().unwrap_or("")));
        }
        let last = self.ivars().space.get();
        let name = last.map(|s| l.target.space(s)).and_then(|s| self.with_doc(|d| d.space(s).map(|s| s.title.clone())));
        let title = format!(" Open in {}", name.filter(|n| !n.is_empty()).unwrap_or_else(|| "Space".into()));
        l.open_in.setTitle(&NSString::from_str(&title));
        // With one space there is nowhere else to send the page: no ⌄.
        let spaces = self.with_doc(|d| d.ordered_spaces().len());
        l.chevron.setHidden(!ebrowser_core::toolbar::move_menu::shows_chevron(spaces));
        // The profile chip, and the address after it.
        let profile = l.page.as_ref().and_then(|p| {
            let on = self.profile_of_page(p);
            self.with_doc(|d| (!d.profile_list().is_empty()).then(|| d.profile_name(on)))
        });
        let pill = l.pill.frame();
        let mut x = pill.origin.x + 10.0;
        match profile {
            Some(name) => {
                l.profile_name.setStringValue(&NSString::from_str(&name));
                l.profile_name.sizeToFit();
                let text = l.profile_name.frame().size;
                let w = text.width.min(120.0);
                let mut f = l.profile_chip.frame();
                f.size.width = w + 16.0;
                l.profile_chip.setFrame(f);
                l.profile_name.setFrame(rect(f.origin.x + 8.0, f.origin.y + (CHIP_HEIGHT - text.height) / 2.0, w, text.height));
                l.profile_chip.setToolTip(Some(&NSString::from_str(&format!("Profile: {name}"))));
                l.profile_chip.setHidden(false);
                l.profile_name.setHidden(false);
                x = f.origin.x + f.size.width + 6.0;
            }
            None => {
                l.profile_chip.setHidden(true);
                l.profile_name.setHidden(true);
            }
        }
        let mut f = l.field.frame();
        f.size.width = (pill.origin.x + pill.size.width - 10.0 - x).max(40.0);
        f.origin.x = x;
        l.field.setFrame(f);
        l.cover.setFrame(f);
        l.cover.setHidden(l.page.is_none());
        if let Some(page) = &l.page {
            let t = unsafe { page.title() }.map(|s| s.to_string()).unwrap_or_default();
            l.window.setTitle(&NSString::from_str(if t.is_empty() { "Little Window" } else { &t }));
        }
        // A new title takes the button's ink: it is drawn again for the strip.
        drop(windows);
        self.colour_little_strip(index);
    }

    /// The strip (Cra's LittleChromeTones): Little Arc's own gradient for the appearance the window
    /// opened in, never the page's colour, as Arc 1.174.3 has it (Cra #1178); a wash for the pill, Arc's
    /// inks, and the window's buttons drawn for it.
    pub(crate) fn colour_little_strip(&self, index: usize) {
        let windows = self.ivars().little.windows.borrow();
        let Some(l) = windows.get(index) else { return };
        let tones = ebrowser_core::toolbar::little_strip::tones(None, l.opened_dark);
        let cg = |c| ui::ns_color(c).CGColor();
        let (left, right) = (cg(tones.left), cg(tones.right));
        let colours = objc2_foundation::NSArray::from_retained_slice(&[
            unsafe { Retained::cast_unchecked::<AnyObject>(left.clone()) },
            unsafe { Retained::cast_unchecked::<AnyObject>(right) },
        ]);
        unsafe { l.gradient.setColors(Some(&colours)) };
        // The rim around the page: the strip's left colour, as in Cra.
        l.window.setBackgroundColor(Some(&ui::ns_color(tones.left)));
        l.pill.setFillColor(&ui::ns_color(tones.pill));
        l.field.setTextColor(Some(&ui::ns_color(tones.text)));
        // White at 31/255 on a dark strip, as Arc draws it; black on a light one.
        let chip = if tones.light { ebrowser_core::palette::Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.08 } } else { ebrowser_core::palette::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 31.0 / 255.0 } };
        l.profile_chip.setFillColor(&ui::ns_color(chip));
        l.profile_name.setTextColor(Some(&ui::ns_color(tones.text)));
        let title = l.open_in.title().to_string();
        let font = NSFont::systemFontOfSize(12.0);
        ui::style_row_button(&l.open_in, &title, Some("arrow.up.forward.app"), tones.text, &font);
        ui::style_row_button(&l.chevron, "", Some("chevron.down"), tones.text, &font);
        // "Open in" in the strip's ink, the space's name in the space's colour (Arc's Little Arc).
        let space = self.ivars().space.get().map(|s| l.target.space(s));
        let theme = space.and_then(|s| self.with_doc(|d| d.space(s).map(|s| s.theme.clone())));
        if let (Some(theme), Some(name)) = (theme, title.strip_prefix(" Open in ")) {
            let ink = ebrowser_core::toolbar::little_strip::space_name(&theme, l.opened_dark);
            l.open_in.setAttributedTitle(&ui::attributed_parts(&[(" Open in ", tones.text), (name, ink)], &font));
        }
        // The window's buttons and the menus drawn for the strip.
        let name = unsafe { if tones.light { objc2_app_kit::NSAppearanceNameAqua } else { objc2_app_kit::NSAppearanceNameDarkAqua } };
        objc2_app_kit::NSAppearanceCustomization::setAppearance(&*l.window, objc2_app_kit::NSAppearance::appearanceNamed(name).as_deref());
    }

    /// Return in the pill: the address or search typed.
    pub(crate) fn little_address_entered(&self, field: &NSTextField) {
        let index = self.ivars().little.windows.borrow().iter().position(|l| &*l.field == field);
        let Some(index) = index else { return };
        let text = field.stringValue().to_string();
        if text.trim().is_empty() {
            return;
        }
        let url = ebrowser_core::typed::destination(&text, self.search_engine(), &crate::home_directory());
        self.little_load(index, &url, None);
        let window = self.ivars().little.windows.borrow().get(index).map(|l| l.window.clone());
        if let (Some(window), Some(page)) = (window, self.little_page(index)) {
            window.makeFirstResponder(Some(&page));
        }
    }

    /// ⌘L in a Little Window: its whole address, to edit.
    pub(crate) fn edit_little_address(&self, index: usize) {
        let Some((window, field, page)) = self.ivars().little.windows.borrow().get(index).map(|l| (l.window.clone(), l.field.clone(), l.page.clone())) else { return };
        // With a page, the window's own command bar, its address selected (Little Arc, Cra's
        // CommandBarOpening: ⌘T opens it as ⌘L does); the empty card keeps its field.
        if page.is_some() {
            self.open_command_bar(crate::command_bar::BarMode::Little);
            return;
        }
        let url = page.and_then(|p| unsafe { p.URL() }).and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
        field.setStringValue(&NSString::from_str(&url));
        window.makeFirstResponder(Some(&field));
        unsafe { field.selectText(None) };
    }

    /// "Open in <space>" (⌘O): the page becomes a tab at the top of that space's Today, shown in
    /// the browser window, and the Little Window goes.
    pub(crate) fn promote_little(&self, index: usize, space: Option<ebrowser_core::Id>) {
        let (window, page) = {
            let mut windows = self.ivars().little.windows.borrow_mut();
            let Some(l) = windows.get_mut(index) else { return };
            if let Some(s) = space {
                l.target.pick(s);
            }
            l.promoted = true;
            (l.window.clone(), l.page.take())
        };
        let Some(page) = page else {
            window.close();
            return;
        };
        let last = self.ivars().space.get();
        let target = last.map(|s| self.ivars().little.windows.borrow().get(index).map_or(s, |l| l.target.space(s)));
        page.removeFromSuperview();
        let id = self.adopt_page(page, target);
        window.close();
        if let Some(id) = id {
            self.select(id);
        }
        if let Some(main) = self.ivars().window.borrow().as_ref() {
            main.makeKeyAndOrderFront(None);
        }
    }

    /// A Little Window closing: its page to the Archive unless it moved to a space; its size kept.
    pub(crate) fn little_window_closed(&self, window: &NSWindow) -> bool {
        let Some(index) = self.little_index(window) else { return false };
        if self.little_menu_over(window) {
            self.close_little_menu(false);
        }
        let l = self.ivars().little.windows.borrow_mut().remove(index);
        // Its size is kept however it closes, moved to a space too.
        let size = window.frame().size;
        self.ivars().prefs.borrow_mut().little_window_size = Some(format!("{{{}, {}}}", size.width, size.height));
        self.save_windows();
        if let Some(page) = &l.page {
            if !l.promoted {
                let url = unsafe { page.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string());
                let title = unsafe { page.title() }.map(|s| s.to_string()).unwrap_or_default();
                if let Some(url) = url.filter(|u| !u.is_empty() && u != "about:blank") {
                    peek::archive_little_window_page(&mut self.ivars().archive.borrow_mut(), &url, &title, Timestamp::now());
                    self.save_archive();
                }
            }
            self.retire_page(page);
        }
        self.update_auto_hide_watch();
        true
    }
}

impl AppDelegate {
    /// A Little Window left with the keys: its idle time starts.
    pub(crate) fn little_left(&self, window: &NSWindow) {
        if let Some(i) = self.little_index(window) {
            self.ivars().little.windows.borrow_mut()[i].last_used = std::time::Instant::now();
        }
    }

    /// Settings ▸ Links ▸ "Archive Little Windows after" (Arc's, Cra's LittleWindowArchive): once a
    /// minute, a Little Window left alone that long closes, its page into the Archive.
    pub(crate) fn start_little_archive(&self) {
        let block = block2::RcBlock::new(|_: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            if let Some(app) = objc2::MainThreadMarker::new().and_then(app_delegate) {
                app.archive_idle_little_windows();
            }
        });
        let every = std::env::var("EBROWSER_TEST_LITTLE_ARCHIVE_EVERY").ok().and_then(|s| s.parse().ok()).unwrap_or(60.0);
        let _ = unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(every, true, &block) };
    }

    fn archive_idle_little_windows(&self) {
        let after = self.ivars().settings.borrow().little_window_archive_after;
        // Tests: an idle time in seconds in place of the setting's hours.
        let test_after: Option<f64> = std::env::var("EBROWSER_TEST_LITTLE_ARCHIVE_AFTER").ok().and_then(|s| s.parse().ok());
        let key = self.key_little();
        let idle: Vec<Retained<NSWindow>> = self
            .ivars()
            .little
            .windows
            .borrow()
            .iter()
            .enumerate()
            .filter(|(i, l)| {
                let seconds = l.last_used.elapsed().as_secs_f64();
                let is_key = key == Some(*i);
                match test_after {
                    Some(t) => !is_key && seconds >= t,
                    None => after.expired(seconds, is_key),
                }
            })
            .map(|(_, l)| l.window.clone())
            .collect();
        for window in idle {
            eprintln!("ebrowser: an idle Little Window archived");
            window.close();
        }
    }

    /// ⌥⌘N by its key, not its character: on layouts where ⌥N is a dead key (Norwegian's ˜) the
    /// menu's key equivalent never matches.
    pub(crate) fn watch_little_keys(&self) {
        use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags as M};
        let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let e = unsafe { event.as_ref() };
            let flags = e.modifierFlags() & (M::Command | M::Option | M::Shift | M::Control);
            // kVK_ANSI_N.
            if e.keyCode() == 45 && flags == (M::Command | M::Option)
                && let Some(app) = objc2::MainThreadMarker::new().and_then(app_delegate) {
                    app.open_little_window(None, None);
                    return std::ptr::null_mut();
                }
            event.as_ptr()
        });
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block) };
        // Kept for the app's life.
        std::mem::forget(monitor);
    }
}

pub(crate) fn app_delegate(mtm: objc2::MainThreadMarker) -> Option<Retained<AppDelegate>> {
    use objc2::Message;
    let delegate = objc2_app_kit::NSApplication::sharedApplication(mtm).delegate()?;
    let any: &AnyObject = ProtocolObject::as_ref(&*delegate);
    Some(any.downcast_ref::<AppDelegate>()?.retain())
}

/// `NSStringFromSize`: "{1400, 900}".
fn parse_size(s: &str) -> Option<(f64, f64)> {
    let inner = s.trim().strip_prefix('{')?.strip_suffix('}')?;
    let (w, h) = inner.split_once(',')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_saved_size() {
        assert_eq!(super::parse_size("{1400, 900}"), Some((1400.0, 900.0)));
        assert_eq!(super::parse_size("{1000.5,700}"), Some((1000.5, 700.0)));
        assert_eq!(super::parse_size("1400x900"), None);
    }
}
