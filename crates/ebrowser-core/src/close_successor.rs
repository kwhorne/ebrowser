//! The tab shown after the selected one closes (Cra's CloseSuccessor and ShownTabs, GitHub #105,
//! #1443; Arc 1.171 and 1.177, Dia 1.60):
//! - A Today tab first hands over by its links: to the first tab a link in it opened, else to the
//!   tab whose link opened it, each only while it is a Today row in sight with its page.
//! - Then back through the tabs the window showed before, newest first, to the first that still
//!   has a page in the same space (Cra walks further back than Arc's one step).
//! - Otherwise a Today tab hands over to its neighbour among the Today rows in sight, the one above
//!   first, loaded or not. A pinned tab or favorite hands over to nothing, and so does the last tab.

use crate::codec::Id;
use crate::sidebar::{ContainerKind, SidebarDocument};

/// The tabs a window showed before the one on screen, newest first, each once. Not saved: after a
/// relaunch none of them has a page.
#[derive(Clone, Debug, PartialEq)]
pub struct ShownTabs<T> {
    newest_first: Vec<T>,
    limit: usize,
}

impl<T> Default for ShownTabs<T> {
    fn default() -> Self {
        ShownTabs { newest_first: Vec::new(), limit: 50 }
    }
}

impl<T: PartialEq + Copy> ShownTabs<T> {
    /// The window moved off `id`: it's the newest tab shown before.
    pub fn left(&mut self, id: T) {
        self.newest_first.retain(|t| *t != id);
        self.newest_first.insert(0, id);
        self.newest_first.truncate(self.limit);
    }

    pub fn newest_first(&self) -> &[T] {
        &self.newest_first
    }
}

/// The tab to show once `closing` goes.
///
/// - `opened`: the tabs links in `closing` opened (their referrer), in the order they opened.
/// - `opened_from`: the tab whose link opened `closing`.
/// - `shown_before`: the tabs the window showed before `closing`, newest first.
/// - `counts`: whether a tab is one to go back to: still open, in the same space, with its page.
/// - `list`: the Today tabs shown as rows, top to bottom, `closing` among them; empty for a
///   pinned tab or favorite, so neither links nor neighbours count for one.
pub fn next<T: PartialEq + Copy>(closing: T, opened: &[T], opened_from: Option<T>, shown_before: &[T], counts: impl Fn(T) -> bool, list: &[T]) -> Option<T> {
    let by_link = opened.iter().copied().chain(opened_from);
    if let Some(link) = { by_link }.find(|t| *t != closing && list.contains(t) && counts(*t)) {
        return Some(link);
    }
    if let Some(back) = shown_before.iter().copied().find(|t| *t != closing && counts(*t)) {
        return Some(back);
    }
    let i = list.iter().position(|t| *t == closing)?;
    if i > 0 {
        return Some(list[i - 1]);
    }
    list.get(i + 1).copied()
}

/// A pinned tab or favorite closing: back through the tabs shown before to the first that
/// `counts`, else nothing. A pinned split hands over to nothing even then (Arc 1.171).
pub fn after_pinned<T: PartialEq + Copy>(closing: T, is_split: bool, shown_before: &[T], counts: impl Fn(T) -> bool) -> Option<T> {
    if is_split {
        return None;
    }
    next(closing, &[], None, shown_before, counts, &[])
}

/// What closing a pinned tab or favorite does (Cra's CloseSuccessor.PinnedClose, #740, #803, #804).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinnedClose {
    /// Deselected, its page left running: a silent favorite on ⌘W (Arc 1.173.1).
    DeselectKeepingPage,
    /// Deselected, and taken back to its pinned page in the background, staying loaded.
    DeselectGoingHome,
    /// Unloaded back to its pinned page: a pinned tab, a favorite from its own menu's Close Tab,
    /// or one making sound.
    UnloadToPinnedPage,
}

pub fn pinned_close(is_favorite: bool, from_its_menu: bool, audible: bool, away_from_pinned_page: bool) -> PinnedClose {
    if !is_favorite || from_its_menu || audible {
        return PinnedClose::UnloadToPinnedPage;
    }
    if away_from_pinned_page { PinnedClose::DeselectGoingHome } else { PinnedClose::DeselectKeepingPage }
}

/// A tab a close can go back to: its page is loaded and it isn't a favorite ⌘W closed, whose page
/// runs on (#740, #870: repeated ⌘W on favorites went back and forth between the two newest).
pub fn counts(has_page: bool, closed_with_command_w: bool) -> bool {
    has_page && !closed_with_command_w
}

impl SidebarDocument {
    /// The tabs links in `tab` opened, in the order they opened.
    pub fn tabs_opened_by(&self, tab: Id) -> Vec<Id> {
        let mut opened: Vec<(crate::codec::Timestamp, usize, Id)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| i.tab().is_some_and(|t| t.referrer_id == Some(tab)))
            .map(|(n, i)| (i.created_at, n, i.id))
            .collect();
        opened.sort();
        opened.into_iter().map(|(_, _, id)| id).collect()
    }

    /// Whether `id` is in a space's Today (not pinned, not a favorite).
    pub fn is_in_today(&self, id: Id) -> bool {
        matches!(self.root_container(id), Some(ContainerKind::Today { .. }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Today, top to bottom; S is pinned.
    const TODAY: [&str; 4] = ["C", "B", "A", "D"];

    fn nx(closing: &'static str, before: &[&'static str], loaded: &[&str], list: Option<&[&'static str]>) -> Option<&'static str> {
        next(closing, &[], None, before, |t| loaded.contains(&t), list.unwrap_or(&TODAY))
    }

    #[test]
    fn back_to_the_tab_shown_before_while_it_has_a_page() {
        // A opened from S in the background, reached from D: back to D, not to S.
        assert_eq!(nx("A", &["D"], &["S", "D", "A"], None), Some("D"));
        // A pinned tab goes back the same way.
        assert_eq!(nx("S", &["P2"], &["S", "P2"], Some(&[])), Some("P2"));
    }

    #[test]
    fn a_previous_tab_without_a_page_does_not_count() {
        assert_eq!(nx("D", &["S"], &["D"], None), Some("A"));
        assert_eq!(nx("B", &["D"], &["B"], None), Some("C"));
        assert_eq!(nx("P2", &["S"], &["P2", "C"], Some(&[])), None);
        assert_eq!(nx("S", &[], &["S"], Some(&[])), None);
    }

    #[test]
    fn the_neighbour_above_then_below() {
        assert_eq!(nx("B", &[], &[], None), Some("C"));
        assert_eq!(nx("C", &["B"], &["C"], None), Some("B"));
        assert_eq!(nx("C", &[], &[], None), Some("B"));
        assert_eq!(nx("D", &[], &[], None), Some("A"));
        assert_eq!(nx("C", &[], &[], Some(&["C"])), None, "the last tab: nothing");
    }

    #[test]
    fn a_silent_favorite_is_only_deselected_on_command_w() {
        assert_eq!(pinned_close(true, false, false, false), PinnedClose::DeselectKeepingPage);
        assert_eq!(pinned_close(true, false, false, true), PinnedClose::DeselectGoingHome);
        assert_eq!(pinned_close(true, true, false, false), PinnedClose::UnloadToPinnedPage, "its menu's Close Tab lets it go");
        assert_eq!(pinned_close(true, false, true, false), PinnedClose::UnloadToPinnedPage, "a video in it stops");
        assert_eq!(pinned_close(false, false, false, false), PinnedClose::UnloadToPinnedPage, "a pinned tab unloads");
        assert!(counts(true, false));
        assert!(!counts(true, true));
        assert!(!counts(false, false));
        // F3 → F2 → F1: each ⌘W goes one further back, as the closed ones don't count.
        let closed = ["F3"];
        assert_eq!(after_pinned("F3", false, &["F2", "F1"], |t| counts(true, closed.contains(&t))), Some("F2"));
        let closed = ["F3", "F2"];
        assert_eq!(after_pinned("F2", false, &["F3", "F1"], |t| counts(true, closed.contains(&t))), Some("F1"));
    }

    #[test]
    fn a_pinned_split_hands_over_to_nothing() {
        assert_eq!(after_pinned("PS", true, &["D"], |_| true), None);
        assert_eq!(after_pinned("F1", false, &["D"], |_| true), Some("D"));
        assert_eq!(after_pinned("F1", false, &["D"], |_| false), None);
    }

    /// #1443: pinned P1, pinned P2, a new tab T; closing T goes back to P2, and closing P2 then to P1.
    #[test]
    fn a_second_close_walks_further_back() {
        let mut shown = ShownTabs::default();
        for tab in ["P1", "P2"] {
            shown.left(tab);
        }
        assert_eq!(after_pinned("T", false, shown.newest_first(), |t| ["P1", "P2"].contains(&t)), Some("P2"));
        shown.left("T");
        assert_eq!(after_pinned("P2", false, shown.newest_first(), |t| t == "P1"), Some("P1"), "T is closed, so back past it to P1");
        let mut today = ShownTabs::default();
        for tab in ["V", "Z", "X", "Y", "X"] {
            today.left(tab);
        }
        assert_eq!(nx("Z", today.newest_first(), &["V", "Z", "X", "Y"], Some(&["V", "Z", "X", "Y"])), Some("X"));
        today.left("Z");
        assert_eq!(nx("X", today.newest_first(), &["V", "Y"], Some(&["V", "X", "Y"])), Some("Y"), "Y, shown before X, not V above");
        assert_eq!(nx("X", today.newest_first(), &[], Some(&["V", "X", "Y"])), Some("V"), "nothing loaded: the neighbour above");
    }

    /// ⌘W right after a ⌘-click in a tab shows the tab the link opened (Arc 1.177, Dia 1.60).
    #[test]
    fn closing_the_tab_a_link_was_command_clicked_in_shows_the_tab_it_opened() {
        let mut shown = ShownTabs::default();
        shown.left("B");
        let loaded = ["A", "B", "1", "2"];
        let counts = |t| loaded.contains(&t);
        assert_eq!(next("A", &["1"], None, shown.newest_first(), counts, &["1", "A", "B"]), Some("1"), "1, not B shown before");
        assert_eq!(next("A", &["1", "2"], None, shown.newest_first(), counts, &["2", "1", "A", "B"]), Some("1"));
        assert_eq!(next("A", &["1", "2"], None, shown.newest_first(), counts, &["A", "1", "2", "B"]), Some("1"));
        assert_eq!(next("A", &["1", "2"], None, shown.newest_first(), |t| t != "1", &["2", "A", "B"]), Some("2"), "one already closed");
    }

    /// ⌘W on a tab a link opened goes back to the tab the link was clicked in, also after another
    /// tab was shown in between.
    #[test]
    fn closing_a_tab_a_link_opened_goes_back_to_its_opener() {
        let mut shown = ShownTabs::default();
        for tab in ["B", "A", "B"] {
            shown.left(tab);
        }
        let loaded = ["A", "B", "1"];
        let counts = |t| loaded.contains(&t);
        assert_eq!(next("1", &[], Some("A"), shown.newest_first(), counts, &["1", "A", "B"]), Some("A"), "A, not B shown before");
        let mut direct = ShownTabs::default();
        for tab in ["B", "A"] {
            direct.left(tab);
        }
        assert_eq!(next("1", &[], Some("A"), direct.newest_first(), counts, &["1", "A", "B"]), Some("A"));
    }

    #[test]
    fn with_its_opener_closed_a_tab_a_link_opened_walks_back() {
        let mut shown = ShownTabs::default();
        shown.left("B");
        let mut loaded = vec!["A", "B", "1"];
        assert_eq!(next("A", &["1"], None, shown.newest_first(), |t| loaded.contains(&t), &["1", "A", "B"]), Some("1"));
        shown.left("A");
        loaded.retain(|t| *t != "A");
        assert_eq!(next("1", &[], Some("A"), shown.newest_first(), |t| loaded.contains(&t), &["1", "B"]), Some("B"));
    }

    /// A pinned tab or favorite keeps the walk back; a tab a pinned tab opened goes back to the tab
    /// shown before, not to the pinned tab (Arc 1.171, #105).
    #[test]
    fn a_pinned_tab_or_favorite_keeps_the_walk_back() {
        let loaded = ["A", "B", "1", "2"];
        let counts = |t| loaded.contains(&t);
        assert_eq!(next("A", &["1"], None, &["B"], counts, &[]), Some("B"));
        assert_eq!(after_pinned("A", false, &["B"], counts), Some("B"));
        assert_eq!(next("2", &[], Some("A"), &["A", "B"], counts, &["2", "1", "B"]), Some("A"));
        assert_eq!(next("A", &[], Some("S"), &["D"], |t| ["S", "D", "A"].contains(&t), &TODAY), Some("D"), "opened from pinned S, reached from D");
    }

    /// A tab a link opened counts only as a Today row in sight with its page.
    #[test]
    fn a_link_tab_out_of_sight_or_without_a_page_does_not_count() {
        assert_eq!(next("A", &["1"], None, &["B"], |t| ["A", "B", "1"].contains(&t), &["A", "B"]), Some("B"), "1 is in a closed folder");
        assert_eq!(next("A", &["1"], None, &["B"], |t| ["A", "B"].contains(&t), &["1", "A", "B"]), Some("B"), "1 has no page");
        assert_eq!(next("1", &[], Some("A"), &["B"], |t| ["B", "1"].contains(&t), &["1", "A", "B"]), Some("B"), "A has no page");
    }

    #[test]
    fn the_closing_tab_is_never_its_own_successor() {
        assert_eq!(nx("A", &["A"], &["A"], None), Some("B"));
    }

    #[test]
    fn shown_tabs_keep_each_tab_once_newest_first() {
        let mut shown = ShownTabs::default();
        for tab in ["A", "B", "A", "C"] {
            shown.left(tab);
        }
        assert_eq!(shown.newest_first(), &["C", "A", "B"]);
        for n in 0..60 {
            shown.left(if n % 2 == 0 { "x" } else { "y" });
        }
        assert!(shown.newest_first().len() <= 50);
    }

    #[test]
    fn tabs_a_link_opened_in_the_order_they_opened() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let a = doc.add_tab(today, "https://a.example/", true).unwrap();
        let one = doc.add_tab(today, "https://1.example/", true).unwrap();
        let two = doc.add_tab(today, "https://2.example/", false).unwrap();
        doc.tab_mut(one).unwrap().referrer_id = Some(a);
        doc.tab_mut(two).unwrap().referrer_id = Some(a);
        assert_eq!(doc.tabs_opened_by(a), vec![one, two]);
        assert!(doc.is_in_today(a));
    }
}
