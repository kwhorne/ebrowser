//! Split View past Arc's one row or column (Cra's own, Settings ▸ Links ▸ Split View): panes in
//! stacks (SplitStacks, SplitStackLayout), four or more as a grid (SplitGridLayout), the split
//! menu's layouts (SplitLayoutPreset), two panes trading places (SplitPaneSwap), a tab let go on
//! the page (SplitDropProposal) and a link ⌥-clicked or middle-clicked into a pane
//! (LinkSplitClick). Rectangles are from the top left, as the page area is flipped.

use crate::codec::Id;
use crate::sidebar::{SidebarDocument, SplitData, SplitGridFactors, SplitOrientation, SplitStacks};
use crate::split::{Layout, PaneLayout, Rect};
use std::collections::BTreeMap;

/// A divider between two lines (`line` None) or between two panes of line `line`. `axis` is the
/// layout it belongs to: horizontal moves left and right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Divider {
    pub axis: SplitOrientation,
    pub index: usize,
    pub line: Option<usize>,
}

/// A layout with its dividers, one per gap.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arranged {
    pub layout: Layout,
    pub dividers: Vec<Divider>,
}

fn cross(o: SplitOrientation) -> SplitOrientation {
    match o {
        SplitOrientation::Horizontal => SplitOrientation::Vertical,
        SplitOrientation::Vertical => SplitOrientation::Horizontal,
    }
}

/// Stand-in ids for lines and grid slots.
fn axis_ids(count: usize, salt: u8) -> Vec<Id> {
    (0..count)
        .map(|i| {
            let mut b = [0u8; 16];
            b[0] = salt;
            b[14] = (i >> 8) as u8;
            b[15] = i as u8;
            Id(uuid::Uuid::from_bytes(b))
        })
        .collect()
}

fn offset(r: &Rect, x: f64, y: f64) -> Rect {
    Rect { x: r.x + x, y: r.y + y, width: r.width, height: r.height }
}

/// Shares that fit `count`, else even ones.
fn shares(stored: &[f64], count: usize) -> Vec<f64> {
    if stored.len() == count && stored.iter().all(|v| v.is_finite() && *v >= 0.0) && stored.iter().sum::<f64>() > 0.0 {
        stored.to_vec()
    } else {
        vec![1.0 / count.max(1) as f64; count]
    }
}

impl SplitStacks {
    /// One line per pane, the lines taking the panes' widths.
    pub fn lines_of(ids: &[Id], width_factors: &BTreeMap<Id, f64>) -> SplitStacks {
        let s = PaneLayout::normalized_factors(ids, width_factors);
        SplitStacks { lines: ids.iter().map(|i| vec![*i]).collect(), line_factors: ids.iter().map(|i| s.get(i).copied().unwrap_or(0.0)).collect(), pane_factors: BTreeMap::new() }
    }

    pub fn is_stacked(&self) -> bool {
        self.lines.iter().any(|l| l.len() > 1)
    }

    /// The panes in reading order.
    pub fn order(&self) -> Vec<Id> {
        self.lines.iter().flatten().copied().collect()
    }

    pub fn line_of(&self, id: Id) -> Option<usize> {
        self.lines.iter().position(|l| l.contains(&id))
    }

    /// The stacks for the split's panes `ids` now: a pane gone leaves, a pane new gets a line of
    /// its own at the end, and the lines keep their shares in what is left.
    pub fn pruned(&self, ids: &[Id]) -> SplitStacks {
        let mut seen = std::collections::HashSet::new();
        let mut out = SplitStacks { lines: Vec::new(), line_factors: Vec::new(), pane_factors: self.pane_factors.iter().filter(|(k, _)| ids.contains(k)).map(|(k, v)| (*k, *v)).collect() };
        let fits = self.line_factors.len() == self.lines.len();
        let mut kept_shares = Vec::new();
        for (i, line) in self.lines.iter().enumerate() {
            let kept: Vec<Id> = line.iter().copied().filter(|p| ids.contains(p) && seen.insert(*p)).collect();
            if kept.is_empty() {
                continue;
            }
            out.lines.push(kept);
            if fits {
                kept_shares.push(self.line_factors[i]);
            }
        }
        let missing: Vec<Id> = ids.iter().copied().filter(|p| !seen.contains(p)).collect();
        if fits && !missing.is_empty() && !kept_shares.is_empty() {
            let n = (kept_shares.len() + missing.len()) as f64;
            let sum: f64 = kept_shares.iter().sum();
            let count = kept_shares.len() as f64;
            kept_shares = kept_shares.iter().map(|s| if sum > 0.0 { s / sum * count / n } else { 1.0 / n }).collect();
            kept_shares.extend(missing.iter().map(|_| 1.0 / n));
        }
        for m in missing {
            out.lines.push(vec![m]);
        }
        out.line_factors = if fits { kept_shares } else { Vec::new() };
        out
    }

    /// `id` taken out of its line and put in `target`'s, before it or `after` it, the two halving
    /// `target`'s share.
    pub fn stacking(&self, id: Id, target: Id, after: bool) -> SplitStacks {
        let mut out = self.clone();
        if let Some(l) = out.line_of(id) {
            out.lines[l].retain(|p| *p != id);
            if out.lines[l].is_empty() {
                out.lines.remove(l);
                if out.line_factors.len() == out.lines.len() + 1 {
                    out.line_factors.remove(l);
                } else {
                    out.line_factors.clear();
                }
            }
        }
        out.pane_factors.remove(&id);
        let Some(l) = out.line_of(target) else { return self.clone() };
        let Some(i) = out.lines[l].iter().position(|p| *p == target) else { return self.clone() };
        let line = out.lines[l].clone();
        let s = PaneLayout::normalized_factors(&line, &out.pane_factors);
        for p in &line {
            out.pane_factors.insert(*p, s.get(p).copied().unwrap_or(0.0));
        }
        let half = s.get(&target).copied().unwrap_or(0.0) / 2.0;
        out.pane_factors.insert(target, half);
        out.pane_factors.insert(id, half);
        out.lines[l].insert(if after { i + 1 } else { i }, id);
        out
    }

    /// `id` as a line of its own at `line`, taking an even share.
    pub fn inserting_line(&self, id: Id, line: usize) -> SplitStacks {
        let mut out = self.clone();
        for l in &mut out.lines {
            l.retain(|p| *p != id);
        }
        out.lines.retain(|l| !l.is_empty());
        let at = line.min(out.lines.len());
        if out.line_factors.len() == out.lines.len() {
            let n = (out.lines.len() + 1) as f64;
            let sum: f64 = out.line_factors.iter().sum();
            out.line_factors = out.line_factors.iter().map(|f| if sum > 0.0 { f / sum * (n - 1.0) / n } else { 1.0 / n }).collect();
            out.line_factors.insert(at, 1.0 / n);
        } else {
            out.line_factors.clear();
        }
        out.lines.insert(at, vec![id]);
        out
    }

    /// `new` in `old`'s place, with its share.
    pub fn replacing(&self, old: Id, new: Id) -> SplitStacks {
        let mut out = self.clone();
        let Some(l) = out.line_of(old) else { return out };
        if let Some(i) = out.lines[l].iter().position(|p| *p == old) {
            out.lines[l][i] = new;
        }
        if let Some(f) = out.pane_factors.remove(&old) {
            out.pane_factors.insert(new, f);
        }
        out
    }

    /// The same lines with even shares.
    pub fn evened(&self) -> SplitStacks {
        SplitStacks { lines: self.lines.clone(), line_factors: Vec::new(), pane_factors: BTreeMap::new() }
    }
}

/// Panes in lines along the split, each line's panes across it.
#[derive(Clone, Debug, PartialEq)]
pub struct StackLayout {
    pub stacks: SplitStacks,
    pub orientation: SplitOrientation,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

impl StackLayout {
    pub fn new(ids: &[Id], stacks: &SplitStacks, orientation: SplitOrientation, width: f64, height: f64) -> StackLayout {
        StackLayout { stacks: stacks.pruned(ids), orientation, width, height, scale: 2.0 }
    }

    fn line_layout(&self) -> PaneLayout {
        let n = self.stacks.lines.len();
        let s = shares(&self.stacks.line_factors, n);
        let mut l = PaneLayout::new(axis_ids(n, 3).into_iter().zip(s).collect(), self.orientation, self.width, self.height);
        l.scale = self.scale;
        l
    }

    fn inner_layout(&self, line: usize, width: f64, height: f64) -> PaneLayout {
        let ids = &self.stacks.lines[line];
        let s = PaneLayout::normalized_factors(ids, &self.stacks.pane_factors);
        let mut l = PaneLayout::new(ids.iter().map(|i| (*i, s.get(i).copied().unwrap_or(0.0))).collect(), cross(self.orientation), width, height);
        l.scale = self.scale;
        l
    }

    fn line_frames(&self) -> Vec<Rect> {
        let layout = self.line_layout();
        let r = layout.compute();
        layout.panes.iter().map(|(id, _)| r.frames.get(id).copied().unwrap_or(Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 })).collect()
    }

    pub fn compute(&self) -> Arranged {
        let mut out = Arranged::default();
        if self.stacks.lines.is_empty() {
            return out;
        }
        let lines = self.line_layout().compute();
        for (k, g) in lines.gaps.iter().enumerate() {
            out.layout.gaps.push(*g);
            out.dividers.push(Divider { axis: self.orientation, index: k, line: None });
        }
        for (l, f) in self.line_frames().iter().enumerate() {
            let inner = self.inner_layout(l, f.width, f.height).compute();
            for (id, r) in inner.frames {
                out.layout.frames.insert(id, offset(&r, f.x, f.y));
            }
            out.layout.factors.extend(inner.factors);
            for (k, g) in inner.gaps.iter().enumerate() {
                out.layout.gaps.push(offset(g, f.x, f.y));
                out.dividers.push(Divider { axis: cross(self.orientation), index: k, line: Some(l) });
            }
        }
        out
    }

    /// The stacks after `divider` moves `delta` points, and whether it snapped to even.
    pub fn dragging(&self, divider: Divider, delta: f64) -> (SplitStacks, bool) {
        let mut out = self.stacks.clone();
        if let Some(l) = divider.line {
            let frames = self.line_frames();
            let Some(f) = frames.get(l) else { return (out, false) };
            let layout = self.inner_layout(l, f.width, f.height);
            let (moved, snapped) = layout.dragging(divider.index, delta);
            for (id, share) in &layout.panes {
                out.pane_factors.insert(*id, moved.get(id).copied().unwrap_or(*share));
            }
            return (out, snapped);
        }
        let layout = self.line_layout();
        let (moved, snapped) = layout.dragging(divider.index, delta);
        out.line_factors = layout.panes.iter().map(|(id, s)| moved.get(id).copied().unwrap_or(*s)).collect();
        (out, snapped)
    }
}

/// Four panes or more in a grid (Settings ▸ Links ▸ "Show four panes as a grid"): two by two for
/// four, rows of three for five to nine. Its columns and rows run through the whole grid.
#[derive(Clone, Debug, PartialEq)]
pub struct GridLayout {
    pub ids: Vec<Id>,
    pub orientation: SplitOrientation,
    pub width: f64,
    pub height: f64,
    pub factors: SplitGridFactors,
    pub scale: f64,
}

impl GridLayout {
    pub const MINIMUM_PANES: usize = 4;

    pub fn applies(panes: usize, enabled: bool) -> bool {
        enabled && panes >= Self::MINIMUM_PANES
    }

    /// Lines, and panes per line.
    pub fn shape(panes: usize) -> (usize, usize) {
        if panes == 0 {
            return (0, 0);
        }
        let per = (panes as f64).sqrt().ceil() as usize;
        (panes.div_ceil(per), per)
    }

    pub fn new(ids: &[Id], orientation: SplitOrientation, width: f64, height: f64, factors: SplitGridFactors) -> GridLayout {
        GridLayout { ids: ids.to_vec(), orientation, width, height, factors, scale: 2.0 }
    }

    fn line_axis(&self) -> SplitOrientation {
        cross(self.orientation)
    }

    fn axis_layout(&self, axis: SplitOrientation) -> PaneLayout {
        let (lines, per) = Self::shape(self.ids.len());
        let count = if axis == self.line_axis() { lines } else { per };
        let stored = if axis == SplitOrientation::Horizontal { &self.factors.columns } else { &self.factors.rows };
        let s = shares(stored, count);
        let mut l = PaneLayout::new(axis_ids(count, if axis == self.line_axis() { 1 } else { 2 }).into_iter().zip(s).collect(), axis, self.width, self.height);
        l.scale = self.scale;
        l
    }

    pub fn compute(&self) -> Arranged {
        let mut out = Arranged::default();
        let n = self.ids.len();
        if n == 0 {
            return out;
        }
        let (lines_n, per) = Self::shape(n);
        let last_count = n - (lines_n - 1) * per;
        let (line_l, slot_l) = (self.axis_layout(self.line_axis()), self.axis_layout(self.orientation));
        let (lines, slots) = (line_l.compute(), slot_l.compute());
        let lf: Vec<Rect> = line_l.panes.iter().map(|(id, _)| lines.frames.get(id).copied().unwrap_or(Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 })).collect();
        let sf: Vec<Rect> = slot_l.panes.iter().map(|(id, _)| slots.frames.get(id).copied().unwrap_or(Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 })).collect();
        // Lines run top to bottom when the panes sit side by side in them.
        let lines_down = self.line_axis() == SplitOrientation::Vertical;
        let span = |line: &Rect, first: &Rect, last: &Rect| {
            if lines_down {
                Rect { x: first.x, y: line.y, width: last.x + last.width - first.x, height: line.height }
            } else {
                Rect { x: line.x, y: first.y, width: line.width, height: last.y + last.height - first.y }
            }
        };
        for (i, id) in self.ids.iter().enumerate() {
            let (line, slot) = (i / per, i % per);
            let last = if i == n - 1 { per - 1 } else { slot };
            out.layout.frames.insert(*id, span(&lf[line], &sf[slot], &sf[last]));
        }
        for (k, g) in lines.gaps.iter().enumerate() {
            out.layout.gaps.push(*g);
            out.dividers.push(Divider { axis: self.line_axis(), index: k, line: None });
        }
        for (k, g) in slots.gaps.iter().enumerate() {
            // Along the lines with a pane on both sides: all but a short last line.
            let through = if k + 1 < last_count { lines_n as i64 - 1 } else { lines_n as i64 - 2 };
            if through < 0 {
                continue;
            }
            let (first, last) = (&lf[0], &lf[through as usize]);
            out.layout.gaps.push(if lines_down {
                Rect { x: g.x, y: first.y, width: g.width, height: last.y + last.height - first.y }
            } else {
                Rect { x: first.x, y: g.y, width: last.x + last.width - first.x, height: g.height }
            });
            out.dividers.push(Divider { axis: self.orientation, index: k, line: None });
        }
        out
    }

    pub fn dragging(&self, divider: Divider, delta: f64) -> (SplitGridFactors, bool) {
        let layout = self.axis_layout(divider.axis);
        let (moved, snapped) = layout.dragging(divider.index, delta);
        let s: Vec<f64> = layout.panes.iter().map(|(id, f)| moved.get(id).copied().unwrap_or(*f)).collect();
        let mut out = self.factors.clone();
        let (lines, per) = Self::shape(self.ids.len());
        let (columns, rows) = if self.orientation == SplitOrientation::Horizontal { (per, lines) } else { (lines, per) };
        if out.columns.len() != columns {
            out.columns.clear();
        }
        if out.rows.len() != rows {
            out.rows.clear();
        }
        if divider.axis == SplitOrientation::Horizontal {
            out.columns = s;
        } else {
            out.rows = s;
        }
        (out, snapped)
    }
}

/// A single row or column with its dividers.
pub fn arranged_panes(layout: &PaneLayout) -> Arranged {
    let l = layout.compute();
    let dividers = (0..l.gaps.len()).map(|i| Divider { axis: layout.orientation, index: i, line: None }).collect();
    Arranged { layout: l, dividers }
}

/// The ways the split menu offers to lay a split out (with "Stack panes in a split" on).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutPreset {
    Columns,
    MainLeft,
    MainRight,
    Grid,
    Rows,
    MainTop,
    MainBottom,
}

impl LayoutPreset {
    /// Columns and rows for two, the main layouts from three, the grid from four.
    pub fn presets(panes: usize) -> Vec<LayoutPreset> {
        use LayoutPreset::*;
        match panes {
            0 | 1 => Vec::new(),
            2 => vec![Columns, Rows],
            3 => vec![Columns, MainLeft, MainRight, Rows, MainTop, MainBottom],
            _ => vec![Columns, MainLeft, MainRight, Grid, Rows, MainTop, MainBottom],
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            LayoutPreset::Columns => "columns",
            LayoutPreset::MainLeft => "mainLeft",
            LayoutPreset::MainRight => "mainRight",
            LayoutPreset::Grid => "grid",
            LayoutPreset::Rows => "rows",
            LayoutPreset::MainTop => "mainTop",
            LayoutPreset::MainBottom => "mainBottom",
        }
    }

    pub fn from_id(id: &str) -> Option<LayoutPreset> {
        Self::presets(4).into_iter().find(|p| p.id() == id)
    }

    /// The menu row's name, the others counted: "One Left, Two Stacked" for three.
    pub fn title(self, panes: usize) -> String {
        const N: [&str; 8] = ["One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight"];
        let n = panes.saturating_sub(1).max(1);
        let others = N.get(n - 1).map_or_else(|| n.to_string(), |s| s.to_string());
        match self {
            LayoutPreset::Columns => "Side by Side".into(),
            LayoutPreset::MainLeft => format!("One Left, {others} Stacked"),
            LayoutPreset::MainRight => format!("{others} Stacked, One Right"),
            LayoutPreset::Grid => "Grid".into(),
            LayoutPreset::Rows => "Stacked".into(),
            LayoutPreset::MainTop => format!("One on Top, {others} Below"),
            LayoutPreset::MainBottom => format!("{others} on Top, One Below"),
        }
    }

    pub fn orientation(self) -> SplitOrientation {
        match self {
            LayoutPreset::Columns | LayoutPreset::MainLeft | LayoutPreset::MainRight | LayoutPreset::Grid => SplitOrientation::Horizontal,
            _ => SplitOrientation::Vertical,
        }
    }

    /// How many panes each line holds.
    pub fn line_counts(self, n: usize) -> Vec<usize> {
        if n == 0 {
            return Vec::new();
        }
        match self {
            LayoutPreset::Columns | LayoutPreset::Rows => vec![1; n],
            LayoutPreset::MainLeft | LayoutPreset::MainTop => if n > 1 { vec![1, n - 1] } else { vec![1] },
            LayoutPreset::MainRight | LayoutPreset::MainBottom => if n > 1 { vec![n - 1, 1] } else { vec![1] },
            LayoutPreset::Grid => {
                let lines = (n as f64).sqrt().ceil() as usize;
                (0..lines).map(|i| n / lines + usize::from(i < n % lines)).collect()
            }
        }
    }

    /// `ids` in this layout, `main` the big pane; every line and pane starts even.
    pub fn stacks(self, ids: &[Id], main: Option<Id>) -> SplitStacks {
        let mut order = ids.to_vec();
        if let Some(m) = main.filter(|m| ids.contains(m)) {
            match self {
                LayoutPreset::MainLeft | LayoutPreset::MainTop => {
                    order.retain(|p| *p != m);
                    order.insert(0, m);
                }
                LayoutPreset::MainRight | LayoutPreset::MainBottom => {
                    order.retain(|p| *p != m);
                    order.push(m);
                }
                _ => {}
            }
        }
        let mut lines = Vec::new();
        let mut start = 0;
        for c in self.line_counts(order.len()) {
            lines.push(order[start..start + c].to_vec());
            start += c;
        }
        let n = lines.len().max(1) as f64;
        SplitStacks { line_factors: vec![1.0 / n; lines.len()], lines, pane_factors: BTreeMap::new() }
    }

    /// The layout the split shows now, if it is one of them. `grid`: Links ▸ "Show four panes as
    /// a grid" is on; a split of four or more not stacked then shows as Grid, and Grid is checked
    /// (Cra checks Side by Side there, though the grid is what shows).
    pub fn current(ids: &[Id], orientation: SplitOrientation, stacks: Option<&SplitStacks>, stacked: bool, grid: bool) -> Option<LayoutPreset> {
        let lines = stacks.filter(|_| stacked).map(|s| s.pruned(ids)).filter(SplitStacks::is_stacked);
        let Some(lines) = lines else {
            if GridLayout::applies(ids.len(), grid) {
                return Some(LayoutPreset::Grid);
            }
            return Some(if orientation == SplitOrientation::Horizontal { LayoutPreset::Columns } else { LayoutPreset::Rows });
        };
        let counts: Vec<usize> = lines.lines.iter().map(Vec::len).collect();
        Self::presets(ids.len())
            .into_iter()
            .find(|p| p.orientation() == orientation && p.line_counts(ids.len()) == counts && !matches!(p, LayoutPreset::Columns | LayoutPreset::Rows))
    }
}

/// `a` and `b` trading places: the places keep their sizes.
pub fn swapped(data: &SplitData, children: &[Id], a: Id, b: Id) -> Option<(Vec<Id>, SplitData)> {
    if a == b {
        return None;
    }
    let i = children.iter().position(|c| *c == a)?;
    let j = children.iter().position(|c| *c == b)?;
    let mut order = children.to_vec();
    order.swap(i, j);
    let mut out = data.clone();
    swap_values(&mut out.width_factors, a, b);
    if let Some(stacks) = &mut out.stacks {
        for line in &mut stacks.lines {
            for p in line.iter_mut() {
                *p = if *p == a { b } else if *p == b { a } else { *p };
            }
        }
        swap_values(&mut stacks.pane_factors, a, b);
    }
    Some((order, out))
}

fn swap_values(map: &mut BTreeMap<Id, f64>, a: Id, b: Id) {
    let (va, vb) = (map.remove(&a), map.remove(&b));
    if let Some(v) = vb {
        map.insert(a, v);
    }
    if let Some(v) = va {
        map.insert(b, v);
    }
}

/// What the pane menu offers: "Swap Panes" with the other of two, else "Swap With ▸".
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwapEntry {
    Swap(Id),
    SwapWith(Vec<Id>),
}

pub fn swap_entry(pane: Id, children: &[Id]) -> Option<SwapEntry> {
    if children.len() < 2 || !children.contains(&pane) {
        return None;
    }
    let others: Vec<Id> = children.iter().copied().filter(|c| *c != pane).collect();
    Some(if others.len() == 1 { SwapEntry::Swap(others[0]) } else { SwapEntry::SwapWith(others) })
}

/// A pane's bar dragged this far starts moving the pane.
pub const SWAP_DRAG_THRESHOLD: f64 = 3.0;

/// The other pane under `point`, where a pane dragged by its bar goes.
pub fn swap_target(point: (f64, f64), dragged: Id, frames: &BTreeMap<Id, Rect>) -> Option<Id> {
    frames.iter().find(|(id, r)| **id != dragged && contains(r, point)).map(|(id, _)| *id)
}

fn contains(r: &Rect, p: (f64, f64)) -> bool {
    p.0 >= r.x && p.0 < r.x + r.width && p.1 >= r.y && p.1 < r.y + r.height
}

fn distance(p: (f64, f64), r: &Rect) -> f64 {
    let dx = (r.x - p.0).max(0.0).max(p.0 - (r.x + r.width));
    let dy = (r.y - p.1).max(0.0).max(p.1 - (r.y + r.height));
    dx.hypot(dy)
}

/// What a tab let go on the page does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    /// A new pane at `index`, the split laid out `orientation`.
    Insert { index: usize, orientation: SplitOrientation },
    /// The pane at `index` goes back to the sidebar and the tab takes its place.
    Replace { index: usize },
    /// A new pane in the line of the pane at `index`, before it or after it.
    Stack { index: usize, after: bool },
}

/// Next to a docked sidebar the drag still belongs to it.
pub const SIDEBAR_SIDE_BAND: f64 = 40.0;
/// How far in from a pane's side its edge reaches, as a share of its length.
pub const PANE_EDGE_SHARE: f64 = 0.2;
/// How far in from a pane's top and bottom a drop stacks with it, as a share.
pub const PANE_STACK_SHARE: f64 = 0.25;
/// A link offers a split only this close to a pane's edge.
pub const LINK_EDGE_BAND: f64 = 60.0;

/// What a drag at `point` (in the area, from the top left) proposes, None when the page keeps it.
/// `lines`: the split's stacks when it shows them. Arc 1.173.1: on a lone page the nearest edge
/// decides; in a split a pane's first and last fifth open a pane before or after it, its middle
/// replaces it, and with stacking on its top and bottom quarter stack with it.
#[allow(clippy::too_many_arguments)]
pub fn propose(
    point: (f64, f64),
    ids: &[Id],
    frames: &BTreeMap<Id, Rect>,
    orientation: SplitOrientation,
    area: &Rect,
    sidebar_left: bool,
    link: bool,
    limit: usize,
    stacking: bool,
    lines: Option<&[Vec<Id>]>,
) -> Option<DropTarget> {
    if ids.is_empty() || !contains(area, point) {
        return None;
    }
    if sidebar_left && point.0 < area.x + SIDEBAR_SIDE_BAND {
        return None;
    }
    let full = ids.len() >= limit;
    let (index, f) = ids.iter().enumerate().filter_map(|(i, id)| frames.get(id).map(|r| (i, r))).min_by(|a, b| distance(point, a.1).total_cmp(&distance(point, b.1)))?;
    if distance(point, f) > PaneLayout::GAP {
        return None;
    }
    if ids.len() == 1 {
        if full {
            return None;
        }
        let edges = [
            (0, SplitOrientation::Horizontal, point.0 - f.x),
            (1, SplitOrientation::Horizontal, f.x + f.width - point.0),
            (0, SplitOrientation::Vertical, point.1 - f.y),
            (1, SplitOrientation::Vertical, f.y + f.height - point.1),
        ];
        let (i, o, d) = edges.into_iter().min_by(|a, b| a.2.total_cmp(&b.2))?;
        if link && d > LINK_EDGE_BAND {
            return None;
        }
        return Some(DropTarget::Insert { index: i, orientation: o });
    }
    let horizontal = orientation == SplitOrientation::Horizontal;
    let length = if horizontal { f.width } else { f.height };
    let along = if horizontal { point.0 - f.x } else { point.1 - f.y };
    let edge = if link { (length * PANE_EDGE_SHARE).min(LINK_EDGE_BAND) } else { length * PANE_EDGE_SHARE };
    let (mut before, mut after) = (index, index + 1);
    if let Some(lines) = lines
        && let Some(l) = lines.iter().position(|l| l.contains(&ids[index]))
    {
        before = lines[..l].iter().map(Vec::len).sum();
        after = before + lines[l].len();
    }
    if along < edge {
        return (!full).then_some(DropTarget::Insert { index: before, orientation });
    }
    if along > length - edge {
        return (!full).then_some(DropTarget::Insert { index: after, orientation });
    }
    if stacking {
        let across = if horizontal { f.height } else { f.width };
        let into = if horizontal { point.1 - f.y } else { point.0 - f.x };
        let band = if link { (across * PANE_STACK_SHARE).min(LINK_EDGE_BAND) } else { across * PANE_STACK_SHARE };
        if into < band {
            return (!full).then_some(DropTarget::Stack { index, after: false });
        }
        if into > across - band {
            return (!full).then_some(DropTarget::Stack { index, after: true });
        }
    }
    (!link).then_some(DropTarget::Replace { index })
}

/// What the drop's mark says (Arc's says nothing; Cra names it with stacking on).
pub fn drop_label(target: DropTarget, panes: usize, orientation: SplitOrientation) -> &'static str {
    match target {
        DropTarget::Replace { .. } => "Replace Tab",
        DropTarget::Stack { after, .. } => match (orientation == SplitOrientation::Horizontal, after) {
            (true, true) => "Add Bottom Split",
            (true, false) => "Add Top Split",
            (false, true) => "Add Right Split",
            (false, false) => "Add Left Split",
        },
        DropTarget::Insert { index, orientation } => {
            let (first, last) = (index == 0, index >= panes);
            match (orientation == SplitOrientation::Horizontal, first, last) {
                (true, true, _) => "Add Left Split",
                (true, _, true) => "Add Right Split",
                (false, true, _) => "Add Top Split",
                (false, _, true) => "Add Bottom Split",
                _ => "Add Split Here",
            }
        }
    }
}

/// Where the drop's mark goes in the area: the band a new pane would take, the pane it replaces,
/// or the half of a pane it stacks into.
pub fn drop_mark(target: DropTarget, ids: &[Id], frames: &BTreeMap<Id, Rect>, area: &Rect) -> Option<Rect> {
    let half = |r: &Rect, horizontal: bool, second: bool| {
        if horizontal {
            Rect { x: r.x, y: r.y + if second { r.height / 2.0 } else { 0.0 }, width: r.width, height: r.height / 2.0 }
        } else {
            Rect { x: r.x + if second { r.width / 2.0 } else { 0.0 }, y: r.y, width: r.width / 2.0, height: r.height }
        }
    };
    match target {
        DropTarget::Replace { index } => frames.get(ids.get(index)?).cloned(),
        DropTarget::Stack { index, after } => {
            let f = frames.get(ids.get(index)?)?;
            // A pane's line runs across the split: its top or bottom half in a row of columns.
            let horizontal_split = f.height <= area.height + 0.5 && (f.width < area.width - 0.5 || ids.len() == 1);
            Some(half(f, horizontal_split, after))
        }
        DropTarget::Insert { index, orientation } => {
            let horizontal = orientation == SplitOrientation::Horizontal;
            let n = (ids.len() + 1) as f64;
            let share = if horizontal { area.width / n } else { area.height / n };
            // At the edge of the pane it goes beside, or of the area at either end.
            let at = if index == 0 {
                if horizontal { area.x } else { area.y }
            } else if index >= ids.len() {
                if horizontal { area.x + area.width - share } else { area.y + area.height - share }
            } else {
                let f = frames.get(&ids[index])?;
                (if horizontal { f.x } else { f.y }) - share / 2.0
            };
            Some(if horizontal { Rect { x: at, y: area.y, width: share, height: area.height } } else { Rect { x: area.x, y: at, width: area.width, height: share } })
        }
    }
}

/// A new pane's place opened among the panes, as Cra's region opens (the panes move aside, each
/// keeping its share of what is left): the panes' frames while it is open, and the region's.
/// Only an insert opens one; `gap` is kept between the region and the pane after it.
pub fn opened_frames(target: DropTarget, ids: &[Id], frames: &BTreeMap<Id, Rect>, area: &Rect, gap: f64) -> Option<(BTreeMap<Id, Rect>, Rect)> {
    let DropTarget::Insert { index, orientation } = target else { return None };
    let horizontal = orientation == SplitOrientation::Horizontal;
    let (start, len) = if horizontal { (area.x, area.width) } else { (area.y, area.height) };
    if ids.is_empty() || len <= 0.0 {
        return None;
    }
    let share = len / (ids.len() + 1) as f64;
    let keep = (len - share) / len;
    // Where the region goes in the panes as they are: an end, or the leading edge of the pane at `index`.
    let boundary = if index == 0 {
        start
    } else if index >= ids.len() {
        start + len
    } else {
        let f = frames.get(&ids[index])?;
        if horizontal { f.x } else { f.y }
    };
    let squeeze = |at: f64, after: bool| start + (at - start) * keep + if after { share } else { 0.0 };
    let mut moved = BTreeMap::new();
    for id in ids {
        let f = frames.get(id)?;
        let (a, l) = if horizontal { (f.x, f.width) } else { (f.y, f.height) };
        let after = a >= boundary - 0.5;
        let (a2, e2) = (squeeze(a, after), squeeze(a + l, after));
        moved.insert(*id, if horizontal { Rect { x: a2, width: e2 - a2, ..*f } } else { Rect { y: a2, height: e2 - a2, ..*f } });
    }
    let at = squeeze(boundary, false);
    // Beside the pane after it a gap, as between panes; at the far end the gap is before it.
    let (from, to) = if index >= ids.len() { (at + gap, at + share) } else { (at, at + share - gap) };
    let region = if horizontal {
        Rect { x: from, y: area.y, width: (to - from).max(0.0), height: area.height }
    } else {
        Rect { x: area.x, y: from, width: area.width, height: (to - from).max(0.0) }
    };
    Some((moved, region))
}

/// Option-click (⌥ alone or ⌘⌥) on a link opens it in Split View, as in Arc; web addresses only.
pub fn link_opens_split(url: &str, shift: bool, control: bool, option: bool, command: bool) -> bool {
    let _ = command;
    option && !shift && !control && web(url)
}

/// A link middle-clicked with no key held in a pane of a split, with the setting on, opens as a
/// new pane beside it while the split has room.
pub fn middle_click_adds_pane(url: &str, enabled: bool, panes: usize, limit: usize, keys_held: bool) -> bool {
    enabled && panes >= 2 && panes < limit && !keys_held && web(url)
}

fn web(url: &str) -> bool {
    let scheme = url.split(':').next().unwrap_or("").to_ascii_lowercase();
    scheme == "http" || scheme == "https"
}

impl SidebarDocument {
    /// A link let go on the page showing `shown` with `target`: a new tab for it (made in
    /// `today`, the space's Today, and moved into the split) opens as a pane there (Cra's own,
    /// #419; Arc takes no link). Returns the new tab; nothing is left behind when it can't go.
    #[allow(clippy::too_many_arguments)]
    pub fn drop_link_on_page(&mut self, url: &str, title: &str, today: Id, shown: &[Id], target: DropTarget, stacking: bool, limit: usize, now: crate::codec::Timestamp) -> Option<Id> {
        let tab = self.add_tab(today, url, false)?;
        if !title.is_empty()
            && let Some(t) = self.item_mut(tab).and_then(|i| i.tab_mut()) {
                t.saved_title = title.to_string();
            }
        if self.drop_on_page(tab, shown, target, stacking, limit, now).is_none() {
            self.remove_item(tab);
            return None;
        }
        Some(tab)
    }

    /// Lets `tab` go on the page showing `shown` (a lone tab's page or a split's panes) with
    /// `target`. Returns the split it ends in.
    pub fn drop_on_page(&mut self, tab: Id, shown: &[Id], target: DropTarget, stacking: bool, limit: usize, now: crate::codec::Timestamp) -> Option<Id> {
        if shown.contains(&tab) {
            return None;
        }
        match target {
            DropTarget::Insert { index, orientation } if shown.len() == 1 => {
                let page = shown[0];
                let tabs = if index == 0 { vec![tab, page] } else { vec![page, tab] };
                let split = self.create_split(&tabs, Some(page), true, limit, now)?;
                // A pinned tab joins as a copy of its page: the pane that isn't the page.
                let pane = self.item(split)?.children.iter().copied().find(|c| *c != page)?;
                if let Some(s) = self.split_data_mut(split) {
                    s.orientation = orientation;
                    s.focus_tab_id = Some(pane);
                }
                Some(split)
            }
            DropTarget::Insert { index, .. } => {
                let split = self.split_containing(*shown.first()?)?.id;
                let before = self.split_lines(split, stacking);
                if !self.add_to_split(split, tab, Some(index), limit) {
                    return None;
                }
                let pane = self.pane_at(split, index)?;
                if let Some(lines) = before {
                    let line = lines.line_starting_at(index);
                    if let Some(s) = self.split_data_mut(split) {
                        s.stacks = Some(lines.inserting_line(pane, line));
                    }
                }
                self.focus(split, pane);
                Some(split)
            }
            DropTarget::Replace { index } => {
                let split = self.split_containing(*shown.first()?)?.id;
                let old = *shown.get(index)?;
                let stacks = self.item(split).and_then(|s| s.split()).and_then(|s| s.stacks.clone());
                let width = self.item(split).and_then(|s| s.split()).and_then(|s| s.width_factors.get(&old).copied());
                if !self.add_to_split(split, tab, Some(index + 1), limit + 1) {
                    return None;
                }
                let pane = self.pane_at(split, index + 1)?;
                self.separate_from_split(old);
                if let Some(s) = self.split_data_mut(split) {
                    if let Some(w) = width {
                        s.width_factors.insert(pane, w);
                    }
                    if let Some(st) = stacks {
                        s.stacks = Some(st.replacing(old, pane));
                    }
                }
                self.focus(split, pane);
                Some(split)
            }
            DropTarget::Stack { index, after } => {
                let split = self.split_containing(*shown.first()?)?.id;
                let target = *shown.get(index)?;
                let lines = self.split_lines(split, true)?;
                if !self.add_to_split(split, tab, Some(index + usize::from(after)), limit) {
                    return None;
                }
                let pane = self.pane_at(split, index + usize::from(after))?;
                let stacks = lines.pruned(&self.item(split)?.children.clone()).stacking(pane, target, after);
                if let Some(s) = self.split_data_mut(split) {
                    s.stacks = Some(stacks);
                }
                self.focus(split, pane);
                Some(split)
            }
        }
    }

    /// The split's stacks, or one line per pane, when stacking is on.
    fn split_lines(&self, split: Id, stacking: bool) -> Option<SplitStacks> {
        if !stacking {
            return None;
        }
        let s = self.item(split)?;
        let data = s.split()?;
        Some(match &data.stacks {
            Some(st) => st.pruned(&s.children),
            None => SplitStacks::lines_of(&s.children, &data.width_factors),
        })
    }

    fn pane_at(&self, split: Id, index: usize) -> Option<Id> {
        self.item(split)?.children.get(index).copied()
    }

    fn focus(&mut self, split: Id, pane: Id) {
        if let Some(s) = self.split_data_mut(split) {
            s.focus_tab_id = Some(pane);
        }
    }

    /// Lays the split out as `preset`, `main` the big pane.
    pub fn apply_split_preset(&mut self, split: Id, preset: LayoutPreset, main: Option<Id>) {
        let Some(children) = self.item(split).filter(|s| s.is_split()).map(|s| s.children.clone()) else { return };
        let stacks = preset.stacks(&children, main);
        let order = stacks.order();
        if let Some(s) = self.split_data_mut(split) {
            s.orientation = preset.orientation();
            s.width_factors.clear();
            s.grid = None;
            s.stacks = if stacks.is_stacked() { Some(stacks) } else { None };
        }
        // The panes in reading order, so the sidebar's row and ⌃⇥ follow the layout.
        if let Some(s) = self.item_mut(split)
            && order.len() == s.children.len()
        {
            s.children = order;
        }
    }

    pub fn set_split_stacks(&mut self, split: Id, stacks: Option<SplitStacks>) {
        if let Some(s) = self.split_data_mut(split) {
            s.stacks = stacks;
        }
    }

    pub fn set_split_grid(&mut self, split: Id, grid: Option<SplitGridFactors>) {
        if let Some(s) = self.split_data_mut(split) {
            s.grid = grid;
        }
    }

    /// `a` and `b` trade places.
    pub fn swap_panes(&mut self, a: Id, b: Id) -> bool {
        let Some(split) = self.split_containing(a).map(|s| s.id) else { return false };
        let Some(s) = self.item(split) else { return false };
        let Some(data) = s.split() else { return false };
        let Some((order, data)) = swapped(data, &s.children, a, b) else { return false };
        if let Some(d) = self.split_data_mut(split) {
            *d = data;
        }
        if let Some(s) = self.item_mut(split) {
            s.children = order;
        }
        true
    }
}

impl SplitStacks {
    /// The line a new line inserted at pane `index` (in reading order) takes.
    pub fn line_starting_at(&self, index: usize) -> usize {
        let mut start = 0;
        for (i, line) in self.lines.iter().enumerate() {
            if index <= start {
                return i;
            }
            start += line.len();
        }
        self.lines.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> Id {
        Id(uuid::Uuid::from_bytes([n; 16]))
    }

    fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, width: w, height: h }
    }

    #[test]
    fn a_stacked_split_lays_out_its_lines_and_their_panes() {
        let (a, b, c) = (id(1), id(2), id(3));
        let stacks = SplitStacks { lines: vec![vec![a], vec![b, c]], line_factors: vec![0.5, 0.5], pane_factors: BTreeMap::new() };
        let out = StackLayout::new(&[a, b, c], &stacks, SplitOrientation::Horizontal, 1010.0, 610.0).compute();
        assert_eq!(out.layout.frames[&a], r(0.0, 0.0, 500.0, 610.0));
        assert_eq!(out.layout.frames[&b], r(510.0, 0.0, 500.0, 300.0));
        assert_eq!(out.layout.frames[&c], r(510.0, 310.0, 500.0, 300.0));
        assert_eq!(out.dividers, vec![Divider { axis: SplitOrientation::Horizontal, index: 0, line: None }, Divider { axis: SplitOrientation::Vertical, index: 0, line: Some(1) }]);
        let layout = StackLayout::new(&[a, b, c], &stacks, SplitOrientation::Horizontal, 1010.0, 610.0);
        let (moved, _) = layout.dragging(Divider { axis: SplitOrientation::Vertical, index: 0, line: Some(1) }, 50.0);
        assert!(moved.pane_factors[&b] > moved.pane_factors[&c]);
    }

    #[test]
    fn stacks_follow_panes_coming_and_going() {
        let (a, b, c, d) = (id(1), id(2), id(3), id(4));
        let s = SplitStacks::lines_of(&[a, b], &BTreeMap::new());
        assert!(!s.is_stacked());
        let s = s.stacking(c, b, true);
        assert_eq!(s.lines, vec![vec![a], vec![b, c]]);
        assert_eq!(s.pane_factors[&b], 0.5);
        let s = s.inserting_line(d, 1);
        assert_eq!(s.lines, vec![vec![a], vec![d], vec![b, c]]);
        assert_eq!(s.pruned(&[a, c, d]).lines, vec![vec![a], vec![d], vec![c]]);
        assert_eq!(s.replacing(c, id(9)).lines[2], vec![b, id(9)]);
        assert_eq!(s.line_starting_at(1), 1);
        assert_eq!(s.line_starting_at(2), 2);
    }

    #[test]
    fn four_panes_make_a_two_by_two_grid() {
        let ids = [id(1), id(2), id(3), id(4), id(5)];
        assert_eq!(GridLayout::shape(4), (2, 2));
        assert_eq!(GridLayout::shape(5), (2, 3));
        let out = GridLayout::new(&ids[..4], SplitOrientation::Horizontal, 1010.0, 610.0, SplitGridFactors::default()).compute();
        assert_eq!(out.layout.frames[&ids[3]], r(510.0, 310.0, 500.0, 300.0));
        assert_eq!(out.dividers.len(), 2);
        // Five: the last pane takes what its line leaves.
        let five = GridLayout::new(&ids, SplitOrientation::Horizontal, 1220.0, 610.0, SplitGridFactors::default()).compute();
        assert_eq!(five.layout.frames[&ids[4]].x + five.layout.frames[&ids[4]].width, 1220.0);
        assert_eq!(five.dividers.len(), 3);
    }

    #[test]
    fn presets_name_and_place_the_panes() {
        let ids = [id(1), id(2), id(3)];
        assert_eq!(LayoutPreset::presets(2), vec![LayoutPreset::Columns, LayoutPreset::Rows]);
        assert_eq!(LayoutPreset::MainLeft.title(3), "One Left, Two Stacked");
        assert_eq!(LayoutPreset::MainBottom.title(4), "Three on Top, One Below");
        let s = LayoutPreset::MainLeft.stacks(&ids, Some(id(3)));
        assert_eq!(s.lines, vec![vec![id(3)], vec![id(1), id(2)]]);
        assert_eq!(LayoutPreset::current(&ids, SplitOrientation::Horizontal, Some(&s), true, true), Some(LayoutPreset::MainLeft));
        assert_eq!(LayoutPreset::current(&ids, SplitOrientation::Vertical, None, true, false), Some(LayoutPreset::Rows));
        // Four not stacked, with the grid on: the grid is what shows.
        let four = [id(1), id(2), id(3), id(4)];
        assert_eq!(LayoutPreset::current(&four, SplitOrientation::Horizontal, None, true, true), Some(LayoutPreset::Grid));
        assert_eq!(LayoutPreset::current(&four, SplitOrientation::Horizontal, None, true, false), Some(LayoutPreset::Columns));
        assert_eq!(LayoutPreset::Grid.line_counts(5), vec![2, 2, 1]);
    }

    #[test]
    fn swapping_keeps_the_places_sizes() {
        let (a, b) = (id(1), id(2));
        let data = SplitData { width_factors: BTreeMap::from([(a, 0.7), (b, 0.3)]), ..Default::default() };
        let (order, out) = swapped(&data, &[a, b], a, b).unwrap();
        assert_eq!(order, vec![b, a]);
        assert_eq!(out.width_factors[&a], 0.3);
        assert_eq!(swap_entry(a, &[a, b]), Some(SwapEntry::Swap(b)));
        assert_eq!(swap_entry(a, &[a, b, id(3)]), Some(SwapEntry::SwapWith(vec![b, id(3)])));
        assert!(swapped(&data, &[a, b], a, a).is_none());
    }

    #[test]
    fn a_drop_on_the_page_opens_a_pane_by_the_nearest_edge_or_replaces() {
        let (a, b) = (id(1), id(2));
        let area = r(0.0, 0.0, 1000.0, 600.0);
        let lone = BTreeMap::from([(a, area)]);
        let o = SplitOrientation::Horizontal;
        assert_eq!(propose((900.0, 300.0), &[a], &lone, o, &area, true, false, 4, true, None), Some(DropTarget::Insert { index: 1, orientation: o }));
        assert_eq!(propose((500.0, 580.0), &[a], &lone, o, &area, true, false, 4, true, None), Some(DropTarget::Insert { index: 1, orientation: SplitOrientation::Vertical }));
        assert_eq!(propose((20.0, 300.0), &[a], &lone, o, &area, true, false, 4, true, None), None);
        let two = BTreeMap::from([(a, r(0.0, 0.0, 495.0, 600.0)), (b, r(505.0, 0.0, 495.0, 600.0))]);
        assert_eq!(propose((250.0, 300.0), &[a, b], &two, o, &area, false, false, 4, true, None), Some(DropTarget::Replace { index: 0 }));
        assert_eq!(propose((250.0, 50.0), &[a, b], &two, o, &area, false, false, 4, true, None), Some(DropTarget::Stack { index: 0, after: false }));
        assert_eq!(propose((480.0, 300.0), &[a, b], &two, o, &area, false, false, 4, true, None), Some(DropTarget::Insert { index: 1, orientation: o }));
        assert_eq!(propose((250.0, 300.0), &[a, b], &two, o, &area, false, true, 4, true, None), None);
        assert_eq!(propose((480.0, 300.0), &[a, b], &two, o, &area, false, false, 2, true, None), None);
        assert_eq!(drop_label(DropTarget::Insert { index: 2, orientation: o }, 2, o), "Add Right Split");
    }

    #[test]
    fn option_and_middle_clicks_open_panes() {
        assert!(link_opens_split("https://a.com", false, false, true, false));
        assert!(link_opens_split("https://a.com", false, false, true, true));
        assert!(!link_opens_split("https://a.com", true, false, true, false));
        assert!(!link_opens_split("file:///x", false, false, true, false));
        assert!(middle_click_adds_pane("http://a.com", true, 2, 4, false));
        assert!(!middle_click_adds_pane("http://a.com", true, 1, 4, false));
        assert!(!middle_click_adds_pane("http://a.com", true, 4, 4, false));
        assert!(!middle_click_adds_pane("http://a.com", false, 2, 4, false));
    }

    #[test]
    fn a_tab_dropped_on_a_lone_page_makes_a_split_where_it_was_let_go() {
        let mut d = SidebarDocument::fresh();
        let today = d.spaces[0].today_container_id;
        let a = d.add_tab(today, "https://a.com", false).unwrap();
        let b = d.add_tab(today, "https://b.com", false).unwrap();
        let split = d.drop_on_page(b, &[a], DropTarget::Insert { index: 0, orientation: SplitOrientation::Vertical }, true, 4, crate::codec::Timestamp::now()).unwrap();
        assert_eq!(d.item(split).unwrap().children, vec![b, a]);
        assert_eq!(d.item(split).unwrap().split().unwrap().orientation, SplitOrientation::Vertical);
        let c = d.add_tab(today, "https://c.com", false).unwrap();
        d.drop_on_page(c, &[b, a], DropTarget::Stack { index: 1, after: true }, true, 4, crate::codec::Timestamp::now()).unwrap();
        let s = d.item(split).unwrap();
        assert_eq!(s.children, vec![b, a, c]);
        assert_eq!(s.split().unwrap().stacks.as_ref().unwrap().lines, vec![vec![b], vec![a, c]]);
        assert!(d.swap_panes(b, c));
        assert_eq!(d.item(split).unwrap().children, vec![c, a, b]);
        d.apply_split_preset(split, LayoutPreset::Columns, None);
        assert!(d.item(split).unwrap().split().unwrap().stacks.is_none());
    }

    #[test]
    fn an_insert_opens_room_and_the_panes_move_aside() {
        let (a, b) = (Id::new(), Id::new());
        let area = Rect { x: 0.0, y: 0.0, width: 1210.0, height: 800.0 };
        let mut frames = BTreeMap::new();
        frames.insert(a, Rect { x: 0.0, y: 0.0, width: 600.0, height: 800.0 });
        frames.insert(b, Rect { x: 610.0, y: 0.0, width: 600.0, height: 800.0 });
        let ids = [a, b];
        let h = SplitOrientation::Horizontal;
        // Between the two: a third of the width opens where the second pane began.
        let (moved, region) = opened_frames(DropTarget::Insert { index: 1, orientation: h }, &ids, &frames, &area, 10.0).unwrap();
        let third = 1210.0 / 3.0;
        assert!((moved[&a].x - 0.0).abs() < 0.01 && (moved[&a].width - 600.0 * 2.0 / 3.0).abs() < 0.01);
        assert!((moved[&b].x - (610.0 * 2.0 / 3.0 + third)).abs() < 0.01);
        assert!((moved[&b].x + moved[&b].width - 1210.0).abs() < 0.01);
        assert!((region.x - 610.0 * 2.0 / 3.0).abs() < 0.01 && (region.width - (third - 10.0)).abs() < 0.01);
        // At the start the region leads; at the end it follows, a gap before it.
        let (moved, region) = opened_frames(DropTarget::Insert { index: 0, orientation: h }, &ids, &frames, &area, 10.0).unwrap();
        assert_eq!(region.x, 0.0);
        assert!((moved[&a].x - third).abs() < 0.01);
        let (moved, region) = opened_frames(DropTarget::Insert { index: 2, orientation: h }, &ids, &frames, &area, 10.0).unwrap();
        assert!((moved[&b].x + moved[&b].width - (1210.0 - third)).abs() < 0.01);
        assert!((region.x - (1210.0 - third + 10.0)).abs() < 0.01 && (region.x + region.width - 1210.0).abs() < 0.01);
        // Stacked: the same along the height.
        let v = SplitOrientation::Vertical;
        let (_, region) = opened_frames(DropTarget::Insert { index: 0, orientation: v }, &[a], &frames, &area, 10.0).unwrap();
        assert_eq!((region.y, region.height, region.width), (0.0, 390.0, 1210.0));
        // A replace or a stack opens nothing.
        assert!(opened_frames(DropTarget::Replace { index: 0 }, &ids, &frames, &area, 10.0).is_none());
    }

    #[test]
    fn a_link_let_go_on_the_page_opens_as_a_pane() {
        let mut d = SidebarDocument::fresh();
        let today = d.spaces[0].today_container_id;
        let page = d.add_tab(today, "https://a.example/", true).unwrap();
        let h = SplitOrientation::Horizontal;
        let tab = d.drop_link_on_page("https://b.example/", "B", today, &[page], DropTarget::Insert { index: 1, orientation: h }, false, 4, crate::codec::Timestamp::now()).unwrap();
        let split = d.split_containing(page).unwrap().id;
        assert_eq!(d.item(split).unwrap().children, vec![page, tab]);
        assert_eq!(d.item(tab).and_then(|i| i.tab()).map(|t| (t.saved_url.as_str(), t.saved_title.as_str())), Some(("https://b.example/", "B")));
        // A full split takes no more: nothing is left behind.
        let before = d.items.len();
        assert!(d.drop_link_on_page("https://c.example/", "", today, &[page, tab], DropTarget::Insert { index: 2, orientation: h }, false, 2, crate::codec::Timestamp::now()).is_none());
        assert_eq!(d.items.len(), before);
    }
}
