//! macOS full screen for ebrowser's windows (Cra's full screen parts of MainWindowController).
//!
//! The browser window lays out for full screen as macOS animates into it: with the sidebar hidden,
//! the page fills the screen. Its frame from before is what windows.json keeps, and a window quit in
//! full screen goes back into it at the next start. Any window closed in full screen leaves it
//! first on macOS 27 and later, which would otherwise keep an empty Space. A page's own full screen
//! (a video's button, `requestFullscreen`) is WebKit's: it moves the page into a window of its own,
//! and the layout here leaves the page alone until it is back.
//!
//! Esc in the user's full screen is Arc's (FullScreenEscape): "To exit full screen, press ⎋." on the
//! way in; a press nothing else used shows "⎋ again to exit fullscreen", and one more leaves. A
//! press reaches the page first: only one the page hands back unused counts, which comes up from
//! its WKWebView to the page area (SplitArea's keyDown).

use std::cell::{Cell, RefCell};
use std::time::Duration;

use objc2::{DefinedClass, MainThreadMarker, Message};
use objc2::rc::Retained;
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSText, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSNotification, NSProcessInfo, NSRect};
use objc2_web_kit::{WKFullscreenState, WKWebView};

use ebrowser_core::full_screen::{
    CloseInFullScreen, EscapeOrigin, EscapeOutcome, EscapeWindow, FullScreenEscape, FullScreenEvent, FullScreenState,
};

use crate::{AppDelegate, ui};

#[derive(Default)]
pub struct FullScreenIvars {
    /// The browser window's full screen, as it lays out.
    state: Cell<FullScreenState>,
    /// The browser window's frame before it went full screen.
    frame_before: Cell<Option<NSRect>>,
    /// Windows leaving full screen to close once they are out.
    closing: RefCell<Vec<Retained<NSWindow>>>,
    /// Esc toward leaving the browser window's full screen.
    escape: Cell<FullScreenEscape>,
    /// The press the Esc watch saw last (its event time): AppKit may hand a press a page left
    /// unused through the watch again.
    last_escape: Cell<Option<f64>>,
    /// The app is putting the window back into full screen (launch): no entry toast.
    restoring: Cell<bool>,
    /// The press on its way to the page (its event time, and whether the key is held): what
    /// comes back unused is this one. AppKit's current event by then may be the key's release.
    with_page: Cell<Option<(f64, bool)>>,
}

/// kVK_Escape.
const ESCAPE_KEY: u16 = 53;

/// A press of Esc with none of ⇧⌃⌥⌘.
pub(crate) fn is_plain_escape(event: &NSEvent) -> bool {
    use NSEventModifierFlags as M;
    event.r#type() == NSEventType::KeyDown
        && event.keyCode() == ESCAPE_KEY
        && (event.modifierFlags() & (M::Command | M::Option | M::Shift | M::Control)).is_empty()
}

/// "⎋  again to exit fullscreen", as the toast shows it.
fn again_hint() -> String {
    format!("{}  {}", FullScreenEscape::AGAIN_KEYS, FullScreenEscape::AGAIN_TEXT)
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
        if event == FullScreenEvent::WillExit {
            // The hints go with full screen, at once as the window starts out.
            self.hide_full_screen_hints();
        }
        if matches!(event, FullScreenEvent::DidEnter | FullScreenEvent::DidExit | FullScreenEvent::DidFailToEnter | FullScreenEvent::DidFailToExit) {
            full.escape.set(FullScreenEscape::default());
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
        if matches!(event, FullScreenEvent::DidEnter | FullScreenEvent::DidFailToEnter) {
            let restored = full.restoring.replace(false);
            if event == FullScreenEvent::DidEnter
                && let Some(text) = FullScreenEscape::entry_toast(false, restored)
            {
                self.show_hint(text);
            }
        }
    }

    fn hide_full_screen_hints(&self) {
        let text = self.toast_text();
        if text.as_deref() == Some(FullScreenEscape::ENTRY_TEXT) || text == Some(again_hint()) {
            self.hide_toast();
        }
    }

    /// Esc on its way into the app, before anything has it (a local monitor): the page's when a
    /// page of the browser window has the keys, else the window's.
    pub(crate) fn watch_escape(&self) {
        use objc2_app_kit::NSEventMask;
        let block = block2::RcBlock::new(|event: std::ptr::NonNull<NSEvent>| -> *mut NSEvent {
            let e = unsafe { event.as_ref() };
            if is_plain_escape(e)
                && let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate)
                && app.escape_arriving(e)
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
    fn escape_arriving(&self, event: &NSEvent) -> bool {
        let Some(window) = self.ivars().window.borrow().clone() else { return false };
        if event.window(self.mtm()).as_deref() != Some(&*window) {
            return false;
        }
        let full = &self.ivars().full;
        let time = event.timestamp();
        if full.last_escape.replace(Some(time)) == Some(time) {
            return false;
        }
        let area = self.ivars().page_area.borrow().clone();
        let to_page = window.firstResponder().is_some_and(|r| {
            r.downcast_ref::<WKWebView>()
                .is_some_and(|page| unsafe { page.superview() }.is_some_and(|s| area.as_deref() == Some(&*s)))
        });
        let press = (time, event.isARepeat());
        full.with_page.set(to_page.then_some(press));
        self.escape(&window, press, if to_page { EscapeOrigin::ReachingPage } else { EscapeOrigin::Window })
    }

    /// The press on its way to a page of the browser window came back unused (as a key or as
    /// `cancelOperation:`). True: the press is used up.
    pub(crate) fn escape_left_by_page(&self) -> bool {
        let Some(window) = self.ivars().window.borrow().clone() else { return false };
        let Some(press) = self.ivars().full.with_page.take() else { return false };
        self.escape(&window, press, EscapeOrigin::PageLeftIt)
    }

    /// `press`: its event time, and whether the key is held.
    fn escape(&self, window: &NSWindow, press: (f64, bool), origin: EscapeOrigin) -> bool {
        let full = &self.ivars().full;
        let own_field = window.firstResponder().is_some_and(|r| r.downcast_ref::<NSText>().is_some());
        let shown = EscapeWindow {
            full_screen: in_full_screen(window),
            page_full_screen: self.ivars().pages.borrow().values().any(|p| unsafe { p.fullscreenState() } != WKFullscreenState::NotInFullscreen),
            library_shown: self.library_page().is_some(),
            page_shown: !self.ivars().split.shown.borrow().is_empty(),
            transitioning: full.state.get().transitioning(),
            // The command bar and a Peek close on Esc themselves (View ▸ Close Library).
            editing_text: own_field || self.bar_is_open() || self.peek_is_open(),
            hint_shown: self.toast_text() == Some(again_hint()),
        };
        let mut escape = full.escape.get();
        let outcome = escape.press(press.0, crate::library::TOAST_SECONDS, press.1, origin, shown);
        full.escape.set(escape);
        match outcome {
            EscapeOutcome::NotMine => false,
            EscapeOutcome::Ignore => true,
            EscapeOutcome::OfferAgain => {
                self.show_hint(&again_hint());
                true
            }
            EscapeOutcome::ExitFullScreen => {
                self.hide_full_screen_hints();
                window.toggleFullScreen(None);
                true
            }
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
                if let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate) {
                    app.ivars().full.restoring.set(true);
                }
                window.toggleFullScreen(None);
            }
        });
    }
}
