//! Where a tab a link opens goes in the sidebar (Cra's LinkTabPlacement). A page's own new tab in
//! front of it (a target=_blank link, window.open) goes right below the tab it came from in Today,
//! after the tabs that tab opened before, as Arc puts every tab a page opens (Cra #1106). One behind
//! the page (⌘-click) goes there only with Settings ▸ Links ▸ "Open background tabs below the
//! current tab" on (#532); otherwise both go into the source's Tidy Tabs group when it is in one,
//! and else where new tabs go.

use std::collections::HashSet;

use crate::codec::Id;
use crate::sidebar::{ContainerKind, SidebarDocument, SidebarItem};

/// A place in the sidebar: `index` among `parent`'s children.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub parent: Id,
    pub index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupSlot {
    BelowSource { after_earlier_links: bool },
    SourcesTabGroup,
}

/// The slots to try for a page's new tab, in order; with none it goes where new tabs go.
pub fn popup_slots(background: bool, background_tabs_below_current: bool) -> Vec<PopupSlot> {
    let mut slots = Vec::new();
    if !background || background_tabs_below_current {
        slots.push(PopupSlot::BelowSource { after_earlier_links: true });
    }
    slots.push(PopupSlot::SourcesTabGroup);
    slots
}

/// The tabs of a row whose links make one list: a split's panes, else the row itself.
fn list_roots(row: &SidebarItem) -> HashSet<Id> {
    if row.is_split() { row.children.iter().copied().collect() } else { HashSet::from([row.id]) }
}

fn opened_by(doc: &SidebarDocument, row: &SidebarItem, list: &HashSet<Id>) -> bool {
    list_roots(row).iter().any(|t| doc.item(*t).and_then(|i| i.tab()).and_then(|d| d.referrer_id).is_some_and(|r| list.contains(&r)))
}

/// The first index at or after `start` among `parent`'s children past the list of `list`'s tabs:
/// a row is in it when one of its tabs was opened by a tab in it, and then its tabs are too.
fn after_list(doc: &SidebarDocument, list: &HashSet<Id>, parent: &SidebarItem, start: usize) -> usize {
    let mut list = list.clone();
    let mut index = start;
    while let Some(row) = parent.children.get(index).and_then(|c| doc.item(*c)) {
        if !opened_by(doc, row, &list) {
            break;
        }
        list.extend(list_roots(row));
        index += 1;
    }
    index
}

/// Where the next link of a pinned tab or favorite goes in Today: after the list of the newest
/// row there that it opened; none when it opened none there.
fn list_end(doc: &SidebarDocument, roots: &HashSet<Id>, container: Id) -> Option<usize> {
    let parent = doc.item(container)?;
    let mut newest: Option<(usize, &SidebarItem)> = None;
    for (index, id) in parent.children.iter().enumerate() {
        let Some(row) = doc.item(*id) else { continue };
        if !opened_by(doc, row, roots) {
            continue;
        }
        if newest.is_none_or(|(_, n)| row.created_at >= n.created_at) {
            newest = Some((index, row));
        }
    }
    let (index, row) = newest?;
    let mut list = roots.clone();
    list.extend(list_roots(row));
    Some(after_list(doc, &list, parent, index + 1))
}

/// A tab, or the split it is a pane of.
fn anchor_of(doc: &SidebarDocument, source: Id) -> Option<&SidebarItem> {
    let tab = doc.item(source).filter(|i| i.is_tab())?;
    match tab.parent_id.and_then(|p| doc.item(p)) {
        Some(split) if split.is_split() => Some(split),
        _ => Some(tab),
    }
}

/// The slot below `source` for a tab a link in it opened. A live folder fills itself; a pinned
/// tab's or favorite's links line up in `today`.
pub fn below_source(doc: &SidebarDocument, source: Id, after_earlier_links: bool, today: Option<Id>) -> Option<Slot> {
    let anchor = anchor_of(doc, source)?;
    let parent_id = anchor.parent_id?;
    let parent = doc.item(parent_id)?;
    let at = parent.children.iter().position(|c| *c == anchor.id)?;
    let mut cur = Some(parent);
    let mut hops = 0;
    while let Some(c) = cur {
        if hops >= 64 {
            return None;
        }
        if c.is_live_folder() {
            return None;
        }
        if let Some(kind) = c.container() {
            if !matches!(kind, ContainerKind::Today { .. }) {
                if !after_earlier_links {
                    return None;
                }
                let today = today?;
                let index = list_end(doc, &list_roots(anchor), today)?;
                return Some(Slot { parent: today, index });
            }
            break;
        }
        cur = c.parent_id.and_then(|p| doc.item(p));
        hops += 1;
    }
    cur?.container()?;
    let index = if after_earlier_links { after_list(doc, &list_roots(anchor), parent, at + 1) } else { at + 1 };
    Some(Slot { parent: parent_id, index })
}

/// Where new tabs go in `source`'s Tidy Tabs group in Today: its top or its end.
pub fn in_tab_group(doc: &SidebarDocument, source: Id, at_top: bool) -> Option<Slot> {
    let anchor = anchor_of(doc, source)?;
    let group = anchor.parent_id.and_then(|g| doc.item(g)).filter(|g| g.is_tab_group())?;
    let today = group.parent_id.and_then(|t| doc.item(t))?;
    if !matches!(today.container(), Some(ContainerKind::Today { .. })) {
        return None;
    }
    Some(Slot { parent: group.id, index: if at_top { 0 } else { group.children.len() } })
}

/// The first slot `slots` gives for `source`'s new tab.
pub fn first_slot(doc: &SidebarDocument, source: Id, slots: &[PopupSlot], today: Option<Id>, at_top: bool) -> Option<Slot> {
    slots.iter().find_map(|s| match *s {
        PopupSlot::BelowSource { after_earlier_links } => below_source(doc, source, after_earlier_links, today),
        PopupSlot::SourcesTabGroup => in_tab_group(doc, source, at_top),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::SidebarItem;

    struct Fixture {
        doc: SidebarDocument,
        today: Id,
        pinned: Id,
    }

    impl Fixture {
        fn new() -> Fixture {
            let doc = SidebarDocument::fresh();
            let today = doc.spaces[0].today_container_id;
            let pinned = doc.spaces[0].pinned_container_id;
            Fixture { doc, today, pinned }
        }

        fn add(&mut self, item: SidebarItem) -> Id {
            let id = item.id;
            let parent = item.parent_id.unwrap();
            self.doc.item_mut(parent).unwrap().children.push(id);
            self.doc.push_item(item);
            id
        }

        fn tab(&mut self, parent: Id, from: Option<Id>) -> Id {
            let mut t = SidebarItem::new_tab("https://a.example/", "", Some(parent));
            t.tab_mut().unwrap().referrer_id = from;
            self.add(t)
        }

        fn slot(&self, source: Id) -> Option<Slot> {
            below_source(&self.doc, source, true, Some(self.today))
        }
    }

    #[test]
    fn a_link_goes_right_below_its_source_after_its_earlier_links() {
        let mut f = Fixture::new();
        let a = f.tab(f.today, None);
        let b = f.tab(f.today, None);
        assert_eq!(f.slot(a), Some(Slot { parent: f.today, index: 1 }));
        // A opens 1 and 2, 1 opens 1a: the list reads A, 1, 1a, 2, and the next link of A goes after it.
        let t = f.today;
        let one = f.tab(t, Some(a));
        let two = f.tab(t, Some(a));
        let one_a = f.tab(t, Some(one));
        let order = vec![a, one, one_a, two, b];
        f.doc.item_mut(t).unwrap().children = order;
        assert_eq!(f.slot(a), Some(Slot { parent: t, index: 4 }), "after A's whole list, above B");
        assert_eq!(f.slot(one), Some(Slot { parent: t, index: 3 }), "after 1's list, above 2");
        assert_eq!(below_source(&f.doc, a, false, Some(t)), Some(Slot { parent: t, index: 1 }), "straight below without the list");
        assert_eq!(f.slot(b), Some(Slot { parent: t, index: 5 }));
    }

    #[test]
    fn a_tab_in_a_folder_or_split_in_today() {
        let mut f = Fixture::new();
        let t = f.today;
        let folder = f.add(SidebarItem::new_folder("F", Some(t)));
        let x = f.tab(folder, None);
        assert_eq!(f.slot(x), Some(Slot { parent: folder, index: 1 }));
        let split = f.add(SidebarItem::new_split(Some(t)));
        let p1 = f.tab(split, None);
        let _p2 = f.tab(split, None);
        assert_eq!(f.slot(p1), Some(Slot { parent: t, index: 2 }), "below the split, never a pane of it");
    }

    #[test]
    fn a_pinned_tabs_links_line_up_in_today() {
        let mut f = Fixture::new();
        let p = f.tab(f.pinned, None);
        let t = f.today;
        let _other = f.tab(t, None);
        assert_eq!(f.slot(p), None, "its first link goes where new tabs go");
        assert_eq!(below_source(&f.doc, p, false, Some(t)), None);
        let first = f.tab(t, Some(p));
        f.doc.item_mut(t).unwrap().children = vec![first, _other];
        assert_eq!(f.slot(p), Some(Slot { parent: t, index: 1 }), "the next after the first");
    }

    #[test]
    fn a_live_folder_fills_itself_and_a_tab_group_takes_its_links() {
        let mut f = Fixture::new();
        let t = f.today;
        let mut live = SidebarItem::new_folder("L", Some(t));
        live.live_folder = Some(Default::default());
        let live = f.add(live);
        let x = f.tab(live, None);
        assert_eq!(f.slot(x), None);
        let group = f.add(SidebarItem::new_tab_group("G", Some(t)));
        let g = f.tab(group, None);
        let _g2 = f.tab(group, None);
        assert_eq!(in_tab_group(&f.doc, g, true), Some(Slot { parent: group, index: 0 }));
        assert_eq!(in_tab_group(&f.doc, g, false), Some(Slot { parent: group, index: 2 }));
        // In front: below the source, inside the group. Behind, setting off: the group's own place.
        assert_eq!(first_slot(&f.doc, g, &popup_slots(false, false), Some(t), true), Some(Slot { parent: group, index: 1 }));
        assert_eq!(first_slot(&f.doc, g, &popup_slots(true, false), Some(t), true), Some(Slot { parent: group, index: 0 }));
    }

    #[test]
    fn behind_the_page_only_with_the_setting() {
        assert_eq!(popup_slots(false, false), vec![PopupSlot::BelowSource { after_earlier_links: true }, PopupSlot::SourcesTabGroup]);
        assert_eq!(popup_slots(true, false), vec![PopupSlot::SourcesTabGroup]);
        assert_eq!(popup_slots(true, true), vec![PopupSlot::BelowSource { after_earlier_links: true }, PopupSlot::SourcesTabGroup]);
    }
}
