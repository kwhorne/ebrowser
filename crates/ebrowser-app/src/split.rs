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
use ebrowser_core::split_layouts::{Arranged, Divider, GridLayout, StackLayout, arranged_panes};
use ebrowser_core::{Id, Timestamp};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSCursor, NSEvent, NSEventMask, NSEventType, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use crate::AppDelegate;
use crate::ui::{self, rect};

/// Arc's pane corners.
pub(crate) const CORNER: f64 = 10.0;

/// How a split's panes sit: one row or column, stacks, or a grid.
#[derive(Clone)]
pub(crate) enum Shape {
    Panes(PaneLayout),
    Stacks(StackLayout),
    Grid(GridLayout),
}

impl Shape {
    pub(crate) fn arranged(&self) -> Arranged {
        match self {
            Shape::Panes(l) => arranged_panes(l),
            Shape::Stacks(l) => l.compute(),
            Shape::Grid(l) => l.compute(),
        }
    }

    fn ids(&self) -> Vec<Id> {
        match self {
            Shape::Panes(l) => l.panes.iter().map(|(id, _)| *id).collect(),
            Shape::Stacks(l) => l.stacks.order(),
            Shape::Grid(l) => l.ids.clone(),
        }
    }
}

/// A divider drag: which divider, where it began and the shape then.
type DividerDrag = (Divider, f64, Shape);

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

        // A link dragged over the area itself (the drop region, the gaps, a pane's bar) goes where
        // one over a page goes (Cra's ShellView).
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> objc2_app_kit::NSDragOperation {
            app_delegate(self.mtm()).and_then(|app| app.page_drag_updated(self, info)).unwrap_or(objc2_app_kit::NSDragOperation::None)
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> objc2_app_kit::NSDragOperation {
            app_delegate(self.mtm()).and_then(|app| app.page_drag_updated(self, info)).unwrap_or(objc2_app_kit::NSDragOperation::None)
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _info: Option<&objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>>) {
            if let Some(app) = app_delegate(self.mtm()) {
                app.page_drag_exited();
            }
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare_for_drag(&self, _info: &objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> bool {
            true
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, info: &objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> bool {
            app_delegate(self.mtm()).is_some_and(|app| app.page_drag_perform(info))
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

    /// The dividers and the focus ring hidden while the panes move aside for a drop, or back
    /// (the ring then shows again as the panes are laid out).
    pub(crate) fn hide_split_chrome(&self, hidden: bool) {
        for d in self.ivars().split.dividers.borrow().iter() {
            d.setHidden(hidden);
        }
        if hidden && let Some(ring) = self.ivars().split.ring.borrow().as_ref() {
            ring.setHidden(true);
        }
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

    /// The panes on screen as they sit: stacks with Links ▸ "Stack panes in a split" on and a
    /// split stacked, a grid with "Show four panes as a grid" on and four or more, else a row or
    /// a column with their stored shares.
    pub(crate) fn pane_shape(&self) -> Option<(Shape, Option<Id>)> {
        let area = self.ivars().page_area.borrow().clone()?;
        let shown = self.ivars().split.shown.borrow().clone();
        let first = *shown.first()?;
        let (split, data) = self.with_doc(|d| {
            let s = d.split_containing(first);
            (s.map(|s| s.id), s.and_then(|s| s.split()).cloned())
        });
        let data = data.unwrap_or_default();
        let size = area.bounds().size;
        let scale = area.window().map_or(2.0, |w| w.backingScaleFactor());
        let (stacks_on, grid_on) = {
            let s = self.ivars().settings.borrow();
            (s.split_stacks, s.split_grid)
        };
        if stacks_on && let Some(stacks) = data.stacks.as_ref().map(|st| st.pruned(&shown)).filter(|st| st.is_stacked()) {
            let mut l = StackLayout::new(&shown, &stacks, data.orientation, size.width, size.height);
            l.scale = scale;
            return Some((Shape::Stacks(l), split));
        }
        if GridLayout::applies(shown.len(), grid_on) {
            let mut l = GridLayout::new(&shown, data.orientation, size.width, size.height, data.grid.clone().unwrap_or_default());
            l.scale = scale;
            return Some((Shape::Grid(l), split));
        }
        let factors = PaneLayout::normalized_factors(&shown, &data.width_factors);
        let panes = shown.iter().map(|id| (*id, factors.get(id).copied().unwrap_or(0.0))).collect();
        let mut layout = PaneLayout::new(panes, data.orientation, size.width, size.height);
        layout.scale = scale;
        Some((Shape::Panes(layout), split))
    }

    /// Puts the panes and dividers where the layout says, and rings the focused pane.
    pub(crate) fn layout_panes(&self) {
        let Some((shape, _)) = self.pane_shape() else { return };
        let arranged = shape.arranged();
        let result = &arranged.layout;
        let ids = shape.ids();
        let selected = self.ivars().selected.get();
        let several = ids.len() > 1;
        let pages = self.ivars().pages.borrow();
        let area = self.ivars().page_area.borrow().clone();
        // A page in its own full screen is in WebKit's window until it is back: left alone.
        let here = |page: &&Retained<objc2_web_kit::WKWebView>| unsafe { page.superview() }.is_some_and(|s| area.as_deref() == Some(&*s));
        let radius = ebrowser_core::full_screen::page_corner_radius(self.full_screen(), self.sidebar_visible(), ids.len(), CORNER);
        for id in &ids {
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
        // A stack or a grid has dividers of its own: as many as it has gaps, each knowing its way.
        self.match_dividers(&arranged);
        for (divider, gap) in self.ivars().split.dividers.borrow().iter().zip(&result.gaps) {
            divider.setFrame(rect(gap.x, gap.y, gap.width, gap.height));
            if let Some(w) = divider.window() {
                w.invalidateCursorRectsForView(divider);
            }
        }
        self.place_find_bars();
    }

    // MARK: Dividers

    /// One divider view per gap, each with its index and the way it moves.
    fn match_dividers(&self, arranged: &Arranged) {
        let Some(area) = self.ivars().page_area.borrow().clone() else { return };
        let mut dividers = self.ivars().split.dividers.borrow_mut();
        let wanted: Vec<(usize, bool)> = arranged.dividers.iter().enumerate().map(|(i, d)| (i, d.axis == SplitOrientation::Horizontal)).collect();
        let have: Vec<(usize, bool)> = dividers.iter().map(|d| d.ivars().get()).collect();
        if have == wanted {
            return;
        }
        for d in dividers.drain(..) {
            d.removeFromSuperview();
        }
        let mtm = self.mtm();
        for (i, horizontal) in wanted {
            let d = SplitDivider::new(mtm, i, horizontal);
            area.addSubview(&d);
            dividers.push(d);
        }
    }

    fn split_divider_began(&self, index: usize, start: f64) {
        let Some((shape, _)) = self.pane_shape() else { return };
        let Some(divider) = shape.arranged().dividers.get(index).copied() else { return };
        *self.ivars().split.drag.borrow_mut() = Some((divider, start, shape));
    }

    fn split_divider_moved(&self, at: f64) {
        let Some((divider, start, shape)) = self.ivars().split.drag.borrow().clone() else { return };
        let Some((_, Some(split))) = self.pane_shape() else { return };
        let delta = at - start;
        match shape {
            Shape::Panes(layout) => {
                let (factors, _) = layout.dragging(divider.index, delta);
                self.with_doc(|d| d.set_split_width_factors(split, factors));
            }
            Shape::Stacks(layout) => {
                let (stacks, _) = layout.dragging(divider, delta);
                self.with_doc(|d| d.set_split_stacks(split, Some(stacks)));
            }
            Shape::Grid(layout) => {
                let (grid, _) = layout.dragging(divider, delta);
                self.with_doc(|d| d.set_split_grid(split, Some(grid)));
            }
        }
        self.layout_panes();
    }

    fn split_divider_ended(&self) {
        if self.ivars().split.drag.borrow_mut().take().is_some() {
            self.save();
        }
    }

    /// Lays the split of `pane` out as `preset`, `pane` the big one.
    pub(crate) fn apply_split_layout(&self, pane: Id, preset: ebrowser_core::split_layouts::LayoutPreset) {
        let Some(split) = self.with_doc(|d| d.split_containing(pane).map(|s| s.id)) else { return };
        self.with_doc(|d| d.apply_split_preset(split, preset, Some(pane)));
        self.save();
        self.split_changed(pane);
    }

    /// `a` and `b` trade places, keeping the places' sizes.
    pub(crate) fn swap_panes(&self, a: Id, b: Id) {
        if self.with_doc(|d| d.swap_panes(a, b)) {
            self.save();
            self.split_changed(a);
        }
    }

    /// The split of `pane` changed its order or shape: shown again, the sidebar's row too.
    fn split_changed(&self, pane: Id) {
        if self.ivars().split.shown.borrow().contains(&pane) {
            // Its panes in their new order.
            self.ivars().split.shown.borrow_mut().clear();
            if let Some(tab) = self.ivars().selected.get() {
                self.show_panes(tab);
            }
        }
        self.reload_sidebar();
    }

    // MARK: Focus

    /// Watches clicks in the window: one in another pane focuses it.
    pub(crate) fn watch_pane_clicks(&self) {
        let block = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
            let e = unsafe { event.as_ref() };
            if let Some(app) = MainThreadMarker::new().and_then(app_delegate)
                && app.pane_clicked(e)
            {
                return std::ptr::null_mut();
            }
            event.as_ptr()
        });
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown, &block) };
        *self.ivars().split.monitor.borrow_mut() = monitor;
    }

    /// True: the press was taken (a pane dragged by its bar).
    fn pane_clicked(&self, event: &NSEvent) -> bool {
        if event.window(self.mtm()).as_deref() == self.ivars().window.borrow().as_deref() {
            self.note_click(event.locationInWindow());
        }
        let shown = self.ivars().split.shown.borrow().clone();
        if shown.len() < 2 {
            return false;
        }
        let Some(area) = self.ivars().page_area.borrow().clone() else { return false };
        if event.window(self.mtm()).as_deref() != area.window().as_deref() {
            return false;
        }
        // The view the click lands on: a card, the Peek, the command bar or the floating sidebar
        // over a pane takes its own click, and the pane is not focused under it.
        let Some(content) = area.window().and_then(|w| w.contentView()) else { return false };
        let Some(target) = content.hitTest(event.locationInWindow()) else { return false };
        // A pane's bar, off its buttons: dragged onto another pane, the two trade places.
        if let Some(pane) = self.pane_of_bar(&target).filter(|p| shown.contains(p)) {
            self.drag_pane(pane, event, &area, &target);
            return true;
        }
        let pages = self.ivars().pages.borrow().clone();
        let hit = shown.into_iter().find(|id| pages.get(id).is_some_and(|page| target.isDescendantOf(page)));
        if let Some(tab) = hit.filter(|t| Some(*t) != self.ivars().selected.get()) {
            self.select(tab);
        }
        false
    }

    /// Cra's SplitDropRegionView: an empty pane where a dragged tab or pane would land, the
    /// window's ground showing through, a faint edge and, with a label, a pill saying where the
    /// page goes ("Add Bottom Split"). It takes no clicks.
    pub(crate) fn drop_region(&self, frame: NSRect, text: Option<&str>) -> Retained<objc2_app_kit::NSBox> {
        let mtm = self.mtm();
        let p = self.palette();
        let edge = if p.is_dark { ebrowser_core::palette::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 0.10 } } else { ebrowser_core::palette::Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.08 } };
        let region = ui::fill_box(mtm, frame, Some(ebrowser_core::palette::Rgba { a: 1.0, ..p.ground }), CORNER);
        region.setBorderWidth(1.0);
        region.setBorderColor(&ui::ns_color(edge));
        if let (Some(text), Some(content)) = (text, region.contentView()) {
            let font = objc2_app_kit::NSFont::systemFontOfSize_weight(13.0, unsafe { objc2_app_kit::NSFontWeightMedium });
            let ink = if p.is_dark { ebrowser_core::palette::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 } } else { ebrowser_core::palette::Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 } };
            let label = ui::label(mtm, text, &font, &ui::ns_color(ink));
            label.setAlignment(objc2_app_kit::NSTextAlignment::Center);
            let size = label.fittingSize();
            let (h, w) = ((size.height + 12.0).ceil(), (frame.size.width - 16.0).min(size.width.ceil() + 26.0));
            // Hidden while the region is too small to hold it.
            if w >= 60.0 && frame.size.height >= h + 8.0 {
                let fill = if p.is_dark { ebrowser_core::palette::Rgba { r: 0.22, g: 0.22, b: 0.22, a: 0.92 } } else { ebrowser_core::palette::Rgba { r: 1.0, g: 1.0, b: 1.0, a: 0.92 } };
                let pill = ui::fill_box(mtm, rect(((frame.size.width - w) / 2.0).round(), ((frame.size.height - h) / 2.0).round(), w, h), Some(fill), h / 2.0);
                label.setFrame(rect(12.0, (h - size.height) / 2.0, w - 24.0, size.height));
                if let Some(pc) = pill.contentView() {
                    pc.addSubview(&label);
                }
                content.addSubview(&pill);
            }
        }
        region
    }

    /// A pane's bar pressed: moved past a few points it carries the pane, and each time the
    /// pointer crosses into another pane the two trade places at once, so the dragged pane lands
    /// under the pointer (Cra's movePane, SplitPaneSwap). A press that never moved focuses it.
    fn drag_pane(&self, pane: Id, event: &NSEvent, area: &NSView, pressed: &NSView) {
        use ebrowser_core::split_layouts::{SWAP_DRAG_THRESHOLD, swap_target};
        let Some(window) = area.window() else { return };
        let start = event.locationInWindow();
        let mask = NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
        let mut moved = false;
        loop {
            let next = crate::drag::next_event(&window, mask);
            let released = next.as_ref().is_some_and(|e| e.r#type() == NSEventType::LeftMouseUp) || (next.is_none() && crate::drag::left_button_up());
            let at = window.mouseLocationOutsideOfEventStream();
            if !moved && (at.x - start.x).hypot(at.y - start.y) > SWAP_DRAG_THRESHOLD {
                moved = true;
                NSCursor::closedHandCursor().set();
            }
            if moved {
                let p = area.convertPoint_fromView(at, None);
                let frames = self.pane_shape().map(|(s, _)| s.arranged().layout.frames).unwrap_or_default();
                if let Some(other) = swap_target((p.x, p.y), pane, &frames) {
                    self.swap_panes(pane, other);
                }
            }
            if released {
                break;
            }
        }
        NSCursor::arrowCursor().set();
        if moved {
            return;
        }
        if let Some(button) = pressed.downcast_ref::<objc2_app_kit::NSButton>() {
            // The address's own click: the command bar on its page.
            unsafe { button.performClick(None) };
        } else if event.clickCount() == 2 {
            if let Some(window) = area.window() {
                crate::toolbar::title_double_click(&window);
            }
        } else if Some(pane) != self.ivars().selected.get() {
            self.select(pane);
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

    /// A link opened in Split View beside `tab`'s page; a full split opens it as a tab instead.
    pub(crate) fn open_link_in_pane(&self, tab: Id, url: &str) {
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
