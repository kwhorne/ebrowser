//! macOS full screen for a browser window (Cra's WindowFullscreenLayout, CardFill and
//! FullScreenWindowClose).
//!
//! A window in full screen keeps the page's 8 pt inset and round corners while the sidebar shows.
//! With the sidebar hidden, the page fills the screen edge to edge, as in Arc. A window quit in
//! full screen opens in full screen again; the frame it keeps is the one it had before, so leaving
//! full screen later finds the window where it was. A page's own full screen (a video, slides) is
//! WebKit's: it takes the page into a window of its own.

/// What AppKit says about a window's full screen, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FullScreenEvent {
    WillEnter,
    DidEnter,
    DidFailToEnter,
    WillExit,
    DidExit,
    DidFailToExit,
}

/// A window's full screen as it lays out: on from "will enter", off from "will exit", so the page
/// moves with macOS's animation; the style mask settles it once the move is over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FullScreenState {
    pub full_screen: bool,
    /// Between "will exit" and its end: the window's buttons wait for the window to be back.
    pub leaving: bool,
    /// Between "will enter" and its end.
    pub entering: bool,
}

impl FullScreenState {
    /// On the way in or out: another toggle would turn the window back.
    pub fn transitioning(&self) -> bool {
        self.entering || self.leaving
    }

    pub fn window(&mut self, event: FullScreenEvent, style_mask_full_screen: bool) {
        match event {
            FullScreenEvent::WillEnter => {
                self.full_screen = true;
                self.leaving = false;
                self.entering = true;
            }
            FullScreenEvent::WillExit => {
                self.full_screen = false;
                self.leaving = true;
                self.entering = false;
            }
            FullScreenEvent::DidEnter | FullScreenEvent::DidFailToEnter | FullScreenEvent::DidExit | FullScreenEvent::DidFailToExit => {
                self.full_screen = style_mask_full_screen;
                self.leaving = false;
                self.entering = false;
            }
        }
    }
}

/// The page fills the window, no inset: in full screen with the sidebar hidden.
pub fn page_fills_window(full_screen: bool, sidebar_shown: bool) -> bool {
    full_screen && !sidebar_shown
}

/// A page's corners: square when one page fills the screen; panes of a split keep theirs, since
/// they stand apart.
pub fn page_corner_radius(full_screen: bool, sidebar_shown: bool, panes: usize, radius: f64) -> f64 {
    if page_fills_window(full_screen, sidebar_shown) && panes <= 1 { 0.0 } else { radius }
}

/// The frame windows.json keeps: in full screen, the one from before (the screen's is not the
/// window's).
pub fn frame_to_save<T: Copy>(full_screen: bool, now: T, before: Option<T>) -> T {
    if full_screen { before.unwrap_or(now) } else { now }
}

/// What closing a window does, as Cra decides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseInFullScreen {
    Close,
    /// macOS 27 leaves the full screen's Space behind, empty, when a window closes in it: the
    /// window leaves full screen first, and closes when it is out.
    LeaveFirst,
    /// Already leaving to close: the close comes when it is out.
    WaitForExit,
}

impl CloseInFullScreen {
    /// The first macOS that leaves the Space behind.
    pub const FIRST_LEAVING_SPACE_BEHIND: i64 = 27;
    /// How long a window waits to be out of full screen before it closes anyway, in seconds.
    pub const LONGEST_WAIT: f64 = 3.0;

    pub fn new(full_screen: bool, leaving_to_close: bool, macos_major: i64) -> CloseInFullScreen {
        if leaving_to_close {
            CloseInFullScreen::WaitForExit
        } else if full_screen && macos_major >= Self::FIRST_LEAVING_SPACE_BEHIND {
            CloseInFullScreen::LeaveFirst
        } else {
            CloseInFullScreen::Close
        }
    }
}

/// Esc in a window the user made full screen (Cra's WindowFullscreenEscape, after Arc): on the way
/// in, "To exit full screen, press ⎋." shows for a few seconds; then a press nothing else used
/// shows "⎋ again to exit fullscreen", and one more while that shows leaves full screen. Esc that
/// something else uses never counts: a page's own use of it (a dialog closing, an editor, a game)
/// keeps it, and only a press the page hands back unused counts. The Library over a page closes
/// first; with no page open its Esc leaves at once. Times are event times in seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FullScreenEscape {
    offered_at: Option<f64>,
    /// A press went to the page and hasn't come back unused (yet).
    with_page: bool,
}

/// Where a press of Esc (with none of ⇧⌃⌥⌘) is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeOrigin {
    /// On its way to the page, before the page sees it.
    ReachingPage,
    /// The page left it alone and handed it back.
    PageLeftIt,
    /// Nothing in the window used it.
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeOutcome {
    /// Not the window's: the press goes where it went before.
    NotMine,
    /// Used up; show "⎋ again to exit fullscreen".
    OfferAgain,
    /// Used up; the press leaves full screen.
    ExitFullScreen,
    /// Used up, doing nothing: on the way in or out of full screen, where another toggle would
    /// turn the window back.
    Ignore,
}

/// What the window shows when Esc comes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EscapeWindow {
    pub full_screen: bool,
    /// A page holds its own full screen: Esc is the page's.
    pub page_full_screen: bool,
    /// The Library is in.
    pub library_shown: bool,
    /// A page is open in the window.
    pub page_shown: bool,
    /// Between AppKit's will- and did-callbacks.
    pub transitioning: bool,
    /// One of the app's text fields is being edited, or the command bar or a Peek has the keys.
    pub editing_text: bool,
    /// The "again" hint is still the toast on the screen: another toast took its place, or it
    /// went, and then a press offers again rather than leave.
    pub hint_shown: bool,
}

impl EscapeWindow {
    pub fn new(full_screen: bool, page_full_screen: bool, library_shown: bool, page_shown: bool) -> Self {
        Self { full_screen, page_full_screen, library_shown, page_shown, transitioning: false, editing_text: false, hint_shown: true }
    }
}

impl FullScreenEscape {
    /// The toast as the user's full screen comes on.
    pub const ENTRY_TEXT: &str = "To exit full screen, press ⎋.";
    /// The key cap and the words after it, as Arc's hint has them.
    pub const AGAIN_KEYS: &str = "⎋";
    pub const AGAIN_TEXT: &str = "again to exit fullscreen";

    /// The toast when the window's full screen comes on: when the user put it there. None when a
    /// page took the window there, nor when the app put it back (`restored`: at launch).
    pub fn entry_toast(entered_for_page: bool, restored: bool) -> Option<&'static str> {
        if entered_for_page || restored { None } else { Some(Self::ENTRY_TEXT) }
    }

    /// A press of Esc at `time` from `origin`; `offer_time`: how long the "again" hint shows. A held
    /// key's repeat is never the window's.
    pub fn press(&mut self, time: f64, offer_time: f64, is_repeat: bool, origin: EscapeOrigin, window: EscapeWindow) -> EscapeOutcome {
        if window.page_full_screen || is_repeat {
            if !is_repeat {
                self.offered_at = None;
            }
            return EscapeOutcome::NotMine;
        }
        match origin {
            EscapeOrigin::ReachingPage => {
                // The page kept the press before this one (it never came back): the hint it may
                // have followed no longer counts.
                if self.with_page {
                    self.offered_at = None;
                }
                self.with_page = window.full_screen && !window.transitioning;
                return EscapeOutcome::NotMine;
            }
            EscapeOrigin::PageLeftIt => self.with_page = false,
            EscapeOrigin::Window => {
                // The page kept the press before this one, even when the keys moved off the page
                // (a click in the sidebar) since.
                if self.with_page {
                    self.offered_at = None;
                }
                self.with_page = false;
            }
        }
        if window.transitioning {
            self.offered_at = None;
            return EscapeOutcome::Ignore;
        }
        if !window.full_screen || window.editing_text {
            if !window.full_screen {
                self.offered_at = None;
            }
            return EscapeOutcome::NotMine;
        }
        if window.library_shown {
            self.offered_at = None;
            // Over a page the Library closes first; with no page Arc leaves at once.
            return if window.page_shown { EscapeOutcome::NotMine } else { EscapeOutcome::ExitFullScreen };
        }
        if let Some(offered) = self.offered_at
            && window.hint_shown
            && time >= offered
            && time - offered <= offer_time
        {
            self.offered_at = None;
            return EscapeOutcome::ExitFullScreen;
        }
        self.offered_at = Some(time);
        EscapeOutcome::OfferAgain
    }

    /// The window went into or out of full screen: the next press starts over.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_follows_the_animation_and_the_style_mask_settles_it() {
        let mut s = FullScreenState::default();
        s.window(FullScreenEvent::WillEnter, false);
        assert_eq!(s, FullScreenState { full_screen: true, leaving: false, entering: true });
        assert!(s.transitioning());
        s.window(FullScreenEvent::DidEnter, true);
        assert!(s.full_screen);
        s.window(FullScreenEvent::WillExit, true);
        assert_eq!(s, FullScreenState { full_screen: false, leaving: true, entering: false });
        s.window(FullScreenEvent::DidFailToExit, true);
        assert_eq!(s, FullScreenState { full_screen: true, leaving: false, entering: false }, "still in full screen");
        s.window(FullScreenEvent::WillEnter, true);
        s.window(FullScreenEvent::DidFailToEnter, false);
        assert!(!s.full_screen);
    }

    #[test]
    fn the_page_fills_the_screen_only_with_the_sidebar_hidden() {
        assert!(page_fills_window(true, false));
        assert!(!page_fills_window(true, true));
        assert!(!page_fills_window(false, false));
        assert_eq!(page_corner_radius(true, false, 1, 10.0), 0.0);
        assert_eq!(page_corner_radius(true, false, 2, 10.0), 10.0, "panes keep their corners");
        assert_eq!(page_corner_radius(true, true, 1, 10.0), 10.0);
        assert_eq!(page_corner_radius(false, false, 1, 10.0), 10.0);
    }

    #[test]
    fn the_frame_from_before_is_kept() {
        assert_eq!(frame_to_save(true, (0, 0), Some((5, 5))), (5, 5));
        assert_eq!(frame_to_save(true, (0, 0), None), (0, 0));
        assert_eq!(frame_to_save(false, (1, 1), Some((5, 5))), (1, 1));
    }

    #[test]
    fn closing_in_full_screen_leaves_it_first_from_macos_27() {
        assert_eq!(CloseInFullScreen::new(true, false, 27), CloseInFullScreen::LeaveFirst);
        assert_eq!(CloseInFullScreen::new(true, false, 26), CloseInFullScreen::Close);
        assert_eq!(CloseInFullScreen::new(false, false, 27), CloseInFullScreen::Close);
        assert_eq!(CloseInFullScreen::new(true, true, 27), CloseInFullScreen::WaitForExit);
        assert_eq!(CloseInFullScreen::new(false, true, 27), CloseInFullScreen::WaitForExit);
    }

    // Cra's WindowFullscreenEscapeTests (#1398).
    mod escape {
        use super::super::*;
        use EscapeOrigin::*;
        use EscapeOutcome::*;

        const HINT: f64 = 3.0;

        fn full() -> EscapeWindow {
            EscapeWindow::new(true, false, false, true)
        }

        /// A press that goes to the page and comes back unused.
        fn page_leaves(esc: &mut FullScreenEscape, at: f64, window: EscapeWindow) -> EscapeOutcome {
            assert_eq!(esc.press(at, HINT, false, ReachingPage, window), NotMine);
            esc.press(at, HINT, false, PageLeftIt, window)
        }

        /// A press the page uses: it never comes back.
        fn page_uses(esc: &mut FullScreenEscape, at: f64) {
            assert_eq!(esc.press(at, HINT, false, ReachingPage, full()), NotMine);
        }

        #[test]
        fn the_users_full_screen_says_how_to_leave() {
            assert_eq!(FullScreenEscape::entry_toast(false, false), Some("To exit full screen, press ⎋."));
            assert_eq!(FullScreenEscape::entry_toast(true, false), None);
            assert_eq!(FullScreenEscape::entry_toast(false, true), None);
        }

        #[test]
        fn a_press_the_page_left_offers_the_next_and_that_one_leaves() {
            let mut esc = FullScreenEscape::default();
            assert_eq!(page_leaves(&mut esc, 10.0, full()), OfferAgain);
            assert_eq!(page_leaves(&mut esc, 11.0, full()), ExitFullScreen);
            assert_eq!(page_leaves(&mut esc, 12.0, full()), OfferAgain);
            assert_eq!(FullScreenEscape::AGAIN_KEYS, "⎋");
            assert_eq!(FullScreenEscape::AGAIN_TEXT, "again to exit fullscreen");
        }

        #[test]
        fn presses_the_page_uses_never_count() {
            let mut esc = FullScreenEscape::default();
            page_uses(&mut esc, 10.0);
            page_uses(&mut esc, 10.3);
            assert_eq!(page_leaves(&mut esc, 10.6, full()), OfferAgain);
            page_uses(&mut esc, 11.0);
            assert_eq!(page_leaves(&mut esc, 11.5, full()), OfferAgain);
            assert_eq!(page_leaves(&mut esc, 12.0, full()), ExitFullScreen);
        }

        #[test]
        fn a_press_after_the_hint_is_gone_offers_again() {
            let mut esc = FullScreenEscape::default();
            assert_eq!(page_leaves(&mut esc, 10.0, full()), OfferAgain);
            assert_eq!(page_leaves(&mut esc, 14.0, full()), OfferAgain);
            assert_eq!(page_leaves(&mut esc, 15.0, full()), ExitFullScreen);
        }

        #[test]
        fn held_esc_never_leaves() {
            let mut esc = FullScreenEscape::default();
            assert_eq!(page_leaves(&mut esc, 10.0, full()), OfferAgain);
            for t in [10.5, 11.0] {
                assert_eq!(esc.press(t, HINT, true, ReachingPage, full()), NotMine);
                assert_eq!(esc.press(t, HINT, true, PageLeftIt, full()), NotMine);
            }
        }

        #[test]
        fn nothing_counts_on_the_way_in_or_out() {
            let mut esc = FullScreenEscape::default();
            let mut moving = full();
            moving.transitioning = true;
            moving.library_shown = true;
            moving.page_shown = false;
            assert_eq!(esc.press(10.0, HINT, false, Window, moving), Ignore);
            moving.library_shown = false;
            moving.page_shown = true;
            assert_eq!(page_leaves(&mut esc, 10.2, moving), Ignore);
            assert_eq!(page_leaves(&mut esc, 11.0, full()), OfferAgain);
        }

        #[test]
        fn a_field_being_edited_keeps_it() {
            let mut esc = FullScreenEscape::default();
            let mut editing = full();
            editing.editing_text = true;
            assert_eq!(esc.press(10.0, HINT, false, Window, editing), NotMine);
            assert_eq!(esc.press(10.5, HINT, false, Window, editing), NotMine);
            assert_eq!(esc.press(11.0, HINT, false, Window, full()), OfferAgain);
            assert_eq!(esc.press(11.5, HINT, false, Window, full()), ExitFullScreen);
        }

        #[test]
        fn the_library_closes_first_over_a_page_and_leaves_at_once_without() {
            let mut esc = FullScreenEscape::default();
            let mut library = full();
            library.library_shown = true;
            assert_eq!(esc.press(10.0, HINT, false, Window, library), NotMine);
            assert_eq!(page_leaves(&mut esc, 10.5, full()), OfferAgain);
            assert_eq!(page_leaves(&mut esc, 11.0, full()), ExitFullScreen);
            library.page_shown = false;
            assert_eq!(esc.press(20.0, HINT, false, Window, library), ExitFullScreen);
        }

        #[test]
        fn not_the_windows_outside_its_own_full_screen() {
            let mut esc = FullScreenEscape::default();
            let mut plain = full();
            plain.full_screen = false;
            assert_eq!(page_leaves(&mut esc, 10.0, plain), NotMine);
            assert_eq!(page_leaves(&mut esc, 10.5, plain), NotMine);
            assert_eq!(esc.press(10.7, HINT, false, Window, plain), NotMine);
            let mut page = full();
            page.page_full_screen = true;
            assert_eq!(page_leaves(&mut esc, 11.0, page), NotMine);
            assert_eq!(page_leaves(&mut esc, 11.5, full()), OfferAgain);
            esc.reset();
            assert_eq!(page_leaves(&mut esc, 12.0, full()), OfferAgain);
        }

        #[test]
        fn a_press_the_page_used_still_counts_when_the_keys_move_to_the_window() {
            let mut esc = FullScreenEscape::default();
            assert_eq!(page_leaves(&mut esc, 10.0, full()), OfferAgain);
            page_uses(&mut esc, 10.5);
            assert_eq!(esc.press(11.0, HINT, false, Window, full()), OfferAgain);
            assert_eq!(esc.press(11.5, HINT, false, Window, full()), ExitFullScreen);
        }

        #[test]
        fn a_toast_in_the_hints_place_takes_its_offer_away() {
            let mut esc = FullScreenEscape::default();
            assert_eq!(page_leaves(&mut esc, 10.0, full()), OfferAgain);
            let mut replaced = full();
            replaced.hint_shown = false;
            assert_eq!(page_leaves(&mut esc, 11.0, replaced), OfferAgain);
            assert_eq!(page_leaves(&mut esc, 11.5, full()), ExitFullScreen);
        }
    }
}
