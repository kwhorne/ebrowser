//! Tab sleeping (Cra's TabSleepPolicy and TabUnload): a page out of sight long enough closes to
//! free memory, and "Unload Tab" closes one now. The tab stays where it is; opened again, its page
//! comes back with its back and forward list (WKWebView's interactionState).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use ebrowser_core::Id;
use ebrowser_core::tab_sleep::{self, PROTECTED_RECENT_TABS, Page, PageState, Policy, Pressure};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, Message};
use objc2_foundation::NSTimer;
use objc2_web_kit::{WKMediaCaptureState, WKMediaPlaybackState, WKWebView};

use crate::AppDelegate;

/// How many tabs the window remembers having shown, newest first.
const SHOWN_BEFORE: usize = 50;

#[derive(Default)]
pub(crate) struct SleepState {
    /// When each loaded page went out of sight.
    hidden_at: RefCell<HashMap<Id, f64>>,
    /// The back and forward lists of pages put to sleep, for when their tabs open again.
    states: RefCell<HashMap<Id, Retained<AnyObject>>>,
    /// The tabs the window showed, newest first.
    shown_before: RefCell<Vec<Id>>,
    last_pass: Cell<Option<f64>>,
    last_pressure_sweep: Cell<Option<f64>>,
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

impl AppDelegate {
    /// The minute's pass, from launch on.
    pub(crate) fn start_tab_sleep(&self) {
        let this = self.retain();
        let block = block2::RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| this.tab_sleep_pass());
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(tab_sleep::PASS_INTERVAL, true, &block) };
    }

    /// The pages on screen: the tab shown and its split's panes.
    fn visible_tabs(&self) -> Vec<Id> {
        let mut visible = self.ivars().split.shown.borrow().clone();
        visible.extend(self.ivars().selected.get());
        visible
    }

    /// A tab shown: it heads the list of those shown before, and its page is in sight.
    pub(crate) fn note_shown(&self, id: Id) {
        let mut list = self.ivars().sleep.shown_before.borrow_mut();
        list.retain(|t| *t != id);
        list.insert(0, id);
        list.truncate(SHOWN_BEFORE);
    }

    /// Tabs gone from the sidebar leave nothing behind here.
    pub(crate) fn forget_sleep(&self, ids: &[Id]) {
        let s = &self.ivars().sleep;
        s.shown_before.borrow_mut().retain(|t| !ids.contains(t));
        let mut hidden = s.hidden_at.borrow_mut();
        let mut states = s.states.borrow_mut();
        for id in ids {
            hidden.remove(id);
            states.remove(id);
        }
    }

    /// Notes when each loaded page went out of sight.
    fn note_hidden_pages(&self, now: f64) {
        let visible = self.visible_tabs();
        let loaded: Vec<Id> = self.ivars().pages.borrow().keys().copied().collect();
        let mut hidden = self.ivars().sleep.hidden_at.borrow_mut();
        hidden.retain(|id, _| loaded.contains(id));
        for id in loaded {
            if visible.contains(&id) {
                hidden.remove(&id);
            } else {
                hidden.entry(id).or_insert(now);
            }
        }
    }

    /// The minute's pass: with "Free memory from unused tabs" on, the pages out of sight past the
    /// setting's time go to sleep, Arc's 10 tabs used last kept at 4 hours or more; with "Free
    /// memory when the Mac runs short" on and macOS short of memory, the pages hidden longest go,
    /// a few at a time.
    fn tab_sleep_pass(&self) {
        let now = now();
        self.note_hidden_pages(now);
        if !tab_sleep::pass_due(self.ivars().sleep.last_pass.get(), now) {
            return;
        }
        self.ivars().sleep.last_pass.set(Some(now));
        let (timer, after, on_pressure) = {
            let s = self.ivars().settings.borrow();
            (s.tab_sleep_timer_enabled, s.tab_sleep_after, s.tab_sleep_on_memory_pressure)
        };
        if timer {
            self.sleep_idle_tabs(Policy::timer(after), now);
        }
        let pressure = memory_pressure();
        if tab_sleep::sweeps_for_pressure(pressure, on_pressure, self.ivars().sleep.last_pressure_sweep.get(), now) {
            self.ivars().sleep.last_pressure_sweep.set(Some(now));
            self.sleep_idle_tabs(Policy::memory_pressure(pressure == Pressure::Critical), now);
        }
    }

    /// Asks the pages `policy` picks to sleep, at most its limit.
    fn sleep_idle_tabs(&self, policy: Policy, now: f64) {
        let visible = self.visible_tabs();
        let hidden = self.ivars().sleep.hidden_at.borrow().clone();
        let pages: Vec<Page<Id>> = self.ivars().pages.borrow().keys().map(|id| Page::new(*id, hidden.get(id).copied())).collect();
        let cutoff = now - policy.hidden_for;
        let mut asked = 0;
        for id in policy.candidates(&pages, &visible, PROTECTED_RECENT_TABS, now) {
            if policy.limit.is_some_and(|limit| asked >= limit) {
                break;
            }
            let Some(page) = self.ivars().pages.borrow().get(&id).cloned() else { continue };
            if tab_sleep::hold(&page_state(&page, hidden.get(&id).copied()), cutoff).is_some() {
                continue;
            }
            asked += 1;
            // A page playing sound or video stays (Cra's audible hold); WebKit says so on the main thread.
            let this = self.retain();
            let asked_page = page.clone();
            let answer = block2::RcBlock::new(move |state: WKMediaPlaybackState| {
                let same = this.ivars().pages.borrow().get(&id).is_some_and(|p| *p == asked_page);
                if state != WKMediaPlaybackState::Playing && same && !this.visible_tabs().contains(&id) {
                    this.sleep_page(id);
                    this.reload_sidebar();
                }
            });
            unsafe { page.requestMediaPlaybackStateWithCompletionHandler(&answer) };
        }
    }

    /// Closes a tab's page, keeping its back and forward list for when the tab opens again.
    fn sleep_page(&self, id: Id) {
        let Some(page) = self.ivars().pages.borrow_mut().remove(&id) else { return };
        if let Some(state) = unsafe { page.interactionState() } {
            self.ivars().sleep.states.borrow_mut().insert(id, state);
        }
        self.ivars().sleep.hidden_at.borrow_mut().remove(&id);
        self.retire_page(&page);
    }

    /// A page put to sleep, opening again: its back and forward list, if it kept one.
    pub(crate) fn wake_page(&self, id: Id, page: &WKWebView) -> bool {
        let Some(state) = self.ivars().sleep.states.borrow_mut().remove(&id) else { return false };
        unsafe { page.setInteractionState(Some(&state)) };
        true
    }

    /// Whether a tab's page is loaded.
    pub(crate) fn is_awake(&self, tab: Id) -> bool {
        self.ivars().pages.borrow().contains_key(&tab)
    }

    /// "Unload Tab" (Cra's own, not in Arc): the tab's page closes now and the tab stays. The open
    /// tab first hands over to the newest tab shown before that is loaded and in the same space,
    /// or the window shows no tab.
    pub(crate) fn unload_tab(&self, tab: Id) {
        if !self.is_awake(tab) {
            return;
        }
        let panes = self.with_doc(|d| d.pane_tabs(tab));
        if self.ivars().selected.get().is_some_and(|s| panes.contains(&s)) {
            let space = self.with_doc(|d| d.space_of_item(tab));
            let shown_before = self.ivars().sleep.shown_before.borrow().clone();
            let next = tab_sleep::unload_successor(&panes, &shown_before, |t| {
                self.is_awake(t) && self.with_doc(|d| d.space_of_item(t)) == space
            });
            match next {
                Some(next) => self.select(next),
                None => self.show_no_tab(),
            }
        }
        self.sleep_page(tab);
        self.save_windows();
        self.reload_sidebar();
    }
}

unsafe extern "C" {
    fn sysctlbyname(name: *const std::ffi::c_char, oldp: *mut std::ffi::c_void, oldlenp: *mut usize, newp: *mut std::ffi::c_void, newlen: usize) -> std::ffi::c_int;
}

/// What macOS says of its memory now (kern.memorystatus_vm_pressure_level, as Cra reads it).
/// EBROWSER_TEST_PRESSURE (warning, critical) stands in for it in tests.
fn memory_pressure() -> Pressure {
    match std::env::var("EBROWSER_TEST_PRESSURE").as_deref() {
        Ok("warning") => return Pressure::Warning,
        Ok("critical") => return Pressure::Critical,
        _ => {}
    }
    let mut level: i32 = 0;
    let mut size = std::mem::size_of::<i32>();
    let ok = unsafe { sysctlbyname(c"kern.memorystatus_vm_pressure_level".as_ptr(), (&raw mut level).cast(), &mut size, std::ptr::null_mut(), 0) } == 0;
    Pressure::from_level(ok.then_some(level))
}

/// What a hidden page is doing, for the holds that keep it awake.
fn page_state(page: &WKWebView, hidden_at: Option<f64>) -> PageState {
    let capturing = unsafe { page.cameraCaptureState() != WKMediaCaptureState::None || page.microphoneCaptureState() != WKMediaCaptureState::None };
    PageState {
        hidden_at,
        created: true,
        loading: unsafe { page.isLoading() },
        capturing,
        ..PageState::default()
    }
}
