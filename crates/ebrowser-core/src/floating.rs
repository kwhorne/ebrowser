//! A hidden sidebar, after Cra: View ▸ Hide Sidebar (⌘S) and, while it is hidden, Arc's floating
//! sidebar that slides out over the page when the pointer rests at the window's left edge
//! (`SidebarToggle`, `SidebarPresentation`, `FloatingSidebarGeometry`, `FloatingSidebarRevealDwell`,
//! `FloatingSidebarOffEdge`, `TrafficLightLayout`).

use crate::Id;
use crate::drag::Frame;
use crate::windows::WindowPrefs;

/// What Toggle Sidebar does: dock or hide it, or over a full-screen page slide it out or back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarToggle {
    Choose { visible: bool },
    SlideOver { out: bool },
}

impl SidebarToggle {
    pub fn new(sidebar_visible: bool, page_fullscreen: bool, floating_out: bool) -> SidebarToggle {
        if page_fullscreen { SidebarToggle::SlideOver { out: !floating_out } } else { SidebarToggle::Choose { visible: !sidebar_visible } }
    }

    pub fn shows(self) -> bool {
        match self {
            SidebarToggle::Choose { visible } => visible,
            SidebarToggle::SlideOver { out } => out,
        }
    }
}

/// How a window presents its sidebar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarMode {
    Docked,
    Hidden,
    /// Hidden, but a window with no tab keeps it out: there is nothing else to show.
    HeldOpen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarPresentation {
    pub mode: SidebarMode,
    /// Whether it may go back on its own when the pointer leaves.
    pub may_retract: bool,
}

impl SidebarPresentation {
    pub fn new(sidebar_visible: bool, has_selected_tab: bool, folder_preview_open: bool, page_fullscreen: bool) -> SidebarPresentation {
        let mode = if page_fullscreen {
            SidebarMode::Hidden
        } else if sidebar_visible {
            SidebarMode::Docked
        } else if has_selected_tab {
            SidebarMode::Hidden
        } else {
            SidebarMode::HeldOpen
        };
        SidebarPresentation { mode, may_retract: mode != SidebarMode::HeldOpen && !folder_preview_open }
    }
}

/// Where the floating sidebar comes and goes. Points are in the window's frame on screen, x to
/// the right; only x and the window's top and bottom count.
pub mod geometry {
    use super::Frame;

    /// The strip at the left edge: the page's margin inside the window (at least 5 pt) and 4 pt
    /// outside it.
    pub const REVEAL_OUTSIDE: f64 = 4.0;
    pub const REVEAL_INSIDE_EDGE_TO_EDGE: f64 = 5.0;
    /// Arc's page margin.
    pub const ARC_MARGIN: f64 = 10.0;
    /// The floating sidebar stands this far from the window's edges.
    pub const MARGIN: f64 = 5.0;
    pub const CORNER_RADIUS: f64 = 12.0;
    /// The pointer may go this far past the sidebar before it goes back.
    pub const LEAVE_SLACK: f64 = 76.0;
    pub const OFF_EDGE_SHORTFALL: f64 = 8.0;
    /// The strip's wait, seconds.
    pub const REVEAL_DWELL: f64 = 0.1;
    pub const OFF_EDGE_REST: f64 = 0.085;
    pub const OFF_EDGE_LONGEST_WAIT: f64 = 0.15;
    /// Arc's slide back.
    pub const HIDE_DURATION: f64 = 0.102;

    fn reveal_inside(page_margin: f64, edge_to_edge: bool) -> f64 {
        let inset = if edge_to_edge { 0.0 } else { page_margin.round().clamp(1.0, 10.0) };
        inset.max(REVEAL_INSIDE_EDGE_TO_EDGE)
    }

    pub fn may_reveal(sidebar_shown: bool, page_fullscreen: bool) -> bool {
        !sidebar_shown || page_fullscreen
    }

    fn within_height(y: f64, b: &Frame) -> bool {
        y >= b.y && y <= b.y + b.height
    }

    pub fn should_reveal(x: f64, y: f64, bounds: &Frame, edge_to_edge: bool, page_margin: f64) -> bool {
        within_height(y, bounds) && x >= bounds.x - REVEAL_OUTSIDE && x <= bounds.x + reveal_inside(page_margin, edge_to_edge)
    }

    /// Beside the window on its left, no further than the sidebar is wide.
    pub fn is_off_left_edge(x: f64, y: f64, bounds: &Frame, sidebar_width: f64) -> bool {
        within_height(y, bounds) && x < bounds.x - REVEAL_OUTSIDE && x >= bounds.x - (sidebar_width - OFF_EDGE_SHORTFALL)
    }

    /// Whether a sidebar that is out goes back: the pointer off the window, or more than the
    /// slack past it; never while a button is held, in the strip or beside the window.
    pub fn should_hide(x: f64, y: f64, bounds: &Frame, sidebar_width: f64, pressed_buttons: usize, edge_to_edge: bool, page_margin: f64) -> bool {
        if pressed_buttons != 0 || should_reveal(x, y, bounds, edge_to_edge, page_margin) {
            return false;
        }
        if is_off_left_edge(x, y, bounds, sidebar_width) {
            return false;
        }
        let inside = x >= bounds.x && x <= bounds.x + bounds.width && within_height(y, bounds);
        !inside || x > bounds.x + sidebar_width + MARGIN + LEAVE_SLACK
    }
}

/// The pointer's wait in the strip before the sidebar comes out.
#[derive(Clone, Debug, PartialEq)]
pub struct RevealDwell {
    since: Option<f64>,
    pub wait: f64,
}

impl Default for RevealDwell {
    fn default() -> Self {
        RevealDwell { since: None, wait: geometry::REVEAL_DWELL }
    }
}

impl RevealDwell {
    pub fn sample(&mut self, in_strip: bool, now: f64) -> bool {
        if !in_strip {
            self.since = None;
            return false;
        }
        let since = *self.since.get_or_insert(now);
        now >= since + self.wait
    }

    pub fn reset(&mut self) {
        self.since = None;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OffEdgeStep {
    Away,
    Waiting,
    Reveal,
}

/// The pointer's way out past the window's left edge (a screen edge beside it, Cra #350): coming
/// from the window and resting there brings the sidebar out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OffEdge {
    from_window: bool,
    since: Option<f64>,
    moved: f64,
    last: (f64, f64),
}

impl OffEdge {
    pub fn sample(&mut self, x: f64, y: f64, bounds: &Frame, sidebar_width: f64, now: f64) -> OffEdgeStep {
        let off = geometry::is_off_left_edge(x, y, bounds, sidebar_width);
        let armed = self.since.is_some() || self.from_window;
        let inside = x >= bounds.x && x <= bounds.x + bounds.width && y >= bounds.y && y <= bounds.y + bounds.height;
        self.from_window = inside || geometry::should_reveal(x, y, bounds, false, geometry::ARC_MARGIN);
        if !off || !armed {
            self.since = None;
            return OffEdgeStep::Away;
        }
        if self.since.is_none() || (x, y) != self.last {
            self.moved = now;
        }
        let start = *self.since.get_or_insert(now);
        self.last = (x, y);
        let rested = now - self.moved >= geometry::OFF_EDGE_REST;
        if rested || now - start >= geometry::OFF_EDGE_LONGEST_WAIT { OffEdgeStep::Reveal } else { OffEdgeStep::Waiting }
    }

    pub fn reset(&mut self) {
        self.from_window = false;
        self.since = None;
    }
}

/// The window's own buttons go while its sidebar is hidden (the floating sidebar brings them).
pub fn window_buttons_hidden(sidebar_hidden: bool, full_screen: bool, leaving_full_screen: bool) -> bool {
    sidebar_hidden && (!full_screen || leaving_full_screen)
}

impl WindowPrefs {
    /// Hide or show the sidebar of `window`; new windows open as it is now, as in Arc.
    pub fn choose_sidebar(&mut self, visible: bool, window: Id) {
        if let Some(w) = self.window_mut(window) {
            w.sidebar_visible = visible;
        }
        self.sidebar_visible_in_new_windows = visible;
    }
}

#[cfg(test)]
mod tests {
    use super::geometry::*;
    use super::*;

    fn bounds() -> Frame {
        Frame { x: 20.0, y: 10.0, width: 1400.0, height: 880.0 }
    }

    /// Cra's FloatingSidebarGeometryTests.
    #[test]
    fn the_strip_is_the_margin_and_four_points_outside() {
        let b = bounds();
        for (x, reveals) in [(20.0, true), (30.0, true), (30.1, false), (16.0, true), (15.9, false)] {
            assert_eq!(should_reveal(x, 100.0, &b, false, ARC_MARGIN), reveals, "{x}");
        }
        assert!(should_reveal(25.0, 100.0, &b, true, ARC_MARGIN));
        assert!(!should_reveal(25.1, 100.0, &b, true, ARC_MARGIN));
        assert!(!should_reveal(22.0, 9.9, &b, false, ARC_MARGIN));
        assert!(!should_reveal(22.0, 890.1, &b, false, ARC_MARGIN));
        assert!(may_reveal(false, false) && may_reveal(true, true) && !may_reveal(true, false));
    }

    #[test]
    fn beside_the_window_is_off_the_edge_and_keeps_it_out() {
        let b = bounds();
        for (x, y, off) in [(15.9, 100.0, true), (16.0, 100.0, false), (-80.0, 100.0, true), (-236.0, 100.0, true), (-236.1, 100.0, false), (-80.0, 9.9, false), (-80.0, 890.1, false), (300.0, 100.0, false)] {
            assert_eq!(is_off_left_edge(x, y, &b, 264.0), off, "{x},{y}");
        }
        let hides = |x: f64, y: f64, buttons: usize| should_hide(x, y, &b, 264.0, buttons, false, ARC_MARGIN);
        assert!(!hides(-80.0, 100.0, 0));
        assert!(!hides(18.0, 100.0, 0), "the strip's 4 pt outside keep it too");
        assert!(hides(-236.1, 100.0, 0));
        assert!(hides(-80.0, 890.1, 0) && hides(-80.0, 9.9, 0));
        assert!(!hides(-80.0, 890.1, 1), "a held button keeps it");
        assert!(!hides(365.0, 100.0, 0) && hides(365.1, 100.0, 0), "81 pt past the sidebar");
    }

    #[test]
    fn the_strip_waits_a_tenth_of_a_second() {
        let mut dwell = RevealDwell::default();
        let samples = [(true, 10.0), (true, 10.09), (false, 10.095), (true, 10.1), (true, 10.19), (true, 10.21)];
        let over: Vec<bool> = samples.iter().map(|(s, t)| dwell.sample(*s, *t)).collect();
        assert_eq!(over, vec![false, false, false, false, false, true]);
        dwell.reset();
        assert!(!dwell.sample(true, 11.0));
    }

    #[test]
    fn off_the_edge_from_the_window_reveals_after_a_rest() {
        let b = bounds();
        let mut off = OffEdge::default();
        assert_eq!(off.sample(-80.0, 100.0, &b, 264.0, 1.0), OffEdgeStep::Away, "not from the window");
        assert_eq!(off.sample(100.0, 100.0, &b, 264.0, 1.0), OffEdgeStep::Away);
        assert_eq!(off.sample(-80.0, 100.0, &b, 264.0, 1.01), OffEdgeStep::Waiting);
        assert_eq!(off.sample(-80.0, 100.0, &b, 264.0, 1.05), OffEdgeStep::Waiting);
        assert_eq!(off.sample(-80.0, 100.0, &b, 264.0, 1.1), OffEdgeStep::Reveal);
    }

    /// Cra's SidebarPresentationTests and the toggle.
    #[test]
    fn presentation_and_toggle() {
        assert_eq!(SidebarPresentation::new(true, true, false, false).mode, SidebarMode::Docked);
        assert_eq!(SidebarPresentation::new(false, true, false, false).mode, SidebarMode::Hidden);
        let held = SidebarPresentation::new(false, false, false, false);
        assert_eq!((held.mode, held.may_retract), (SidebarMode::HeldOpen, false));
        assert_eq!(SidebarPresentation::new(true, true, false, true).mode, SidebarMode::Hidden);
        assert!(!SidebarPresentation::new(false, true, true, false).may_retract);
        assert_eq!(SidebarToggle::new(true, false, false), SidebarToggle::Choose { visible: false });
        assert_eq!(SidebarToggle::new(true, true, false), SidebarToggle::SlideOver { out: true });
        assert!(!SidebarToggle::new(true, true, true).shows());
        assert!(window_buttons_hidden(true, false, false));
        assert!(!window_buttons_hidden(true, true, false) && window_buttons_hidden(true, true, true));
    }

    #[test]
    fn the_choice_carries_to_new_windows() {
        let mut prefs = WindowPrefs::default();
        let window = crate::windows::WindowSession::default();
        let id = window.id;
        prefs.windows.push(window);
        prefs.choose_sidebar(false, id);
        assert!(!prefs.window_mut(id).unwrap().sidebar_visible);
        assert!(!prefs.sidebar_visible_in_new_windows);
    }
}
