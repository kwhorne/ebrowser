//! Hiding the sidebar, after Cra: View ▸ Hide Sidebar (⌘S), or its edge dragged under 82 pt. The
//! page then fills the window, the window's buttons go, and the sidebar slides out over the page
//! (Arc's floating sidebar) when the pointer rests at the window's left edge, going back when the
//! pointer leaves it. A window with no tab keeps it out.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::time::Instant;

use block2::RcBlock;
use ebrowser_core::drag::Frame;
use ebrowser_core::floating::{OffEdge, OffEdgeStep, RevealDwell, SidebarMode, SidebarPresentation, geometry, window_buttons_hidden};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, Message};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSApplication, NSBox, NSEvent, NSView, NSWindow, NSWindowButton, NSWindowOrderingMode,
};
use objc2_foundation::NSTimer;

use crate::AppDelegate;
use ebrowser_core::Id;
use objc2_app_kit::NSAutoresizingMaskOptions;
use crate::ui::{self, rect};

/// Arc's slide out.
const REVEAL_DURATION: f64 = 0.22;
/// The reveal's spring: a little past the mark and back (a bezier with its second point over 1).
const SPRING_DURATION: f64 = 0.34;
const SPRING_CURVE: (f32, f32, f32, f32) = (0.25, 1.18, 0.4, 1.0);

pub struct FloatIvars {
    /// The sidebar is out over the page.
    pub(crate) out: Cell<bool>,
    dwell: RefCell<RevealDwell>,
    off_edge: RefCell<OffEdge>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    /// Under the sidebar while it floats: its own ground, as it no longer sits on the window's.
    backdrop: RefCell<Option<Retained<NSBox>>>,
    /// Under the backdrop: the page behind blurred, so the floating sidebar reads as glass.
    glass: RefCell<Option<Retained<objc2_app_kit::NSVisualEffectView>>>,
    clock: Instant,
    /// ⌃Space brought it out at this time: it holds 3 s while the pointer stays off it (Cra's
    /// revealHolds, #1094).
    by_key: Cell<Option<f64>>,
    /// Where macOS put the window's buttons, before a right-hand sidebar took them along.
    lights_base: RefCell<Option<Vec<f64>>>,
}

/// Arc's hold for a ⌃Space reveal.
const REVEAL_HOLD: f64 = 3.0;

impl Default for FloatIvars {
    fn default() -> Self {
        FloatIvars {
            out: Cell::new(false),
            dwell: RefCell::default(),
            off_edge: RefCell::default(),
            timer: RefCell::default(),
            backdrop: RefCell::default(),
            glass: RefCell::default(),
            clock: Instant::now(),
            by_key: Cell::new(None),
            lights_base: RefCell::default(),
        }
    }
}

fn app_delegate(mtm: MainThreadMarker) -> Option<Retained<AppDelegate>> {
    let delegate = NSApplication::sharedApplication(mtm).delegate()?;
    let any: &AnyObject = ProtocolObject::as_ref(&*delegate);
    Some(any.downcast_ref::<AppDelegate>()?.retain())
}

/// How far left of the window the hidden sidebar waits: past its own margin and its shadow (radius
/// 12), which would otherwise show on a page that fills the screen in full screen.
pub(crate) fn tucked_x(width: f64) -> f64 {
    -width - 2.0 * geometry::MARGIN - SHADOW_CLEARANCE
}

const SHADOW_CLEARANCE: f64 = 40.0;

fn window_buttons(window: &NSWindow, hidden: bool) {
    for b in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
        if let Some(button) = window.standardWindowButton(b) {
            button.setHidden(hidden);
        }
    }
}

impl AppDelegate {
    /// Settings ▸ Sidebar on the right (Cra's SidebarSide, #464): the window laid out in a mirror.
    pub(crate) fn sidebar_on_right(&self) -> bool {
        self.ivars().settings.borrow().sidebar_side == ebrowser_core::settings::SidebarSide::Right
    }

    /// `r`, laid out for a left-hand sidebar in a content `width` wide, where it goes on this side.
    pub(crate) fn on_side(&self, r: objc2_foundation::NSRect, width: f64) -> objc2_foundation::NSRect {
        if self.sidebar_on_right() { rect(width - r.origin.x - r.size.width, r.origin.y, r.size.width, r.size.height) } else { r }
    }

    /// The window's buttons in the sidebar's top row, wherever it docks: on the right they go along
    /// (Cra's positionTrafficLights). Full screen's are the system's.
    pub(crate) fn place_window_buttons(&self) {
        let (Some(window), Some(sidebar)) = (self.ivars().window.borrow().clone(), self.ivars().sidebar.borrow().clone()) else { return };
        if self.full_screen() {
            return;
        }
        let buttons: Vec<_> = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton]
            .into_iter()
            .filter_map(|b| window.standardWindowButton(b))
            .collect();
        if buttons.len() != 3 {
            return;
        }
        let mut base = self.ivars().float.lights_base.borrow_mut();
        let base = base.get_or_insert_with(|| buttons.iter().map(|b| b.frame().origin.x).collect());
        let offset = if self.sidebar_on_right() {
            let left_x = if self.sidebar_visible() { 0.0 } else { geometry::MARGIN };
            (sidebar.frame().origin.x - left_x).max(0.0)
        } else {
            0.0
        };
        for (b, x) in buttons.iter().zip(base.iter()) {
            let mut f = b.frame();
            if (f.origin.x - (x + offset)).abs() > 0.5 {
                f.origin.x = x + offset;
                b.setFrameOrigin(f.origin);
            }
        }
    }

    /// Whether this window docks its sidebar (windows.json's `sidebarVisible`).
    pub(crate) fn sidebar_visible(&self) -> bool {
        let Some(id) = self.ivars().window_id.get() else { return true };
        self.ivars().prefs.borrow().window(id).is_none_or(|w| w.sidebar_visible)
    }

    fn presentation(&self) -> SidebarPresentation {
        SidebarPresentation::new(self.sidebar_visible(), self.ivars().selected.get().is_some(), false, false)
    }

    /// ⌘S: hides the sidebar or docks it again; new windows open as it is now.
    pub(crate) fn toggle_sidebar(&self) {
        let Some(id) = self.ivars().window_id.get() else { return };
        let visible = !self.sidebar_visible();
        self.ivars().prefs.borrow_mut().choose_sidebar(visible, id);
        self.save_windows();
        self.ivars().float.out.set(false);
        self.apply_sidebar_layout(false);
    }

    /// The sidebar's edge dragged under Arc's hiding width.
    pub(crate) fn hide_sidebar_by_drag(&self) {
        if self.sidebar_visible() {
            self.toggle_sidebar();
        }
    }

    /// Lays the window out for the sidebar docked, hidden or out over the page.
    pub(crate) fn apply_sidebar_layout(&self, animated: bool) {
        let (Some(window), Some(sidebar), Some(page_area)) =
            (self.ivars().window.borrow().clone(), self.ivars().sidebar.borrow().clone(), self.ivars().page_area.borrow().clone())
        else {
            return;
        };
        let Some(content) = window.contentView() else { return };
        let (w, h) = (content.bounds().size.width, content.bounds().size.height);
        let width = sidebar.frame().size.width;
        let docked = self.sidebar_visible();
        let held = self.presentation().mode == SidebarMode::HeldOpen;
        if held && !docked {
            self.ivars().float.out.set(true);
        }
        let out = !docked && self.ivars().float.out.get();
        // In full screen with the sidebar hidden, the page fills the screen (Cra's CardFill).
        let inset = if ebrowser_core::full_screen::page_fills_window(self.full_screen(), docked) { 0.0 } else { crate::PAGE_INSET };
        let right = self.sidebar_on_right();
        // On the right the sidebar keeps to the window's right edge as it resizes.
        let side_mask = if right { NSAutoresizingMaskOptions::ViewHeightSizable | NSAutoresizingMaskOptions::ViewMinXMargin } else { NSAutoresizingMaskOptions::ViewHeightSizable };
        sidebar.setAutoresizingMask(side_mask);
        if docked {
            page_area.setFrame(self.on_side(rect(width, inset, (w - width - inset).max(0.0), (h - 2.0 * inset).max(0.0)), w));
            sidebar.setFrame(self.on_side(rect(0.0, 0.0, width, h), w));
            content.addSubview_positioned_relativeTo(&sidebar, NSWindowOrderingMode::Below, Some(&page_area));
        } else {
            page_area.setFrame(rect(inset, inset, (w - 2.0 * inset).max(0.0), (h - 2.0 * inset).max(0.0)));
            // Just over the page: the command bar, a Peek and cards stay over the sidebar.
            content.addSubview_positioned_relativeTo(&sidebar, NSWindowOrderingMode::Above, Some(&page_area));
        }
        self.style_floating(&sidebar, !docked);
        let m = geometry::MARGIN;
        let target = self.on_side(
            if docked {
                rect(0.0, 0.0, width, h)
            } else if out {
                rect(m, m, width, h - 2.0 * m)
            } else {
                rect(tucked_x(width), m, width, h - 2.0 * m)
            },
            w,
        );
        let sliding = sidebar.clone();
        if animated && !docked {
            let sidebar = sliding.clone();
            let duration = if out { REVEAL_DURATION } else { geometry::HIDE_DURATION };
            let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
                let ctx = unsafe { ctx.as_ref() };
                // Out on a spring that overshoots a little and settles (Arc's); away without one.
                let (duration, curve) = if out { (SPRING_DURATION, SPRING_CURVE) } else { (duration, (0.4, 0.0, 1.0, 1.0)) };
                ctx.setDuration(duration);
                ctx.setTimingFunction(Some(&objc2_quartz_core::CAMediaTimingFunction::functionWithControlPoints(curve.0, curve.1, curve.2, curve.3)));
                sidebar.animator().setFrame(target);
            });
            NSAnimationContext::runAnimationGroup(&block);
        } else {
            sidebar.setFrame(target);
        }
        window_buttons(&window, window_buttons_hidden(!docked && !out, self.full_screen(), self.leaving_full_screen()));
        if !out {
            self.ivars().float.by_key.set(None);
        }
        self.place_window_buttons();
        self.round_panes();
        self.layout_sidebar_header();
        // The handle on the sidebar's edge, docked or out over the page (Cra's floating resize).
        self.place_resize_handle(width);
        if let Some(handle) = self.ivars().drag.handle.borrow().as_ref() {
            handle.setHidden(!(docked || out) || self.library_page().is_some());
            content.addSubview_positioned_relativeTo(handle, NSWindowOrderingMode::Above, Some(&sliding));
        }
        self.layout_panes();
        self.update_edge_watch();
    }

    /// The edge is watched only while the sidebar is hidden and ebrowser's window is on screen in
    /// the app in front: no 60 Hz ticks in the background or with the window closed.
    pub(crate) fn update_edge_watch(&self) {
        let mtm = self.mtm();
        let active = objc2_app_kit::NSApplication::sharedApplication(mtm).isActive();
        let shown = self.ivars().window.borrow().as_ref().is_some_and(|w| w.isVisible());
        self.watch_edge(active && shown && !self.sidebar_visible());
        self.update_auto_hide_watch();
    }

    /// While it floats, the sidebar has its own rounded ground and a soft shadow.
    fn style_floating(&self, sidebar: &NSView, floating: bool) {
        let p = self.palette();
        let mtm = self.mtm();
        if self.ivars().float.backdrop.borrow().is_none() {
            let b = ui::fill_box(mtm, sidebar.bounds(), None, geometry::CORNER_RADIUS);
            b.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
            sidebar.addSubview_positioned_relativeTo(&b, NSWindowOrderingMode::Below, None);
            *self.ivars().float.backdrop.borrow_mut() = Some(b);
            // The glass under it: the page behind, blurred, in the window's own appearance.
            let glass = objc2_app_kit::NSVisualEffectView::initWithFrame(<objc2_app_kit::NSVisualEffectView as objc2::MainThreadOnly>::alloc(mtm), sidebar.bounds());
            glass.setMaterial(objc2_app_kit::NSVisualEffectMaterial::HUDWindow);
            glass.setBlendingMode(objc2_app_kit::NSVisualEffectBlendingMode::WithinWindow);
            glass.setState(objc2_app_kit::NSVisualEffectState::Active);
            glass.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
            glass.setWantsLayer(true);
            if let Some(layer) = glass.layer() {
                layer.setCornerRadius(geometry::CORNER_RADIUS);
                layer.setMasksToBounds(true);
            }
            sidebar.addSubview_positioned_relativeTo(&glass, NSWindowOrderingMode::Below, None);
            *self.ivars().float.glass.borrow_mut() = Some(glass);
        }
        if let Some(g) = self.ivars().float.glass.borrow().as_ref() {
            g.setFrame(sidebar.bounds());
            g.setHidden(!floating);
        }
        // The space's top colour over the glass, most of the way to solid: the page shows through
        // as a blur, the colours stay the space's.
        let ground = ebrowser_core::palette::Rgba { a: 0.86, ..p.ground };
        if let Some(b) = self.ivars().float.backdrop.borrow().as_ref() {
            b.setFillColor(&ui::ns_color(ground));
            b.setBorderWidth(if floating { 0.5 } else { 0.0 });
            b.setBorderColor(&ui::ns_color(ebrowser_core::palette::Rgba { a: 0.12, ..p.text_primary }));
            b.setFrame(sidebar.bounds());
            b.setHidden(!floating);
        }
        sidebar.setWantsLayer(true);
        if let Some(layer) = sidebar.layer() {
            layer.setShadowOpacity(if floating { if p.is_dark { 0.45 } else { 0.18 } } else { 0.0 });
            layer.setShadowRadius(12.0);
        }
    }

    /// Samples the pointer 60 times a second while the sidebar is hidden.
    pub(crate) fn watch_edge(&self, on: bool) {
        let running = self.ivars().float.timer.borrow().is_some();
        if on == running {
            return;
        }
        if !on {
            if let Some(t) = self.ivars().float.timer.borrow_mut().take() {
                t.invalidate();
            }
            return;
        }
        let block = RcBlock::new(|_: NonNull<NSTimer>| {
            if let Some(app) = MainThreadMarker::new().and_then(app_delegate) {
                app.edge_tick();
            }
        });
        let timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 60.0, true, &block) };
        *self.ivars().float.timer.borrow_mut() = Some(timer);
    }

    fn edge_tick(&self) {
        let Some(window) = self.ivars().window.borrow().clone() else { return };
        if self.sidebar_visible() || !window.isVisible() {
            return;
        }
        let f = window.frame();
        let bounds = Frame { x: f.origin.x, y: f.origin.y, width: f.size.width, height: f.size.height };
        let mut p = NSEvent::mouseLocation();
        let real = p;
        // On the right, the pointer seen as in a mirror: the same left-hand rules hold.
        if self.sidebar_on_right() {
            p.x = 2.0 * f.origin.x + f.size.width - p.x;
        }
        let now = self.ivars().float.clock.elapsed().as_secs_f64();
        let width = self.ivars().sidebar.borrow().as_ref().map_or(0.0, |s| s.frame().size.width);
        let out = self.ivars().float.out.get();
        let margin = geometry::ARC_MARGIN.min(crate::PAGE_INSET);
        if !out {
            // Only while ebrowser is in front, and the pointer is on this window, not another over it.
            let active = NSApplication::sharedApplication(self.mtm()).isActive();
            let on_window = || {
                let inside = real.x >= f.origin.x && real.x <= f.origin.x + f.size.width;
                !inside || NSWindow::windowNumberAtPoint_belowWindowWithWindowNumber(real, 0, self.mtm()) == window.windowNumber()
            };
            let in_strip = active && geometry::should_reveal(p.x, p.y, &bounds, false, margin) && on_window();
            let dwell = self.ivars().float.dwell.borrow_mut().sample(in_strip, now);
            let beside = active && self.ivars().float.off_edge.borrow_mut().sample(p.x, p.y, &bounds, width, now) == OffEdgeStep::Reveal;
            if dwell || beside {
                self.ivars().float.dwell.borrow_mut().reset();
                self.ivars().float.off_edge.borrow_mut().reset();
                self.ivars().float.out.set(true);
                self.apply_sidebar_layout(true);
            }
            return;
        }
        if !self.presentation().may_retract || self.sidebar_keeps_out() {
            return;
        }
        // A ⌃Space reveal holds while the pointer stays off it; once on it, the pointer decides.
        if let Some(at) = self.ivars().float.by_key.get() {
            let on_it = self.ivars().sidebar.borrow().as_ref().is_some_and(|s| {
                let r = s.convertRect_toView(s.bounds(), None);
                let r = window.convertRectToScreen(r);
                real.x >= r.origin.x && real.x <= r.origin.x + r.size.width && real.y >= r.origin.y && real.y <= r.origin.y + r.size.height
            });
            if on_it {
                self.ivars().float.by_key.set(None);
            } else if now - at < REVEAL_HOLD {
                return;
            } else {
                self.ivars().float.by_key.set(None);
            }
        }
        let buttons = NSEvent::pressedMouseButtons();
        if geometry::should_hide(p.x, p.y, &bounds, width, buttons, false, margin) {
            self.ivars().float.out.set(false);
            self.apply_sidebar_layout(true);
        }
    }

    /// Something of the sidebar's own is open: typing in its address field, or a row picked up.
    fn sidebar_keeps_out(&self) -> bool {
        let editing = self.ivars().window.borrow().as_ref().and_then(|w| w.firstResponder()).is_some_and(|r| {
            let field = self.ivars().address.borrow().clone();
            field.is_some_and(|f| {
                let editor = f.currentEditor();
                editor.is_some_and(|e| std::ptr::eq(Retained::as_ptr(&e).cast::<AnyObject>(), (&*r as *const objc2_app_kit::NSResponder).cast::<AnyObject>()))
            })
        });
        // The Library lives in the sidebar: it stays out while the Library is open, or its edge is dragged.
        editing || self.is_dragging_row() || self.library_page().is_some() || self.is_resizing_sidebar()
    }

    /// The sidebar out over the page while it is hidden, for what lives in it (the Library).
    pub(crate) fn bring_sidebar_out(&self) {
        if self.sidebar_visible() || self.ivars().float.out.get() {
            return;
        }
        self.ivars().float.out.set(true);
        self.apply_sidebar_layout(true);
    }

    /// ⌃Space, Reveal Tab in Sidebar (Cra's revealSelectedTab): the open tab's folders opened and its
    /// row scrolled into sight; with the sidebar hidden it slides out and holds 3 s, and a second
    /// press while it holds sends it back.
    pub(crate) fn reveal_tab_in_sidebar(&self) {
        let Some(id) = self.ivars().selected.get() else { return };
        if !self.sidebar_visible() && self.ivars().float.out.get() && self.ivars().float.by_key.get().is_some() {
            self.ivars().float.by_key.set(None);
            self.ivars().float.out.set(false);
            self.apply_sidebar_layout(true);
            return;
        }
        let row = self.with_doc(|d| d.split_containing(id).map_or(id, |s| s.id));
        let (chain, space, pinned) = self.with_doc(|d| {
            let space = d.space_of_item(row);
            let pinned = matches!(d.root_container(row), Some(ebrowser_core::ContainerKind::Pinned { .. }));
            (d.folder_chain(row), space, pinned)
        });
        {
            let doc_items: Vec<_> = self.with_doc(|d| chain.iter().filter_map(|f| d.item(*f).cloned()).collect());
            let mut prefs = self.ivars().prefs.borrow_mut();
            for f in &doc_items {
                prefs.set_expanded(f, true);
            }
            if pinned && let Some(space) = space {
                prefs.collapsed_pinned_spaces.remove(&space);
            }
        }
        self.save_windows();
        if self.library_page().is_some() {
            self.close_library();
        }
        if !self.sidebar_visible() {
            self.ivars().float.by_key.set(Some(self.ivars().float.clock.elapsed().as_secs_f64()));
            if !self.ivars().float.out.get() {
                self.ivars().float.out.set(true);
                self.apply_sidebar_layout(true);
            }
        }
        self.reload_sidebar();
        self.scroll_row_into_sight(row);
    }

    /// ⌘T's "Show in Sidebar" on a folder (Cra's revealFolder): it and the folders around it opened,
    /// Pinned too, the Library closed, a hidden sidebar out, and its row scrolled into sight.
    pub(crate) fn reveal_folder(&self, folder: Id) {
        let Some(space) = self.ivars().space.get() else { return };
        let (items, pinned) = self.with_doc(|d| {
            let mut chain = d.folder_chain(folder);
            chain.push(folder);
            let pinned = matches!(d.root_container(folder), Some(ebrowser_core::ContainerKind::Pinned { .. }));
            (chain.iter().filter_map(|f| d.item(*f).cloned()).collect::<Vec<_>>(), pinned && d.space_of_item(folder) == Some(space))
        });
        if items.last().map(|f| f.id) != Some(folder) {
            return;
        }
        {
            let mut prefs = self.ivars().prefs.borrow_mut();
            for f in &items {
                prefs.set_expanded(f, true);
            }
            if pinned {
                prefs.collapsed_pinned_spaces.remove(&space);
            }
        }
        self.save_windows();
        if self.library_page().is_some() {
            self.close_library();
        }
        if !self.sidebar_visible() {
            self.ivars().float.by_key.set(Some(self.ivars().float.clock.elapsed().as_secs_f64()));
            if !self.ivars().float.out.get() {
                self.ivars().float.out.set(true);
                self.apply_sidebar_layout(true);
            }
        }
        self.reload_sidebar();
        self.scroll_row_into_sight(folder);
    }

    /// The floating ground follows the space's colours.
    pub(crate) fn refresh_floating_ground(&self) {
        if self.sidebar_visible() {
            return;
        }
        if let Some(sidebar) = self.ivars().sidebar.borrow().clone() {
            self.style_floating(&sidebar, true);
        }
    }

    /// For the menu: "Hide Sidebar" or "Show Sidebar".
    pub(crate) fn sidebar_menu_title(&self) -> &'static str {
        if self.sidebar_visible() { "Hide Sidebar" } else { "Show Sidebar" }
    }
}
