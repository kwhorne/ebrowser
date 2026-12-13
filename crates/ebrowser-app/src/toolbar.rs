//! Arc's toolbar above the page (View ▸ Show Toolbar, ⇧⌘D): one bar per pane, ← → ↻ on the left,
//! the site in the middle, Split View or close on the right (ebrowser-core::toolbar decides which).
//! The bar takes its page's colour, as WebKit has it under the page.

use std::cell::RefCell;
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use block2::RcBlock;
use objc2::{AnyThread, DefinedClass, Message, sel};
use objc2_app_kit::{
    NSAccessibility, NSBitmapImageRep, NSButton, NSColor, NSColorSpace, NSImage, NSFont, NSFontWeightMedium, NSImageSymbolConfiguration, NSLineBreakMode,
    NSTextAlignment,
};
use objc2_foundation::NSString;
use objc2_quartz_core::CACornerMask;
use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};

use ebrowser_core::Id;
use ebrowser_core::palette::Rgba;
use ebrowser_core::toolbar::{self, Composition, Item, Kind, Pane};

use crate::AppDelegate;
use crate::ui::{self, FlippedView, rect};

#[derive(Default)]
pub struct ToolbarIvars {
    /// The shown panes' bars.
    bars: RefCell<HashMap<Id, Retained<FlippedView>>>,
    /// Each tab's bar colour, read off its page once it loaded, in the snapshot's own colour space.
    colours: RefCell<HashMap<Id, Retained<NSColor>>>,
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
        let Some(id) = self.ivars().pages.borrow().iter().find(|(_, p)| ***p == *page).map(|(id, _)| *id) else { return };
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
            this.ivars().toolbar.colours.borrow_mut().insert(id, colour);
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

    /// Makes, fills and colours the shown panes' bars; takes away the rest.
    pub(crate) fn refresh_toolbars(&self) {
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
        {
            // Closed tabs' colours go with them.
            let pages = self.ivars().pages.borrow();
            self.ivars().toolbar.colours.borrow_mut().retain(|id, _| pages.contains_key(id));
        }
        let mtm = self.mtm();
        let selected = self.ivars().selected.get();
        let in_split = shown.len() > 1;
        let sidebar_visible = self.sidebar_visible();
        for id in &shown {
            let Some(page) = self.ivars().pages.borrow().get(id).cloned() else { continue };
            let bar = bars
                .entry(*id)
                .or_insert_with(|| {
                    let bar = FlippedView::new(mtm, rect(0.0, 0.0, 100.0, toolbar::HEIGHT));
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
            // White until the page has been read, as Arc's bar is.
            let colour = self.ivars().toolbar.colours.borrow().get(id).cloned().unwrap_or_else(NSColor::whiteColor);
            self.fill_toolbar(&bar, *id, &Composition::new(pane), &toolbar::address_text(url.as_deref()), colour);
        }
    }

    fn fill_toolbar(&self, bar: &FlippedView, id: Id, c: &Composition, address: &str, colour: Retained<NSColor>) {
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
        let mark = id.to_string();
        let button = |item: &Item, x: f64, size: f64| {
            let (symbol, tag, enabled, label) = match *item {
                Item::ToggleSidebar => ("sidebar.left", TOGGLE, true, "Show Sidebar"),
                Item::Back { enabled } => ("arrow.left", BACK, enabled, "Go Back"),
                Item::Forward { enabled } => ("arrow.right", FORWARD, enabled, "Go Forward"),
                Item::Reload { loading: true, enabled } => ("xmark", STOP, enabled, "Stop"),
                Item::Reload { loading: false, enabled } => ("arrow.clockwise", RELOAD, enabled, "Reload"),
                Item::AddSplit => ("square.split.2x1", ADD_SPLIT, true, "Add Split View"),
                Item::ClosePane => ("xmark", CLOSE_PANE, true, "Close this Split Pane"),
            };
            let Some(image) = ui::symbol(symbol).and_then(|i| i.imageWithSymbolConfiguration(&config)) else { return };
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
        bar.addSubview(&field);
    }

    /// Lays a pane out under its bar: `card` is the pane's whole place. Returns the page's frame.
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
        if let Some(layer) = page.as_ref().and_then(|p| p.layer()) {
            layer.setMaskedCorners(bottom_corners());
        }
        if resized {
            // Its groups and address are placed for its width.
            drop(bars);
            self.refresh_toolbars();
        }
        rect(card.origin.x, card.origin.y + toolbar::HEIGHT, card.size.width, (card.size.height - toolbar::HEIGHT).max(0.0))
    }

    /// A press on a bar: its pane takes the focus first, as a click in the page would.
    pub(crate) fn toolbar_pressed(&self, sender: &AnyObject) {
        let Some(id) = ui::marked_id(sender) else { return };
        let Some(button) = sender.downcast_ref::<NSButton>() else { return };
        let tag = button.tag();
        if tag == TOGGLE {
            self.toggle_sidebar();
            return;
        }
        if self.ivars().selected.get() != Some(id) && self.ivars().split.shown.borrow().contains(&id) {
            self.select(id);
        }
        let page = self.ivars().pages.borrow().get(&id).cloned();
        match tag {
            BACK => page.map(|p| unsafe { p.goBack() }).map(|_| ()).unwrap_or(()),
            FORWARD => page.map(|p| unsafe { p.goForward() }).map(|_| ()).unwrap_or(()),
            RELOAD => page.map(|p| unsafe { p.reload() }).map(|_| ()).unwrap_or(()),
            STOP => {
                if let Some(p) = page {
                    unsafe { p.stopLoading() };
                }
            }
            ADD_SPLIT => self.add_split_view(),
            CLOSE_PANE => self.close_split_pane(),
            ADDRESS => self.open_command_bar(crate::command_bar::BarMode::CurrentTab),
            _ => {}
        }
    }
}
