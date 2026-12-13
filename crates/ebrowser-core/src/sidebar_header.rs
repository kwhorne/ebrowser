//! The sidebar's title row with the toolbar hidden (Cra's SidebarHeaderLayout, after Arc 1.17x):
//! the window's buttons, then the sidebar toggle, then ← → ↻ at the right end. In full screen the
//! window's buttons are gone (they come with the title bar the pointer reveals at the top) and the
//! toggle takes their place, 13 pt in.
//!
//! By sidebar width, measured on Arc:
//! - 212 pt and wider: the toggle after the window's buttons, then ← → ↻ as 32 pt boxes 2 pt
//!   apart, ending 6 pt from the sidebar's edge. The toggle moves left to stay 2 pt clear of ←.
//! - narrower: no toggle; ← → and "More options" (•••) as 28 pt boxes with no gap, ending 4 pt
//!   from the edge. ••• holds Reload and Toggle Sidebar.

/// Below this width the row goes narrow.
pub const NARROW_BELOW: f64 = 212.0;
/// The regular row's ← → ↻ end this far from the sidebar's edge.
pub const EDGE_INSET: f64 = 6.0;
/// A narrow row's ← → ••• end this far from the edge, docked or floating (Cra #1472).
pub const NARROW_EDGE_INSET: f64 = 4.0;
/// The toggle's place in full screen, where the close button is in a window (Cra's
/// TrafficLightLayout.leading).
pub const FULL_SCREEN_TOGGLE_X: f64 = 13.0;
/// The toggle's box in the regular row.
pub const TOGGLE_SIZE: f64 = 32.0;
/// Room after the window's last button.
pub const AFTER_LIGHTS_GAP: f64 = 4.0;

pub fn is_narrow(width: f64) -> bool {
    width < NARROW_BELOW
}

/// The nav buttons' boxes, left to right (← → ↻, or ← → ••• when narrow): x and size.
pub fn nav_buttons(width: f64) -> [(f64, f64); 3] {
    let narrow = is_narrow(width);
    let size = if narrow { 28.0 } else { 32.0 };
    let gap = if narrow { 0.0 } else { 2.0 };
    let inset = if narrow { NARROW_EDGE_INSET } else { EDGE_INSET };
    let first = width - inset - 3.0 * size - 2.0 * gap;
    [0.0, 1.0, 2.0].map(|i| (first + i * (size + gap), size))
}

/// The toggle's x in the regular row: right after the window's buttons (`after_lights`), or
/// further left when ← comes within 2 pt of it.
pub fn toggle_x(width: f64, after_lights: f64) -> f64 {
    after_lights.min(nav_buttons(width)[0].0 - 2.0 - TOGGLE_SIZE)
}

/// Where the row's toggle may start, in the sidebar: after the window's buttons when they show
/// over it (`lights_end`: the last one's right edge, from the sidebar's left), at 13 pt when they
/// don't (full screen).
pub fn after_lights(full_screen: bool, lights_end: f64) -> f64 {
    if full_screen { FULL_SCREEN_TOGGLE_X } else { lights_end + AFTER_LIGHTS_GAP }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xs(width: f64) -> [f64; 3] {
        nav_buttons(width).map(|b| b.0)
    }

    // Cra's SidebarHeaderLayoutTests, against Arc's AX frames (#287).
    #[test]
    fn regular_down_to_214() {
        assert!(!is_narrow(220.0));
        assert_eq!(xs(220.0), [114.0, 148.0, 182.0]);
        assert_eq!(nav_buttons(220.0).map(|b| b.1), [32.0; 3]);
        assert_eq!(toggle_x(220.0, 77.0), 77.0);
        assert!(!is_narrow(214.0));
        assert_eq!(xs(214.0), [108.0, 142.0, 176.0]);
        assert_eq!(toggle_x(214.0, 77.0), 74.0);
    }

    #[test]
    fn switches_between_212_and_211() {
        assert!(!is_narrow(212.0));
        assert!(is_narrow(211.0));
        assert_eq!(toggle_x(213.0, 77.0), 73.0);
        assert_eq!(toggle_x(212.0, 77.0), 72.0);
        assert_eq!(xs(211.0), [123.0, 151.0, 179.0]);
    }

    #[test]
    fn narrow_at_208_and_down() {
        assert!(is_narrow(208.0));
        assert_eq!(xs(208.0), [120.0, 148.0, 176.0]);
        assert_eq!(xs(164.0), [76.0, 104.0, 132.0]);
        assert_eq!(nav_buttons(164.0).map(|b| b.1), [28.0; 3]);
    }

    #[test]
    fn the_regular_row_keeps_arcs_6pt() {
        assert_eq!(xs(328.0), [222.0, 256.0, 290.0]);
    }

    /// Full screen: the toggle where the close button was; in a window, after the buttons.
    #[test]
    fn the_toggle_takes_the_lights_place_in_full_screen() {
        assert_eq!(after_lights(true, 75.0), 13.0);
        assert_eq!(after_lights(false, 75.0), 79.0);
        assert_eq!(toggle_x(328.0, after_lights(true, 75.0)), 13.0);
    }
}
