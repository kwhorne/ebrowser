//! What a page asks of the person (Cra's WebKitBrowser, "Dialogs and permissions"): alert(),
//! confirm() and prompt() as sheets on the page's window, "This page says" or "example.com says";
//! a file input's open panel; and the camera and microphone behind Arc's question, "Allow
//! meet.google.com to access your camera, microphone?". A page outside a window gets the
//! answer of a dialog closed: nothing chosen, Cancel, no.

use block2::RcBlock;
use ebrowser_core::permission;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{DefinedClass, Message};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSModalResponse, NSModalResponseOK, NSOpenPanel, NSTextField, NSWindow};
use objc2_foundation::{NSArray, NSString, NSURL};
use objc2_web_kit::{WKFrameInfo, WKMediaCaptureType, WKOpenPanelParameters, WKPermissionDecision, WKSecurityOrigin, WKWebView};

use crate::AppDelegate;
use crate::ui::rect;

/// "example.com says", or "This page says" for a page with no host (a file, about:blank).
fn speaker(frame: &WKFrameInfo) -> String {
    let host = unsafe { frame.securityOrigin().host() }.to_string();
    if host.is_empty() { "This page says".into() } else { format!("{host} says") }
}

impl AppDelegate {
    fn sheet_alert(&self, message: &str, title: &str, buttons: &[&str]) -> Retained<NSAlert> {
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        for b in buttons {
            alert.addButtonWithTitle(&NSString::from_str(b));
        }
        alert
    }

    /// The window a page's sheet hangs from: the page's own, while it is in one.
    fn sheet_window(page: &WKWebView) -> Option<Retained<NSWindow>> {
        page.window()
    }

    pub(crate) fn js_alert(&self, page: &WKWebView, message: &NSString, frame: &WKFrameInfo, done: RcBlock<dyn Fn()>) {
        let Some(window) = Self::sheet_window(page) else { return done.call(()) };
        let alert = self.sheet_alert(&message.to_string(), &speaker(frame), &["OK"]);
        let block = RcBlock::new(move |_: NSModalResponse| done.call(()));
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
    }

    pub(crate) fn js_confirm(&self, page: &WKWebView, message: &NSString, frame: &WKFrameInfo, done: RcBlock<dyn Fn(Bool)>) {
        let Some(window) = Self::sheet_window(page) else { return done.call((Bool::NO,)) };
        let alert = self.sheet_alert(&message.to_string(), &speaker(frame), &["OK", "Cancel"]);
        let block = RcBlock::new(move |r: NSModalResponse| done.call((Bool::new(r == NSAlertFirstButtonReturn),)));
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
    }

    pub(crate) fn js_prompt(
        &self,
        page: &WKWebView,
        prompt: &NSString,
        default_text: Option<&NSString>,
        frame: &WKFrameInfo,
        done: RcBlock<dyn Fn(*mut NSString)>,
    ) {
        let Some(window) = Self::sheet_window(page) else { return done.call((std::ptr::null_mut(),)) };
        let alert = self.sheet_alert(&prompt.to_string(), &speaker(frame), &["OK", "Cancel"]);
        let field = NSTextField::textFieldWithString(default_text.unwrap_or(&NSString::from_str("")), self.mtm());
        field.setFrame(rect(0.0, 0.0, 260.0, 24.0));
        alert.setAccessoryView(Some(&field));
        alert.window().setInitialFirstResponder(Some(&field));
        let block = RcBlock::new(move |r: NSModalResponse| {
            if r == NSAlertFirstButtonReturn {
                let text = field.stringValue();
                done.call((Retained::as_ptr(&text) as *mut NSString,));
            } else {
                done.call((std::ptr::null_mut(),));
            }
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
    }

    /// A file input: macOS's open panel as a sheet, one file or several, folders when it takes them.
    pub(crate) fn open_panel(&self, page: &WKWebView, parameters: &WKOpenPanelParameters, done: RcBlock<dyn Fn(*mut NSArray<NSURL>)>) {
        let Some(window) = Self::sheet_window(page) else { return done.call((std::ptr::null_mut(),)) };
        let panel = NSOpenPanel::openPanel(self.mtm());
        unsafe {
            panel.setAllowsMultipleSelection(parameters.allowsMultipleSelection());
            panel.setCanChooseDirectories(parameters.allowsDirectories());
        }
        panel.setCanChooseFiles(true);
        let chosen = panel.clone();
        let block = RcBlock::new(move |r: NSModalResponse| {
            if r == NSModalResponseOK {
                let urls = chosen.URLs();
                done.call((Retained::as_ptr(&urls) as *mut NSArray<NSURL>,));
            } else {
                done.call((std::ptr::null_mut(),));
            }
        });
        panel.beginSheetModalForWindow_completionHandler(&window, &block);
    }

    /// The camera or microphone: Arc's question with Allow and Not Now. Allow holds for the site
    /// until the app quits.
    pub(crate) fn media_capture(&self, page: &WKWebView, origin: &WKSecurityOrigin, kind: WKMediaCaptureType, done: RcBlock<dyn Fn(WKPermissionDecision)>) {
        let kinds = match kind {
            WKMediaCaptureType::Camera => permission::CAMERA,
            WKMediaCaptureType::Microphone => permission::MICROPHONE,
            _ => permission::CAMERA | permission::MICROPHONE,
        };
        let site = unsafe { permission::origin(&origin.protocol().to_string(), &origin.host().to_string(), origin.port() as i64) };
        if self.ivars().granted.borrow().covers(&site, kinds) {
            return done.call((WKPermissionDecision::Grant,));
        }
        let Some(window) = Self::sheet_window(page) else { return done.call((WKPermissionDecision::Deny,)) };
        let alert = self.sheet_alert("", &permission::question(&site, kinds), &["Allow", "Not Now"]);
        if let Some(image) = crate::ui::symbol(permission::symbol(kinds)) {
            unsafe { alert.setIcon(Some(&image)) };
        }
        let this = self.retain();
        let block = RcBlock::new(move |r: NSModalResponse| {
            let allowed = r == NSAlertFirstButtonReturn;
            if allowed {
                this.ivars().granted.borrow_mut().allow(&site, kinds);
            }
            done.call((if allowed { WKPermissionDecision::Grant } else { WKPermissionDecision::Deny },));
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
    }
}
