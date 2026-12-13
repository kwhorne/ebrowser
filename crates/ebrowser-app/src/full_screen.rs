//! macOS full screen for ebrowser's windows (Cra's full screen parts of MainWindowController).
//!
//! The browser window lays out for full screen as macOS animates into it: with the sidebar hidden,
//! the page fills the screen. Its frame from before is what windows.json keeps, and a window quit in
//! full screen goes back into it at the next start. Any window closed in full screen leaves it
//! first on macOS 27 and later, which would otherwise keep an empty Space. A page's own full screen
//! (a video's button, `requestFullscreen`) is WebKit's: it moves the page into a window of its own,
//! and the layout here leaves the page alone until it is back.

use std::cell::{Cell, RefCell};
use std::time::Duration;

use objc2::{DefinedClass, Message};
use objc2::rc::Retained;
use objc2_app_kit::{NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSNotification, NSProcessInfo, NSRect};

use ebrowser_core::full_screen::{CloseInFullScreen, FullScreenEvent, FullScreenState};

use crate::{AppDelegate, ui};

#[derive(Default)]
pub struct FullScreenIvars {
    /// The browser window's full screen, as it lays out.
    state: Cell<FullScreenState>,
    /// The browser window's frame before it went full screen.
    frame_before: Cell<Option<NSRect>>,
    /// Windows leaving full screen to close once they are out.
    closing: RefCell<Vec<Retained<NSWindow>>>,
}

fn macos_major() -> i64 {
    NSProcessInfo::processInfo().operatingSystemVersion().majorVersion as i64
}

fn in_full_screen(window: &NSWindow) -> bool {
    window.styleMask().contains(NSWindowStyleMask::FullScreen)
}

impl AppDelegate {
    fn is_browser_window(&self, window: &NSWindow) -> bool {
        self.ivars().window.borrow().as_deref().is_some_and(|w| w == window)
    }

    /// The browser window is in full screen (from the moment macOS starts moving it there).
    pub(crate) fn full_screen(&self) -> bool {
        self.ivars().full.state.get().full_screen
    }

    /// The browser window is on its way out of full screen.
    pub(crate) fn leaving_full_screen(&self) -> bool {
        self.ivars().full.state.get().leaving
    }

    /// The frame windows.json keeps for the browser window.
    pub(crate) fn frame_to_save(&self, now: NSRect) -> NSRect {
        ebrowser_core::full_screen::frame_to_save(self.full_screen(), now, self.ivars().full.frame_before.get())
    }

    /// A full screen notification: its window, moved into or out of it.
    pub(crate) fn full_screen_note(&self, note: &NSNotification, event: FullScreenEvent) {
        if let Some(window) = note.object().and_then(|o| o.downcast::<NSWindow>().ok()) {
            self.window_full_screen(&window, event);
        }
    }

    /// AppKit moved `window` into or out of full screen.
    pub(crate) fn window_full_screen(&self, window: &NSWindow, event: FullScreenEvent) {
        if matches!(event, FullScreenEvent::DidExit | FullScreenEvent::DidFailToExit) && self.close_left_window(window) {
            return;
        }
        if !self.is_browser_window(window) {
            return;
        }
        let full = &self.ivars().full;
        if event == FullScreenEvent::WillEnter {
            full.frame_before.set(Some(window.frame()));
        }
        let mut state = full.state.get();
        state.window(event, in_full_screen(window));
        full.state.set(state);
        if !state.full_screen && !state.leaving {
            full.frame_before.set(None);
        }
        self.apply_sidebar_layout(false);
        if matches!(event, FullScreenEvent::DidEnter | FullScreenEvent::DidExit | FullScreenEvent::DidFailToEnter | FullScreenEvent::DidFailToExit) {
            self.save_windows();
        }
    }

    /// A window that left full screen to close: it closes now. False for any other.
    fn close_left_window(&self, window: &NSWindow) -> bool {
        let mut closing = self.ivars().full.closing.borrow_mut();
        let Some(i) = closing.iter().position(|w| &**w == window) else { return false };
        let w = closing.remove(i);
        drop(closing);
        w.close();
        true
    }

    /// Closing `window`: in full screen on macOS 27 and later it leaves first, and closes once out
    /// (or after Cra's longest wait, if macOS never says it is).
    pub(crate) fn window_should_close(&self, window: &NSWindow) -> bool {
        let leaving = self.ivars().full.closing.borrow().iter().any(|w| &**w == window);
        match CloseInFullScreen::new(in_full_screen(window), leaving, macos_major()) {
            CloseInFullScreen::Close => true,
            CloseInFullScreen::WaitForExit => false,
            CloseInFullScreen::LeaveFirst => {
                let w = window.retain();
                self.ivars().full.closing.borrow_mut().push(w.clone());
                window.toggleFullScreen(None);
                let mtm = self.mtm();
                ui::after(Duration::from_secs_f64(CloseInFullScreen::LONGEST_WAIT), move || {
                    if let Some(app) = crate::little::app_delegate(mtm) {
                        app.close_left_window(&w);
                    }
                });
                false
            }
        }
    }

    /// A page went into or out of its own full screen (WebKit's window): square corners there, its
    /// own again once it is back.
    pub(crate) fn page_full_screen_changed(&self, page: &objc2_web_kit::WKWebView) {
        use objc2_web_kit::WKFullscreenState as S;
        let state = unsafe { page.fullscreenState() };
        if state == S::NotInFullscreen {
            self.round_panes();
            // A tab shown meanwhile, or a window resized, laid the panes out without this page.
            self.layout_panes();
        } else if let Some(layer) = page.layer() {
            layer.setCornerRadius(0.0);
        }
    }

    /// The browser window was quit in full screen: back into it once it shows.
    pub(crate) fn restore_full_screen(&self, wanted: bool) {
        let Some(window) = self.ivars().window.borrow().clone().filter(|_| wanted) else { return };
        ui::after(Duration::from_millis(100), move || {
            if window.isVisible() && !in_full_screen(&window) {
                window.toggleFullScreen(None);
            }
        });
    }
}
