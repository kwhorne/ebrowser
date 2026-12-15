//! A two-finger swipe over the sidebar (Settings ▸ "Swipe between spaces"): the list follows the
//! fingers and settles on the next or previous space, past the first one into the Library, past
//! the last one on Arc's rubber band, where a full ring makes a new space (Cra's LibrarySwipe,
//! NewSpaceSwipe and ScrollGestureAxis).

/// A scroll event's phase, as AppKit gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    None,
    MayBegin,
    Began,
    Stationary,
    Changed,
    Ended,
    Cancelled,
}

/// Where a scroll event goes: the list scrolls it, or the swipe takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    List,
    Swipe,
}

/// A whole gesture goes one way, decided on its first event that moves (Cra's ScrollGestureAxis):
/// sideways is a swipe, up or down scrolls the list.
#[derive(Clone, Copy, Debug, Default)]
pub struct GestureAxis {
    locked: Option<Route>,
}

impl GestureAxis {
    pub fn route(&mut self, phase: Phase, momentum: Phase, dx: f64, dy: f64) -> Route {
        let moves = dx != 0.0 || dy != 0.0;
        let by_itself = if dx.abs() > dy.abs() { Route::Swipe } else { Route::List };
        if phase != Phase::None {
            if matches!(phase, Phase::MayBegin | Phase::Began) {
                self.locked = None;
            }
            if self.locked.is_none() && moves {
                self.locked = Some(by_itself);
            }
            return self.locked.unwrap_or(Route::List);
        }
        if momentum != Phase::None {
            let route = self.locked.unwrap_or(by_itself);
            if matches!(momentum, Phase::Ended | Phase::Cancelled) {
                self.locked = None;
            }
            return route;
        }
        by_itself
    }
}

/// A flick faster than this many sidebar widths a second goes its way (Cra's flickSpeed).
pub const FLICK_SPEED: f64 = 0.8;
/// Overscroll past the last space at which the new space's ring is full (NewSpaceSwipe).
pub const FILL_DISTANCE: f64 = 22.5;
/// Overscroll at which the ring's disc is fully out.
pub const SHOW_DISTANCE: f64 = 15.0;
/// How long the ring must have been full for a lift to make a space.
pub const HOLD_BEFORE_LIFT: f64 = 0.1;

/// Arc's rubber band past the last space: `travel` of fingers past it, in a `page` wide sidebar.
pub fn overscroll(travel: f64, page: f64) -> f64 {
    if travel <= 0.0 || page <= 0.0 {
        return 0.0;
    }
    page * (1.0 - 1.0 / (0.15 * (travel / 2.0) / page + 1.0))
}

/// Where a swipe lets go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Back to the space it started on.
    Stay,
    Previous,
    Next,
    Library,
    NewSpace,
}

/// One swipe, from its first sideways move to its lift. `travel` counts the fingers' way:
/// positive to the right, which brings the previous space (or the Library) in from the left.
#[derive(Clone, Copy, Debug)]
pub struct SpaceSwipe {
    width: f64,
    has_previous: bool,
    has_next: bool,
    travel: f64,
    velocity: f64,
    last: Option<f64>,
    full_since: Option<f64>,
}

impl SpaceSwipe {
    pub fn new(width: f64, has_previous: bool, has_next: bool) -> Self {
        Self { width: width.max(1.0), has_previous, has_next, travel: 0.0, velocity: 0.0, last: None, full_since: None }
    }

    /// The fingers moved `dx` points (AppKit's scrollingDeltaX) at `now` seconds.
    pub fn moved(&mut self, dx: f64, now: f64) {
        self.travel += dx;
        if let Some(last) = self.last {
            let dt = (now - last).max(1.0 / 240.0);
            // Smoothed, so one late event doesn't make a flick.
            self.velocity = 0.6 * self.velocity + 0.4 * (dx / self.width / dt);
        }
        self.last = Some(now);
        if self.ring() >= 1.0 {
            self.full_since.get_or_insert(now);
        } else {
            self.full_since = None;
        }
    }

    /// Where the space's list shows, in points from its place: with the fingers while there is a
    /// space that way, a short rubber band where there is none (past the last space the band
    /// the ring fills on; past the first with no Library, the same).
    pub fn offset(&self) -> f64 {
        let t = self.travel;
        if t > 0.0 && !self.has_previous {
            return if self.library_offered() { t.min(self.width) } else { overscroll(t, self.width) };
        }
        if t < 0.0 && !self.has_next {
            return -overscroll(-t, self.width);
        }
        t.clamp(-self.width, self.width)
    }

    /// The Library waits to the left of the first space.
    fn library_offered(&self) -> bool {
        !self.has_previous
    }

    /// How far the Library is in, 0 to 1, on the first space.
    pub fn library_reveal(&self) -> f64 {
        if self.has_previous || self.travel <= 0.0 { 0.0 } else { (self.travel / self.width).min(1.0) }
    }

    /// The new space's ring past the last space, 0 to 1.
    pub fn ring(&self) -> f64 {
        if self.has_next || self.travel >= 0.0 {
            return 0.0;
        }
        (overscroll(-self.travel, self.width) / FILL_DISTANCE).min(1.0)
    }

    /// How far out the ring's disc is, 0 to 1.
    pub fn disc_shown(&self) -> f64 {
        if self.has_next || self.travel >= 0.0 {
            return 0.0;
        }
        (overscroll(-self.travel, self.width) / SHOW_DISTANCE).min(1.0)
    }

    /// The fingers lifted at `now`: a flick goes its way, else past halfway.
    pub fn ended(&self, now: f64) -> Outcome {
        if self.ring() >= 1.0 && self.full_since.is_some_and(|t| now - t > HOLD_BEFORE_LIFT) {
            return Outcome::NewSpace;
        }
        let r = self.travel / self.width;
        let flick = self.velocity.abs() > FLICK_SPEED && self.velocity.signum() == r.signum();
        let goes = flick || r.abs() > 0.5;
        if !goes || r == 0.0 {
            return Outcome::Stay;
        }
        if r > 0.0 {
            if self.has_previous { Outcome::Previous } else { Outcome::Library }
        } else if self.has_next {
            Outcome::Next
        } else {
            Outcome::Stay
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gesture_goes_the_way_its_first_move_does() {
        let mut a = GestureAxis::default();
        assert_eq!(a.route(Phase::Began, Phase::None, 0.0, 0.0), Route::List);
        assert_eq!(a.route(Phase::Changed, Phase::None, -6.0, 2.0), Route::Swipe);
        // A later move more down than across stays with the swipe.
        assert_eq!(a.route(Phase::Changed, Phase::None, -1.0, 5.0), Route::Swipe);
        assert_eq!(a.route(Phase::None, Phase::Began, -3.0, 0.0), Route::Swipe);
        assert_eq!(a.route(Phase::None, Phase::Ended, 0.0, 0.0), Route::Swipe);
        // The next gesture decides afresh.
        assert_eq!(a.route(Phase::Began, Phase::None, 0.0, -4.0), Route::List);
        assert_eq!(a.route(Phase::Changed, Phase::None, 9.0, 0.0), Route::List);
    }

    #[test]
    fn past_halfway_or_a_flick_goes_on() {
        // Slowly a third of the way left: back.
        let mut s = SpaceSwipe::new(240.0, true, true);
        for i in 0..40 {
            s.moved(-2.0, i as f64 * 0.05);
        }
        assert_eq!(s.ended(2.0), Outcome::Stay);
        // Slowly past halfway: the next space.
        for i in 40..60 {
            s.moved(-2.5, i as f64 * 0.05);
        }
        assert_eq!(s.ended(3.0), Outcome::Next);
        // A quick short flick right: the previous one.
        let mut s = SpaceSwipe::new(240.0, true, true);
        for i in 0..5 {
            s.moved(12.0, i as f64 * 0.016);
        }
        assert_eq!(s.ended(0.1), Outcome::Previous);
        assert!((s.offset() - 60.0).abs() < 1e-9);
    }

    #[test]
    fn the_library_waits_left_of_the_first_space() {
        let mut s = SpaceSwipe::new(200.0, false, true);
        for i in 0..30 {
            s.moved(5.0, i as f64 * 0.05);
        }
        assert!((s.library_reveal() - 0.75).abs() < 1e-9);
        assert_eq!(s.ended(2.0), Outcome::Library);
    }

    #[test]
    fn past_the_last_space_a_full_ring_held_makes_a_space() {
        let mut s = SpaceSwipe::new(254.0, true, false);
        // The band gives: 100 pt of fingers is a few points of overscroll.
        s.moved(-100.0, 0.0);
        assert!(s.offset() > -10.0 && s.offset() < 0.0);
        assert!(s.ring() < 1.0);
        assert_eq!(s.ended(0.5), Outcome::Stay);
        // Far enough to fill the ring, held a moment: a new space.
        s.moved(-300.0, 1.0);
        assert_eq!(s.ring(), 1.0);
        s.moved(-1.0, 1.05);
        assert_eq!(s.ended(1.05), Outcome::Stay);
        assert_eq!(s.ended(1.2), Outcome::NewSpace);
        // Let go back under it: nothing.
        s.moved(390.0, 1.3);
        assert!(s.ring() < 1.0);
        assert_eq!(s.ended(1.4), Outcome::Stay);
    }
}
