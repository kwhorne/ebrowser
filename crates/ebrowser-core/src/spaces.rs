//! Spaces and the sidebar's sections: making, renaming, deleting and switching spaces, moving
//! items between Favorites, Pinned and Today, folders and whether they are open. Cra's
//! `SidebarStore` (createSpace, deleteSpace, focusSpace, moveItem, pinTab, addToFavorites,
//! createFolder) and `SpaceRenameDialog`, without what needs parts not ported yet: shared
//! favorites, profiles' own favorites lists, splits as drop targets, live folders and ⌘-click groups.

use crate::archive::ArchiveReason;
use crate::codec::{Id, Timestamp};
use crate::sidebar::{ContainerKind, SidebarDocument, SidebarItem, Space};
use crate::theme::SpaceTheme;
use crate::windows::WindowPrefs;

/// What Rename Space keeps of a typed name: trimmed and cut to the limit; None when it is empty
/// or unchanged.
pub fn renamed_title(input: &str, current: &str) -> Option<String> {
    let name = Space::limited_title(input.trim());
    (!name.is_empty() && name != current).then_some(name)
}

impl SidebarDocument {
    /// The spaces in the sidebar's order; any missing from `space_order` follow.
    pub fn ordered_spaces(&self) -> Vec<&Space> {
        let mut out: Vec<&Space> = self.space_order.iter().filter_map(|id| self.space(*id)).collect();
        for s in &self.spaces {
            if !self.space_order.contains(&s.id) {
                out.push(s);
            }
        }
        out
    }

    pub fn space_mut(&mut self, id: Id) -> Option<&mut Space> {
        self.spaces.iter_mut().find(|s| s.id == id)
    }

    /// A new space at the end, with its three containers. With no theme it takes the next preset.
    pub fn create_space(&mut self, title: &str, emoji: &str, theme: Option<SpaceTheme>, now: Timestamp) -> Id {
        let id = Id::new();
        let containers = [
            SidebarItem::new_container(ContainerKind::Favorites { space_id: id }, Id::new()),
            SidebarItem::new_container(ContainerKind::Pinned { space_id: id }, Id::new()),
            SidebarItem::new_container(ContainerKind::Today { space_id: id }, Id::new()),
        ];
        let theme = theme.unwrap_or_else(|| SpaceTheme::preset_for_new_space(self.space_order.len()));
        self.spaces.push(Space {
            id,
            title: Space::limited_title(title.trim()),
            emoji: emoji.to_string(),
            theme,
            favorites_container_id: containers[0].id,
            pinned_container_id: containers[1].id,
            today_container_id: containers[2].id,
            created_at: now,
            profile_id: None,
            symbol: None,
            icon_image: None,
            standalone_window_id: None,
            search_engine: None,
        });
        for c in containers {
            self.push_item(c);
        }
        self.space_order.push(id);
        id
    }

    /// Whether `container` is a profile's favorites list, which outlives any one space.
    pub fn is_profile_list(&self, container: Id) -> bool {
        self.profile_favorites.as_ref().is_some_and(|l| l.iter().any(|p| p.container_id == container))
    }

    /// Deletes a space, the last one never. Its tabs go to the Archive as "space deleted"; its
    /// folders and containers go. Returns whether it went; the windows that showed it are the
    /// caller's (`WindowPrefs::forget_space`).
    pub fn delete_space(&mut self, id: Id, archive: &mut crate::archive::Archive, now: Timestamp) -> bool {
        if self.space_order.len() <= 1 || !self.space_order.contains(&id) {
            return false;
        }
        let Some(space) = self.space(id).cloned() else { return false };
        let favorites: Vec<Id> =
            if self.is_profile_list(space.favorites_container_id) { vec![] } else { vec![space.favorites_container_id] };
        let containers: Vec<Id> = favorites.iter().copied().chain([space.pinned_container_id, space.today_container_id]).collect();
        let tabs: Vec<Id> = containers.iter().flat_map(|c| self.tabs_under(*c)).map(|t| t.id).collect();
        for tab in tabs {
            self.archive_tab(archive, tab, ArchiveReason::SpaceDeleted, now);
        }
        for c in containers {
            self.remove_item(c);
        }
        self.spaces.retain(|s| s.id != id);
        self.space_order.retain(|s| *s != id);
        true
    }

    /// The space `offset` steps from `current` in the sidebar's order, wrapping around.
    pub fn space_at_offset(&self, current: Id, offset: isize) -> Option<Id> {
        let order: Vec<Id> = self.ordered_spaces().iter().map(|s| s.id).collect();
        let i = order.iter().position(|s| *s == current)? as isize;
        let n = order.len() as isize;
        (n > 1).then(|| order[((i + offset) % n + n) as usize % n as usize])
    }

    /// The space `offset` places from `current` in the sidebar's order, without wrapping: a
    /// swipe stops at the first and the last.
    pub fn space_beside(&self, current: Id, offset: isize) -> Option<Id> {
        let order: Vec<Id> = self.ordered_spaces().iter().map(|s| s.id).collect();
        let i = order.iter().position(|s| *s == current)? as isize + offset;
        usize::try_from(i).ok().and_then(|i| order.get(i).copied())
    }

    /// The `n`th space, counted from 1 (⌃1–⌃9).
    pub fn space_number(&self, n: usize) -> Option<Id> {
        n.checked_sub(1).and_then(|i| self.ordered_spaces().get(i).map(|s| s.id))
    }

    pub fn move_space(&mut self, id: Id, index: usize) {
        if let Some(from) = self.space_order.iter().position(|s| *s == id) {
            self.space_order.remove(from);
            let at = index.min(self.space_order.len());
            self.space_order.insert(at, id);
        }
    }

    /// The container kind at the top of `id`'s tree, without its space.
    fn root_kind(&self, id: Id) -> Option<ContainerKind> {
        self.root_container(id)
    }

    pub fn is_under(&self, id: Id, ancestor: Id) -> bool {
        let mut current = self.item(id).and_then(|i| i.parent_id);
        for _ in 0..self.items.len() {
            match current {
                Some(p) if p == ancestor => return true,
                Some(p) => current = self.item(p).and_then(|i| i.parent_id),
                None => return false,
            }
        }
        false
    }

    /// The live folder `id` is, or is in (Cra's `liveFolder(containing:)`).
    pub fn live_folder_containing(&self, id: Id) -> Option<Id> {
        let mut current = Some(id);
        for _ in 0..64 {
            let item = self.item(current?)?;
            if item.is_live_folder() {
                return Some(item.id);
            }
            current = item.parent_id;
        }
        None
    }

    fn hide_live_item(&mut self, id: Id, folder: Id) {
        let Some(url) = self.item(id).and_then(|i| i.tab()).and_then(|t| t.live_item_url.clone()) else { return };
        if let Some(live) = self.item_mut(folder).and_then(|f| f.live_folder.as_mut()) {
            if !live.hidden_items.contains(&url) {
                live.hidden_items.push(url);
            }
            // Arc keeps a short list; old pull requests are long closed.
            let over = live.hidden_items.len().saturating_sub(200);
            live.hidden_items.drain(..over);
        }
        if let Some(t) = self.item_mut(id).and_then(|i| i.tab_mut()) {
            t.live_item_url = None;
            t.live_subtitle = None;
            t.live_gone_at = None;
        }
    }

    /// Whether `id` may go into `new_parent` at all (Cra's checks in `moveItem`), as `move_item`
    /// and the sidebar's drop marker both ask: not into itself or a split; a tab group only into
    /// Today, and holding tabs and splits only; nothing into a live folder from outside it; and
    /// a live folder, or what holds one, never into Today, where folders unpack.
    pub fn may_move(&self, id: Id, new_parent: Id) -> bool {
        let (Some(item), Some(target)) = (self.item(id), self.item(new_parent)) else { return false };
        if id == new_parent || self.is_under(new_parent, id) || target.is_split() {
            return false;
        }
        if item.is_tab_group() && !matches!(target.container(), Some(ContainerKind::Today { .. })) {
            return false;
        }
        if target.is_tab_group() && !(item.is_tab() || item.is_split()) {
            return false;
        }
        if self.live_folder_containing(new_parent).is_some() && item.parent_id != Some(new_parent) {
            return false;
        }
        let into_today = matches!(self.root_kind(new_parent), Some(ContainerKind::Today { .. }));
        if into_today && (item.is_live_folder() || self.tabs_and_folders_under(id).any(|i| i.is_live_folder())) {
            return false;
        }
        true
    }

    /// The items under `id`, each once.
    fn tabs_and_folders_under(&self, id: Id) -> impl Iterator<Item = &SidebarItem> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut stack: Vec<Id> = self.item(id).map(|i| i.children.clone()).unwrap_or_default();
        while let Some(c) = stack.pop() {
            if !seen.insert(c) {
                continue;
            }
            if let Some(it) = self.item(c) {
                stack.extend(it.children.iter().copied());
                out.push(it);
            }
        }
        out.into_iter()
    }

    /// Moves `id` into `new_parent` at `index` (the end when None). In Pinned or Favorites a tab's
    /// current page becomes its home. A plain folder moved into Today unpacks into its tabs unless
    /// `folder_cards`; a tab group stays in Today. Returns whether anything moved.
    pub fn move_item(&mut self, id: Id, new_parent: Id, index: Option<usize>, folder_cards: bool) -> bool {
        if !self.may_move(id, new_parent) {
            return false;
        }
        let Some(item) = self.item(id).cloned() else { return false };
        let into_today = matches!(self.root_kind(new_parent), Some(ContainerKind::Today { .. }));
        let from = item.parent_id;
        // Taken out of a live folder: it stays out there (Arc: hiddenItems), and is a plain tab.
        if from != Some(new_parent)
            && let Some(live) = from.and_then(|f| self.live_folder_containing(f)) {
                self.hide_live_item(id, live);
            }
        if !folder_cards && into_today && item.is_folder() && !item.is_tab_group() && !item.is_link_group() {
            // Out of its place first, so the slots counted below are only the new parent's.
            let from = item.parent_id;
            let old_index = from.and_then(|p| self.item(p)).and_then(|p| p.children.iter().position(|c| *c == id));
            self.detach(id);
            let mut at = index;
            if let (Some(a), Some(old)) = (at.as_mut(), old_index)
                && from == Some(new_parent) && old < *a {
                    *a -= 1;
                }
            // Its rows in order, a folder inside unpacked in place: each lands after the last.
            for child in item.children {
                let before = self.item(new_parent).map_or(0, |p| p.children.len());
                if self.move_item(child, new_parent, at, folder_cards) {
                    let added = self.item(new_parent).map_or(0, |p| p.children.len()).saturating_sub(before);
                    if let Some(a) = at.as_mut() {
                        *a += added;
                    }
                }
            }
            // Anything that couldn't come out stays in the folder, which takes the slot.
            if self.item(id).is_some_and(|f| f.children.is_empty()) {
                self.take_item(id);
            } else if let Some(parent) = self.item_mut(new_parent) {
                let slot = at.unwrap_or(parent.children.len()).min(parent.children.len());
                parent.children.insert(slot, id);
                if let Some(f) = self.item_mut(id) {
                    f.parent_id = Some(new_parent);
                }
            }
            return true;
        }
        let from = item.parent_id;
        let old_index = from.and_then(|p| self.item(p)).and_then(|p| p.children.iter().position(|c| *c == id));
        self.detach(id);
        let parent = self.item_mut(new_parent).expect("checked above");
        // A slot named counted the item in its old place; the end is the end without it.
        let mut at = index.unwrap_or(parent.children.len());
        if index.is_some() && from == Some(new_parent) && old_index.is_some_and(|old| old < at) {
            at -= 1;
        }
        at = at.min(parent.children.len());
        parent.children.insert(at, id);
        let pinned = matches!(self.root_kind(new_parent), Some(ContainerKind::Pinned { .. } | ContainerKind::Favorites { .. }));
        let it = self.item_mut(id).expect("checked above");
        it.parent_id = Some(new_parent);
        if pinned
            && let Some(tab) = it.tab_mut() {
                tab.make_current_page_home();
            }
        // A pane moved out of its split: a split left with one pane gives way to it.
        if let Some(from) = from.filter(|f| *f != new_parent) {
            self.collapse_split_if_needed(from);
        }
        true
    }

    fn detach(&mut self, id: Id) {
        if let Some(p) = self.item(id).and_then(|i| i.parent_id)
            && let Some(parent) = self.item_mut(p) {
                parent.children.retain(|c| *c != id);
            }
    }

    /// A tab in a split moves as its split.
    pub(crate) fn movable(&self, id: Id) -> Id {
        self.item(id)
            .and_then(|i| i.parent_id)
            .filter(|p| self.item(*p).is_some_and(SidebarItem::is_split))
            .unwrap_or(id)
    }

    /// ⌘D: a Today tab goes to the end of Pinned; a pinned tab or favorite to the top of Today.
    pub fn toggle_pinned(&mut self, id: Id) -> bool {
        let id = self.movable(id);
        let Some(space) = self.space_of_item(id).and_then(|s| self.space(s)).cloned() else { return false };
        if self.is_pinned(id) {
            self.move_item(id, space.today_container_id, Some(0), true)
        } else {
            self.move_item(id, space.pinned_container_id, None, true)
        }
    }

    /// Moves a tab (or its split) to the top of another space's Today (the bar's "Move Tab to …").
    pub fn move_to_space(&mut self, id: Id, space: Id) -> bool {
        let id = self.movable(id);
        let Some(today) = self.space(space).map(|s| s.today_container_id) else { return false };
        self.move_item(id, today, Some(0), true)
    }

    /// Adds a tab to its space's Favorites. A new favorite takes the tile colour when every
    /// existing one shares it.
    pub fn add_to_favorites(&mut self, id: Id) -> bool {
        let id = self.movable(id);
        let Some(item) = self.item(id) else { return false };
        if !(item.is_tab() || item.is_split()) {
            return false;
        }
        let Some(space) = self.space_of_item(id).and_then(|s| self.space(s)).cloned() else { return false };
        let colours: std::collections::BTreeSet<Option<String>> = self
            .children(space.favorites_container_id)
            .iter()
            .filter(|i| i.is_tab())
            .map(|i| i.tab().and_then(|t| t.tile_color.clone()))
            .collect();
        if !self.move_item(id, space.favorites_container_id, None, true) {
            return false;
        }
        if let (1, Some(Some(colour))) = (colours.len(), colours.into_iter().next())
            && let Some(tab) = self.tab_mut(id).filter(|t| t.tile_color.is_none()) {
                tab.tile_color = Some(colour);
            }
        true
    }

    /// A new folder in `parent` at `index` (the end when None).
    pub fn create_folder(&mut self, name: &str, parent: Id, index: Option<usize>) -> Option<Id> {
        let folder = SidebarItem::new_folder(name, Some(parent));
        let id = folder.id;
        let p = self.item_mut(parent)?;
        let at = index.unwrap_or(p.children.len()).min(p.children.len());
        p.children.insert(at, id);
        self.push_item(folder);
        Some(id)
    }

    /// A tab's right-click menu ▸ Move to Folder (Cra's FolderMoveTarget.menu): the folders of
    /// `space`'s Pinned section, each nested one right after its parent, with its name and how deep
    /// it sits (0 at the top). Live folders hold what they fetch and a tab group is Today's, so
    /// neither is offered.
    pub fn folder_move_targets(&self, space: Id) -> Vec<(Id, String, usize)> {
        let mut out = Vec::new();
        let Some(pinned) = self.space(space).map(|s| s.pinned_container_id) else { return out };
        let mut seen = std::collections::HashSet::from([pinned]);
        let mut stack: Vec<(Id, usize)> = self.children(pinned).iter().rev().map(|c| (c.id, 0)).collect();
        while let Some((id, depth)) = stack.pop() {
            let Some(item) = self.item(id) else { continue };
            if !seen.insert(id) || !item.is_folder() || item.is_live_folder() || item.is_tab_group() {
                continue;
            }
            out.push((id, item.display_title(), depth));
            stack.extend(item.children.iter().rev().map(|c| (*c, depth + 1)));
        }
        out
    }

    /// Move to Folder ▸ a folder (Cra's moveTabToFolder): the tab, or the split it is in, goes last
    /// into `folder` in its own space. Returns whether it moved.
    pub fn move_tab_to_folder(&mut self, tab: Id, folder: Id, folder_cards: bool) -> bool {
        if !self.item(tab).is_some_and(|i| i.is_tab()) {
            return false;
        }
        let Some(f) = self.item(folder) else { return false };
        if !f.is_folder() || f.is_live_folder() || f.is_tab_group() {
            return false;
        }
        let moving = self.split_containing(tab).map_or(tab, |s| s.id);
        if self.space_of_item(moving) != self.space_of_item(folder) {
            return false;
        }
        self.move_item(moving, folder, None, folder_cards) && self.item(moving).is_some_and(|i| i.parent_id == Some(folder))
    }

    /// Move to Folder ▸ New Folder (Cra's createFolder(with:)): a folder named `name` at the top of
    /// the tab's space's Pinned section, with the tab (or its split) in it.
    pub fn create_folder_with(&mut self, tab: Id, name: &str, folder_cards: bool) -> Option<Id> {
        let moving = self.split_containing(tab).map_or(tab, |s| s.id);
        let space = self.space_of_item(moving)?;
        let pinned = self.space(space)?.pinned_container_id;
        let folder = self.create_folder(name, pinned, Some(0))?;
        self.move_item(moving, folder, None, folder_cards);
        Some(folder)
    }

    /// Deletes a folder: its tabs go to the Archive, folders inside it go too.
    pub fn delete_folder(&mut self, id: Id, archive: &mut crate::archive::Archive, now: Timestamp) -> bool {
        if !self.item(id).is_some_and(SidebarItem::is_folder) {
            return false;
        }
        let tabs: Vec<Id> = self.tabs_under(id).iter().map(|t| t.id).collect();
        for tab in tabs {
            self.archive_tab(archive, tab, ArchiveReason::Manual, now);
        }
        self.remove_item(id);
        true
    }

    pub fn rename_item(&mut self, id: Id, title: &str) {
        if let Some(item) = self.item_mut(id) {
            let t = title.trim();
            item.title = (!t.is_empty()).then(|| t.to_string());
        }
    }
}

impl WindowPrefs {
    /// Whether a folder shows its items: a folder when opened, a tab group unless closed.
    pub fn is_expanded(&self, item: &SidebarItem) -> bool {
        if item.is_tab_group() {
            !self.collapsed_tab_groups.contains(&item.id)
        } else {
            self.expanded_folders.contains(&item.id)
        }
    }

    pub fn set_expanded(&mut self, item: &SidebarItem, expanded: bool) {
        let (set, inserting) = if item.is_tab_group() {
            (&mut self.collapsed_tab_groups, !expanded)
        } else {
            (&mut self.expanded_folders, expanded)
        };
        if inserting {
            set.insert(item.id);
        } else {
            set.remove(&item.id);
        }
    }

    /// A folder opened or closed by its row (Cra's setExpanded): open, it shows everything;
    /// closed again, only the open tab (`selected`, when inside it) stays in sight, as in Arc.
    pub fn set_folder_expanded(&mut self, doc: &SidebarDocument, folder: &SidebarItem, expanded: bool, selected: Option<Id>) {
        self.set_expanded(folder, expanded);
        let inside = selected.filter(|t| doc.folder_chain(*t).contains(&folder.id));
        self.peeked_folders = crate::folder_peek::expanding(folder.id, expanded, inside, &self.peeked_folders);
    }

    /// A tab coming on screen: in a closed folder it shows under the outermost closed one (Arc,
    /// Cra's noteShown).
    pub fn peek_shown_tab(&mut self, doc: &SidebarDocument, tab: Id) {
        let chain = doc.folder_chain(tab);
        let peeks = crate::folder_peek::opening(tab, &chain, |f| doc.item(f).is_some_and(|i| self.is_expanded(i)), &self.peeked_folders);
        self.peeked_folders = peeks;
    }

    /// Items moved into a folder (Cra's peekOpenTabs): an open tab among them, or inside them,
    /// stays in sight under the closed folder it went into, as when a folder closes around one.
    pub fn peek_open_tabs(&mut self, doc: &SidebarDocument, ids: &[Id]) {
        let open: Vec<Id> = self.windows.iter().flat_map(|w| w.selected_tab_per_space.values().copied()).collect();
        for tab in open {
            if ids.iter().any(|id| *id == tab || doc.is_under(tab, *id)) {
                self.peek_shown_tab(doc, tab);
            }
        }
    }

    /// A tab closed or gone from the sidebar no longer shows under a closed folder.
    pub fn unpeek(&mut self, tab: Id) {
        if self.peeked_folders.values().any(|t| t.contains(&tab)) {
            self.peeked_folders = crate::folder_peek::removing(tab, &self.peeked_folders);
        }
    }

    pub fn is_pinned_collapsed(&self, space: Id) -> bool {
        self.collapsed_pinned_spaces.contains(&space)
    }

    pub fn toggle_pinned_collapsed(&mut self, space: Id) {
        if !self.collapsed_pinned_spaces.remove(&space) {
            self.collapsed_pinned_spaces.insert(space);
        }
    }

    /// A deleted space leaves every window: those that showed it show `fallback`.
    pub fn forget_space(&mut self, space: Id, fallback: Option<Id>) {
        for w in &mut self.windows {
            w.selected_tab_per_space.remove(&space);
            if w.focused_space_id == Some(space) {
                w.focused_space_id = fallback;
            }
        }
        self.collapsed_pinned_spaces.remove(&space);
        self.favorites_empty_state_dismissed.remove(&space);
    }
}

/// One row of the sidebar's Pinned or Today list, folders opened as `prefs` says.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarRow {
    pub id: Id,
    /// 0 at the section's top level.
    pub depth: usize,
    pub kind: RowKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowKind {
    Tab,
    Folder { expanded: bool },
    /// A split's panes, listed together.
    Split,
}

impl SidebarDocument {
    /// The rows of `container` as the sidebar lists them: folders with their items while open,
    /// a split as one row.
    pub fn rows(&self, container: Id, prefs: &WindowPrefs) -> Vec<SidebarRow> {
        self.rows_showing(container, prefs, None)
    }

    /// The rows, `loaded` telling which tabs have a page when Settings' "Show loaded tabs in
    /// closed folders" is on: a closed folder then keeps those in sight too.
    pub fn rows_showing(&self, container: Id, prefs: &WindowPrefs, loaded: Option<&dyn Fn(Id) -> bool>) -> Vec<SidebarRow> {
        let mut out = Vec::new();
        self.push_rows(container, 0, prefs, loaded, &mut out);
        out
    }

    fn push_rows(&self, parent: Id, depth: usize, prefs: &WindowPrefs, loaded: Option<&dyn Fn(Id) -> bool>, out: &mut Vec<SidebarRow>) {
        if depth > 32 {
            return;
        }
        for item in self.children(parent) {
            if item.is_tab() {
                out.push(SidebarRow { id: item.id, depth, kind: RowKind::Tab });
            } else if item.is_split() {
                out.push(SidebarRow { id: item.id, depth, kind: RowKind::Split });
            } else if item.is_folder() {
                let expanded = prefs.is_expanded(item);
                out.push(SidebarRow { id: item.id, depth, kind: RowKind::Folder { expanded } });
                if expanded {
                    self.push_rows(item.id, depth + 1, prefs, loaded, out);
                } else {
                    // Its open tabs kept in sight, one level under it (Arc); a pane shows as its split.
                    let mut shown = Vec::new();
                    for tab in self.tabs_in_sight(item.id, prefs, loaded) {
                        let parent = self.item(tab).and_then(|t| t.parent_id).and_then(|p| self.item(p));
                        let (id, kind) = match parent.filter(|p| p.is_split()) {
                            Some(split) => (split.id, RowKind::Split),
                            None => (tab, RowKind::Tab),
                        };
                        if !shown.contains(&id) {
                            shown.push(id);
                            out.push(SidebarRow { id, depth: depth + 1, kind });
                        }
                    }
                }
            }
        }
    }

    /// The tabs of `closing`'s container as the sidebar shows them, top to bottom (Cra's
    /// shownTabs, #105): open folders' tabs, a closed folder's tabs kept in sight, a split's
    /// focused pane, never a tab hidden in a closed folder; `closing` as itself even when it is a
    /// split's other pane. Empty when `closing` isn't among them.
    pub fn tabs_in_sight_around(&self, closing: Id, prefs: &WindowPrefs, loaded: Option<&dyn Fn(Id) -> bool>) -> Vec<Id> {
        let Some(mut root) = self.item(closing).and_then(|i| i.parent_id) else { return Vec::new() };
        for _ in 0..64 {
            let Some(item) = self.item(root) else { return Vec::new() };
            if item.container().is_some() {
                break;
            }
            let Some(parent) = item.parent_id else { return Vec::new() };
            root = parent;
        }
        let shown: Vec<Id> = self
            .rows_showing(root, prefs, loaded)
            .iter()
            .filter(|r| matches!(r.kind, RowKind::Tab | RowKind::Split))
            .filter_map(|r| if r.id == closing { Some(closing) } else { self.tab_for_row(r.id).map(|t| if self.split_containing(closing).is_some_and(|s| s.id == r.id) { closing } else { t }) })
            .collect();
        if shown.contains(&closing) { shown } else { Vec::new() }
    }

    /// The tab that takes a closed tab's place among the rows in sight when nothing else does
    /// (Cra's CloseSuccessor): the one above, else below.
    pub fn close_successor_in_sight(&self, closing: Id, prefs: &WindowPrefs, loaded: Option<&dyn Fn(Id) -> bool>) -> Option<Id> {
        let list = self.tabs_in_sight_around(closing, prefs, loaded);
        crate::close_successor::next(closing, &[], None, &[], |_| false, &list)
    }

    /// The folders around `tab`, from the outermost in, up to its container.
    pub fn folder_chain(&self, tab: Id) -> Vec<Id> {
        let mut chain = Vec::new();
        let mut at = self.item(tab).and_then(|t| t.parent_id);
        while let Some(id) = at {
            if chain.len() > 32 || chain.contains(&id) {
                break;
            }
            match self.item(id) {
                Some(f) if f.is_folder() => {
                    chain.push(id);
                    at = f.parent_id;
                }
                Some(s) if s.is_split() => at = s.parent_id,
                _ => break,
            }
        }
        chain.reverse();
        chain
    }

    /// The tabs a closed folder lists under itself (Cra's peekedTabs), in sidebar order.
    pub fn peeked_tabs(&self, folder: Id, prefs: &WindowPrefs) -> Vec<Id> {
        if !prefs.peeked_folders.contains_key(&folder) {
            return Vec::new();
        }
        let inside: Vec<Id> = self.tabs_under(folder).iter().map(|t| t.id).collect();
        crate::folder_peek::listed(folder, &prefs.peeked_folders, &inside)
    }

    /// The tabs a closed folder keeps in sight: its peeked ones, and with `loaded` (Settings' "Show
    /// loaded tabs in closed folders") every tab inside it with a page, in sidebar order.
    pub fn tabs_in_sight(&self, folder: Id, prefs: &WindowPrefs, loaded: Option<&dyn Fn(Id) -> bool>) -> Vec<Id> {
        let peeked = self.peeked_tabs(folder, prefs);
        match loaded {
            None => peeked,
            Some(is_loaded) => crate::folder_peek::shown(&peeked, true, is_loaded, || self.tabs_under(folder).iter().map(|t| t.id).collect()),
        }
    }

    /// The tab a click on a row opens: the tab, or a split's focused pane (its first when the
    /// focus names none of its tabs).
    pub fn tab_for_row(&self, id: Id) -> Option<Id> {
        let item = self.item(id)?;
        if item.is_tab() {
            return Some(id);
        }
        if item.is_split() {
            let is_pane = |c: &Id| item.children.contains(c) && self.item(*c).is_some_and(SidebarItem::is_tab);
            let focus = item.split().and_then(|s| s.focus_tab_id).filter(is_pane);
            return focus.or_else(|| item.children.iter().copied().find(is_pane));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Timestamp {
        "2026-12-12T10:00:00Z".parse().unwrap()
    }

    #[test]
    fn spaces_are_made_switched_and_deleted() {
        let mut doc = SidebarDocument::fresh();
        let first = doc.spaces[0].id;
        let work = doc.create_space("  Work  ", "💼", None, now());
        let play = doc.create_space("Play", "", None, now());
        assert_eq!(doc.space(work).unwrap().title, "Work");
        assert_eq!(doc.space(work).unwrap().theme, SpaceTheme::presets()[1].1, "the next preset");
        assert_eq!(doc.space_at_offset(first, 1), Some(work));
        assert_eq!(doc.space_at_offset(first, -1), Some(play));
        // A swipe's neighbours stop at the ends.
        assert_eq!(doc.space_beside(first, 1), Some(work));
        assert_eq!(doc.space_beside(first, -1), None);
        assert_eq!(doc.space_beside(play, 1), None);
        assert_eq!(doc.space_beside(play, -2), Some(first));
        assert_eq!(doc.space_number(3), Some(play));
        assert_eq!(doc.space_number(0), None);

        let today = doc.space(work).unwrap().today_container_id;
        let tab = doc.add_tab(today, "https://work.example/", true).unwrap();
        let mut archive = crate::archive::Archive::new();
        let mut prefs = WindowPrefs::default();
        prefs.windows[0].focused_space_id = Some(work);
        prefs.windows[0].selected_tab_per_space.insert(work, tab);
        assert!(doc.delete_space(work, &mut archive, now()));
        prefs.forget_space(work, doc.space_order.first().copied());
        assert_eq!(archive[0].reason, ArchiveReason::SpaceDeleted);
        assert!(doc.item(today).is_none() && doc.space(work).is_none());
        assert_eq!(prefs.windows[0].focused_space_id, Some(first));
        assert!(prefs.windows[0].selected_tab_per_space.is_empty());

        assert!(doc.delete_space(play, &mut archive, now()));
        assert!(!doc.delete_space(first, &mut archive, now()), "the last space stays");
    }

    #[test]
    fn rename_trims_and_skips_no_change() {
        assert_eq!(renamed_title("  Home ", "Personal"), Some("Home".into()));
        assert_eq!(renamed_title("Personal", "Personal"), None);
        assert_eq!(renamed_title("   ", "Personal"), None);
        assert_eq!(renamed_title(&"x".repeat(80), "a").unwrap().len(), 60);
    }

    /// Cra's FolderPeek in the sidebar: Pinned ▸ outer ▸ inner ▸ tab, both closed.
    #[test]
    fn a_closed_folder_keeps_its_open_tab_in_sight() {
        let mut doc = SidebarDocument::fresh();
        let pinned = doc.spaces[0].pinned_container_id;
        let outer = doc.create_folder("Outer", pinned, None).unwrap();
        let inner = doc.create_folder("Inner", outer, None).unwrap();
        let tab = doc.add_tab(inner, "https://a.example/", true).unwrap();
        let other = doc.add_tab(pinned, "https://b.example/", true).unwrap();
        assert_eq!(doc.folder_chain(tab), vec![outer, inner]);
        assert!(doc.folder_chain(other).is_empty());
        let mut prefs = WindowPrefs::default();
        let rows = |doc: &SidebarDocument, prefs: &WindowPrefs| doc.rows(pinned, prefs).iter().map(|r| (r.id, r.depth)).collect::<Vec<_>>();
        assert_eq!(rows(&doc, &prefs), vec![(other, 0), (outer, 0)]);
        // Picked (from the command bar, say): one level under the outermost closed folder.
        prefs.peek_shown_tab(&doc, tab);
        assert_eq!(rows(&doc, &prefs), vec![(other, 0), (outer, 0), (tab, 1)]);
        // Opened, the folder shows all of it; closed again on the open tab, only that tab.
        let o = doc.item(outer).unwrap().clone();
        prefs.set_folder_expanded(&doc, &o, true, Some(tab));
        assert!(prefs.peeked_folders.is_empty());
        assert_eq!(rows(&doc, &prefs), vec![(other, 0), (outer, 0), (inner, 1)]);
        prefs.set_folder_expanded(&doc, &o, false, Some(tab));
        assert_eq!(rows(&doc, &prefs), vec![(other, 0), (outer, 0), (tab, 1)]);
        // Another tab picked: it stays (Cra #557); closed, it goes.
        prefs.peek_shown_tab(&doc, other);
        assert_eq!(rows(&doc, &prefs).len(), 3);
        prefs.unpeek(tab);
        assert_eq!(rows(&doc, &prefs), vec![(other, 0), (outer, 0)]);
        // Closed with a tab outside it open: nothing in sight.
        prefs.set_folder_expanded(&doc, &o, false, Some(other));
        assert!(prefs.peeked_folders.is_empty());
    }

    /// Cra #105: a close hands over to a row in sight, never to a tab hidden in a closed folder.
    #[test]
    fn a_close_hands_over_to_a_tab_in_sight() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let c = doc.add_tab(today, "https://c.example/", true).unwrap();
        let folder = doc.create_folder("F", today, Some(0)).unwrap();
        let a = doc.add_tab(today, "https://a.example/", true).unwrap();
        let x = doc.add_tab(folder, "https://x.example/", false).unwrap();
        let y = doc.add_tab(folder, "https://y.example/", false).unwrap();
        // Today: a, F[x, y], c; F closed.
        let mut prefs = WindowPrefs::default();
        assert_eq!(doc.close_successor_in_sight(a, &prefs, None), Some(c), "past the closed folder");
        assert_eq!(doc.close_successor_in_sight(c, &prefs, None), Some(a), "the one above first");
        // y in sight under the closed F: its neighbours are the rows around it, not x inside.
        prefs.peek_shown_tab(&doc, y);
        assert_eq!(doc.tabs_in_sight_around(y, &prefs, None), vec![a, y, c]);
        assert_eq!(doc.close_successor_in_sight(y, &prefs, None), Some(a));
        // Opened: x is in sight, right above y.
        let f = doc.item(folder).unwrap().clone();
        prefs.set_folder_expanded(&doc, &f, true, Some(y));
        assert_eq!(doc.close_successor_in_sight(y, &prefs, None), Some(x));
        assert_eq!(doc.close_successor_in_sight(x, &prefs, None), Some(a));
        // A tab hidden in a closed folder isn't among the rows: no answer.
        prefs.set_folder_expanded(&doc, &f, false, None);
        assert_eq!(doc.close_successor_in_sight(x, &prefs, None), None);
    }

    /// Cra's dropIntoFolder: a closed folder keeps an open tab it took in sight; others go inside.
    #[test]
    fn a_closed_folder_keeps_an_open_tab_dropped_on_it_in_sight() {
        let mut doc = SidebarDocument::fresh();
        let space = doc.spaces[0].id;
        let today = doc.spaces[0].today_container_id;
        let folder = doc.create_folder("F", today, Some(0)).unwrap();
        let open = doc.add_tab(today, "https://a.example/", false).unwrap();
        let other = doc.add_tab(today, "https://b.example/", false).unwrap();
        let mut prefs = WindowPrefs::default();
        prefs.windows[0].selected_tab_per_space.insert(space, open);
        for id in [open, other] {
            assert!(doc.move_item(id, folder, Some(0), false));
            prefs.peek_open_tabs(&doc, &[id]);
        }
        let rows: Vec<Id> = doc.rows(today, &prefs).iter().map(|r| r.id).collect();
        assert_eq!(rows, vec![folder, open], "the open tab in sight, the other inside");
        // Into an open folder: nothing to keep in sight.
        let f = doc.item(folder).unwrap().clone();
        prefs.set_folder_expanded(&doc, &f, true, None);
        prefs.peek_open_tabs(&doc, &[open]);
        assert!(prefs.peeked_folders.is_empty());
    }

    /// Cra's FolderMoveTarget.menu and moveTabToFolder: the space's Pinned folders, nested ones
    /// after their parent; no live folder, no tab group, no other space's folder.
    #[test]
    fn move_to_folder_offers_the_spaces_pinned_folders() {
        let mut doc = SidebarDocument::fresh();
        let space = doc.spaces[0].id;
        let pinned = doc.spaces[0].pinned_container_id;
        let today = doc.spaces[0].today_container_id;
        let work = doc.create_folder("Work", pinned, None).unwrap();
        let inner = doc.create_folder("Inner", work, None).unwrap();
        let home = doc.create_folder("Home", pinned, None).unwrap();
        doc.create_folder("Today's", today, None).unwrap();
        let group = SidebarItem::new_tab_group("Group", Some(today));
        let group_id = group.id;
        doc.push_item(group);
        doc.item_mut(today).unwrap().children.push(group_id);
        let targets = doc.folder_move_targets(space);
        assert_eq!(
            targets,
            vec![(work, "Work".to_string(), 0), (inner, "Inner".to_string(), 1), (home, "Home".to_string(), 0)],
            "Pinned's folders only, nested after their parent"
        );
        let tab = doc.add_tab(today, "https://a.example/", false).unwrap();
        assert!(doc.move_tab_to_folder(tab, inner, false));
        assert_eq!(doc.item(tab).unwrap().parent_id, Some(inner));
        assert!(!doc.move_tab_to_folder(tab, group_id, false), "a tab group isn't a folder to move to");
        // New Folder: at the top of Pinned, with the tab in it.
        let fresh = doc.create_folder_with(tab, "New Folder", false).unwrap();
        assert_eq!(doc.item(pinned).unwrap().children[0], fresh);
        assert_eq!(doc.item(tab).unwrap().parent_id, Some(fresh));
    }

    /// Show loaded tabs in closed folders: the loaded tabs inside stay in sight too, and a close
    /// hands over among them.
    #[test]
    fn a_closed_folder_shows_its_loaded_tabs_when_asked() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let folder = doc.create_folder("F", today, Some(0)).unwrap();
        let x = doc.add_tab(folder, "https://x.example/", false).unwrap();
        let y = doc.add_tab(folder, "https://y.example/", false).unwrap();
        let z = doc.add_tab(folder, "https://z.example/", false).unwrap();
        let mut prefs = WindowPrefs::default();
        prefs.peek_shown_tab(&doc, y);
        let loaded = |t: Id| t == x || t == y;
        let ids = |rows: Vec<SidebarRow>| rows.iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids(doc.rows(today, &prefs)), vec![folder, y], "off: only the open tab");
        assert_eq!(ids(doc.rows_showing(today, &prefs, Some(&loaded))), vec![folder, x, y], "on: z has no page");
        assert_eq!(doc.close_successor_in_sight(y, &prefs, Some(&loaded)), Some(x));
        assert_eq!(doc.tabs_in_sight(folder, &prefs, Some(&|t| t == z)), vec![y, z]);
    }

    #[test]
    fn pinning_and_favorites() {
        let mut doc = SidebarDocument::fresh();
        let space = doc.spaces[0].clone();
        let a = doc.add_tab(space.today_container_id, "https://a.example/", true).unwrap();
        let b = doc.add_tab(space.today_container_id, "https://b.example/", true).unwrap();
        assert!(doc.toggle_pinned(a));
        assert_eq!(doc.item(space.pinned_container_id).unwrap().children, vec![a]);
        assert_eq!(doc.item(a).unwrap().tab().unwrap().saved_url, "https://a.example/", "home is the page");
        assert!(doc.toggle_pinned(a));
        assert_eq!(doc.item(space.today_container_id).unwrap().children, vec![a, b], "back at the top of Today");

        doc.tab_mut(b).unwrap().tile_color = Some("#FF0000".into());
        assert!(doc.add_to_favorites(b));
        assert!(doc.add_to_favorites(a));
        assert_eq!(doc.item(space.favorites_container_id).unwrap().children, vec![b, a]);
        assert_eq!(doc.item(a).unwrap().tab().unwrap().tile_color.as_deref(), Some("#FF0000"));
        assert!(doc.is_pinned(a));
    }

    #[test]
    fn folders_open_close_and_unpack_into_today() {
        let mut doc = SidebarDocument::fresh();
        let space = doc.spaces[0].clone();
        let f = doc.create_folder("Reading", space.pinned_container_id, None).unwrap();
        let x = doc.add_tab(f, "https://x.example/", false).unwrap();
        let y = doc.add_tab(f, "https://y.example/", false).unwrap();
        let mut prefs = WindowPrefs::default();
        let rows = doc.rows(space.pinned_container_id, &prefs);
        assert_eq!(rows, vec![SidebarRow { id: f, depth: 0, kind: RowKind::Folder { expanded: false } }]);
        prefs.set_expanded(doc.item(f).unwrap(), true);
        let rows = doc.rows(space.pinned_container_id, &prefs);
        assert_eq!(rows.iter().map(|r| (r.id, r.depth)).collect::<Vec<_>>(), [(f, 0), (x, 1), (y, 1)]);

        assert!(!doc.move_item(f, x, None, false), "never into itself");
        assert!(doc.move_item(f, space.today_container_id, Some(0), false));
        assert_eq!(doc.item(space.today_container_id).unwrap().children, vec![x, y], "unpacked");
        assert!(doc.item(f).is_none());
        assert_eq!(doc.item(x).unwrap().parent_id, Some(space.today_container_id));

        // A folder holding a folder keeps its order, and with no index lands at the end.
        let today = space.today_container_id;
        let outer = doc.create_folder("Outer", space.pinned_container_id, None).unwrap();
        let inner = doc.create_folder("Inner", outer, None).unwrap();
        let t1 = doc.add_tab(inner, "https://t1.example/", false).unwrap();
        let t2 = doc.add_tab(inner, "https://t2.example/", false).unwrap();
        let t3 = doc.add_tab(inner, "https://t3.example/", false).unwrap();
        let t4 = doc.add_tab(outer, "https://t4.example/", false).unwrap();
        assert!(doc.move_item(outer, today, None, false));
        assert_eq!(doc.item(today).unwrap().children, vec![x, y, t1, t2, t3, t4]);
        assert!(doc.item(outer).is_none() && doc.item(inner).is_none());
        // Placed between two tabs.
        let g = doc.create_folder("G", space.pinned_container_id, None).unwrap();
        let u = doc.add_tab(g, "https://u.example/", false).unwrap();
        let v = doc.add_tab(g, "https://v.example/", false).unwrap();
        assert!(doc.move_item(g, today, Some(1), false));
        assert_eq!(doc.item(today).unwrap().children, vec![x, u, v, y, t1, t2, t3, t4]);
    }

    #[test]
    fn moving_within_a_list_counts_the_gap() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let c = doc.add_tab(today, "https://c.example/", true).unwrap();
        let b = doc.add_tab(today, "https://b.example/", true).unwrap();
        let a = doc.add_tab(today, "https://a.example/", true).unwrap();
        assert!(doc.move_item(a, today, Some(2), true));
        assert_eq!(doc.item(today).unwrap().children, vec![b, a, c]);
        // No slot: the end, whatever its place before.
        assert!(doc.move_item(b, today, None, true));
        assert_eq!(doc.item(today).unwrap().children, vec![a, c, b]);
    }

    #[test]
    fn deleting_a_folder_archives_its_tabs() {
        let mut doc = SidebarDocument::fresh();
        let pinned = doc.spaces[0].pinned_container_id;
        let f = doc.create_folder("F", pinned, None).unwrap();
        let inner = doc.create_folder("G", f, None).unwrap();
        doc.add_tab(inner, "https://deep.example/", false).unwrap();
        let mut archive = crate::archive::Archive::new();
        assert!(doc.delete_folder(f, &mut archive, now()));
        assert_eq!(archive.len(), 1);
        assert!(doc.item(inner).is_none() && doc.item(pinned).unwrap().children.is_empty());
    }

    #[test]
    fn a_live_folder_stays_whole_and_fills_itself() {
        use crate::live_folder::LiveFolderData;
        let mut doc = SidebarDocument::fresh();
        let s = doc.spaces[0].clone();
        let f = doc.create_folder("My PRs", s.pinned_container_id, None).unwrap();
        doc.item_mut(f).unwrap().live_folder = Some(LiveFolderData::default());
        let pr = doc.add_tab(f, "https://github.com/o/r/pull/2", false).unwrap();
        doc.tab_mut(pr).unwrap().live_item_url = Some("https://github.com/o/r/pull/2".into());
        let plain = doc.add_tab(s.today_container_id, "https://a.example/", false).unwrap();

        // Never unpacked into Today, cards or not.
        assert!(!doc.move_item(f, s.today_container_id, Some(0), false));
        assert!(!doc.move_item(f, s.today_container_id, Some(0), true));
        assert!(doc.item(f).is_some_and(|i| i.live_folder.is_some() && i.children == [pr]));
        // Nothing dropped into it.
        assert!(!doc.move_item(plain, f, Some(0), false));
        // Taken out: hidden there, a plain tab.
        assert!(doc.move_item(pr, s.pinned_container_id, None, false));
        assert_eq!(doc.item(f).unwrap().live_folder.as_ref().unwrap().hidden_items, ["https://github.com/o/r/pull/2"]);
        assert!(doc.item(pr).and_then(|i| i.tab()).unwrap().live_item_url.is_none());
        // Moved within the pinned list, it may still go where pinned items go.
        assert!(doc.move_item(f, s.pinned_container_id, Some(0), false));
    }
}