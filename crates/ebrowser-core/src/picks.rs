//! Tabs picked with ⌘/⇧-click in the sidebar (Cra's SidebarUIState.pick, PickedTabsMenu,
//! PicksAfterDrop; Arc 1.17x). ⌘-click toggles a tab, ⇧-click adds the run of rows from the
//! anchor, and the open tab counts as picked when a selection starts (Finder-style). An action on
//! a picked row acts on every pick, in sidebar order.

use crate::drag::DropTarget;
use crate::sidebar::SidebarDocument;
use crate::{Id, Timestamp};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Picks {
    /// The picked tabs, in the order picked.
    ids: Vec<Id>,
    /// Where the next ⇧-click range starts.
    anchor: Option<Id>,
}

impl Picks {
    /// ⌘-click (`range` false) or ⇧-click (`range` true) on `id`. `order` is the space's tab rows
    /// as listed, `open` the tab shown.
    pub fn pick(&mut self, id: Id, range: bool, order: &[Id], open: Option<Id>) {
        if self.ids.is_empty()
            && let Some(open) = open.filter(|o| order.contains(o)) {
                self.ids.push(open);
            }
        let from = self.anchor.or(open).unwrap_or(id);
        if range && let (Some(a), Some(b)) = (order.iter().position(|t| *t == from), order.iter().position(|t| *t == id)) {
            for t in &order[a.min(b)..=a.max(b)] {
                if !self.ids.contains(t) {
                    self.ids.push(*t);
                }
            }
            return;
        }
        match self.ids.iter().position(|t| *t == id) {
            Some(i) => {
                self.ids.remove(i);
            }
            None => self.ids.push(id),
        }
        self.anchor = Some(id);
    }

    /// The tabs an action on `id`'s row moves: every pick, in sidebar order, when the row is one
    /// of several; otherwise just the row.
    pub fn group(&self, id: Id, order: &[Id]) -> Vec<Id> {
        if self.ids.len() < 2 || !self.ids.contains(&id) {
            return vec![id];
        }
        order.iter().copied().filter(|t| self.ids.contains(t)).collect()
    }

    pub fn contains(&self, id: Id) -> bool {
        self.ids.contains(&id)
    }

    /// Whether several tabs are picked (one alone draws nothing: it is the tab shown).
    pub fn several(&self) -> bool {
        self.ids.len() > 1
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// Ends the picks; the next ⇧-click starts from `anchor`.
    pub fn clear(&mut self, anchor: Option<Id>) {
        self.ids.clear();
        self.anchor = anchor;
    }

    /// Drops picks that are no longer rows of `order` (archived, moved to another space).
    pub fn keep_listed(&mut self, order: &[Id]) {
        self.ids.retain(|t| order.contains(t));
        if self.anchor.is_some_and(|a| !order.contains(&a)) {
            self.anchor = None;
        }
    }
}

/// Whether a drop on `target` ends the picks: one that makes a split or adds a pane (Cra's
/// PicksAfterDrop, #386). Into a list or a folder they stay picked.
pub fn drop_ends_picks(doc: &SidebarDocument, target: &DropTarget) -> bool {
    match target {
        DropTarget::Split { .. } => true,
        DropTarget::Into(t) => doc.item(*t).is_some_and(|i| i.is_split()),
        DropTarget::Insert { .. } => false,
    }
}

impl SidebarDocument {
    /// A drag of several picked tabs let go on `target`: the first goes there as one alone would,
    /// each next one right after the one before, so they keep their order. Onto a split only the
    /// dragged tab `lead` goes. Returns whether anything moved.
    pub fn apply_drop_picks(&mut self, items: &[Id], lead: Id, target: DropTarget, folder_cards: bool, pane_limit: usize, now: Timestamp) -> bool {
        if items.len() < 2 || drop_ends_picks(self, &target) {
            return self.apply_drop(lead, target, folder_cards, pane_limit, now);
        }
        let Some((&first, rest)) = items.split_first() else { return false };
        if !self.apply_drop(first, target, folder_cards, pane_limit, now) {
            return false;
        }
        let mut prev = self.movable(first);
        for &id in rest {
            let id = self.movable(id);
            let Some(parent) = self.item(prev).and_then(|i| i.parent_id) else { break };
            let Some(at) = self.item(parent).and_then(|p| p.children.iter().position(|c| *c == prev)) else { break };
            if self.move_item(id, parent, Some(at + 1), folder_cards) {
                prev = id;
            }
        }
        true
    }

    /// Move to ▸ a space on picked tabs: each goes to the top of its Today, in their order.
    pub fn move_picks_to_space(&mut self, items: &[Id], space: Id) -> bool {
        let mut moved = false;
        for &id in items.iter().rev() {
            moved |= self.move_to_space(id, space);
        }
        moved
    }

    /// New Folder with N Items: a folder at the top of the first pick's Pinned section with the
    /// picks in it, in their order.
    pub fn create_folder_with_picks(&mut self, items: &[Id], name: &str, folder_cards: bool) -> Option<Id> {
        let (&first, rest) = items.split_first()?;
        let folder = self.create_folder_with(first, name, folder_cards)?;
        let space = self.space_of_item(folder);
        for &id in rest {
            if self.space_of_item(id) == space {
                self.move_tab_to_folder(id, folder, folder_cards);
            }
        }
        Some(folder)
    }
}

impl SidebarDocument {
    /// Duplicate (Cra's duplicateTab): a copy of the tab's page right after it, after its split
    /// when it is a pane; a favorite's copy goes to the top of `today`. The original stays.
    pub fn duplicate_tab(&mut self, id: Id, today: Id) -> Option<Id> {
        let parent = self.item(id)?.parent_id?;
        if matches!(self.root_container(id), Some(crate::ContainerKind::Favorites { .. })) {
            return self.copy_tab_to(id, DropTarget::Insert { parent: today, index: 0 });
        }
        let (after, parent) = match self.item(parent) {
            Some(p) if p.is_split() => (p.id, p.parent_id?),
            _ => (id, parent),
        };
        let index = self.item(parent)?.children.iter().position(|c| *c == after)? + 1;
        self.copy_tab_to(id, DropTarget::Insert { parent, index })
    }

    /// Mute or unmute each tab.
    pub fn set_muted(&mut self, ids: &[Id], muted: bool) {
        for id in ids {
            if let Some(t) = self.tab_mut(*id) {
                t.muted = muted;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<Id> {
        (0..n).map(|_| Id::new()).collect()
    }

    #[test]
    fn command_click_toggles_and_takes_the_open_tab_along() {
        let o = ids(4);
        let mut p = Picks::default();
        p.pick(o[2], false, &o, Some(o[0]));
        assert!(p.contains(o[0]) && p.contains(o[2]) && p.several());
        p.pick(o[2], false, &o, Some(o[0]));
        assert!(!p.contains(o[2]) && p.len() == 1);
    }

    #[test]
    fn shift_click_adds_the_run_from_the_anchor() {
        let o = ids(5);
        let mut p = Picks::default();
        p.pick(o[3], true, &o, Some(o[1]));
        assert_eq!(p.group(o[2], &o), vec![o[1], o[2], o[3]]);
        // From the last ⌘-click on.
        p.pick(o[0], false, &o, Some(o[1]));
        p.pick(o[4], true, &o, Some(o[1]));
        assert_eq!(p.group(o[4], &o), o);
    }

    #[test]
    fn an_unpicked_row_acts_alone() {
        let o = ids(3);
        let mut p = Picks::default();
        p.pick(o[1], false, &o, Some(o[0]));
        assert_eq!(p.group(o[2], &o), vec![o[2]]);
        p.keep_listed(&o[1..]);
        assert_eq!(p.group(o[1], &o), vec![o[1]]);
    }

    fn doc_with_tabs(n: usize) -> (SidebarDocument, Id, Id, Vec<Id>) {
        let mut doc = SidebarDocument::fresh();
        let s = doc.spaces[0].clone();
        let tabs = (0..n).map(|i| doc.add_tab(s.today_container_id, &format!("https://t{i}.example/"), false).unwrap()).collect();
        (doc, s.pinned_container_id, s.today_container_id, tabs)
    }

    #[test]
    fn duplicates_follow_their_tab_and_a_favorites_goes_to_today() {
        let (mut doc, _pinned, today, t) = doc_with_tabs(3);
        let copy = doc.duplicate_tab(t[1], today).unwrap();
        assert_eq!(doc.item(today).unwrap().children, vec![t[0], t[1], copy, t[2]]);
        assert_eq!(doc.item(copy).unwrap().tab().unwrap().url, "https://t1.example/");
        let fav = doc.spaces[0].favorites_container_id;
        let f = doc.add_tab(fav, "https://fav.example/", false).unwrap();
        let c = doc.duplicate_tab(f, today).unwrap();
        assert_eq!(doc.item(today).unwrap().children[0], c);
        assert_eq!(doc.item(fav).unwrap().children, vec![f]);
        doc.set_muted(&[t[0], f], true);
        assert!(doc.item(f).unwrap().tab().unwrap().muted && !doc.item(t[2]).unwrap().tab().unwrap().muted);
    }

    #[test]
    fn picks_dropped_together_keep_their_order() {
        let now: Timestamp = "2026-12-14T10:00:00Z".parse().unwrap();
        let (mut doc, pinned, today, t) = doc_with_tabs(5);
        // t1 and t3 dragged into Pinned: both there, in order; Today keeps the rest.
        assert!(doc.apply_drop_picks(&[t[1], t[3]], t[3], DropTarget::Insert { parent: pinned, index: 0 }, false, 4, now));
        assert_eq!(doc.item(pinned).unwrap().children, vec![t[1], t[3]]);
        assert_eq!(doc.item(today).unwrap().children, vec![t[0], t[2], t[4]]);
        // Back down to the end of Today, still in order.
        assert!(doc.apply_drop_picks(&[t[1], t[3]], t[1], DropTarget::Insert { parent: today, index: 3 }, false, 4, now));
        assert_eq!(doc.item(today).unwrap().children, vec![t[0], t[2], t[4], t[1], t[3]]);
        // Onto a tab's half: a split of the dragged tab only.
        assert!(doc.apply_drop_picks(&[t[1], t[3]], t[1], DropTarget::Split { with: t[0], leading: false }, false, 4, now));
        assert!(doc.split_containing(t[1]).is_some() && doc.split_containing(t[3]).is_none());
    }

    #[test]
    fn picks_go_to_a_folder_or_a_space_together() {
        let (mut doc, pinned, _today, t) = doc_with_tabs(3);
        let folder = doc.create_folder_with_picks(&[t[0], t[2]], "New Folder", false).unwrap();
        assert_eq!(doc.item(folder).unwrap().children, vec![t[0], t[2]]);
        assert_eq!(doc.item(pinned).unwrap().children[0], folder);
        let other = doc.create_space("Other", "", None, "2026-12-14T10:00:00Z".parse().unwrap());
        let today2 = doc.space(other).unwrap().today_container_id;
        assert!(doc.move_picks_to_space(&[t[0], t[1]], other));
        assert_eq!(doc.item(today2).unwrap().children, vec![t[0], t[1]]);
    }
}
