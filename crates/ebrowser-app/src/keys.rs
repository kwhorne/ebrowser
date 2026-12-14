//! Cra's keyed commands that had no menu item here (Next Tab ⌥⌘↓, ⌘1–⌘9, zoom, Stop…), the
//! second keys some commands have, and who gets a shortcut's keys while a page has the keyboard
//! (Cra's ShortcutPriority, UseBothPresses, cycleTab, shortcutTabs, zoom steps).
//!
//! A local key monitor sees each press before it reaches the page. A press of a command's key
//! that ebrowser takes first (Prefer ebrowser, or Use Both's second press) runs the command
//! there. One the page gets first is reported back by a script in the page's isolated world: the
//! page kept it (`defaultPrevented`) or left it. A left press of a key the menu holds goes on to
//! the menu as WebKit always sends it; a left press of a second key, which no menu item holds,
//! runs here.

use crate::AppDelegate;
use ebrowser_core::Id;
use ebrowser_core::key_bindings::{self as kb, KeyChord, ShortcutPriority, UseBothPresses};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSEvent, NSView};
use objc2_foundation::{NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{WKContentWorld, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebView};
use std::cell::RefCell;

/// The page script's message handler.
pub(crate) const HANDLER: &str = "ebrowserKeys";

/// In every frame, in ebrowser's own world: each press with ⌘, ⌃ or ⌥ (or a function key), and
/// once the page is done with it, whether the page kept it.
const SCRIPT: &str = r#"(() => {
  addEventListener('keydown', e => {
    const esc = e.key === 'Escape' && !(e.metaKey || e.ctrlKey || e.altKey || e.shiftKey);
    if (!esc && !(e.metaKey || e.ctrlKey || e.altKey) && !/^F\d+$/.test(e.key)) return;
    setTimeout(() => {
      try {
        webkit.messageHandlers.ebrowserKeys.postMessage({ kept: e.defaultPrevented, esc, meta: e.metaKey, ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey });
      } catch (_) {}
    }, 0);
  }, true);
})()"#;

pub(crate) fn key_script(mtm: MainThreadMarker) -> Retained<WKUserScript> {
    let world = unsafe { WKContentWorld::defaultClientWorld(mtm) };
    unsafe {
        WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            WKUserScript::alloc(mtm),
            &NSString::from_str(SCRIPT),
            WKUserScriptInjectionTime::AtDocumentStart,
            false,
            &world,
        )
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBKeyReporter"]
    pub(crate) struct KeyReporter;

    unsafe impl NSObjectProtocol for KeyReporter {}

    unsafe impl WKScriptMessageHandler for KeyReporter {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            let body = unsafe { message.body() };
            let field = |name: &str| -> bool {
                let Some(dict) = body.downcast_ref::<objc2_foundation::NSDictionary>() else { return false };
                let value = dict.objectForKey(&NSString::from_str(name));
                value.and_then(|v| v.downcast::<objc2_foundation::NSNumber>().ok()).is_some_and(|n| n.boolValue())
            };
            let mut mods = 0;
            for (name, bit) in [("meta", kb::COMMAND), ("ctrl", kb::CONTROL), ("alt", kb::OPTION), ("shift", kb::SHIFT)] {
                if field(name) {
                    mods |= bit;
                }
            }
            if let Some(app) = crate::little::app_delegate(self.mtm()) {
                if field("esc") {
                    app.peek_escape_answered(field("kept"));
                } else {
                    app.page_answered(mods, field("kept"));
                }
            }
        }
    }
);

impl KeyReporter {
    pub(crate) fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

/// A press handed to the page, waiting for its answer.
struct Pending {
    action: String,
    /// The menu item holds this key: WebKit hands a press the page left to the menu itself.
    on_menu: bool,
    modifiers: u64,
    at: f64,
}

#[derive(Default)]
pub(crate) struct KeyState {
    use_both: RefCell<UseBothPresses>,
    pending: RefCell<Option<Pending>>,
}

/// Seconds on a steady clock.
pub(crate) fn now() -> f64 {
    objc2_foundation::NSProcessInfo::processInfo().systemUptime()
}

/// Chrome's zoom steps, as Cra's zoomStep takes them.
const ZOOM_STEPS: [f64; 17] = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0];

/// The next step from `current`, up or down; None at the end.
pub(crate) fn zoom_step(current: f64, up: bool) -> Option<f64> {
    if up {
        ZOOM_STEPS.iter().copied().find(|s| *s > current + 0.001)
    } else {
        ZOOM_STEPS.iter().rev().copied().find(|s| *s < current - 0.001)
    }
}

/// The keys a command has besides its menu item's (Cra's defaults).
pub(crate) fn second_keys(id: &str) -> Vec<KeyChord> {
    let cs = kb::COMMAND | kb::SHIFT;
    match id {
        "nextTab" => vec![KeyChord::new("]", cs)],
        "previousTab" => vec![KeyChord::new("[", cs)],
        "zoomIn" => vec![KeyChord::new("=", cs)],
        _ => Vec::new(),
    }
}

impl AppDelegate {
    /// The page in front: a Little Window's, the Peek's, else the tab's.
    pub(crate) fn front_page(&self) -> Option<Retained<WKWebView>> {
        let little = self.key_little().and_then(|i| self.ivars().little.windows.borrow().get(i).and_then(|l| l.page.clone()));
        little.or_else(|| self.peek_page()).or_else(|| self.selected_page())
    }

    /// The tabs ⌘1–⌘9, Next Tab and Previous Tab go through: the focused space's favorites, then
    /// its rows in sight, top to bottom (Cra's shortcutTabs). `one_per_split`: a split counts once,
    /// as its focused pane.
    pub(crate) fn shortcut_tabs(&self, one_per_split: bool) -> Vec<Id> {
        let Some(space) = self.ivars().space.get() else { return Vec::new() };
        let rows = self.listed_rows();
        self.with_doc(|d| {
            let mut out: Vec<Id> = Vec::new();
            let add = |d: &ebrowser_core::SidebarDocument, id: Id, out: &mut Vec<Id>| {
                let Some(item) = d.item(id) else { return };
                if item.is_tab() {
                    out.push(id);
                } else if item.is_split() {
                    if one_per_split {
                        out.extend(d.tab_for_row(id));
                    } else {
                        out.extend(item.children.iter().copied().filter(|c| d.item(*c).is_some_and(|i| i.is_tab())));
                    }
                }
            };
            if let Some(s) = d.space(space) {
                for c in d.item(s.favorites_container_id).map(|f| f.children.clone()).unwrap_or_default() {
                    add(d, c, &mut out);
                }
            }
            for id in rows {
                add(d, id, &mut out);
            }
            let mut seen = std::collections::HashSet::new();
            out.retain(|id| seen.insert(*id));
            out
        })
    }

    /// Next Tab and Previous Tab: the tab `delta` on in the list, round from the end.
    pub(crate) fn cycle_tab(&self, delta: isize) {
        let tabs = self.shortcut_tabs(false);
        if tabs.is_empty() {
            return;
        }
        let n = tabs.len() as isize;
        let index = self.ivars().selected.get().and_then(|s| tabs.iter().position(|t| *t == s)).map_or(if delta > 0 { -1 } else { 0 }, |i| i as isize);
        self.select(tabs[(index + delta).rem_euclid(n) as usize]);
    }

    /// ⌘1–⌘8: that item in the sidebar, a split counting once; ⌘9 the last, as in Chrome and Arc.
    pub(crate) fn select_item(&self, n: usize) {
        let tabs = self.shortcut_tabs(true);
        let pick = if n >= 9 { tabs.last() } else { tabs.get(n.saturating_sub(1)) };
        if let Some(id) = pick.copied() {
            self.select(id);
        }
    }

    /// Next Recent Tab (⌃⇥) and Previous Recent Tab (⌃⇧⇥): Arc's tab switcher.
    pub(crate) fn recent_tab(&self, forward: bool) {
        self.cycle_recent_tabs(forward, false);
    }

    /// Zoom In, Zoom Out (Chrome's steps) and Actual Size, with Arc's toast naming the zoom.
    pub(crate) fn zoom_page(&self, up: Option<bool>) {
        let Some(page) = self.front_page() else { return };
        let current = unsafe { page.pageZoom() };
        let next = match up {
            Some(up) => zoom_step(current, up),
            None => Some(1.0),
        };
        if let Some(z) = next {
            unsafe { page.setPageZoom(z) };
            self.show_toast(&format!("{}%", (z * 100.0).round() as i64), None);
        }
    }

    pub(crate) fn copy_url_markdown(&self) {
        let Some(page) = self.front_page() else { return };
        let Some(url) = unsafe { page.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).filter(|u| !u.is_empty()) else { return };
        let title = unsafe { page.title() }.map(|t| t.to_string()).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| url.clone());
        let title = title.replace('[', "\\[").replace(']', "\\]");
        crate::ui::copy_text(&format!("[{title}]({url})"));
    }

    /// The command holding `chord`, by its id: whether its menu item holds that key, and the item.
    fn command_for(&self, chord: &KeyChord) -> Option<(String, bool, Retained<objc2_app_kit::NSMenuItem>)> {
        let actions = self.ivars().shortcuts.actions.borrow();
        let bindings = self.ivars().shortcuts.bindings.borrow();
        actions.iter().find_map(|a| {
            let chords = bindings.chords(&a.id, &a.defaults);
            let i = chords.iter().position(|c| c == chord)?;
            Some((a.id.clone(), i == 0, a.item.clone()))
        })
    }

    /// Runs a command's menu item as the menu bar would: only if it is enabled now.
    fn perform_item(&self, item: &objc2_app_kit::NSMenuItem) -> bool {
        if let Some(menu) = unsafe { item.menu() } {
            menu.update();
        }
        if !item.isEnabled() || item.isHidden() {
            return false;
        }
        let Some(action) = item.action() else { return false };
        let target = item.target();
        let app = NSApplication::sharedApplication(self.mtm());
        unsafe { app.sendAction_to_from(action, target.as_deref(), Some(item)) }
    }

    /// Whether the page has the keyboard in `event`'s window.
    fn page_has_keys(&self, event: &NSEvent) -> bool {
        let Some(window) = event.window(self.mtm()) else { return false };
        let Some(responder) = window.firstResponder() else { return false };
        let mut view: Option<Retained<NSView>> = responder.downcast::<NSView>().ok();
        while let Some(v) = view {
            if v.isKindOfClass(<WKWebView as objc2::ClassType>::class()) {
                return true;
            }
            view = unsafe { v.superview() };
        }
        false
    }

    /// The monitor's part: true when ebrowser used the press up.
    pub(crate) fn command_key(&self, event: &NSEvent) -> bool {
        if self.ivars().shortcuts.recording.borrow().is_some() || self.settings_is_key() {
            return false;
        }
        let mods = (event.modifierFlags().0 as u64) & (kb::SHIFT | kb::CONTROL | kb::OPTION | kb::COMMAND);
        let Some(chars) = event.charactersIgnoringModifiers().map(|s| s.to_string()) else { return false };
        let chord = kb::press_chord(&chars, event.keyCode(), mods);
        if !kb::is_recordable(&chord.key, chord.modifiers) {
            return false;
        }
        let Some((action, on_menu, item)) = self.command_for(&chord) else { return false };
        if !self.page_has_keys(event) {
            // A key the menu holds goes to the menu as ever; a second key runs here.
            return !on_menu && self.perform_item(&item);
        }
        let priority = self.ivars().shortcuts.bindings.borrow().priority(&action);
        let takes = match priority {
            ShortcutPriority::UseBoth => self.ivars().keys.use_both.borrow_mut().before_page(&action, now(), event.isARepeat()),
            p => p.takes_before_page(false),
        };
        if takes {
            return self.perform_item(&item);
        }
        if priority == ShortcutPriority::UseBoth || !on_menu {
            *self.ivars().keys.pending.borrow_mut() = Some(Pending { action, on_menu, modifiers: chord.modifiers, at: now() });
            self.answer_later();
        }
        false
    }

    /// A page that never answers (no script in it yet, a page that doesn't run scripts) counts as
    /// having left the press.
    fn answer_later(&self) {
        let block = block2::RcBlock::new(|_: std::ptr::NonNull<objc2_foundation::NSTimer>| {
            if let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate) {
                let late = app.ivars().keys.pending.borrow().as_ref().is_some_and(|p| now() - p.at >= UseBothPresses::ANSWER_TIME);
                if late {
                    let mods = app.ivars().keys.pending.borrow().as_ref().map_or(0, |p| p.modifiers);
                    app.page_answered(mods, false);
                }
            }
        });
        unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(UseBothPresses::ANSWER_TIME + 0.05, false, &block) };
    }

    /// The page's answer for a press with `mods`: it kept it, or left it.
    pub(crate) fn page_answered(&self, mods: u64, kept: bool) {
        let pending = {
            let mut p = self.ivars().keys.pending.borrow_mut();
            match p.as_ref() {
                Some(w) if w.modifiers == mods && now() - w.at < 1.0 => p.take(),
                _ => None,
            }
        };
        let Some(p) = pending else { return };
        let priority = self.ivars().shortcuts.bindings.borrow().priority(&p.action);
        if kept {
            if priority == ShortcutPriority::UseBoth {
                self.ivars().keys.use_both.borrow_mut().page_kept(&p.action, now());
                let (name, keys) = {
                    let actions = self.ivars().shortcuts.actions.borrow();
                    let bindings = self.ivars().shortcuts.bindings.borrow();
                    let a = actions.iter().find(|a| a.id == p.action);
                    (
                        a.map(|a| a.name.trim_end_matches('…').to_string()).unwrap_or_default(),
                        a.and_then(|a| bindings.chords(&a.id, &a.defaults).first().map(KeyChord::display)).unwrap_or_default(),
                    )
                };
                self.show_toast(&format!("Press {keys} again to {name}"), None);
            }
        } else if !p.on_menu {
            let item = self.ivars().shortcuts.actions.borrow().iter().find(|a| a.id == p.action).map(|a| a.item.clone());
            if let Some(item) = item {
                self.perform_item(&item);
            }
        }
    }

    /// The monitor, for the app's life.
    pub(crate) fn watch_command_keys(&self) {
        let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let e = unsafe { event.as_ref() };
            if let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate) {
                // ⌃Space's ring has the keys while it is up.
                if app.key_ring_key(e) {
                    return std::ptr::null_mut();
                }
                // Esc over a Peek goes to its page first (Cra's PeekEscapePresses).
                if app.peek_escape_pressed(e) {
                    return std::ptr::null_mut();
                }
                if app.command_key(e) {
                    return std::ptr::null_mut();
                }
            }
            event.as_ptr()
        });
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(objc2_app_kit::NSEventMask::KeyDown, &block) };
        std::mem::forget(monitor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_goes_by_chromes_steps() {
        assert_eq!(zoom_step(1.0, true), Some(1.1));
        assert_eq!(zoom_step(1.0, false), Some(0.9));
        assert_eq!(zoom_step(1.05, true), Some(1.1));
        assert_eq!(zoom_step(5.0, true), None);
        assert_eq!(zoom_step(0.25, false), None);
    }
}
