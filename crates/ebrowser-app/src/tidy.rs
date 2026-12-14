//! Tidy Tabs (Cra's TidyTabsService): the Today divider's Tidy sorts a space's loose Today tabs
//! under named groups, with the Mac's own Apple Intelligence model through swift/tidy_model.swift.
//! Tab titles go to the model on this Mac only.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_void};

use ebrowser_core::Id;
use ebrowser_core::tidy_tabs::{self, ExistingGroup, INSTRUCTIONS, Request, Tab, TidyUndo};
use objc2::DefinedClass;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSTextView};
use objc2_web_kit::WKWebView;

use crate::AppDelegate;

unsafe extern "C" {
    fn ebrowser_tidy_status() -> i32;
    fn ebrowser_tidy_context_size() -> i32;
    fn ebrowser_tidy_prompt_limit() -> i32;
    fn ebrowser_tidy_respond(
        instructions: *const c_char,
        prompt: *const c_char,
        response_tokens: i32,
        context: *mut c_void,
        callback: extern "C" fn(*mut c_void, i32, *const c_char),
    );
}

/// What Apple Intelligence says of its model (ebrowser_tidy_status).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelStatus {
    Available,
    Off,
    Preparing,
    NotEligible,
    Unavailable,
    NeedsNewerMacOS,
}

impl ModelStatus {
    pub fn now() -> ModelStatus {
        // A test copy can stand in a model that's there or not (EBROWSER_TEST_TIDY_MODEL), as Cra's CRA_TIDY_FAKE_MODEL.
        if let Ok(v) = std::env::var("EBROWSER_TEST_TIDY_MODEL") {
            return match v.as_str() {
                "off" => ModelStatus::Off,
                "preparing" => ModelStatus::Preparing,
                _ => ModelStatus::Available,
            };
        }
        match unsafe { ebrowser_tidy_status() } {
            0 => ModelStatus::Available,
            1 => ModelStatus::Off,
            2 => ModelStatus::Preparing,
            3 => ModelStatus::NotEligible,
            5 => ModelStatus::NeedsNewerMacOS,
            _ => ModelStatus::Unavailable,
        }
    }

    /// What Settings says under the switch.
    pub fn note(self) -> &'static str {
        match self {
            ModelStatus::Available => "Tidy in Today's divider sorts loose tabs into named groups, with Apple Intelligence on this Mac. Tab titles never leave it.",
            ModelStatus::Off => "Needs Apple Intelligence, which is off: System Settings ▸ Apple Intelligence & Siri.",
            ModelStatus::Preparing => "Needs Apple Intelligence's model, which macOS is still getting ready.",
            ModelStatus::NotEligible => "Needs Apple Intelligence, which this Mac doesn't offer apps.",
            ModelStatus::Unavailable => "Apple Intelligence's model isn't available right now.",
            ModelStatus::NeedsNewerMacOS => "Needs Apple Intelligence, from macOS 26.",
        }
    }
}

/// A test copy can answer with a fixed set of groups instead of the model (EBROWSER_TEST_TIDY_ANSWER:
/// one group name per tab, comma-separated, in the prompt's order).
fn test_answer(tabs: usize) -> Option<Vec<(usize, String)>> {
    let names = std::env::var("EBROWSER_TEST_TIDY_ANSWER").ok()?;
    Some(names.split(',').map(str::trim).enumerate().take(tabs).map(|(i, n)| (i, n.to_string())).collect())
}

#[derive(Default)]
pub struct TidyState {
    /// Per space: Today's tabs when Tidy last ran. Tidy comes back when a loose tab isn't one of them.
    tidied: RefCell<HashMap<Id, HashSet<Id>>>,
    /// Spaces whose Tidy waits for the model, with when it started (Core Animation's clock): the
    /// broom and the squiggle keep their beat when the sidebar is rebuilt.
    running: RefCell<HashMap<Id, f64>>,
    /// Spaces whose Tidy just ended, with when it started and ended: for Cra's ending, the wave
    /// flattening and the broom settling as the button fades.
    ending: RefCell<HashMap<Id, (f64, f64)>>,
    /// What ⌘Z takes back: the last tidy, until a tab closes or comes back. In memory only.
    last: RefCell<Option<TidyUndo>>,
}

/// True for the active element a page undoes typing in itself; "" is no such element.
const EDITING_PROBE: &str = r#"(() => {
  const e = document.activeElement;
  if (!e) return "";
  if (e.isContentEditable) return "edit";
  const t = e.tagName;
  if (t === "TEXTAREA" || t === "IFRAME" || t === "FRAME") return "edit";
  if (t === "INPUT") {
    const k = (e.type || "text").toLowerCase();
    return ["button", "checkbox", "radio", "submit", "reset", "image", "file", "color", "range", "hidden"].includes(k) ? "" : "edit";
  }
  return "";
})()"#;

fn is_command_z(event: &NSEvent) -> bool {
    let flags = event.modifierFlags() & NSEventModifierFlags::DeviceIndependentFlagsMask;
    flags == NSEventModifierFlags::Command && event.charactersIgnoringModifiers().is_some_and(|c| c.to_string() == "z")
}

/// What the model's callback carries back to the main thread.
struct Asked {
    space: Id,
    request: Request,
    retried: bool,
}

enum Outcome {
    Answer(Vec<(usize, String)>),
    TooLong,
    Failed,
}

extern "C" fn answered(context: *mut c_void, status: i32, json: *const c_char) {
    let asked = unsafe { Box::from_raw(context as *mut Asked) };
    let outcome = match status {
        0 => {
            let text = if json.is_null() { String::new() } else { unsafe { CStr::from_ptr(json) }.to_string_lossy().into_owned() };
            parse_answer(&text).map_or(Outcome::Failed, Outcome::Answer)
        }
        2 => Outcome::TooLong,
        _ => Outcome::Failed,
    };
    crate::work::on_main(move |app| app.tidy_answered(*asked, outcome));
}

/// {"assignments":[{"tab":0,"group":"Movies"},…]} as (tab, group) pairs.
fn parse_answer(text: &str) -> Option<Vec<(usize, String)>> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    let list = value.get("assignments")?.as_array()?;
    Some(
        list.iter()
            .filter_map(|a| {
                let tab = usize::try_from(a.get("tab")?.as_i64()?).ok()?;
                Some((tab, a.get("group")?.as_str()?.to_string()))
            })
            .collect(),
    )
}

impl AppDelegate {
    /// Whether the divider shows Tidy for `space` now (Cra's offers): the switch is on, the model is
    /// there, and Today has enough tabs with a loose one Tidy hasn't seen.
    pub(crate) fn offers_tidy(&self, space: Id) -> bool {
        if !self.ivars().settings.borrow().tidy_tabs {
            return false;
        }
        let (count, loose) = self.with_doc(|d| (d.today_tab_count(space), d.loose_today_tabs(space)));
        let tidied = self.ivars().tidy.tidied.borrow();
        tidy_tabs::offers(count, &loose, tidied.get(&space)) && ModelStatus::now() == ModelStatus::Available
    }

    /// ⌘Z on its way into the browser window (a local monitor), as in Arc (Cra's undoClosedTab):
    /// unless the keys are in a text field or a page's editable element, whose own undo it is, it
    /// takes the last tidy back, or else brings back the tab closed last (⇧⌘T's reopen).
    pub(crate) fn watch_undo(&self) {
        use objc2_app_kit::NSEventMask;
        let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let e = unsafe { event.as_ref() };
            if is_command_z(e)
                && let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate)
                && app.undo_arriving(e)
            {
                return std::ptr::null_mut();
            }
            event.as_ptr()
        });
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &block) };
        // Kept for the app's life.
        std::mem::forget(monitor);
    }

    /// True: the press is used up.
    fn undo_arriving(&self, event: &NSEvent) -> bool {
        let Some(window) = self.ivars().window.borrow().clone() else { return false };
        if event.window(self.mtm()).as_deref() != Some(&*window) {
            return false;
        }
        let responder = window.firstResponder();
        // A text field's editor: its own undo.
        if responder.as_ref().is_some_and(|r| r.downcast_ref::<NSTextView>().is_some()) {
            return false;
        }
        let page = responder.and_then(|r| r.downcast::<WKWebView>().ok());
        let Some(page) = page else {
            self.undo_last();
            return true;
        };
        // A page with the keys: its editable element undoes its own typing; else ⌘Z is the browser's.
        let weak = objc2::rc::Weak::from_retained(&page);
        self.probe(&page, EDITING_PROBE, false, move |not_editing| {
            let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate) else { return };
            if not_editing {
                app.undo_last();
            } else if let Some(page) = weak.load() {
                // The page's undo, as the Edit menu's Undo would send it.
                let mtm = app.mtm();
                unsafe { NSApplication::sharedApplication(mtm).sendAction_to_from(objc2::sel!(undo:), None, Some(&page)) };
            }
        });
        true
    }

    /// The browser's ⌘Z: the last tidy, else the favorite removed last, else the tab closed last.
    fn undo_last(&self) {
        if !self.undo_tidy() && !self.undo_remove_favorite() {
            self.reopen_last_closed(true);
        }
    }

    /// Remove Favorite (Cra #806): to the Archive, or for good from a shared list; ⌘Z puts it back.
    pub(crate) fn remove_favorite(&self, id: Id) {
        self.forget_tidy_undo();
        let selected = self.ivars().selected.get();
        let removed = {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.remove_favorite(id, &mut archive, selected, ebrowser_core::codec::Timestamp::now()))
        };
        let Some(removed) = removed else { return };
        let gone: Vec<Id> = removed.items.iter().filter(|i| i.is_tab()).map(|i| i.id).collect();
        *self.ivars().removed_favorite.borrow_mut() = Some(removed);
        self.forget_pages(&gone);
        self.save_archive();
        self.save();
        if selected.is_some_and(|s| gone.contains(&s)) {
            self.show_no_tab();
        } else {
            self.reload_sidebar();
        }
    }

    /// ⌘Z after Remove Favorite, when nothing closed since (that comes back first): the favorite in
    /// its place, shown again if it was.
    fn undo_remove_favorite(&self) -> bool {
        let Some(removed) = self.ivars().removed_favorite.borrow().clone() else { return false };
        // Back already (the Library, ⇧⌘T) or its list gone: nothing to undo.
        if !self.with_doc(|d| d.item(removed.container).is_some() && removed.items.iter().all(|i| d.item(i.id).is_none())) {
            self.ivars().removed_favorite.borrow_mut().take();
            return false;
        }
        let comes_back = {
            let archive = self.ivars().archive.borrow();
            self.with_doc(|d| d.removed_favorite_comes_back(&removed, &archive))
        };
        if !comes_back {
            return false;
        }
        self.ivars().removed_favorite.borrow_mut().take();
        let back = {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| d.undo_remove_favorite(&removed, &mut archive))
        };
        if !back {
            return false;
        }
        self.save_archive();
        self.save();
        match removed.selected {
            Some(tab) => self.select(tab),
            None => self.reload_sidebar(),
        }
        true
    }

    /// ⌘Z after a tidy (Cra's undoTidy): Today as it was, and Tidy offered again.
    pub(crate) fn undo_tidy(&self) -> bool {
        let Some(undo) = self.ivars().tidy.last.borrow_mut().take() else { return false };
        if !self.with_doc(|d| d.undo_tidy(&undo)) {
            return false;
        }
        self.ivars().tidy.tidied.borrow_mut().remove(&undo.space);
        self.save();
        self.save_windows();
        self.reload_sidebar();
        true
    }

    /// A tab closed or came back: ⌘Z is for that now, not the tidy before it (Arc's undo stack).
    pub(crate) fn forget_tidy_undo(&self) {
        self.ivars().tidy.last.borrow_mut().take();
    }

    pub(crate) fn is_tidying(&self, space: Id) -> bool {
        self.ivars().tidy.running.borrow().contains_key(&space)
    }

    /// Tidy in `space` is over: the wave flattens and the broom settles, then the plain line comes
    /// back (Cra's SquiggleLayer onFlat).
    fn end_tidy(&self, space: Id) {
        let Some(since) = self.ivars().tidy.running.borrow_mut().remove(&space) else { return };
        let ended = objc2_quartz_core::CACurrentMediaTime();
        self.ivars().tidy.ending.borrow_mut().insert(space, (since, ended));
        crate::ui::after(std::time::Duration::from_secs_f64(crate::broom::ENDING + 0.05), move || {
            let Some(mtm) = MainThreadMarker::new() else { return };
            let Some(app) = crate::little::app_delegate(mtm) else { return };
            let mut ending = app.ivars().tidy.ending.borrow_mut();
            if ending.get(&space).is_some_and(|e| e.1 == ended) {
                ending.remove(&space);
                drop(ending);
                app.reload_sidebar();
            }
        });
    }

    /// When the Tidy that ended in `space` started and ended, while its ending plays.
    pub(crate) fn tidy_ending(&self, space: Id) -> Option<(f64, f64)> {
        let e = self.ivars().tidy.ending.borrow().get(&space).copied()?;
        (objc2_quartz_core::CACurrentMediaTime() - e.1 < crate::broom::ENDING).then_some(e)
    }

    /// When the Tidy running in `space` started, on Core Animation's clock.
    pub(crate) fn tidying_since(&self, space: Id) -> Option<f64> {
        self.ivars().tidy.running.borrow().get(&space).copied()
    }

    /// Tidy: Today's loose tabs, unseen ones first, as many as the prompt holds, to the model.
    pub(crate) fn tidy_space(&self, space: Id) {
        if self.is_tidying(space) || !self.offers_tidy(space) {
            return;
        }
        let (tabs, groups) = self.with_doc(|d| {
            let loose = d.loose_today_tabs(space);
            let tidied = self.ivars().tidy.tidied.borrow();
            let order = tidy_tabs::request_order(&loose, tidied.get(&space));
            let tabs: Vec<Tab> = order
                .iter()
                .filter_map(|id| d.item(*id))
                .map(|item| {
                    let url = item.tab().map(|t| t.url.clone()).unwrap_or_default();
                    let host = ::url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
                    Tab { id: item.id, title: item.display_title(), host }
                })
                .take(tidy_tabs::MAXIMUM_TABS)
                .collect();
            let groups: Vec<ExistingGroup> =
                d.tab_groups(space).iter().map(|g| ExistingGroup { id: g.id, name: g.title.clone().unwrap_or_default() }).collect();
            (tabs, groups)
        });
        let limit = usize::try_from(unsafe { ebrowser_tidy_prompt_limit() }).unwrap_or(tidy_tabs::FALLBACK_PROMPT_BYTES);
        let Some(mut request) = tidy_tabs::request(&tabs, &groups, limit) else { return };
        let context = usize::try_from(unsafe { ebrowser_tidy_context_size() }).unwrap_or(0);
        if context > 0 {
            let Some(fitted) = request.fitting_estimated_context(context) else { return };
            request = fitted;
        }
        self.ivars().tidy.running.borrow_mut().insert(space, objc2_quartz_core::CACurrentMediaTime());
        self.reload_sidebar();
        self.ask_model(Asked { space, request, retried: false });
    }

    fn ask_model(&self, asked: Asked) {
        if let Some(answer) = test_answer(asked.request.tabs.len()) {
            let outcome = Outcome::Answer(answer);
            // And take its time (EBROWSER_TEST_TIDY_DELAY, seconds), to see the broom sweep.
            let delay = std::env::var("EBROWSER_TEST_TIDY_DELAY").ok().and_then(|v| v.parse::<f64>().ok()).filter(|d| d.is_finite() && *d > 0.0);
            crate::work::alone("tidy-test", move || {
                if let Some(d) = delay {
                    std::thread::sleep(std::time::Duration::from_secs_f64(d.min(60.0)));
                }
                crate::work::on_main(move |app| app.tidy_answered(asked, outcome));
            });
            return;
        }
        let (Ok(instructions), Ok(prompt)) = (CString::new(INSTRUCTIONS), CString::new(asked.request.prompt())) else {
            self.end_tidy(asked.space);
            self.reload_sidebar();
            return;
        };
        let tokens = i32::try_from(asked.request.response_tokens()).unwrap_or(i32::MAX);
        let context = Box::into_raw(Box::new(asked)) as *mut c_void;
        unsafe { ebrowser_tidy_respond(instructions.as_ptr(), prompt.as_ptr(), tokens, context, answered) };
    }

    /// The model's answer: the tabs go under their groups, and Tidy hides until a new tab comes in.
    /// Too long for its context, it is asked once more with half the tabs (Cra's one retry).
    fn tidy_answered(&self, asked: Asked, outcome: Outcome) {
        let space = asked.space;
        let assignments = match outcome {
            Outcome::Answer(a) => a,
            Outcome::TooLong if !asked.retried => {
                if let Some(reduced) = asked.request.reduced() {
                    return self.ask_model(Asked { space, request: reduced, retried: true });
                }
                Vec::new()
            }
            _ => {
                eprintln!("ebrowser: Tidy Tabs: the model gave no answer");
                self.end_tidy(space);
                self.reload_sidebar();
                return;
            }
        };
        let plan = asked.request.plan(&tidy_tabs::proposals(&assignments));
        let tab_ids = asked.request.tab_ids();
        let moved = self.with_doc(|d| {
            let today_before = d.space(space).and_then(|s| d.item(s.today_container_id)).map(|t| t.children.clone()).unwrap_or_default();
            let moved = if plan.is_empty() { Vec::new() } else { d.apply_tidy(&plan, &tab_ids, space) };
            *self.ivars().tidy.last.borrow_mut() = (!moved.is_empty()).then(|| TidyUndo { space, today_before, moved: moved.clone() });
            // A group closed keeps the open tab it took in sight, as a closed folder does.
            self.ivars().prefs.borrow_mut().peek_open_tabs(d, &moved);
            // Today's tabs then: Tidy comes back for a tab it hasn't seen.
            let surviving: HashSet<Id> = d.space(space).map(|s| d.tabs_under(s.today_container_id).iter().map(|t| t.id).collect()).unwrap_or_default();
            let mut tidied = self.ivars().tidy.tidied.borrow_mut();
            let seen = tidied.entry(space).or_default();
            seen.extend(tab_ids.iter().copied());
            seen.retain(|t| surviving.contains(t));
            moved
        });
        self.end_tidy(space);
        if !moved.is_empty() {
            self.save();
            self.save_windows();
        }
        self.reload_sidebar();
    }
}
