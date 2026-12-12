//! Saved passwords in pages: the Keychain secrets, logins.json, and filling a login form. A script
//! in WebKit's client world (pages can't see or call it) asks for a login when a password field,
//! or the field for the user before it, gets the focus in a page's main frame; the app answers
//! with the saved login for that frame's own origin, never one the page names.

use std::cell::{OnceCell, RefCell};

use ebrowser_core::Timestamp;
use ebrowser_core::passwords::{self, Key, LoginStore, SaveOffer};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_foundation::{NSDictionary, NSObject, NSObjectProtocol, NSString};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSBox, NSBoxType, NSButton, NSColor, NSFont, NSTitlePosition};
use objc2_web_kit::{
    WKContentWorld, WKScriptMessage, WKScriptMessageHandler, WKUserContentController, WKUserScript, WKUserScriptInjectionTime,
    WKWebView, WKWebViewConfiguration,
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
    window.webkit.messageHandlers.ebrowserLogins.postMessage({ kind: 'fill', typed: f.user ? f.user.value : '' });
  }, true);
  // A sign-in: the form sent, a button clicked or Enter in it. A button that only shows the
  // password is harmless: nothing is offered until the page moves on or its form goes. A form with three password
  // fields changes a password (the new one is the second); with two it makes an account.
  let sent = '';
  let watching = null;
  function capture(form) {
    const scope = form || document;
    const pws = Array.from(scope.querySelectorAll('input[type="password"]')).filter(p => p.value);
    if (!pws.length) return;
    const pw = pws.length >= 3 ? pws[1] : pws[pws.length - 1];
    const inputs = Array.from(scope.querySelectorAll('input'));
    const user = inputs.slice(0, inputs.indexOf(pws[0])).reverse()
      .find(i => kinds.includes((i.getAttribute('type') || '').toLowerCase()) && i.value) || null;
    const username = user ? user.value.trim() : '';
    const key = username + '\u0000' + pw.value;
    if (key === sent) return;
    sent = key;
    window.webkit.messageHandlers.ebrowserLogins.postMessage({ kind: 'submit', username, password: pw.value });
    // A page that signs in without loading another: offered once its password field is gone.
    clearInterval(watching);
    let checks = 0;
    watching = setInterval(() => {
      checks += 1;
      if (!pw.isConnected || pw.offsetParent === null) {
        clearInterval(watching);
        window.webkit.messageHandlers.ebrowserLogins.postMessage({ kind: 'settled' });
      } else if (checks > 20) {
        clearInterval(watching);
      }
    }, 500);
  }
  document.addEventListener('submit', (e) => capture(e.target), true);
  document.addEventListener('click', (e) => {
    const b = e.target instanceof Element ? e.target.closest('button, input[type="submit"], [role="button"]') : null;
    if (!b) return;
    const form = b.form || b.closest('form');
    if ((form || document).querySelector('input[type="password"]')) capture(form);
  }, true);
  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' || !(e.target instanceof HTMLInputElement)) return;
    const form = e.target.form;
    if ((form || document).querySelector('input[type="password"]')) capture(form);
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

/// A sign-in seen in a page, waiting for the page to move on before it is offered. Its password
/// stays in memory only, until the offer is answered.
pub struct PendingLogin {
    page: Retained<WKWebView>,
    realm: String,
    origin_url: String,
    username: String,
    password: String,
    offer: SaveOffer,
    at: std::time::Instant,
}

/// A sign-in the page hasn't moved on from by then is forgotten.
const PENDING_FOR: std::time::Duration = std::time::Duration::from_secs(60);

#[derive(Default)]
pub struct LoginIvars {
    pub store: RefCell<LoginStore>,
    pending: RefCell<Option<PendingLogin>>,
    /// The "Save password?" card while it shows, and what it offers.
    prompt: RefCell<Option<(Retained<NSBox>, PendingLogin)>>,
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

    /// The script's messages, from a page's main frame over https (or http on this Mac): a login
    /// field focused, a sign-in sent, or a page that signed in without loading another.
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
        let body = unsafe { message.body() };
        let field = |name: &str| {
            body.downcast_ref::<NSDictionary>()
                .and_then(|d| d.objectForKey(&NSString::from_str(name)))
                .and_then(|v| v.downcast_ref::<NSString>().map(|s| s.to_string()))
                .unwrap_or_default()
        };
        let Some(page) = (unsafe { message.webView() }) else { return };
        match field("kind").as_str() {
            "submit" => self.sign_in_seen(&page, &realm, &field("username"), &field("password")),
            "settled" => self.offer_pending(&page),
            _ => self.fill_login(&page, &frame, &realm, &field("typed")),
        }
    }

    /// A sign-in sent: kept until the page moves on, when it is offered.
    fn sign_in_seen(&self, page: &WKWebView, realm: &str, username: &str, password: &str) {
        let Some(key) = self.own_key() else { return };
        let offer = self.ivars().logins.store.borrow().offer(realm, username, password, &key);
        if offer == SaveOffer::Nothing {
            *self.ivars().logins.pending.borrow_mut() = None;
            return;
        }
        let origin_url = unsafe { page.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_else(|| realm.to_string());
        *self.ivars().logins.pending.borrow_mut() = Some(PendingLogin {
            page: page.retain(),
            realm: realm.to_string(),
            origin_url,
            username: username.to_string(),
            password: password.to_string(),
            offer,
            at: std::time::Instant::now(),
        });
    }

    /// The page with a sign-in pending loaded another page, or its form went: "Save password?".
    pub(crate) fn offer_pending(&self, page: &WKWebView) {
        let pending = {
            let mut p = self.ivars().logins.pending.borrow_mut();
            if p.as_ref().is_none_or(|p| &*p.page != page) {
                return;
            }
            p.take().filter(|p| p.at.elapsed() < PENDING_FOR)
        };
        if let Some(pending) = pending {
            self.show_save_prompt(pending);
        }
    }

    fn fill_login(&self, page: &WKWebView, frame: &objc2_web_kit::WKFrameInfo, realm: &str, typed: &str) {
        let Some(key) = self.own_key() else { return };
        let login = {
            let store = self.ivars().logins.store.borrow();
            let matches = store.matching(realm);
            passwords::pick(&matches, typed).and_then(|l| l.password(&key).map(|p| (l.username.clone(), p)))
        };
        let Some((username, password)) = login else { return };
        let mtm = self.mtm();
        let world = unsafe { WKContentWorld::defaultClientWorld(mtm) };
        let keys = [NSString::from_str("username"), NSString::from_str("password")];
        let values: [Retained<AnyObject>; 2] = [NSString::from_str(&username).into(), NSString::from_str(&password).into()];
        let args = NSDictionary::from_retained_objects(&[&*keys[0], &*keys[1]], &values);
        unsafe {
            page.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
                &NSString::from_str("window.__ebrowserFill(username, password)"),
                Some(&args),
                Some(frame),
                &world,
                None,
            );
        }
    }
}

const CARD_WIDTH: f64 = 320.0;
const CARD_HEIGHT: f64 = 112.0;
const CARD_MARGIN: f64 = 12.0;

/// The card's answers, by button tag.
pub const ANSWER_SAVE: isize = 1;
pub const ANSWER_NEVER: isize = 2;
pub const ANSWER_NOT_NOW: isize = 3;

impl AppDelegate {
    /// "Save password for example.com?" (or Update), in the top-right corner of the page.
    fn show_save_prompt(&self, pending: PendingLogin) {
        self.dismiss_save_prompt();
        let mtm = self.mtm();
        let Some(window) = pending.page.window() else { return };
        let Some(content) = window.contentView() else { return };
        let page_frame = pending.page.convertRect_toView(pending.page.bounds(), Some(&content));
        let x = page_frame.origin.x + page_frame.size.width - CARD_WIDTH - CARD_MARGIN;
        let y = page_frame.origin.y + page_frame.size.height - CARD_HEIGHT - CARD_MARGIN;
        let card = NSBox::initWithFrame(NSBox::alloc(mtm), crate::ui::rect(x, y, CARD_WIDTH, CARD_HEIGHT));
        card.setBoxType(NSBoxType::Custom);
        card.setTitlePosition(NSTitlePosition::NoTitle);
        card.setCornerRadius(12.0);
        card.setBorderWidth(1.0);
        card.setBorderColor(&NSColor::separatorColor());
        card.setFillColor(&NSColor::windowBackgroundColor());
        card.setContentViewMargins(objc2_foundation::NSSize::new(0.0, 0.0));
        card.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinXMargin | NSAutoresizingMaskOptions::ViewMinYMargin);
        card.setWantsLayer(true);
        if let Some(layer) = card.layer() {
            layer.setShadowOpacity(0.25);
            layer.setShadowRadius(12.0);
        }
        let inner = crate::ui::FlippedView::new(mtm, crate::ui::rect(0.0, 0.0, CARD_WIDTH, CARD_HEIGHT));
        card.setContentView(Some(&inner));
        let site = ebrowser_core::url::host(&pending.realm).map(|h| h.trim_start_matches("www.").to_string()).unwrap_or_default();
        let update = matches!(pending.offer, SaveOffer::Update(_));
        let title = if update { format!("Update password for {site}?") } else { format!("Save password for {site}?") };
        let heading = crate::ui::label(mtm, &title, &NSFont::boldSystemFontOfSize(13.0), &NSColor::labelColor());
        heading.setFrame(crate::ui::rect(16.0, 14.0, CARD_WIDTH - 32.0, 18.0));
        inner.addSubview(&heading);
        let who = if pending.username.is_empty() { "No user name".to_string() } else { pending.username.clone() };
        let detail = crate::ui::label(mtm, &format!("{who}  ·  {}", "•".repeat(pending.password.chars().count().min(12))), &NSFont::systemFontOfSize(12.0), &NSColor::secondaryLabelColor());
        detail.setFrame(crate::ui::rect(16.0, 36.0, CARD_WIDTH - 32.0, 16.0));
        inner.addSubview(&detail);
        let target = self.as_any();
        let mut right = CARD_WIDTH - 14.0;
        let mut buttons: Vec<(&str, isize, bool)> = vec![(if update { "Update" } else { "Save" }, ANSWER_SAVE, true), ("Not Now", ANSWER_NOT_NOW, false)];
        if !update {
            buttons.push(("Never", ANSWER_NEVER, false));
        }
        for (title, tag, default) in buttons {
            let b = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(target), Some(objc2::sel!(savePasswordAnswer:)), mtm) };
            b.sizeToFit();
            let w = b.frame().size.width.max(72.0);
            right -= w;
            b.setFrame(crate::ui::rect(right, 66.0, w, 30.0));
            b.setTag(tag);
            if default {
                b.setKeyEquivalent(&NSString::from_str("\r"));
            }
            inner.addSubview(&b);
            right -= 8.0;
        }
        content.addSubview_positioned_relativeTo(&card, objc2_app_kit::NSWindowOrderingMode::Above, None);
        *self.ivars().logins.prompt.borrow_mut() = Some((card, pending));
    }

    pub(crate) fn dismiss_save_prompt(&self) {
        if let Some((card, _)) = self.ivars().logins.prompt.borrow_mut().take() {
            card.removeFromSuperview();
        }
    }

    pub(crate) fn save_password_answer(&self, tag: isize) {
        let Some((card, pending)) = self.ivars().logins.prompt.borrow_mut().take() else { return };
        card.removeFromSuperview();
        let Some(key) = self.own_key() else { return };
        {
            let mut store = self.ivars().logins.store.borrow_mut();
            match (tag, pending.offer) {
                (ANSWER_SAVE, SaveOffer::Update(id)) => {
                    store.update_password(id, &pending.password, &key, Timestamp::now());
                }
                (ANSWER_SAVE, _) => {
                    store.save(&pending.realm, &pending.origin_url, &pending.username, &pending.password, &key, Timestamp::now());
                }
                (ANSWER_NEVER, _) => store.never(&pending.realm),
                _ => return,
            }
        }
        self.save_logins();
        self.refresh_settings_logins();
    }
}
