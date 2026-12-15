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
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_foundation::{NSError, NSString, NSTimer};
use objc2_web_kit::{WKContentWorld, WKMediaCaptureState, WKMediaPlaybackState, WKUserScript, WKUserScriptInjectionTime, WKWebView};

use crate::AppDelegate;

/// How many tabs the window remembers having shown, newest first.
const SHOWN_BEFORE: usize = 50;
/// A page that said no is asked again after this long (Cra's refusalBackoff).
const REFUSAL_BACKOFF: f64 = 10.0 * 60.0;

/// In ebrowser's own script world, before the page's scripts: the fields the user typed into,
/// trusted input only (values a framework sets don't count), with the address they were typed on
/// (Cra's PageScript `typed`). The page can't see it.
const TYPED_SCRIPT: &str = r#"(() => {
  if (window.__ebrowserTyped) return;
  const typed = window.__ebrowserTyped = new Map();
  addEventListener('input', e => {
    const t = e.isTrusted && e.composedPath()[0];
    if (t instanceof Element) typed.set(t, location.href);
  }, true);
})();"#;

/// In the same world: 'typed' while a field the user typed into still holds text on the address
/// it was typed on, else '' (Cra's sleepProbe).
const TYPED_PROBE: &str = r#"(() => {
  const edited = e => e.isContentEditable ? e.textContent.trim() !== ''
    : e.type === 'checkbox' || e.type === 'radio' ? e.checked !== e.defaultChecked
    : e.tagName === 'SELECT' ? [...e.options].some(o => o.selected !== o.defaultSelected)
    : (e.value ?? '') !== '';
  const typed = window.__ebrowserTyped;
  if (!typed) return '';
  for (const [e, href] of typed) {
    if (!e.isConnected || href !== location.href) { typed.delete(e); continue; }
    if (edited(e)) return 'typed';
  }
  return '';
})()"#;

/// In the page's world, leaving nothing behind: the page's own onbeforeunload (Cra's
/// beforeUnloadProbe; listeners a framework adds don't count).
const BEFORE_UNLOAD_PROBE: &str = "typeof window.onbeforeunload === 'function' ? 'beforeunload' : ''";

/// The script that notes typed fields, for every page's configuration.
pub(crate) fn typed_script(mtm: MainThreadMarker) -> Retained<WKUserScript> {
    let world = unsafe { WKContentWorld::defaultClientWorld(mtm) };
    unsafe {
        WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            WKUserScript::alloc(mtm),
            &NSString::from_str(TYPED_SCRIPT),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
            &world,
        )
    }
}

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
    /// Pages that said no (typed text, their own onbeforeunload), asked again after this.
    probe_after: RefCell<HashMap<Id, f64>>,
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
        let mut probe_after = s.probe_after.borrow_mut();
        for id in ids {
            hidden.remove(id);
            states.remove(id);
            probe_after.remove(id);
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
            let mut policy = Policy::timer(after);
            // EBROWSER_TEST_SLEEP_AFTER (seconds) stands in for the shortest choice, 15 minutes, in tests.
            if let Some(seconds) = std::env::var("EBROWSER_TEST_SLEEP_AFTER").ok().and_then(|s| s.parse::<f64>().ok()) {
                policy.hidden_for = seconds;
                policy.keeps_recent_tabs = false;
            }
            self.sleep_idle_tabs(policy, now);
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
        // Pages on a site Settings keeps active: never by the clock, last under memory pressure.
        let settings = self.ivars().settings.borrow().clone();
        let pages: Vec<Page<Id>> = self
            .ivars()
            .pages
            .borrow()
            .iter()
            .map(|(id, page)| {
                let mut p = Page::new(*id, hidden.get(id).copied());
                if !settings.keep_active_sites.is_empty() {
                    let url = unsafe { page.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default();
                    p.kept_active = settings.keeps_active(&url);
                }
                p
            })
            .collect();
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
            // A page that said no lately waits, and takes no place in the pass.
            if self.ivars().sleep.probe_after.borrow().get(&id).is_some_and(|after| *after > now) {
                continue;
            }
            asked += 1;
            self.ask_to_sleep(id, page);
        }
    }

    /// Whether `page` may still go to sleep: its tab's page, out of sight.
    fn still_sleepable(&self, id: Id, page: &WKWebView) -> bool {
        self.ivars().pages.borrow().get(&id).is_some_and(|p| &**p == page) && !self.visible_tabs().contains(&id)
    }

    /// Asks a candidate, in turn, whether it plays (Cra's audible hold), holds text the user typed,
    /// or has its own onbeforeunload; with none of those it goes to sleep. A page that says no is
    /// asked again after REFUSAL_BACKOFF.
    fn ask_to_sleep(&self, id: Id, page: Retained<WKWebView>) {
        let this = self.retain();
        let asked = page.clone();
        let answer = block2::RcBlock::new(move |state: WKMediaPlaybackState| {
            if state == WKMediaPlaybackState::Playing || !this.still_sleepable(id, &asked) {
                return;
            }
            let then = this.clone();
            let probed = asked.clone();
            this.probe(&asked, TYPED_PROBE, false, move |clean| {
                if !clean {
                    return then.refused(id);
                }
                if !then.still_sleepable(id, &probed) {
                    return;
                }
                let last = then.clone();
                let last_page = probed.clone();
                then.probe(&probed, BEFORE_UNLOAD_PROBE, true, move |clean| {
                    if !clean {
                        return last.refused(id);
                    }
                    if last.still_sleepable(id, &last_page) {
                        last.sleep_page(id);
                        last.reload_sidebar();
                    }
                });
            });
        });
        unsafe { page.requestMediaPlaybackStateWithCompletionHandler(&answer) };
    }

    /// A page said no: it is asked again later.
    fn refused(&self, id: Id) {
        self.ivars().sleep.probe_after.borrow_mut().insert(id, now() + REFUSAL_BACKOFF);
    }

    /// Runs `js` in the page's main frame, in ebrowser's world or the page's own, and tells `then`
    /// whether it answered a clean "". Anything else (an answer, an error, no string) says no.
    pub(crate) fn probe(&self, page: &WKWebView, js: &str, page_world: bool, then: impl Fn(bool) + 'static) {
        let mtm = self.mtm();
        let world = unsafe { if page_world { WKContentWorld::pageWorld(mtm) } else { WKContentWorld::defaultClientWorld(mtm) } };
        let block = block2::RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
            let clean = error.is_null()
                && unsafe { result.as_ref() }.and_then(|r| r.downcast_ref::<NSString>()).is_some_and(|s| s.length() == 0);
            then(clean);
        });
        unsafe { page.evaluateJavaScript_inFrame_inContentWorld_completionHandler(&NSString::from_str(js), None, &world, Some(&block)) };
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

impl AppDelegate {
    /// A page left behind for another tab: its playing video into Picture in Picture, as the
    /// settings allow for its site and the space switch (Arc's automatic Picture in Picture).
    pub(crate) fn auto_picture_in_picture(&self, left: Id) {
        let Some(page) = self.ivars().pages.borrow().get(&left).cloned() else { return };
        let url = self.with_doc(|d| d.item(left).and_then(|i| i.tab()).map(|t| t.url.clone())).unwrap_or_default();
        let (allowed, also) = {
            let s = self.ivars().settings.borrow();
            (s.allows_auto_picture_in_picture(&url), s.auto_picture_in_picture_on_space_switch)
        };
        let from = self.with_doc(|d| d.space_of_item(left));
        if !allowed || !ebrowser_core::picture_in_picture::opens_on_leaving(from, self.ivars().space.get(), also) {
            return;
        }
        self.probe(&page, ebrowser_core::picture_in_picture::SCRIPT, false, |_| {});
    }

    /// A page shown again: a video of its in Picture in Picture comes home.
    pub(crate) fn picture_in_picture_home(&self, back: Id) {
        if let Some(page) = self.ivars().pages.borrow().get(&back).cloned() {
            self.probe(&page, ebrowser_core::picture_in_picture::HOME_SCRIPT, false, |_| {});
        }
    }
}
