//! Showing and copying a saved password: only after the Mac's owner has confirmed (Touch ID or
//! the login password), and only for a while. Cra leaves this to Chromium's password manager,
//! which asks the system and trusts the answer for 60 seconds (kAuthValidityPeriod).

use std::time::{Duration, Instant};

/// A passed check covers what follows for this long (Chromium's kAuthValidityPeriod).
pub const CHECK_LASTS: Duration = Duration::from_secs(60);
/// A shown password hides again after this.
pub const SHOWN_FOR: Duration = Duration::from_secs(60);
/// A copied password leaves the clipboard after this, unless something replaced it.
pub const COPIED_FOR: Duration = Duration::from_secs(90);

/// What a request to show or copy should do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Begin {
    /// Checked a moment ago: go ahead.
    Go,
    /// Ask the owner; `answered` follows.
    Ask,
    /// A check is open already: this request is dropped, not queued behind it.
    Busy,
}

/// The owner check's state for this session.
#[derive(Debug, Default)]
pub struct OwnerCheck {
    passed_at: Option<Instant>,
    asking: bool,
}

impl OwnerCheck {
    pub fn fresh(&self, now: Instant) -> bool {
        self.passed_at.is_some_and(|at| now.saturating_duration_since(at) < CHECK_LASTS)
    }

    pub fn begin(&mut self, now: Instant) -> Begin {
        if self.fresh(now) {
            return Begin::Go;
        }
        if self.asking {
            return Begin::Busy;
        }
        self.asking = true;
        Begin::Ask
    }

    /// The system's answer. A refusal also ends an earlier pass.
    pub fn answered(&mut self, passed: bool, now: Instant) {
        self.asking = false;
        self.passed_at = passed.then_some(now);
    }

    /// Forgotten: the next request asks again (the settings window closed, say).
    pub fn forget(&mut self) {
        self.passed_at = None;
    }
}

/// Whether the clipboard still holds what was copied: the pasteboard's change count is the one
/// read right after copying. Anything copied since, by any app, is not ours to clear.
pub fn still_ours(copied_at_count: isize, count_now: isize) -> bool {
    copied_at_count == count_now
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_covers_a_minute_and_a_refusal_ends_it() {
        let start = Instant::now();
        let mut c = OwnerCheck::default();
        assert!(!c.fresh(start));
        assert_eq!(c.begin(start), Begin::Ask);
        // While the system asks, more clicks don't open more prompts.
        assert_eq!(c.begin(start), Begin::Busy);
        c.answered(true, start);
        assert_eq!(c.begin(start + Duration::from_secs(59)), Begin::Go);
        // A minute on, it asks again.
        assert_eq!(c.begin(start + CHECK_LASTS), Begin::Ask);
        c.answered(false, start + CHECK_LASTS);
        assert!(!c.fresh(start + CHECK_LASTS));
        assert_eq!(c.begin(start + CHECK_LASTS), Begin::Ask);
        c.answered(true, start + CHECK_LASTS);
        c.forget();
        assert_eq!(c.begin(start + CHECK_LASTS), Begin::Ask);
    }

    #[test]
    fn only_an_untouched_clipboard_is_cleared() {
        assert!(still_ours(41, 41));
        assert!(!still_ours(41, 42));
    }
}
