//! Tab sleeping (Cra's TabSleepPolicy, GitHub #136 and #153): which hidden pages close to free
//! memory. By default it is Arc's: a page out of sight for 4 hours closes unless it is one of the
//! 10 tabs used last. The tab stays where it is, and its page loads again when it is opened.
//!
//! Times are seconds on one clock (`now` and the pages' `hidden_at`).

use std::collections::HashSet;
use std::hash::Hash;

use crate::settings::TabSleepThreshold;

/// Why a pass asks pages to close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Timer,
    MemoryPressure,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Policy {
    /// A page this long out of sight, and silent as long, is a candidate.
    pub hidden_for: f64,
    /// The tabs on screen and the ones hidden most recently, `PROTECTED_RECENT_TABS` in all, stay.
    pub keeps_recent_tabs: bool,
    /// At most this many pages are asked in one pass (None: all of them).
    pub limit: Option<usize>,
    pub reason: Reason,
}

/// Arc never discards the pages of the 10 tabs used last.
pub const PROTECTED_RECENT_TABS: usize = 10;
/// At most this many pages a timer pass (Cra #616).
pub const TIMER_LIMIT: usize = 16;
/// How often the app's pass runs.
pub const PASS_INTERVAL: f64 = 60.0;

impl Policy {
    /// "Free memory from unused tabs" after `after`: Arc's 4 hours, or longer, keep the 10 tabs
    /// used last; a shorter time closes those too, since they hold most of the memory.
    pub fn timer(after: TabSleepThreshold) -> Policy {
        Policy {
            hidden_for: after.seconds() as f64,
            keeps_recent_tabs: after.seconds() >= TabSleepThreshold::FourHours.seconds(),
            limit: Some(TIMER_LIMIT),
            reason: Reason::Timer,
        }
    }

    /// "Free memory when the Mac runs short": the pages hidden longest, whatever their rank, but
    /// none left in the last 5 minutes; 3 at warning, 9 at critical.
    pub fn memory_pressure(critical: bool) -> Policy {
        Policy { hidden_for: 5.0 * 60.0, keeps_recent_tabs: false, limit: Some(if critical { 9 } else { 3 }), reason: Reason::MemoryPressure }
    }

    /// Sites kept active are left alone by the clock, and go last under pressure.
    pub fn leaves_kept_active_pages(&self) -> bool {
        self.reason == Reason::Timer
    }

    /// The pages to ask, hidden longest first: out of sight and silent for `hidden_for`, not on
    /// screen, and not among the tabs used last when the policy keeps them.
    pub fn candidates<I: Copy + Eq + Hash + Ord>(&self, pages: &[Page<I>], visible: &[I], protected_recent: usize, now: f64) -> Vec<I> {
        let cutoff = now - self.hidden_for;
        let kept = if self.keeps_recent_tabs { recently_shown(pages, visible, protected_recent) } else { HashSet::new() };
        let last_resort = self.reason == Reason::MemoryPressure;
        let mut out: Vec<&Page<I>> = pages
            .iter()
            .filter(|p| {
                let Some(hidden) = p.hidden_at else { return false };
                if hidden >= cutoff || visible.contains(&p.id) || kept.contains(&p.id) {
                    return false;
                }
                if p.kept_active && self.leaves_kept_active_pages() {
                    return false;
                }
                p.audible_at.is_none_or(|a| a < cutoff)
            })
            .collect();
        out.sort_by(|a, b| {
            let (ka, kb) = (last_resort && a.kept_active, last_resort && b.kept_active);
            ka.cmp(&kb).then(a.hidden_at.partial_cmp(&b.hidden_at).unwrap_or(std::cmp::Ordering::Equal)).then(a.id.cmp(&b.id))
        });
        out.into_iter().map(|p| p.id).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page<I> {
    pub id: I,
    /// When it went out of sight; None while it shows.
    pub hidden_at: Option<f64>,
    /// When it last played sound.
    pub audible_at: Option<f64>,
    pub kept_active: bool,
}

impl<I> Page<I> {
    pub fn new(id: I, hidden_at: Option<f64>) -> Page<I> {
        Page { id, hidden_at, audible_at: None, kept_active: false }
    }
}

/// The tabs used last: those on screen, then the ones hidden most recently, `count` in all.
/// Pages of sites kept active take none of the places.
pub fn recently_shown<I: Copy + Eq + Hash>(pages: &[Page<I>], visible: &[I], count: usize) -> HashSet<I> {
    let kept: HashSet<I> = pages.iter().filter(|p| p.kept_active).map(|p| p.id).collect();
    let mut hidden: Vec<(I, f64)> = pages.iter().filter(|p| !p.kept_active).filter_map(|p| p.hidden_at.map(|h| (p.id, h))).collect();
    hidden.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    visible.iter().copied().filter(|v| !kept.contains(v)).chain(hidden.into_iter().map(|(id, _)| id)).take(count).collect()
}

/// What macOS says of its memory (kern.memorystatus_vm_pressure_level: 1 normal, 2 warning,
/// 4 critical).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressure {
    Normal,
    Warning,
    Critical,
    Unknown,
}

impl Pressure {
    pub fn from_level(level: Option<i32>) -> Pressure {
        match level {
            Some(1) => Pressure::Normal,
            Some(2) => Pressure::Warning,
            Some(4) => Pressure::Critical,
            _ => Pressure::Unknown,
        }
    }

    pub fn is_short(self) -> bool {
        matches!(self, Pressure::Warning | Pressure::Critical)
    }
}

/// Whether the minute's pass sweeps for memory pressure ("Free memory when the Mac runs short").
/// macOS reports a level for a while after pages close, so at warning a sweep skips a pass for the
/// last one to tell (every 2 minutes); at critical it sweeps every pass. Half a pass of slack
/// absorbs the timer's jitter.
pub fn sweeps_for_pressure(pressure: Pressure, enabled: bool, last_sweep: Option<f64>, now: f64) -> bool {
    if !enabled || !pressure.is_short() {
        return false;
    }
    let passes = if pressure == Pressure::Critical { 1.0 } else { 2.0 };
    last_sweep.is_none_or(|last| now - last >= (passes - 0.5) * PASS_INTERVAL)
}

/// Whether a pass runs now: the minute's timer, or the Mac waking; within half a pass of the
/// last one it doesn't.
pub fn pass_due(last_pass: Option<f64>, now: f64) -> bool {
    last_pass.is_none_or(|last| now - last >= PASS_INTERVAL / 2.0)
}

/// What a candidate's page is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PageState {
    pub discarded: bool,
    pub hidden_at: Option<f64>,
    pub audible_at: Option<f64>,
    pub visible: bool,
    pub created: bool,
    pub closed: bool,
    pub loading: bool,
    pub picture_in_picture: bool,
    pub capturing: bool,
    pub audible: bool,
    pub dev_tools: bool,
}

/// Why a candidate stays awake, the first that holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    Discarded,
    Shown,
    Sound,
    NotCreated,
    Closing,
    Loading,
    PictureInPicture,
    Capturing,
    Audible,
    DevTools,
}

pub fn hold(p: &PageState, before: f64) -> Option<Hold> {
    if p.discarded {
        return Some(Hold::Discarded);
    }
    if p.visible || p.hidden_at.is_none_or(|h| h >= before) {
        return Some(Hold::Shown);
    }
    if p.audible_at.is_some_and(|a| a >= before) {
        return Some(Hold::Sound);
    }
    [
        (!p.created, Hold::NotCreated),
        (p.closed, Hold::Closing),
        (p.loading, Hold::Loading),
        (p.picture_in_picture, Hold::PictureInPicture),
        (p.capturing, Hold::Capturing),
        (p.audible, Hold::Audible),
        (p.dev_tools, Hold::DevTools),
    ]
    .into_iter()
    .find(|(on, _)| *on)
    .map(|(_, h)| h)
}

/// A faded row's icon and title opacity (Cra's UnloadedTabFade).
pub const FADED: f64 = 0.5;

/// How opaque a tab row's icon and title are (Cra's UnloadedTabFade, its own, not in Arc):
/// with "Fade pinned tabs that aren't loaded" on, a row in Pinned (or a folder in it) whose tab
/// has no live page and isn't open fades; "Fade Today tabs that aren't loaded" does the same for
/// Today's rows. Off, as in Arc, every row is drawn whole.
pub fn fade_opacity(fade_pinned: bool, fade_today: bool, pinned: bool, awake: bool, selected: bool) -> f64 {
    if (if pinned { fade_pinned } else { fade_today }) && !awake && !selected { FADED } else { 1.0 }
}

/// "Unload Tab" on the open tab (Cra's TabUnload): the tab to show instead, the newest of those the
/// window showed before that `counts` (still loaded, in the same space) and isn't one of its panes.
pub fn unload_successor<I: Copy + Eq>(unloading: &[I], shown_before: &[I], counts: impl Fn(I) -> bool) -> Option<I> {
    shown_before.iter().copied().find(|t| !unloading.contains(t) && counts(*t))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: f64 = 1_000_000.0;
    const VISIBLE: u32 = 0;

    /// Pages hidden `minutes` ago, ids 1…, after the visible tab (id 0).
    fn pages(minutes: &[f64]) -> Vec<Page<u32>> {
        std::iter::once(Page::new(VISIBLE, None))
            .chain(minutes.iter().enumerate().map(|(i, m)| Page::new(i as u32 + 1, Some(NOW - m * 60.0))))
            .collect()
    }

    fn timer(t: TabSleepThreshold) -> Policy {
        Policy::timer(t)
    }

    #[test]
    fn defaults_are_arcs() {
        let p = timer(TabSleepThreshold::default());
        assert_eq!(p, Policy { hidden_for: 4.0 * 3600.0, keeps_recent_tabs: true, limit: Some(16), reason: Reason::Timer });
    }

    #[test]
    fn four_hours_keeps_the_ten_used_last() {
        let policy = timer(TabSleepThreshold::FourHours);
        let p = pages(&[239.0, 241.0]);
        assert!(policy.candidates(&p, &[VISIBLE], PROTECTED_RECENT_TABS, NOW).is_empty());
        assert_eq!(policy.candidates(&p, &[VISIBLE], 2, NOW), vec![2]);
        let many = pages(&(0..12).map(|i| 300.0 + i as f64).collect::<Vec<_>>());
        // The visible tab and the 9 hidden most recently stay: the 3 hidden longest go, oldest first.
        assert_eq!(policy.candidates(&many, &[VISIBLE], PROTECTED_RECENT_TABS, NOW), vec![12, 11, 10]);
    }

    #[test]
    fn eight_hours_keeps_them_too() {
        let p = pages(&[9.0 * 60.0]);
        assert!(timer(TabSleepThreshold::EightHours).candidates(&p, &[VISIBLE], PROTECTED_RECENT_TABS, NOW).is_empty());
        assert_eq!(timer(TabSleepThreshold::EightHours).candidates(&p, &[VISIBLE], 1, NOW), vec![1]);
    }

    #[test]
    fn short_times_close_the_ten_used_last() {
        let p = pages(&[14.0, 16.0]);
        assert_eq!(timer(TabSleepThreshold::FifteenMinutes).candidates(&p, &[VISIBLE], PROTECTED_RECENT_TABS, NOW), vec![2]);
        assert!(!timer(TabSleepThreshold::TwoHours).keeps_recent_tabs);
    }

    #[test]
    fn visible_pages_stay() {
        let mut p = pages(&[]);
        p.push(Page::new(7, Some(NOW - 86400.0)));
        assert!(Policy::memory_pressure(false).candidates(&p, &[VISIBLE, 7], PROTECTED_RECENT_TABS, NOW).is_empty());
    }

    #[test]
    fn recently_audible_stays() {
        let page = |quiet: f64| Page { id: 1u32, hidden_at: Some(NOW - 3600.0), audible_at: Some(NOW - quiet), kept_active: false };
        let fifteen = timer(TabSleepThreshold::FifteenMinutes);
        assert!(fifteen.candidates(&[page(120.0)], &[], PROTECTED_RECENT_TABS, NOW).is_empty());
        assert_eq!(fifteen.candidates(&[page(1200.0)], &[], PROTECTED_RECENT_TABS, NOW), vec![1]);
        assert!(Policy::memory_pressure(false).candidates(&[page(120.0)], &[], PROTECTED_RECENT_TABS, NOW).is_empty());
    }

    #[test]
    fn pressure_takes_the_oldest_past_the_grace() {
        let policy = Policy::memory_pressure(false);
        assert_eq!((policy.limit, policy.reason), (Some(3), Reason::MemoryPressure));
        assert_eq!(Policy::memory_pressure(true).limit, Some(9));
        let p = pages(&[4.98, 5.02, 30.0, 10.0]);
        assert_eq!(policy.candidates(&p, &[VISIBLE], PROTECTED_RECENT_TABS, NOW), vec![3, 4, 2]);
    }

    #[test]
    fn pressure_levels() {
        let levels = [Some(1), Some(2), Some(4), Some(3), None].map(Pressure::from_level);
        assert_eq!(levels, [Pressure::Normal, Pressure::Warning, Pressure::Critical, Pressure::Unknown, Pressure::Unknown]);
        assert_eq!(levels.map(Pressure::is_short), [false, true, true, false, false]);
    }

    #[test]
    fn pressure_sweep_timing() {
        assert!(!sweeps_for_pressure(Pressure::Warning, false, None, NOW));
        assert!(!sweeps_for_pressure(Pressure::Normal, true, None, NOW));
        assert!(!sweeps_for_pressure(Pressure::Unknown, true, None, NOW));
        assert!(sweeps_for_pressure(Pressure::Warning, true, None, NOW));
        assert!(sweeps_for_pressure(Pressure::Critical, true, None, NOW));
    }

    /// At warning a sweep skips one pass, at critical it sweeps every pass (Cra #237).
    #[test]
    fn pressure_sweep_cadence() {
        let sweeps = |p: Pressure, after: f64| sweeps_for_pressure(p, true, Some(NOW - after), NOW);
        assert!(!sweeps(Pressure::Warning, 60.2) && sweeps(Pressure::Warning, 119.8) && sweeps(Pressure::Warning, 120.3));
        assert!(!sweeps(Pressure::Critical, 20.0) && sweeps(Pressure::Critical, 59.8) && sweeps(Pressure::Critical, 60.2));
    }

    #[test]
    fn critical_closes_more() {
        let (warning, critical) = (Policy::memory_pressure(false), Policy::memory_pressure(true));
        assert_eq!((warning.limit, critical.limit), (Some(3), Some(9)));
        assert!(warning.hidden_for == 300.0 && critical.hidden_for == 300.0 && !critical.keeps_recent_tabs);
    }

    #[test]
    fn a_wake_runs_one_pass() {
        assert!(pass_due(None, NOW));
        assert!(pass_due(Some(NOW - 7.0 * 3600.0), NOW), "a wake after a night");
        assert!(!pass_due(Some(NOW - 1.0), NOW), "the overdue timer right after the wake's pass");
        assert!(!pass_due(Some(NOW - 20.0), NOW));
        assert!(pass_due(Some(NOW - PASS_INTERVAL + 5.0), NOW), "the minute's timer, a little early");
    }

    #[test]
    fn holds() {
        let now = 10_000.0;
        let cutoff = now - 900.0;
        let idle = PageState { hidden_at: Some(now - 3600.0), created: true, ..PageState::default() };
        assert_eq!(hold(&idle, cutoff), None);
        let with = |change: &dyn Fn(&mut PageState)| {
            let mut p = idle;
            change(&mut p);
            hold(&p, cutoff)
        };
        assert_eq!(with(&|p| p.discarded = true), Some(Hold::Discarded));
        assert_eq!(with(&|p| p.visible = true), Some(Hold::Shown));
        assert_eq!(with(&|p| p.hidden_at = None), Some(Hold::Shown));
        assert_eq!(with(&|p| p.hidden_at = Some(now - 60.0)), Some(Hold::Shown));
        assert_eq!(with(&|p| p.audible_at = Some(now - 60.0)), Some(Hold::Sound));
        assert_eq!(with(&|p| p.audible_at = Some(now - 3600.0)), None);
        assert_eq!(with(&|p| p.created = false), Some(Hold::NotCreated));
        assert_eq!(with(&|p| p.closed = true), Some(Hold::Closing));
        assert_eq!(with(&|p| p.loading = true), Some(Hold::Loading));
        assert_eq!(with(&|p| p.picture_in_picture = true), Some(Hold::PictureInPicture));
        assert_eq!(with(&|p| p.capturing = true), Some(Hold::Capturing));
        assert_eq!(with(&|p| p.audible = true), Some(Hold::Audible));
        assert_eq!(with(&|p| p.dev_tools = true), Some(Hold::DevTools));
        assert_eq!(with(&|p| { p.loading = true; p.dev_tools = true }), Some(Hold::Loading), "the first that holds");
    }

    #[test]
    fn kept_active_pages_outlast_the_clock_and_go_last_under_pressure() {
        let kept = Page { id: 1u32, hidden_at: Some(NOW - 9.0 * 3600.0), audible_at: None, kept_active: true };
        let other = Page::new(2u32, Some(NOW - 9.0 * 3600.0));
        let fifteen = timer(TabSleepThreshold::FifteenMinutes);
        assert_eq!(fifteen.candidates(&[kept, other], &[], PROTECTED_RECENT_TABS, NOW), vec![2]);
        let newer = Page::new(3u32, Some(NOW - 600.0));
        let older = Page::new(4u32, Some(NOW - 3600.0));
        assert_eq!(Policy::memory_pressure(false).candidates(&[kept, newer, older], &[], PROTECTED_RECENT_TABS, NOW), vec![4, 3, 1]);
        assert!(!Policy::memory_pressure(false).leaves_kept_active_pages());
        assert!(timer(TabSleepThreshold::FourHours).leaves_kept_active_pages());
    }

    #[test]
    fn kept_active_pages_take_no_recent_place() {
        let kept: Vec<Page<u32>> = (0..3).map(|i| Page { id: i, hidden_at: Some(NOW - (i + 1) as f64 * 60.0), audible_at: None, kept_active: true }).collect();
        let others: Vec<Page<u32>> = (0..3).map(|i| Page::new(10 + i, Some(NOW - (i + 10) as f64 * 3600.0))).collect();
        let all: Vec<Page<u32>> = kept.iter().chain(others.iter()).copied().collect();
        assert_eq!(recently_shown(&all, &[0], 3), others.iter().map(|p| p.id).collect());
        assert!(timer(TabSleepThreshold::FourHours).candidates(&all, &[0], 3, NOW).is_empty());
    }

    /// Cra's UnloadedTabFadeTests: only a tab with no live page that isn't open fades, and each
    /// switch only its own section's rows.
    #[test]
    fn only_a_tab_with_no_live_page_fades() {
        const { assert!(FADED > 0.0 && FADED < 1.0) };
        assert_eq!(fade_opacity(true, false, true, false, false), FADED, "a pinned tab never loaded, or asleep");
        assert_eq!(fade_opacity(true, false, true, true, false), 1.0, "a loaded pinned tab");
        assert_eq!(fade_opacity(true, false, true, false, true), 1.0, "the open tab, its page on its way");
        assert_eq!(fade_opacity(true, false, false, false, false), 1.0, "the pinned switch leaves Today alone");
        assert_eq!(fade_opacity(false, true, false, false, false), FADED, "a Today tab never loaded");
        assert_eq!(fade_opacity(false, true, false, true, false), 1.0);
        assert_eq!(fade_opacity(false, true, false, false, true), 1.0);
        assert_eq!(fade_opacity(false, true, true, false, false), 1.0, "Today's switch leaves pinned tabs alone");
        assert_eq!(fade_opacity(true, true, true, false, false), FADED);
        assert_eq!(fade_opacity(true, true, false, false, false), FADED);
        for pinned in [false, true] {
            for awake in [false, true] {
                for selected in [false, true] {
                    assert_eq!(fade_opacity(false, false, pinned, awake, selected), 1.0, "both off, as in Arc");
                }
            }
        }
    }

    /// Cra's TabUnloadTests: the newest shown before that still counts and isn't unloading.
    #[test]
    fn an_unloaded_open_tab_hands_over_to_the_one_shown_before() {
        let loaded = |t: u32| t != 3;
        assert_eq!(unload_successor(&[1], &[3, 2, 4], loaded), Some(2));
        assert_eq!(unload_successor(&[1, 2], &[2, 4], loaded), Some(4), "not its own panes");
        assert_eq!(unload_successor(&[1], &[3], loaded), None, "none: the window shows no tab");
    }
}
