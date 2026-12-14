//! Tidy Tabs (Cra's TidyTabsService): the Today divider's Tidy sorts a space's loose Today tabs
//! under named groups, with the Mac's own Apple Intelligence model through swift/tidy_model.swift.
//! Tab titles go to the model on this Mac only.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_void};

use ebrowser_core::Id;
use ebrowser_core::tidy_tabs::{self, ExistingGroup, INSTRUCTIONS, Request, Tab};
use objc2::DefinedClass;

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
    /// Spaces whose Tidy waits for the model.
    running: RefCell<HashSet<Id>>,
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

    pub(crate) fn is_tidying(&self, space: Id) -> bool {
        self.ivars().tidy.running.borrow().contains(&space)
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
        self.ivars().tidy.running.borrow_mut().insert(space);
        self.reload_sidebar();
        self.ask_model(Asked { space, request, retried: false });
    }

    fn ask_model(&self, asked: Asked) {
        if let Some(answer) = test_answer(asked.request.tabs.len()) {
            let outcome = Outcome::Answer(answer);
            crate::work::on_main(move |app| app.tidy_answered(asked, outcome));
            return;
        }
        let (Ok(instructions), Ok(prompt)) = (CString::new(INSTRUCTIONS), CString::new(asked.request.prompt())) else {
            self.ivars().tidy.running.borrow_mut().remove(&asked.space);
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
                self.ivars().tidy.running.borrow_mut().remove(&space);
                self.reload_sidebar();
                return;
            }
        };
        let plan = asked.request.plan(&tidy_tabs::proposals(&assignments));
        let tab_ids = asked.request.tab_ids();
        let moved = self.with_doc(|d| {
            let moved = if plan.is_empty() { Vec::new() } else { d.apply_tidy(&plan, &tab_ids, space) };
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
        self.ivars().tidy.running.borrow_mut().remove(&space);
        if !moved.is_empty() {
            self.save();
            self.save_windows();
        }
        self.reload_sidebar();
    }
}
