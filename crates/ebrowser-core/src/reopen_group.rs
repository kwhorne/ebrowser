//! ⇧⌘T and ⌘Z after Delete Folder or a Tidy Tabs group's Close Group (Cra's ReopenClosedGroup,
//! #1207): the group is read before its tabs go to the Archive, so it can be built again as it was,
//! in its place, with its tabs. After Delete Folder on a folder, ⇧⌘T does what Arc 1.176.1 does:
//! the folder first, then its tabs one per press; ⌘Z brings all of it back at once. A Tidy Tabs
//! group can't stand empty, so one press brings back all of it.
//!
//! The record is kept in memory only, so the Archive's entries keep the shape they are saved in;
//! after a relaunch the tabs come back one at a time, as before.

use std::collections::{HashMap, HashSet};

use crate::archive::Archive;
use crate::codec::{Id, Timestamp};
use crate::sidebar::{ContainerKind, ItemData, SidebarDocument, SidebarItem};

/// A group as Delete Folder or Close Group found it.
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// The group, then every folder and split in it, each as it was, its rows in order.
    pub frames: Vec<SidebarItem>,
    /// Its tabs, in sidebar order: the ones that go to the Archive.
    pub archived: Vec<Id>,
    /// The folders in `frames` that were open.
    pub open: HashSet<Id>,
    /// The group's parent, and its index there.
    pub parent: Id,
    pub index: usize,
    /// Above the line, in Pinned: with its parent gone it comes back at the top of Pinned.
    pub pinned: bool,
    /// Delete Folder on a folder: ⇧⌘T brings back its folders first and then its tabs one per
    /// press, ⌘Z all at once. False for a Tidy Tabs group, which can't stand empty.
    pub folders_first: bool,
}

/// What a press brings back: the folders and splits built again, outer first, and the tabs
/// taken from the Archive, each with the row it goes into.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reopened {
    pub frames: Vec<SidebarItem>,
    pub tabs: Vec<(Id, Id)>,
    /// What goes in at `index` among `parent`'s children.
    pub top: Vec<Id>,
    pub parent: Id,
    pub index: usize,
}

/// What Delete Folder or Close Group needs to build `group` again once its tabs are gone, read
/// before the first one goes; `deleting` for Delete Folder. None for a folder in Favorites, a live
/// folder, which fills itself, and a group with no tab, which leaves nothing in the Archive.
pub fn closing(doc: &SidebarDocument, group: Id, deleting: bool, is_open: impl Fn(&SidebarItem) -> bool) -> Option<Record> {
    let g = doc.item(group).filter(|g| g.is_folder() && !g.is_live_folder())?;
    let parent = g.parent_id?;
    let index = doc.item(parent)?.children.iter().position(|c| *c == group)?;
    let pinned = match doc.root_container(group)? {
        ContainerKind::Today { .. } => false,
        ContainerKind::Pinned { .. } => true,
        ContainerKind::Favorites { .. } => return None,
    };
    let mut frames = Vec::new();
    let mut tabs = Vec::new();
    fn walk(doc: &SidebarDocument, it: &SidebarItem, depth: usize, frames: &mut Vec<SidebarItem>, tabs: &mut Vec<Id>) {
        if it.is_tab() {
            tabs.push(it.id);
            return;
        }
        if depth >= 64 || !(it.is_split() || (it.is_folder() && !it.is_live_folder())) {
            return;
        }
        frames.push(it.clone());
        for c in &it.children {
            if let Some(child) = doc.item(*c) {
                walk(doc, child, depth + 1, frames, tabs);
            }
        }
    }
    walk(doc, g, 0, &mut frames, &mut tabs);
    if tabs.is_empty() {
        return None;
    }
    let open = frames.iter().filter(|f| f.is_folder() && is_open(f)).map(|f| f.id).collect();
    Some(Record { frames, archived: tabs, open, parent, index, pinned, folders_first: deleting && !g.is_tab_group() })
}

/// The group again, with each of its tabs still in the Archive (`in_archive`), in their order, the
/// folders and splits inside it too. A split left with fewer than two panes doesn't come back and
/// its pane takes its place. The group goes back at its place in its parent while that parent is
/// still in the space (`in_space`), else at the top of the space's Today or Pinned. None while one
/// of its folders or splits is in the sidebar again.
pub fn reopened(
    closed: &Record,
    (today, pinned): (Id, Id),
    doc: &SidebarDocument,
    in_space: impl Fn(Id) -> bool,
    in_archive: impl Fn(Id) -> bool,
) -> Option<Reopened> {
    let outer = closed.frames.first()?;
    if closed.frames.iter().any(|f| doc.item(f.id).is_some()) {
        return None;
    }
    let home = if closed.pinned { pinned } else { today };
    let in_place = doc.item(closed.parent).is_some() && (closed.parent == home || in_space(closed.parent));
    let frames: HashMap<Id, &SidebarItem> = closed.frames.iter().map(|f| (f.id, f)).collect();
    let archived: HashSet<Id> = closed.archived.iter().copied().collect();
    let mut built: Vec<SidebarItem> = Vec::new();
    let mut rows: HashMap<Id, Id> = HashMap::new();
    fn back(
        id: Id,
        depth: usize,
        frames: &HashMap<Id, &SidebarItem>,
        archived: &HashSet<Id>,
        in_archive: &dyn Fn(Id) -> bool,
        built: &mut Vec<SidebarItem>,
        rows: &mut HashMap<Id, Id>,
    ) -> Vec<Id> {
        if archived.contains(&id) {
            return if in_archive(id) { vec![id] } else { Vec::new() };
        }
        let Some(frame) = frames.get(&id).filter(|_| depth < 64) else { return Vec::new() };
        let mut f = (*frame).clone();
        let inside: Vec<Id> = f.children.iter().flat_map(|c| back(*c, depth + 1, frames, archived, in_archive, built, rows)).collect();
        if f.is_split() && inside.len() < 2 {
            return inside;
        }
        for r in &inside {
            rows.insert(*r, id);
        }
        f.children = inside.clone();
        if let ItemData::Split(s) = &mut f.data {
            s.width_factors.retain(|k, _| inside.contains(k));
            if !s.focus_tab_id.is_some_and(|t| inside.contains(&t)) {
                s.focus_tab_id = inside.first().copied();
            }
        }
        built.push(f);
        vec![id]
    }
    let top = back(outer.id, 0, &frames, &archived, &in_archive, &mut built, &mut rows);
    if top.is_empty() {
        return None;
    }
    let parent = if in_place { closed.parent } else { home };
    for r in &top {
        rows.insert(*r, parent);
    }
    let groups: Vec<SidebarItem> = built
        .into_iter()
        .rev()
        .map(|mut f| {
            f.parent_id = rows.get(&f.id).copied();
            f
        })
        .collect();
    let ids: HashSet<Id> = groups.iter().map(|g| g.id).collect();
    let mut tabs: Vec<(Id, Id)> = closed.archived.iter().filter_map(|t| rows.get(t).map(|r| (*t, *r))).collect();
    tabs.retain(|(t, _)| !ids.contains(t));
    let count = if in_place { doc.item(parent).map_or(0, |p| p.children.len()) } else { 0 };
    Some(Reopened { frames: groups, tabs, top, parent, index: if in_place { closed.index.min(count) } else { 0 } })
}

/// What one press brings back of `closed` for `tab`, the tab ⇧⌘T or ⌘Z (`undo`) takes from the
/// Archive. While none of it is back: all of it, or for ⇧⌘T after Delete Folder the folders alone
/// (`tab` stays in the Archive). Once the folders are back, after Delete Folder, one row into its
/// folder. None otherwise: the tab then goes back alone.
pub fn next(
    closed: &Record,
    tab: Id,
    undo: bool,
    (today, pinned): (Id, Id),
    doc: &SidebarDocument,
    in_space: impl Fn(Id) -> bool,
    in_archive: impl Fn(Id) -> bool,
) -> Option<Reopened> {
    if !closed.frames.iter().any(|f| doc.item(f.id).is_some()) {
        let all = undo || !closed.folders_first;
        return reopened(closed, (today, pinned), doc, in_space, |t| all && in_archive(t));
    }
    if !closed.folders_first {
        return None;
    }
    row(closed, tab, (today, pinned), doc, in_space, in_archive)
}

/// Delete Folder's later presses: the row `tab` was in comes back into its folder, right after the
/// nearest row before it there that is back, else first. The row is the tab, or the split it was
/// in with every pane still in the Archive, as one row (or the tab alone when no other pane is left).
fn row(
    closed: &Record,
    tab: Id,
    (today, pinned): (Id, Id),
    doc: &SidebarDocument,
    in_space: impl Fn(Id) -> bool,
    in_archive: impl Fn(Id) -> bool,
) -> Option<Reopened> {
    let holder = closed.frames.iter().find(|f| f.children.contains(&tab))?;
    let whole = holder.is_split();
    let row = if whole { holder.id } else { tab };
    let folder = if whole { holder.parent_id? } else { holder.id };
    let rows = &closed.frames.iter().find(|f| f.id == folder)?.children;
    let at = rows.iter().position(|r| *r == row)?;
    let now = doc.item(folder)?;
    if !in_space(folder) {
        return None;
    }
    let index = rows[..at].iter().rev().find_map(|r| now.children.iter().position(|c| c == r)).map_or(0, |i| i + 1);
    if !whole {
        return Some(Reopened { frames: Vec::new(), tabs: vec![(tab, folder)], top: vec![tab], parent: folder, index });
    }
    let inside: Vec<SidebarItem> = closed.frames.iter().filter(|f| f.id == holder.id || f.parent_id == Some(holder.id)).cloned().collect();
    let one = Record { frames: inside, archived: closed.archived.clone(), open: closed.open.clone(), parent: folder, index, pinned: closed.pinned, folders_first: false };
    reopened(&one, (today, pinned), doc, in_space, in_archive)
}

/// The records kept, newest first: the newest 50.
#[derive(Clone, Debug, Default)]
pub struct Records {
    all: Vec<Record>,
}

impl Records {
    pub fn keep(&mut self, record: Record) {
        self.all.insert(0, record);
        self.all.truncate(50);
    }

    /// ⇧⌘T or ⌘Z (`undo`) takes `tab` from the Archive: what `next` brings back of the newest record
    /// that holds `tab`, and which of its folders were open. None for the tab alone. The record ends
    /// then, and once all of its group is back; a Delete Folder record stays for the next press
    /// while a tab of it is still in the Archive.
    pub fn reopening(&mut self, tab: Id, undo: bool, space: Id, doc: &SidebarDocument, archive: &Archive) -> Option<(Reopened, HashSet<Id>)> {
        let i = self.all.iter().position(|r| r.archived.contains(&tab))?;
        let closed = self.all[i].clone();
        let s = doc.space(space)?;
        let (today, pinned) = (s.today_container_id, s.pinned_container_id);
        let in_archive = |t: Id| archive.iter().any(|a| a.id() == t);
        let in_space = |f: Id| doc.space_of_item(f) == Some(space);
        let back = next(&closed, tab, undo, (today, pinned), doc, in_space, in_archive);
        let left = closed.archived.iter().any(|t| in_archive(*t) && !back.as_ref().is_some_and(|b| b.tabs.iter().any(|(x, _)| x == t)));
        if back.is_none() || !closed.folders_first || !left {
            self.all.remove(i);
        }
        back.map(|b| (b, closed.open))
    }
}

impl SidebarDocument {
    /// Puts back what a press brings back: its folders and splits, and its tabs out of the Archive.
    /// Returns the tabs that came back.
    pub fn apply_reopened(&mut self, back: &Reopened, archive: &mut Archive, now: Timestamp) -> Vec<Id> {
        if self.item(back.parent).is_none() {
            return Vec::new();
        }
        for f in &back.frames {
            self.push_item(f.clone());
        }
        let mut restored = Vec::new();
        for (tab, row) in &back.tabs {
            let Some(at) = archive.iter().position(|a| a.id() == *tab) else { continue };
            let Some(entry) = archive.remove(at) else { continue };
            let mut item = entry.item;
            if let ItemData::Tab(t) = &mut item.data {
                t.live_item_url = None;
                t.live_subtitle = None;
                t.live_gone_at = None;
                t.time_last_active_at = Some(now);
            }
            item.parent_id = Some(*row);
            item.children.clear();
            item.is_unread = false;
            self.push_item(item);
            restored.push(*tab);
        }
        // A frame's rows were set when it was built; the tab's own folder lists it only when it
        // comes back one row at a time.
        let frame_ids: HashSet<Id> = back.frames.iter().map(|f| f.id).collect();
        for (tab, row) in &back.tabs {
            if !frame_ids.contains(row) && !back.top.contains(tab) && let Some(r) = self.item_mut(*row) && !r.children.contains(tab) {
                r.children.push(*tab);
            }
        }
        // Children a frame lists but that didn't come back go.
        for f in &back.frames {
            let present: Vec<Id> = f.children.iter().copied().filter(|c| self.item(*c).is_some()).collect();
            if let Some(it) = self.item_mut(f.id) {
                it.children = present;
            }
        }
        if let Some(p) = self.item_mut(back.parent) {
            let at = back.index.min(p.children.len());
            for (k, id) in back.top.iter().enumerate() {
                p.children.insert(at + k, *id);
            }
        }
        for id in &back.top {
            if let Some(it) = self.item_mut(*id) {
                it.parent_id = Some(back.parent);
            }
        }
        restored
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::ArchiveReason;
    use crate::sidebar::SidebarItem;

    fn now() -> Timestamp {
        Timestamp::now()
    }

    /// A folder Reading in Pinned with a, a sub-folder Sub (b, c) and d; Pinned holds x before it.
    fn setup() -> (SidebarDocument, Id, Id, Id, Vec<Id>) {
        let mut doc = SidebarDocument::fresh();
        let space = doc.spaces[0].id;
        let pinned = doc.spaces[0].pinned_container_id;
        let x = doc.add_tab(pinned, "https://x.example/", false).unwrap();
        let folder = SidebarItem::new_folder("Reading", Some(pinned));
        let reading = folder.id;
        doc.push_item(folder);
        doc.item_mut(pinned).unwrap().children.push(reading);
        let a = doc.add_tab(reading, "https://a.example/", false).unwrap();
        let sub = SidebarItem::new_folder("Sub", Some(reading));
        let sub_id = sub.id;
        doc.push_item(sub);
        doc.item_mut(reading).unwrap().children.push(sub_id);
        let b = doc.add_tab(sub_id, "https://b.example/", false).unwrap();
        let c = doc.add_tab(sub_id, "https://c.example/", false).unwrap();
        let d = doc.add_tab(reading, "https://d.example/", false).unwrap();
        (doc, space, reading, sub_id, vec![x, a, b, c, d])
    }

    fn delete(doc: &mut SidebarDocument, archive: &mut Archive, id: Id, open: &HashSet<Id>) -> Record {
        let record = closing(doc, id, true, |f| open.contains(&f.id)).unwrap();
        assert!(doc.delete_folder(id, archive, now()));
        record
    }

    fn press(records: &mut Records, doc: &mut SidebarDocument, archive: &mut Archive, space: Id, undo: bool) -> Option<Vec<Id>> {
        let tab = archive.front()?.id();
        let (back, _) = records.reopening(tab, undo, space, doc, archive)?;
        Some(doc.apply_reopened(&back, archive, now()))
    }

    #[test]
    fn command_z_after_delete_folder_brings_all_of_it_back_in_its_place() {
        let (mut doc, space, reading, sub, t) = setup();
        let pinned = doc.spaces[0].pinned_container_id;
        let before = doc.item(pinned).unwrap().children.clone();
        let mut archive = Archive::new();
        let mut records = Records::default();
        records.keep(delete(&mut doc, &mut archive, reading, &HashSet::from([reading])));
        assert!(doc.item(reading).is_none() && archive.len() == 4);
        let back = press(&mut records, &mut doc, &mut archive, space, true).unwrap();
        assert_eq!(back.len(), 4);
        assert!(archive.is_empty());
        assert_eq!(doc.item(pinned).unwrap().children, before);
        assert_eq!(doc.item(reading).unwrap().children, vec![t[1], sub, t[4]]);
        assert_eq!(doc.item(sub).unwrap().children, vec![t[2], t[3]]);
        assert_eq!(doc.item(t[2]).unwrap().parent_id, Some(sub));
        assert!(press(&mut records, &mut doc, &mut archive, space, true).is_none());
    }

    #[test]
    fn shift_command_t_brings_the_folders_first_then_a_tab_a_press() {
        let (mut doc, space, reading, sub, t) = setup();
        let mut archive = Archive::new();
        let mut records = Records::default();
        records.keep(delete(&mut doc, &mut archive, reading, &HashSet::new()));
        // First press: the folders, empty, and no tab.
        assert_eq!(press(&mut records, &mut doc, &mut archive, space, false).unwrap(), Vec::<Id>::new());
        assert!(doc.item(reading).unwrap().children == vec![sub] && doc.item(sub).unwrap().children.is_empty());
        assert_eq!(archive.len(), 4);
        // Then one each, the newest archived first (d), each in its place.
        assert_eq!(press(&mut records, &mut doc, &mut archive, space, false).unwrap(), vec![t[4]]);
        assert_eq!(doc.item(reading).unwrap().children, vec![sub, t[4]]);
        assert_eq!(press(&mut records, &mut doc, &mut archive, space, false).unwrap(), vec![t[3]]);
        assert_eq!(press(&mut records, &mut doc, &mut archive, space, false).unwrap(), vec![t[2]]);
        assert_eq!(doc.item(sub).unwrap().children, vec![t[2], t[3]]);
        assert_eq!(press(&mut records, &mut doc, &mut archive, space, false).unwrap(), vec![t[1]]);
        assert_eq!(doc.item(reading).unwrap().children, vec![t[1], sub, t[4]]);
        assert!(archive.is_empty());
    }

    #[test]
    fn a_tidy_group_comes_back_whole_at_one_press() {
        let mut doc = SidebarDocument::fresh();
        let space = doc.spaces[0].id;
        let today = doc.spaces[0].today_container_id;
        let loose = doc.add_tab(today, "https://loose.example/", false).unwrap();
        let g = SidebarItem::new_tab_group("Movies", Some(today));
        let group = g.id;
        doc.push_item(g);
        doc.item_mut(today).unwrap().children.push(group);
        let a = doc.add_tab(group, "https://a.example/", false).unwrap();
        let b = doc.add_tab(group, "https://b.example/", false).unwrap();
        let before = doc.item(today).unwrap().children.clone();
        let mut archive = Archive::new();
        let mut records = Records::default();
        let record = closing(&doc, group, true, |_| true).unwrap();
        assert!(!record.folders_first);
        records.keep(record);
        doc.delete_folder(group, &mut archive, now());
        assert_eq!(press(&mut records, &mut doc, &mut archive, space, false).unwrap().len(), 2);
        assert_eq!(doc.item(today).unwrap().children, before);
        assert_eq!(doc.item(group).unwrap().children, vec![a, b]);
        assert!(doc.item(group).unwrap().is_tab_group());
        assert!(doc.item(loose).is_some());
    }

    #[test]
    fn a_split_in_the_folder_comes_back_as_one_row() {
        let (mut doc, space, reading, _sub, t) = setup();
        let split = doc.create_split(&[t[1], t[4]], None, true, 4, now()).unwrap();
        assert_eq!(doc.item(split).unwrap().parent_id, Some(reading));
        let mut archive = Archive::new();
        let mut records = Records::default();
        records.keep(delete(&mut doc, &mut archive, reading, &HashSet::new()));
        press(&mut records, &mut doc, &mut archive, space, true).unwrap();
        let s = doc.item(split).unwrap();
        assert!(s.is_split() && s.children == vec![t[1], t[4]] && s.parent_id == Some(reading));
        assert!(doc.item(reading).unwrap().children.contains(&split));
    }

    #[test]
    fn no_record_for_a_favorite_folder_an_empty_one_or_a_tab_closed_alone() {
        let (mut doc, space, reading, _sub, t) = setup();
        let today = doc.spaces[0].today_container_id;
        let empty = SidebarItem::new_folder("Empty", Some(today));
        let e = empty.id;
        doc.push_item(empty);
        doc.item_mut(today).unwrap().children.push(e);
        assert!(closing(&doc, e, true, |_| true).is_none());
        let mut archive = Archive::new();
        let mut records = Records::default();
        records.keep(closing(&doc, reading, true, |_| true).unwrap());
        // A tab closed alone, outside the record: no group comes with it.
        doc.archive_tab(&mut archive, t[0], ArchiveReason::Manual, now());
        assert!(records.reopening(t[0], true, space, &doc, &archive).is_none());
    }
}
