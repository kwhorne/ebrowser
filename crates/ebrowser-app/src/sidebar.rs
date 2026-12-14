//! The sidebar's contents, rebuilt from the model: Favorites as tiles, the space's name, Pinned
//! with its folders, New Tab, Today, and the space dock at the bottom. The window's colours come
//! from the focused space's palette.

use ebrowser_core::sidebar::SpaceIcon;
use ebrowser_core::Id;
use ebrowser_core::drag::{HitRow, Sections};
use ebrowser_core::favicon::IconRow;
use ebrowser_core::palette::SidebarPalette;
use ebrowser_core::spaces::{RowKind, SidebarRow};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, sel};
use objc2_app_kit::{NSAppearanceCustomization, NSFont, NSFontWeightSemibold, NSMenu, NSMenuItem};
use objc2_foundation::NSString;

use crate::AppDelegate;
use crate::drag::drag_button;
use crate::ui::{self, FlippedView, fill_box, ns_color, rect, row_button};

pub const ROW_HEIGHT: f64 = 32.0;
const TILE_HEIGHT: f64 = 44.0;
const TILE_GAP: f64 = 8.0;
const MAX_TILE_COLUMNS: usize = 4;
pub const INDENT: f64 = 16.0;
pub const DOCK_HEIGHT: f64 = 36.0;

/// A Pinned or Today row as laid out: where it sits. The
/// whole list is laid out as data on every reload; views are made only for the rows in or near
/// the visible part of the list, and made or dropped as it scrolls, so a space with thousands of
/// tabs costs what a screenful does.
pub(crate) struct PlannedRow {
    row: SidebarRow,
    top: f64,
}

#[derive(Default)]
pub(crate) struct SidebarRows {
    planned: Vec<PlannedRow>,
    /// The views of the rows made so far, by their place in `planned`.
    built: std::collections::HashMap<usize, Vec<Retained<objc2_app_kit::NSView>>>,
}

/// Where items sit among their parent's children, found once per parent instead of a walk of the
/// parent's children for every row (which is quadratic in a long Today).
#[derive(Default)]
struct Places(std::collections::HashMap<Id, std::collections::HashMap<Id, usize>>);

impl Places {
    fn of(&mut self, d: &ebrowser_core::SidebarDocument, id: Id) -> Option<(Id, usize)> {
        let parent = d.item(id)?.parent_id?;
        let at = self.0.entry(parent).or_insert_with(|| {
            // Reversed, so an id listed twice keeps its first place, as a walk would find it.
            d.item(parent).map(|p| p.children.iter().enumerate().rev().map(|(i, c)| (*c, i)).collect()).unwrap_or_default()
        });
        Some((parent, *at.get(&id)?))
    }
}

/// How far beyond the visible part rows are made, and kept, in screenfuls.
const MADE_BEYOND: f64 = 1.0;
const KEPT_BEYOND: f64 = 2.0;

/// What a sidebar row or tile stands for, as its button is marked (`ui::mark_control`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RowTarget {
    Item(Id),
    NewTab,
}

impl RowTarget {
    const NEW_TAB: &str = "new-tab";

    pub fn mark(&self) -> String {
        match self {
            RowTarget::Item(id) => id.to_string(),
            RowTarget::NewTab => Self::NEW_TAB.into(),
        }
    }

    pub fn from_mark(mark: &str) -> Option<RowTarget> {
        if mark == Self::NEW_TAB { Some(RowTarget::NewTab) } else { mark.parse().ok().map(RowTarget::Item) }
    }

    /// What a pressed row button or a row menu's item stands for.
    pub fn of(sender: &AnyObject) -> Option<RowTarget> {
        RowTarget::from_mark(&ui::mark_of(sender)?)
    }
}

impl AppDelegate {
    /// The focused space's palette, as macOS shows now.
    pub(crate) fn palette(&self) -> SidebarPalette {
        let dark = ui::system_dark(self.mtm());
        let space = self.ivars().space.get();
        let theme = space.and_then(|s| self.with_doc(|d| d.space(s).map(|s| s.theme.clone())));
        theme.unwrap_or_else(ebrowser_core::SpaceTheme::first_space).palette(dark)
    }

    /// Recolours the window and rebuilds the sidebar's rows and dock from the model.
    pub(crate) fn reload_sidebar(&self) {
        // A menu or the space icon picker hangs from a view the reload would replace.
        if self.ivars().menu_open.get() || self.icon_picker_is_open() {
            self.ivars().sidebar_stale.set(true);
            return;
        }
        let p = self.palette();
        self.apply_palette(&p);
        self.refresh_sidebar_header(&p);
        self.refresh_toolbars();
        self.refresh_floating_ground();
        let Some(list) = self.ivars().sidebar_list.borrow().clone() else { return };
        for view in list.subviews().iter() {
            view.removeFromSuperview();
        }
        let mut planned: Vec<PlannedRow> = Vec::new();
        let mut places = Places::default();
        {
            // Both at once: a scroll while the list is made (setFrame below can cause one) must
            // not make views for the rows of before.
            let mut rows = self.ivars().sidebar_rows.borrow_mut();
            rows.built.clear();
            self.ivars().folder_glyph_views.borrow_mut().clear();
            rows.planned.clear();
        }
        let mtm = self.mtm();
        let width = list.frame().size.width;
        let selected = self.ivars().selected.get();
        let Some(space_id) = self.ivars().space.get() else { return };
        let Some(space) = self.with_doc(|d| d.space(space_id).cloned()) else { return };
        let prefs = self.ivars().prefs.borrow().clone();
        let mut y = 0.0;
        let mut tiles = Vec::new();
        self.ivars().drag.layout.borrow_mut().rows.clear();

        // Favorites: tiles, up to four a row.
        let favorites: Vec<(Id, String, Option<String>)> = self.with_doc(|d| {
            d.children(space.favorites_container_id)
                .iter()
                .filter(|i| i.is_tab() || i.is_split())
                .map(|i| (i.id, i.display_title(), d.tab_for_row(i.id).and_then(|t| d.item(t)).and_then(|t| t.tab()).map(|t| t.url.clone())))
                .collect()
        });
        if !favorites.is_empty() {
            let columns = favorites.len().min(MAX_TILE_COLUMNS);
            let tile_w = (width - TILE_GAP * (columns - 1) as f64) / columns as f64;
            for (i, (id, title, url)) in favorites.iter().enumerate() {
                let (col, row) = (i % columns, i / columns);
                let frame = rect(col as f64 * (tile_w + TILE_GAP), y + row as f64 * (TILE_HEIGHT + TILE_GAP), tile_w, TILE_HEIGHT);
                let is_selected = self.with_doc(|d| d.tab_for_row(*id)) == selected && selected.is_some();
                // The open favorite: a fill and a 2 pt rim in its icon's main colour (Arc 1.175,
                // Cra's FavoriteRim and FavoriteFill).
                let main = if is_selected {
                    let key = self.with_doc(|d| d.tab_for_row(*id).and_then(|t| d.item(t)).and_then(|i| i.tab()).and_then(|t| t.icon_key().map(str::to_string)));
                    self.ivars().favicons.main_colour(key.as_deref())
                } else {
                    None
                };
                let fill = if is_selected { ebrowser_core::favicon::favorite_fill(main, p.is_dark) } else { p.pill_fill };
                let tile = fill_box(mtm, frame, Some(fill), 10.0);
                if is_selected {
                    tile.setBorderWidth(2.0);
                    tile.setBorderColor(&ui::ns_color(ebrowser_core::favicon::favorite_rim(main, p.is_dark)));
                }
                list.addSubview(&tile);
                let font = NSFont::systemFontOfSize_weight(15.0, unsafe { NSFontWeightSemibold });
                let icon = self.with_doc(|d| d.tab_for_row(*id)).and_then(|t| self.row_favicon(t, p.is_dark, 20.0));
                let mark = if icon.is_some() { String::new() } else { tile_mark(title, url.as_deref()) };
                let button = drag_button(mtm, &mark, None, p.text_primary, &font, self.as_any(), sel!(rowClicked:));
                button.setAlignment(objc2_app_kit::NSTextAlignment::Center);
                if let Some((image, ink)) = icon {
                    crate::ui::set_favicon(&button, &image, ink.as_deref());
                    button.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
                }
                button.setFrame(frame);
                button.setToolTip(Some(&NSString::from_str(title)));
                ui::mark_control(&button, &RowTarget::Item(*id).mark());
                unsafe { button.setMenu(Some(&self.row_menu(*id))) };
                list.addSubview(&button);
                tiles.push((*id, frame));
            }
            let rows = favorites.len().div_ceil(columns);
            y += rows as f64 * (TILE_HEIGHT + TILE_GAP) + 4.0;
        }

        // The space's name after its icon (its picture, symbol or emoji); a click folds Pinned away.
        let header = space_label(&space);
        let font = NSFont::systemFontOfSize_weight(12.0, unsafe { NSFontWeightSemibold });
        let button = row_button(mtm, &header, None, p.section_title, &font, self.as_any(), sel!(togglePinnedSection:));
        match space.icon() {
            SpaceIcon::Symbol(name) => {
                if let Some(image) = ui::space_symbol(name, 12.0, unsafe { NSFontWeightSemibold }) {
                    ui::set_favicon(&button, &image, Some(&ui::ns_color(p.section_title)));
                }
            }
            SpaceIcon::Picture(data) => {
                if let Some(image) = ui::space_picture(data, 15.0) {
                    ui::set_favicon(&button, &image, None);
                }
            }
            SpaceIcon::Emoji(_) | SpaceIcon::None => {}
        }
        button.setFrame(rect(4.0, y, width - 8.0, 24.0));
        unsafe { button.setMenu(Some(&self.space_menu(space_id, "header"))) };
        list.addSubview(&button);
        *self.ivars().space_header.borrow_mut() = Some(button.clone());
        y += 26.0;
        let pinned_top = y;

        if !prefs.is_pinned_collapsed(space_id) {
            let loaded = self.loaded_tabs_in_sight();
            let rows = self.with_doc(|d| d.rows_showing(space.pinned_container_id, &prefs, loaded.as_ref().map(|l| l as &dyn Fn(Id) -> bool)));
            for row in rows {
                y = self.plan_row(row, y, &mut planned, &mut places);
            }
        }

        let pinned_bottom = y;
        // The line between Pinned and Today, with Arc's Tidy at its end while Today has loose tabs to
        // sort (Tidy Tabs), then New Tab.
        let tidying = self.is_tidying(space_id);
        let tidy = tidying || self.offers_tidy(space_id);
        let line_end = if tidy { width - 16.0 - 70.0 } else { width - 16.0 };
        // While Tidy works, Arc's line becomes a wave travelling left and the broom sweeps.
        // Once it is over, the wave flattens and the broom settles as the button fades (Cra).
        let since = self.tidying_since(space_id);
        let ending = self.tidy_ending(space_id);
        let wave = match (since, ending) {
            (Some(start), _) => Some(crate::broom::Wave::Running(start)),
            (None, Some((start, ended))) => Some(crate::broom::Wave::Flattening(start, ended)),
            _ => None,
        };
        match wave {
            Some(wave) => list.addSubview(&crate::broom::squiggle(mtm, 8.0, 8.0 + line_end, y + 6.5, &ns_color(p.separator), wave)),
            None => list.addSubview(&fill_box(mtm, rect(8.0, y + 6.0, line_end, 1.0), Some(p.separator), 0.0)),
        }
        let sweep = match (since, ending) {
            (Some(start), _) => crate::broom::Sweep::Sweeping(start),
            (None, Some((start, ended))) => crate::broom::Sweep::Settling(start, ended),
            _ => crate::broom::Sweep::Still,
        };
        // The button that goes once Tidy is done fades out with its broom.
        let fading = ending.filter(|_| !tidy && since.is_none()).map(|e| e.1);
        let tidy = tidy || fading.is_some();
        let tidying = tidying || fading.is_some();
        if tidy {
            let small = NSFont::systemFontOfSize_weight(11.0, unsafe { NSFontWeightSemibold });
            let ink = if tidying { p.text_primary } else { p.text_secondary };
            let title = if tidying { "Tidying…" } else { "Tidy" };
            let button = row_button(mtm, title, None, ink, &small, self.as_any(), sel!(tidyToday:));
            // Room for Cra's broom, drawn over the button's leading edge.
            if let Some(room) = crate::broom::room() {
                button.setImage(Some(&room));
                button.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageLeading);
            }
            let frame = rect(width - 8.0 - 76.0, y - 4.0, 76.0, 20.0);
            button.setFrame(frame);
            // Kept enabled so "Tidying…" reads in full, as Cra's label; a press then does nothing.
            button.setToolTip(Some(&NSString::from_str("Organize Today Tabs")));
            ui::mark_control(&button, &space_id.to_string());
            list.addSubview(&button);
            let at = (frame.origin.x + crate::broom::LEAD, frame.origin.y + (frame.size.height - crate::broom::BROOM) / 2.0);
            let broom = crate::broom::broom(mtm, at, &ns_color(ink), sweep);
            list.addSubview(&broom);
            if let Some(ended) = fading {
                crate::broom::fade_out(&button, ended);
                crate::broom::fade_out(&broom, ended);
            } else if !tidying {
                // The pointer on it lights it up (Cra's TidyButton).
                list.addSubview(&crate::broom::TidyHover::new(mtm, frame, &button, &broom, title, &small, (ink, p.text_primary)));
            }
        }
        y += 13.0;
        let font = NSFont::systemFontOfSize(13.0);
        let today_top = y;
        let new_tab = row_button(mtm, "New Tab", Some("plus"), p.text_secondary, &font, self.as_any(), sel!(rowClicked:));
        new_tab.setFrame(rect(8.0, y, width - 16.0, ROW_HEIGHT));
        ui::mark_control(&new_tab, &RowTarget::NewTab.mark());
        list.addSubview(&new_tab);
        y += ROW_HEIGHT;

        let loaded = self.loaded_tabs_in_sight();
        let rows = self.with_doc(|d| d.rows_showing(space.today_container_id, &prefs, loaded.as_ref().map(|l| l as &dyn Fn(Id) -> bool)));
        for row in rows {
            y = self.plan_row(row, y, &mut planned, &mut places);
        }

        let visible = self.ivars().sidebar_scroll.borrow().as_ref().map_or(0.0, |s| s.contentSize().height);
        // The rows are known before the list's size changes: a shorter list scrolls the clip view,
        // and that fills rows from what is planned.
        self.ivars().sidebar_rows.borrow_mut().planned = planned;
        // A pick archived or moved away is no longer one.
        let listed = self.listed_tabs();
        self.ivars().picks.borrow_mut().keep_listed(&listed);
        let mut frame = list.frame();
        frame.size.height = (y + 8.0).max(visible);
        list.setFrame(frame);
        self.fill_sidebar_rows();
        {
            let mut layout = self.ivars().drag.layout.borrow_mut();
            layout.sections = Some(Sections {
                pinned: space.pinned_container_id,
                today: space.today_container_id,
                pinned_top,
                pinned_bottom,
                today_top,
                half_spacing: 0.0,
                pane_limit: ebrowser_core::split::pane_limit(self.ivars().settings.borrow().split_more_panes),
            });
            layout.favorites = Some(space.favorites_container_id);
            layout.tiles = tiles.clone();
        }
        // ⌃Space's ring walks what was drawn: tiles, then the rows and New Tab from the top.
        let mut ring_rows: Vec<(ebrowser_core::key_ring::Stop, objc2_foundation::NSRect)> =
            vec![(ebrowser_core::key_ring::Stop::NewTab, rect(8.0, today_top, width - 16.0, ROW_HEIGHT))];
        for r in self.ivars().sidebar_rows.borrow().planned.iter() {
            let x = r.row.depth as f64 * INDENT;
            ring_rows.push((ebrowser_core::key_ring::Stop::Item(r.row.id), rect(x, r.top, width - x, ROW_HEIGHT)));
        }
        self.set_key_ring_stops(&tiles, ring_rows);
        self.reload_dock(&p);
    }

    /// Lays out one Pinned or Today row as data: where it sits and where a drop lands.
    fn plan_row(&self, row: SidebarRow, y: f64, planned: &mut Vec<PlannedRow>, places: &mut Places) -> f64 {
        let place = self.with_doc(|d| places.of(d, row.id));
        if let Some((parent, index)) = place {
            self.ivars().drag.layout.borrow_mut().rows.push(HitRow { item: row.id, parent, index, depth: row.depth, top: y, height: ROW_HEIGHT });
        }
        planned.push(PlannedRow { row, top: y });
        y + ROW_HEIGHT
    }

    /// Makes the views of the rows in or near the visible part of the list, and drops those
    /// far from it. Called after a reload and as the list scrolls.
    pub(crate) fn fill_sidebar_rows(&self) {
        let Some(list) = self.ivars().sidebar_list.borrow().clone() else { return };
        let Some(scroll) = self.ivars().sidebar_scroll.borrow().clone() else { return };
        // The list is flipped, and so is the clip view showing it: y counts down from its top.
        let shown = scroll.contentView().bounds();
        let (top, h) = (shown.origin.y, shown.size.height.max(ROW_HEIGHT));
        let (make_from, make_to) = (top - MADE_BEYOND * h, top + (1.0 + MADE_BEYOND) * h);
        let (keep_from, keep_to) = (top - KEPT_BEYOND * h, top + (1.0 + KEPT_BEYOND) * h);
        let wanted: Vec<usize> = {
            let mut rows = self.ivars().sidebar_rows.borrow_mut();
            let SidebarRows { planned, built } = &mut *rows;
            built.retain(|i, views| {
                let keep = planned.get(*i).is_some_and(|r| r.top + ROW_HEIGHT >= keep_from && r.top <= keep_to);
                if !keep {
                    for v in views.iter() {
                        v.removeFromSuperview();
                    }
                }
                keep
            });
            let first = planned.partition_point(|r| r.top + ROW_HEIGHT < make_from);
            (first..planned.len()).take_while(|i| planned[*i].top <= make_to).filter(|i| !built.contains_key(i)).collect()
        };
        if wanted.is_empty() {
            return;
        }
        let p = self.palette();
        let width = list.frame().size.width;
        let selected = self.ivars().selected.get();
        for i in wanted {
            let Some((row, top)) = self.ivars().sidebar_rows.borrow().planned.get(i).map(|r| (r.row.clone(), r.top)) else { continue };
            let views = self.add_row(&list, &p, &row, top, width, selected);
            self.ivars().sidebar_rows.borrow_mut().built.insert(i, views);
        }
        // A row made while it is dragged is faded, as it was when the drag began.
        self.dim_dragged_row();
    }

    /// The views of one row, added to `list`; returned so the row can be dropped again.
    fn add_row(
        &self,
        list: &FlippedView,
        p: &SidebarPalette,
        row: &SidebarRow,
        y: f64,
        width: f64,
        selected: Option<Id>,
    ) -> Vec<Retained<objc2_app_kit::NSView>> {
        if row.kind == RowKind::Split {
            return self.add_split_row(list, p, row, y, width, selected);
        }
        let mtm = self.mtm();
        let mut views: Vec<Retained<objc2_app_kit::NSView>> = Vec::new();
        let x = row.depth as f64 * INDENT;
        let frame = rect(x, y, width - x, ROW_HEIGHT);
        let (title, opened) = self.with_doc(|d| (d.item(row.id).map(|i| i.display_title()).unwrap_or_default(), d.tab_for_row(row.id)));
        let is_selected = selected.is_some() && opened == selected;
        // A tab picked with ⌘/⇧-click draws as the tab shown does (Arc).
        if is_selected || (row.kind == RowKind::Tab && self.is_picked(row.id)) {
            let fill = fill_box(mtm, frame, Some(p.selected_fill), 8.0);
            list.addSubview(&fill);
            views.push(fill.into_super());
        }
        // A Tidy Tabs group's header, as Arc draws it: its name, semibold, in the space header's tone.
        let is_group = matches!(row.kind, RowKind::Folder { .. }) && self.with_doc(|d| d.item(row.id).is_some_and(|i| i.is_tab_group()));
        if is_group {
            let semibold = NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold });
            let name = if title.is_empty() { "Untitled".to_string() } else { title.clone() };
            let button = drag_button(mtm, &name, None, p.text_secondary, &semibold, self.as_any(), sel!(rowClicked:));
            button.setFrame(rect(frame.origin.x + 8.0, y, frame.size.width - 16.0, ROW_HEIGHT));
            ui::mark_control(&button, &RowTarget::Item(row.id).mark());
            unsafe { button.setMenu(Some(&self.row_menu(row.id))) };
            list.addSubview(&button);
            views.push(button.into_super().into_super());
            return views;
        }
        let icon = match row.kind {
            RowKind::Tab => "globe",
            RowKind::Split => "rectangle.split.2x1",
            RowKind::Folder { expanded: true } => "chevron.down",
            RowKind::Folder { expanded: false } => "chevron.right",
        };
        let font = if is_selected { NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold }) } else { NSFont::systemFontOfSize(13.0) };
        // Arc 1.171: a muted tab's speaker between its favicon and its title (Cra's soundButton);
        // two em spaces keep its room in the title.
        let muted = row.kind == RowKind::Tab && self.with_doc(|d| d.item(row.id).and_then(|i| i.tab()).is_some_and(|t| t.muted));
        let shown_title = if muted { format!(" \u{2003}\u{2003}{title}") } else { format!(" {title}") };
        let button = drag_button(mtm, &shown_title, Some(icon), p.text_primary, &font, self.as_any(), sel!(rowClicked:));
        if row.kind == RowKind::Tab
            && let Some((image, ink)) = self.row_favicon(row.id, p.is_dark, 16.0) {
                crate::ui::set_favicon(&button, &image, ink.as_deref());
            }
        if row.kind == RowKind::Tab {
            button.setAlphaValue(self.row_fade(row.id, is_selected));
        }
        // A folder's glyph: a view of its own over the button, which keeps the room for it.
        let glyph = if let RowKind::Folder { expanded } = row.kind {
            let room = objc2_app_kit::NSImage::initWithSize(<objc2_app_kit::NSImage as objc2::AnyThread>::alloc(), objc2_foundation::NSSize::new(GLYPH_ROOM, 16.0));
            crate::ui::set_favicon(&button, &room, None);
            // As it was last drawn, so a folder that opened or closed since turns to its new state.
            let before = self.ivars().folder_glyphs.borrow_mut().insert(row.id, expanded);
            let glyph = crate::folder_glyph::FolderGlyph::new(mtm, rect(frame.origin.x + 8.0, y + (ROW_HEIGHT - GLYPH_ROOM) / 2.0, GLYPH_ROOM, GLYPH_ROOM), before.unwrap_or(expanded));
            self.paint_folder_glyph(&glyph, row.id, p);
            self.ivars().folder_glyph_views.borrow_mut().insert(row.id, glyph.clone());
            Some((glyph, expanded, before.is_some_and(|b| b != expanded)))
        } else {
            None
        };
        button.setFrame(rect(frame.origin.x + 8.0, y, frame.size.width - 16.0, ROW_HEIGHT));
        ui::mark_control(&button, &RowTarget::Item(row.id).mark());
        unsafe { button.setMenu(Some(&self.row_menu(row.id))) };
        list.addSubview(&button);
        views.push(button.into_super().into_super());
        if let Some((glyph, expanded, turns)) = glyph {
            list.addSubview(&glyph);
            if turns {
                glyph.show(expanded, true);
            }
            views.push(glyph.into_super());
        }
        if muted && let Some(image) = ui::symbol("speaker.slash") {
            let config = objc2_app_kit::NSImageSymbolConfiguration::configurationWithPointSize_weight(13.0, unsafe { objc2_app_kit::NSFontWeightRegular });
            let image = image.imageWithSymbolConfiguration(&config).unwrap_or(image);
            let speaker = unsafe { objc2_app_kit::NSButton::buttonWithImage_target_action(&image, Some(self.as_any()), Some(sel!(unmuteRow:)), mtm) };
            speaker.setBordered(false);
            speaker.setContentTintColor(Some(&ui::ns_color(p.text_secondary)));
            speaker.setToolTip(Some(&objc2_foundation::NSString::from_str("Unmute Tab")));
            objc2_app_kit::NSAccessibility::setAccessibilityLabel(&*speaker, Some(&objc2_foundation::NSString::from_str("Unmute Tab")));
            ui::mark_control(&speaker, &row.id.to_string());
            speaker.setFrame(rect(frame.origin.x + 8.0 + 16.0 + 5.0, y + (ROW_HEIGHT - 20.0) / 2.0, 20.0, 20.0));
            list.addSubview(&speaker);
            views.push(speaker.into_super().into_super());
        }
        views
    }

    /// A split's row, as Arc draws it: one cell per pane side by side, each with its page's icon
    /// and title. A click on a cell shows that pane; a cell dragged out leaves the split.
    fn add_split_row(
        &self,
        list: &FlippedView,
        p: &SidebarPalette,
        row: &SidebarRow,
        y: f64,
        width: f64,
        selected: Option<Id>,
    ) -> Vec<Retained<objc2_app_kit::NSView>> {
        let mtm = self.mtm();
        let mut views: Vec<Retained<objc2_app_kit::NSView>> = Vec::new();
        let x = row.depth as f64 * INDENT;
        let panes = self.with_doc(|d| d.item(row.id).map(|s| s.children.clone()).unwrap_or_default());
        let any_selected = selected.is_some_and(|s| panes.contains(&s));
        let frame = rect(x, y, width - x, ROW_HEIGHT);
        let ground = fill_box(mtm, frame, Some(if any_selected { p.selected_fill } else { p.hover_fill }), 8.0);
        list.addSubview(&ground);
        views.push(ground.into_super());
        let n = panes.len().max(1) as f64;
        let inner = frame.size.width - 8.0;
        let cell_w = (inner - 2.0 * (n - 1.0)) / n;
        for (i, pane) in panes.iter().enumerate() {
            // Each pane's own: its layouts make it the big one, its swaps start from it.
            let menu = self.split_row_menu(row.id, &panes, *pane);
            let cx = frame.origin.x + 4.0 + i as f64 * (cell_w + 2.0);
            let is_selected = selected == Some(*pane);
            if is_selected {
                let fill = fill_box(mtm, rect(cx, y + 3.0, cell_w, ROW_HEIGHT - 6.0), Some(p.selected_fill), 6.0);
                list.addSubview(&fill);
                views.push(fill.into_super());
            }
            let title = self.with_doc(|d| d.item(*pane).map(|i| i.display_title()).unwrap_or_default());
            let font = if is_selected { NSFont::systemFontOfSize_weight(12.0, unsafe { NSFontWeightSemibold }) } else { NSFont::systemFontOfSize(12.0) };
            let button = drag_button(mtm, &format!(" {title}"), Some("globe"), p.text_primary, &font, self.as_any(), sel!(rowClicked:));
            if let Some((image, ink)) = self.row_favicon(*pane, p.is_dark, 14.0) {
                crate::ui::set_favicon(&button, &image, ink.as_deref());
            }
            button.setAlphaValue(self.row_fade(*pane, is_selected));
            button.setFrame(rect(cx + 2.0, y, cell_w - 4.0, ROW_HEIGHT));
            ui::mark_control(&button, &RowTarget::Item(*pane).mark());
            unsafe { button.setMenu(Some(&menu)) };
            list.addSubview(&button);
            views.push(button.into_super().into_super());
        }
        views
    }

    /// A split row's menu: Arc's Separate All Tabs, Add Tab…, the flip, and each pane's
    /// "Separate from Split View".
    /// The split-wide items name the split's first pane, which finds the split.
    /// With Links ▸ "Stack panes in a split" on, a Layout section comes first (Cra's
    /// SplitLayoutPreset): each way the panes can sit, the split's own checked, `pane` the big
    /// one. Swap Panes or Swap With ▸ trade `pane`'s place with another's (SplitPaneSwap).
    fn split_row_menu(&self, split: Id, panes: &[Id], pane: Id) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        let target = self.as_any();
        let first = panes.first().map(Id::to_string).unwrap_or_default();
        let data = self.with_doc(|d| d.item(split).and_then(|s| s.split()).cloned()).unwrap_or_default();
        let vertical = data.orientation == ebrowser_core::sidebar::SplitOrientation::Vertical;
        let (stacking, grid) = {
            let s = self.ivars().settings.borrow();
            (s.split_stacks, s.split_grid)
        };
        if stacking && panes.len() >= 2 {
            self.add_layout_section(&menu, panes, pane, &data, grid);
        }
        ui::marked_item(mtm, &menu, "Separate All Tabs", sel!(separateAllRow:), target, &first);
        ui::marked_item(mtm, &menu, "Add Tab…", sel!(addTabToSplitRow:), target, &first);
        ui::marked_item(mtm, &menu, if vertical { "Convert to Horizontal Split View" } else { "Convert to Vertical Split View" }, sel!(flipSplitRow:), target, &first);
        self.add_swap_items(&menu, pane, panes);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        for pane in panes {
            let title = self.with_doc(|d| d.item(*pane).map(|i| i.display_title()).unwrap_or_default());
            let short: String = title.chars().take(30).collect();
            ui::marked_item(mtm, &menu, &format!("Separate “{short}” from Split View"), sel!(separatePaneRow:), target, &pane.to_string());
        }
        menu
    }

    /// Cra's SplitLayoutMenu section: a "Layout" heading, the split's presets with `pane` the big
    /// one, the one it shows checked, then a separator.
    fn add_layout_section(&self, menu: &NSMenu, panes: &[Id], pane: Id, data: &ebrowser_core::sidebar::SplitData, grid: bool) {
        use ebrowser_core::split_layouts::LayoutPreset;
        let mtm = self.mtm();
        let header = NSMenuItem::new(mtm);
        header.setTitle(&objc2_foundation::NSString::from_str("Layout"));
        header.setEnabled(false);
        menu.addItem(&header);
        let current = LayoutPreset::current(panes, data.orientation, data.stacks.as_ref(), true, grid);
        for preset in LayoutPreset::presets(panes.len()) {
            let item = ui::marked_item(mtm, menu, &preset.title(panes.len()), sel!(splitLayoutRow:), self.as_any(), &format!("{pane} {}", preset.id()));
            item.setIndentationLevel(1);
            if current == Some(preset) {
                item.setState(objc2_app_kit::NSControlStateValueOn);
            }
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
    }

    /// Cra's SplitPaneSwap entry: "Swap Panes" in a split of two, "Swap With ▸" the others in a
    /// bigger one.
    fn add_swap_items(&self, menu: &NSMenu, pane: Id, panes: &[Id]) {
        use ebrowser_core::split_layouts::{SwapEntry, swap_entry};
        let mtm = self.mtm();
        let title_of = |id: Id| -> String {
            let t: String = self.with_doc(|d| d.item(id).map(|i| i.display_title()).unwrap_or_default()).chars().take(30).collect();
            if t.is_empty() { "Untitled".to_string() } else { t }
        };
        match swap_entry(pane, panes) {
            Some(SwapEntry::Swap(other)) => {
                ui::marked_item(mtm, menu, "Swap Panes", sel!(swapPanesRow:), self.as_any(), &format!("{pane} {other}"));
            }
            Some(SwapEntry::SwapWith(others)) => {
                let sub = ui::submenu(mtm, menu, "Swap With");
                for other in others {
                    ui::marked_item(mtm, &sub, &title_of(other), sel!(swapPanesRow:), self.as_any(), &format!("{pane} {other}"));
                }
            }
            None => {}
        }
    }

    /// The Split View Options menu on a pane's bar (Cra's PaneToolbarView.splitMenu): the layouts
    /// with this pane the big one, Separate Tab from Split, the swap, Flip, Copy Link and Close
    /// this Split Pane. The pane has the focus by then, so the window's commands act on it.
    pub(crate) fn pane_bar_menu(&self, pane: Id) -> Option<Retained<NSMenu>> {
        let mtm = self.mtm();
        let (split, panes) = self.with_doc(|d| d.split_containing(pane).map(|s| (s.id, d.pane_tabs(pane))))?;
        let data = self.with_doc(|d| d.item(split).and_then(|s| s.split()).cloned()).unwrap_or_default();
        let (stacking, grid) = {
            let s = self.ivars().settings.borrow();
            (s.split_stacks, s.split_grid)
        };
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        if stacking && panes.len() >= 2 {
            self.add_layout_section(&menu, &panes, pane, &data, grid);
        }
        ui::marked_item(mtm, &menu, "Separate Tab from Split", sel!(separatePaneRow:), self.as_any(), &pane.to_string());
        self.add_swap_items(&menu, pane, &panes);
        ui::marked_item(mtm, &menu, "Flip Split View Orientation", sel!(flipSplitRow:), self.as_any(), &pane.to_string());
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        ui::marked_item(mtm, &menu, "Copy Link", sel!(copyURL:), self.as_any(), &pane.to_string());
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        ui::marked_item(mtm, &menu, "Close this Split Pane", sel!(closeSplitPane:), self.as_any(), &pane.to_string());
        Some(menu)
    }

    /// A tab's favicon and the ink a glyph is drawn in, or None while it has none; then its
    /// site's is fetched.
    pub(crate) fn row_favicon(&self, tab: Id, on_dark: bool, side: f64) -> Option<crate::favicons::RowIcon> {
        let (url, key) = self.with_doc(|d| d.item(tab).and_then(|i| i.tab()).map(|t| (t.url.clone(), t.icon_key().map(str::to_string))))?;
        let image = self.ivars().favicons.for_row(key.as_deref(), on_dark, side);
        if image.is_none() {
            self.want_site_icon(IconRow { url, icon_key: key, preset: false, visible: true, incognito: false });
        }
        image
    }

    /// Right-click on a row or tile.
    /// Move to Folder ▸ (Cra's moveToFolderItems): the folders of the tab's space, nested ones
    /// indented under their parent, ✓ on the one it's in, then New Folder with the tab in it.
    fn move_to_folder_items(&self, menu: &NSMenu, id: Id) {
        let mtm = self.mtm();
        let target = self.as_any();
        let (targets, current) = self.with_doc(|d| {
            let moving = d.split_containing(id).map_or(id, |s| s.id);
            let targets = d.space_of_item(moving).map(|s| d.folder_move_targets(s)).unwrap_or_default();
            (targets, d.item(moving).and_then(|i| i.parent_id))
        });
        let sub = ui::submenu(mtm, menu, "Move to Folder");
        for (folder, name, depth) in &targets {
            let row = ui::marked_item(mtm, &sub, name, sel!(moveRowToFolder:), target, &format!("{id} {folder}"));
            row.setIndentationLevel(*depth as isize);
            if current == Some(*folder) {
                row.setState(objc2_app_kit::NSControlStateValueOn);
            }
        }
        if !targets.is_empty() {
            sub.addItem(&NSMenuItem::separatorItem(mtm));
        }
        ui::marked_item(mtm, &sub, "New Folder", sel!(newFolderWithRow:), target, &id.to_string());
    }

    /// Move to Folder ▸ a folder: the tab goes last into it; the open tab stays in sight under it
    /// while it's closed (Cra's moveTabToFolder and peekOpenTabs).
    pub(crate) fn move_row_to_folder(&self, tab: Id, folder: Id) {
        let cards = self.ivars().settings.borrow().folder_cards;
        let moved = self.with_doc(|d| {
            let moving = d.split_containing(tab).map_or(tab, |s| s.id);
            let moved = d.move_tab_to_folder(tab, folder, cards);
            if moved {
                self.ivars().prefs.borrow_mut().peek_open_tabs(d, &[moving]);
            }
            moved
        });
        if moved {
            self.save();
            self.save_windows();
            self.reload_sidebar();
        }
    }

    /// Move to Folder ▸ New Folder: a folder at the top of Pinned with the tab in it, then its name.
    pub(crate) fn new_folder_with_row(&self, tab: Id) {
        let cards = self.ivars().settings.borrow().folder_cards;
        let folder = self.with_doc(|d| {
            let moving = d.split_containing(tab).map_or(tab, |s| s.id);
            let folder = d.create_folder_with(tab, "New Folder", cards)?;
            self.ivars().prefs.borrow_mut().peek_open_tabs(d, &[moving]);
            Some(folder)
        });
        let Some(folder) = folder else { return };
        self.save();
        self.save_windows();
        self.reload_sidebar();
        self.rename_folder(folder);
    }

    /// The space's tab rows, in the order the sidebar lists them.
    /// The tab and split rows in the list, top to bottom.
    pub(crate) fn listed_rows(&self) -> Vec<Id> {
        self.ivars().sidebar_rows.borrow().planned.iter().filter(|r| matches!(r.row.kind, RowKind::Tab | RowKind::Split)).map(|r| r.row.id).collect()
    }

    /// Scrolls the list so the row of `id` is in sight, a row's height of room around it.
    pub(crate) fn scroll_row_into_sight(&self, id: Id) {
        let top = self.ivars().sidebar_rows.borrow().planned.iter().find(|r| r.row.id == id).map(|r| r.top);
        let (Some(top), Some(list)) = (top, self.ivars().sidebar_list.borrow().clone()) else { return };
        let w = list.frame().size.width;
        list.scrollRectToVisible(crate::ui::rect(0.0, (top - ROW_HEIGHT).max(0.0), w, 3.0 * ROW_HEIGHT));
    }

    pub(crate) fn listed_tabs(&self) -> Vec<Id> {
        self.ivars().sidebar_rows.borrow().planned.iter().filter(|r| r.row.kind == RowKind::Tab).map(|r| r.row.id).collect()
    }

    fn row_menu(&self, id: Id) -> Retained<NSMenu> {
        if self.is_picked(id) {
            return self.picked_menu(id);
        }
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        let (is_tab, is_folder, pinned, favorite) = self.with_doc(|d| {
            let item = d.item(id);
            let favorite = matches!(d.root_container(id), Some(ebrowser_core::ContainerKind::Favorites { .. }));
            (
                item.is_some_and(|i| i.is_tab() || i.is_split()),
                item.is_some_and(|i| i.is_folder()),
                d.is_pinned(id),
                favorite,
            )
        });
        let mark = id.to_string();
        let target = self.as_any();
        let item = |menu: &NSMenu, title: &str, action| ui::marked_item(mtm, menu, title, action, target, &mark);
        if is_tab {
            if favorite {
                // Arc: Remove Favorite deletes it (to the Archive, a shared one for good; ⌘Z puts it
                // back, Cra #806); a space's own split goes to Pinned.
                let (split, shared) = self.with_doc(|d| (d.split_containing(id).is_some() || d.item(id).is_some_and(|i| i.is_split()), d.is_shared_favorite(id)));
                if split && !shared {
                    item(&menu, "Remove from Favorites", sel!(unfavoriteRow:));
                } else {
                    item(&menu, "Remove Favorite", sel!(removeFavoriteRow:));
                }
            } else {
                item(&menu, if pinned { "Unpin Tab" } else { "Pin Tab" }, sel!(togglePinRow:));
                item(&menu, "Add to Favorites", sel!(favoriteRow:));
            }
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            // Arc: "Add Split View" on the tab shown, "Open in Split View" on another.
            let shown = self.with_doc(|d| d.tab_for_row(id)) == self.ivars().selected.get();
            if shown {
                item(&menu, "Add Split View", sel!(addSplitView:));
            } else {
                item(&menu, "Open in Split View", sel!(openRowInSplit:));
            }
            if !favorite {
                self.move_to_folder_items(&menu, id);
            }
            item(&menu, "Unload Tab", sel!(unloadRow:));
            item(&menu, if pinned { "Close Tab" } else { "Archive Tab" }, sel!(closeRow:));
        }
        let is_group = self.with_doc(|d| d.item(id).is_some_and(|i| i.is_tab_group()));
        if is_group {
            item(&menu, "Rename Group…", sel!(renameRow:));
            // Arc's ✕ on a Tidy Tabs header: the group's tabs go to the Archive.
            item(&menu, "Close Group", sel!(deleteRow:));
        } else if is_folder {
            item(&menu, "Rename Folder…", sel!(renameRow:));
            item(&menu, "Change Icon…", sel!(changeRowIcon:));
            item(&menu, "Delete Folder", sel!(deleteRow:));
        }
        // A tab's own icon (Arc 1.17x opens the space's picker over a favorite or a tab's row);
        // Use Site Icon while it has one.
        let (plain_tab, custom) = self.with_doc(|d| {
            let t = d.item(id).and_then(|i| i.tab());
            (t.is_some(), t.is_some_and(|t| t.custom_icon_key.is_some()))
        });
        if plain_tab {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            item(&menu, "Change Icon…", sel!(changeRowIcon:));
            if custom {
                item(&menu, "Use Site Icon", sel!(resetRowIcon:));
            }
        }
        menu
    }

    /// The button of the row or favorite tile for `id`, in the sidebar's list.
    pub(crate) fn row_view(&self, id: Id) -> Option<Retained<objc2_app_kit::NSView>> {
        let list = self.ivars().sidebar_list.borrow().clone()?;
        let mark = RowTarget::Item(id).mark();
        list.subviews().to_vec().into_iter().find(|v| {
            v.downcast_ref::<objc2_app_kit::NSButton>().is_some_and(|b| b.action() == Some(sel!(rowClicked:)) && ui::mark_of(b).as_deref() == Some(mark.as_str()))
        })
    }

    /// Right-click on the space's name or its dock button.
    /// A space's menu: each item is marked with the space; a theme's tag is its preset (999: Auto).
    /// A space's menu, opened on `place` ("header" or "dock"): Change Space Icon… hangs its picker there.
    pub(crate) fn space_menu(&self, space: Id, place: &str) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        let mark = space.to_string();
        let target = self.as_any();
        ui::marked_item(mtm, &menu, "Rename Space…", sel!(renameSpaceAt:), target, &mark);
        ui::marked_item(mtm, &menu, "Change Space Icon…", sel!(changeSpaceIconAt:), target, &format!("{place}:{space}"));
        let themes = ui::submenu(mtm, &menu, "Theme");
        for (i, (name, _)) in ebrowser_core::SpaceTheme::presets().iter().enumerate() {
            ui::marked_item(mtm, &themes, name, sel!(setSpaceTheme:), target, &mark).setTag(i as isize);
        }
        ui::marked_item(mtm, &themes, "Auto (follows macOS)", sel!(setSpaceTheme:), target, &mark).setTag(999);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        ui::marked_item(mtm, &menu, "Delete Space…", sel!(deleteSpaceAt:), target, &mark);
        menu
    }

    /// The dock's button for `space`.
    pub(crate) fn dock_button(&self, space: Id) -> Option<Retained<objc2_app_kit::NSView>> {
        let dock = self.ivars().dock.borrow().clone()?;
        let mark = space.to_string();
        dock.subviews().to_vec().into_iter().find(|v| v.downcast_ref::<objc2_app_kit::NSControl>().is_some_and(|c| ui::mark_of(c).as_deref() == Some(mark.as_str())))
    }

    /// The dock: one button per space, the focused one marked, and + for a new space.
    fn reload_dock(&self, p: &SidebarPalette) {
        let mtm = self.mtm();
        let Some(dock) = self.ivars().dock.borrow().clone() else { return };
        for view in dock.subviews().iter() {
            view.removeFromSuperview();
        }
        let spaces: Vec<(Id, String)> = self.with_doc(|d| d.ordered_spaces().iter().map(|s| (s.id, dock_mark(s))).collect());
        // Its picture or symbol, where it has one, in place of the mark.
        let icons: Vec<(Id, Option<SpaceIconImage>)> = self.with_doc(|d| d.ordered_spaces().iter().map(|s| (s.id, SpaceIconImage::of(s))).collect());
        let focused = self.ivars().space.get();
        let size = 28.0;
        let width = dock.frame().size.width;
        let total = (spaces.len() + 1) as f64 * (size + 4.0);
        let mut x = ((width - total) / 2.0).max(0.0);
        for (id, mark) in &spaces {
            let frame = rect(x, 4.0, size, size);
            if Some(*id) == focused {
                dock.addSubview(&fill_box(mtm, frame, Some(p.selected_fill), 8.0));
            }
            let font = NSFont::systemFontOfSize(if mark == "•" { 18.0 } else { 15.0 });
            let colour = if Some(*id) == focused { p.text_primary } else { p.text_secondary };
            let b = row_button(mtm, mark, None, colour, &font, self.as_any(), sel!(spaceClicked:));
            b.setAlignment(objc2_app_kit::NSTextAlignment::Center);
            match icons.iter().find(|(i, _)| i == id).and_then(|(_, icon)| icon.as_ref()) {
                Some(SpaceIconImage::Symbol(name)) => {
                    if let Some(image) = ui::space_symbol(name, 13.0, unsafe { objc2_app_kit::NSFontWeightMedium }) {
                        b.setImage(Some(&image));
                        b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
                        b.setContentTintColor(Some(&ui::ns_color(colour)));
                    }
                }
                Some(SpaceIconImage::Picture(data)) => {
                    // A quarter larger than a symbol, about what an emoji covers (Cra).
                    if let Some(image) = ui::space_picture(data, 16.0) {
                        b.setImage(Some(&image));
                        b.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
                    }
                }
                None => {}
            }
            b.setFrame(frame);
            ui::mark_control(&b, &id.to_string());
            let title = self.with_doc(|d| d.space(*id).map(|s| s.title.clone())).unwrap_or_default();
            b.setToolTip(Some(&NSString::from_str(&title)));
            unsafe { b.setMenu(Some(&self.space_menu(*id, "dock"))) };
            dock.addSubview(&b);
            x += size + 4.0;
        }
        let font = NSFont::systemFontOfSize(13.0);
        let add = row_button(mtm, "", Some("plus"), p.text_secondary, &font, self.as_any(), sel!(newSpace:));
        add.setFrame(rect(x, 4.0, size, size));
        add.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
        add.setToolTip(Some(&NSString::from_str("New Space")));
        dock.addSubview(&add);
    }

    /// The window takes the palette: gradient, material and the sidebar's light or dark controls.
    fn apply_palette(&self, p: &SidebarPalette) {
        if let Some(g) = self.ivars().gradient.borrow().as_ref() {
            g.set_colors(p.samples());
        }
        // A see-through theme shows the material: light or dark as the theme says.
        let material_dark = if p.see_through { !p.light_material } else { p.is_dark };
        if let Some(m) = self.ivars().material.borrow().as_ref() {
            m.setAppearance(ui::appearance(material_dark).as_deref());
        }
        if let Some(s) = self.ivars().sidebar.borrow().as_ref() {
            s.setAppearance(ui::appearance(p.is_dark).as_deref());
        }
        if let Some(b) = self.ivars().address_box.borrow().as_ref() {
            b.setFillColor(&ui::ns_color(p.pill_fill));
        }
        if let Some(f) = self.ivars().address.borrow().as_ref() {
            f.setTextColor(Some(&ui::ns_color(p.text_primary)));
        }
    }

    pub(crate) fn as_any(&self) -> &AnyObject {
        let obj: &objc2::runtime::NSObject = self;
        obj
    }
}

impl AppDelegate {
    /// A folder's glyph in its colours with its icon, by Settings' More folder icons.
    fn paint_folder_glyph(&self, glyph: &crate::folder_glyph::FolderGlyph, id: Id, p: &SidebarPalette) {
        let more = self.ivars().settings.borrow().more_folder_icons;
        let (style, (pick, replaces)) = self.with_doc(|d| d.item(id).map(|f| (f.folder_icon, f.folder_icon_look(more))).unwrap_or((None, (None, false))));
        let (tint, fill, back) = folder_colours(p, style);
        // Alone, the icon takes the glyph's whole 16 pt square.
        let side = if replaces { crate::folder_glyph::SIDE } else { crate::folder_glyph::SIDE * 0.75 - 2.5 };
        let mark = pick.and_then(|pick| ui::folder_mark(&pick, side, &tint));
        glyph.colour(&tint, &fill, &back, mark.as_deref(), replaces);
        // Arc's dots: the closed folder keeps tabs in sight under it.
        let loaded = self.loaded_tabs_in_sight();
        let peeked = self.with_doc(|d| !d.tabs_in_sight(id, &self.ivars().prefs.borrow(), loaded.as_ref().map(|l| l as &dyn Fn(Id) -> bool)).is_empty());
        glyph.set_peeked(peeked);
    }

    /// A tab row's opacity: faded while its page isn't loaded and it isn't open, with Settings'
    /// "Fade pinned/Today tabs that aren't loaded" on for its section (Cra's UnloadedTabFade).
    fn row_fade(&self, tab: Id, selected: bool) -> f64 {
        let (fade_pinned, fade_today) = {
            let s = self.ivars().settings.borrow();
            (s.fade_unloaded_pinned_tabs, s.fade_unloaded_today_tabs)
        };
        if !fade_pinned && !fade_today {
            return 1.0;
        }
        let pinned = self.with_doc(|d| matches!(d.root_container(tab), Some(ebrowser_core::ContainerKind::Pinned { .. })));
        ebrowser_core::tab_sleep::fade_opacity(fade_pinned, fade_today, pinned, self.is_awake(tab), selected)
    }

    /// With Settings' "Show loaded tabs in closed folders" on, which tabs have a page: a closed
    /// folder keeps those in sight too. None while it is off (Arc).
    pub(crate) fn loaded_tabs_in_sight(&self) -> Option<impl Fn(Id) -> bool + use<>> {
        if !self.ivars().settings.borrow().show_loaded_tabs_in_closed_folders {
            return None;
        }
        let pages: std::collections::HashSet<Id> = self.ivars().pages.borrow().keys().copied().collect();
        Some(move |id: Id| pages.contains(&id))
    }

    /// Redraws a folder's glyph where it is: the sidebar waits while a picker hangs from the row.
    pub(crate) fn repaint_folder_glyph(&self, id: Id) {
        let Some(glyph) = self.ivars().folder_glyph_views.borrow().get(&id).cloned() else { return };
        self.paint_folder_glyph(&glyph, id, &self.palette());
    }
}

/// The room a folder's glyph takes on its row, its 16 pt icon in the middle.
const GLYPH_ROOM: f64 = 18.0;

/// Arc's folder glyph's colours: (outline, front, back). A white or black folder takes Cra's; Auto
/// follows the sidebar: on a dark one Cra's white at 85 % (outline) and 14 % (fill) flattened onto
/// it; on a light one a darker shade of it for the outline over a lighter front.
fn folder_colours(p: &SidebarPalette, style: Option<ebrowser_core::sidebar::FolderIconStyle>) -> (Retained<objc2_app_kit::NSColor>, Retained<objc2_app_kit::NSColor>, Retained<objc2_app_kit::NSColor>) {
    use ebrowser_core::palette::Rgba;
    use ebrowser_core::sidebar::FolderIconStyle;
    use objc2_app_kit::NSColor;
    let mix = |c: Rgba, to: f64, k: f64| Rgba { r: c.r + (to - c.r) * k, g: c.g + (to - c.g) * k, b: c.b + (to - c.b) * k, a: 1.0 };
    let g = p.ground;
    match style {
        Some(FolderIconStyle::White) => (NSColor::colorWithWhite_alpha(1.0, 0.92), NSColor::colorWithWhite_alpha(1.0, 0.22), NSColor::colorWithWhite_alpha(1.0, 0.22)),
        Some(FolderIconStyle::Black) => (NSColor::colorWithWhite_alpha(0.0, 0.8), NSColor::colorWithWhite_alpha(0.0, 0.12), NSColor::colorWithWhite_alpha(0.0, 0.12)),
        None if p.is_dark => {
            let fill = ui::ns_color(mix(g, 1.0, 0.14));
            (ui::ns_color(mix(g, 1.0, 0.85)), fill.clone(), fill)
        }
        None => (ui::ns_color(mix(g, 0.0, 0.55)), ui::ns_color(mix(g, 1.0, 0.7)), ui::ns_color(mix(g, 0.0, 0.1))),
    }
}

/// What a favorite's tile shows until favicons are fetched: its title's or host's first letter.
fn tile_mark(title: &str, url: Option<&str>) -> String {
    let host = url.and_then(ebrowser_core::url::host).map(|h| h.trim_start_matches("www.").to_string());
    let source = host.filter(|h| !h.is_empty()).unwrap_or_else(|| title.to_string());
    source.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "•".into())
}

/// A space's picture or symbol, owned, for a dock drawn after the document is let go.
enum SpaceIconImage {
    Picture(Vec<u8>),
    Symbol(String),
}

impl SpaceIconImage {
    fn of(space: &ebrowser_core::sidebar::Space) -> Option<SpaceIconImage> {
        match space.icon() {
            SpaceIcon::Picture(d) => Some(SpaceIconImage::Picture(d.to_vec())),
            SpaceIcon::Symbol(n) => Some(SpaceIconImage::Symbol(n.to_string())),
            SpaceIcon::Emoji(_) | SpaceIcon::None => None,
        }
    }
}

/// The space's name as the sidebar heads it: its emoji first, or room after its picture or symbol.
fn space_label(space: &ebrowser_core::sidebar::Space) -> String {
    match space.icon() {
        SpaceIcon::Emoji(e) => format!("{e}  {}", space.title),
        SpaceIcon::Picture(_) | SpaceIcon::Symbol(_) => format!(" {}", space.title),
        SpaceIcon::None => space.title.clone(),
    }
}

/// A space in the dock: its emoji, else a dot (Arc's dock marks spaces without an icon so).
fn dock_mark(space: &ebrowser_core::sidebar::Space) -> String {
    match space.icon() {
        SpaceIcon::Emoji(e) => e.to_string(),
        // Drawn as an image instead.
        SpaceIcon::Picture(_) | SpaceIcon::Symbol(_) => String::new(),
        SpaceIcon::None => "•".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_marks_name_their_row() {
        let id = Id::new();
        for target in [RowTarget::Item(id), RowTarget::NewTab] {
            assert_eq!(RowTarget::from_mark(&target.mark()), Some(target));
        }
        assert_eq!(RowTarget::from_mark("3"), None, "an old index is no row");
    }
}
