//! Split View in the window: the panes of the tab shown, laid out with Cra's `SplitPaneLayout`
//! 10 pt apart, the focused one ringed; dividers dragged to share the room; a click in a pane
//! focuses it; and the split commands (Add Split View, Close this Split Pane, Separate, Flip,
//! Expand).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ptr::NonNull;

use block2::RcBlock;
use ebrowser_core::sidebar::SplitOrientation;
use ebrowser_core::split::{PaneLayout, pane_limit};
use ebrowser_core::{Id, Timestamp};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSCursor, NSEvent, NSEventMask, NSEventType, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::AppDelegate;
use crate::ui::{self, rect};

/// Arc's pane corners.
const CORNER: f64 = 10.0;

/// A divider drag: its index, where it began and the panes' shares then.
type DividerDrag = (usize, f64, Vec<(Id, f64)>);

#[derive(Default)]
pub struct SplitIvars {
    /// The tabs on screen, in pane order.
    pub shown: RefCell<Vec<Id>>,
    dividers: RefCell<Vec<Retained<SplitDivider>>>,
    ring: RefCell<Option<Retained<objc2_app_kit::NSBox>>>,
    drag: RefCell<Option<DividerDrag>>,
    monitor: RefCell<Option<Retained<AnyObject>>>,
}

fn app_delegate(mtm: MainThreadMarker) -> Option<Retained<AppDelegate>> {
    let delegate = NSApplication::sharedApplication(mtm).delegate()?;
    let any: &AnyObject = ProtocolObject::as_ref(&*delegate);
    Some(any.downcast_ref::<AppDelegate>()?.retain())
}

define_class!(
    /// Where the pages go, laid out from the top; it lays its panes out again as it resizes.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBSplitArea"]
    pub struct SplitArea;

    impl SplitArea {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        /// A key a page left unused comes up here from its WKWebView: Esc counts toward leaving
        /// the window's full screen (FullScreenEscape). In full screen it stops here, since
        /// AppKit's window would leave at once without the hint.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if crate::full_screen::is_plain_escape(event)
                && let Some(app) = app_delegate(self.mtm())
                && (app.escape_left_by_page() || app.full_screen())
            {
                return;
            }
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }

        /// The same press as a command: a page that leaves Esc unused hands it on as
        /// `cancelOperation:` first, and AppKit's window in full screen leaves on that at once.
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, sender: Option<&AnyObject>) {
            if let Some(app) = app_delegate(self.mtm())
                && (app.escape_left_by_page() || app.full_screen())
            {
                return;
            }
            if let Some(next) = unsafe { self.nextResponder() } {
                let _ = unsafe { next.tryToPerform_with(objc2::sel!(cancelOperation:), sender) };
            }
        }

        #[unsafe(method(resizeSubviewsWithOldSize:))]
        fn resize_subviews(&self, _old: NSSize) {
            if let Some(app) = app_delegate(self.mtm()) {
                app.layout_panes();
                app.layout_peek();
            }
        }
    }
);

impl SplitArea {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

define_class!(
    /// The gap between two panes: dragged, it moves the room between them.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBSplitDivider"]
    #[ivars = std::cell::Cell<(usize, bool)>]
    pub struct SplitDivider;

    impl SplitDivider {
        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            let (_, horizontal) = self.ivars().get();
            #[allow(deprecated)]
            let cursor = if horizontal { NSCursor::resizeLeftRightCursor() } else { NSCursor::resizeUpDownCursor() };
            self.addCursorRect_cursor(self.bounds(), &cursor);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let (Some(window), Some(app)) = (self.window(), app_delegate(self.mtm())) else { return };
            // Laid out again mid-drag, the divider may leave its superview: it lives until the
            // press ends.
            let _alive = self.retain();
            let (index, horizontal) = self.ivars().get();
            let along = |p: NSPoint| if horizontal { p.x } else { -p.y };
            let start = along(event.locationInWindow());
            app.split_divider_began(index, start);
            let mask = NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
            loop {
                let Some(event) = crate::drag::next_event(&window, mask) else {
                    if crate::drag::left_button_up() {
                        app.split_divider_ended();
                        return;
                    }
                    continue;
                };
                app.split_divider_moved(along(event.locationInWindow()));
                if event.r#type() == NSEventType::LeftMouseUp {
                    app.split_divider_ended();
                    return;
                }
            }
        }
    }
);

impl SplitDivider {
    fn new(mtm: MainThreadMarker, index: usize, horizontal: bool) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(std::cell::Cell::new((index, horizontal)));
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }
}

impl AppDelegate {
    pub(crate) fn pane_limit(&self) -> usize {
        pane_limit(self.ivars().settings.borrow().split_more_panes)
    }

    /// Shows `tab` with the panes of its split, or alone. Pages already on screen stay put, so a
    /// click that focuses a pane reaches its page.
    pub(crate) fn show_panes(&self, tab: Id) {
        let Some(area) = self.ivars().page_area.borrow().clone() else { return };
        let panes = self.with_doc(|d| d.pane_tabs(tab));
        let same = *self.ivars().split.shown.borrow() == panes;
        if !same {
            for sub in area.subviews().to_vec() {
                sub.removeFromSuperview();
            }
            let mtm = self.mtm();
            let horizontal = self.split_orientation(tab) == SplitOrientation::Horizontal;
            for id in &panes {
                let page = self.page(*id);
                page.setWantsLayer(true);
                if let Some(layer) = page.layer() {
                    layer.setCornerRadius(CORNER);
                    layer.setMasksToBounds(true);
                }
                area.addSubview(&page);
            }
            let dividers: Vec<Retained<SplitDivider>> = (0..panes.len().saturating_sub(1)).map(|i| SplitDivider::new(mtm, i, horizontal)).collect();
            for d in &dividers {
                area.addSubview(d);
            }
            let ring = ui::fill_box(mtm, NSRect::ZERO, None, CORNER + 2.0);
            ring.setHidden(true);
            area.addSubview_positioned_relativeTo(&ring, objc2_app_kit::NSWindowOrderingMode::Below, None);
            *self.ivars().split.ring.borrow_mut() = Some(ring);
            *self.ivars().split.dividers.borrow_mut() = dividers;
            *self.ivars().split.shown.borrow_mut() = panes;
        }
        self.refresh_toolbars();
        self.round_panes();
        self.layout_panes();
    }

    /// The pages' corners: square for one page filling the screen in full screen.
    pub(crate) fn round_panes(&self) {
        let shown = self.ivars().split.shown.borrow().clone();
        let radius = ebrowser_core::full_screen::page_corner_radius(self.full_screen(), self.sidebar_visible(), shown.len(), CORNER);
        let pages = self.ivars().pages.borrow();
        for id in &shown {
            if let Some(layer) = pages.get(id).and_then(|p| p.layer()) {
                layer.setCornerRadius(radius);
            }
        }
    }

    /// Nothing on screen.
    pub(crate) fn clear_panes(&self) {
        if let Some(area) = self.ivars().page_area.borrow().as_ref() {
            for sub in area.subviews().to_vec() {
                sub.removeFromSuperview();
            }
        }
        self.ivars().split.shown.borrow_mut().clear();
        self.ivars().split.dividers.borrow_mut().clear();
        *self.ivars().split.ring.borrow_mut() = None;
    }

    fn split_orientation(&self, tab: Id) -> SplitOrientation {
        self.with_doc(|d| d.split_containing(tab).and_then(|s| s.split()).map(|s| s.orientation)).unwrap_or_default()
    }

    /// The panes on screen with their stored shares.
    fn pane_layout(&self) -> Option<(PaneLayout, Option<Id>)> {
        let area = self.ivars().page_area.borrow().clone()?;
        let shown = self.ivars().split.shown.borrow().clone();
        let first = *shown.first()?;
        let (split, orientation, stored) = self.with_doc(|d| {
            let s = d.split_containing(first);
            (s.map(|s| s.id), s.and_then(|s| s.split()).map(|s| s.orientation).unwrap_or_default(), s.and_then(|s| s.split()).map(|s| s.width_factors.clone()).unwrap_or_default())
        });
        let factors = PaneLayout::normalized_factors(&shown, &stored);
        let size = area.bounds().size;
        let panes = shown.iter().map(|id| (*id, factors.get(id).copied().unwrap_or(0.0))).collect();
        let mut layout = PaneLayout::new(panes, orientation, size.width, size.height);
        layout.scale = area.window().map_or(2.0, |w| w.backingScaleFactor());
        Some((layout, split))
    }

    /// Puts the panes and dividers where the layout says, and rings the focused pane.
    pub(crate) fn layout_panes(&self) {
        let Some((layout, _)) = self.pane_layout() else { return };
        let result = layout.compute();
        let selected = self.ivars().selected.get();
        let several = layout.panes.len() > 1;
        let pages = self.ivars().pages.borrow();
        let area = self.ivars().page_area.borrow().clone();
        // A page in its own full screen is in WebKit's window until it is back: left alone.
        let here = |page: &&Retained<objc2_web_kit::WKWebView>| unsafe { page.superview() }.is_some_and(|s| area.as_deref() == Some(&*s));
        let radius = ebrowser_core::full_screen::page_corner_radius(self.full_screen(), self.sidebar_visible(), layout.panes.len(), CORNER);
        for (id, _) in &layout.panes {
            if let (Some(page), Some(f)) = (pages.get(id).filter(here), result.frames.get(id)) {
                // Under its bar, when the toolbar shows.
                page.setFrame(self.place_toolbar(*id, rect(f.x, f.y, f.width, f.height), radius));
            }
        }
        // The focused pane's ring: a fill just outside it, under the pages.
        let ring = self.ivars().split.ring.borrow().clone();
        let focused = selected.filter(|_| several).and_then(|s| result.frames.get(&s));
        match (ring, focused) {
            (Some(ring), Some(f)) => {
                ring.setFillColor(&ui::ns_color(ebrowser_core::palette::Rgba { a: 0.55, ..self.palette().text_primary }));
                ring.setFrame(rect(f.x - 2.0, f.y - 2.0, f.width + 4.0, f.height + 4.0));
                ring.setHidden(false);
            }
            (Some(ring), None) => ring.setHidden(true),
            _ => {}
        }
        for (divider, gap) in self.ivars().split.dividers.borrow().iter().zip(&result.gaps) {
            divider.setFrame(rect(gap.x, gap.y, gap.width, gap.height));
            if let Some(w) = divider.window() {
                w.invalidateCursorRectsForView(divider);
            }
        }
        self.place_find_bars();
    }

    // MARK: Dividers

    fn split_divider_began(&self, index: usize, start: f64) {
        let Some((layout, _)) = self.pane_layout() else { return };
        *self.ivars().split.drag.borrow_mut() = Some((index, start, layout.panes));
    }

    fn split_divider_moved(&self, at: f64) {
        let Some((index, start, panes)) = self.ivars().split.drag.borrow().clone() else { return };
        let Some((mut layout, Some(split))) = self.pane_layout() else { return };
        layout.panes = panes;
        let (factors, _) = layout.dragging(index, at - start);
        self.with_doc(|d| d.set_split_width_factors(split, factors));
        self.layout_panes();
    }

    fn split_divider_ended(&self) {
        if self.ivars().split.drag.borrow_mut().take().is_some() {
            self.save();
        }
    }

    // MARK: Focus

    /// Watches clicks in the window: one in another pane focuses it.
    pub(crate) fn watch_pane_clicks(&self) {
        let block = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
            let e = unsafe { event.as_ref() };
            if let Some(app) = MainThreadMarker::new().and_then(app_delegate) {
                app.pane_clicked(e);
            }
            event.as_ptr()
        });
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown, &block) };
        *self.ivars().split.monitor.borrow_mut() = monitor;
    }

    fn pane_clicked(&self, event: &NSEvent) {
        if event.window(self.mtm()).as_deref() == self.ivars().window.borrow().as_deref() {
            self.note_click(event.locationInWindow());
        }
        let shown = self.ivars().split.shown.borrow().clone();
        if shown.len() < 2 {
            return;
        }
        let Some(area) = self.ivars().page_area.borrow().clone() else { return };
        if event.window(self.mtm()).as_deref() != area.window().as_deref() {
            return;
        }
        // The view the click lands on: a card, the Peek, the command bar or the floating sidebar
        // over a pane takes its own click, and the pane is not focused under it.
        let Some(content) = area.window().and_then(|w| w.contentView()) else { return };
        let Some(target) = content.hitTest(event.locationInWindow()) else { return };
        let pages = self.ivars().pages.borrow().clone();
        let hit = shown.into_iter().find(|id| pages.get(id).is_some_and(|page| target.isDescendantOf(page)));
        if let Some(tab) = hit.filter(|t| Some(*t) != self.ivars().selected.get()) {
            self.select(tab);
        }
    }

    // MARK: Commands

    /// ⌃⇧=: the command bar, for a page in a new pane next to the tab shown.
    pub(crate) fn add_split_view(&self) {
        let Some(tab) = self.ivars().selected.get() else { return };
        if self.with_doc(|d| d.pane_tabs(tab).len()) >= self.pane_limit() {
            // A full split takes no more.
            objc2_app_kit::NSBeep();
            return;
        }
        self.open_command_bar(crate::command_bar::BarMode::Split);
    }

    /// A page chosen for a new pane.
    pub(crate) fn open_in_new_pane(&self, url: &str) {
        let Some(tab) = self.ivars().selected.get() else { return self.open_tab(url) };
        let limit = self.pane_limit();
        match self.with_doc(|d| d.add_pane(tab, url, limit, Timestamp::now())) {
            Some(pane) => {
                self.save();
                self.select(pane);
            }
            None => self.open_tab(url),
        }
    }

    /// An open tab chosen for a new pane: it joins the tab shown.
    pub(crate) fn join_split(&self, other: Id) {
        let Some(tab) = self.ivars().selected.get() else { return self.select(other) };
        let limit = self.pane_limit();
        if tab == other || self.with_doc(|d| d.create_split(&[tab, other], Some(tab), false, limit, Timestamp::now())).is_none() {
            return self.select(other);
        }
        self.save();
        // A pinned tab's page joins as a copy: show the pane that holds it.
        let pane = self.with_doc(|d| {
            d.pane_tabs(tab).into_iter().find(|p| *p == other || d.item(*p).and_then(|i| i.tab()).and_then(|t| t.active_tab_before_creation_id) == Some(other))
        });
        self.select(pane.unwrap_or(other));
    }

    /// The row's "Open in Split View": `other` beside the tab shown.
    pub(crate) fn open_row_in_split(&self, other: Id) {
        self.join_split(other);
    }

    /// ⌃⇧-: the focused pane closes; the split shows on without it.
    pub(crate) fn close_split_pane(&self) {
        let Some(tab) = self.ivars().selected.get() else { return };
        if self.with_doc(|d| d.split_containing(tab).is_some()) {
            self.close(tab);
        }
    }

    /// Takes `tab` out of its split; it stays shown, alone.
    pub(crate) fn separate_from_split(&self, tab: Id) {
        if self.with_doc(|d| d.separate_from_split(tab)) {
            self.save();
            self.select(tab);
        }
    }

    pub(crate) fn separate_all(&self, tab: Id) {
        let Some(split) = self.with_doc(|d| d.split_containing(tab).map(|s| s.id)) else { return };
        self.with_doc(|d| d.separate_all(split));
        self.save();
        self.select(tab);
    }

    pub(crate) fn flip_split(&self, tab: Id) {
        let Some(split) = self.with_doc(|d| d.split_containing(tab).map(|s| s.id)) else { return };
        self.with_doc(|d| d.flip_split_orientation(split));
        self.save();
        // The dividers turn with it.
        self.ivars().split.shown.borrow_mut().clear();
        self.select(tab);
    }

    /// The next or previous pane of the split shown, round.
    pub(crate) fn step_split_pane(&self, by: isize) {
        let shown = self.ivars().split.shown.borrow().clone();
        let Some(i) = self.ivars().selected.get().and_then(|t| shown.iter().position(|s| *s == t)) else { return };
        if shown.len() > 1 {
            let next = (i as isize + by).rem_euclid(shown.len() as isize) as usize;
            self.select(shown[next]);
        }
    }

    /// "Expand Current Split": the focused pane takes the room, the others their minimum.
    pub(crate) fn expand_split_pane(&self) {
        let Some(tab) = self.ivars().selected.get() else { return };
        let Some((split, panes)) = self.with_doc(|d| d.split_containing(tab).map(|s| (s.id, s.children.clone()))) else { return };
        let factors: BTreeMap<Id, f64> = PaneLayout::expanding(tab, &panes);
        self.with_doc(|d| d.set_split_width_factors(split, factors));
        self.save();
        self.layout_panes();
    }
}
