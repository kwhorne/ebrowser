//! Arc keeps the open tab in sight when it sits in a closed folder (Cra's FolderPeek, GitHub #85).
//! Picking such a tab leaves the folders closed and lists the tab one level under the outermost
//! closed one, whose glyph gets three dots; windows.json keeps it as `peekedFolders`. Opening that
//! folder shows all of it again; closing it keeps only the open tab in sight.

use std::collections::BTreeMap;
use std::hash::Hash;

pub type Peeks<Id> = BTreeMap<Id, Vec<Id>>;

/// The folder a tab is listed under while it is open: the outermost closed one among its folders,
/// which run from the outermost in. None when they are all open.
pub fn host<Id: Copy>(folders: &[Id], is_expanded: impl Fn(Id) -> bool) -> Option<Id> {
    folders.iter().copied().find(|f| !is_expanded(*f))
}

/// The peeks once `tab` is open; tabs already peeked stay, as in Arc.
pub fn opening<Id: Copy + Ord + Eq + Hash>(tab: Id, folders: &[Id], is_expanded: impl Fn(Id) -> bool, peeks: &Peeks<Id>) -> Peeks<Id> {
    let mut out = peeks.clone();
    if let Some(host) = host(folders, is_expanded) {
        let list = out.entry(host).or_default();
        if !list.contains(&tab) {
            list.push(tab);
        }
    }
    out
}

/// The peeks once `folder` opens (nothing to keep in sight) or closes (only the open tab, when it
/// is inside).
pub fn expanding<Id: Copy + Ord>(folder: Id, expanded: bool, open_tab_inside: Option<Id>, peeks: &Peeks<Id>) -> Peeks<Id> {
    let mut out = peeks.clone();
    match open_tab_inside.filter(|_| !expanded) {
        Some(tab) => {
            out.insert(folder, vec![tab]);
        }
        None => {
            out.remove(&folder);
        }
    }
    out
}

/// The peeks once `tab` closes or leaves the sidebar.
pub fn removing<Id: Copy + Ord + Eq>(tab: Id, peeks: &Peeks<Id>) -> Peeks<Id> {
    peeks
        .iter()
        .filter_map(|(folder, tabs)| {
            let kept: Vec<Id> = tabs.iter().copied().filter(|t| *t != tab).collect();
            (!kept.is_empty()).then_some((*folder, kept))
        })
        .collect()
}

/// The rows a closed folder lists under itself: its peeked tabs that are still inside it, in
/// sidebar order (`tabs_inside`, nested folders included).
pub fn listed<Id: Copy + Ord + Eq>(folder: Id, peeks: &Peeks<Id>, tabs_inside: &[Id]) -> Vec<Id> {
    match peeks.get(&folder) {
        Some(peeked) if !peeked.is_empty() => tabs_inside.iter().copied().filter(|t| peeked.contains(t)).collect(),
        _ => Vec::new(),
    }
}

/// The tabs a closed folder keeps in sight (Cra's FolderPeek.shown, Discussion #1031): its peeked
/// ones (`listed`), and with Settings' "Show loaded tabs in closed folders" on every tab inside it
/// whose page is loaded as well, in sidebar order. Off is Arc's: only the peeked ones, and
/// `tabs_inside` isn't read.
pub fn shown<Id: Copy + Eq>(peeked: &[Id], shows_loaded: bool, is_loaded: impl Fn(Id) -> bool, tabs_inside: impl FnOnce() -> Vec<Id>) -> Vec<Id> {
    if !shows_loaded {
        return peeked.to_vec();
    }
    tabs_inside().into_iter().filter(|t| peeked.contains(t) || is_loaded(*t)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Pinned: outer ▸ inner ▸ tab, both closed unless a test opens them.
    const OUTER: &str = "outer";
    const INNER: &str = "inner";
    const TAB: &str = "tab";
    const OTHER: &str = "other";

    fn peeks(pairs: &[(&'static str, &[&'static str])]) -> Peeks<&'static str> {
        pairs.iter().map(|(k, v)| (*k, v.to_vec())).collect()
    }

    #[test]
    fn the_outermost_closed_folder_hosts_the_tab() {
        assert_eq!(host(&[OUTER, INNER], |_| false), Some(OUTER));
        assert_eq!(host(&[OUTER, INNER], |f| f == OUTER), Some(INNER));
        assert_eq!(host(&[OUTER, INNER], |_| true), None);
        assert_eq!(host::<&str>(&[], |_| false), None);
    }

    #[test]
    fn opening_a_tab_in_closed_folders_peeks_it_under_the_outermost() {
        let p = opening(TAB, &[OUTER, INNER], |_| false, &Peeks::new());
        assert_eq!(p, peeks(&[(OUTER, &[TAB])]));
        assert_eq!(opening(TAB, &[OUTER, INNER], |_| false, &p), p);
        assert_eq!(opening(OTHER, &[OUTER], |_| false, &p), peeks(&[(OUTER, &[TAB, OTHER])]));
        assert!(opening(TAB, &[OUTER, INNER], |_| true, &Peeks::new()).is_empty());
        assert!(opening(TAB, &[], |_| false, &Peeks::new()).is_empty());
    }

    #[test]
    fn opening_the_folder_drops_its_peek_closing_keeps_only_the_open_tab() {
        let p = peeks(&[(OUTER, &[TAB, OTHER])]);
        assert!(expanding(OUTER, true, Some(TAB), &p).is_empty());
        assert_eq!(expanding(OUTER, false, Some(TAB), &Peeks::new()), peeks(&[(OUTER, &[TAB])]));
        assert!(expanding(OUTER, false, None, &p).is_empty());
        assert_eq!(expanding(INNER, true, None, &p), p);
        assert_eq!(expanding(OUTER, false, Some(TAB), &p), peeks(&[(OUTER, &[TAB])]));
    }

    /// Cra #557: the tab stays under the closed folder after another is picked; only opening the
    /// folder or closing the tab takes it out.
    #[test]
    fn closing_a_folder_on_its_tab_keeps_the_tab_after_another_is_picked() {
        let closed = expanding(OUTER, false, Some(TAB), &Peeks::new());
        assert_eq!(opening(OTHER, &[], |_| false, &closed), closed);
        assert_eq!(listed(OUTER, &closed, &[OTHER, TAB]), vec![TAB]);
        assert!(expanding(OUTER, true, None, &closed).is_empty());
        assert!(removing(TAB, &closed).is_empty());
    }

    #[test]
    fn closing_a_tab_drops_it_from_every_peek() {
        let p = peeks(&[(OUTER, &[TAB, OTHER]), (INNER, &[TAB])]);
        assert_eq!(removing(TAB, &p), peeks(&[(OUTER, &[OTHER])]));
        assert!(removing(OTHER, &peeks(&[(OUTER, &[OTHER])])).is_empty());
    }

    /// Cra's ClosedFolderLoadedTabsTests: a closed folder holding a, b, c and, in a folder inside it,
    /// d: b is the open tab (peeked), a and d have loaded pages, c has none, e is loaded elsewhere.
    #[test]
    fn on_keeps_the_peeked_and_every_loaded_tab_in_sidebar_order() {
        let inside = || vec!["a", "b", "c", "d"];
        let loaded = |t: &str| ["a", "d", "e"].contains(&t);
        assert_eq!(shown(&["b"], true, loaded, inside), vec!["a", "b", "d"]);
        assert_eq!(shown(&["a"], true, loaded, inside), vec!["a", "d"], "peeked and loaded, listed once");
        assert_eq!(shown(&[], true, loaded, inside), vec!["a", "d"], "the open tab elsewhere, the loaded ones stay");
        assert_eq!(shown(&["b"], true, |_| false, inside), vec!["b"], "nothing loaded: only the peeked tab");
    }

    #[test]
    fn off_keeps_only_the_peeked_tabs() {
        let loaded = |t: &str| ["a", "d"].contains(&t);
        assert_eq!(shown(&["b"], false, loaded, || panic!("read while off")), vec!["b"]);
        assert!(shown::<&str>(&[], false, loaded, Vec::new).is_empty());
    }

    #[test]
    fn listed_rows_follow_the_sidebar_and_skip_tabs_that_left() {
        let p = peeks(&[(OUTER, &[OTHER, TAB, "moved away"])]);
        assert_eq!(listed(OUTER, &p, &["a", TAB, OTHER]), vec![TAB, OTHER]);
        assert!(listed(INNER, &p, &[TAB]).is_empty());
    }
}
