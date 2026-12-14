//! Arc's tab switcher (⌃⇥, ⌃⇧⇥): a panel of the space's recent tabs, newest first, that
//! picks one when the held key goes up (Cra's TabSwitcher, TabSwitcherKeys, RecentTabOrder,
//! SwitcherSplitLayout and TabSwitcherMetrics, measured on Arc 1.171–1.172).

use crate::codec::Id;

/// At most this many cards.
pub const MAX_ITEMS: usize = 5;
/// ⌃⇥ to panel: Arc showed it 0.18–0.26 s after the key; a quick tap never shows it.
pub const SHOW_DELAY: f64 = 0.15;
pub const CARD: (f64, f64) = (180.0, 158.0);
pub const THUMBNAIL: (f64, f64) = (158.0, 105.0);
/// From the card's top left.
pub const THUMBNAIL_ORIGIN: (f64, f64) = (11.5, 12.0);
pub const CARD_SPACING: f64 = 2.0;
pub const PADDING_H: f64 = 16.5;
pub const PADDING_V: f64 = 16.0;
pub const CORNER_RADIUS: f64 = 26.0;
pub const CARD_CORNER_RADIUS: f64 = 8.0;
pub const THUMBNAIL_CORNER_RADIUS: f64 = 6.5;
pub const FAVICON: f64 = 16.0;
pub const PANE_CORNER_RADIUS: f64 = 4.5;
/// Room around the panel for its shadow: the window is this much larger on each side.
pub const SHADOW_MARGIN: f64 = 40.0;
/// A split's panes inside its frame.
pub const PANE_INSET: f64 = 4.0;
pub const PANE_GAP: f64 = 4.0;

/// The panel's slab for `count` cards.
pub fn panel_size(count: usize) -> (f64, f64) {
    let n = count.max(1) as f64;
    (PADDING_H * 2.0 + n * CARD.0 + (n - 1.0) * CARD_SPACING, PADDING_V * 2.0 + CARD.1)
}

/// The panel's window, with room for the shadow.
pub fn window_size(count: usize) -> (f64, f64) {
    let (w, h) = panel_size(count);
    (w + SHADOW_MARGIN * 2.0, h + SHADOW_MARGIN * 2.0)
}

/// What a key does while the switcher is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Move(i32),
    Commit,
    Cancel,
}

/// Tab / ⇧Tab and → / ← move (wrapping), Return or Enter switches, Esc cancels. ` steps back as
/// in macOS's ⌘⇥ and in Arc, ⇧` forward (the key above Tab, another key code on ISO keyboards).
pub fn key_action(key_code: u16, shift: bool) -> Option<KeyAction> {
    match key_code {
        48 => Some(KeyAction::Move(if shift { -1 } else { 1 })),
        50 | 10 => Some(KeyAction::Move(if shift { 1 } else { -1 })),
        124 => Some(KeyAction::Move(1)),
        123 => Some(KeyAction::Move(-1)),
        53 => Some(KeyAction::Cancel),
        36 | 76 => Some(KeyAction::Commit),
        _ => None,
    }
}

/// Whether the switcher lists a pane: only open tabs. A pinned tab or favorite counts while its
/// page is loaded, but a favorite closed with ⌘W leaves it although its page keeps running. The
/// tab on screen always counts.
pub fn lists_pane(selected: bool, pinned: bool, loaded: bool, closed_with_cmd_w: bool) -> bool {
    selected || ((!pinned || loaded) && !closed_with_cmd_w)
}

/// One card: a tab, or a split with its panes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// The tab, or the split.
    pub id: Id,
    /// The tabs the card shows, in pane order (just the tab for a tab).
    pub panes: Vec<Id>,
    /// Where picking the card goes: the tab, or the split's pane on screen or shown last.
    pub opens: Id,
    pub is_split: bool,
}

/// The cards for `recent`: the tab on screen first, then the tabs shown before it, newest first.
/// `split_of` gives a tab's split and the split's panes in order; `lists` says whether a pane
/// counts. A split is one card, placed where its newest pane is.
pub fn cards(recent: &[Id], current: Option<Id>, split_of: impl Fn(Id) -> Option<(Id, Vec<Id>)>, lists: impl Fn(Id) -> bool) -> Vec<Card> {
    let mut out: Vec<Card> = Vec::new();
    for &tab in recent {
        if !lists(tab) {
            continue;
        }
        let (id, panes, is_split) = match split_of(tab) {
            Some((split, panes)) => (split, panes, true),
            None => (tab, vec![tab], false),
        };
        if out.iter().any(|c| c.id == id || c.panes.contains(&tab)) {
            continue;
        }
        let opens = current.filter(|c| panes.contains(c)).unwrap_or(tab);
        out.push(Card { id, panes, opens, is_split });
    }
    // The card on screen leads.
    if let Some(i) = out.iter().position(|c| current.is_some_and(|t| c.panes.contains(&t))) {
        let c = out.remove(i);
        out.insert(0, c);
    }
    out
}

/// The card picked first: ⌃⇥ the one after the card on screen, ⌃⇧⇥ the last.
pub fn first_index(cards: &[Card], current: Option<Id>, forward: bool) -> usize {
    let n = cards.len();
    if n == 0 {
        return 0;
    }
    if forward {
        let on_screen = current.is_some_and(|t| cards[0].panes.contains(&t));
        if on_screen { 1 % n } else { 0 }
    } else {
        n - 1
    }
}

/// `index` moved by `delta`, wrapping.
pub fn step(index: usize, delta: i32, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    let n = count as i64;
    (((index as i64 + delta as i64) % n + n) % n) as usize
}

/// The panes' rectangles (x, y, width, height from the top left) inside a split's frame of
/// `size`, on half points; `widths` are the panes' shares.
pub fn pane_frames(size: (f64, f64), widths: &[f64]) -> Vec<(f64, f64, f64, f64)> {
    if widths.is_empty() {
        return Vec::new();
    }
    let total: f64 = widths.iter().map(|w| w.max(0.0)).sum();
    let shares: Vec<f64> = if total > 0.0 {
        widths.iter().map(|w| w.max(0.0) / total).collect()
    } else {
        vec![1.0 / widths.len() as f64; widths.len()]
    };
    let inner = size.0 - 2.0 * PANE_INSET - PANE_GAP * (widths.len() - 1) as f64;
    let height = size.1 - 2.0 * PANE_INSET;
    let half = |v: f64| (v * 2.0).round() / 2.0;
    let mut frames = Vec::new();
    let mut start = 0.0;
    for (i, share) in shares.iter().enumerate() {
        let end = if i == shares.len() - 1 { inner } else { start + inner * share };
        let x0 = half(PANE_INSET + start + PANE_GAP * i as f64);
        let x1 = half(PANE_INSET + end + PANE_GAP * i as f64);
        frames.push((x0, PANE_INSET, (x1 - x0).max(0.0), height));
        start = end;
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> Id {
        Id(uuid::Uuid::from_bytes([n; 16]))
    }

    #[test]
    fn keys_move_wrap_switch_and_cancel() {
        assert_eq!(key_action(48, false), Some(KeyAction::Move(1)));
        assert_eq!(key_action(48, true), Some(KeyAction::Move(-1)));
        assert_eq!(key_action(50, false), Some(KeyAction::Move(-1)));
        assert_eq!(key_action(10, true), Some(KeyAction::Move(1)));
        assert_eq!(key_action(124, false), Some(KeyAction::Move(1)));
        assert_eq!(key_action(123, false), Some(KeyAction::Move(-1)));
        assert_eq!(key_action(53, false), Some(KeyAction::Cancel));
        assert_eq!(key_action(36, false), Some(KeyAction::Commit));
        assert_eq!(key_action(76, false), Some(KeyAction::Commit));
        assert_eq!(key_action(0, false), None);
        assert_eq!(step(4, 1, 5), 0);
        assert_eq!(step(0, -1, 5), 4);
    }

    #[test]
    fn the_tab_on_screen_leads_and_a_split_is_one_card() {
        let (a, b, c, s, p) = (id(1), id(2), id(3), id(9), id(4));
        // b and c are a split; a is on screen; p is a pinned tab without its page.
        let split_of = |t: Id| (t == b || t == c).then(|| (s, vec![b, c]));
        let lists = |t: Id| t != p;
        let cards = cards(&[a, c, p, b], Some(a), split_of, lists);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0], Card { id: a, panes: vec![a], opens: a, is_split: false });
        assert_eq!(cards[1], Card { id: s, panes: vec![b, c], opens: c, is_split: true });
        assert_eq!(first_index(&cards, Some(a), true), 1);
        assert_eq!(first_index(&cards, Some(a), false), 1);
        // On a split, its card opens the pane on screen.
        let on_split = super::cards(&[b, a], Some(b), split_of, lists);
        assert_eq!(on_split[0].opens, b);
    }

    #[test]
    fn only_open_tabs_are_listed() {
        assert!(lists_pane(true, true, false, true));
        assert!(lists_pane(false, false, false, false));
        assert!(!lists_pane(false, true, false, false));
        assert!(lists_pane(false, true, true, false));
        assert!(!lists_pane(false, true, true, true));
    }

    #[test]
    fn a_split_frame_holds_its_panes_by_their_shares() {
        let f = pane_frames((158.0, 105.0), &[1.0, 1.0]);
        assert_eq!(f, vec![(4.0, 4.0, 73.0, 97.0), (81.0, 4.0, 73.0, 97.0)]);
        assert_eq!(panel_size(3), (16.5 * 2.0 + 3.0 * 180.0 + 4.0, 16.0 * 2.0 + 158.0));
    }
}
