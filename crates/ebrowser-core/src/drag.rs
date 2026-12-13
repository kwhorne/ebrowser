//! Dragging in the sidebar, after Cra: where a dragged row lands (`SpaceListView.resolve`), the
//! sidebar's width range and the drag of its edge (`SidebarWidth`, `SidebarResize`), and paging to
//! the next space while a row is held at the sidebar's edge (`SidebarEdgeDrag`).

use crate::sidebar::SidebarDocument;
use crate::split::SplitHold;
use crate::{Id, Timestamp};

/// Arc's sidebar widths: 164–500 pt.
pub mod width {
    pub const MINIMUM: f64 = 164.0;
    pub const MAXIMUM: f64 = 500.0;

    pub fn clamped(width: f64) -> f64 {
        width.clamp(MINIMUM, MAXIMUM)
    }
}

/// What a drag of the sidebar's edge gives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResizeOutcome {
    Width(f64),
    /// Dragged under `SidebarResize::HIDE_BELOW`: the sidebar hides.
    Hidden,
}

/// One drag of the sidebar's edge, as Arc does it: the width follows the pointer within
/// 164–500, pulls to 228 (four tiles' width) when moved slowly near it, and under 82 the sidebar
/// hides.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarResize {
    pub start_width: f64,
    can_snap: bool,
    snapped: bool,
    last_proposed: f64,
}

impl SidebarResize {
    pub const HIDE_BELOW: f64 = 82.0;
    pub const SNAP_WIDTH: f64 = 8.0 + 4.0 * 47.0 + 3.0 * 8.0 + 8.0;
    pub const SNAP_REACH: f64 = 14.0;
    /// Points per second; faster drags pass the snap by.
    pub const SNAP_MAX_SPEED: f64 = 50.0;
    /// A double click on the edge.
    pub const DOUBLE_CLICK_WIDTH: f64 = Self::SNAP_WIDTH;

    pub fn new(start_width: f64) -> SidebarResize {
        SidebarResize { start_width, can_snap: start_width >= Self::SNAP_WIDTH, snapped: false, last_proposed: start_width }
    }

    /// The width for the pointer `translation` points from where the drag began, moving at `speed`.
    pub fn update(&mut self, translation: f64, speed: f64) -> ResizeOutcome {
        let proposed = (self.start_width + translation).round();
        let last = std::mem::replace(&mut self.last_proposed, proposed);
        if proposed < Self::HIDE_BELOW {
            self.snapped = false;
            return ResizeOutcome::Hidden;
        }
        // Reaching the snap width from the narrow side arms the snap.
        if (last < Self::SNAP_WIDTH) != (proposed < Self::SNAP_WIDTH) || proposed == Self::SNAP_WIDTH {
            self.can_snap = true;
        }
        let near = (proposed - Self::SNAP_WIDTH).abs() < Self::SNAP_REACH;
        if self.snapped && near {
            return ResizeOutcome::Width(Self::SNAP_WIDTH);
        }
        self.snapped = false;
        if self.can_snap && near && speed.abs() < Self::SNAP_MAX_SPEED {
            self.snapped = true;
            return ResizeOutcome::Width(Self::SNAP_WIDTH);
        }
        ResizeOutcome::Width(width::clamped(proposed))
    }

    pub fn is_snapped(&self) -> bool {
        self.snapped
    }
}

/// Which way a row held at the sidebar's edge pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeDirection {
    Next,
    Previous,
}

/// A row held at the sidebar's left or right edge pages to the space on that side, once every
/// `DELAY` it stays there (Arc's TablistEdgeDragController).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SidebarEdgeDrag {
    held: Option<(EdgeDirection, f64)>,
}

/// A rectangle: x, y, width, height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl SidebarEdgeDrag {
    /// How far inside the sidebar, and outside it, its edge reaches.
    pub const INNER: f64 = 6.0;
    pub const OUTER: f64 = 30.0;
    /// Seconds.
    pub const DELAY: f64 = 0.5;

    /// The edge `point` is at, if any. Any y-axis direction works, as long as both agree.
    pub fn direction(point: (f64, f64), sidebar: Frame) -> Option<EdgeDirection> {
        let (x, y) = point;
        let (min_x, max_x) = (sidebar.x, sidebar.x + sidebar.width);
        if sidebar.width <= 0.0 || sidebar.height <= 0.0 || y < sidebar.y || y > sidebar.y + sidebar.height {
            return None;
        }
        if x >= max_x - Self::INNER && x <= max_x + Self::OUTER {
            return Some(EdgeDirection::Next);
        }
        if x <= min_x + Self::INNER && x >= min_x - Self::OUTER {
            return Some(EdgeDirection::Previous);
        }
        None
    }

    /// The space index paged to from `index` of `count`, if there is one.
    pub fn target(index: usize, count: usize, direction: EdgeDirection) -> Option<usize> {
        let to = match direction {
            EdgeDirection::Next => index.checked_add(1)?,
            EdgeDirection::Previous => index.checked_sub(1)?,
        };
        (index < count && to < count).then_some(to)
    }

    /// The pointer's edge at `time` (seconds); the direction to page in when it has been held there
    /// long enough.
    pub fn update(&mut self, direction: Option<EdgeDirection>, time: f64) -> Option<EdgeDirection> {
        let Some(direction) = direction else {
            self.held = None;
            return None;
        };
        match self.held {
            Some((d, since)) if d == direction => {
                if time - since < Self::DELAY {
                    return None;
                }
                self.held = Some((d, time));
                Some(direction)
            }
            _ => {
                self.held = Some((direction, time));
                None
            }
        }
    }
}

/// A row of the sidebar's list as laid out, for finding where a drop goes. `y` grows downwards.
#[derive(Clone, Debug, PartialEq)]
pub struct HitRow {
    pub item: Id,
    pub parent: Id,
    /// Its place among `parent`'s children.
    pub index: usize,
    pub depth: usize,
    pub top: f64,
    pub height: f64,
}

impl HitRow {
    fn bottom(&self) -> f64 {
        self.top + self.height
    }
}

/// The two sections a row can be dropped into besides folders, as laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sections {
    pub pinned: Id,
    pub today: Id,
    /// The top and bottom of the Pinned section: its rows, or where they would be.
    pub pinned_top: f64,
    pub pinned_bottom: f64,
    /// The top of Today (the New Tab row may lead it).
    pub today_top: f64,
    /// Half the space between rows: a pointer that far past a row still counts as on it.
    pub half_spacing: f64,
    /// How many panes a split takes.
    pub pane_limit: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    /// Into `parent` at `index` among its children (before the move).
    Insert { parent: Id, index: usize },
    /// Into a folder, at its top, or into a split as its last pane.
    Into(Id),
    /// A split with the tab `with`, the dragged tab on its leading side or its trailing one.
    Split { with: Id, leading: bool },
}

/// The pointer over the list: its y, whether it is on the leading half of the row (for the side a
/// split takes), and the time in seconds (for the rest before a split).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropPointer {
    pub y: f64,
    pub leading: bool,
    pub now: f64,
}

/// Where a drop at the pointer goes, and the insertion line to draw for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DropPlace {
    /// None while the drop would leave the row where it is.
    pub target: Option<DropTarget>,
    /// The line's y and the depth it is indented to.
    pub line: Option<(f64, usize)>,
}

impl SidebarDocument {
    /// Where `dragged` goes when dropped at the pointer over `rows` (Cra's `resolve`, without its
    /// cards and live folders): the top and bottom quarters of a row insert before and after it;
    /// a folder's middle takes the row in at its top, and the bottom quarter of an open folder
    /// goes in first. A tab's middle, once a tab has rested there (`hold`), makes a split with it
    /// on the side the pointer is; until then its halves reorder. A split's middle takes a tab as
    /// a new pane while it has room. Off the rows, the gap between Pinned and Today splits them.
    pub fn resolve_drop(&self, dragged: Id, at: DropPointer, rows: &[HitRow], sections: &Sections, hold: &mut SplitHold) -> DropPlace {
        let y = at.y;
        let half = sections.half_spacing;
        let inside = |id: Id, ancestor: Id| id == ancestor || self.is_under(id, ancestor);
        let dragged_tab = self.item(dragged).is_some_and(|i| i.is_tab());
        let mut holding = None;
        let mut target = if let Some(r) = rows.iter().find(|r| y >= r.top - half && y < r.bottom() + half) {
            let f = (y - r.top) / r.height.max(1.0);
            let middle = (0.25..0.75).contains(&f);
            let before = DropTarget::Insert { parent: r.parent, index: r.index };
            let after = DropTarget::Insert { parent: r.parent, index: r.index + 1 };
            let item = self.item(r.item);
            if inside(r.item, dragged) {
                None
            } else if middle && dragged_tab && item.is_some_and(|i| i.is_tab()) && sections.pane_limit >= 2 {
                holding = Some(r.item);
                Some(if hold.over(Some(r.item), at.now) {
                    DropTarget::Split { with: r.item, leading: at.leading }
                } else if f < 0.5 {
                    before
                } else {
                    after
                })
            } else if middle && dragged_tab && item.is_some_and(|i| i.is_split()) {
                // A full split takes no more.
                (item.map_or(0, |i| i.children.len()) < sections.pane_limit).then_some(DropTarget::Into(r.item))
            } else if item.is_some_and(|i| i.is_folder()) {
                Some(if f < 0.25 {
                    before
                } else if f >= 0.75 {
                    let open = rows.iter().any(|c| c.parent == r.item);
                    if open { DropTarget::Insert { parent: r.item, index: 0 } } else { after }
                } else {
                    DropTarget::Into(r.item)
                })
            } else {
                Some(if f < 0.5 { before } else { after })
            }
        } else if y < (sections.pinned_bottom + sections.today_top) / 2.0 {
            let index = if y < sections.pinned_top { 0 } else { self.children(sections.pinned).len() };
            Some(DropTarget::Insert { parent: sections.pinned, index })
        } else {
            let first = rows.iter().find(|r| r.parent == sections.today).map_or(sections.today_top, |r| r.top);
            let index = if y < first { 0 } else { self.children(sections.today).len() };
            Some(DropTarget::Insert { parent: sections.today, index })
        };

        if holding.is_none() {
            hold.over(None, at.now);
        }

        // Dropping next to itself, or a folder into itself, changes nothing.
        match target {
            Some(DropTarget::Insert { parent, index }) => {
                let own = self.item(dragged).and_then(|i| i.parent_id) == Some(parent)
                    && self.item(parent).and_then(|p| p.children.iter().position(|c| *c == dragged)).is_some_and(|old| index == old || index == old + 1);
                if inside(parent, dragged) || own {
                    target = None;
                }
            }
            Some(DropTarget::Into(folder)) if inside(folder, dragged) => target = None,
            // A pane onto its own split's row stays where it is.
            Some(DropTarget::Into(split))
                if self.item(split).is_some_and(|i| i.is_split()) && self.item(dragged).and_then(|i| i.parent_id) == Some(split) =>
            {
                target = None
            }
            _ => {}
        }
        // Where the move itself would refuse it (live folders, tab groups), no marker either.
        match target {
            Some(DropTarget::Insert { parent, .. }) if !self.may_move(dragged, parent) => target = None,
            Some(DropTarget::Into(folder)) if !self.item(folder).is_some_and(|i| i.is_split()) && !self.may_move(dragged, folder) => target = None,
            _ => {}
        }
        // A tab group lives in Today only (move_item holds it to that): elsewhere is no place.
        if self.item(dragged).is_some_and(|i| i.is_tab_group()) {
            let in_today = |p: Id| self.item(p).and_then(|p| p.container()).is_some_and(|k| matches!(k, crate::sidebar::ContainerKind::Today { .. }));
            if !matches!(target, Some(DropTarget::Insert { parent, .. }) if in_today(parent)) {
                target = None;
            }
        }
        // Favorites hold tabs and splits only.
        if let Some(DropTarget::Insert { parent, .. }) = target {
            let favorites = self.item(parent).and_then(|p| p.container()).is_some_and(|k| matches!(k, crate::sidebar::ContainerKind::Favorites { .. }));
            if favorites && !self.item(dragged).is_some_and(|i| i.is_tab() || i.is_split()) {
                target = None;
            }
        }

        let mut place = DropPlace { target, line: None };
        let Some(DropTarget::Insert { parent, index }) = target else { return place };
        let kids = self.item(parent).map(|p| p.children.clone()).unwrap_or_default();
        let line_y = if let Some(r) = kids.get(index).and_then(|k| rows.iter().find(|r| r.item == *k)) {
            Some(r.top - half)
        } else if let Some(r) = index.checked_sub(1).and_then(|i| kids.get(i)).and_then(|k| rows.iter().rev().find(|r| inside(r.item, *k))) {
            Some(r.bottom() + half)
        } else {
            rows.iter().find(|r| r.item == parent).map(|r| r.bottom() + half)
        };
        let depth = rows.iter().find(|r| r.item == parent).map_or(0, |r| r.depth + 1);
        place.line = line_y.map(|y| (y, depth));
        place
    }

    /// Moves `dragged` where `target` says: in at the place, or into the folder's top. Returns
    /// whether anything moved.
    pub fn apply_drop(&mut self, dragged: Id, target: DropTarget, folder_cards: bool, pane_limit: usize, now: Timestamp) -> bool {
        match target {
            DropTarget::Insert { parent, index } => self.move_item(dragged, parent, Some(index), folder_cards),
            DropTarget::Into(split) if self.item(split).is_some_and(|i| i.is_split()) => self.add_to_split(split, dragged, None, pane_limit),
            DropTarget::Into(folder) => self.move_item(dragged, folder, Some(0), folder_cards),
            DropTarget::Split { with, leading } => self.combine_into_split(dragged, with, leading, pane_limit, now).is_some(),
        }
    }

    /// Where a row dropped on the tile at `index` of `favorites` goes: before it on the tile's
    /// leading half, after it on the trailing one. None where it would stay, or for a row
    /// Favorites does not hold.
    pub fn tile_drop(&self, dragged: Id, favorites: Id, index: usize, leading: bool) -> Option<DropTarget> {
        if !self.item(dragged).is_some_and(|i| i.is_tab() || i.is_split()) {
            return None;
        }
        let at = if leading { index } else { index + 1 };
        let old = self.item(favorites)?.children.iter().position(|c| *c == dragged);
        if old.is_some_and(|old| at == old || at == old + 1) {
            return None;
        }
        Some(DropTarget::Insert { parent: favorites, index: at })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(start: f64, widths: &[f64], speed: f64) -> Vec<ResizeOutcome> {
        let mut r = SidebarResize::new(start);
        widths.iter().map(|w| r.update(w - start, speed)).collect()
    }

    fn widths(ws: &[f64]) -> Vec<ResizeOutcome> {
        ws.iter().map(|w| ResizeOutcome::Width(*w)).collect()
    }

    /// Cra's SidebarResizeTests, measured on Arc (cra#287).
    #[test]
    fn resize_snaps_clamps_and_hides_as_arc() {
        assert_eq!(
            trace(260.0, &[258.0, 244.0, 242.0, 240.0, 230.0, 228.0, 220.0, 216.0, 214.0, 200.0], 10.0),
            widths(&[258.0, 244.0, 242.0, 228.0, 228.0, 228.0, 228.0, 228.0, 214.0, 200.0]),
        );
        assert_eq!(
            trace(200.0, &[201.0, 214.0, 215.0, 227.0, 228.0, 229.0, 241.0, 242.0, 250.0], 10.0),
            widths(&[201.0, 214.0, 215.0, 227.0, 228.0, 228.0, 228.0, 242.0, 250.0]),
        );
        assert_eq!(trace(260.0, &[240.0, 220.0], 400.0), widths(&[240.0, 220.0]), "a fast drag does not snap");
        use ResizeOutcome::{Hidden, Width};
        assert_eq!(
            trace(200.0, &[170.0, 150.0, 84.0, 82.0, 81.0, 60.0, 61.0, 81.0, 85.0, 149.0], 10.0),
            vec![Width(170.0), Width(164.0), Width(164.0), Width(164.0), Hidden, Hidden, Hidden, Hidden, Width(164.0), Width(164.0)],
        );
        assert_eq!(trace(300.0, &[100.0, 290.0, 520.0], 10.0), widths(&[164.0, 290.0, 500.0]));
        assert_eq!(SidebarResize::DOUBLE_CLICK_WIDTH, 228.0);
        assert_eq!(width::clamped(163.0), 164.0);
        assert_eq!(width::clamped(501.0), 500.0);
        assert_eq!(width::clamped(328.0), 328.0);
    }

    /// Cra's SidebarEdgeDragTests (cra#499).
    #[test]
    fn edge_pages_after_the_wait() {
        use EdgeDirection::{Next, Previous};
        let s = Frame { x: 0.0, y: 80.0, width: 260.0, height: 620.0 };
        let d = |x: f64, y: f64| SidebarEdgeDrag::direction((x, y), s);
        assert_eq!(d(259.0, 300.0), Some(Next));
        assert_eq!(d(280.0, 300.0), Some(Next), "over the page beside the sidebar");
        assert_eq!(d(2.0, 300.0), Some(Previous));
        assert_eq!(d(-20.0, 300.0), Some(Previous), "past the window's edge");
        assert_eq!(d(130.0, 300.0), None);
        assert_eq!(d(250.0, 300.0), None, "a row's trailing end");
        assert_eq!(d(260.0 + SidebarEdgeDrag::OUTER + 1.0, 300.0), None);
        assert_eq!(d(259.0, 40.0), None, "above the tab list");

        let mut e = SidebarEdgeDrag::default();
        let delay = SidebarEdgeDrag::DELAY;
        assert_eq!(e.update(Some(Next), 10.0), None);
        assert_eq!(e.update(Some(Next), 10.0 + delay - 0.01), None);
        assert_eq!(e.update(Some(Next), 10.0 + delay), Some(Next));
        assert_eq!(e.update(Some(Next), 10.0 + delay + 0.1), None, "once per wait");
        assert_eq!(e.update(Some(Next), 10.0 + 2.0 * delay), Some(Next), "held on: the space after that");
        let mut e = SidebarEdgeDrag::default();
        e.update(Some(Next), 0.0);
        assert_eq!(e.update(None, 0.3), None);
        assert_eq!(e.update(Some(Next), 0.6), None, "back at the edge: a new wait");
        assert_eq!(e.update(Some(Next), 0.6 + delay), Some(Next));
        assert_eq!(e.update(Some(Previous), 2.0), None);
        assert_eq!(e.update(Some(Previous), 2.0 + delay), Some(Previous));

        assert_eq!(SidebarEdgeDrag::target(0, 3, Next), Some(1));
        assert_eq!(SidebarEdgeDrag::target(2, 3, Next), None);
        assert_eq!(SidebarEdgeDrag::target(0, 3, Previous), None);
        assert_eq!(SidebarEdgeDrag::target(2, 3, Previous), Some(1));
        assert_eq!(SidebarEdgeDrag::target(0, 1, Next), None);
    }

    fn now() -> Timestamp {
        "2026-12-12T10:00:00Z".parse().unwrap()
    }

    struct Fixture {
        doc: SidebarDocument,
        pinned: Id,
        today: Id,
        folder: Id,
        in_folder: Id,
        a: Id,
        b: Id,
        c: Id,
    }

    /// Pinned: folder [in_folder]; Today: a, b, c. Rows 32 pt, 4 pt apart.
    fn fixture() -> Fixture {
        let mut doc = SidebarDocument::fresh();
        let s = doc.spaces[0].clone();
        let (pinned, today) = (s.pinned_container_id, s.today_container_id);
        let folder = doc.create_folder("Work", pinned, None).unwrap();
        let tab = |doc: &mut SidebarDocument, parent: Id, url: &str| doc.add_tab(parent, url, false).unwrap();
        let in_folder = tab(&mut doc, folder, "https://in.example/");
        let a = tab(&mut doc, today, "https://a.example/");
        let b = tab(&mut doc, today, "https://b.example/");
        let c = tab(&mut doc, today, "https://c.example/");
        Fixture { doc, pinned, today, folder, in_folder, a, b, c }
    }

    fn at(y: f64) -> DropPointer {
        DropPointer { y, leading: true, now: 0.0 }
    }

    fn layout(f: &Fixture, folder_open: bool) -> (Vec<HitRow>, Sections) {
        let row = |item, parent, index, depth, top| HitRow { item, parent, index, depth, top, height: 32.0 };
        let mut rows = vec![row(f.folder, f.pinned, 0, 0, 0.0)];
        let mut y = 36.0;
        if folder_open {
            rows.push(row(f.in_folder, f.folder, 0, 1, y));
            y += 36.0;
        }
        let pinned_bottom = y - 4.0;
        let today_top = y + 50.0;
        for (i, t) in [f.a, f.b, f.c].into_iter().enumerate() {
            rows.push(row(t, f.today, i, 0, today_top + i as f64 * 36.0));
        }
        (rows, Sections { pinned: f.pinned, today: f.today, pinned_top: 0.0, pinned_bottom, today_top, half_spacing: 2.0, pane_limit: 4 })
    }

    #[test]
    fn rows_reorder_by_halves_and_folders_take_rows_in_their_middle() {
        let f = fixture();
        let (rows, sections) = layout(&f, false);
        let a_top = rows.iter().find(|r| r.item == f.a).unwrap().top;
        // a's own row, and the gap right after it: no change.
        assert_eq!(f.doc.resolve_drop(f.a, at(a_top + 10.0), &rows, &sections, &mut SplitHold::default()).target, None);
        assert_eq!(f.doc.resolve_drop(f.a, at(a_top + 30.0), &rows, &sections, &mut SplitHold::default()).target, None);
        // c on b's top half: before b; on b's bottom half: after b, which is where c is.
        let b_top = a_top + 36.0;
        let place = f.doc.resolve_drop(f.c, at(b_top + 5.0), &rows, &sections, &mut SplitHold::default());
        assert_eq!(place.target, Some(DropTarget::Insert { parent: f.today, index: 1 }));
        assert_eq!(place.line, Some((b_top - 2.0, 0)));
        assert_eq!(f.doc.resolve_drop(f.c, at(b_top + 20.0), &rows, &sections, &mut SplitHold::default()).target, None);
        // On the closed folder: its quarters go before and after it, its middle in.
        assert_eq!(f.doc.resolve_drop(f.a, at(4.0), &rows, &sections, &mut SplitHold::default()).target, Some(DropTarget::Insert { parent: f.pinned, index: 0 }));
        assert_eq!(f.doc.resolve_drop(f.a, at(16.0), &rows, &sections, &mut SplitHold::default()).target, Some(DropTarget::Into(f.folder)));
        assert_eq!(f.doc.resolve_drop(f.a, at(30.0), &rows, &sections, &mut SplitHold::default()).target, Some(DropTarget::Insert { parent: f.pinned, index: 1 }));
        // The gap between the sections: above its middle the end of Pinned, below it Today's top.
        assert_eq!(f.doc.resolve_drop(f.b, at(40.0), &rows, &sections, &mut SplitHold::default()).target, Some(DropTarget::Insert { parent: f.pinned, index: 1 }));
        assert_eq!(f.doc.resolve_drop(f.c, at(70.0), &rows, &sections, &mut SplitHold::default()).target, Some(DropTarget::Insert { parent: f.today, index: 0 }));
        // Past the last row: the end of Today, unless that is where it is.
        assert_eq!(f.doc.resolve_drop(f.a, at(900.0), &rows, &sections, &mut SplitHold::default()).target, Some(DropTarget::Insert { parent: f.today, index: 3 }));
        assert_eq!(f.doc.resolve_drop(f.c, at(900.0), &rows, &sections, &mut SplitHold::default()).target, None);
    }

    #[test]
    fn an_open_folder_takes_rows_at_its_bottom_quarter_and_never_itself() {
        let f = fixture();
        let (rows, sections) = layout(&f, true);
        let place = f.doc.resolve_drop(f.a, at(30.0), &rows, &sections, &mut SplitHold::default());
        assert_eq!(place.target, Some(DropTarget::Insert { parent: f.folder, index: 0 }));
        assert_eq!(place.line, Some((34.0, 1)), "the line indented one level, over the folder's first row");
        // The folder over its own row or its child: nowhere.
        assert_eq!(f.doc.resolve_drop(f.folder, at(40.0), &rows, &sections, &mut SplitHold::default()).target, None);
        assert_eq!(f.doc.resolve_drop(f.folder, at(16.0), &rows, &sections, &mut SplitHold::default()).target, None);
    }

    #[test]
    fn drops_apply_through_move_item() {
        let mut f = fixture();
        assert!(f.doc.apply_drop(f.c, DropTarget::Insert { parent: f.today, index: 0 }, false, 4, now()));
        assert_eq!(f.doc.item(f.today).unwrap().children, vec![f.c, f.a, f.b]);
        assert!(f.doc.apply_drop(f.a, DropTarget::Into(f.folder), false, 4, now()));
        assert_eq!(f.doc.item(f.folder).unwrap().children, vec![f.a, f.in_folder]);
        // Into Pinned, a tab's page becomes its home.
        f.doc.tab_mut(f.b).unwrap().url = "https://b.example/later".into();
        assert!(f.doc.apply_drop(f.b, DropTarget::Insert { parent: f.pinned, index: 0 }, false, 4, now()));
        assert_eq!(f.doc.item(f.b).unwrap().tab().unwrap().saved_url, "https://b.example/later");
    }

    #[test]
    fn favorites_take_tabs_by_the_tile_half() {
        let mut f = fixture();
        let favorites = f.doc.spaces[0].favorites_container_id;
        assert!(f.doc.add_to_favorites(f.a));
        assert!(f.doc.add_to_favorites(f.b));
        assert_eq!(f.doc.tile_drop(f.b, favorites, 0, true), Some(DropTarget::Insert { parent: favorites, index: 0 }));
        assert_eq!(f.doc.tile_drop(f.b, favorites, 0, false), None, "after a is where b is");
        assert_eq!(f.doc.tile_drop(f.c, favorites, 1, false), Some(DropTarget::Insert { parent: favorites, index: 2 }));
        assert_eq!(f.doc.tile_drop(f.folder, favorites, 0, true), None, "no folders in Favorites");
    }

    #[test]
    fn a_rest_on_a_tab_splits_and_a_split_takes_a_pane() {
        let mut f = fixture();
        let (rows, sections) = layout(&f, false);
        let a_top = rows.iter().find(|r| r.item == f.a).unwrap().top;
        let mut hold = SplitHold::default();
        let p = |now: f64, leading: bool| DropPointer { y: a_top + 16.0, leading, now };
        // c over a's middle: halves until it has rested there.
        assert_eq!(f.doc.resolve_drop(f.c, p(1.0, true), &rows, &sections, &mut hold).target, Some(DropTarget::Insert { parent: f.today, index: 1 }));
        assert_eq!(f.doc.resolve_drop(f.c, p(1.1, true), &rows, &sections, &mut hold).target, Some(DropTarget::Insert { parent: f.today, index: 1 }));
        let place = f.doc.resolve_drop(f.c, p(1.2, false), &rows, &sections, &mut hold);
        assert_eq!(place.target, Some(DropTarget::Split { with: f.a, leading: false }));
        assert_eq!(place.line, None, "a split shows no line");
        assert!(f.doc.apply_drop(f.c, place.target.unwrap(), false, 4, now()));
        let split = f.doc.split_containing(f.a).unwrap().id;
        assert_eq!(f.doc.item(split).unwrap().children, vec![f.a, f.c]);
        // b over the split row's middle goes in as a pane; with a limit of 2 it does not.
        let rows = vec![HitRow { item: split, parent: f.today, index: 0, depth: 0, top: a_top, height: 32.0 }];
        let place = f.doc.resolve_drop(f.b, p(2.0, true), &rows, &sections, &mut hold);
        assert_eq!(place.target, Some(DropTarget::Into(split)));
        let full = Sections { pane_limit: 2, ..sections };
        assert_eq!(f.doc.resolve_drop(f.b, p(2.0, true), &rows, &full, &mut hold).target, None);
        assert!(f.doc.apply_drop(f.b, DropTarget::Into(split), false, 4, now()));
        assert_eq!(f.doc.item(split).unwrap().children, vec![f.a, f.c, f.b]);
        // A pane over its own split's row: nowhere to go.
        assert_eq!(f.doc.resolve_drop(f.c, p(3.0, true), &rows, &sections, &mut hold).target, None);
    }

    #[test]
    fn a_tab_group_drops_in_today_only() {
        let mut f = fixture();
        let group = tab_group_in_today(&mut f);
        let (rows, sections) = layout(&f, true);
        let in_folder_top = rows.iter().find(|r| r.item == f.in_folder).unwrap().top;
        let mut hold = SplitHold::default();
        // In the open folder, in Pinned: no place for it.
        assert_eq!(f.doc.resolve_drop(group, at(in_folder_top + 2.0), &rows, &sections, &mut hold).target, None);
        assert_eq!(f.doc.resolve_drop(group, at(1.0), &rows, &sections, &mut hold).target, None);
        // Between Today's rows: fine.
        let b_top = rows.iter().find(|r| r.item == f.b).unwrap().top;
        assert_eq!(f.doc.resolve_drop(group, at(b_top + 30.0), &rows, &sections, &mut hold).target, Some(DropTarget::Insert { parent: f.today, index: 2 }));
    }

    #[test]
    fn a_tab_drops_into_its_own_folder_and_live_folders_take_nothing() {
        let mut f = fixture();
        let (rows, sections) = layout(&f, true);
        let mut hold = SplitHold::default();
        // Its own folder's row, middle: into it (to its top), as for any folder.
        assert_eq!(f.doc.resolve_drop(f.in_folder, at(16.0), &rows, &sections, &mut hold).target, Some(DropTarget::Into(f.folder)));

        // The folder fills itself: no marker for a tab from Today, into it or between its rows.
        f.doc.item_mut(f.folder).unwrap().live_folder = Some(crate::live_folder::LiveFolderData::default());
        let in_folder_top = rows.iter().find(|r| r.item == f.in_folder).unwrap().top;
        assert_eq!(f.doc.resolve_drop(f.a, at(16.0), &rows, &sections, &mut hold).target, None);
        assert_eq!(f.doc.resolve_drop(f.a, at(in_folder_top + 2.0), &rows, &sections, &mut hold).target, None);
        // Nor for the live folder among Today's rows, nor for a folder that holds one.
        let b_top = rows.iter().find(|r| r.item == f.b).unwrap().top;
        assert_eq!(f.doc.resolve_drop(f.folder, at(b_top + 30.0), &rows, &sections, &mut hold).target, None);
        let outer = f.doc.create_folder("Outer", f.pinned, None).unwrap();
        // Into a plain folder in Pinned it may go.
        assert!(f.doc.move_item(f.folder, outer, None, false));
        assert!(!f.doc.may_move(outer, f.today), "a folder holding a live folder unpacks into Today");
        assert!(!f.doc.move_item(outer, f.today, Some(0), false));
        assert!(f.doc.item(f.folder).is_some_and(|i| i.live_folder.is_some()));
    }

    /// A tab group at the end of Today.
    fn tab_group_in_today(f: &mut Fixture) -> Id {
        let group = crate::sidebar::SidebarItem::new_tab_group("Group", Some(f.today));
        let id = group.id;
        f.doc.push_item(group);
        f.doc.item_mut(f.today).unwrap().children.push(id);
        id
    }
}
