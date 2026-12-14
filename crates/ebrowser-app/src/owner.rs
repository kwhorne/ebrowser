//! Settings ▸ Passwords: Show and Copy, each behind the Mac's owner check (Touch ID, an Apple
//! Watch or the login password, as macOS offers), which then holds for a minute.

use std::cell::{Cell, RefCell};
use std::time::Instant;

use ebrowser_core::codec::Id;
use ebrowser_core::reveal::{self, Begin, OwnerCheck};
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{DefinedClass, MainThreadMarker};
use objc2_app_kit::{NSButton, NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{LAContext, LAPolicy};
use zeroize::Zeroizing;

use crate::AppDelegate;

/// What runs once the owner check passes.
type AfterCheck = Box<dyn FnOnce(&AppDelegate)>;

/// What Show and Copy keep.
#[derive(Default)]
pub struct OwnerIvars {
    check: RefCell<OwnerCheck>,
    /// The context of the check under way: released, the system would cancel it.
    context: RefCell<Option<Retained<LAContext>>>,
    /// What runs once the check passes.
    then: RefCell<Option<AfterCheck>>,
    /// The login shown, with its password; wiped when hidden.
    pub shown: RefCell<Option<(Id, Zeroizing<String>)>>,
    /// Counts shows, so a timer from an earlier one leaves a later one alone.
    shown_count: Cell<u64>,
    /// The pasteboard's change count right after a copy, while the copy may be there.
    copied: Cell<Option<isize>>,
}

/// Marks the clipboard's contents as secret to clipboard managers (nspasteboard.org).
const CONCEALED: &str = "org.nspasteboard.ConcealedType";

/// A debug build can be told the answer, so a test never waits on a real Touch ID prompt.
fn test_answer() -> Option<bool> {
    if !cfg!(debug_assertions) {
        return None;
    }
    match std::env::var("EBROWSER_TEST_OWNER").ok()?.as_str() {
        "allow" => Some(true),
        "deny" => Some(false),
        _ => None,
    }
}

/// The clipboard. A debug build can be given a pasteboard of its own, so a test never touches
/// the one the person at the Mac is using.
pub(crate) fn clipboard() -> Retained<NSPasteboard> {
    if cfg!(debug_assertions)
        && let Some(name) = std::env::var("EBROWSER_TEST_PASTEBOARD").ok().filter(|n| !n.is_empty())
    {
        return NSPasteboard::pasteboardWithName(&NSString::from_str(&name));
    }
    NSPasteboard::generalPasteboard()
}

impl AppDelegate {
    /// Runs `then` once the owner has confirmed, at once if they did within the minute. macOS
    /// shows "ebrowser is trying to <reason>." A click while the prompt is open does nothing.
    fn check_owner(&self, reason: &str, then: impl FnOnce(&AppDelegate) + 'static) {
        let owner = &self.ivars().settings_ui.owner;
        match owner.check.borrow_mut().begin(Instant::now()) {
            Begin::Go => return then(self),
            Begin::Busy => return,
            Begin::Ask => {}
        }
        *owner.then.borrow_mut() = Some(Box::new(then));
        if let Some(answer) = test_answer() {
            self.owner_answered(answer);
            return;
        }
        let context = unsafe { LAContext::new() };
        if let Err(e) = unsafe { context.canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthentication) } {
            eprintln!("ebrowser: the owner check is unavailable ({})", e.code());
            self.owner_answered(false);
            crate::ui::ask(
                self.mtm(),
                "ebrowser can't confirm it's you",
                "Showing or copying a password needs Touch ID or a login password on this Mac.",
                "OK",
                &[],
            );
            return;
        }
        // Answered on another thread; the rest happens on the main thread.
        let reply = block2::RcBlock::new(|passed: Bool, _error: *mut NSError| {
            let passed = passed.as_bool();
            crate::work::on_main(move |app| app.owner_answered(passed));
        });
        *owner.context.borrow_mut() = Some(context.clone());
        unsafe { context.evaluatePolicy_localizedReason_reply(LAPolicy::DeviceOwnerAuthentication, &NSString::from_str(reason), &reply) };
    }

    fn owner_answered(&self, passed: bool) {
        let owner = &self.ivars().settings_ui.owner;
        owner.check.borrow_mut().answered(passed, Instant::now());
        owner.context.borrow_mut().take();
        let then = owner.then.borrow_mut().take();
        if passed && let Some(then) = then {
            then(self);
        }
    }

    /// The decrypted password of a saved login, if it is still there.
    fn login_password(&self, id: Id, key: &ebrowser_core::passwords::LoginKey) -> Option<Zeroizing<String>> {
        let store = self.ivars().logins.store.borrow();
        store.logins.iter().find(|l| l.id == id).and_then(|l| l.password(key)).map(Zeroizing::new)
    }

    fn login_site(&self, id: Id) -> Option<String> {
        self.ivars().logins.store.borrow().logins.iter().find(|l| l.id == id).map(|l| l.site())
    }

    /// Show (or Hide) on a row.
    pub(crate) fn toggle_shown_password(&self, button: &NSButton) {
        let Some(id) = crate::ui::mark_of(button).and_then(|m| m.parse::<Id>().ok()) else { return };
        if self.shown_login() == Some(id) {
            self.hide_shown_password();
            return;
        }
        let Some(site) = self.login_site(id) else { return };
        self.check_owner(&format!("show the password for {site}"), move |app| {
            app.with_own_key(move |app, key| {
                let Some(password) = app.login_password(id, key) else { return };
                let owner = &app.ivars().settings_ui.owner;
                *owner.shown.borrow_mut() = Some((id, password));
                let count = owner.shown_count.get() + 1;
                owner.shown_count.set(count);
                app.refresh_logins();
                crate::ui::after(reveal::SHOWN_FOR, move || {
                    let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate) else { return };
                    if app.ivars().settings_ui.owner.shown_count.get() == count {
                        app.hide_shown_password();
                    }
                });
            });
        });
    }

    pub(crate) fn shown_login(&self) -> Option<Id> {
        self.ivars().settings_ui.owner.shown.borrow().as_ref().map(|(id, _)| *id)
    }

    /// Hides a shown password (and wipes it). The list is drawn again when something was shown.
    pub(crate) fn hide_shown_password(&self) {
        let was = self.ivars().settings_ui.owner.shown.borrow_mut().take();
        if was.is_some() {
            self.refresh_logins();
        }
    }

    /// Copy on a row.
    pub(crate) fn copy_password(&self, button: &NSButton) {
        let Some(id) = crate::ui::mark_of(button).and_then(|m| m.parse::<Id>().ok()) else { return };
        let Some(site) = self.login_site(id) else { return };
        self.check_owner(&format!("copy the password for {site}"), move |app| {
            app.with_own_key(move |app, key| {
                let Some(password) = app.login_password(id, key) else { return };
                let board = clipboard();
                board.clearContents();
                board.setString_forType(&NSString::from_str(&password), unsafe { NSPasteboardTypeString });
                board.setString_forType(&NSString::from_str(""), &NSString::from_str(CONCEALED));
                let count = board.changeCount();
                app.ivars().settings_ui.owner.copied.set(Some(count));
                app.set_logins_note(&format!("Copied the password for {site}. It leaves the clipboard in {} seconds.", reveal::COPIED_FOR.as_secs()));
                crate::ui::after(reveal::COPIED_FOR, move || {
                    if let Some(app) = MainThreadMarker::new().and_then(crate::little::app_delegate) {
                        app.clear_copied_password(count);
                    }
                });
            });
        });
    }

    /// Clears the clipboard if it still holds the password copied at `count`.
    fn clear_copied_password(&self, count: isize) {
        let owner = &self.ivars().settings_ui.owner;
        if owner.copied.get() != Some(count) {
            return;
        }
        owner.copied.set(None);
        let board = clipboard();
        if reveal::still_ours(count, board.changeCount()) {
            board.clearContents();
        }
        self.set_logins_note("");
    }

    /// At quit and when Settings closes: nothing shown stays, and a copy still on the clipboard
    /// goes (at quit no timer would clear it). The next Show or Copy asks again.
    pub(crate) fn forget_revealed(&self, clear_clipboard: bool) {
        self.ivars().settings_ui.owner.check.borrow_mut().forget();
        self.hide_shown_password();
        if clear_clipboard && let Some(count) = self.ivars().settings_ui.owner.copied.get() {
            self.clear_copied_password(count);
        }
    }
}
