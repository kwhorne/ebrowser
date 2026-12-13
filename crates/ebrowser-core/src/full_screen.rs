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
}

impl FullScreenState {
    pub fn window(&mut self, event: FullScreenEvent, style_mask_full_screen: bool) {
        match event {
            FullScreenEvent::WillEnter => {
                self.full_screen = true;
                self.leaving = false;
            }
            FullScreenEvent::WillExit => {
                self.full_screen = false;
                self.leaving = true;
            }
            FullScreenEvent::DidEnter | FullScreenEvent::DidFailToEnter | FullScreenEvent::DidExit | FullScreenEvent::DidFailToExit => {
                self.full_screen = style_mask_full_screen;
                self.leaving = false;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_follows_the_animation_and_the_style_mask_settles_it() {
        let mut s = FullScreenState::default();
        s.window(FullScreenEvent::WillEnter, false);
        assert_eq!(s, FullScreenState { full_screen: true, leaving: false });
        s.window(FullScreenEvent::DidEnter, true);
        assert!(s.full_screen);
        s.window(FullScreenEvent::WillExit, true);
        assert_eq!(s, FullScreenState { full_screen: false, leaving: true });
        s.window(FullScreenEvent::DidFailToExit, true);
        assert_eq!(s, FullScreenState { full_screen: true, leaving: false }, "still in full screen");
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
}
