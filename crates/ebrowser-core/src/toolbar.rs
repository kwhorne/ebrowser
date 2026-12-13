//! Arc's toolbar above the page (Cra's ToolbarComposition and ToolbarAddressPlacement), shown
//! with View ▸ Show Toolbar (⇧⌘D, `Settings::show_toolbar`). It carries ← → ↻ on the left, the
//! site in the middle, and Split View on the right; the sidebar toggle comes first while the
//! sidebar is hidden or out over the page. With the toolbar shown, the sidebar's title row keeps
//! only the toggle and its address field goes: the address lives in the toolbar.
//!
//! A split pane's bar has no toggle and no Split View button: the focused pane carries ← → ↻ and
//! the address, the others only Arc's essential controls (← →, the address and close).

/// The bar's height above the page, in points.
pub const HEIGHT: f64 = 32.0;
/// The buttons' boxes on the bar.
pub const BUTTON: f64 = 26.0;
/// The left group's first box starts here, and its boxes come this far apart.
pub const LEFT_START: f64 = 2.5;
pub const LEFT_PITCH: f64 = 37.0;
/// The right group's boxes: 32 pt, 4 pt apart, the last ending 5 pt from the bar's end.
pub const RIGHT_BOX: f64 = 32.0;
pub const RIGHT_GAP: f64 = 4.0;
pub const RIGHT_END: f64 = 5.0;
/// Room the address keeps from either group.
pub const ADDRESS_GAP: f64 = 14.0;
/// The patch the bar's colour is read from, in points from the page's top-right corner (Cra's
/// ToolbarSample: a 24 pt band fills it, a 2 pt line over another colour only tints it).
pub const SAMPLE_WIDTH: f64 = 2.0;
pub const SAMPLE_HEIGHT: f64 = 12.0;
/// What an empty bar reads.
pub const PLACEHOLDER: &str = "Search or Enter URL…";

/// What the pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    NoTab,
    EmptyPane,
    Normal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    ToggleSidebar,
    Back { enabled: bool },
    Forward { enabled: bool },
    /// An ✕ while the page loads.
    Reload { loading: bool, enabled: bool },
    AddSplit,
    ClosePane,
    /// Arc's copy-link glyph before a Peek card's address.
    CopyLink,
}

/// Which buttons a pane's bar carries, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Composition {
    pub left: Vec<Item>,
    pub right: Vec<Item>,
}

/// A pane's state, as its bar is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pane {
    pub kind: Kind,
    pub in_split: bool,
    pub sidebar_visible: bool,
    pub focused: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading: bool,
}

impl Composition {
    pub fn new(p: Pane) -> Self {
        let mut c = Composition::default();
        // Arc's essential controls only: a split pane without the focus.
        let essential_only = p.in_split && !p.focused;
        if !p.in_split && !p.sidebar_visible && p.kind != Kind::EmptyPane {
            c.left.push(Item::ToggleSidebar);
        }
        match p.kind {
            Kind::NoTab => c.left.extend([
                Item::Back { enabled: false },
                Item::Forward { enabled: false },
                Item::Reload { loading: false, enabled: false },
            ]),
            Kind::EmptyPane => c.left = vec![Item::Back { enabled: false }, Item::Forward { enabled: false }],
            Kind::Normal => {
                c.left.extend([Item::Back { enabled: p.can_go_back }, Item::Forward { enabled: p.can_go_forward }]);
                if !essential_only {
                    c.left.push(Item::Reload { loading: p.loading, enabled: true });
                }
            }
        }
        if !essential_only && p.kind != Kind::EmptyPane && !p.in_split {
            c.right.push(Item::AddSplit);
        }
        if p.in_split {
            c.right.push(Item::ClosePane);
        }
        c
    }

    /// Where the left group ends, from the bar's start.
    pub fn left_end(&self) -> f64 {
        if self.left.is_empty() { 0.0 } else { LEFT_START + self.left.len() as f64 * LEFT_PITCH }
    }

    /// Where the right group starts, from the bar's start.
    pub fn right_start(&self, bar_width: f64) -> f64 {
        let n = self.right.len() as f64;
        if n == 0.0 { bar_width } else { bar_width - RIGHT_END - n * RIGHT_BOX - (n - 1.0) * RIGHT_GAP }
    }
}

/// The address's left edge: centred on the bar, as Arc centres it whatever buttons are at either
/// end; only an address that would come within `gap` of a group moves toward the other side, as
/// far as it has to.
pub fn address_x(width: f64, bar_width: f64, left_end: f64, right_start: f64, gap: f64) -> f64 {
    let lowest = left_end + gap;
    let highest = right_start - gap - width;
    lowest.max(((bar_width - width) / 2.0).min(highest))
}

/// What the bar shows for a page: its host without "www." (Arc shows the host only), the
/// placeholder for a blank page.
pub fn address_text(url: Option<&str>) -> String {
    match url {
        Some(u) if !u.is_empty() && u != "about:blank" => crate::settings::AppSettings::site_key(u)
            .filter(|h| !h.is_empty())
            .or_else(|| crate::default_browser::local_file_name(u))
            .unwrap_or_else(|| u.to_string()),
        _ => PLACEHOLDER.to_string(),
    }
}

/// Whether a bar of this colour is light: dark ink on it (Cra's ToolbarColor.isLight).
pub fn is_light(r: f64, g: f64, b: f64) -> bool {
    0.2126 * r + 0.7152 * g + 0.0722 * b > 0.6
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal() -> Pane {
        Pane { kind: Kind::Normal, in_split: false, sidebar_visible: true, focused: true, can_go_back: true, can_go_forward: false, loading: false }
    }

    // Cra's ToolbarComposition rules (Arc 1.170–1.171).
    #[test]
    fn the_full_bar_has_navigation_left_and_split_view_right() {
        let c = Composition::new(normal());
        assert_eq!(c.left, vec![Item::Back { enabled: true }, Item::Forward { enabled: false }, Item::Reload { loading: false, enabled: true }]);
        assert_eq!(c.right, vec![Item::AddSplit]);
    }

    #[test]
    fn the_toggle_comes_first_only_while_the_sidebar_is_hidden() {
        let hidden = Composition::new(Pane { sidebar_visible: false, ..normal() });
        assert_eq!(hidden.left[0], Item::ToggleSidebar);
        assert_eq!(hidden.left.len(), 4);
        // Never in a split pane.
        let split = Composition::new(Pane { sidebar_visible: false, in_split: true, ..normal() });
        assert!(!split.left.contains(&Item::ToggleSidebar));
    }

    #[test]
    fn split_panes_close_and_the_unfocused_keep_only_essentials() {
        let focused = Composition::new(Pane { in_split: true, ..normal() });
        assert_eq!(focused.left.len(), 3);
        assert_eq!(focused.right, vec![Item::ClosePane]);
        let other = Composition::new(Pane { in_split: true, focused: false, ..normal() });
        assert_eq!(other.left, vec![Item::Back { enabled: true }, Item::Forward { enabled: false }]);
        assert_eq!(other.right, vec![Item::ClosePane]);
    }

    #[test]
    fn a_loading_page_has_its_stop_button() {
        let c = Composition::new(Pane { loading: true, ..normal() });
        assert_eq!(c.left[2], Item::Reload { loading: true, enabled: true });
    }

    #[test]
    fn no_tab_has_dim_navigation_and_split_view() {
        let c = Composition::new(Pane { kind: Kind::NoTab, ..normal() });
        assert_eq!(
            c.left,
            vec![Item::Back { enabled: false }, Item::Forward { enabled: false }, Item::Reload { loading: false, enabled: false }]
        );
        assert_eq!(c.right, vec![Item::AddSplit]);
    }

    // Cra's ToolbarAddressPlacement (#1357).
    #[test]
    fn the_address_is_centred_on_the_bar_and_moves_only_when_it_must() {
        // Centred on an 806 pt bar, whatever the groups.
        assert_eq!(address_x(200.0, 806.0, 150.0, 760.0, 14.0), 303.0);
        // Too close to the left group: it moves right, just clear of it.
        assert_eq!(address_x(500.0, 806.0, 150.0, 760.0, 14.0), 164.0);
        // Too close to the right group: it moves left.
        assert_eq!(address_x(300.0, 806.0, 40.0, 500.0, 14.0), 186.0);
    }

    #[test]
    fn groups_end_where_their_boxes_do() {
        let c = Composition::new(normal());
        assert_eq!(c.left_end(), 2.5 + 3.0 * 37.0);
        assert_eq!(c.right_start(800.0), 800.0 - 5.0 - 32.0);
        assert_eq!(Composition::default().left_end(), 0.0);
    }

    #[test]
    fn the_address_is_the_host_without_www() {
        assert_eq!(address_text(Some("https://www.example.com/a/b?c")), "example.com");
        assert_eq!(address_text(Some("https://Docs.Rust-Lang.org/std")), "docs.rust-lang.org");
        assert_eq!(address_text(Some("about:blank")), PLACEHOLDER);
        assert_eq!(address_text(None), PLACEHOLDER);
        assert_eq!(address_text(Some("file:///Users/me/Saved%20Page.html")), "Saved Page.html");
    }

    #[test]
    fn light_bars_take_dark_ink() {
        assert!(is_light(1.0, 1.0, 1.0));
        assert!(!is_light(0.1, 0.1, 0.12));
        assert!(!is_light(0.2, 0.4, 0.9));
    }
}
