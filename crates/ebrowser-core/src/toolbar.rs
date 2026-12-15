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
    /// Cra's Split View Options: the pane's menu (Layout, Swap, Flip, Copy Link, Close).
    SplitOptions,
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
            if !essential_only && p.kind != Kind::EmptyPane {
                c.right.push(Item::SplitOptions);
            }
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

/// What the bar shows with "Show full URL" on (Arc's Show Full URL): host, path and query,
/// without the scheme, "www." or the fragment; else as address_text.
pub fn full_address_text(url: Option<&str>) -> String {
    match url {
        Some(u) if u.starts_with("http://") || u.starts_with("https://") => {
            let rest = u.split_once("://").map(|(_, r)| r).unwrap_or(u);
            let rest = rest.split('#').next().unwrap_or(rest);
            let rest = rest.strip_prefix("www.").unwrap_or(rest);
            let rest = rest.strip_suffix('/').unwrap_or(rest);
            if rest.is_empty() { address_text(url) } else { rest.to_string() }
        }
        _ => address_text(url),
    }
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
        // Cra's Split View Options, then ✕: on the focused pane only, never on an empty one.
        assert_eq!(focused.right, vec![Item::SplitOptions, Item::ClosePane]);
        let other = Composition::new(Pane { in_split: true, focused: false, ..normal() });
        assert_eq!(other.left, vec![Item::Back { enabled: true }, Item::Forward { enabled: false }]);
        assert_eq!(other.right, vec![Item::ClosePane]);
        let empty = Composition::new(Pane { in_split: true, kind: Kind::EmptyPane, ..normal() });
        assert_eq!(empty.right, vec![Item::ClosePane]);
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
        assert_eq!(full_address_text(Some("https://www.inside.example.no/login?next=%2F#x")), "inside.example.no/login?next=%2F");
        assert_eq!(full_address_text(Some("https://example.no/")), "example.no");
        assert_eq!(full_address_text(None), PLACEHOLDER);
        assert_eq!(address_text(Some("file:///Users/me/Saved%20Page.html")), "Saved Page.html");
    }

    #[test]
    fn light_bars_take_dark_ink() {
        assert!(is_light(1.0, 1.0, 1.0));
        assert!(!is_light(0.1, 0.1, 0.12));
        assert!(!is_light(0.2, 0.4, 0.9));
    }
}

/// Settings ▸ Toolbar ▸ "Hide the toolbar until the pointer reaches the top of the page" (Cra's
/// ToolbarAutoHide, not in Arc): the toolbar stops taking room above the page. It floats over the
/// page's top edge, out of sight until the pointer comes to the top of the card, and goes again once
/// the pointer has left it. A Peek's bar does the same with its own setting.
///
/// Points are in AppKit's coordinates (y grows upward), so a card's top edge is its `max_y`.
pub mod auto_hide {
    use crate::peek::Rect;

    /// How far into the page's top the strip that brings the toolbar out reaches. The margin above
    /// the card counts as well, so only an edge-to-edge page has to be hit this precisely.
    pub const REVEAL_INSIDE: f64 = 6.0;
    /// How far above the window the strip reaches, for a pointer thrown past the top edge.
    pub const REVEAL_OUTSIDE: f64 = 4.0;
    /// How far under the toolbar the pointer may drift before the toolbar is let go.
    pub const LEAVE_SLACK: f64 = 16.0;
    /// How long the pointer rests in the strip before the toolbar comes out: a pointer on its way to
    /// the top of a page, or passing over the edge, brings nothing out.
    pub const REVEAL_DWELL: f64 = 0.1;
    /// How long after the pointer left before the toolbar goes, so a hand that slips off the bar and
    /// comes back keeps it.
    pub const HIDE_DELAY: f64 = 0.35;
    pub const REVEAL_DURATION: f64 = 0.16;
    pub const HIDE_DURATION: f64 = 0.12;

    /// Whether the toolbar floats over the page instead of sitting above it. Only the toolbar of a
    /// page shown alone does: a split's panes keep their bars, since those say which pane is which.
    /// A page in its own full screen shows nothing of ebrowser's.
    pub fn floats(enabled: bool, toolbar_shown: bool, panes: usize, page_full_screen: bool) -> bool {
        enabled && toolbar_shown && panes == 1 && !page_full_screen
    }

    /// Whether a Peek's bar floats over its page (`autoHidePeekToolbar`).
    pub fn peek_floats(enabled: bool, page_full_screen: bool) -> bool {
        enabled && !page_full_screen
    }

    /// The strip that brings the toolbar out: the top of the card and everything above it, up to just
    /// outside the window (`container` is the view the card sits in).
    pub fn in_reveal_strip(x: f64, y: f64, card: &Rect, container: &Rect) -> bool {
        x >= card.x && x <= card.max_x() && y >= card.max_y() - REVEAL_INSIDE && y <= container.max_y() + REVEAL_OUTSIDE
    }

    /// Where the pointer keeps a toolbar that is out: on the bar, a little under it, and above it.
    pub fn in_keep_zone(x: f64, y: f64, card: &Rect, container: &Rect, bar_height: f64) -> bool {
        x >= card.x && x <= card.max_x() && y >= card.max_y() - bar_height - LEAVE_SLACK && y <= container.max_y() + REVEAL_OUTSIDE
    }

    /// Where a pointer sample is, for the tracker.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Pointer {
        /// In the strip at the top of the card.
        Strip,
        /// On the toolbar or close enough to keep it.
        Bar,
        /// Over the page, or anywhere else.
        Away,
    }

    pub fn classify(x: f64, y: f64, card: &Rect, container: &Rect, bar_height: f64, shown: bool) -> Pointer {
        if in_reveal_strip(x, y, card, container) {
            Pointer::Strip
        } else if shown && in_keep_zone(x, y, card, container, bar_height) {
            Pointer::Bar
        } else {
            Pointer::Away
        }
    }

    /// Whether the floating toolbar is out, from pointer samples and the clock. The pointer has to
    /// rest in the strip for `REVEAL_DWELL` before the toolbar comes out, and has to be away for
    /// `HIDE_DELAY` before it goes. `held`: a mouse button is down (a drag that began on the bar),
    /// which keeps a toolbar that is out where it is.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Tracker {
        pub shown: bool,
        last: Option<Pointer>,
        held: bool,
        strip_since: Option<f64>,
        away_since: Option<f64>,
    }

    impl Tracker {
        /// One pointer sample at `now` (seconds). Returns whether `shown` changed.
        pub fn sample(&mut self, pointer: Pointer, held: bool, now: f64) -> bool {
            self.last = Some(pointer);
            self.held = held;
            let before = self.shown;
            self.step(now);
            before != self.shown
        }

        /// Out now, whatever the pointer does (the address is being edited).
        pub fn bring_out(&mut self) {
            self.shown = true;
            self.strip_since = None;
            self.away_since = None;
        }

        /// Hidden now: the toolbar stopped floating, or another page took the card.
        pub fn reset(&mut self) {
            *self = Tracker::default();
        }

        fn step(&mut self, now: f64) {
            let last = self.last.unwrap_or(Pointer::Away);
            if self.shown {
                self.strip_since = None;
                if last != Pointer::Away || self.held {
                    self.away_since = None;
                    return;
                }
                let start = *self.away_since.get_or_insert(now);
                if now >= start + HIDE_DELAY {
                    self.shown = false;
                    self.away_since = None;
                }
                return;
            }
            self.away_since = None;
            if last != Pointer::Strip {
                self.strip_since = None;
                return;
            }
            let start = *self.strip_since.get_or_insert(now);
            if now >= start + REVEAL_DWELL {
                self.shown = true;
                self.strip_since = None;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        // Cra's ToolbarAutoHideTests: a 1000 × 700 card 10 pt inside a 1300 × 720 container, as beside
        // a sidebar. y grows upward.
        fn container() -> Rect {
            Rect::new(0.0, 0.0, 1300.0, 720.0)
        }
        fn card() -> Rect {
            Rect::new(290.0, 10.0, 1000.0, 700.0)
        }

        #[test]
        fn floats_only_over_a_page_shown_alone() {
            assert!(floats(true, true, 1, false));
            assert!(!floats(false, true, 1, false));
            // There is no toolbar to hide.
            assert!(!floats(true, false, 1, false));
            // A split's panes keep their bars.
            assert!(!floats(true, true, 2, false));
            assert!(!floats(true, true, 1, true));
            assert!(peek_floats(true, false) && !peek_floats(false, false) && !peek_floats(true, true));
        }

        #[test]
        fn the_strip_is_the_top_of_the_card_and_the_margin_above_it() {
            let strip = |x, y| in_reveal_strip(x, y, &card(), &container());
            // The card's top edge is at y 710.
            assert!(strip(700.0, 710.0));
            assert!(strip(700.0, 710.0 - REVEAL_INSIDE));
            assert!(!strip(700.0, 710.0 - REVEAL_INSIDE - 1.0));
            // The margin above the card, and just outside the window.
            assert!(strip(700.0, 715.0));
            assert!(strip(700.0, 720.0 + REVEAL_OUTSIDE));
            assert!(!strip(700.0, 720.0 + REVEAL_OUTSIDE + 1.0));
            // Not over the sidebar beside the card.
            assert!(!strip(200.0, 715.0));
        }

        #[test]
        fn the_bar_keeps_the_pointer_a_little_under_it() {
            let at = |y, shown| classify(700.0, y, &card(), &container(), 32.0, shown);
            assert_eq!(at(690.0, true), Pointer::Bar);
            assert_eq!(at(710.0 - 32.0 - LEAVE_SLACK, true), Pointer::Bar);
            assert_eq!(at(710.0 - 32.0 - LEAVE_SLACK - 1.0, true), Pointer::Away);
            // A hidden bar keeps nothing: only the strip brings it out.
            assert_eq!(at(690.0, false), Pointer::Away);
        }

        #[test]
        fn the_pointer_has_to_rest_in_the_strip() {
            let mut t = Tracker::default();
            assert!(!t.sample(Pointer::Strip, false, 0.0));
            assert!(!t.sample(Pointer::Strip, false, 0.05));
            assert!(t.sample(Pointer::Strip, false, 0.1));
            assert!(t.shown);
            // Passing over the strip brings nothing out.
            let mut t = Tracker::default();
            t.sample(Pointer::Strip, false, 0.0);
            t.sample(Pointer::Away, false, 0.05);
            t.sample(Pointer::Strip, false, 0.12);
            assert!(!t.shown);
        }

        #[test]
        fn the_bar_goes_once_the_pointer_has_been_away_a_while() {
            let mut t = Tracker::default();
            t.bring_out();
            t.sample(Pointer::Away, false, 1.0);
            assert!(t.shown);
            // Back on the bar before the delay: it stays, and the delay starts again.
            t.sample(Pointer::Bar, false, 1.2);
            t.sample(Pointer::Away, false, 1.3);
            assert!(!t.sample(Pointer::Away, false, 1.6));
            assert!(t.sample(Pointer::Away, false, 1.65));
            assert!(!t.shown);
        }

        #[test]
        fn a_held_button_keeps_it_out() {
            let mut t = Tracker::default();
            t.bring_out();
            t.sample(Pointer::Away, true, 0.0);
            t.sample(Pointer::Away, true, 5.0);
            assert!(t.shown);
            t.sample(Pointer::Away, false, 5.1);
            assert!(t.sample(Pointer::Away, false, 5.45));
        }
    }
}

/// A Little Window strip's colours (Cra's LittleChromeTones). Without a page colour the strip is
/// Little Arc's own gradient for the appearance the window opened in: Arc 1.172.1's dark one on a
/// dark Mac, 1.174.3's light one on a light Mac, measured left to right. With a page colour the
/// strip is that colour from end to end.
pub mod little_strip {
    use crate::palette::Rgba;

    const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba { r: r as f64 / 255.0, g: g as f64 / 255.0, b: b as f64 / 255.0, a: 1.0 }
    }

    pub const DARK_LEFT: Rgba = rgb(0x24, 0x24, 0x38);
    pub const DARK_RIGHT: Rgba = rgb(0x31, 0x23, 0x39);
    pub const LIGHT_LEFT: Rgba = rgb(0xEB, 0xEC, 0xFE);
    pub const LIGHT_RIGHT: Rgba = rgb(0xFE, 0xF5, 0xF5);

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Tones {
        pub left: Rgba,
        pub right: Rgba,
        /// Dark ink on it, and the light appearance for the window's buttons.
        pub light: bool,
        /// The pill under the address: white or black at a little alpha, so it follows the strip.
        pub pill: Rgba,
        /// The address and "Open in".
        pub text: Rgba,
    }

    /// `page`: the page's colour as sRGB components, if it has been read.
    pub fn tones(page: Option<(f64, f64, f64)>, opened_dark: bool) -> Tones {
        let (left, right, light) = match page {
            Some((r, g, b)) => {
                let c = Rgba { r, g, b, a: 1.0 };
                (c, c, super::is_light(r, g, b))
            }
            None if opened_dark => (DARK_LEFT, DARK_RIGHT, false),
            None => (LIGHT_LEFT, LIGHT_RIGHT, true),
        };
        // Arc's inks on its own strip; on a page's colour, plain black or white so they read on it.
        let text = match (page.is_some(), light) {
            (false, false) => rgb(163, 161, 169),
            (false, true) => rgb(0x2F, 0x30, 0x33),
            (true, false) => Rgba { r: 1.0, g: 1.0, b: 1.0, a: 0.88 },
            (true, true) => Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.78 },
        };
        let pill = if light { Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.04 } } else { Rgba { r: 1.0, g: 1.0, b: 1.0, a: 0.09 } };
        Tones { left, right, light, pill, text }
    }

    /// WCAG 2's minimum contrast for text, which Cra's readable colours step to.
    pub const MINIMUM_CONTRAST: f64 = 4.5;

    fn luminance(c: Rgba) -> f64 {
        let lin = |v: f64| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    /// WCAG 2 contrast ratio of two sRGB colours (1 to 21).
    pub fn contrast(a: Rgba, b: Rgba) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    fn hsl(c: Rgba) -> (f64, f64, f64) {
        let (mx, mn) = (c.r.max(c.g).max(c.b), c.r.min(c.g).min(c.b));
        let (d, l) = (mx - mn, (mx + mn) / 2.0);
        let s = if d < 0.00001 { 0.0 } else if l > 0.5 { d / (2.0 - mx - mn) } else { d / (mx + mn) };
        (crate::palette::hsb(c).0, s, l)
    }

    fn at(h: f64, s: f64, l: f64) -> Rgba {
        let chroma = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let m = l - chroma / 2.0;
        let o = crate::palette::from_hsb(h, 1.0, 1.0);
        Rgba { r: m + o.r * chroma, g: m + o.g * chroma, b: m + o.b * chroma, a: 1.0 }
    }

    /// `c` with its HSL lightness stepped until it reads on `bg`, hue and saturation kept (Cra's
    /// AskOnPageTone.readable). A colour that reads is kept.
    pub fn readable(c: Rgba, bg: Rgba, lighter: bool) -> Rgba {
        let (mut h, s, mut l) = hsl(c);
        if s == 0.0 {
            h = 0.0;
        }
        while contrast(at(h, s, l), bg) < MINIMUM_CONTRAST {
            if lighter {
                if l >= 1.0 {
                    break;
                }
                l = (l + 0.005).min(1.0);
            } else {
                if l <= 0.0 {
                    break;
                }
                l = (l - 0.005).max(0.0);
            }
        }
        at(h, s, l)
    }

    /// The space's name in "Open in <Space>" (Cra's LittleStripTones and LittleChromeTones): the
    /// space's colour (its accent, else its first colour, as the space shows for the appearance). On
    /// the dark strip it is taken 72 % of the way to white; on the light strip it is darkened until it
    /// reads on the strip, as Arc 1.174.3 shows a mint space's green as #0F7636.
    pub fn space_name(theme: &crate::theme::SpaceTheme, opened_dark: bool) -> Rgba {
        let shown = theme.resolved(opened_dark);
        let hex = shown.accent.as_deref().or(shown.colors.first().map(String::as_str));
        let tones = tones(None, opened_dark);
        if tones.light {
            let c = hex.and_then(crate::palette::hex::components).unwrap_or(Rgba { r: 0.5, g: 0.5, b: 0.5, a: 1.0 });
            // Where the name sits: the strip's right end.
            readable(Rgba { a: 1.0, ..c }, tones.right, false)
        } else {
            let c = hex.and_then(crate::palette::hex::components).unwrap_or(Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
            let mix = |v: f64| v + (1.0 - v) * 0.72;
            Rgba { r: mix(c.r), g: mix(c.g), b: mix(c.b), a: 1.0 }
        }
    }

    /// Arc's LittleBrowserMoveMenu (Cra's LittleMoveMenu): the "Open in" menu has one row per space,
    /// a 26 pt tile in the space's colour with its emoji, then its name in 13 pt semibold. The space
    /// "Open in" names comes first, the others follow in the sidebar's order.
    pub const TILE_SIZE: f64 = 26.0;
    pub const TILE_RADIUS: f64 = 6.0;
    pub const TITLE_SIZE: f64 = 13.0;
    /// The emoji in a tile (Arc 1.172.1).
    pub const TILE_EMOJI_SIZE: f64 = 12.0;

    /// The menu's spaces: `target` first, the rest as given.
    pub fn menu_order<T: PartialEq + Copy>(spaces: &[T], target: Option<T>) -> Vec<T> {
        let first = spaces.iter().copied().filter(|s| Some(*s) == target);
        first.chain(spaces.iter().copied().filter(|s| Some(*s) != target)).collect()
    }

    /// A row's tile: the space's accent, else its first colour, else grey (#888888), for the
    /// appearance the window opened in.
    pub fn tile_fill(theme: &crate::theme::SpaceTheme, opened_dark: bool) -> Rgba {
        let shown = theme.resolved(opened_dark);
        let hex = shown.accent.as_deref().or(shown.colors.first().map(String::as_str));
        let c = hex.and_then(crate::palette::hex::components).unwrap_or(Rgba { r: 136.0 / 255.0, g: 136.0 / 255.0, b: 136.0 / 255.0, a: 1.0 });
        Rgba { a: 1.0, ..c }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn theme(hex: &str) -> crate::theme::SpaceTheme {
            crate::theme::SpaceTheme::new(&[hex], 1.0, 0.0, "auto")
        }

        #[test]
        fn the_menu_leads_with_the_space_open_in_names() {
            assert_eq!(menu_order(&[1, 2, 3, 4], Some(3)), vec![3, 1, 2, 4]);
            assert_eq!(menu_order(&[1, 2, 3], Some(1)), vec![1, 2, 3]);
            // A space gone since: the sidebar's order.
            assert_eq!(menu_order(&[1, 2, 3], Some(9)), vec![1, 2, 3]);
            assert_eq!(menu_order(&[1, 2, 3], None), vec![1, 2, 3]);
        }

        #[test]
        fn a_tile_takes_the_space_colour() {
            let c = tile_fill(&theme("#F2C94C"), true);
            assert!((c.r - 0xF2 as f64 / 255.0).abs() < 1e-9 && (c.g - 0xC9 as f64 / 255.0).abs() < 1e-9 && (c.b - 0x4C as f64 / 255.0).abs() < 1e-9);
            assert_eq!(c.a, 1.0);
        }

        #[test]
        fn the_space_name_takes_the_space_colour_lightened_on_the_dark_strip() {
            // Arc: the yellow "Victor" space's #F2C94C-ish colour as #FCEDBC, 72 % to white.
            let c = space_name(&theme("#F2C94C"), true);
            assert!((c.r - (0xF2 as f64 / 255.0 + (1.0 - 0xF2 as f64 / 255.0) * 0.72)).abs() < 1e-9);
            assert!(c.r > 0.95 && c.b > 0.8, "{c:?}");
            assert!(contrast(c, DARK_RIGHT) >= MINIMUM_CONTRAST);
        }

        #[test]
        fn the_space_name_is_darkened_until_it_reads_on_the_light_strip() {
            let mint = crate::palette::hex::components("#3DDC84").unwrap();
            let c = space_name(&theme("#3DDC84"), false);
            assert!(contrast(c, LIGHT_RIGHT) >= MINIMUM_CONTRAST);
            // Still a green, and darker than the space's own.
            assert!(c.g > c.r && c.g > c.b && c.g < mint.g, "{c:?}");
            // A colour that reads already is kept.
            let navy = crate::palette::hex::components("#1F2A6B").unwrap();
            let kept = readable(navy, LIGHT_RIGHT, false);
            assert!((kept.r - navy.r).abs() < 0.01 && (kept.b - navy.b).abs() < 0.01);
        }

        #[test]
        fn without_a_page_colour_it_is_little_arcs_gradient_for_the_appearance() {
            let dark = tones(None, true);
            assert_eq!((dark.left, dark.right, dark.light), (DARK_LEFT, DARK_RIGHT, false));
            assert_eq!(dark.text, rgb(163, 161, 169));
            assert_eq!(dark.pill.r, 1.0);
            let light = tones(None, false);
            assert_eq!((light.left, light.right, light.light), (LIGHT_LEFT, LIGHT_RIGHT, true));
            assert_eq!(light.text, rgb(0x2F, 0x30, 0x33));
            assert_eq!(light.pill.r, 0.0);
            // The gradient runs from a blue to a pink.
            assert!(light.left.b > light.left.r && light.right.r > light.right.b);
        }

        #[test]
        fn a_page_colour_fills_it_from_end_to_end() {
            let teal = (60.0 / 255.0, 123.0 / 255.0, 125.0 / 255.0);
            for dark in [true, false] {
                let t = tones(Some(teal), dark);
                assert_eq!(t.left, t.right);
                assert!(!t.light);
                assert_eq!(t.text.r, 1.0);
            }
            let white = tones(Some((1.0, 1.0, 1.0)), true);
            assert!(white.light && white.text.r == 0.0);
        }
    }
}

/// Arc's LittleBrowserMoveMenu (Cra's LittleMoveMenu): the Little Window's "Open in" menu, opened by
/// its ⌄ or ⇧⌘O. A "Search Spaces…" header over one row per space.
///
/// Arc 1.172.1 as Cra measured it (#331): 244 pt wide with a hairline border, 4 pt below the
/// window's top edge and 4 pt in from its right edge. A 46 pt header, then 46 pt rows (a 26 pt tile
/// 10 pt in, the name 13 pt semibold 46 pt in) in a list of at most 350 pt that scrolls past that.
/// The space "Open in" names comes first and is highlighted, the others follow in the sidebar's
/// order. Typing shrinks the menu to the matches; with none it shows "No results" in 64 pt. With
/// one space there's no ⌄ at all.
pub mod move_menu {
    use crate::palette::Rgba;
    use crate::peek::Rect;

    pub const WIDTH: f64 = 244.0;
    pub const BORDER: f64 = 0.5;
    pub const CORNER_RADIUS: f64 = 12.0;
    pub const HEADER_HEIGHT: f64 = 46.0;
    pub const ROW_HEIGHT: f64 = 46.0;
    pub const MAX_LIST_HEIGHT: f64 = 350.0;
    pub const NO_RESULTS_HEIGHT: f64 = 64.0;
    pub const TILE_X: f64 = 10.0;
    /// Where the names and the search text start.
    pub const TEXT_X: f64 = 46.0;
    /// From the window's top edge to the menu's, and from the menu's right edge to the window's.
    pub const TOP_INSET: f64 = 4.0;
    pub const RIGHT_INSET: f64 = 4.0;

    /// The list under the header: every row up to 350 pt, then it scrolls; "No results" when
    /// nothing matches.
    pub fn list_height(rows: usize) -> f64 {
        if rows == 0 { NO_RESULTS_HEIGHT } else { (rows as f64 * ROW_HEIGHT).min(MAX_LIST_HEIGHT) }
    }

    /// The menu's frame for a Little Window's frame (AppKit's y-up screen coordinates).
    pub fn frame(rows: usize, window: Rect) -> Rect {
        let h = HEADER_HEIGHT + list_height(rows);
        Rect::new(window.x + window.width - RIGHT_INSET - WIDTH, window.y + window.height - TOP_INSET - h, WIDTH, h)
    }

    /// The ⌄ opens the menu only when there is another space to pick.
    pub fn shows_chevron(spaces: usize) -> bool {
        spaces > 1
    }

    /// The list's scroll offset (from its top) that shows `row` whole, moving as little as it can
    /// from `offset`.
    pub fn scroll_offset(row: usize, offset: f64, rows: usize) -> f64 {
        let visible = list_height(rows);
        let max_offset = (rows as f64 * ROW_HEIGHT - visible).max(0.0);
        let top = row as f64 * ROW_HEIGHT;
        let mut o = offset;
        if top < o {
            o = top;
        }
        if top + ROW_HEIGHT > o + visible {
            o = top + ROW_HEIGHT - visible;
        }
        o.clamp(0.0, max_offset)
    }

    /// The spaces whose names hold what is typed, trimmed and in any case; all of them for nothing.
    pub fn matches<T: Copy>(spaces: &[(T, String)], typed: &str) -> Vec<T> {
        let q = typed.trim().to_lowercase();
        spaces.iter().filter(|(_, name)| q.is_empty() || name.to_lowercase().contains(&q)).map(|(id, _)| *id).collect()
    }

    /// A space's symbol or picture glyph on its row's tile: white where white reads on it, else the
    /// tile's own hue darkened until it does (4.5:1). Arc 1.174 draws the icon white on dark Macs
    /// whatever the tile, so a light space colour (a peach, a mint, a bright green) left it barely
    /// visible (Cra #798).
    pub fn icon_color(tile: Rgba) -> Rgba {
        use super::little_strip::{MINIMUM_CONTRAST, contrast, readable};
        let white = Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
        if contrast(white, tile) >= MINIMUM_CONTRAST { white } else { readable(tile, tile, false) }
    }

    /// The row after (`step` 1) or before (-1) `selected`, round the list.
    pub fn step(selected: usize, step: isize, rows: usize) -> usize {
        if rows == 0 {
            return 0;
        }
        (selected as isize + step).rem_euclid(rows as isize) as usize
    }

    /// The menu's colours: Arc's navy menu under a dark strip, its light one under a light strip.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Tones {
        pub fill: Rgba,
        pub border: Rgba,
        /// The highlighted row.
        pub hover: Rgba,
        /// The magnifier, the ∧ and "No results".
        pub glyph: Rgba,
        pub placeholder: Rgba,
        /// The names and the search text.
        pub title: Rgba,
    }

    const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
        Rgba { r: r as f64 / 255.0, g: g as f64 / 255.0, b: b as f64 / 255.0, a: 1.0 }
    }

    /// Arc 1.174.3's menus, as Cra measured them (LittleChromeTones).
    pub fn tones(light: bool) -> Tones {
        if light {
            Tones {
                fill: rgb(0xFD, 0xFD, 0xFF),
                border: rgb(0xE9, 0xE9, 0xEA),
                hover: rgb(0xF6, 0xF6, 0xF8),
                glyph: rgb(0xBF, 0xBF, 0xC0),
                placeholder: rgb(0x91, 0x91, 0x92),
                title: rgb(0x31, 0x33, 0x34),
            }
        } else {
            let fill = rgb(5, 6, 37);
            // White, 18 % of the way to the menu's navy.
            let mix = |v: f64| 1.0 + (v - 1.0) * 0.18;
            Tones {
                fill,
                border: rgb(29, 30, 55),
                hover: rgb(22, 23, 52),
                glyph: rgb(80, 81, 102),
                placeholder: rgb(142, 143, 157),
                title: Rgba { r: mix(fill.r), g: mix(fill.g), b: mix(fill.b), a: 1.0 },
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const WINDOW: Rect = Rect::new(100.0, 200.0, 1400.0, 900.0);

        #[test]
        fn rows_are_46_points_tall() {
            assert_eq!(ROW_HEIGHT, 46.0);
            assert_eq!(HEADER_HEIGHT, 46.0);
            assert_eq!(list_height(2), 92.0);
            assert_eq!(list_height(7), 322.0);
        }

        #[test]
        fn long_lists_scroll() {
            assert_eq!(list_height(8), 350.0);
            assert_eq!(list_height(30), 350.0);
            // Down to the tenth of ten: the last row's bottom meets the list's.
            let o = scroll_offset(9, 0.0, 10);
            assert_eq!(o, (10 * 46 - 350) as f64);
            // Back up to the first: the top again.
            assert_eq!(scroll_offset(0, o, 10), 0.0);
            // A row already in view doesn't move the list.
            assert_eq!(scroll_offset(3, 0.0, 10), 0.0);
            assert_eq!(scroll_offset(4, 0.0, 5), 0.0);
        }

        #[test]
        fn no_results() {
            assert_eq!(list_height(0), 64.0);
            assert_eq!(frame(0, WINDOW).height, 110.0);
        }

        #[test]
        fn hangs_from_the_windows_top_right_corner() {
            let f = frame(10, WINDOW);
            assert_eq!(f.width, 244.0);
            assert_eq!(f.x + f.width, WINDOW.x + WINDOW.width - 4.0);
            assert_eq!(f.y + f.height, WINDOW.y + WINDOW.height - 4.0);
            assert_eq!(f.height, 396.0);
            assert_eq!(frame(2, WINDOW).height, 138.0);
        }

        #[test]
        fn one_space_has_no_chevron() {
            assert!(!shows_chevron(1));
            assert!(shows_chevron(2));
        }

        #[test]
        fn typing_keeps_the_spaces_whose_names_hold_it() {
            let spaces = [(1, "Victor".to_string()), (2, "Work".to_string()), (3, "Network".to_string())];
            assert_eq!(matches(&spaces, ""), vec![1, 2, 3]);
            assert_eq!(matches(&spaces, "  WOR "), vec![2, 3]);
            assert_eq!(matches(&spaces, "zz"), Vec::<i32>::new());
        }

        #[test]
        fn the_arrows_go_round_the_list() {
            assert_eq!(step(2, 1, 3), 0);
            assert_eq!(step(0, -1, 3), 2);
            assert_eq!(step(0, 1, 0), 0);
        }

        fn hex(h: &str) -> Rgba {
            crate::palette::hex::components(h).unwrap()
        }

        #[test]
        fn a_space_icon_reads_on_its_tile() {
            for tile in ["#FFE0D3", "#D9F2E8", "#226149", "#34C759", "#3634FF", "#FFFFFF", "#000000", "#888888"] {
                let fill = hex(tile);
                let icon = icon_color(fill);
                assert!(super::super::little_strip::contrast(icon, fill) >= 4.5, "icon on {tile}");
            }
        }

        #[test]
        fn a_space_icon_stays_white_where_white_reads() {
            let white = Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
            assert_eq!(icon_color(hex("#226149")), white);
            assert_eq!(icon_color(hex("#3634FF")), white);
        }

        #[test]
        fn on_a_light_tile_the_icon_is_the_space_colour_darkened() {
            let peach = hex("#FFE0D3");
            let icon = icon_color(peach);
            assert!(icon.r + icon.g + icon.b < peach.r + peach.g + peach.b);
            // The same hue: red stays the largest part, blue the smallest.
            assert!(icon.r > icon.g && icon.g > icon.b);
        }

        #[test]
        fn the_dark_menu_is_arcs_navy() {
            let t = tones(false);
            assert_eq!(t.fill, rgb(5, 6, 37));
            assert!(t.title.r > 0.8 && t.title.b > t.title.r);
            assert_eq!(tones(true).fill, rgb(0xFD, 0xFD, 0xFF));
        }
    }
}
