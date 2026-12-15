//! Dragging in the sidebar: rows and tiles are picked up and dropped where Cra's rules say
//! (`ebrowser_core::drag`), with the insertion line, a folder lit up to take the row, the row
//! floating under the pointer, the list scrolling at its ends and the next space paged to at the
//! sidebar's edge; a row dropped on a space in the dock goes to the top of its Today. And the
//! sidebar's edge, dragged to resize it as Arc does.
//!
//! The drag is tracked in place (mouse down to mouse up), inside the window only: nothing is put
//! on the pasteboard, and as in Cra a row offers nothing to other apps. ⌥ held as it is let go
//! copies a tab instead of moving it. A link, text or a file dragged in from another app or a
//! page opens as a new tab where it is let go (Cra's `SidebarLinkDrop`).

use std::cell::RefCell;
use std::time::Instant;

use ebrowser_core::{Id, Timestamp};

use ebrowser_core::link_drop;
use objc2_app_kit::NSDraggingInfo;
use ebrowser_core::drag::{DropPointer, DropTarget, Frame, HitRow, ResizeOutcome, Sections, SidebarEdgeDrag, SidebarResize, width};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSButton, NSControl, NSCursor, NSEvent, NSEventMask, NSEventTrackingRunLoopMode, NSEventType, NSFont,
    NSFontWeightSemibold, NSView, NSWindow,
};
use objc2_foundation::{NSDate, NSPoint, NSRect, NSString};

use crate::AppDelegate;
use crate::sidebar::{INDENT, ROW_HEIGHT};
use crate::ui::{self, fill_box, rect};

/// How far the pointer moves before a press becomes a drag.
const DRAG_START: f64 = 4.0;
/// The floating row's middle sits this far above the pointer (Cra's `SidebarDragGap.lift`).
const LIFT: f64 = 9.0;
/// The list scrolls while the pointer is this close to its top or bottom, up to this fast at the
/// very edge (Cra's `DragAutoscroller`).
const SCROLL_BAND: f64 = 48.0;
const SCROLL_SPEED: f64 = 900.0;
/// The resize handle's width, centred on the sidebar's edge.
const HANDLE: f64 = 6.0;

/// The sidebar as laid out for drops, rebuilt with it.
#[derive(Default)]
pub struct DragLayout {
    pub rows: Vec<HitRow>,
    pub sections: Option<Sections>,
    /// The favorites container and each tile's item and frame, in the list's coordinates.
    pub favorites: Option<Id>,
    pub tiles: Vec<(Id, NSRect)>,
}

/// A row being dragged.
struct Dragging {
    item: Id,
    title: String,
    /// The row's tab was the one shown.
    was_selected: bool,
    edge: SidebarEdgeDrag,
    started: Instant,
    last_tick: Instant,
    target: Option<DropTarget>,
    /// A space in the dock it would go to.
    to_space: Option<Id>,
    /// The rest on a tab's middle before a drop there splits.
    hold: ebrowser_core::split::SplitHold,
    /// The line, folder fill and floating row drawn for it.
    marks: Vec<Retained<NSView>>,
    /// With folders on cards: where the list is opened for the drop (the line's y), and each row
    /// moved down for it with where it was (Cra's SidebarDragGap, Dia 1.60).
    gap: Option<f64>,
    moved: Vec<(Retained<NSView>, f64)>,
    /// Over the page: what letting go there does (Cra's SplitDropProposal), and its mark.
    page: Option<ebrowser_core::split_layouts::DropTarget>,
}

/// A drag of the sidebar's edge.
struct Resizing {
    resize: SidebarResize,
    start_x: f64,
    last_x: f64,
    last_time: Instant,
    width: f64,
    /// The width when the drag began, kept when the sidebar is dragged away.
    start_width: f64,
}

#[derive(Default)]
pub struct DragIvars {
    pub layout: RefCell<DragLayout>,
    /// The time a split's rest is counted on.
    clock: ClockStart,
    dragging: RefCell<Option<Dragging>>,
    resizing: RefCell<Option<Resizing>>,
    pub handle: RefCell<Option<Retained<ResizeHandle>>>,
    /// A link dragged in from outside: where it would open, and the marks drawn for it.
    link: RefCell<Option<LinkDrag>>,
    /// The page drop shown: its target and its region (or ring) over the panes.
    page_preview: RefCell<Option<(PageTarget, Retained<NSView>)>>,
    /// Counts the page drag's updates: an exit takes the region away only if none came after it.
    page_turn: std::cell::Cell<u64>,
}

/// Where a link dragged in would open, and the marks drawn for it.
type LinkDrag = (Option<DropTarget>, Vec<Retained<NSView>>);

/// Where a drop on the page goes among the panes.
pub(crate) type PageTarget = ebrowser_core::split_layouts::DropTarget;

/// The pasteboard types a link dragged in comes as.
const URL_TYPE: &str = "public.url";
const URL_NAME_TYPE: &str = "public.url-name";
const TEXT_TYPE: &str = "public.utf8-plain-text";
const FILE_TYPE: &str = "public.file-url";

/// The sidebar takes links, text and files dragged in.
pub(crate) fn accept_links(view: &NSView) {
    let types: Vec<Retained<NSString>> = [URL_TYPE, URL_NAME_TYPE, TEXT_TYPE, FILE_TYPE].iter().map(|t| NSString::from_str(t)).collect();
    view.registerForDraggedTypes(&objc2_foundation::NSArray::from_retained_slice(&types));
}

/// When the app started: a monotonic clock for the drag's timings.
pub struct ClockStart(Instant);

impl Default for ClockStart {
    fn default() -> Self {
        ClockStart(Instant::now())
    }
}

impl ClockStart {
    fn elapsed(&self) -> std::time::Duration {
        self.0.elapsed()
    }
}

pub(crate) fn app_delegate(mtm: MainThreadMarker) -> Option<Retained<AppDelegate>> {
    let delegate = NSApplication::sharedApplication(mtm).delegate()?;
    let any: &AnyObject = ProtocolObject::as_ref(&*delegate);
    let app: &AppDelegate = any.downcast_ref::<AppDelegate>()?;
    Some(app.retain())
}

/// The next mouse event of a press, or None after a 60th of a second without one.
pub(crate) fn next_event(window: &NSWindow, mask: NSEventMask) -> Option<Retained<NSEvent>> {
    let until = NSDate::dateWithTimeIntervalSinceNow(1.0 / 60.0);
    unsafe { window.nextEventMatchingMask_untilDate_inMode_dequeue(mask, Some(&until), NSEventTrackingRunLoopMode, true) }
}

/// A press whose mouse-up never came (⌘Tab, Mission Control): the left button is up anyway.
pub(crate) fn left_button_up() -> bool {
    NSEvent::pressedMouseButtons() & 1 == 0
}

define_class!(
    /// A sidebar row or tile: a click opens it, a press moved a few points picks it up.
    #[unsafe(super(NSButton, NSControl, NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBDragButton"]
    pub struct DragButton;

    impl DragButton {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let mtm = self.mtm();
            let (Some(window), Some(app)) = (self.window(), app_delegate(mtm)) else {
                unsafe { msg_send![super(self), mouseDown: event] }
                return;
            };
            // The sidebar may be rebuilt while the press lasts, taking this row out: it stays
            // alive until the press ends, and the row it picks up is the one pressed.
            let _alive = self.retain();
            let row = crate::sidebar::RowTarget::of(self);
            let start = event.locationInWindow();
            let mask = NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp | NSEventMask::KeyDown;
            let mut dragging = false;
            self.highlight(true);
            loop {
                let event = next_event(&window, mask);
                let point = window.mouseLocationOutsideOfEventStream();
                let released = event.is_none() && left_button_up();
                match event.as_ref().map(|e| e.r#type()) {
                    _ if released => {
                        // The mouse-up was lost: put down where the pointer is, without a click.
                        self.highlight(false);
                        if dragging {
                            app.sidebar_drag_ended(point, false);
                        }
                        return;
                    }
                    Some(NSEventType::LeftMouseUp) => {
                        self.highlight(false);
                        if dragging {
                            app.sidebar_drag_ended(point, false);
                        } else if self.contains_window_point(point) {
                            // A press that never moved: the button's click.
                            if let (Some(action), target) = (self.action(), self.target()) {
                                unsafe { self.sendAction_to(Some(action), target.as_deref()) };
                            }
                        }
                        return;
                    }
                    Some(NSEventType::KeyDown) if event.as_ref().is_some_and(|e| e.keyCode() == 53) => {
                        // Esc: the row goes back where it was.
                        self.highlight(false);
                        if dragging {
                            app.sidebar_drag_ended(point, true);
                        }
                        return;
                    }
                    _ => {}
                }
                if !dragging && (point.x - start.x).hypot(point.y - start.y) > DRAG_START {
                    self.highlight(false);
                    dragging = app.sidebar_drag_began(row);
                }
                if dragging {
                    app.sidebar_drag_moved(point);
                }
            }
        }
    }
);

impl DragButton {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, 10.0, 10.0)] }
    }

    fn contains_window_point(&self, point: NSPoint) -> bool {
        let p = self.convertPoint_fromView(point, None);
        let b = self.bounds();
        p.x >= 0.0 && p.y >= 0.0 && p.x <= b.size.width && p.y <= b.size.height
    }
}

define_class!(
    /// The sidebar's edge: dragged, it resizes the sidebar; a double click gives Arc's width.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBResizeHandle"]
    pub struct ResizeHandle;

    impl ResizeHandle {
        #[unsafe(method(resetCursorRects))]
        fn reset_cursor_rects(&self) {
            // The newer column cursor needs macOS 15; this one shows the same on every macOS.
            #[allow(deprecated)]
            let cursor = NSCursor::resizeLeftRightCursor();
            self.addCursorRect_cursor(self.bounds(), &cursor);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let mtm = self.mtm();
            let (Some(window), Some(app)) = (self.window(), app_delegate(mtm)) else { return };
            if event.clickCount() == 2 {
                app.sidebar_resize_to(SidebarResize::DOUBLE_CLICK_WIDTH, true);
                return;
            }
            if !app.sidebar_resize_began(event.locationInWindow().x) {
                return;
            }
            let _alive = self.retain();
            let mask = NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
            loop {
                let event = next_event(&window, mask);
                let point = window.mouseLocationOutsideOfEventStream();
                if event.as_ref().is_some_and(|e| e.r#type() == NSEventType::LeftMouseUp) || (event.is_none() && left_button_up()) {
                    app.sidebar_resize_ended();
                    return;
                }
                if event.is_some() {
                    app.sidebar_resize_moved(point.x);
                }
            }
        }
    }
);

impl ResizeHandle {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

/// A sidebar row or tile button that can be dragged, styled as `ui::row_button`.
pub fn drag_button(
    mtm: MainThreadMarker,
    title: &str,
    icon: Option<&str>,
    color: ebrowser_core::palette::Rgba,
    font: &NSFont,
    target: &AnyObject,
    action: objc2::runtime::Sel,
) -> Retained<NSButton> {
    let button = DragButton::new(mtm);
    let button: Retained<NSButton> = button.into_super();
    button.setTitle(&NSString::from_str(title));
    unsafe {
        button.setTarget(Some(target));
        button.setAction(Some(action));
    }
    ui::style_row_button(&button, title, icon, color, font);
    button
}

impl AppDelegate {
    /// The frame where the handle for a sidebar `width` wide goes, in the window's content.
    fn handle_frame(&self, width: f64) -> Option<NSRect> {
        let window = self.ivars().window.borrow().clone()?;
        let bounds = window.contentView()?.bounds();
        let (w, h) = (bounds.size.width, bounds.size.height);
        let r = if self.sidebar_visible() {
            rect(width - HANDLE / 2.0, 0.0, HANDLE, (h - crate::TITLEBAR_INSET).max(0.0))
        } else {
            // Out over the page: on the floating sidebar's own edge, inside its margin.
            let m = ebrowser_core::floating::geometry::MARGIN;
            rect(m + width - HANDLE / 2.0, m, HANDLE, (h - 2.0 * m - crate::TITLEBAR_INSET).max(0.0))
        };
        Some(self.on_side(r, w))
    }

    /// Puts the resize handle on the sidebar's edge.
    pub(crate) fn add_resize_handle(&self, width: f64) {
        let Some(window) = self.ivars().window.borrow().clone() else { return };
        let (Some(content), Some(frame)) = (window.contentView(), self.handle_frame(width)) else { return };
        let handle = ResizeHandle::new(self.mtm(), frame);
        handle.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
        content.addSubview(&handle);
        handle.setHidden(!self.sidebar_visible());
        *self.ivars().drag.handle.borrow_mut() = Some(handle);
    }

    pub(crate) fn place_resize_handle(&self, width: f64) {
        let frame = self.handle_frame(width);
        if let (Some(handle), Some(frame)) = (self.ivars().drag.handle.borrow().as_ref(), frame) {
            let mask = if self.sidebar_on_right() {
                objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewMinXMargin
            } else {
                objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable
            };
            handle.setAutoresizingMask(mask);
            handle.setFrame(frame);
            if let Some(w) = handle.window() {
                w.invalidateCursorRectsForView(handle);
            }
        }
    }

    // MARK: Resizing

    /// The sidebar's edge is held.
    pub(crate) fn is_resizing_sidebar(&self) -> bool {
        self.ivars().drag.resizing.borrow().is_some()
    }

    fn sidebar_resize_began(&self, x: f64) -> bool {
        // The Library keeps its own width.
        if self.library_page().is_some() {
            return false;
        }
        let width = self.tab_sidebar_width();
        *self.ivars().drag.resizing.borrow_mut() =
            Some(Resizing { resize: SidebarResize::new(width), start_x: x, last_x: x, last_time: Instant::now(), width, start_width: width });
        true
    }

    fn sidebar_resize_moved(&self, x: f64) {
        let width = {
            let mut resizing = self.ivars().drag.resizing.borrow_mut();
            let Some(r) = resizing.as_mut() else { return };
            let now = Instant::now();
            let dt = now.duration_since(r.last_time).as_secs_f64().max(1.0 / 240.0);
            // On the right the sidebar widens as the pointer goes left (Cra's place(dx:)).
            let sign = if self.sidebar_on_right() { -1.0 } else { 1.0 };
            let speed = sign * (x - r.last_x) / dt;
            r.last_x = x;
            r.last_time = now;
            match r.resize.update(sign * (x - r.start_x), speed) {
                ResizeOutcome::Width(w) => {
                    r.width = w;
                    Some(w)
                }
                ResizeOutcome::Hidden => None,
            }
        };
        match width {
            Some(width) => self.sidebar_resize_to(width, false),
            // Under Arc's hiding width a docked sidebar goes, at the width it had; one already out
            // over the page stays at the narrowest.
            None if !self.sidebar_visible() => self.sidebar_resize_to(width::clamped(0.0), false),
            None => {
                let Some(r) = self.ivars().drag.resizing.borrow_mut().take() else { return };
                self.sidebar_resize_to(r.start_width, true);
                self.hide_sidebar_by_drag();
            }
        }
    }

    fn sidebar_resize_ended(&self) {
        let Some(r) = self.ivars().drag.resizing.borrow_mut().take() else { return };
        self.sidebar_resize_to(r.width, true);
    }

    /// The sidebar `width` wide now; `keep` saves it to windows.json.
    fn sidebar_resize_to(&self, width: f64, keep: bool) {
        if self.library_page().is_some() {
            return;
        }
        let width = width::clamped(width);
        self.set_sidebar_width(width);
        self.place_resize_handle(width);
        self.reload_sidebar();
        if keep {
            self.ivars().prefs.borrow_mut().sidebar_width = width;
            self.save_windows();
        }
    }

    // MARK: Dragging rows

    pub(crate) fn is_dragging_row(&self) -> bool {
        self.ivars().drag.dragging.borrow().is_some()
    }

    /// A press on the row or tile marked `row` moved: picks it up. False for what cannot move.
    fn sidebar_drag_began(&self, row: Option<crate::sidebar::RowTarget>) -> bool {
        let Some(crate::sidebar::RowTarget::Item(item)) = row else { return false };
        if self.with_doc(|d| d.item(item).is_none()) {
            return false;
        }
        let selected = self.ivars().selected.get();
        let (title, was_selected) =
            self.with_doc(|d| (d.item(item).map(|i| i.display_title()).unwrap_or_default(), selected.is_some() && d.tab_for_row(item) == selected));
        let now = Instant::now();
        *self.ivars().drag.dragging.borrow_mut() = Some(Dragging {
            item,
            title,
            was_selected,
            edge: SidebarEdgeDrag::default(),
            started: now,
            last_tick: now,
            target: None,
            to_space: None,
            hold: Default::default(),
            marks: Vec::new(),
                gap: None,
                moved: Vec::new(),
                page: None,
        });
        self.dim_dragged_row();
        true
    }

    /// The dragged row's own button, faded while it is away.
    pub(crate) fn dim_dragged_row(&self) {
        let Some(item) = self.ivars().drag.dragging.borrow().as_ref().map(|d| d.item) else { return };
        let Some(list) = self.ivars().sidebar_list.borrow().clone() else { return };
        // Every pick it carries fades with it.
        let marks: Vec<String> = self.picked_group(item).into_iter().map(|t| crate::sidebar::RowTarget::Item(t).mark()).collect();
        for view in list.subviews().iter() {
            if let Some(button) = view.downcast_ref::<NSButton>()
                && button.action() == Some(sel!(rowClicked:)) && crate::ui::mark_of(button).is_some_and(|m| marks.contains(&m)) {
                    button.setAlphaValue(0.35);
                }
        }
    }

    /// The pointer at `point` (window coordinates) while a row is dragged.
    fn sidebar_drag_moved(&self, point: NSPoint) {
        let Some(item) = self.ivars().drag.dragging.borrow().as_ref().map(|d| d.item) else { return };
        // ⌥ over a tab shows the copy cursor: letting go copies it.
        let option = NSEvent::modifierFlags_class().contains(objc2_app_kit::NSEventModifierFlags::Option);
        if option && self.with_doc(|d| d.item(item).is_some_and(|i| i.is_tab())) {
            NSCursor::dragCopyCursor().set();
        } else {
            NSCursor::arrowCursor().set();
        }
        self.autoscroll(point);
        self.page_at_edge(point);
        self.update_drop(point);
        self.update_page_drop(point);
    }

    /// A tab over the page: where it would go if let go there, marked over the panes. Arc opens
    /// a pane where the tab is let go, or the tab takes a pane's place; with Links ▸ "Stack panes
    /// in a split" on, a pane's top or bottom stacks it with that pane (Cra's SplitDropProposal).
    fn update_page_drop(&self, point: NSPoint) {
        let Some(item) = self.ivars().drag.dragging.borrow().as_ref().map(|d| d.item) else { return };
        let target = if self.with_doc(|d| d.item(item).is_some_and(|i| i.is_tab())) { self.page_drop_target(point, false, Some(item)) } else { None };
        if let Some(d) = self.ivars().drag.dragging.borrow_mut().as_mut() {
            d.page = target;
        }
        self.set_page_preview(target, true);
    }

    /// Where a tab (or, with `link`, a link) let go at `point` (window coordinates) would go in
    /// the panes on screen; None when the page keeps it.
    pub(crate) fn page_drop_target(&self, point: NSPoint, link: bool, item: Option<Id>) -> Option<PageTarget> {
        use ebrowser_core::split_layouts::propose;
        let area = self.ivars().page_area.borrow().clone()?;
        let shown = self.ivars().split.shown.borrow().clone();
        if shown.is_empty() || item.is_some_and(|i| shown.contains(&i)) {
            return None;
        }
        // Over the floating sidebar the drag is still the sidebar's.
        if self.ivars().sidebar.borrow().as_ref().is_some_and(|s| {
            let p = s.convertPoint_fromView(point, None);
            !s.isHidden() && s.bounds().size.width > 0.0 && p.x >= 0.0 && p.y >= 0.0 && p.x <= s.bounds().size.width && p.y <= s.bounds().size.height
        }) {
            return None;
        }
        let (shape, _) = self.pane_shape()?;
        let arranged = shape.arranged();
        let p = area.convertPoint_fromView(point, None);
        let size = area.bounds().size;
        let whole = ebrowser_core::split::Rect { x: 0.0, y: 0.0, width: size.width, height: size.height };
        let orientation = self.with_doc(|d| d.split_containing(shown[0]).and_then(|s| s.split()).map(|s| s.orientation)).unwrap_or_default();
        let (stacking, grid) = (self.ivars().settings.borrow().split_stacks, matches!(shape, crate::split::Shape::Grid(_)));
        let lines = match &shape {
            crate::split::Shape::Stacks(l) => Some(l.stacks.lines.clone()),
            _ => None,
        };
        let docked_left = self.sidebar_visible() && !self.sidebar_on_right();
        propose((p.x, p.y), &shown, &arranged.layout.frames, orientation, &whole, docked_left, link, self.pane_limit(), stacking && !grid, lines.as_deref())
    }

    /// The page drop's look, changed only when its target does: a new pane's place opened among the
    /// panes, which move aside for it (Cra's drop region), or the ring on a pane a drop would take
    /// or stack with. None takes it away; `restore` sends the panes back (not when a drop is about
    /// to lay them out anew).
    pub(crate) fn set_page_preview(&self, target: Option<PageTarget>, restore: bool) {
        use ebrowser_core::split_layouts::{drop_label, drop_mark, opened_frames};
        if self.ivars().drag.page_preview.borrow().as_ref().map(|(t, _)| *t) == target {
            return;
        }
        let old = self.ivars().drag.page_preview.borrow_mut().take();
        if let Some((old, mark)) = old {
            mark.removeFromSuperview();
            if restore && matches!(old, PageTarget::Insert { .. }) {
                self.slide_panes(None);
            }
        }
        let Some(target) = target else { return };
        let Some(area) = self.ivars().page_area.borrow().clone() else { return };
        let shown = self.ivars().split.shown.borrow().clone();
        let Some((shape, _)) = self.pane_shape() else { return };
        let arranged = shape.arranged();
        let size = area.bounds().size;
        let whole = ebrowser_core::split::Rect { x: 0.0, y: 0.0, width: size.width, height: size.height };
        let orientation = self.with_doc(|d| d.split_containing(shown[0]).and_then(|s| s.split()).map(|s| s.orientation)).unwrap_or_default();
        let stacking = self.ivars().settings.borrow().split_stacks;
        let r = match opened_frames(target, &shown, &arranged.layout.frames, &whole, ebrowser_core::split::PaneLayout::GAP) {
            Some((moved, region)) => {
                self.slide_panes(Some(&moved));
                region
            }
            None => match drop_mark(target, &shown, &arranged.layout.frames, &whole) {
                Some(r) => r,
                None => return,
            },
        };
        // Arc's region says nothing; with stacking on it says where the page goes, as Cra's does.
        let mark = self.drop_region(rect(r.x, r.y, r.width, r.height), stacking.then(|| drop_label(target, shown.len(), orientation)));
        area.addSubview_positioned_relativeTo(&mark, objc2_app_kit::NSWindowOrderingMode::Above, None);
        *self.ivars().drag.page_preview.borrow_mut() = Some((target, mark.into_super()));
    }

    /// The panes slide to `frames` (making room), or back to their places; the dividers and the
    /// focus ring hide while they are moved.
    fn slide_panes(&self, frames: Option<&std::collections::BTreeMap<Id, ebrowser_core::split::Rect>>) {
        let Some(frames) = frames else {
            self.hide_split_chrome(false);
            self.layout_panes();
            return;
        };
        self.hide_split_chrome(true);
        let radius = ebrowser_core::full_screen::page_corner_radius(self.full_screen(), self.sidebar_visible(), frames.len(), crate::split::CORNER);
        let moves: Vec<(Retained<NSView>, objc2_foundation::NSRect)> = frames
            .iter()
            .filter_map(|(id, f)| {
                let page = self.ivars().pages.borrow().get(id).cloned()?;
                let to = self.place_toolbar(*id, rect(f.x, f.y, f.width, f.height), radius);
                Some((page.into_super(), to))
            })
            .collect();
        let block = block2::RcBlock::new(move |ctx: std::ptr::NonNull<objc2_app_kit::NSAnimationContext>| {
            unsafe { ctx.as_ref() }.setDuration(0.2);
            for (v, to) in &moves {
                objc2_app_kit::NSAnimatablePropertyContainer::animator(&**v).setFrame(*to);
            }
        });
        objc2_app_kit::NSAnimationContext::runAnimationGroup(&block);
    }

    /// Scrolls the list while the pointer is near its top or bottom.
    fn autoscroll(&self, point: NSPoint) {
        let Some(scroll) = self.ivars().sidebar_scroll.borrow().clone() else { return };
        let dt = {
            let mut dragging = self.ivars().drag.dragging.borrow_mut();
            let Some(d) = dragging.as_mut() else { return };
            let now = Instant::now();
            let dt = now.duration_since(d.last_tick).as_secs_f64().min(0.05);
            d.last_tick = now;
            dt
        };
        let p = scroll.convertPoint_fromView(point, None);
        let size = scroll.frame().size;
        if p.x < 0.0 || p.x > size.width || p.y < 0.0 || p.y > size.height {
            return;
        }
        // NSScrollView is flipped (y counts down from its top); asked, not assumed.
        let (from_top, from_bottom) = if scroll.isFlipped() { (p.y, size.height - p.y) } else { (size.height - p.y, p.y) };
        let speed = if from_top < SCROLL_BAND {
            -SCROLL_SPEED * (1.0 - from_top / SCROLL_BAND)
        } else if from_bottom < SCROLL_BAND {
            SCROLL_SPEED * (1.0 - from_bottom / SCROLL_BAND)
        } else {
            return;
        };
        let clip = scroll.contentView();
        let mut bounds = clip.bounds();
        bounds.origin.y += speed * dt;
        let r = clip.constrainBoundsRect(bounds);
        if r.origin.y != clip.bounds().origin.y {
            clip.scrollToPoint(r.origin);
            scroll.reflectScrolledClipView(&clip);
        }
    }

    /// Held at the sidebar's edge, the drag pages to the space on that side.
    fn page_at_edge(&self, point: NSPoint) {
        let Some(sidebar) = self.ivars().sidebar.borrow().clone() else { return };
        let f = sidebar.convertRect_toView(sidebar.bounds(), None);
        let frame = Frame { x: f.origin.x, y: f.origin.y, width: f.size.width, height: f.size.height };
        let direction = SidebarEdgeDrag::direction((point.x, point.y), frame);
        let fire = {
            let mut dragging = self.ivars().drag.dragging.borrow_mut();
            let Some(d) = dragging.as_mut() else { return };
            let time = d.started.elapsed().as_secs_f64();
            d.edge.update(direction, time)
        };
        let Some(direction) = fire else { return };
        let Some(current) = self.ivars().space.get() else { return };
        let spaces: Vec<Id> = self.with_doc(|d| d.ordered_spaces().iter().map(|s| s.id).collect());
        let Some(index) = spaces.iter().position(|s| *s == current) else { return };
        if let Some(to) = SidebarEdgeDrag::target(index, spaces.len(), direction) {
            self.clear_drag_marks();
            self.focus_space(spaces[to]);
            self.dim_dragged_row();
        }
    }

    /// Moves the rows under `at` down a row's pitch, animated, and back any it moved for another
    /// place. The drop is still found on the rows at rest (`layout.rows`), so a still pointer keeps
    /// its target while they move.
    fn open_drag_gap(&self, list: &NSView, at: Option<f64>, marks: &[Retained<NSView>]) {
        let mut dragging = self.ivars().drag.dragging.borrow_mut();
        let Some(d) = dragging.as_mut() else { return };
        if d.gap == at {
            return;
        }
        d.gap = at;
        let back: Vec<(Retained<NSView>, f64)> = std::mem::take(&mut d.moved);
        let mut down: Vec<(Retained<NSView>, f64)> = Vec::new();
        if let Some(y) = at {
            for v in list.subviews().to_vec() {
                let f = v.frame();
                if f.origin.y >= y - 1.0 && !marks.iter().any(|m| **m == *v) {
                    let rest = back.iter().find(|(b, _)| **b == *v).map_or(f.origin.y, |(_, r)| *r);
                    down.push((v, rest));
                }
            }
        }
        let pitch = ROW_HEIGHT;
        let block = block2::RcBlock::new({
            let back = back.clone();
            let down = down.clone();
            move |ctx: std::ptr::NonNull<objc2_app_kit::NSAnimationContext>| {
                unsafe { ctx.as_ref() }.setDuration(0.18);
                for (v, rest) in &back {
                    if !down.iter().any(|(w, _)| **w == **v) {
                        let o = v.frame().origin;
                        objc2_app_kit::NSAnimatablePropertyContainer::animator(&**v).setFrameOrigin(objc2_foundation::NSPoint::new(o.x, *rest));
                    }
                }
                for (v, rest) in &down {
                    let o = v.frame().origin;
                    objc2_app_kit::NSAnimatablePropertyContainer::animator(&**v).setFrameOrigin(objc2_foundation::NSPoint::new(o.x, rest + pitch));
                }
            }
        });
        objc2_app_kit::NSAnimationContext::runAnimationGroup(&block);
        d.moved = down;
    }

    fn clear_drag_marks(&self) {
        if let Some(d) = self.ivars().drag.dragging.borrow_mut().as_mut() {
            for v in d.marks.drain(..) {
                v.removeFromSuperview();
            }
        }
    }

    /// Finds where a drop at `point` goes and draws it.
    fn update_drop(&self, point: NSPoint) {
        self.clear_drag_marks();
        let (Some(list), Some(sidebar), Some(dock)) =
            (self.ivars().sidebar_list.borrow().clone(), self.ivars().sidebar.borrow().clone(), self.ivars().dock.borrow().clone())
        else {
            return;
        };
        let Some((item, title)) = self.ivars().drag.dragging.borrow().as_ref().map(|d| (d.item, d.title.clone())) else { return };
        let p = self.palette();
        let mtm = self.mtm();
        let mut marks: Vec<Retained<NSView>> = Vec::new();
        let ink = |alpha: f64| ebrowser_core::palette::Rgba { a: alpha, ..p.text_primary };

        // Over a space in the dock: to the top of its Today.
        let in_dock = dock.convertPoint_fromView(point, None);
        let to_space = self.dock_space_at(&dock, in_dock);
        let mut target = None;
        if let Some((space, frame)) = to_space {
            if self.with_doc(|d| d.space_of_item(item)) != Some(space) {
                let ring = fill_box(mtm, frame, None, 8.0);
                ring.setBorderWidth(2.0);
                ring.setBorderColor(&ui::ns_color(ink(0.92)));
                dock.addSubview(&ring);
                marks.push(ring.into_super());
            }
        } else {
            let at = list.convertPoint_fromView(point, None);
            let width = list.frame().size.width;
            let layout = self.ivars().drag.layout.borrow();
            let in_sidebar = {
                let s = sidebar.convertPoint_fromView(point, None);
                s.x >= -SidebarEdgeDrag::OUTER && s.x <= sidebar.frame().size.width + SidebarEdgeDrag::OUTER
            };
            let tile = layout.tiles.iter().position(|(_, f)| {
                at.x >= f.origin.x && at.x <= f.origin.x + f.size.width && at.y >= f.origin.y && at.y <= f.origin.y + f.size.height
            });
            if !in_sidebar {
                // Out on the page: nowhere (Cra opens a split there).
            } else if let (Some(i), Some(favorites)) = (tile, layout.favorites) {
                let f = layout.tiles[i].1;
                let leading = at.x < f.origin.x + f.size.width / 2.0;
                target = self.with_doc(|d| d.tile_drop(item, favorites, i, leading));
                if target.is_some() {
                    let x = if leading { f.origin.x - 5.0 } else { f.origin.x + f.size.width + 3.0 };
                    let line = fill_box(mtm, rect(x, f.origin.y + 4.0, 2.0, f.size.height - 8.0), Some(ink(0.92)), 1.0);
                    list.addSubview(&line);
                    marks.push(line.into_super());
                }
            } else if let Some(sections) = layout.sections {
                let mut hold = self.ivars().drag.dragging.borrow().as_ref().map(|d| d.hold.clone()).unwrap_or_default();
                let pointer = DropPointer { y: at.y, leading: at.x < width / 2.0, now: self.ivars().drag.clock.elapsed().as_secs_f64() };
                let place = self.with_doc(|d| d.resolve_drop(item, pointer, &layout.rows, &sections, &mut hold));
                if let Some(d) = self.ivars().drag.dragging.borrow_mut().as_mut() {
                    d.hold = hold;
                }
                target = place.target;
                if let Some(DropTarget::Split { with, leading }) = target {
                    // The half of the row the dropped tab takes in the split.
                    if let Some(r) = layout.rows.iter().find(|r| r.item == with) {
                        let x = r.depth as f64 * INDENT;
                        let w = width - x;
                        let row = fill_box(mtm, rect(x, r.top, w, r.height), None, 8.0);
                        row.setBorderWidth(1.5);
                        row.setBorderColor(&ui::ns_color(ink(0.35)));
                        let half = fill_box(mtm, rect(if leading { x } else { x + w / 2.0 }, r.top, w / 2.0, r.height), Some(p.hover_fill), 8.0);
                        list.addSubview(&half);
                        list.addSubview(&row);
                        marks.push(half.into_super());
                        marks.push(row.into_super());
                    }
                }
                drop(layout);
                // With folders on cards the list opens where the drop goes, in place of the line.
                let cards = self.ivars().settings.borrow().folder_cards;
                marks.extend(self.drop_marks(&list, width, target, if cards { None } else { place.line }));
                self.open_drag_gap(&list, if cards { place.line.map(|(y, _)| y) } else { None }, &marks);
            }
        }

        // The row, floating over the list just above the pointer (Cra's `floatingFrame`): the
        // sidebar's ground under the selected fill, so it reads over any row.
        let s = sidebar.convertPoint_fromView(point, None);
        let float_w = (sidebar.frame().size.width - 16.0).max(60.0);
        let h = ROW_HEIGHT - 2.0;
        let card = fill_box(mtm, rect(8.0, s.y - LIFT - h / 2.0, float_w, h), Some(p.ground), 8.0);
        card.setAlphaValue(0.83);
        card.setWantsLayer(true);
        if let Some(layer) = card.layer() {
            layer.setShadowOpacity(if p.is_dark { 0.35 } else { 0.15 });
            layer.setShadowRadius(6.0);
        }
        let fill = fill_box(mtm, rect(0.0, 0.0, float_w, h), Some(p.selected_fill), 8.0);
        card.addSubview(&fill);
        let font = NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold });
        let label = ui::label(mtm, &title, &font, &ui::ns_color(p.text_primary));
        label.setFrame(rect(12.0, (h - 17.0) / 2.0, float_w - 24.0, 17.0));
        card.addSubview(&label);
        sidebar.addSubview(&card);
        marks.push(card.into_super());

        if let Some(d) = self.ivars().drag.dragging.borrow_mut().as_mut() {
            d.marks = marks;
            d.target = target;
            d.to_space = to_space.map(|(s, _)| s);
        }
    }

    /// The space whose dock button is at `point` (dock coordinates), with its frame.
    fn dock_space_at(&self, dock: &NSView, point: NSPoint) -> Option<(Id, NSRect)> {
        for view in dock.subviews().iter() {
            let Some(button) = view.downcast_ref::<NSButton>() else { continue };
            if button.action() != Some(sel!(spaceClicked:)) {
                continue;
            }
            let f = button.frame();
            if point.x >= f.origin.x && point.x <= f.origin.x + f.size.width && point.y >= f.origin.y && point.y <= f.origin.y + f.size.height {
                let space = crate::ui::marked_id(button)?;
                return Some((space, f));
            }
        }
        None
    }

    /// The drag ends at `point`: the row goes where it was shown, unless `cancelled`.
    fn sidebar_drag_ended(&self, point: NSPoint, cancelled: bool) {
        if !cancelled {
            self.update_drop(point);
        }
        self.clear_drag_marks();
        NSCursor::arrowCursor().set();
        let Some(d) = self.ivars().drag.dragging.borrow_mut().take() else { return };
        // Let go over the page: a split where it was let go (the panes laid out anew for it).
        self.set_page_preview(None, cancelled || d.page.is_none());
        if !cancelled && let Some(target) = d.page {
            let shown = self.ivars().split.shown.borrow().clone();
            let (stacking, limit) = (self.ivars().settings.borrow().split_stacks, self.pane_limit());
            let split = self.with_doc(|doc| doc.drop_on_page(d.item, &shown, target, stacking, limit, Timestamp::now()));
            if let Some(pane) = split.and_then(|s| self.with_doc(|doc| doc.item(s).and_then(|i| i.split()).and_then(|s| s.focus_tab_id))) {
                self.ivars().picks.borrow_mut().clear(None);
                self.save();
                self.ivars().split.shown.borrow_mut().clear();
                self.select(pane);
                self.save_windows();
                return;
            }
            self.slide_panes(None);
            self.reload_sidebar();
            return;
        }
        let mut moved = false;
        // A picked row drags every pick with it, in their order (Cra's group(for:)).
        let group = self.picked_group(d.item);
        // ⌥ held as it is let go: a single tab is copied there, and the copy is the one open
        // (Cra's SidebarOptionDrop, Arc 1.175).
        if !cancelled && d.to_space.is_none() && let Some(target) = d.target {
            let option = NSEvent::modifierFlags_class().contains(objc2_app_kit::NSEventModifierFlags::Option);
            let (is_tab, place) = self.with_doc(|doc| (doc.item(d.item).is_some_and(|i| i.is_tab()), link_drop::Place::of(&target, doc)));
            if link_drop::copies(option, is_tab, Some(place)) {
                if let Some(copy) = self.with_doc(|doc| doc.copy_tab_to(d.item, target)) {
                    self.with_doc(|doc| self.ivars().prefs.borrow_mut().peek_open_tabs(doc, &[copy]));
                    self.save();
                    self.select(copy);
                    self.save_windows();
                } else {
                    self.reload_sidebar();
                }
                return;
            }
        }
        if !cancelled {
            let folder_cards = self.ivars().settings.borrow().folder_cards;
            let target = match d.to_space {
                Some(space) => self.with_doc(|doc| {
                    let today = doc.space(space).map(|s| s.today_container_id)?;
                    (doc.space_of_item(d.item) != Some(space)).then_some(DropTarget::Insert { parent: today, index: 0 })
                }),
                None => d.target,
            };
            if let Some(target) = target {
                let limit = ebrowser_core::split::pane_limit(self.ivars().settings.borrow().split_more_panes);
                let split = matches!(target, DropTarget::Split { .. })
                    || matches!(target, DropTarget::Into(t) if self.with_doc(|doc| doc.item(t).is_some_and(|i| i.is_split())));
                moved = self.with_doc(|doc| {
                    if group.len() > 1 {
                        doc.apply_drop_picks(&group, d.item, target, folder_cards, limit, Timestamp::now())
                    } else {
                        doc.apply_drop(d.item, target, folder_cards, limit, Timestamp::now())
                    }
                });
                // Into a split the picks end (Cra's PicksAfterDrop).
                if split {
                    self.ivars().picks.borrow_mut().clear(None);
                }
                if moved && split {
                    // The dropped tab shows, with its split.
                    if let Some(tab) = self.with_doc(|doc| doc.tab_for_row(d.item)) {
                        self.save();
                        self.select(tab);
                        self.save_windows();
                        return;
                    }
                }
            }
        }
        if moved {
            self.save();
            let space = self.with_doc(|doc| doc.space_of_item(d.item));
            if let (Some(space), Some(window)) = (space, self.ivars().window_id.get()) {
                // The space it left no longer shows it.
                if let Some(w) = self.ivars().prefs.borrow_mut().window_mut(window) {
                    w.selected_tab_per_space.retain(|s, t| *s == space || (*t != d.item && !group.contains(t)));
                }
            }
            // An open tab let go in a closed folder stays in sight under it (Cra's dropIntoFolder).
            self.with_doc(|doc| self.ivars().prefs.borrow_mut().peek_open_tabs(doc, &group));
            // The tab shown goes on showing where it went: in another space, or after paging
            // through spaces on the way.
            let tab = self.with_doc(|doc| doc.tab_for_row(d.item));
            let elsewhere = space != self.ivars().space.get();
            if d.was_selected && tab.is_some() && (elsewhere || tab != self.ivars().selected.get()) {
                if let Some(tab) = tab {
                    self.select(tab);
                }
                self.save_windows();
                return;
            }
            self.save_windows();
        }
        self.reload_sidebar();
    }
}

impl AppDelegate {
    /// What a drag from outside holds, as Cra reads it: each item's URL, its name, text and file.
    fn dragged_items(info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> Vec<link_drop::DragItem> {
        let pasteboard = info.draggingPasteboard();
        let Some(items) = pasteboard.pasteboardItems() else { return Vec::new() };
        let read = |item: &objc2_app_kit::NSPasteboardItem, t: &str| item.stringForType(&NSString::from_str(t)).map(|s| s.to_string());
        items
            .iter()
            .map(|item| link_drop::DragItem {
                url: read(&item, URL_TYPE),
                name: read(&item, URL_NAME_TYPE),
                text: read(&item, TEXT_TYPE),
                file: read(&item, FILE_TYPE),
            })
            .collect()
    }

    /// The tab a drag from outside would open; text searches with the space's engine.
    fn dragged_link(&self, info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> Option<link_drop::LinkTab> {
        let engine = self.search_engine();
        let search = move |q: &str| engine.search_url(q);
        link_drop::tab_from(&Self::dragged_items(info), Some(&search))
    }

    fn clear_link_marks(&self) -> Option<DropTarget> {
        let (target, marks) = self.ivars().drag.link.borrow_mut().take()?;
        for v in marks {
            v.removeFromSuperview();
        }
        target
    }

    /// A drag from outside moved over the sidebar: where it would open, with its line, or the
    /// folder lit up to take it. None over the dock, or for what opens nothing.
    pub(crate) fn link_drag_updated(&self, info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> objc2_app_kit::NSDragOperation {
        self.clear_link_marks();
        let none = objc2_app_kit::NSDragOperation::None;
        if self.is_dragging_row() || self.dragged_link(info).is_none() {
            return none;
        }
        let (Some(list), Some(dock)) = (self.ivars().sidebar_list.borrow().clone(), self.ivars().dock.borrow().clone()) else { return none };
        let point = info.draggingLocation();
        let in_dock = dock.convertPoint_fromView(point, None);
        let d = dock.frame().size;
        if in_dock.x >= 0.0 && in_dock.y >= 0.0 && in_dock.x <= d.width && in_dock.y <= d.height {
            return none;
        }
        let at = list.convertPoint_fromView(point, None);
        let width = list.frame().size.width;
        let place = {
            let layout = self.ivars().drag.layout.borrow();
            let Some(sections) = layout.sections else { return none };
            let pointer = DropPointer { y: at.y, leading: at.x < width / 2.0, now: 0.0 };
            self.with_doc(|doc| doc.resolve_link_drop(pointer, &layout.rows, &sections))
        };
        let Some(target) = place.target else { return none };
        let marks = self.drop_marks(&list, width, Some(target), place.line);
        *self.ivars().drag.link.borrow_mut() = Some((Some(target), marks));
        objc2_app_kit::NSDragOperation::Copy
    }

    /// The drag from outside left the sidebar, or ended.
    pub(crate) fn link_drag_ended(&self) {
        self.clear_link_marks();
    }

    /// Let go over the sidebar: a new tab where the line was, in the background as in Arc; the
    /// page in front stays.
    pub(crate) fn link_dropped(&self, info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> bool {
        let target = self.clear_link_marks();
        let (Some(target), Some(tab)) = (target, self.dragged_link(info)) else { return false };
        let Some(id) = self.with_doc(|doc| doc.insert_tab_at(target, &tab.url, &tab.title)) else { return false };
        // A tab let go in a closed folder stays in sight under it.
        self.with_doc(|doc| self.ivars().prefs.borrow_mut().peek_open_tabs(doc, &[id]));
        self.save();
        self.save_windows();
        self.reload_sidebar();
        true
    }

    /// A drag over `page` (a pane in the window): Copy while a link at its point would open as a
    /// pane there, its place shown; None to leave the drag to the page.
    pub(crate) fn page_drag_updated(&self, view: &NSView, info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> Option<objc2_app_kit::NSDragOperation> {
        let area = self.ivars().page_area.borrow().clone()?;
        // A pane, or the area itself.
        let here = *view == *area || unsafe { view.superview() }.is_some_and(|s| *s == *area);
        self.ivars().drag.page_turn.set(self.ivars().drag.page_turn.get().wrapping_add(1));
        let target = if here && !self.is_dragging_row() && self.dragged_link(info).is_some() { self.page_drop_target(info.draggingLocation(), true, None) } else { None };
        self.set_page_preview(target, true);
        target.map(|_| objc2_app_kit::NSDragOperation::Copy)
    }

    /// The link drag left the panes' edges, or ended there without a drop. The region waits a
    /// turn of the run loop before it goes: the drag may only have crossed from a page onto the
    /// region or a gap, which take it on (Cra's).
    pub(crate) fn page_drag_exited(&self) {
        let turn = self.ivars().drag.page_turn.get();
        crate::work::on_main(move |app| {
            if app.ivars().drag.page_turn.get() == turn {
                app.set_page_preview(None, true);
            }
        });
    }

    /// The link let go at a pane's edge: a new tab for it, a pane where its place was.
    pub(crate) fn page_drag_perform(&self, info: &ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> bool {
        let target = self.ivars().drag.page_preview.borrow().as_ref().map(|(t, _)| *t);
        self.ivars().drag.page_turn.set(self.ivars().drag.page_turn.get().wrapping_add(1));
        self.set_page_preview(None, false);
        let (Some(target), Some(link), Some(today)) = (target, self.dragged_link(info), self.today_container()) else {
            self.slide_panes(None);
            return false;
        };
        let shown = self.ivars().split.shown.borrow().clone();
        let (stacking, limit) = (self.ivars().settings.borrow().split_stacks, self.pane_limit());
        let Some(tab) = self.with_doc(|d| d.drop_link_on_page(&link.url, &link.title, today, &shown, target, stacking, limit, Timestamp::now())) else {
            self.slide_panes(None);
            return false;
        };
        self.save();
        self.ivars().split.shown.borrow_mut().clear();
        self.select(tab);
        self.save_windows();
        true
    }

    /// The folder lit up to take a drop, or the insertion line with its ring.
    fn drop_marks(&self, list: &NSView, width: f64, target: Option<DropTarget>, line: Option<(f64, usize)>) -> Vec<Retained<NSView>> {
        let mtm = self.mtm();
        let p = self.palette();
        let ink = |alpha: f64| ebrowser_core::palette::Rgba { a: alpha, ..p.text_primary };
        let mut marks: Vec<Retained<NSView>> = Vec::new();
        if let Some(DropTarget::Into(folder)) = target
            && let Some(r) = self.ivars().drag.layout.borrow().rows.iter().find(|r| r.item == folder)
        {
            let x = r.depth as f64 * INDENT;
            let fill = fill_box(mtm, rect(x, r.top, width - x, r.height), Some(p.hover_fill), 8.0);
            fill.setBorderWidth(1.5);
            fill.setBorderColor(&ui::ns_color(ink(0.35)));
            list.addSubview(&fill);
            marks.push(fill.into_super());
        }
        if let Some((y, depth)) = line {
            let x = 4.0 + depth as f64 * INDENT;
            let ring = fill_box(mtm, rect(x, y - 4.0, 8.0, 8.0), None, 4.0);
            ring.setBorderWidth(2.0);
            ring.setBorderColor(&ui::ns_color(ink(0.92)));
            let bar = fill_box(mtm, rect(x + 7.0, y - 1.0, (width - 3.0 - x - 7.0).max(0.0), 2.0), Some(ink(0.92)), 1.0);
            list.addSubview(&bar);
            list.addSubview(&ring);
            marks.push(bar.into_super());
            marks.push(ring.into_super());
        }
        marks
    }
}
