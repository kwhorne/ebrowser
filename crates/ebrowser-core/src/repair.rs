//! Repairs a sidebar file on load (Cra's `SidebarStore.repair` and `splitSharedFavorites`), so a
//! file from an older Cra, a sync merge or a hand edit shows everything it holds and nothing the
//! app can't reach.

use std::collections::{HashMap, HashSet};

use crate::codec::Id;
use crate::sidebar::{ContainerKind, ItemData, SidebarDocument, SidebarItem};

/// What `repair` changed.
#[derive(Debug, Default)]
pub struct Repair {
    /// Anything at all: the file is saved again.
    pub changed: bool,
    /// Per space, the copies made of the favorites every space shared (old id to copy), so a
    /// window's selected tab and open folders can follow (the focused space keeps the originals).
    pub favorite_copies: Vec<(Id, HashMap<Id, Id>)>,
}

impl SidebarDocument {
    /// Makes the document whole, as Cra does on every load:
    /// - a space's missing containers are made, and a profile that is gone falls back to Default;
    /// - no space at all: a fresh one;
    /// - containers of a space that is gone go, with everything in them;
    /// - a child listed by an item that isn't its parent, or that doesn't exist, is unlisted;
    /// - a split with fewer than two panes gives way to its pane (Cra #921);
    /// - an item no container reaches (no parent, a parent that doesn't list it, or a cycle)
    ///   goes to the first space's Today rather than being lost;
    /// - the favorites list every space shared in older files is split: the focused space (else
    ///   the first) takes the favorites, every other space gets copies.
    pub fn repair(&mut self, focused_space: Option<Id>) -> Repair {
        let mut changed = false;

        // Containers and profiles.
        let profiles: HashSet<Id> = self.profiles.iter().flatten().map(|p| p.id).collect();
        let mut missing = Vec::new();
        for space in &mut self.spaces {
            for (id, kind) in [
                (space.favorites_container_id, ContainerKind::Favorites { space_id: space.id }),
                (space.pinned_container_id, ContainerKind::Pinned { space_id: space.id }),
                (space.today_container_id, ContainerKind::Today { space_id: space.id }),
            ] {
                missing.push((id, kind));
            }
            if space.profile_id.is_some_and(|p| !profiles.contains(&p)) {
                space.profile_id = None;
                changed = true;
            }
        }
        for (id, kind) in missing {
            if self.item(id).is_none() {
                self.push_item(SidebarItem::new_container(kind, id));
                changed = true;
            }
        }

        // No space a window can list.
        let known: HashSet<Id> = self.spaces.iter().map(|s| s.id).collect();
        let order_len = self.space_order.len();
        self.space_order.retain(|s| known.contains(s));
        changed |= self.space_order.len() != order_len;
        if self.space_order.is_empty() {
            let fresh = SidebarDocument::fresh();
            self.space_order = fresh.space_order.clone();
            self.spaces.extend(fresh.spaces.iter().cloned());
            for item in fresh.items {
                self.push_item(item);
            }
            changed = true;
        }

        // Containers of a space that is gone, with what is in them.
        let spaces: HashSet<Id> = self.spaces.iter().map(|s| s.id).collect();
        let gone: Vec<Id> = self
            .items
            .iter()
            .filter_map(|i| i.container().filter(|k| k.space_id() != ContainerKind::SHARED_FAVORITES_SPACE_ID && !spaces.contains(&k.space_id())).map(|_| i.id))
            .collect();
        for id in gone {
            for d in self.subtree(id) {
                self.take_item(d);
            }
            changed = true;
        }

        // Children that don't resolve, or whose parent is another item.
        let parents: HashMap<Id, Option<Id>> = self.items.iter().map(|i| (i.id, i.parent_id)).collect();
        for item in &mut self.items {
            let before = item.children.len();
            let id = item.id;
            let mut seen = HashSet::new();
            item.children.retain(|c| parents.get(c).is_some_and(|p| *p == Some(id)) && seen.insert(*c));
            changed |= item.children.len() != before;
        }

        // Splits down to one pane or none.
        let thin: Vec<Id> = self
            .items
            .iter()
            .filter(|s| s.is_split() && s.children.iter().filter(|c| self.item(**c).is_some_and(|i| i.is_tab())).count() < 2)
            .map(|s| s.id)
            .collect();
        for id in thin {
            self.collapse_split_if_needed(id);
            changed = true;
        }

        // Items no container reaches.
        let today = self.space_order.first().and_then(|s| self.spaces.iter().find(|x| x.id == *s)).map(|s| s.today_container_id);
        if let Some(today) = today {
            loop {
                let reached = self.reached();
                let stray = self.items.iter().find(|i| i.container().is_none() && !reached.contains(&i.id)).map(|i| (i.id, i.parent_id));
                let Some((id, old_parent)) = stray else { break };
                if let Some(p) = old_parent.and_then(|p| self.item_mut(p)) {
                    p.children.retain(|c| *c != id);
                }
                if let Some(it) = self.item_mut(id) {
                    it.parent_id = Some(today);
                }
                if let Some(t) = self.item_mut(today) {
                    t.children.push(id);
                }
                changed = true;
            }
        }

        // The favorites every space shared.
        let mut favorite_copies = Vec::new();
        if let Some(shared) = self.favorites_container_id.take() {
            changed = true;
            if let Some(children) = self.item(shared).map(|s| s.children.clone()) {
                let keeper = focused_space.filter(|s| self.space_order.contains(s)).or(self.space_order.first().copied());
                for sid in self.space_order.clone() {
                    let Some(into) = self.spaces.iter().find(|s| s.id == sid).map(|s| s.favorites_container_id) else { continue };
                    let mut copies = HashMap::new();
                    for child in &children {
                        if Some(sid) == keeper {
                            if let Some(c) = self.item_mut(*child) {
                                c.parent_id = Some(into);
                            }
                            if let Some(f) = self.item_mut(into) {
                                f.children.push(*child);
                            }
                        } else {
                            self.copy_subtree(*child, into, &mut copies, &mut HashSet::new());
                        }
                    }
                    if !copies.is_empty() {
                        favorite_copies.push((sid, copies));
                    }
                }
                self.take_item(shared);
            }
        }

        Repair { changed, favorite_copies }
    }

    /// `id` and all under it, each once (a cycle ends the walk).
    fn subtree(&self, id: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            if !seen.insert(i) {
                continue;
            }
            out.push(i);
            if let Some(it) = self.item(i) {
                stack.extend(it.children.iter().copied());
            }
        }
        out
    }

    /// Every item a container reaches through children whose parent is the item listing them.
    fn reached(&self) -> HashSet<Id> {
        let mut seen = HashSet::new();
        let mut stack: Vec<Id> = self.items.iter().filter(|i| i.container().is_some()).map(|i| i.id).collect();
        while let Some(i) = stack.pop() {
            if !seen.insert(i) {
                continue;
            }
            if let Some(it) = self.item(i) {
                stack.extend(it.children.iter().copied().filter(|c| self.item(*c).is_some_and(|x| x.parent_id == Some(i))));
            }
        }
        seen
    }

    /// A copy of `id` and all under it, new ids throughout, at the end of `parent`. A split's
    /// shares and focus follow its panes' copies.
    fn copy_subtree(&mut self, id: Id, parent: Id, copies: &mut HashMap<Id, Id>, seen: &mut HashSet<Id>) {
        if !seen.insert(id) {
            return;
        }
        let Some(mut it) = self.item(id).cloned() else { return };
        let kids = std::mem::take(&mut it.children);
        it.id = Id::new();
        it.parent_id = Some(parent);
        let new = it.id;
        copies.insert(id, new);
        self.push_item(it);
        if let Some(p) = self.item_mut(parent) {
            p.children.push(new);
        }
        for k in kids {
            self.copy_subtree(k, new, copies, seen);
        }
        if let Some(ItemData::Split(s)) = self.item_mut(new).map(|i| &mut i.data) {
            s.width_factors = std::mem::take(&mut s.width_factors).into_iter().filter_map(|(k, v)| copies.get(&k).map(|c| (*c, v))).collect();
            s.focus_tab_id = s.focus_tab_id.and_then(|f| copies.get(&f).copied());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs_in(doc: &SidebarDocument, container: Id) -> Vec<String> {
        doc.item(container).unwrap().children.iter().filter_map(|c| doc.item(*c).and_then(|i| i.tab()).map(|t| t.url.clone())).collect()
    }

    #[test]
    fn a_sound_document_is_left_alone() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        doc.add_tab(today, "https://a.example/", false).unwrap();
        let before = serde_json::to_value(&doc).unwrap();
        assert!(!doc.repair(None).changed);
        assert_eq!(serde_json::to_value(&doc).unwrap(), before);
    }

    #[test]
    fn shared_favorites_are_split_between_spaces() {
        let mut doc = SidebarDocument::fresh();
        let first = doc.spaces[0].id;
        let second = doc.create_space("Work", "💼", None, crate::codec::Timestamp::now());
        // An older file: the spaces have no favorites list of their own, the document has one.
        let shared = Id::new();
        doc.push_item(SidebarItem::new_container(ContainerKind::Favorites { space_id: ContainerKind::SHARED_FAVORITES_SPACE_ID }, shared));
        let fav = doc.add_tab(shared, "https://mail.example/", false).unwrap();
        doc.favorites_container_id = Some(shared);
        let own: Vec<Id> = doc.spaces.iter().map(|s| s.favorites_container_id).collect();
        for f in &own {
            doc.take_item(*f);
        }

        let r = doc.repair(Some(second));
        assert!(r.changed);
        assert!(doc.item(shared).is_none() && doc.favorites_container_id.is_none());
        let in_first = doc.spaces.iter().find(|s| s.id == first).unwrap().favorites_container_id;
        let in_second = doc.spaces.iter().find(|s| s.id == second).unwrap().favorites_container_id;
        assert_eq!(tabs_in(&doc, in_first), ["https://mail.example/"]);
        assert_eq!(tabs_in(&doc, in_second), ["https://mail.example/"]);
        // The focused space kept the original; the other got a copy, reported.
        assert_eq!(doc.item(in_second).unwrap().children, [fav]);
        assert_eq!(r.favorite_copies.len(), 1);
        assert_eq!(r.favorite_copies[0].0, first);
        assert!(r.favorite_copies[0].1.contains_key(&fav));
        let today = doc.spaces[0].today_container_id;
        let t = doc.add_tab(today, "https://b.example/", false).unwrap();
        assert!(doc.add_to_favorites(t));
        assert!(!doc.repair(None).changed);
    }

    #[test]
    fn strays_cycles_thin_splits_and_gone_spaces_are_fixed() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let a = doc.add_tab(today, "https://a.example/", false).unwrap();
        let b = doc.add_tab(today, "https://b.example/", false).unwrap();
        let split = doc.create_split(&[a, b], None, true, 4, crate::codec::Timestamp::now()).unwrap();
        // A split left with one pane.
        doc.item_mut(split).unwrap().children.retain(|c| *c != b);
        doc.item_mut(b).unwrap().parent_id = Some(today);
        // A cycle cut off from every container.
        let x = doc.add_tab(today, "https://x.example/", false).unwrap();
        let y = doc.add_tab(today, "https://y.example/", false).unwrap();
        doc.item_mut(today).unwrap().children.retain(|c| *c != x && *c != y);
        doc.item_mut(x).unwrap().parent_id = Some(y);
        doc.item_mut(y).unwrap().parent_id = Some(x);
        doc.item_mut(x).unwrap().children.push(y);
        doc.item_mut(y).unwrap().children.push(x);
        // The Today list of a space that is gone, with a tab in it.
        let lost = Id::new();
        doc.push_item(SidebarItem::new_container(ContainerKind::Today { space_id: Id::new() }, lost));
        let ghost = doc.add_tab(lost, "https://ghost.example/", false).unwrap();

        assert!(doc.repair(None).changed);
        assert!(doc.item(split).is_none());
        assert!(doc.item(lost).is_none() && doc.item(ghost).is_none());
        let reached = doc.reached();
        for id in [a, b, x, y] {
            assert!(reached.contains(&id), "{id} not reachable");
        }
        // Whole now: a second repair has nothing to do.
        assert!(!doc.repair(None).changed);
    }
}
