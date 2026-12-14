//! Settings ▸ Privacy ▸ Always use secure connections (Cra's httpsOnly): a page's plain-http
//! address on a public host loads over https instead. When the https load fails, a warning asks
//! before the site opens over http, which is then let through for the rest of the session.
//! Addresses on your own network load as they are.

use crate::AppDelegate;
use objc2::DefinedClass;
use objc2_web_kit::{WKNavigationAction, WKWebView};

fn key(page: &WKWebView) -> usize {
    page as *const WKWebView as usize
}

impl AppDelegate {
    /// The https address to load instead of `action`'s, for a page's own frame.
    pub(crate) fn secure_upgrade(&self, page: &WKWebView, action: &WKNavigationAction) -> Option<String> {
        if !self.ivars().settings.borrow().https_only {
            return None;
        }
        let main = unsafe { action.targetFrame() }.is_some_and(|f| unsafe { f.isMainFrame() });
        if !main {
            return None;
        }
        let url = unsafe { action.request().URL() }?.absoluteString()?.to_string();
        let host = ebrowser_core::url::host(&url)?.to_lowercase();
        if self.ivars().http_allowed.borrow().contains(&host) {
            return None;
        }
        let secure = ebrowser_core::typed::https_upgrade(&url)?;
        self.ivars().https_pending.borrow_mut().insert(key(page), url);
        Some(secure)
    }

    /// The https load ended before it began: a warning, and the http site if asked for.
    pub(crate) fn secure_load_failed(&self, page: &WKWebView, error: &objc2_foundation::NSError) {
        let Some(http) = self.ivars().https_pending.borrow_mut().remove(&key(page)) else { return };
        // Stopped, or replaced by another load: nothing to warn about.
        if error.code() == -999 {
            return;
        }
        let host = ebrowser_core::url::host(&http).unwrap_or(&http).to_string();
        let message = format!("{host} doesn’t support a secure connection");
        let info = "ebrowser tried to load it over HTTPS and couldn’t. Over plain HTTP, others on the network can see and change what you send and receive.";
        if crate::ui::ask(self.mtm(), &message, info, "Continue to Site", &[]).is_some() {
            self.ivars().http_allowed.borrow_mut().insert(host.to_lowercase());
            crate::load(page, &http);
        }
    }
}
