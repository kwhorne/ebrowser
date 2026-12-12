//! Saved passwords in pages: the Keychain secrets, logins.json, and filling a login form. A script
//! in WebKit's client world (pages can't see or call it) asks for a login when a password field,
//! or the field for the user before it, gets the focus in a page's main frame; the app answers
//! with the saved login for that frame's own origin, never one the page names.

use std::cell::{OnceCell, RefCell};

use ebrowser_core::passwords::{self, Key, LoginStore};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSDictionary, NSObject, NSObjectProtocol, NSString};
use objc2_web_kit::{
    WKContentWorld, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
    WKWebViewConfiguration,
};

use crate::{AppDelegate, data_folder};

const HANDLER: &str = "ebrowserLogins";
/// The Keychain item whose secret encrypts logins.json, as Chromium keeps "Chrome Safe Storage".
const OWN_SERVICE: &str = "ebrowser Safe Storage";
const OWN_ACCOUNT: &str = "ebrowser";
const ARC_SERVICE: &str = "Arc Safe Storage";
const ARC_ACCOUNT: &str = "Arc";

/// Finds the form's password field and the user field before it; on focus asks for a login,
/// and fills the pair it is given. Values are set through the input's own setter and announced,
/// so frameworks that watch input events see them.
const SCRIPT: &str = r#"
(() => {
  if (window.top !== window) return;
  const kinds = ['text', 'email', 'tel', ''];
  let pair = null;
  function find(from) {
    const scope = from.form || document;
    const pw = scope.querySelector('input[type="password"]:not([autocomplete="new-password"])');
    if (!pw) return null;
    const inputs = Array.from(scope.querySelectorAll('input'));
    const user = inputs.slice(0, inputs.indexOf(pw)).reverse()
      .find(i => kinds.includes((i.getAttribute('type') || '').toLowerCase()) && i.offsetParent !== null) || null;
    return { pw, user };
  }
  document.addEventListener('focusin', (e) => {
    const t = e.target;
    if (!(t instanceof HTMLInputElement)) return;
    const f = find(t);
    if (!f || (t !== f.pw && t !== f.user) || f.pw.value) return;
    pair = f;
    window.webkit.messageHandlers.ebrowserLogins.postMessage({ typed: f.user ? f.user.value : '' });
  }, true);
  window.__ebrowserFill = (username, password) => {
    if (!pair) return;
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const put = (el, v) => {
      setter.call(el, v);
      el.dispatchEvent(new Event('input', { bubbles: true }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
    };
    if (pair.user && pair.user.value !== username) put(pair.user, username);
    put(pair.pw, password);
  };
})();
"#;

#[derive(Default)]
pub struct LoginIvars {
    pub store: RefCell<LoginStore>,
    controller: OnceCell<Retained<WKUserContentController>>,
    /// ebrowser's key, read from the Keychain once.
    key: OnceCell<Option<Key>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBLoginFiller"]
    struct LoginFiller;

    unsafe impl NSObjectProtocol for LoginFiller {}

    unsafe impl WKScriptMessageHandler for LoginFiller {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn did_receive(&self, _controller: &WKUserContentController, message: &WKScriptMessage) {
            if let Some(app) = crate::little::app_delegate(self.mtm()) {
                app.login_asked(message);
            }
        }
    }
);

impl LoginFiller {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

/// A debug build can be given its secrets, so a test never reads this Mac's Keychain.
fn test_secret(name: &str) -> Option<String> {
    if cfg!(debug_assertions) { std::env::var(name).ok().filter(|s| !s.is_empty()) } else { None }
}

/// Arc's "Arc Safe Storage" secret: macOS asks the user to allow it.
pub fn arc_secret() -> Result<String, String> {
    if let Some(s) = test_secret("EBROWSER_TEST_ARC_SECRET") {
        return Ok(s);
    }
    security_framework::passwords::get_generic_password(ARC_SERVICE, ARC_ACCOUNT)
        .map_err(|e| format!("macOS did not unlock Arc's passwords ({}).", e.code()))
        .and_then(|b| String::from_utf8(b).map_err(|_| "Arc's Keychain secret is unreadable.".into()))
}

/// ebrowser's own secret, made the first time it is needed.
fn own_secret() -> Option<String> {
    if let Some(s) = test_secret("EBROWSER_TEST_SECRET") {
        return Some(s);
    }
    match security_framework::passwords::get_generic_password(OWN_SERVICE, OWN_ACCOUNT) {
        Ok(b) => String::from_utf8(b).ok(),
        // errSecItemNotFound: the first time.
        Err(e) if e.code() == -25300 => {
            let mut bytes = [0u8; 16];
            security_framework::random::SecRandom::default().copy_bytes(&mut bytes).ok()?;
            use base64::Engine;
            let secret = base64::engine::general_purpose::STANDARD.encode(bytes);
            security_framework::passwords::set_generic_password(OWN_SERVICE, OWN_ACCOUNT, secret.as_bytes()).ok()?;
            Some(secret)
        }
        Err(e) => {
            eprintln!("ebrowser: reading the {OWN_SERVICE} Keychain item failed ({})", e.code());
            None
        }
    }
}

impl AppDelegate {
    pub(crate) fn own_key(&self) -> Option<Key> {
        *self.ivars().logins.key.get_or_init(|| own_secret().map(|s| passwords::chromium_key(&s)))
    }

    pub(crate) fn load_logins(&self) {
        let (store, _) = crate::load_file(&data_folder().join("logins.json"), LoginStore::default);
        *self.ivars().logins.store.borrow_mut() = store;
    }

    pub(crate) fn save_logins(&self) {
        if let Err(e) = passwords::save_store(&data_folder().join("logins.json"), &self.ivars().logins.store.borrow()) {
            eprintln!("ebrowser: could not save logins.json: {e}");
        }
    }

    /// Every page's configuration: the login script and its handler, shared by all pages.
    pub(crate) fn page_configuration(&self) -> Retained<WKWebViewConfiguration> {
        let mtm = self.mtm();
        let config = unsafe { WKWebViewConfiguration::new(mtm) };
        let controller = self.ivars().logins.controller.get_or_init(|| {
            let controller = unsafe { WKUserContentController::new(mtm) };
            let world = unsafe { WKContentWorld::defaultClientWorld(mtm) };
            let script = unsafe {
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(SCRIPT),
                    WKUserScriptInjectionTime::AtDocumentEnd,
                    true,
                    &world,
                )
            };
            unsafe {
                controller.addUserScript(&script);
                controller.addScriptMessageHandler_contentWorld_name(
                    ProtocolObject::from_ref(&*LoginFiller::new(mtm)),
                    &world,
                    &NSString::from_str(HANDLER),
                );
            }
            controller
        });
        unsafe { config.setUserContentController(controller) };
        config
    }

    /// A login field got the focus: the saved login for the frame's own origin, over https (or
    /// http on this Mac), filled into that frame.
    fn login_asked(&self, message: &WKScriptMessage) {
        let frame = unsafe { message.frameInfo() };
        if !unsafe { frame.isMainFrame() } {
            return;
        }
        let origin = unsafe { frame.securityOrigin() };
        let scheme = unsafe { origin.protocol() }.to_string();
        let host = unsafe { origin.host() }.to_string();
        let port = u16::try_from(unsafe { origin.port() }).ok();
        let local = host == "localhost" || host == "127.0.0.1";
        if !(scheme == "https" || (scheme == "http" && local)) || host.is_empty() {
            return;
        }
        let realm = passwords::realm(&scheme, &host, port);
        let typed = {
            let body = unsafe { message.body() };
            body.downcast_ref::<NSDictionary>()
                .and_then(|d| d.objectForKey(&NSString::from_str("typed")))
                .and_then(|v| v.downcast_ref::<NSString>().map(|s| s.to_string()))
                .unwrap_or_default()
        };
        let Some(key) = self.own_key() else { return };
        let login = {
            let store = self.ivars().logins.store.borrow();
            let matches = store.matching(&realm);
            passwords::pick(&matches, &typed).and_then(|l| l.password(&key).map(|p| (l.username.clone(), p)))
        };
        let Some((username, password)) = login else { return };
        let Some(page) = (unsafe { message.webView() }) else { return };
        let mtm = self.mtm();
        let world = unsafe { WKContentWorld::defaultClientWorld(mtm) };
        let keys = [NSString::from_str("username"), NSString::from_str("password")];
        let values: [Retained<AnyObject>; 2] = [NSString::from_str(&username).into(), NSString::from_str(&password).into()];
        let args = NSDictionary::from_retained_objects(&[&*keys[0], &*keys[1]], &values);
        unsafe {
            page.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str("window.__ebrowserFill(username, password)"),
                Some(&args),
                Some(&frame),
                &world,
                None,
            );
        }
    }
}
