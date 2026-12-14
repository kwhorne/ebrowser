//! Peek and Little Windows, after Cra. A link from a pinned tab to another site (or Shift-clicked
//! anywhere) opens in a Peek: a card over the page, 80 % of its width, the page veiled behind it
//! and three buttons beside it (`PeekTrigger`, `PeekLayout`, `PeekExpand`). A Little Window is
//! Arc's Little Arc: a small window of its own for one page, opened with ⌥⌘N or a ⌥⌘-clicked link,
//! that can move into a space as a tab (`LittleWindowTrigger`, `LittleCard`, `LittleAddress`,
//! `LittleWindowTarget`, `LittleWindowArchive`).
//!
//! Rectangles here are AppKit's: y grows upwards from the bottom, as in Cra's CGRects.

use url::Url;

use crate::archive::{ArchiveReason, ArchivedItem};
use crate::settings::AppSettings;
use crate::sidebar::SidebarItem;
use crate::{Id, Timestamp};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect { x, y, width, height }
    }
    pub fn max_x(&self) -> f64 {
        self.x + self.width
    }
    pub fn max_y(&self) -> f64 {
        self.y + self.height
    }
    pub fn mid_x(&self) -> f64 {
        self.x + self.width / 2.0
    }
    pub fn mid_y(&self) -> f64 {
        self.y + self.height / 2.0
    }
    /// CGRect's `contains`: the max edges are outside.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.max_x() && y >= self.y && y < self.max_y()
    }
    fn inset(&self, d: f64) -> Rect {
        Rect::new(self.x + d, self.y + d, (self.width - 2.0 * d).max(0.0), (self.height - 2.0 * d).max(0.0))
    }
}

pub(crate) fn web_page(url: &str) -> Option<Url> {
    // WHATWG parsing finds a host in "https:///path"; Foundation, as Cra reads it, finds none.
    if url.split_once("://").is_some_and(|(_, rest)| rest.starts_with('/')) {
        return None;
    }
    let u = Url::parse(url).ok()?;
    (matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())).then_some(u)
}

/// A link to another host than the page's (Cra's `PinnedNavigation.linkLeavesHost`).
pub fn link_leaves_host(link: &str, page: &str) -> bool {
    let Some(to) = Url::parse(link).ok().and_then(|u| u.host_str().map(str::to_lowercase)).filter(|h| !h.is_empty()) else { return false };
    Some(to) != Url::parse(page).ok().and_then(|u| u.host_str().map(str::to_lowercase))
}

/// When a link opens in a Peek rather than loading in its tab.
pub mod trigger {
    use super::*;

    /// A click on `url` in the page `page`: Shift-clicked, it peeks when the setting says so; else
    /// a pinned tab's (or any tab's, with "Peek in every tab") link to another host, or one that
    /// asks for a new tab.
    pub fn opens(url: &str, page: &str, shift_click: bool, new_tab: bool, from_pinned: bool, settings: &AppSettings) -> bool {
        if web_page(url).is_none() {
            return false;
        }
        if shift_click {
            return settings.peek_on_shift_click;
        }
        settings.peek_links_to_other_sites && (settings.peek_in_every_tab || from_pinned) && (new_tab || link_leaves_host(url, page))
    }

    /// A page's pop-up (window.open, target=_blank) from a pinned tab peeks, unless it opened in
    /// the background or was let through after being blocked.
    pub fn pop_up_peeks(url: &str, page: &str, in_background: bool, reopened_from_blocked: bool, from_pinned: bool, settings: &AppSettings) -> bool {
        !in_background && !reopened_from_blocked && opens(url, page, false, true, from_pinned, settings)
    }

    /// A new-tab link inside the Peek leaves it for a tab of its own.
    pub fn leaves_peek(url: &str, shift_click: bool, new_tab: bool) -> bool {
        if !new_tab || shift_click {
            return false;
        }
        // WebKit loads the page (never ebrowser), under its own rules on what a page may open.
        Url::parse(url).ok().is_some_and(|u| matches!(u.scheme(), "http" | "https" | "file"))
    }
}

/// Where Expand (⌘O) puts the Peek's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeekExpand {
    NewTab,
    SourceTab,
}

impl PeekExpand {
    pub fn target(command_click: bool, has_source_tab: bool, settings: &AppSettings) -> PeekExpand {
        if command_click && has_source_tab && settings.peek_expand_in_source_tab { PeekExpand::SourceTab } else { PeekExpand::NewTab }
    }
}

/// Cra's `PeekLayout`, measured on Arc.
pub mod layout {
    use super::Rect;

    pub const WIDTH_FRACTION: f64 = 0.8;
    pub const VERTICAL_INSET: f64 = 12.0;
    pub const CORNER_RADIUS: f64 = 8.0;
    pub const BUTTON_WIDTH: f64 = 34.0;
    pub const BUTTON_HEIGHT: f64 = 33.0;
    pub const BUTTON_GAP: f64 = 13.0;
    pub const BUTTON_TOP: f64 = 7.0;
    pub const BUTTON_PITCH: f64 = 43.5;
    pub const BUTTON_COUNT: usize = 3;
    /// The page behind a Peek.
    pub const PAGE_ALPHA: f64 = 0.28;
    pub const PAGE_SCALE: f64 = 0.985;
    pub const DISMISS_INSET: f64 = 3.0;

    pub const OPEN_FADE_DURATION: f64 = 0.075;
    pub const OPEN_SCALE_DELAY: f64 = 0.016;
    pub const OPEN_SCALE_DURATION: f64 = 0.205;
    pub const OPEN_HEIGHT_DELAY: f64 = 0.028;
    pub const OPEN_HEIGHT_DURATION: f64 = 0.21;
    pub const OPEN_BUTTONS_DELAY: f64 = 0.075;
    pub const OPEN_BUTTONS_DURATION: f64 = 0.06;
    pub const OPEN_VEIL_DURATION: f64 = 0.18;
    pub const CLOSE_SCALE_DURATION: f64 = 0.16;
    pub const CLOSE_TO_AREA_DURATION: f64 = 0.12;
    pub const CLOSE_FADE_DELAY: f64 = 0.07;
    pub const CLOSE_FADE_DURATION: f64 = 0.09;
    pub const CLOSE_BUTTONS_DURATION: f64 = 0.05;
    pub const CLOSE_VEIL_DURATION: f64 = 0.2;
    /// A click this recent makes a 20 pt source for the card to grow from.
    pub const CLICK_SOURCE: f64 = 20.0;
    pub const CLICK_RECENCY: f64 = 1.0;

    pub fn open_duration() -> f64 {
        (OPEN_SCALE_DELAY + OPEN_SCALE_DURATION).max(OPEN_HEIGHT_DELAY + OPEN_HEIGHT_DURATION).max(OPEN_BUTTONS_DELAY + OPEN_BUTTONS_DURATION)
    }

    pub fn close_duration(scale: f64) -> f64 {
        scale.max(CLOSE_FADE_DELAY + CLOSE_FADE_DURATION)
    }

    /// Where a click closes the Peek: the page area, less a 3 pt band the window resizes from.
    pub fn dismiss_area(window: Rect, content_min_x: f64, content_max_x: Option<f64>) -> Rect {
        let inside = window.inset(DISMISS_INSET);
        let left = inside.x.max(window.x + content_min_x);
        let right = inside.max_x().min(window.x + content_max_x.unwrap_or(window.width));
        Rect::new(left, inside.y, (right - left).max(0.0), inside.height)
    }

    /// The page behind: alpha and scale.
    pub fn backdrop(veiled: bool, edge_to_edge: bool) -> (f64, f64) {
        (if veiled { PAGE_ALPHA } else { 1.0 }, if veiled && !edge_to_edge { PAGE_SCALE } else { 1.0 })
    }

    /// The window's content beside the sidebar.
    pub fn area(window_width: f64, window_height: f64, content_min_x: f64, content_max_x: Option<f64>) -> Rect {
        let max_x = content_max_x.unwrap_or(window_width);
        Rect::new(content_min_x, 0.0, (max_x - content_min_x).max(0.0), window_height)
    }

    pub fn card(area: Rect) -> Rect {
        let w = (area.width * WIDTH_FRACTION).round();
        Rect::new((area.mid_x() - w / 2.0).round(), area.y + VERTICAL_INSET, w, (area.height - 2.0 * VERTICAL_INSET).max(0.0))
    }

    /// Close, Expand and Add to Split, down the card's right side.
    pub fn buttons(card: Rect) -> Vec<Rect> {
        (0..BUTTON_COUNT)
            .map(|i| {
                let top = card.max_y() - BUTTON_TOP - i as f64 * BUTTON_PITCH;
                Rect::new(card.max_x() + BUTTON_GAP, ((top - BUTTON_HEIGHT) * 2.0).round() / 2.0, BUTTON_WIDTH, BUTTON_HEIGHT)
            })
            .collect()
    }

    /// A cubic Bézier timing curve.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Curve(pub f64, pub f64, pub f64, pub f64);

    impl Curve {
        pub const EASE_OUT: Curve = Curve(0.0, 0.0, 0.58, 1.0);
        pub const EASE_OUT_CUBIC: Curve = Curve(0.215, 0.61, 0.355, 1.0);
        pub const CLOSE: Curve = Curve(0.25, 0.25, 0.5, 1.0);

        pub fn at(&self, u: f64) -> f64 {
            let u = u.clamp(0.0, 1.0);
            if u == 0.0 || u == 1.0 {
                return u;
            }
            let bez = |t: f64, a: f64, b: f64| 3.0 * a * t * (1.0 - t) * (1.0 - t) + 3.0 * b * t * t * (1.0 - t) + t * t * t;
            let (mut lo, mut hi, mut t) = (0.0, 1.0, u);
            for _ in 0..40 {
                t = (lo + hi) / 2.0;
                if bez(t, self.0, self.2) < u { lo = t } else { hi = t }
            }
            bez(t, self.1, self.3)
        }
    }

    pub fn progress(t: f64, delay: f64, duration: f64, curve: Curve) -> f64 {
        if duration > 0.0 {
            curve.at((t - delay) / duration)
        } else if t >= delay {
            1.0
        } else {
            0.0
        }
    }

    /// Between `source` and `card`: the centre and width `p` of the way, the height `q`.
    pub fn frame(source: Rect, card: Rect, p: f64, q: f64) -> Rect {
        let cx = source.mid_x() + (card.mid_x() - source.mid_x()) * p;
        let cy = source.mid_y() + (card.mid_y() - source.mid_y()) * p;
        let w = source.width + (card.width - source.width) * p;
        let h = source.height + (card.height - source.height) * q;
        Rect::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    /// One frame of the opening or closing.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Moment {
        pub frame: Rect,
        pub source_opacity: f64,
        pub buttons_opacity: f64,
    }

    pub fn opening(source: Rect, card: Rect, t: f64) -> Moment {
        let p = progress(t, OPEN_SCALE_DELAY, OPEN_SCALE_DURATION, Curve::EASE_OUT_CUBIC);
        let q = progress(t, OPEN_HEIGHT_DELAY, OPEN_HEIGHT_DURATION, Curve::EASE_OUT_CUBIC);
        Moment {
            frame: frame(source, card, p, q),
            source_opacity: 1.0 - progress(t, 0.0, OPEN_FADE_DURATION, Curve::EASE_OUT),
            buttons_opacity: progress(t, OPEN_BUTTONS_DELAY, OPEN_BUTTONS_DURATION, Curve::EASE_OUT),
        }
    }

    pub fn closing(card: Rect, source: Rect, t: f64, duration: f64) -> Moment {
        let p = progress(t, 0.0, duration, Curve::CLOSE);
        Moment {
            frame: frame(card, source, p, p),
            source_opacity: progress(t, CLOSE_FADE_DELAY, CLOSE_FADE_DURATION, Curve::EASE_OUT),
            buttons_opacity: 1.0 - progress(t, 0.0, CLOSE_BUTTONS_DURATION, Curve::EASE_OUT),
        }
    }

    /// Where the card grows from: a 20 pt square round a click just made in the page, else None
    /// (it then grows from the whole area).
    pub fn click_origin(pointer: Option<(f64, f64)>, since_mouse_down: f64, page: Rect) -> Option<Rect> {
        let (px, py) = pointer?;
        if since_mouse_down >= CLICK_RECENCY || !page.contains(px, py) || page.width < CLICK_SOURCE || page.height < CLICK_SOURCE {
            return None;
        }
        let x = (px - CLICK_SOURCE / 2.0).max(page.x).min(page.max_x() - CLICK_SOURCE);
        let y = (py - CLICK_SOURCE / 2.0).max(page.y).min(page.max_y() - CLICK_SOURCE);
        Some(Rect::new(x, y, CLICK_SOURCE, CLICK_SOURCE))
    }
}

/// A ⌥⌘-clicked link opens in a Little Window when the setting is on: ⌥⌘ and nothing else of
/// ⇧⌃⌥⌘, a click in this page in the last 2 s, and a web page.
pub fn little_window_opens(url: &str, shift: bool, control: bool, option: bool, command: bool, click_age: f64, enabled: bool) -> bool {
    /// Cra's `LinkSplitClick.freshness`.
    const FRESHNESS: f64 = 2.0;
    enabled && option && command && !shift && !control && (0.0..=FRESHNESS).contains(&click_age) && web_page(url).is_some()
}

/// The Little Window's address: the host without a leading "www.", for web pages only.
pub fn little_address_host(url: &str) -> Option<String> {
    let u = web_page(url)?;
    let host = match u.host()? {
        url::Host::Ipv6(a) => return Some(format!("[{a}]")),
        h => h.to_string(),
    };
    Some(host.strip_prefix("www.").map(str::to_string).unwrap_or(host))
}

/// Plain http: the address shows an open padlock.
pub fn little_address_insecure(url: &str) -> bool {
    Url::parse(url).ok().is_some_and(|u| u.scheme() == "http" && u.host_str().is_some_and(|h| !h.is_empty()))
}

/// ⌥⌘N's card: 490 × 329 in the screen's top-right corner, 20 pt in.
pub mod card {
    use super::Rect;

    pub const WIDTH: f64 = 490.0;
    pub const HEIGHT: f64 = 329.0;
    pub const MARGIN: f64 = 20.0;
    /// A Little Window's page size, and the smallest it goes.
    pub const DEFAULT_SIZE: (f64, f64) = (1400.0, 900.0);
    pub const LEGACY_DEFAULT_SIZE: (f64, f64) = (1000.0, 700.0);
    pub const MIN_SIZE: (f64, f64) = (480.0, 360.0);
    pub const BAR_HEIGHT: f64 = 46.0;

    pub fn frame(visible: Rect) -> Rect {
        let (w, h) = (WIDTH.min(visible.width), HEIGHT.min(visible.height));
        let x = visible.x.max(visible.max_x() - MARGIN - w);
        let y = visible.y.max(visible.max_y() - MARGIN - h);
        Rect::new(x, y, w, h)
    }

    /// The window grown to `size` for a page, keeping the card's top-right corner, on screen.
    pub fn expanded(card: Rect, size: (f64, f64), visible: Rect) -> Rect {
        let w = size.0.min(visible.width - 2.0 * MARGIN).max(0.0);
        let h = size.1.min(visible.height - 2.0 * MARGIN).max(0.0);
        let x = (card.max_x() - w).min(visible.max_x() - w).max(visible.x);
        let y = (card.max_y() - h).min(visible.max_y() - h).max(visible.y);
        Rect::new(x, y, w, h)
    }

    /// The size a Little Window opens at: the one saved, unless it is the old default.
    pub fn open_size(saved: Option<(f64, f64)>) -> (f64, f64) {
        saved.filter(|s| *s != LEGACY_DEFAULT_SIZE).map_or(DEFAULT_SIZE, |(w, h)| (w.max(MIN_SIZE.0), h.max(MIN_SIZE.1)))
    }
}

/// The space a Little Window's page goes to with "Open in": the one picked in its menu, else one
/// remembered for its site, else the space last used.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LittleWindowTarget {
    picked: Option<Id>,
    remembered: Option<Id>,
}

impl LittleWindowTarget {
    pub fn new(requested: Option<Id>, remembered: Option<Id>) -> LittleWindowTarget {
        LittleWindowTarget { picked: requested, remembered: if requested.is_none() { remembered } else { None } }
    }
    pub fn pick(&mut self, id: Id) {
        self.picked = Some(id);
        self.remembered = None;
    }
    pub fn forget(&mut self, exists: impl Fn(Id) -> bool) {
        if self.picked.is_some_and(|p| !exists(p)) {
            self.picked = None;
        }
        if self.remembered.is_some_and(|r| !exists(r)) {
            self.remembered = None;
        }
    }
    pub fn space(&self, last_used: Id) -> Id {
        self.picked.or(self.remembered).unwrap_or(last_used)
    }
}

/// Settings ▸ "Archive Little Windows after": an idle Little Window closes on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LittleWindowArchive {
    OneHour,
    SixHours,
    TwelveHours,
}

impl LittleWindowArchive {
    pub fn seconds(self) -> f64 {
        match self {
            LittleWindowArchive::OneHour => 3600.0,
            LittleWindowArchive::SixHours => 6.0 * 3600.0,
            LittleWindowArchive::TwelveHours => 12.0 * 3600.0,
        }
    }
    pub fn expired(self, idle_seconds: f64, is_key: bool) -> bool {
        !is_key && idle_seconds >= self.seconds()
    }
}

/// A Little Window's page, closed: into the Archive at the top, marked as from a Little Window so
/// restoring puts it in the focused space (Cra's `archiveLittleWindowPage`).
pub fn archive_little_window_page(archive: &mut crate::archive::Archive, url: &str, title: &str, now: Timestamp) {
    let item = SidebarItem::new_tab(url, title, None);
    archive.insert(
        0,
        ArchivedItem {
            archived_at: now,
            reason: ArchiveReason::Manual,
            source_space_id: None,
            was_pinned: false,
            item,
            from_little_window: Some(true),
            source_folder_id: None,
            source_index: None,
            source_profile: None,
        },
    );
    archive.truncate(crate::archive::ARCHIVE_KEPT);
}

/// Esc over a Peek whose page has the keys (Cra's PeekEscapePresses): the page has it first. A
/// page that keeps it (a dialog of its own, Gmail's compose) holds the Peek with the "Confirm" pill
/// for a second; one that leaves it, or doesn't answer, closes the Peek. A second Esc while the
/// first waits, or while the pill shows, closes it at once.
pub mod escape {
    /// How long the page has to answer (Cra's UseBothPresses.answerTime).
    pub const ANSWER_TIME: f64 = crate::key_bindings::UseBothPresses::ANSWER_TIME;

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Presses {
        waiting: Option<f64>,
    }

    impl Presses {
        /// Esc with none of ⇧⌃⌥⌘.
        pub fn is_escape(key_code: u16, modifiers: u64) -> bool {
            use crate::key_bindings::{COMMAND, CONTROL, OPTION, SHIFT};
            key_code == 53 && modifiers & (SHIFT | CONTROL | OPTION | COMMAND) == 0
        }

        /// A press at `time`: true when it closes the Peek now; false when the page has it first.
        /// A held key's repeat does neither.
        pub fn before_page(&mut self, time: f64, holding: bool, repeat: bool) -> bool {
            if repeat {
                return false;
            }
            if holding || self.waiting.is_some() {
                self.waiting = None;
                return true;
            }
            self.waiting = Some(time);
            false
        }

        /// Whether a press is waiting for the page's answer.
        pub fn waiting(&self) -> bool {
            self.waiting.is_some()
        }

        /// The page left the press, or never answered: the Peek closes. False when none waited.
        pub fn page_left(&mut self) -> bool {
            self.waiting.take().is_some()
        }

        /// The page kept the press: true when the pill should hold the Peek.
        pub fn page_kept(&mut self, holding: bool) -> bool {
            self.waiting.take().is_some() && !holding
        }
    }
}

/// Why a Peek's close waits for a second one (Arc 1.173.1's DismissConfirmationReason, Cra's
/// PeekCloseHold): Close widens into Arc's red "Confirm" pill until the second close or a timeout.
pub mod close_hold {
    /// What asked the Peek to close (Arc's DismissMechanism).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Attempt {
        /// Esc; it asks for a confirmation when the page kept it.
        Escape { prefers_confirmation: bool },
        CloseButton,
        /// A click on the page around the card.
        Background,
        /// ⌘W, Close Tab or Close Window.
        CloseShortcut,
        Swipe,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Hold {
        Escape,
        /// The page uses the camera or microphone: closing would hang up its call.
        MediaInput,
    }

    /// The next state after `attempt`, or None when the Peek closes now. While a pill is up, Esc,
    /// Close and ⌘W close; a click outside or a swipe keeps a call's pill and ends an Esc's. With
    /// no pill up, Esc waits only when it asks to, everything else only during a call.
    pub fn after(attempt: Attempt, holding: Option<Hold>, capturing_media: bool) -> Option<Hold> {
        if let Some(holding) = holding {
            return match attempt {
                Attempt::Background | Attempt::Swipe => (holding != Hold::Escape).then_some(holding),
                _ => None,
            };
        }
        match attempt {
            Attempt::Escape { prefers_confirmation } => prefers_confirmation.then_some(Hold::Escape),
            _ => capturing_media.then_some(Hold::MediaInput),
        }
    }

    impl Hold {
        /// How long the pill waits (Arc's dismissConfirmationReset).
        pub fn timeout(self) -> f64 {
            if self == Hold::MediaInput { 10.0 } else { 1.0 }
        }
        pub fn symbol(self) -> &'static str {
            if self == Hold::MediaInput { "phone.down.fill" } else { "xmark" }
        }
        pub fn help(self) -> &'static str {
            if self == Hold::MediaInput { "Hang up" } else { "Close" }
        }
    }
}

/// Arc's two-finger swipe that dismisses a Peek (Cra's PeekSwipe, GitHub #944): over the page
/// around the card, fingers moving right take hold of it, shrinking it and sliding it right; back
/// past where they started it grows a little. Let go far enough right and the Peek closes from
/// where the swipe left it; anywhere else the card settles back in 0.19 s.
pub mod swipe {
    use super::Rect;
    use super::layout::{Curve, progress};

    /// Finger travel for the whole shrink (progress 1) or grow (−1).
    pub const FULL_TRAVEL: f64 = 100.0;
    /// Travel to the right a swipe needs when it ends to close the Peek (Little Arc's 60 pt).
    pub const CLOSE_TRAVEL: f64 = 60.0;
    pub const SHRUNK_SCALE: f64 = 0.964;
    pub const GROWN_SCALE: f64 = 1.036;
    pub const SHRINK_SHIFT: f64 = 0.91;
    pub const GROW_SHIFT: f64 = 0.90;
    pub const COLUMN_SHRINK_SHIFT: f64 = 0.64;
    pub const COLUMN_GROW_SHIFT: f64 = 0.78;
    pub const SETTLE_DURATION: f64 = 0.19;
    const SETTLE_CURVE: Curve = Curve(1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0, 1.0);
    /// Travel before the swipe decides whether it is sideways.
    const SLOP: f64 = 6.0;

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
    pub enum State {
        #[default]
        Idle,
        Undecided,
        Tracking,
        Ignored,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Outcome {
        Close,
        Settle,
    }

    #[derive(Clone, Copy, Debug, Default)]
    pub struct Swipe {
        pub state: State,
        travel_x: f64,
        travel_y: f64,
    }

    impl Swipe {
        /// −1 (grown all the way) … 1 (shrunk all the way).
        pub fn progress(&self) -> f64 {
            (self.travel_x / FULL_TRAVEL).clamp(-1.0, 1.0)
        }

        /// Two fingers touched.
        pub fn begin(&mut self) {
            *self = Swipe { state: State::Undecided, ..Default::default() };
        }

        /// One scroll event; `inverted` is natural scrolling. Whether the card follows now.
        pub fn move_by(&mut self, dx: f64, dy: f64, inverted: bool) -> bool {
            if !matches!(self.state, State::Undecided | State::Tracking) {
                return false;
            }
            let sign = if inverted { 1.0 } else { -1.0 };
            self.travel_x += dx * sign;
            self.travel_y += dy * sign;
            if self.state == State::Undecided {
                if self.travel_x.abs().max(self.travel_y.abs()) <= SLOP {
                    return false;
                }
                self.state = if self.travel_x.abs() > self.travel_y.abs() * 1.2 && self.travel_x > 0.0 { State::Tracking } else { State::Ignored };
            }
            self.state == State::Tracking
        }

        /// The fingers let go; None when the card never followed them.
        pub fn end(&mut self, cancelled: bool) -> Option<Outcome> {
            let tracking = self.state == State::Tracking;
            self.state = State::Idle;
            tracking.then_some(if !cancelled && self.travel_x >= CLOSE_TRAVEL { Outcome::Close } else { Outcome::Settle })
        }
    }

    pub fn scale(progress: f64) -> f64 {
        let p = progress.clamp(-1.0, 1.0);
        if p >= 0.0 { 1.0 - (1.0 - SHRUNK_SCALE) * p } else { 1.0 + (GROWN_SCALE - 1.0) * -p }
    }

    /// Where `card` (its resting frame, y up) is at `progress`.
    pub fn card(card: Rect, progress: f64) -> Rect {
        let s = scale(progress);
        let dw = card.width * (s - 1.0);
        let shift = -dw * if s < 1.0 { SHRINK_SHIFT } else { GROW_SHIFT };
        let (w, h) = (card.width * s, card.height * s);
        Rect::new(card.mid_x() + shift - w / 2.0, card.mid_y() - h / 2.0, w, h)
    }

    /// Where the button `column` beside `card` is: the same size, against the card sideways, its
    /// top with the card's top.
    pub fn column(column: Rect, card_rest: Rect, progress: f64) -> Rect {
        let moved = card(card_rest, progress);
        let dw = moved.width - card_rest.width;
        let dx = dw * if dw < 0.0 { COLUMN_SHRINK_SHIFT } else { COLUMN_GROW_SHIFT };
        Rect::new(column.x + dx, column.y + (moved.max_y() - card_rest.max_y()), column.width, column.height)
    }

    /// The progress `t` seconds into settling back from `from`.
    pub fn settling(from: f64, t: f64) -> f64 {
        from * (1.0 - progress(t, 0.0, SETTLE_DURATION, SETTLE_CURVE))
    }
}

#[cfg(test)]
mod tests {
    use super::layout::*;
    use super::*;

    #[test]
    fn a_call_holds_the_close_until_close_or_esc_and_a_click_outside_keeps_it() {
        use close_hold::{Attempt, Hold, after};
        {
            // Esc: the page first; kept, the pill; left, closed; twice, closed.
            use super::escape::Presses;
            assert!(Presses::is_escape(53, 0));
            assert!(!Presses::is_escape(53, crate::key_bindings::SHIFT));
            let mut e = Presses::default();
            assert!(!e.before_page(1.0, false, false));
            assert!(e.waiting());
            assert!(e.page_kept(false));
            assert!(!e.waiting());
            // The pill shows: the next Esc closes.
            assert!(e.before_page(1.5, true, false));
            let mut e = Presses::default();
            assert!(!e.before_page(1.0, false, false));
            assert!(e.page_left());
            assert!(!e.page_left());
            // Pressed again before the page answered: closed now, the answer dropped.
            assert!(!e.before_page(2.0, false, false));
            assert!(e.before_page(2.1, false, false));
            assert!(!e.page_kept(false));
            assert!(!e.before_page(3.0, false, true));
        }
        assert_eq!(after(Attempt::CloseButton, None, false), None);
        assert_eq!(after(Attempt::Background, None, true), Some(Hold::MediaInput));
        assert_eq!(after(Attempt::Background, Some(Hold::MediaInput), true), Some(Hold::MediaInput));
        assert_eq!(after(Attempt::Swipe, Some(Hold::MediaInput), true), Some(Hold::MediaInput));
        assert_eq!(after(Attempt::CloseShortcut, Some(Hold::MediaInput), true), None);
        assert_eq!(after(Attempt::Escape { prefers_confirmation: false }, Some(Hold::MediaInput), true), None);
        assert_eq!(after(Attempt::Escape { prefers_confirmation: true }, None, false), Some(Hold::Escape));
        assert_eq!(after(Attempt::Background, Some(Hold::Escape), false), None);
        assert_eq!(Hold::MediaInput.timeout(), 10.0);
    }

    #[test]
    fn a_swipe_right_shrinks_the_card_and_closes_past_60_points() {
        let mut s = swipe::Swipe::default();
        s.begin();
        // Natural scrolling: the event's delta is the fingers' own way.
        assert!(!s.move_by(4.0, 0.0, true));
        assert!(s.move_by(40.0, 2.0, true));
        let card = Rect::new(100.0, 50.0, 1000.0, 800.0);
        let moved = swipe::card(card, s.progress());
        assert!(moved.width < card.width && moved.mid_x() > card.mid_x());
        assert!(s.move_by(20.0, 0.0, true));
        assert_eq!(s.end(false), Some(swipe::Outcome::Close));
        // Up first: ignored; to the left first: ignored.
        s.begin();
        assert!(!s.move_by(0.0, 20.0, true));
        assert_eq!(s.end(false), None);
        s.begin();
        assert!(!s.move_by(-20.0, 0.0, true));
        // Short of 60: it settles back.
        s.begin();
        s.move_by(30.0, 0.0, true);
        assert_eq!(s.end(false), Some(swipe::Outcome::Settle));
        assert!((swipe::settling(0.3, swipe::SETTLE_DURATION)).abs() < 1e-9);
    }

    const PAGE: &str = "http://127.0.0.1:8765/lab.html";
    const OTHER: &str = "http://localhost:8765/other.html";
    const SAME: &str = "http://127.0.0.1:8765/same.html";

    fn opens(url: &str, shift: bool, new_tab: bool, pinned: bool, change: impl Fn(&mut AppSettings)) -> bool {
        let mut s = AppSettings::default();
        change(&mut s);
        trigger::opens(url, PAGE, shift, new_tab, pinned, &s)
    }

    /// Cra's PeekTriggerTests.
    #[test]
    fn when_a_link_peeks() {
        let none = |_: &mut AppSettings| {};
        assert!(opens(OTHER, false, false, true, none));
        assert!(opens(OTHER, false, true, true, none));
        assert!(!opens(SAME, false, false, true, none));
        assert!(opens(SAME, false, true, true, none), "a new-tab link peeks on the same host");
        assert!(!opens(OTHER, false, false, false, none), "Today tabs load");
        assert!(!opens(SAME, false, true, false, none));
        assert!(opens(OTHER, false, false, false, |s| s.peek_in_every_tab = true));
        assert!(opens(SAME, true, false, false, none), "Shift-click peeks from any tab");
        assert!(!opens(SAME, true, false, true, |s| s.peek_on_shift_click = false));
        assert!(!opens(OTHER, false, false, true, |s| s.peek_links_to_other_sites = false));
        assert!(!opens("file:///tmp/a.html", false, true, true, none));
        assert!(!opens("cra://settings", true, false, true, none));
        let s = AppSettings::default();
        assert!(trigger::pop_up_peeks(OTHER, PAGE, false, false, true, &s));
        assert!(trigger::pop_up_peeks(SAME, PAGE, false, false, true, &s));
        assert!(!trigger::pop_up_peeks(OTHER, PAGE, false, false, false, &s));
        assert!(!trigger::pop_up_peeks(OTHER, PAGE, true, false, true, &s));
        assert!(!trigger::pop_up_peeks(OTHER, PAGE, false, true, true, &s));
        assert!(!trigger::pop_up_peeks("about:blank", PAGE, false, false, true, &s));
        assert!(!trigger::pop_up_peeks("", PAGE, false, false, true, &s));
        assert!(trigger::leaves_peek(OTHER, false, true));
        assert!(trigger::leaves_peek("HTTPS://example.org/", false, true));
        assert!(trigger::leaves_peek("file:///tmp/a.html", false, true));
        assert!(!trigger::leaves_peek(OTHER, false, false));
        assert!(!trigger::leaves_peek(OTHER, true, false));
        assert!(!trigger::leaves_peek("about:blank", false, true));
        assert!(!trigger::leaves_peek("javascript:alert(1)", false, true));
        assert!(!trigger::leaves_peek("", false, true));
    }

    /// Cra's PeekLayoutTests, measured on Arc.
    #[test]
    fn the_card_and_buttons_sit_as_arcs() {
        let card = layout::card(area(1728.0, 1084.0, 347.0, None));
        assert_eq!(card, Rect::new(485.0, 12.0, 1105.0, 1060.0));
        let buttons = layout::buttons(card);
        let tops: Vec<f64> = buttons.iter().map(|b| 1084.0 - b.max_y()).collect();
        assert!(buttons.iter().all(|b| b.x == 1603.0 && b.width == 34.0 && b.height == 33.0));
        assert!(tops.iter().zip([19.0, 63.0, 106.0]).all(|(a, b)| (a - b).abs() <= 0.5), "{tops:?}");
        let hidden = layout::card(area(1728.0, 1084.0, 0.0, None));
        assert_eq!((hidden.mid_x(), hidden.width), (864.0, (1728.0f64 * 0.8).round()));
    }

    #[test]
    fn clicks_near_the_edge_resize_and_the_sidebar_is_the_sidebars() {
        let window = Rect::new(100.0, 80.0, 1100.0, 760.0);
        let a = dismiss_area(window, 0.0, None);
        for d in [1.0, 2.0, 2.99] {
            assert!(!a.contains(window.max_x() - d, window.mid_y()) && !a.contains(window.x + d, window.mid_y()));
            assert!(!a.contains(window.mid_x(), window.max_y() - d) && !a.contains(window.mid_x(), window.y + d));
        }
        assert!(a.contains(window.max_x() - 4.0, window.mid_y()) && a.contains(window.x + 4.0, window.mid_y()));
        let window = Rect::new(0.0, 33.0, 1728.0, 1084.0);
        let a = dismiss_area(window, 236.0, None);
        for x in [1.0, 6.0, 114.0, 235.0] {
            assert!(!a.contains(x, 600.0), "sidebar at {x}");
        }
        for x in [236.0, 300.0, 1724.99] {
            assert!(a.contains(x, 600.0), "page at {x}");
        }
        assert_eq!(dismiss_area(window, 0.0, None).x, 3.0);
        assert_eq!(backdrop(true, false), (0.28, 0.985));
        assert_eq!(backdrop(false, false), (1.0, 1.0));
    }

    #[test]
    fn it_grows_from_the_area_and_back() {
        let a = area(1728.0, 1084.0, 347.0, None);
        let card = layout::card(a);
        assert_eq!(opening(a, card, 0.0).frame, a);
        assert_eq!(opening(a, card, open_duration()).frame, card);
        assert_eq!(closing(card, a, CLOSE_TO_AREA_DURATION, CLOSE_TO_AREA_DURATION).frame, a);
        for c in [Curve::EASE_OUT, Curve::EASE_OUT_CUBIC, Curve::CLOSE] {
            assert!(c.at(0.0) == 0.0 && c.at(1.0) == 1.0 && c.at(-1.0) == 0.0 && c.at(2.0) == 1.0);
            assert!(c.at(0.25) < c.at(0.5) && c.at(0.5) < c.at(0.75));
        }
        let page = Rect::new(0.0, 0.0, 800.0, 600.0);
        assert_eq!(click_origin(Some((5.0, 300.0)), 0.2, page), Some(Rect::new(0.0, 290.0, 20.0, 20.0)));
        assert_eq!(click_origin(Some((5.0, 300.0)), 1.2, page), None);
    }

    /// Cra's LittleWindowTriggerTests and LittleAddressTests.
    #[test]
    fn little_windows_open_on_option_command_clicks() {
        let link = "https://example.com/a";
        assert!(little_window_opens(link, false, false, true, true, 0.05, true));
        assert!(!little_window_opens(link, false, false, true, true, 0.05, false));
        assert!(!little_window_opens(link, false, false, false, true, 0.05, true));
        assert!(!little_window_opens(link, true, false, true, true, 0.05, true));
        assert!(!little_window_opens(link, false, true, true, true, 0.05, true));
        assert!(little_window_opens(link, false, false, true, true, 2.0, true));
        assert!(!little_window_opens(link, false, false, true, true, 2.01, true));
        assert!(!little_window_opens(link, false, false, true, true, -1.0, true));
        for url in ["file:///tmp/a.html", "cra://settings", "spotify:track:1", ""] {
            assert!(!little_window_opens(url, false, false, true, true, 0.0, true), "{url}");
        }
        assert_eq!(little_address_host("http://cra-measure.lvh.me:47110/page?e=link1").as_deref(), Some("cra-measure.lvh.me"));
        assert_eq!(little_address_host("https://www.example.com/x").as_deref(), Some("example.com"));
        assert_eq!(little_address_host("https://wwwx.example.com/").as_deref(), Some("wwwx.example.com"));
        assert_eq!(little_address_host("http://[::1]:8080/index.html").as_deref(), Some("[::1]"));
        assert_eq!(little_address_host("https://reader:secret@example.com/feed").as_deref(), Some("example.com"));
        for url in ["about:blank", "file:///Users/me/notes.html", "data:text/html,hello", "", "https:///path"] {
            assert_eq!(little_address_host(url), None, "{url}");
        }
        assert!(little_address_insecure("HTTP://EXAMPLE.COM/"));
        assert!(!little_address_insecure("https://example.com/") && !little_address_insecure("http:") && !little_address_insecure(""));
    }

    /// Cra's LittleCardTests.
    #[test]
    fn the_card_sits_top_right_and_grows_from_its_corner() {
        let visible = Rect::new(0.0, 0.0, 1728.0, 1084.0);
        let f = card::frame(visible);
        assert_eq!(f, Rect::new(1218.0, 735.0, 490.0, 329.0));
        let e = card::expanded(f, (1185.0, 832.0), visible);
        assert_eq!((e.max_x(), e.max_y(), e.x, e.width, e.height), (f.max_x(), f.max_y(), 523.0, 1185.0, 832.0));
        let small = Rect::new(0.0, 0.0, 1280.0, 775.0);
        let c = card::frame(small);
        let g = card::expanded(c, (1400.0, 900.0), small);
        assert_eq!((g.width, g.height, g.max_x(), g.max_y()), (1240.0, 735.0, c.max_x(), c.max_y()));
        let left = Rect::new(-1920.0, 0.0, 1920.0, 1055.0);
        let l = card::frame(left);
        assert_eq!((l.max_x(), l.max_y()), (-20.0, 1035.0));
        assert_eq!(card::open_size(None), (1400.0, 900.0));
        assert_eq!(card::open_size(Some((1000.0, 700.0))), (1400.0, 900.0));
        assert_eq!(card::open_size(Some((300.0, 800.0))), (480.0, 800.0));
    }

    #[test]
    fn a_little_windows_space_and_archive() {
        let (a, b, last) = (Id::new(), Id::new(), Id::new());
        let mut t = LittleWindowTarget::new(None, Some(a));
        assert_eq!(t.space(last), a);
        t.pick(b);
        assert_eq!(t.space(last), b);
        t.forget(|id| id != b);
        assert_eq!(t.space(last), last);
        assert!(LittleWindowArchive::SixHours.expired(6.0 * 3600.0, false));
        assert!(!LittleWindowArchive::SixHours.expired(6.0 * 3600.0, true));
        let mut archive = crate::archive::Archive::new();
        archive_little_window_page(&mut archive, "https://example.com/", "Example", "2026-12-12T10:00:00Z".parse().unwrap());
        assert_eq!(archive[0].from_little_window, Some(true));
        assert_eq!(archive[0].item.tab().unwrap().url, "https://example.com/");
    }
}
