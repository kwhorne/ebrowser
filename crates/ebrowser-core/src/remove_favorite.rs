//! Arc's Remove Favorite and ⌘Z (Cra #806): a space's own favorite goes to the Archive, where the
//! Library can bring it back; a shared one is deleted. Either way ⌘Z puts it back where it was,
//! with its colour, icon and panes, while nothing was closed since (that comes back first, as in
//! Arc's undo). A space's own split goes to Pinned instead (Remove from Favorites).

use crate::archive::{Archive, ArchiveReason};
use crate::codec::{Id, Timestamp};
use crate::sidebar::{ContainerKind, SidebarDocument, SidebarItem};

/// The favorite Remove Favorite took off last, as it was.
#[derive(Clone, Debug, PartialEq)]
pub struct RemovedFavorite {
    pub id: Id,
    /// The favorite and, for a split, its panes.
    pub items: Vec<SidebarItem>,
    pub container: Id,
    pub index: usize,
    pub removed_at: Timestamp,
    /// The favorite's tab the window showed, shown again when it comes back.
    pub selected: Option<Id>,
}

impl SidebarDocument {
    /// Whether `id` is a favorite (in a space's Favorites or a shared list).
    pub fn is_favorite(&self, id: Id) -> bool {
        matches!(self.root_container(id), Some(ContainerKind::Favorites { .. }))
    }

    /// Whether `id`'s favorite is in a shared list: Remove Favorite deletes it.
    pub fn is_shared_favorite(&self, id: Id) -> bool {
        let id = self.split_containing(id).map_or(id, |s| s.id);
        self.item(id).and_then(|i| i.parent_id).is_some_and(|p| self.is_profile_list(p))
    }

    /// Remove Favorite: the favorite (its split, for a pane) goes, to the Archive or, from a shared
    /// list, for good. `selected` is the tab the window shows. Returns what ⌘Z puts back.
    pub fn remove_favorite(&mut self, id: Id, archive: &mut Archive, selected: Option<Id>, now: Timestamp) -> Option<RemovedFavorite> {
        let id = self.split_containing(id).map_or(id, |s| s.id);
        if !self.is_favorite(id) {
            return None;
        }
        let container = self.item(id)?.parent_id?;
        let index = self.item(container)?.children.iter().position(|c| *c == id)?;
        let mut items = Vec::new();
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            let Some(it) = self.item(i) else { continue };
            if items.len() >= 64 {
                break;
            }
            stack.extend(it.children.iter().rev().copied());
            items.push(it.clone());
        }
        let tabs: Vec<Id> = items.iter().filter(|i| i.is_tab()).map(|i| i.id).collect();
        let shared = self.is_profile_list(container);
        for tab in &tabs {
            self.archive_tab(archive, *tab, ArchiveReason::Manual, now);
        }
        if self.item(id).is_some() {
            self.remove_item(id);
        }
        if shared {
            archive.retain(|a| !tabs.contains(&a.id()));
        }
        Some(RemovedFavorite { id, items, container, index, removed_at: now, selected: selected.filter(|s| tabs.contains(s)) })
    }

    /// Remove from Favorites on a space's own split: it goes to the end of the space's Pinned.
    pub fn unfavorite_to_pinned(&mut self, id: Id) -> bool {
        let id = self.split_containing(id).map_or(id, |s| s.id);
        if !self.is_favorite(id) {
            return false;
        }
        let Some(pinned) = self.space_of_item(id).and_then(|s| self.space(s)).map(|s| s.pinned_container_id) else { return false };
        self.move_item(id, pinned, None, true)
    }

    /// Whether ⌘Z still takes `removed` back: its list is there, none of it is back (the Library
    /// brought it, or a sync), and nothing closed since, which comes back first.
    pub fn removed_favorite_comes_back(&self, removed: &RemovedFavorite, archive: &Archive) -> bool {
        if self.item(removed.container).is_none() || removed.items.iter().any(|i| self.item(i.id).is_some()) {
            return false;
        }
        let own: Vec<Id> = removed.items.iter().map(|i| i.id).collect();
        archive.iter().filter(|a| !own.contains(&a.id())).map(|a| a.archived_at).max().is_none_or(|newest| removed.removed_at >= newest)
    }

    /// ⌘Z after Remove Favorite: the favorite goes back in its place, out of the Archive.
    pub fn undo_remove_favorite(&mut self, removed: &RemovedFavorite, archive: &mut Archive) -> bool {
        if self.item(removed.container).is_none() || removed.items.iter().any(|i| self.item(i.id).is_some()) {
            return false;
        }
        let own: Vec<Id> = removed.items.iter().map(|i| i.id).collect();
        archive.retain(|a| !own.contains(&a.id()));
        for it in &removed.items {
            let mut it = it.clone();
            if it.id == removed.id {
                it.parent_id = Some(removed.container);
            }
            self.push_item(it);
        }
        if let Some(c) = self.item_mut(removed.container) {
            let at = removed.index.min(c.children.len());
            c.children.insert(at, removed.id);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn at(s: i64) -> Timestamp {
        Timestamp::from(Utc.timestamp_opt(1_800_000_000 + s, 0).unwrap())
    }

    fn favorites(n: usize) -> (SidebarDocument, Vec<Id>) {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let ids: Vec<Id> = (0..n)
            .map(|i| {
                let t = doc.add_tab(today, &format!("https://{i}.example/"), false).unwrap();
                assert!(doc.add_to_favorites(t));
                t
            })
            .collect();
        (doc, ids)
    }

    #[test]
    fn remove_favorite_archives_it_and_command_z_puts_it_back_in_place() {
        let (mut doc, ids) = favorites(3);
        let fav = doc.spaces[0].favorites_container_id;
        let before = doc.item(fav).unwrap().children.clone();
        doc.item_mut(ids[1]).unwrap().tab_mut().unwrap().tile_color = Some("#FF0000".into());
        let mut archive = Archive::new();
        let removed = doc.remove_favorite(ids[1], &mut archive, Some(ids[1]), at(0)).unwrap();
        assert!(doc.item(ids[1]).is_none());
        assert_eq!(archive.len(), 1, "a space's own favorite goes to the Archive");
        assert_eq!(removed.selected, Some(ids[1]));
        assert!(doc.removed_favorite_comes_back(&removed, &archive));
        assert!(doc.undo_remove_favorite(&removed, &mut archive));
        assert_eq!(doc.item(fav).unwrap().children, before);
        assert!(archive.is_empty());
        assert_eq!(doc.item(ids[1]).unwrap().tab().unwrap().tile_color.as_deref(), Some("#FF0000"));
        assert!(!doc.undo_remove_favorite(&removed, &mut archive), "once back, nothing to undo");
    }

    #[test]
    fn a_tab_closed_since_comes_back_first() {
        let (mut doc, ids) = favorites(2);
        let today = doc.spaces[0].today_container_id;
        let other = doc.add_tab(today, "https://other.example/", false).unwrap();
        let mut archive = Archive::new();
        let removed = doc.remove_favorite(ids[0], &mut archive, None, at(0)).unwrap();
        doc.archive_tab(&mut archive, other, ArchiveReason::Manual, at(5));
        assert!(!doc.removed_favorite_comes_back(&removed, &archive));
        // Brought back from the Library, there is nothing left to undo.
        archive.retain(|a| a.id() != other);
        assert!(doc.removed_favorite_comes_back(&removed, &archive));
    }

    #[test]
    fn a_favorite_split_goes_whole_and_comes_back_whole() {
        let (mut doc, ids) = favorites(3);
        let split = doc.create_split(&[ids[0], ids[2]], None, true, 4, at(0)).unwrap();
        let fav = doc.spaces[0].favorites_container_id;
        let before = doc.item(fav).unwrap().children.clone();
        assert!(doc.is_favorite(split));
        let mut archive = Archive::new();
        let removed = doc.remove_favorite(ids[2], &mut archive, None, at(1)).unwrap();
        assert_eq!(removed.id, split);
        assert!(doc.item(split).is_none() && doc.item(ids[0]).is_none() && archive.len() == 2);
        assert!(doc.undo_remove_favorite(&removed, &mut archive));
        assert_eq!(doc.item(fav).unwrap().children, before);
        assert_eq!(doc.item(split).unwrap().children, vec![ids[0], ids[2]]);
    }

    #[test]
    fn remove_from_favorites_puts_a_split_in_pinned() {
        let (mut doc, ids) = favorites(2);
        let split = doc.create_split(&[ids[0], ids[1]], None, true, 4, at(0)).unwrap();
        let pinned = doc.spaces[0].pinned_container_id;
        assert!(doc.unfavorite_to_pinned(ids[0]));
        assert_eq!(doc.item(split).unwrap().parent_id, Some(pinned));
        assert!(!doc.is_favorite(split));
    }
}
