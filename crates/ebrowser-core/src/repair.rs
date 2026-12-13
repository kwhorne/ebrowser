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
    /// Makes the document whole, as Cra does on every load, in this order:
    /// - a child listed by an item that isn't its parent, or that doesn't exist, is unlisted;
    /// - a space's missing containers are made (a list shared through a profile as shared), and
    ///   a profile that is gone falls back to Default;
    /// - the space order lists each known space once; with none listed, the spaces a window can
    ///   list are, and with none at all a fresh one is made;
    /// - containers of a space that is gone go, with what is in them, unless a space or a
    ///   profile's shared list still names them;
    /// - a tab holds nothing and a split holds tabs only: anything else in them is let go;
    /// - an item no container reaches (no parent, a parent that doesn't list it, or a cycle)
    ///   goes to the first space's Today rather than being lost, the top of a lost tree first so
    ///   the tree goes whole;
    /// - a split with fewer than two panes gives way to its pane (Cra #921);
    /// - the favorites list every space shared in older files is split: the focused space (else
    ///   the first) takes the favorites, every other space gets copies.
    ///
    /// A second repair finds nothing to do.
    pub fn repair(&mut self, focused_space: Option<Id>) -> Repair {
        let mut changed = self.unlist_strangers();

        // Containers and profiles.
        let profiles: HashSet<Id> = self.profiles.iter().flatten().map(|p| p.id).collect();
        let mut missing = Vec::new();
        for space in &mut self.spaces {
            missing.push((space.favorites_container_id, ContainerKind::Favorites { space_id: space.id }));
            missing.push((space.pinned_container_id, ContainerKind::Pinned { space_id: space.id }));
            missing.push((space.today_container_id, ContainerKind::Today { space_id: space.id }));
            if space.profile_id.is_some_and(|p| !profiles.contains(&p)) {
                space.profile_id = None;
                changed = true;
            }
        }
        for (id, kind) in missing {
            if self.item(id).is_none() {
                let kind = if self.is_profile_list(id) { ContainerKind::Favorites { space_id: ContainerKind::SHARED_FAVORITES_SPACE_ID } } else { kind };
                self.push_item(SidebarItem::new_container(kind, id));
                changed = true;
            }
        }

        // The space order: known spaces, each once.
        let known: HashSet<Id> = self.spaces.iter().map(|s| s.id).collect();
        let mut listed = HashSet::new();
        let before = self.space_order.clone();
        self.space_order.retain(|s| known.contains(s) && listed.insert(*s));
        if self.space_order.is_empty() {
            // A window lists every space but a Blank Window's own.
            self.space_order = self.spaces.iter().filter(|s| s.standalone_window_id.is_none()).map(|s| s.id).collect();
        }
        if self.space_order.is_empty() {
            let fresh = SidebarDocument::fresh();
            self.space_order = fresh.space_order.clone();
            self.spaces.extend(fresh.spaces.iter().cloned());
            for item in fresh.items {
                self.push_item(item);
            }
        }
        changed |= self.space_order != before;

        // Containers of a space that is gone, unless something living names them.
        let spaces: HashSet<Id> = self.spaces.iter().map(|s| s.id).collect();
        let named: HashSet<Id> = self
            .spaces
            .iter()
            .flat_map(|s| [s.favorites_container_id, s.pinned_container_id, s.today_container_id])
            .chain(self.profile_favorites.iter().flatten().map(|p| p.container_id))
            .chain(self.favorites_container_id)
            .collect();
        let gone: Vec<Id> = self
            .items
            .iter()
            .filter(|i| !named.contains(&i.id))
            .filter_map(|i| i.container().filter(|k| k.space_id() != ContainerKind::SHARED_FAVORITES_SPACE_ID && !spaces.contains(&k.space_id())).map(|_| i.id))
            .collect();
        for id in gone {
            for d in self.subtree(id) {
                self.take_item(d);
            }
            changed = true;
        }

        // A tab holds nothing, a split tabs only; what else they list is let go, to be found below.
        let doc: &SidebarDocument = self;
        let mut let_go: Vec<(Id, Id)> = Vec::new();
        for i in doc.items.iter().filter(|i| i.is_tab() || i.is_split()) {
            for c in &i.children {
                if i.is_tab() || !doc.item(*c).is_some_and(|x| x.is_tab()) {
                    let_go.push((i.id, *c));
                }
            }
        }
        for (holder, child) in let_go {
            if let Some(h) = self.item_mut(holder) {
                h.children.retain(|c| *c != child);
            }
            if let Some(c) = self.item_mut(child) {
                c.parent_id = None;
            }
            changed = true;
        }

        // Items no container reaches go to the first space's Today, the top of each lost tree
        // first (a lost split or folder goes whole); a cycle has no top, so any of it goes.
        let today = self
            .space_order
            .first()
            .and_then(|s| self.space(*s))
            .map(|s| s.today_container_id)
            .filter(|t| self.item(*t).is_some_and(|i| matches!(i.container(), Some(ContainerKind::Today { .. }))));
        if let Some(today) = today {
            loop {
                let reached = self.reached();
                let lost: Vec<&SidebarItem> = self.items.iter().filter(|i| i.container().is_none() && !reached.contains(&i.id)).collect();
                if lost.is_empty() {
                    break;
                }
                let top = |i: &SidebarItem| match i.parent_id.and_then(|p| self.item(p)) {
                    Some(p) => p.id == i.id || !p.children.contains(&i.id),
                    None => true,
                };
                let (id, old_parent) = lost.iter().find(|i| top(i)).or(lost.first()).map(|i| (i.id, i.parent_id)).unwrap();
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

        // Splits down to one pane or none (their panes are all tabs by now).
        let thin: Vec<Id> = self.items.iter().filter(|s| s.is_split() && s.children.len() < 2).map(|s| s.id).collect();
        for id in thin {
            self.collapse_split_if_needed(id);
            changed = true;
        }

        // The favorites every space shared. A reference to a list a space or profile owns is
        // only forgotten: splitting it would take that list away.
        let mut favorite_copies = Vec::new();
        if let Some(shared) = self.favorites_container_id.take() {
            changed = true;
            let owned = self.spaces.iter().any(|s| s.favorites_container_id == shared) || self.is_profile_list(shared);
            if let Some(children) = self.item(shared).filter(|_| !owned).map(|s| s.children.clone()) {
                let keeper = focused_space.filter(|s| self.space_order.contains(s)).or(self.space_order.first().copied());
                for sid in self.space_order.clone() {
                    let Some(into) = self.space(sid).map(|s| s.favorites_container_id) else { continue };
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

    /// Unlists children that don't resolve, are listed twice, or whose parent is another item.
    fn unlist_strangers(&mut self) -> bool {
        let parents: HashMap<Id, Option<Id>> = self.items.iter().map(|i| (i.id, i.parent_id)).collect();
        let mut changed = false;
        for item in &mut self.items {
            let before = item.children.len();
            let id = item.id;
            let mut seen = HashSet::new();
            item.children.retain(|c| parents.get(c).is_some_and(|p| *p == Some(id)) && seen.insert(*c));
            changed |= item.children.len() != before;
        }
        changed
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
                stack.extend(it.children.iter().copied().filter(|c| self.item(*c).is_some_and(|x| x.parent_id == Some(i))));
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

    /// Whole: every item reached, no tab or split holding what it can't, a second repair idle.
    fn assert_whole(doc: &mut SidebarDocument) {
        let reached = doc.reached();
        for it in &doc.items {
            assert!(it.container().is_some() || reached.contains(&it.id), "{} not reached", it.id);
            if it.is_tab() {
                assert!(it.children.is_empty(), "a tab holds children");
            }
            if it.is_split() {
                assert!(it.children.len() >= 2 && it.children.iter().all(|c| doc.item(*c).is_some_and(|x| x.is_tab())));
            }
        }
        assert!(!doc.repair(None).changed, "a second repair changed it");
    }

    fn two_spaces() -> (SidebarDocument, Id, Id) {
        let mut doc = SidebarDocument::fresh();
        let first = doc.spaces[0].id;
        let second = doc.create_space("Work", "💼", None, crate::codec::Timestamp::now());
        (doc, first, second)
    }

    #[test]
    fn a_profiles_shared_list_outlives_the_space_it_was_made_in() {
        let (mut doc, first, second) = two_spaces();
        // The list both spaces show, made while `first` was focused, then `first` deleted by hand.
        let shared = doc.space(first).unwrap().favorites_container_id;
        let fav = doc.add_tab(shared, "https://mail.example/", false).unwrap();
        doc.profile_favorites = Some(vec![crate::sidebar::ProfileFavorites { profile_id: None, container_id: shared }]);
        let own = doc.space(second).unwrap().favorites_container_id;
        doc.take_item(own);
        doc.spaces.iter_mut().find(|s| s.id == second).unwrap().favorites_container_id = shared;
        let (p, t) = (doc.space(first).unwrap().pinned_container_id, doc.space(first).unwrap().today_container_id);
        doc.take_item(p);
        doc.take_item(t);
        doc.spaces.retain(|s| s.id != first);
        doc.space_order.retain(|s| *s != first);

        doc.repair(None);
        assert_eq!(doc.item(shared).unwrap().children, [fav]);
        assert_whole(&mut doc);
    }

    #[test]
    fn a_today_that_belongs_elsewhere_or_is_no_container_never_hangs() {
        let mut doc = SidebarDocument::fresh();
        // Today names a list of a space that is gone; a tab hangs loose.
        let odd = Id::new();
        doc.push_item(SidebarItem::new_container(ContainerKind::Today { space_id: Id::new() }, odd));
        doc.spaces[0].today_container_id = odd;
        let loose = doc.add_tab(doc.spaces[0].pinned_container_id, "https://loose.example/", false).unwrap();
        doc.item_mut(loose).unwrap().parent_id = None;
        doc.item_mut(doc.spaces[0].pinned_container_id).unwrap().children.clear();
        doc.repair(None);
        assert!(doc.item(odd).is_some(), "a named container went");
        assert!(doc.item(loose).is_some());

        // Today names a tab.
        let mut doc = SidebarDocument::fresh();
        let tab = doc.add_tab(doc.spaces[0].pinned_container_id, "https://a.example/", false).unwrap();
        doc.spaces[0].today_container_id = tab;
        let loose = doc.add_tab(doc.spaces[0].pinned_container_id, "https://loose.example/", false).unwrap();
        doc.item_mut(loose).unwrap().parent_id = None;
        doc.repair(None);
        assert!(doc.item(loose).is_some());
    }

    #[test]
    fn a_lost_split_comes_back_whole_and_splits_hold_tabs_only() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let a = doc.add_tab(today, "https://a.example/", false).unwrap();
        let b = doc.add_tab(today, "https://b.example/", false).unwrap();
        let split = doc.create_split(&[a, b], None, true, 4, crate::codec::Timestamp::now()).unwrap();
        // Lost: its parent doesn't list it; its panes stand before it in the list.
        doc.item_mut(today).unwrap().children.retain(|c| *c != split);
        let at = doc.items.iter().position(|i| i.id == split).unwrap();
        let moved = doc.take_item(split).unwrap();
        doc.items.insert(0, moved);
        let _ = at;
        doc.repair(None);
        assert_eq!(doc.item(split).map(|s| s.children.len()), Some(2), "the split came back whole");
        assert_whole(&mut doc);

        // A split holding a tab and a folder.
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let a = doc.add_tab(today, "https://a.example/", false).unwrap();
        let b = doc.add_tab(today, "https://b.example/", false).unwrap();
        let split = doc.create_split(&[a, b], None, true, 4, crate::codec::Timestamp::now()).unwrap();
        let f = doc.create_folder("F", today, None).unwrap();
        doc.item_mut(split).unwrap().children.retain(|c| *c != b);
        doc.item_mut(split).unwrap().children.push(f);
        doc.item_mut(today).unwrap().children.retain(|c| *c != f);
        doc.item_mut(f).unwrap().parent_id = Some(split);
        doc.item_mut(b).unwrap().parent_id = Some(today);
        doc.item_mut(today).unwrap().children.push(b);
        doc.repair(None);
        assert!(doc.item(split).is_none() && doc.item(f).is_some());
        assert_whole(&mut doc);
    }

    #[test]
    fn a_dead_list_takes_only_its_own() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let live = doc.add_tab(today, "https://live.example/", false).unwrap();
        // A list of a space that is gone still names the living tab.
        let dead = Id::new();
        let mut c = SidebarItem::new_container(ContainerKind::Today { space_id: Id::new() }, dead);
        c.children.push(live);
        doc.push_item(c);
        doc.repair(None);
        assert!(doc.item(dead).is_none());
        assert_eq!(doc.item(live).and_then(|i| i.parent_id), Some(today));
        assert_whole(&mut doc);
    }

    #[test]
    fn the_space_order_lists_known_spaces_once() {
        let (mut doc, first, second) = two_spaces();
        doc.space_order = vec![second, first, second, Id::new()];
        doc.repair(None);
        assert_eq!(doc.space_order, [second, first]);
        let (mut doc, first, second) = two_spaces();
        doc.space_order.clear();
        let spaces = doc.spaces.len();
        doc.repair(None);
        assert_eq!(doc.space_order, [first, second]);
        assert_eq!(doc.spaces.len(), spaces, "no new space when there were some");
        assert_whole(&mut doc);
    }

    #[test]
    fn a_shared_reference_to_a_spaces_own_list_is_only_forgotten() {
        let mut doc = SidebarDocument::fresh();
        let own = doc.spaces[0].favorites_container_id;
        let fav = doc.add_tab(own, "https://mail.example/", false).unwrap();
        doc.favorites_container_id = Some(own);
        doc.repair(None);
        assert_eq!(doc.item(own).map(|c| c.children.clone()), Some(vec![fav]));
        assert!(doc.favorites_container_id.is_none());
        assert_whole(&mut doc);
    }

    #[test]
    fn tabs_in_a_cycle_both_land_in_today() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let x = doc.add_tab(today, "https://x.example/", false).unwrap();
        let y = doc.add_tab(today, "https://y.example/", false).unwrap();
        doc.item_mut(today).unwrap().children.clear();
        doc.item_mut(x).unwrap().parent_id = Some(y);
        doc.item_mut(y).unwrap().parent_id = Some(x);
        doc.item_mut(x).unwrap().children.push(y);
        doc.item_mut(y).unwrap().children.push(x);
        doc.repair(None);
        let mut kids = doc.item(today).unwrap().children.clone();
        kids.sort();
        let mut want = vec![x, y];
        want.sort();
        assert_eq!(kids, want);
        assert_whole(&mut doc);
    }
}