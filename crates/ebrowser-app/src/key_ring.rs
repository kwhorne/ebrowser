//! Arc's Reveal Current Tab (⌃Space) with the address in the sidebar: a ring the arrow keys walk
//! through the sidebar's rows (Cra's SidebarKeyRing, MainWindowController+KeyRing).

use std::cell::{Cell, RefCell};

use ebrowser_core::Id;
use ebrowser_core::key_ring::{self, Outcome, Stop};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker};
use objc2_app_kit::{NSBox, NSEvent, NSEventModifierFlags, NSResponder};
use objc2_foundation::{NSRect, NSString};

use crate::AppDelegate;
use crate::command_bar::BarMode;
use crate::ui;

#[derive(Default)]
pub struct KeyRingIvars {
    /// The ringed row while the ring is up.
    ring: Cell<Option<Stop>>,
    /// The stops as the sidebar drew them last, with their frames in the list.
    stops: RefCell<Vec<(Stop, NSRect)>>,
    view: RefCell<Option<Retained<NSBox>>>,
    /// What had the keys before: Esc gives them back.
    responder: RefCell<Option<Retained<NSResponder>>>,
}

impl AppDelegate {
    pub(crate) fn key_ring_shown(&self) -> bool {
        self.ivars().key_ring.ring.get().is_some()
    }

    /// The sidebar's stops, as `reload_sidebar` drew them: the favorites' tiles, then the rows and
    /// New Tab from the top down.
    pub(crate) fn set_key_ring_stops(&self, tiles: &[(Id, NSRect)], mut rows: Vec<(Stop, NSRect)>) {
        rows.sort_by(|a, b| a.1.origin.y.total_cmp(&b.1.origin.y));
        let mut all: Vec<(Stop, NSRect)> = tiles.iter().map(|(id, f)| (Stop::Item(*id), *f)).collect();
        for (stop, frame) in rows {
            if !all.iter().any(|(s, _)| *s == stop) {
                all.push((stop, frame));
            }
        }
        *self.ivars().key_ring.stops.borrow_mut() = all;
        self.draw_key_ring();
    }

    fn ring_stops(&self) -> Vec<Stop> {
        self.ivars().key_ring.stops.borrow().iter().map(|(s, _)| *s).collect()
    }

    /// ⌃Space: with the address in the sidebar and the sidebar docked, the ring on the open tab (a
    /// second ⌃Space ends it); else the tab revealed, as before.
    pub(crate) fn reveal_current_tab(&self) {
        if self.key_ring_shown() {
            self.end_key_ring(true);
            return;
        }
        let starts = key_ring::starts(!self.toolbar_shown(), self.sidebar_visible());
        if !starts || self.peek_is_open() || self.bar_is_open() {
            self.reveal_tab_in_sidebar();
            return;
        }
        // The tab's folders open and its row comes into sight; the Library closes.
        self.reveal_tab_in_sidebar();
        let open: Vec<Id> = self.ivars().selected.get().map(|t| {
            let split = self.with_doc(|d| d.split_containing(t).map(|s| s.id));
            std::iter::once(t).chain(split).collect()
        }).unwrap_or_default();
        let ring = key_ring::start(&self.ring_stops(), &open);
        let Some(window) = self.ivars().window.borrow().clone() else { return };
        *self.ivars().key_ring.responder.borrow_mut() = window.firstResponder();
        // The page lets go of the keys, as Arc's field takes them.
        window.makeFirstResponder(None);
        self.ivars().key_ring.ring.set(ring);
        self.draw_key_ring();
    }

    /// The ring ends; `focus_page`: the keys go back to what had them.
    pub(crate) fn end_key_ring(&self, focus_page: bool) {
        if self.ivars().key_ring.ring.take().is_none() {
            return;
        }
        self.draw_key_ring();
        let responder = self.ivars().key_ring.responder.borrow_mut().take();
        if focus_page
            && let Some(window) = self.ivars().window.borrow().clone() {
                window.makeFirstResponder(responder.as_deref());
            }
    }

    /// The ring in the space's ink round the ringed row, scrolled into sight; none without a ring.
    pub(crate) fn draw_key_ring(&self) {
        if let Some(old) = self.ivars().key_ring.view.borrow_mut().take() {
            old.removeFromSuperview();
        }
        let Some(stop) = self.ivars().key_ring.ring.get() else { return };
        let Some(frame) = self.ivars().key_ring.stops.borrow().iter().find(|(s, _)| *s == stop).map(|(_, f)| *f) else { return };
        let Some(list) = self.ivars().sidebar_list.borrow().clone() else { return };
        let p = self.palette();
        let tile = frame.size.height > crate::sidebar::ROW_HEIGHT;
        let ring = ui::fill_box(self.mtm(), frame, None, if tile { 10.0 } else { 8.0 });
        ring.setBorderWidth(2.0);
        ring.setBorderColor(&ui::ns_color(p.text_primary));
        objc2_app_kit::NSAccessibility::setAccessibilityLabel(&*ring, Some(&NSString::from_str("Key ring")));
        list.addSubview(&ring);
        list.scrollRectToVisible(frame);
        *self.ivars().key_ring.view.borrow_mut() = Some(ring);
    }

    /// A key while the ring is up: true when the ring used it.
    pub(crate) fn key_ring_key(&self, event: &NSEvent) -> bool {
        if !self.key_ring_shown() {
            return false;
        }
        let flags = event.modifierFlags();
        // ⌃Space again ends it, the keys back where they were.
        if event.keyCode() == 49 && flags.contains(NSEventModifierFlags::Control) {
            self.end_key_ring(true);
            return true;
        }
        let chars = event.characters().map(|s| s.to_string());
        let key = key_ring::key(event.keyCode(), chars.as_deref(), flags.contains(NSEventModifierFlags::Command), flags.contains(NSEventModifierFlags::Control));
        match key_ring::outcome(key, self.ivars().key_ring.ring.get(), &self.ring_stops()) {
            Outcome::Ring(stop) => {
                self.ivars().key_ring.ring.set(stop);
                self.draw_key_ring();
                true
            }
            Outcome::Choose(stop) => {
                self.end_key_ring(false);
                match stop {
                    Stop::NewTab => self.open_command_bar(BarMode::NewTab),
                    Stop::Item(id) => {
                        self.ivars().picks.borrow_mut().clear(Some(id));
                        self.open_row(id);
                    }
                }
                true
            }
            Outcome::End => {
                self.end_key_ring(true);
                true
            }
            Outcome::Type(text) => {
                // The command bar under the field, with what was typed (Arc's field takes it).
                self.end_key_ring(false);
                self.open_command_bar(BarMode::CurrentTab);
                self.type_in_command_bar(&text);
                true
            }
            Outcome::Keep => true,
            Outcome::Pass => {
                self.end_key_ring(true);
                false
            }
        }
    }

    /// A click anywhere ends the ring, the click doing what it does.
    pub(crate) fn watch_key_ring_clicks(&self) {
        use objc2_app_kit::NSEventMask;
        let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            if let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate) {
                app.end_key_ring(false);
            }
            event.as_ptr()
        });
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown, &block)
        };
        std::mem::forget(monitor);
    }
}
