//! Split View, after Cra: the panes' layout side by side or stacked (`SplitPaneLayout`), the pane
//! limit (`SplitPaneLimit`), the rest a tab must take on another before a drop splits them
//! (`SidebarSplitHold`), and the sidebar's split edits (`SidebarStore`: createSplit,
//! combineIntoSplit, addToSplit, separateFromSplit, collapseSplitIfNeeded and friends).

use std::collections::BTreeMap;

use crate::sidebar::{ContainerKind, SidebarDocument, SidebarItem, SplitData, SplitOrientation, TabData};
use crate::{Id, Timestamp};

/// Arc's four panes, or eight with Settings ▸ "More panes in Split View".
pub fn pane_limit(more_panes: bool) -> usize {
    if more_panes { 8 } else { 4 }
}

/// A rectangle with y growing downwards from the area's top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Where each pane of a split goes in an area, and the gaps between them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub frames: BTreeMap<Id, Rect>,
    /// The gap after each pane but the last, where its divider is.
    pub gaps: Vec<Rect>,
    /// Each pane's share of the room the gaps leave, as shown.
    pub factors: BTreeMap<Id, f64>,
}

/// Cra's `SplitPaneLayout`: panes in a row (horizontal) or a column (vertical), 10 pt apart, each
/// at least 220 pt long while there is room.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneLayout {
    pub panes: Vec<(Id, f64)>,
    pub orientation: SplitOrientation,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

impl PaneLayout {
    pub const GAP: f64 = 10.0;
    pub const MINIMUM: f64 = 220.0;
    pub const SNAP: f64 = 12.0;

    pub fn new(panes: Vec<(Id, f64)>, orientation: SplitOrientation, width: f64, height: f64) -> PaneLayout {
        PaneLayout { panes, orientation, width, height, scale: 2.0 }
    }

    fn horizontal(&self) -> bool {
        self.orientation == SplitOrientation::Horizontal
    }

    fn length(&self) -> f64 {
        if self.horizontal() { self.width } else { self.height }
    }

    fn room(&self) -> f64 {
        self.length() - Self::GAP * (self.panes.len().saturating_sub(1)) as f64
    }

    /// "Expand Current Split": the others at the minimum, `id` the rest.
    pub fn expanding(id: Id, ids: &[Id]) -> BTreeMap<Id, f64> {
        if !ids.contains(&id) {
            return BTreeMap::new();
        }
        ids.iter().map(|i| (*i, if *i == id { 1.0 } else { 0.0 })).collect()
    }

    /// Stored shares for `ids`, summing to 1: panes with none share what the others leave.
    pub fn normalized_factors(ids: &[Id], stored: &BTreeMap<Id, f64>) -> BTreeMap<Id, f64> {
        let mut out = BTreeMap::new();
        if ids.is_empty() {
            return out;
        }
        // A share read from a file that is negative, infinite or not a number counts as none.
        let share = |i: &Id| stored.get(i).copied().filter(|f| f.is_finite() && *f >= 0.0).map(|f| f.min(1.0));
        let known: Vec<(Id, f64)> = ids.iter().filter_map(|i| share(i).map(|f| (*i, f))).collect();
        let known_sum: f64 = known.iter().map(|(_, f)| f).sum();
        if known.len() == ids.len() && known_sum > 0.0 {
            for (i, f) in known {
                out.insert(i, f / known_sum);
            }
            return out;
        }
        let unknown = ids.len() - known.len();
        let remaining = (1.0 - known_sum.min(1.0)).max(0.0);
        for i in ids {
            let f = match share(i) {
                Some(f) => f,
                None => remaining / unknown as f64,
            };
            out.insert(*i, f);
        }
        let sum: f64 = out.values().sum();
        if sum > 0.0 {
            for v in out.values_mut() {
                *v /= sum;
            }
        } else {
            // Nothing to go by: equal shares.
            for v in out.values_mut() {
                *v = 1.0 / ids.len() as f64;
            }
        }
        out
    }

    fn minimum_lengths(&self, room: f64) -> Vec<f64> {
        let n = self.panes.len();
        if n == 0 {
            return Vec::new();
        }
        if Self::MINIMUM > room / n as f64 {
            return vec![(room / n as f64).max(0.0); n];
        }
        if self.horizontal() {
            return vec![Self::MINIMUM; n];
        }
        // Stacked, a pane above a divider counts the divider in its minimum.
        (0..n).map(|i| if i == n - 1 { Self::MINIMUM } else { (Self::MINIMUM - Self::GAP).max(0.0) }).collect()
    }

    fn lengths(&self) -> Vec<f64> {
        let n = self.panes.len();
        let room = self.room();
        let sum: f64 = self.panes.iter().map(|p| p.1.max(0.0)).sum();
        let factors: Vec<f64> =
            if sum <= 0.0 { vec![1.0 / n as f64; n] } else { self.panes.iter().map(|p| p.1.max(0.0) / sum).collect() };
        let mut lengths: Vec<f64> = factors.iter().map(|f| f * room).collect();
        let mins = self.minimum_lengths(room);
        for _ in 0..n {
            let mut deficit = 0.0;
            let mut flexible = Vec::new();
            for i in 0..n {
                if lengths[i] < mins[i] {
                    deficit += mins[i] - lengths[i];
                    lengths[i] = mins[i];
                } else {
                    flexible.push(i);
                }
            }
            if deficit <= 0.0 || flexible.is_empty() {
                break;
            }
            let flex_sum: f64 = flexible.iter().map(|i| lengths[*i] - mins[*i]).sum();
            for i in &flexible {
                let share = if flex_sum > 0.0 { (lengths[*i] - mins[*i]) / flex_sum } else { 1.0 / flexible.len() as f64 };
                lengths[*i] -= deficit * share;
            }
        }
        lengths
    }

    pub fn compute(&self) -> Layout {
        let mut out = Layout::default();
        let n = self.panes.len();
        if n == 0 {
            return out;
        }
        let room = self.room();
        let scale = self.scale.max(1.0);
        let snap = |v: f64| (v * scale).round() / scale;
        let lengths = self.lengths();
        let (h, cross) = (self.horizontal(), if self.horizontal() { self.height } else { self.width });
        let along = |start: f64, len: f64| if h { Rect { x: start, y: 0.0, width: len, height: cross } } else { Rect { x: 0.0, y: start, width: cross, height: len } };
        let mut cursor = 0.0;
        for (i, (id, _)) in self.panes.iter().enumerate() {
            let start = snap(cursor);
            let end = if i == n - 1 { self.length() } else { snap(cursor + lengths[i]) };
            out.frames.insert(*id, along(start, (end - start).max(0.0)));
            out.factors.insert(*id, if room > 0.0 { lengths[i] / room } else { 0.0 });
            if i < n - 1 {
                let gap_end = snap(cursor + lengths[i] + Self::GAP);
                out.gaps.push(along(end, gap_end - end));
            }
            cursor += lengths[i] + Self::GAP;
        }
        out
    }

    /// The shares after the divider after pane `index` moves `delta` points; it stops at the
    /// minimum and snaps to an even split within 12 pt. Returns the shares and whether it snapped.
    pub fn dragging(&self, index: usize, delta: f64) -> (BTreeMap<Id, f64>, bool) {
        let n = self.panes.len();
        let room = self.room();
        let unchanged = || self.panes.iter().copied().collect::<BTreeMap<Id, f64>>();
        if index + 1 >= n || room <= 0.0 {
            return (unchanged(), false);
        }
        // From the lengths on screen, so an expanded split's divider moves from where it shows.
        let shown = self.compute().factors;
        let mut lengths: Vec<f64> = self.panes.iter().map(|(id, f)| shown.get(id).copied().unwrap_or(*f) * room).collect();
        let mins = self.minimum_lengths(room);
        let mut d = if delta.is_finite() { delta } else { 0.0 };
        if lengths[index] + d < mins[index] {
            d = mins[index] - lengths[index];
        }
        if lengths[index + 1] - d < mins[index + 1] {
            d = lengths[index + 1] - mins[index + 1];
        }
        lengths[index] += d;
        lengths[index + 1] -= d;
        let mut snapped = false;
        // A snap never takes a pane under its minimum.
        if n == 2 {
            let mid = room / 2.0;
            if (lengths[0] - mid).abs() < Self::SNAP && mid >= mins[0] && mid >= mins[1] {
                lengths = vec![mid, mid];
                snapped = true;
            }
        } else {
            let pair = lengths[index] + lengths[index + 1];
            if (lengths[index] - pair / 2.0).abs() < Self::SNAP && pair / 2.0 >= mins[index] && pair / 2.0 >= mins[index + 1] {
                lengths[index] = pair / 2.0;
                lengths[index + 1] = pair / 2.0;
                snapped = true;
            }
        }
        (self.panes.iter().enumerate().map(|(i, (id, _))| (*id, lengths[i] / room)).collect(), snapped)
    }
}

/// A tab dragged over another tab's middle splits with it only after resting there this long
/// (Cra's `SidebarSplitHold`, #942): passing over reorders.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SplitHold {
    row: Option<Id>,
    since: f64,
}

impl SplitHold {
    pub const DELAY: f64 = 0.2;

    /// Whether the pointer has rested on `row` long enough at `now` (seconds).
    pub fn over(&mut self, row: Option<Id>, now: f64) -> bool {
        let Some(row) = row else {
            self.row = None;
            return false;
        };
        if self.row != Some(row) {
            self.row = Some(row);
            self.since = now;
        }
        now - self.since >= Self::DELAY - 1e-6
    }
}

impl SidebarDocument {
    /// The split `tab` is a pane of.
    pub fn split_containing(&self, tab: Id) -> Option<&SidebarItem> {
        let parent = self.item(tab)?.parent_id?;
        self.item(parent).filter(|p| p.is_split())
    }

    /// The tabs shown with `tab`: its split's panes in order, or just it.
    pub fn pane_tabs(&self, tab: Id) -> Vec<Id> {
        match self.split_containing(tab) {
            Some(split) => split.children.iter().copied().filter(|c| self.item(*c).is_some_and(SidebarItem::is_tab)).collect(),
            None => vec![tab],
        }
    }

    fn split_data_mut(&mut self, split: Id) -> Option<&mut SplitData> {
        match &mut self.item_mut(split)?.data {
            crate::sidebar::ItemData::Split(s) => Some(s),
            _ => None,
        }
    }

    /// A Today copy of a pinned tab's page, to be a pane in its place (Arc keeps the pinned tab).
    fn pane_copy(&mut self, of: Id, parent: Id) -> Option<Id> {
        let data = self.item(of)?.tab()?.clone();
        let mut copy = TabData::new(&data.url, &data.saved_title);
        copy.favicon_key = data.favicon_key.clone();
        copy.active_tab_before_creation_id = Some(of);
        let mut item = SidebarItem::new_tab(&data.url, &data.saved_title, Some(parent));
        item.data = crate::sidebar::ItemData::Tab(copy);
        let id = item.id;
        self.push_item(item);
        Some(id)
    }

    /// Makes a split of `tabs` (Cra's `createSplit`). It takes `anchor`'s place (else the first
    /// tab's); a pinned tab or favorite stays where it is and the split, at the top of Today,
    /// gets a copy of its page, unless `in_place`. A tab already in a split adds the others to it.
    /// Returns the split.
    pub fn create_split(&mut self, tabs: &[Id], anchor: Option<Id>, in_place: bool, limit: usize, now: Timestamp) -> Option<Id> {
        // Each tab once: a tab named twice would leave a one-pane split.
        let mut seen = std::collections::HashSet::new();
        let tabs: Vec<Id> = tabs.iter().copied().filter(|t| seen.insert(*t) && self.item(*t).is_some_and(SidebarItem::is_tab)).collect();
        let first = anchor.filter(|a| tabs.contains(a)).or_else(|| tabs.first().copied())?;
        if let Some(existing) = self.split_containing(first).map(|s| s.id) {
            for t in tabs.iter().filter(|t| **t != first) {
                self.add_to_split(existing, *t, None, limit);
            }
            return Some(existing);
        }
        // Room for two panes, or it would stay a split of one (add_pane makes one with a single
        // tab, and puts the second in at once).
        if limit < 2 {
            return None;
        }
        let space = self.space_of_item(first).and_then(|s| self.space(s)).cloned()?;
        let mut parent = self.item(first)?.parent_id.unwrap_or(space.today_container_id);
        let mut at = self.item(parent).and_then(|p| p.children.iter().position(|c| *c == first)).unwrap_or(0);
        if self.is_pinned(first) && !in_place {
            parent = space.today_container_id;
            at = 0;
        }
        let mut split = SidebarItem::new_split(Some(parent));
        if let crate::sidebar::ItemData::Split(s) = &mut split.data {
            s.time_last_active_at = Some(now);
        }
        let split_id = split.id;
        self.push_item(split);
        let p = self.item_mut(parent)?;
        let at = at.min(p.children.len());
        p.children.insert(at, split_id);
        let mut anchor_pane = None;
        let mut left = Vec::new();
        for t in tabs.iter().take(limit) {
            let pane = if self.is_pinned(*t) && !in_place {
                self.pane_copy(*t, split_id)?
            } else {
                // A tab taken out of another split may leave that one with a single pane.
                left.extend(self.item(*t).and_then(|i| i.parent_id).filter(|p| *p != split_id && self.item(*p).is_some_and(SidebarItem::is_split)));
                self.detach_from_parent(*t);
                self.item_mut(*t)?.parent_id = Some(split_id);
                *t
            };
            self.item_mut(split_id)?.children.push(pane);
            if *t == first {
                anchor_pane = Some(pane);
            }
        }
        let first_pane = self.item(split_id)?.children.first().copied();
        if let Some(s) = self.split_data_mut(split_id) {
            s.focus_tab_id = anchor_pane.or(first_pane);
        }
        for old in left {
            self.collapse_split_if_needed(old);
        }
        Some(split_id)
    }

    fn detach_from_parent(&mut self, id: Id) {
        if let Some(p) = self.item(id).and_then(|i| i.parent_id) {
            if let Some(parent) = self.item_mut(p) {
                parent.children.retain(|c| *c != id);
            }
        }
    }

    /// A tab dropped on another tab's middle: the two make a split in the target's place, the
    /// dropped tab on the side it came in from, and its pane has the focus (Cra's
    /// `combineIntoSplit`). Returns the split.
    pub fn combine_into_split(&mut self, dragged: Id, onto: Id, leading: bool, limit: usize, now: Timestamp) -> Option<Id> {
        let panes = if leading { vec![dragged, onto] } else { vec![onto, dragged] };
        let target = self.item(onto)?.clone();
        let favorite = matches!(self.root_container(onto), Some(ContainerKind::Favorites { .. }));
        let in_split = target.parent_id.and_then(|p| self.item(p)).is_some_and(SidebarItem::is_split);
        // A tab on itself, or something that isn't a tab, makes no split.
        if dragged == onto || !self.item(dragged).is_some_and(SidebarItem::is_tab) || !target.is_tab() {
            return None;
        }
        if in_split {
            // Onto a pane: the dropped tab joins that split on the side it came in from, focused.
            let split = target.parent_id?;
            let at = self.item(split)?.children.iter().position(|c| *c == onto)? + usize::from(!leading);
            if !self.add_to_split(split, dragged, Some(at), limit) {
                return None;
            }
            let pane = self.item(split)?.children.iter().copied().find(|c| *c == dragged || self.item(*c).and_then(|i| i.tab()).and_then(|t| t.active_tab_before_creation_id) == Some(dragged));
            if let Some(s) = self.split_data_mut(split) {
                s.focus_tab_id = pane;
            }
            return Some(split);
        }
        if favorite {
            return self.create_split(&panes, Some(onto), false, limit, now);
        }
        let parent = target.parent_id?;
        if self.item(dragged)?.parent_id != Some(parent) {
            let index = self.item(parent)?.children.iter().position(|c| *c == onto);
            self.move_item(dragged, parent, index, true);
            if self.item(dragged)?.parent_id != Some(parent) {
                return None;
            }
        }
        let split = self.create_split(&panes, Some(onto), true, limit, now)?;
        if let Some(s) = self.split_data_mut(split) {
            s.focus_tab_id = Some(dragged);
        }
        Some(split)
    }

    /// Adds `tab` to `split` at `index` (the end when None), while it has room: a pinned tab
    /// stays and a copy of its page joins. A tab already in the split moves within it.
    pub fn add_to_split(&mut self, split: Id, tab: Id, index: Option<usize>, limit: usize) -> bool {
        let Some(s) = self.item(split).filter(|s| s.is_split()).cloned() else { return false };
        if !self.item(tab).is_some_and(SidebarItem::is_tab) {
            return false;
        }
        if s.children.contains(&tab) {
            if let Some(i) = index {
                self.move_within_split(split, tab, i);
            }
            return true;
        }
        if s.children.len() >= limit {
            return false;
        }
        let from = self.item(tab).and_then(|t| t.parent_id);
        let pane = if self.is_pinned(tab) {
            match self.pane_copy(tab, split) {
                Some(p) => p,
                None => return false,
            }
        } else {
            self.detach_from_parent(tab);
            if let Some(t) = self.item_mut(tab) {
                t.parent_id = Some(split);
            }
            tab
        };
        if let Some(sp) = self.item_mut(split) {
            let at = index.unwrap_or(sp.children.len()).min(sp.children.len());
            sp.children.insert(at, pane);
        }
        if pane == tab {
            if let Some(from) = from.filter(|f| *f != split) {
                self.collapse_split_if_needed(from);
            }
        }
        true
    }

    /// A new pane with `url` right after `next_to`'s (Cra's `addEmptyPane`), making a split of
    /// `next_to` first when it is in none. None when the split is full. Returns the new tab.
    pub fn add_pane(&mut self, next_to: Id, url: &str, limit: usize, now: Timestamp) -> Option<Id> {
        if !self.item(next_to).is_some_and(SidebarItem::is_tab) {
            return None;
        }
        let split = match self.split_containing(next_to).map(|s| s.id) {
            Some(s) => s,
            // No room for a second pane: no split (a pinned tab's would leave its copy behind).
            None if limit < 2 => return None,
            None => self.create_split(&[next_to], None, false, limit, now)?,
        };
        let children = self.item(split)?.children.clone();
        if children.len() >= limit {
            self.collapse_split_if_needed(split);
            return None;
        }
        // A pinned tab's split holds a copy of its page.
        let anchor = children.iter().position(|c| *c == next_to || self.item(*c).and_then(|i| i.tab()).and_then(|t| t.active_tab_before_creation_id) == Some(next_to))?;
        let mut item = SidebarItem::new_tab(url, "", Some(split));
        if let Some(t) = item.tab_mut() {
            t.active_tab_before_creation_id = Some(next_to);
        }
        let id = item.id;
        self.push_item(item);
        let sp = self.item_mut(split)?;
        sp.children.insert((anchor + 1).min(sp.children.len()), id);
        Some(id)
    }

    pub fn move_within_split(&mut self, split: Id, tab: Id, index: usize) {
        let Some(s) = self.item_mut(split) else { return };
        let Some(old) = s.children.iter().position(|c| *c == tab) else { return };
        s.children.remove(old);
        let at = if old < index { index - 1 } else { index };
        let at = at.min(s.children.len());
        s.children.insert(at, tab);
    }

    /// Takes `tab` out of its split, right after the split; a split left with one pane goes.
    pub fn separate_from_split(&mut self, tab: Id) -> bool {
        let Some(split) = self.split_containing(tab).cloned() else { return false };
        let Some(grand) = split.parent_id else { return false };
        let Some(at) = self.item(grand).and_then(|g| g.children.iter().position(|c| *c == split.id)) else { return false };
        self.detach_from_parent(tab);
        if let Some(t) = self.item_mut(tab) {
            t.parent_id = Some(grand);
        }
        if let Some(g) = self.item_mut(grand) {
            let at = (at + 1).min(g.children.len());
            g.children.insert(at, tab);
        }
        self.collapse_split_if_needed(split.id);
        true
    }

    /// Every pane out of `split`, in their order.
    pub fn separate_all(&mut self, split: Id) {
        let Some(children) = self.item(split).filter(|s| s.is_split()).map(|s| s.children.clone()) else { return };
        for id in children.into_iter().rev() {
            self.separate_from_split(id);
        }
    }

    pub fn flip_split_orientation(&mut self, split: Id) {
        if let Some(s) = self.split_data_mut(split) {
            s.orientation = match s.orientation {
                SplitOrientation::Horizontal => SplitOrientation::Vertical,
                SplitOrientation::Vertical => SplitOrientation::Horizontal,
            };
        }
    }

    pub fn set_split_width_factors(&mut self, split: Id, factors: BTreeMap<Id, f64>) {
        if let Some(s) = self.split_data_mut(split) {
            s.width_factors = factors;
        }
    }

    /// The pane with the keyboard, as the split shows it again.
    pub fn set_split_focus(&mut self, tab: Id) {
        let Some(split) = self.split_containing(tab).map(|s| s.id) else { return };
        if let Some(s) = self.split_data_mut(split) {
            s.focus_tab_id = Some(tab);
        }
    }

    /// A split down to one pane (or none) gives way to it (Cra's `collapseSplitIfNeeded`).
    /// A split that keeps two panes or more forgets the shares and focus of a pane that left.
    pub fn collapse_split_if_needed(&mut self, split: Id) {
        let Some(s) = self.item(split).filter(|s| s.is_split()).cloned() else { return };
        if s.children.len() > 1 {
            let children = s.children.clone();
            if let Some(data) = self.split_data_mut(split) {
                data.width_factors.retain(|id, _| children.contains(id));
                if data.focus_tab_id.is_some_and(|f| !children.contains(&f)) {
                    data.focus_tab_id = children.first().copied();
                }
            }
            return;
        }
        if let Some(grand) = s.parent_id {
            for c in &s.children {
                if let Some(child) = self.item_mut(*c) {
                    child.parent_id = Some(grand);
                }
            }
            if let Some(g) = self.item_mut(grand) {
                let at = g.children.iter().position(|c| *c == split).unwrap_or(g.children.len());
                g.children.retain(|c| *c != split);
                for c in s.children.iter().rev() {
                    let at = at.min(g.children.len());
                    g.children.insert(at, *c);
                }
            }
        }
        self.take_item(split);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lengths(ids: &[Id], factors: &BTreeMap<Id, f64>, length: f64, orientation: SplitOrientation) -> Vec<f64> {
        let (w, h) = if orientation == SplitOrientation::Horizontal { (length, 1032.0) } else { (1708.0, length) };
        let layout = PaneLayout::new(ids.iter().map(|i| (*i, factors.get(i).copied().unwrap_or(0.0))).collect(), orientation, w, h);
        let frames = layout.compute().frames;
        ids.iter().map(|i| if orientation == SplitOrientation::Horizontal { frames[i].width } else { frames[i].height }).collect()
    }

    /// Cra's SplitPaneLayoutTests, measured on Arc 1.172.2.
    #[test]
    fn panes_share_the_area_as_arc() {
        use SplitOrientation::{Horizontal, Vertical};
        let (a, b, c) = (Id::new(), Id::new(), Id::new());
        let half: BTreeMap<Id, f64> = [(a, 0.5), (b, 0.5)].into();
        assert_eq!(lengths(&[a, b], &half, 1708.0, Horizontal), vec![849.0, 849.0]);
        assert_eq!(lengths(&[a, b], &PaneLayout::expanding(b, &[a, b]), 1708.0, Horizontal), vec![220.0, 1478.0]);
        assert_eq!(lengths(&[a, b, c], &PaneLayout::expanding(b, &[a, b, c]), 1708.0, Horizontal), vec![220.0, 1248.0, 220.0]);
        assert_eq!(lengths(&[a, b], &PaneLayout::expanding(a, &[a, b]), 1180.0, Horizontal), vec![950.0, 220.0]);
        assert_eq!(lengths(&[a, b, c], &PaneLayout::expanding(b, &[a, b, c]), 1064.0, Vertical), vec![210.0, 614.0, 220.0]);
        assert_eq!(lengths(&[a, b], &PaneLayout::expanding(b, &[a, b]), 1064.0, Vertical), vec![210.0, 844.0]);
        let stored: BTreeMap<Id, f64> = [(a, 0.0), (b, 1.0), (c, 0.0)].into();
        assert_eq!(PaneLayout::normalized_factors(&[a, b, c], &stored), stored);
        // Shares a file can't mean: all zero, negative, or not numbers.
        let third = 1.0 / 3.0;
        for bad in [[0.0, 0.0, 0.0], [-1.0, f64::NAN, f64::INFINITY], [-0.5, -0.5, -0.5]] {
            let stored: BTreeMap<Id, f64> = [(a, bad[0]), (b, bad[1]), (c, bad[2])].into();
            let f = PaneLayout::normalized_factors(&[a, b, c], &stored);
            assert!(f.values().all(|v| (v - third).abs() < 1e-9), "{bad:?}: {f:?}");
        }
        let d = Id::new();
        let four = lengths(&[a, b, c, d], &PaneLayout::expanding(a, &[a, b, c, d]), 700.0, Horizontal);
        assert!(four.iter().all(|l| (l - 167.5).abs() <= 0.5), "{four:?}");
    }

    #[test]
    fn a_divider_moves_from_where_the_panes_show_and_snaps_to_even() {
        let (a, b) = (Id::new(), Id::new());
        let layout = PaneLayout::new(vec![(a, 0.0), (b, 1.0)], SplitOrientation::Horizontal, 1708.0, 1032.0);
        let (right, _) = layout.dragging(0, 30.0);
        assert_eq!(lengths(&[a, b], &right, 1708.0, SplitOrientation::Horizontal), vec![250.0, 1448.0]);
        let (left, _) = layout.dragging(0, -100.0);
        assert_eq!(lengths(&[a, b], &left, 1708.0, SplitOrientation::Horizontal), vec![220.0, 1478.0]);
        let even = PaneLayout::new(vec![(a, 0.5), (b, 0.5)], SplitOrientation::Horizontal, 1708.0, 1032.0);
        let (f, snapped) = even.dragging(0, 8.0);
        assert!(snapped);
        assert_eq!(f[&a], 0.5);
        let (_, snapped) = even.dragging(0, 20.0);
        assert!(!snapped);
    }

    /// Cra's SidebarSplitHoldTests.
    #[test]
    fn a_split_waits_for_a_rest() {
        let (a, b) = (Id::new(), Id::new());
        let mut hold = SplitHold::default();
        assert!(!hold.over(Some(a), 1.0));
        assert!(!hold.over(Some(a), 1.1));
        assert!(hold.over(Some(a), 1.2));
        assert!(!hold.over(Some(b), 1.25), "another row waits again");
        assert!(!hold.over(None, 1.5));
        assert!(!hold.over(Some(b), 1.6));
    }

    fn doc_with_tabs() -> (SidebarDocument, Id, Id, Vec<Id>) {
        let mut doc = SidebarDocument::fresh();
        let s = doc.spaces[0].clone();
        let tabs: Vec<Id> = ["a", "b", "c"].iter().map(|n| doc.add_tab(s.today_container_id, &format!("https://{n}.example/"), false).unwrap()).collect();
        (doc, s.pinned_container_id, s.today_container_id, tabs)
    }

    fn now() -> Timestamp {
        "2026-12-12T10:00:00Z".parse().unwrap()
    }

    #[test]
    fn drops_that_make_no_split_and_drops_onto_a_pane() {
        let (mut doc, pinned, today, t) = doc_with_tabs();
        // On itself: nothing.
        assert_eq!(doc.combine_into_split(t[0], t[0], true, 4, now()), None);
        assert_eq!(doc.item(today).unwrap().children, t);
        let split = doc.combine_into_split(t[1], t[0], false, 4, now()).unwrap();
        assert_eq!(doc.item(split).unwrap().children, vec![t[0], t[1]]);
        // Onto a pane's leading side: in before it, focused.
        assert_eq!(doc.combine_into_split(t[2], t[1], true, 4, now()), Some(split));
        assert_eq!(doc.item(split).unwrap().children, vec![t[0], t[2], t[1]]);
        assert_eq!(doc.item(split).unwrap().split().unwrap().focus_tab_id, Some(t[2]));
        // A split's row opens its focused pane.
        assert_eq!(doc.tab_for_row(split), Some(t[2]));
        // Taking two of its panes into a new split leaves the old one a single tab, not a split.
        let other = doc.create_split(&[t[0], t[2]], Some(t[0]), true, 4, now());
        assert_eq!(other, Some(split), "a tab already in a split keeps it");
        // A pinned tab with no room for a second pane makes no split and no copy.
        let p = doc.add_tab(pinned, "https://p.example/", false).unwrap();
        let before = doc.items.len();
        assert_eq!(doc.add_pane(p, "https://q.example/", 1, now()), None);
        assert_eq!(doc.items.len(), before);
    }

    #[test]
    fn a_tab_dropped_on_a_tab_makes_a_split_in_its_place() {
        let (mut doc, _, today, t) = doc_with_tabs();
        let split = doc.combine_into_split(t[2], t[0], true, 4, now()).unwrap();
        assert_eq!(doc.item(today).unwrap().children, vec![split, t[1]]);
        assert_eq!(doc.item(split).unwrap().children, vec![t[2], t[0]], "the dropped tab on its side");
        assert_eq!(doc.item(split).unwrap().split().unwrap().focus_tab_id, Some(t[2]));
        assert_eq!(doc.pane_tabs(t[0]), vec![t[2], t[0]]);
        assert_eq!(doc.pane_tabs(t[1]), vec![t[1]]);
        // A third joins; at the limit no more do.
        assert!(doc.add_to_split(split, t[1], None, 3));
        assert_eq!(doc.item(split).unwrap().children.len(), 3);
        let extra = doc.add_tab(today, "https://d.example/", false).unwrap();
        assert!(!doc.add_to_split(split, extra, None, 3), "a full split takes no more");
        doc.archive_tab(&mut crate::archive::Archive::new(), extra, crate::archive::ArchiveReason::Manual, now());
        assert_eq!(doc.item(today).unwrap().children, vec![split]);
        // Separating leaves the tab after the split; the last pane left ends the split.
        doc.set_split_width_factors(split, [(t[2], 0.5), (t[0], 0.25), (t[1], 0.25)].into());
        assert!(doc.separate_from_split(t[2]));
        assert_eq!(doc.item(today).unwrap().children, vec![split, t[2]]);
        let data = doc.item(split).unwrap().split().unwrap();
        assert!(!data.width_factors.contains_key(&t[2]), "a pane that left has no share");
        assert_eq!(data.focus_tab_id, Some(t[0]), "nor the focus");
        assert!(doc.separate_from_split(t[0]));
        assert!(doc.item(split).is_none(), "one pane is no split");
        assert_eq!(doc.item(today).unwrap().children, vec![t[1], t[0], t[2]]);
        assert_eq!(doc.item(t[1]).unwrap().parent_id, Some(today));
    }

    #[test]
    fn a_pinned_tab_stays_and_its_page_joins_the_split() {
        let (mut doc, pinned, today, t) = doc_with_tabs();
        assert!(doc.move_item(t[0], pinned, None, true));
        let split = doc.create_split(&[t[0], t[1]], None, false, 4, now()).unwrap();
        assert_eq!(doc.item(pinned).unwrap().children, vec![t[0]], "the pinned tab stays");
        assert_eq!(doc.item(today).unwrap().children[0], split, "the split at the top of Today");
        let panes = doc.item(split).unwrap().children.clone();
        assert_eq!(panes.len(), 2);
        let copy = doc.item(panes[0]).unwrap().tab().unwrap();
        assert_eq!((copy.url.as_str(), copy.active_tab_before_creation_id), ("https://a.example/", Some(t[0])));
    }

    #[test]
    fn archiving_a_pane_ends_a_split_of_two() {
        let (mut doc, _, today, t) = doc_with_tabs();
        let split = doc.combine_into_split(t[1], t[0], false, 4, now()).unwrap();
        let mut archive = crate::archive::Archive::new();
        assert!(doc.archive_tab(&mut archive, t[1], crate::archive::ArchiveReason::Manual, now()));
        assert!(doc.item(split).is_none());
        assert_eq!(doc.item(today).unwrap().children, vec![t[0], t[2]]);
        // Moving a pane out of a split does too.
        let split = doc.combine_into_split(t[2], t[0], false, 4, now()).unwrap();
        assert!(doc.move_item(t[2], today, Some(0), true));
        assert!(doc.item(split).is_none());
        assert_eq!(doc.item(today).unwrap().children, vec![t[2], t[0]]);
    }

    #[test]
    fn a_flip_and_factors_are_kept() {
        let (mut doc, _, _, t) = doc_with_tabs();
        let split = doc.combine_into_split(t[1], t[0], false, 4, now()).unwrap();
        doc.flip_split_orientation(split);
        assert_eq!(doc.item(split).unwrap().split().unwrap().orientation, SplitOrientation::Vertical);
        doc.set_split_width_factors(split, [(t[0], 0.3), (t[1], 0.7)].into());
        doc.set_split_focus(t[0]);
        let s = doc.item(split).unwrap().split().unwrap();
        assert_eq!((s.width_factors[&t[1]], s.focus_tab_id), (0.7, Some(t[0])));
    }

    #[test]
    fn a_new_pane_opens_next_to_the_tab() {
        let (mut doc, _, today, t) = doc_with_tabs();
        let pane = doc.add_pane(t[1], "https://new.example/", 2, now()).unwrap();
        let split = doc.split_containing(t[1]).unwrap().id;
        assert_eq!(doc.item(split).unwrap().children, vec![t[1], pane]);
        assert_eq!(doc.item(today).unwrap().children, vec![t[0], split, t[2]]);
        assert_eq!(doc.add_pane(t[1], "https://more.example/", 2, now()), None, "two is the limit here");
        assert_eq!(doc.add_pane(t[0], "https://x.example/", 1, now()), None);
        assert_eq!(doc.item(today).unwrap().children, vec![t[0], split, t[2]], "no split of one is left behind");
    }
}
