//! Arc's tab switcher (⌃⇥, ⌃⇧⇥): while ⌃ is held a panel of the space's recent tabs comes up
//! over the window, Tab and the arrows move, and letting go of ⌃ switches (Cra's TabSwitcher,
//! TabSwitcherView and TabSwitcherPanel). From a menu, where nothing is held, it switches at once.

use crate::ui::{label, ns_color, rect, FlippedView};
use crate::AppDelegate;
use block2::RcBlock;
use ebrowser_core::codec::Id;
use ebrowser_core::palette::{gradient, hex, Rgba};
use ebrowser_core::tab_switcher::{self as ts, Card, KeyAction};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{
    NSApplication, NSBackingStoreType, NSColor, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSFont, NSImage, NSImageScaling,
    NSImageView, NSPanel, NSView, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::{NSError, NSNumber, NSPoint};
use objc2_quartz_core::CATransaction;
use objc2_web_kit::WKSnapshotConfiguration;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// A card as drawn: what it opens, its title and its panes with their shares.
struct Item {
    card: Card,
    title: String,
    widths: Vec<f64>,
}

#[derive(Default)]
pub(crate) struct SwitcherIvars {
    open: Cell<bool>,
    items: RefCell<Vec<Item>>,
    index: Cell<usize>,
    /// The modifiers held when it opened: letting go of one switches.
    hold: Cell<usize>,
    monitor: RefCell<Option<Retained<AnyObject>>>,
    panel: RefCell<Option<Retained<NSPanel>>>,
    shown: Cell<bool>,
    generation: Cell<u64>,
    /// Hover picks a card only once the pointer has moved since the panel came up.
    pointer_at_show: Cell<Option<(f64, f64)>>,
    /// The last look of each tab's page, taken as the window leaves it.
    snapshots: RefCell<HashMap<Id, Retained<NSImage>>>,
    /// ⌃⌥⇥: every space's tabs (Cra's Next Recent Tab in All Spaces, #467).
    all: Cell<bool>,
}

fn held(flags: NSEventModifierFlags) -> usize {
    (flags & (NSEventModifierFlags::Control | NSEventModifierFlags::Option | NSEventModifierFlags::Command)).bits()
}

/// The modifiers held now, as the session sees them (keys typed by assistive tools too).
fn held_now() -> usize {
    unsafe extern "C" {
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }
    // kCGEventSourceStateCombinedSessionState; CGEventFlags share NSEvent's modifier bits.
    let session = unsafe { CGEventSourceFlagsState(0) } as usize;
    held(NSEvent::modifierFlags_class()) | held(NSEventModifierFlags::from_bits_truncate(session))
}

impl AppDelegate {
    /// Next Recent Tab (⌃⇥) and Previous Recent Tab (⌃⇧⇥).
    pub(crate) fn cycle_recent_tabs(&self, forward: bool, all: bool) {
        let s = &self.ivars().switcher;
        if s.open.get() {
            self.switcher_move(if forward { 1 } else { -1 });
            return;
        }
        s.all.set(all);
        // A tab whose page closed keeps no look.
        {
            let pages = self.ivars().pages.borrow();
            s.snapshots.borrow_mut().retain(|t, _| pages.contains_key(t));
        }
        let items = self.switcher_items();
        if items.is_empty() {
            return;
        }
        let current = self.ivars().selected.get();
        let cards: Vec<Card> = items.iter().map(|i| i.card.clone()).collect();
        s.index.set(ts::first_index(&cards, current, forward));
        *s.items.borrow_mut() = items;
        s.open.set(true);
        let mtm = self.mtm();
        // From a menu or the command bar nothing is held: switch straight away.
        let pressed = NSApplication::sharedApplication(mtm)
            .currentEvent()
            .filter(|e| e.r#type() == NSEventType::KeyDown)
            .map_or(0, |e| held(e.modifierFlags()));
        s.hold.set(pressed);
        if pressed == 0 || held_now() & pressed != pressed {
            self.switcher_commit();
            return;
        }
        let block = RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate) else { return event.as_ptr() };
            if app.switcher_event(unsafe { event.as_ref() }) { event.as_ptr() } else { std::ptr::null_mut() }
        });
        let mask = NSEventMask::KeyDown | NSEventMask::FlagsChanged | NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::MouseMoved;
        *s.monitor.borrow_mut() = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) };
        // The pages on screen are the freshest thumbnails there are.
        for tab in self.switcher_visible_tabs() {
            self.switcher_capture(tab);
        }
        let generation = s.generation.get() + 1;
        s.generation.set(generation);
        let this = self.retain();
        crate::ui::after(std::time::Duration::from_secs_f64(ts::SHOW_DELAY), move || {
            let s = &this.ivars().switcher;
            if s.open.get() && s.generation.get() == generation {
                this.show_switcher_panel();
            }
        });
    }

    /// Cards for the space on screen (every space's with ⌃⌥⇥): the tab shown first, then the tabs
    /// shown before it, newest first. Tabs shown before a relaunch follow by the time each was
    /// last shown, which sidebar.json keeps (Cra's RecentTabOrder reads the same time).
    fn switcher_items(&self) -> Vec<Item> {
        let current = self.ivars().selected.get();
        let space = self.ivars().space.get();
        let all = self.ivars().switcher.all.get();
        let mut recent: Vec<Id> = current.into_iter().collect();
        recent.extend(self.ivars().shown_tabs.borrow().newest_first().iter().copied());
        let mut earlier: Vec<(ebrowser_core::Timestamp, Id)> =
            self.with_doc(|d| d.items.iter().filter_map(|i| i.tab().and_then(|t| t.time_last_active_at).map(|at| (at, i.id))).collect());
        earlier.sort_by_key(|e| std::cmp::Reverse(e.0));
        for (_, id) in earlier {
            if !recent.contains(&id) {
                recent.push(id);
            }
        }
        let closed = self.ivars().favorites_closed.borrow().clone();
        let loaded: std::collections::HashSet<Id> = self.ivars().pages.borrow().keys().copied().collect();
        self.with_doc(|d| {
            let recent: Vec<Id> = recent
                .into_iter()
                .filter(|t| d.item(*t).is_some_and(|i| i.is_tab()) && d.space_of_item(*t).is_some() && (all || d.space_of_item(*t) == space))
                .collect();
            let split_of = |t: Id| d.split_containing(t).map(|s| (s.id, d.pane_tabs(t)));
            let lists = |t: Id| ts::lists_pane(Some(t) == current, d.is_pinned(t), loaded.contains(&t), closed.contains(&t));
            let cards = ts::cards(&recent, current, split_of, lists);
            cards
                .into_iter()
                .take(ts::MAX_ITEMS)
                .map(|card| {
                    let title = d.item(card.opens).map(|i| i.display_title()).unwrap_or_default();
                    let widths = if card.is_split {
                        let stored = d.item(card.id).and_then(|s| s.split()).map(|s| s.width_factors.clone()).unwrap_or_default();
                        let f = ebrowser_core::split::PaneLayout::normalized_factors(&card.panes, &stored);
                        card.panes.iter().map(|p| f.get(p).copied().unwrap_or(1.0 / card.panes.len() as f64)).collect()
                    } else {
                        Vec::new()
                    };
                    Item { card, title, widths }
                })
                .collect()
        })
    }

    fn switcher_visible_tabs(&self) -> Vec<Id> {
        match self.ivars().selected.get() {
            Some(t) => self.with_doc(|d| d.pane_tabs(t)),
            None => Vec::new(),
        }
    }

    /// Takes the page's look for its card, as the window leaves it or the switcher opens.
    pub(crate) fn switcher_capture(&self, tab: Id) {
        let Some(page) = self.ivars().pages.borrow().get(&tab).cloned() else { return };
        if page.window().is_none() || page.frame().size.width < 10.0 {
            return;
        }
        let config = unsafe { WKSnapshotConfiguration::new(self.mtm()) };
        unsafe { config.setSnapshotWidth(Some(&NSNumber::new_f64(ts::THUMBNAIL.0 * 2.0))) };
        let this = self.retain();
        let block = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
            let Some(image) = (unsafe { image.as_ref() }) else { return };
            this.ivars().switcher.snapshots.borrow_mut().insert(tab, image.retain());
            if this.ivars().switcher.shown.get() {
                this.draw_switcher();
            }
        });
        unsafe { page.takeSnapshotWithConfiguration_completionHandler(Some(&config), &block) };
    }

    /// True: the event goes on to the app.
    fn switcher_event(&self, event: &NSEvent) -> bool {
        let s = &self.ivars().switcher;
        if !s.open.get() {
            return true;
        }
        let panel = s.panel.borrow().clone();
        let in_panel = panel.as_ref().is_some_and(|p| event.window(self.mtm()).as_deref().is_some_and(|w| std::ptr::eq(w, &***p)));
        match event.r#type() {
            NSEventType::LeftMouseDown | NSEventType::RightMouseDown => {
                if in_panel && let Some(i) = self.switcher_card_at(event.locationInWindow()) {
                    s.index.set(i);
                    self.switcher_commit();
                    return false;
                }
                self.switcher_cancel();
                true
            }
            NSEventType::FlagsChanged => {
                let hold = s.hold.get();
                if held(event.modifierFlags()) & hold != hold {
                    self.switcher_commit();
                }
                true
            }
            NSEventType::MouseMoved => {
                let at = NSEvent::mouseLocation();
                if in_panel && s.pointer_at_show.get().is_none_or(|p| p != (at.x, at.y)) {
                    s.pointer_at_show.set(None);
                    if let Some(i) = self.switcher_card_at(event.locationInWindow()) && i != s.index.get() {
                        s.index.set(i);
                        self.draw_switcher();
                    }
                }
                true
            }
            _ => {
                let shift = event.modifierFlags().contains(NSEventModifierFlags::Shift);
                match ts::key_action(event.keyCode(), shift) {
                    Some(KeyAction::Move(d)) => self.switcher_move(d),
                    Some(KeyAction::Commit) => self.switcher_commit(),
                    Some(KeyAction::Cancel) => self.switcher_cancel(),
                    None => {}
                }
                false
            }
        }
    }

    fn switcher_move(&self, delta: i32) {
        let s = &self.ivars().switcher;
        let n = s.items.borrow().len();
        s.index.set(ts::step(s.index.get(), delta, n));
        if s.shown.get() {
            self.draw_switcher();
        }
    }

    fn switcher_commit(&self) {
        let s = &self.ivars().switcher;
        if !s.open.get() {
            return;
        }
        let pick = s.items.borrow().get(s.index.get()).map(|i| i.card.opens);
        self.close_switcher();
        if let Some(id) = pick && Some(id) != self.ivars().selected.get() {
            self.select(id);
        }
    }

    pub(crate) fn switcher_cancel(&self) {
        if self.ivars().switcher.open.get() {
            self.close_switcher();
        }
    }

    fn close_switcher(&self) {
        let s = &self.ivars().switcher;
        s.open.set(false);
        s.shown.set(false);
        s.generation.set(s.generation.get() + 1);
        s.pointer_at_show.set(None);
        if let Some(monitor) = s.monitor.borrow_mut().take() {
            unsafe { NSEvent::removeMonitor(&monitor) };
        }
        if let Some(panel) = s.panel.borrow().clone() {
            if let Some(parent) = panel.parentWindow() {
                parent.removeChildWindow(&panel);
            }
            panel.orderOut(None);
        }
    }

    /// Centred on the whole window, sidebar included, as in Arc.
    fn show_switcher_panel(&self) {
        let Some(window) = self.ivars().window.borrow().clone() else { return };
        let mtm = self.mtm();
        let s = &self.ivars().switcher;
        let existing = s.panel.borrow().clone();
        let panel = existing.unwrap_or_else(|| {
            let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
            let p = NSPanel::initWithContentRect_styleMask_backing_defer(NSPanel::alloc(mtm), rect(0.0, 0.0, 100.0, 100.0), style, NSBackingStoreType::Buffered, false);
            p.setBackgroundColor(Some(&NSColor::clearColor()));
            p.setOpaque(false);
            p.setHasShadow(false);
            p.setHidesOnDeactivate(false);
            p.setAnimationBehavior(NSWindowAnimationBehavior::None);
            p.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenAuxiliary | NSWindowCollectionBehavior::MoveToActiveSpace);
            p.setAcceptsMouseMovedEvents(true);
            unsafe { p.setReleasedWhenClosed(false) };
            *s.panel.borrow_mut() = Some(p.clone());
            p
        });
        let (w, h) = ts::window_size(s.items.borrow().len());
        let wf = window.frame();
        let x = (wf.origin.x + wf.size.width / 2.0 - w / 2.0).floor();
        let y = (wf.origin.y + wf.size.height / 2.0 - h / 2.0).floor();
        panel.setFrame_display(rect(x, y, w, h), true);
        s.shown.set(true);
        let at = NSEvent::mouseLocation();
        s.pointer_at_show.set(Some((at.x, at.y)));
        self.draw_switcher();
        if panel.parentWindow().is_none() {
            unsafe { window.addChildWindow_ordered(&panel, NSWindowOrderingMode::Above) };
        }
        panel.orderFront(None);
    }

    /// The card under a point in the panel's window, if any.
    fn switcher_card_at(&self, point: NSPoint) -> Option<usize> {
        let s = &self.ivars().switcher;
        let n = s.items.borrow().len();
        let (_, h) = ts::window_size(n);
        let y = h - point.y;
        (0..n).find(|i| {
            let (cx, cy) = card_origin(*i);
            point.x >= cx && point.x < cx + ts::CARD.0 && y >= cy && y < cy + ts::CARD.1
        })
    }

    /// Draws the slab and its cards anew.
    fn draw_switcher(&self) {
        let s = &self.ivars().switcher;
        let Some(panel) = s.panel.borrow().clone() else { return };
        let mtm = self.mtm();
        let dark = crate::ui::system_dark(mtm);
        let items = s.items.borrow();
        let (w, h) = ts::window_size(items.len());
        let root = FlippedView::new(mtm, rect(0.0, 0.0, w, h));
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        let (pw, ph) = ts::panel_size(items.len());
        let slab = FlippedView::new(mtm, rect(ts::SHADOW_MARGIN, ts::SHADOW_MARGIN, pw, ph));
        slab.setWantsLayer(true);
        if let Some(l) = slab.layer() {
            // Arc: #1C1B1A inside a near-black outer line and a 23% white inner line.
            let fill = if dark { Rgba::new(28.0 / 255.0, 27.0 / 255.0, 26.0 / 255.0, 1.0) } else { Rgba::new(0.97, 0.97, 0.97, 1.0) };
            l.setBackgroundColor(Some(&ns_color(fill).CGColor()));
            l.setCornerRadius(ts::CORNER_RADIUS);
            l.setBorderWidth(1.0);
            l.setBorderColor(Some(&ns_color(Rgba::black(if dark { 0.92 } else { 0.12 })).CGColor()));
            l.setShadowColor(Some(&NSColor::blackColor().CGColor()));
            l.setShadowOpacity(if dark { 0.3 } else { 0.18 });
            l.setShadowRadius(24.0);
            l.setShadowOffset(objc2_core_foundation::CGSize::new(0.0, -10.0));
        }
        let inner = NSView::initWithFrame(NSView::alloc(mtm), rect(1.0, 1.0, pw - 2.0, ph - 2.0));
        inner.setWantsLayer(true);
        if let Some(l) = inner.layer() {
            l.setCornerRadius(ts::CORNER_RADIUS - 1.0);
            l.setBorderWidth(1.0);
            l.setBorderColor(Some(&ns_color(Rgba::white(if dark { 0.23 } else { 0.8 })).CGColor()));
        }
        slab.addSubview(&inner);
        root.addSubview(&slab);
        let highlight = ns_color(self.switcher_highlight(dark));
        let snapshots = self.ivars().switcher.snapshots.borrow();
        for (i, item) in items.iter().enumerate() {
            let card = self.switcher_card(item, i == s.index.get(), &highlight, dark, &snapshots);
            let (x, y) = card_origin(i);
            card.setFrameOrigin(NSPoint::new(x - ts::SHADOW_MARGIN, y - ts::SHADOW_MARGIN));
            slab.addSubview(&card);
        }
        CATransaction::commit();
        panel.setContentView(Some(&root));
    }

    fn switcher_card(&self, item: &Item, selected: bool, highlight: &NSColor, dark: bool, snapshots: &HashMap<Id, Retained<NSImage>>) -> Retained<FlippedView> {
        let mtm = self.mtm();
        let card = FlippedView::new(mtm, rect(0.0, 0.0, ts::CARD.0, ts::CARD.1));
        card.setWantsLayer(true);
        if let Some(l) = card.layer() {
            l.setCornerRadius(ts::CARD_CORNER_RADIUS);
            if selected {
                l.setBackgroundColor(Some(&highlight.CGColor()));
            }
        }
        // A tab never seen since launch: Arc shows an empty #1C1C1C card.
        let empty = ns_color(if dark { Rgba::new(28.0 / 255.0, 28.0 / 255.0, 28.0 / 255.0, 1.0) } else { Rgba::new(0.9, 0.9, 0.9, 1.0) });
        let (tx, ty) = ts::THUMBNAIL_ORIGIN;
        let thumb = NSView::initWithFrame(NSView::alloc(mtm), rect(tx, ty, ts::THUMBNAIL.0, ts::THUMBNAIL.1));
        thumb.setWantsLayer(true);
        let scale = self.ivars().window.borrow().as_ref().map_or(2.0, |w| w.backingScaleFactor());
        if let Some(l) = thumb.layer() {
            l.setCornerRadius(ts::THUMBNAIL_CORNER_RADIUS);
            l.setMasksToBounds(true);
            l.setContentsScale(scale);
            if item.card.is_split {
                // Arc's split frame measured #161616 on the dark switcher.
                let frame = if dark { Rgba::new(22.0 / 255.0, 22.0 / 255.0, 22.0 / 255.0, 1.0) } else { Rgba::new(0.82, 0.82, 0.82, 1.0) };
                l.setBackgroundColor(Some(&ns_color(frame).CGColor()));
            } else {
                fill_layer(&thumb, snapshots.get(&item.card.opens), &empty);
            }
        }
        card.addSubview(&thumb);
        let mid = (ty + ts::THUMBNAIL.1 + ts::CARD.1) / 2.0;
        if item.card.is_split {
            // A split's card: a thumbnail per pane inside the frame, a favicon under each, no title.
            for ((x, y, w, h), pane) in ts::pane_frames(ts::THUMBNAIL, &item.widths).into_iter().zip(&item.card.panes) {
                let v = NSView::initWithFrame(NSView::alloc(mtm), rect(x, ts::THUMBNAIL.1 - y - h, w, h));
                v.setWantsLayer(true);
                if let Some(l) = v.layer() {
                    l.setCornerRadius(ts::PANE_CORNER_RADIUS);
                    l.setMasksToBounds(true);
                    l.setContentsScale(scale);
                }
                fill_layer(&v, snapshots.get(pane), &empty);
                thumb.addSubview(&v);
                card.addSubview(&self.switcher_icon(*pane, tx + x + w / 2.0 - ts::FAVICON / 2.0, mid - ts::FAVICON / 2.0, dark));
            }
        } else {
            card.addSubview(&self.switcher_icon(item.card.opens, 13.5, mid - ts::FAVICON / 2.0, dark));
            let ink = if dark { NSColor::whiteColor() } else { ns_color(Rgba::black(0.85)) };
            let title = label(mtm, &item.title, &NSFont::systemFontOfSize_weight(14.0, unsafe { objc2_app_kit::NSFontWeightMedium }), &ink);
            title.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
            let x = 13.5 + ts::FAVICON + 7.0;
            title.setFrame(rect(x, mid - 17.0 / 2.0, ts::CARD.0 - x - 10.5, 17.0));
            card.addSubview(&title);
        }
        card
    }

    /// A tab's favicon; Arc draws a missing one as a faint rounded square, not a globe.
    fn switcher_icon(&self, tab: Id, x: f64, y: f64, dark: bool) -> Retained<NSView> {
        let mtm = self.mtm();
        let frame = rect(x, y, ts::FAVICON, ts::FAVICON);
        if let Some((image, ink)) = self.row_favicon(tab, dark, ts::FAVICON) {
            let view = NSImageView::initWithFrame(NSImageView::alloc(mtm), frame);
            view.setImage(Some(&image));
            view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
            view.setContentTintColor(ink.as_deref());
            view.setWantsLayer(true);
            if let Some(l) = view.layer() {
                l.setCornerRadius(ts::FAVICON * 0.22);
                l.setMasksToBounds(true);
            }
            return Retained::into_super(Retained::into_super(view));
        }
        let view = NSView::initWithFrame(NSView::alloc(mtm), frame);
        view.setWantsLayer(true);
        if let Some(l) = view.layer() {
            l.setCornerRadius(4.5);
            l.setBackgroundColor(Some(&ns_color(if dark { Rgba::white(0.14) } else { Rgba::black(0.1) }).CGColor()));
        }
        view
    }

    /// The space's accent (else its first colour) behind the picked card.
    fn switcher_highlight(&self, dark: bool) -> Rgba {
        let space = self.ivars().space.get();
        let colour = self
            .with_doc(|d| space.and_then(|s| d.space(s)).and_then(|s| s.theme.accent.clone().or_else(|| s.theme.colors.first().cloned())))
            .and_then(|h| hex::components(&h))
            .unwrap_or(Rgba::new(0.5, 0.5, 0.5, 1.0));
        gradient::switcher_highlight(colour, dark)
    }
}

/// A card's top left in the panel's window, from the top.
fn card_origin(i: usize) -> (f64, f64) {
    (ts::SHADOW_MARGIN + ts::PADDING_H + i as f64 * (ts::CARD.0 + ts::CARD_SPACING), ts::SHADOW_MARGIN + ts::PADDING_V)
}

/// A thumbnail filling its place, cut to its aspect; empty when there is none yet.
fn fill_layer(view: &NSView, image: Option<&Retained<NSImage>>, empty: &NSColor) {
    let Some(l) = view.layer() else { return };
    match image {
        Some(image) => {
            unsafe { l.setContents(Some(image)) };
            unsafe { l.setContentsGravity(objc2_quartz_core::kCAGravityResizeAspectFill) };
            // The page's top shows, as in Arc.
            l.setContentsRect(objc2_core_foundation::CGRect::new(objc2_core_foundation::CGPoint::new(0.0, 0.0), objc2_core_foundation::CGSize::new(1.0, 1.0)));
        }
        None => l.setBackgroundColor(Some(&empty.CGColor())),
    }
}
