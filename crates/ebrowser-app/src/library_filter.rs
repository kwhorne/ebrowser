//! Arc's Filter panel on Library ▸ Archived Tabs and Downloads (Arc 1.172.1, Cra's
//! LibraryFilterPanel): it takes the search row's place. The title ("Filter Archived Tabs", 15 pt
//! semibold) and a Done pill (59 × 36 pt); then each question (12.5 pt semibold, faded) over a
//! wrapping row of 33 pt chips, 6 pt apart, light until picked, dark with white text once picked.
//! Chips in one question widen the match; questions narrow each other; nothing picked shows all.

use crate::AppDelegate;
use crate::ui::{self, FlippedView, rect};
use ebrowser_core::library::{Closed, DEFAULT_PROFILE_KEY, LibraryPage, Place};
use ebrowser_core::palette::Rgba;
use objc2::DefinedClass;
use objc2::rc::Retained;
use objc2::sel;
use objc2_app_kit::{NSButton, NSFont, NSFontWeightMedium, NSFontWeightRegular, NSFontWeightSemibold};

const CHIP_HEIGHT: f64 = 33.0;
const CHIP_GAP: f64 = 6.0;
const LEADING: f64 = 12.0;
const TRAILING: f64 = 8.0;

struct Chip {
    key: String,
    label: String,
    on: bool,
}

fn ink(p: &ebrowser_core::palette::SidebarPalette, alpha: f64) -> Rgba {
    let base = if p.is_dark { 1.0 } else { 0.0 };
    Rgba { r: base, g: base, b: base, a: alpha }
}

impl AppDelegate {
    /// Arc's Filter panel up in the search row's place, or the search row back.
    pub(crate) fn set_library_filtering(&self, on: bool) {
        let page = self.library_page();
        let on = on && page.is_some_and(|p| p != LibraryPage::History);
        self.ivars().library.borrow_mut().filtering = on;
        let (root, search, list_top, old) = {
            let mut views = self.ivars().library_views.borrow_mut();
            let Some(v) = views.as_mut() else { return };
            for view in &v.search_row {
                view.setHidden(on);
            }
            (v.root.clone(), v.search.clone(), v.list_top, v.panel.take())
        };
        if let Some(old) = old {
            old.removeFromSuperview();
        }
        let mut top = list_top;
        if on {
            let panel = self.filter_panel(root.frame().size.width);
            root.addSubview(&panel);
            let f = panel.frame();
            top = f.origin.y + f.size.height + 8.0;
            if let Some(v) = self.ivars().library_views.borrow_mut().as_mut() {
                v.panel = Some(panel);
            }
        }
        if let Some(v) = self.ivars().library_views.borrow().as_ref() {
            let h = root.frame().size.height;
            let mut s = v.scroll.frame();
            s.origin.y = top;
            s.size.height = (h - top).max(0.0);
            v.scroll.setFrame(s);
            let mut e = v.empty.frame();
            e.origin.y = top + 60.0;
            v.empty.setFrame(e);
        }
        if !on && let Some(window) = self.ivars().window.borrow().clone() {
            window.makeFirstResponder(Some(&search));
        }
        self.reload_library();
    }

    pub(crate) fn library_filtering(&self) -> bool {
        self.ivars().library.borrow().filtering
    }

    fn filter_sections(&self, page: LibraryPage) -> (&'static str, Vec<(&'static str, Vec<Chip>)>) {
        let state = self.ivars().library.borrow();
        if page == LibraryPage::Archive {
            let f = &state.filter;
            let closed = vec![
                Chip { key: "auto".into(), label: "Auto-Closed".into(), on: f.closed.contains(&Closed::Auto) },
                Chip { key: "manual".into(), label: "Manually Closed".into(), on: f.closed.contains(&Closed::Manual) },
            ];
            let mut places = vec![Chip { key: "little".into(), label: "Little Window".into(), on: f.places.contains(&Place::LittleWindow) }];
            let spaces = self.with_doc(|d| d.ordered_spaces().iter().map(|s| (s.id, s.title.clone())).collect::<Vec<_>>());
            for (id, title) in spaces {
                places.push(Chip { key: format!("space:{id}"), label: title, on: f.places.contains(&Place::Space(id)) });
            }
            ("Filter Archived Tabs", vec![("How was the tab closed?", closed), ("Where was the tab?", places)])
        } else {
            let f = &state.download_filter;
            let mut chips = vec![Chip {
                key: format!("profile:{DEFAULT_PROFILE_KEY}"),
                label: self.with_doc(|d| d.profile_name(None)),
                on: f.profiles.contains(DEFAULT_PROFILE_KEY),
            }];
            let profiles = self.with_doc(|d| d.profile_list().iter().map(|p| (p.id.to_string(), p.name.clone())).collect::<Vec<_>>());
            for (id, name) in profiles {
                chips.push(Chip { key: format!("profile:{id}"), on: f.profiles.contains(&id), label: name });
            }
            ("Filter Downloads…", vec![("Profiles", chips)])
        }
    }

    fn filter_panel(&self, width: f64) -> Retained<FlippedView> {
        let mtm = self.mtm();
        let p = self.palette();
        let page = self.library_page().unwrap_or(LibraryPage::Archive);
        let (title, sections) = self.filter_sections(page);
        let top = crate::TITLEBAR_INSET + 34.0 - 10.0;
        let panel = FlippedView::new(mtm, rect(0.0, top, width, 100.0));
        let inner = width - LEADING - TRAILING;

        let heading = ui::label(mtm, title, &NSFont::systemFontOfSize_weight(15.0, unsafe { NSFontWeightSemibold }), &ui::ns_color(ink(&p, 0.78)));
        heading.sizeToFit();
        let hh = heading.frame().size.height;
        heading.setFrame(rect(LEADING, 10.0 + (36.0 - hh) / 2.0, inner - 59.0 - 8.0, hh));
        panel.addSubview(&heading);
        let done_frame = rect(LEADING + inner - 59.0, 10.0, 59.0, 36.0);
        panel.addSubview(&ui::fill_box(mtm, done_frame, Some(ink(&p, 0.06)), 12.0));
        let done = ui::row_button(mtm, "Done", None, ink(&p, 0.78), &NSFont::systemFontOfSize_weight(14.0, unsafe { NSFontWeightMedium }), self.as_any(), sel!(libraryFilterDone:));
        done.setFrame(done_frame);
        done.setAlignment(objc2_app_kit::NSTextAlignment::Center);
        panel.addSubview(&done);

        let mut y = 46.0;
        for (question, chips) in sections {
            let q = ui::label(mtm, question, &NSFont::systemFontOfSize_weight(12.5, unsafe { NSFontWeightSemibold }), &ui::ns_color(ink(&p, 0.55)));
            q.sizeToFit();
            let qh = q.frame().size.height;
            y += 16.0;
            q.setFrame(rect(LEADING, y, inner, qh));
            panel.addSubview(&q);
            y += qh + 7.0;
            let mut x = 0.0;
            for chip in chips {
                let weight = if chip.on { unsafe { NSFontWeightSemibold } } else { unsafe { NSFontWeightRegular } };
                let font = NSFont::systemFontOfSize_weight(14.0, weight);
                let text = if chip.on { if p.is_dark { Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 } } else { Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 } } } else { ink(&p, 0.7) };
                let measure = ui::label(mtm, &chip.label, &font, &ui::ns_color(text));
                measure.sizeToFit();
                let w = (measure.frame().size.width + 24.0).min(inner);
                if x > 0.0 && x + w > inner {
                    x = 0.0;
                    y += CHIP_HEIGHT + CHIP_GAP;
                }
                let frame = rect(LEADING + x, y, w, CHIP_HEIGHT);
                let fill = if chip.on { ink(&p, if p.is_dark { 0.85 } else { 0.68 }) } else { ink(&p, 0.05) };
                panel.addSubview(&ui::fill_box(mtm, frame, Some(fill), 10.0));
                let b: Retained<NSButton> = ui::row_button(mtm, &chip.label, None, text, &font, self.as_any(), sel!(libraryChipToggled:));
                b.setFrame(frame);
                b.setAlignment(objc2_app_kit::NSTextAlignment::Center);
                b.setState(if chip.on { objc2_app_kit::NSControlStateValueOn } else { objc2_app_kit::NSControlStateValueOff });
                ui::mark_control(&b, &chip.key);
                panel.addSubview(&b);
                x += w + CHIP_GAP;
            }
            y += CHIP_HEIGHT;
        }
        let mut f = panel.frame();
        f.size.height = y + 4.0;
        panel.setFrame(f);
        panel
    }

    /// A chip: its key says which.
    pub(crate) fn library_chip_toggled(&self, sender: &NSButton) {
        let Some(key) = ui::mark_of(sender) else { return };
        {
            let mut state = self.ivars().library.borrow_mut();
            match key.as_str() {
                "auto" => state.filter.toggle_closed(Closed::Auto),
                "manual" => state.filter.toggle_closed(Closed::Manual),
                "little" => state.filter.toggle_place(Place::LittleWindow),
                k => {
                    if let Some(id) = k.strip_prefix("space:").and_then(|s| s.parse().ok()) {
                        state.filter.toggle_place(Place::Space(id));
                    } else if let Some(profile) = k.strip_prefix("profile:") {
                        state.download_filter.toggle(profile);
                    }
                }
            }
        }
        self.set_library_filtering(true);
    }
}
