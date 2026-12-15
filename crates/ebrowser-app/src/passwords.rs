//! Saved passwords in pages: the Keychain secrets, logins.json, and filling a login form. A script
//! in WebKit's client world (pages can't see or call it) asks for a login when a password field,
//! or the field for the user before it, gets the focus in a page's main frame; the app answers
//! with the saved login for that frame's own origin, never one the page names.

use zeroize::Zeroizing;
use std::cell::{OnceCell, RefCell};
use std::time::Instant;

use ebrowser_core::{Id, Timestamp};
use ebrowser_core::passwords::{self, LoginKey, LoginStore, SaveOffer};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send};
use objc2_foundation::{NSDictionary, NSObject, NSObjectProtocol, NSString};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAutoresizingMaskOptions, NSBox, NSBoxType, NSButton, NSColor, NSFont, NSTitlePosition};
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

/// Finds the form's password field and the user field before it; when the user focuses one that
/// is visible, asks for a login; the app asks the user before it fills. "The user" means a real
/// press or key just now: WebKit marks focus and submit events a page causes itself (`focus()`,
/// `requestSubmit()`) as trusted, but no page can make a trusted pointer or key event. Values are set through the input's own setter and announced, so frameworks that watch
/// input events see them.
const SCRIPT: &str = r#"
(() => {
  if (window.top !== window) return;
  const kinds = ['text', 'email', 'tel', ''];
  let pair = null;
  // Shown and big enough to see: a page can't have a hidden field filled.
  const seen = (el) => {
    if (!el.isConnected || el.offsetParent === null) return false;
    const r = el.getBoundingClientRect();
    const s = getComputedStyle(el);
    return r.width >= 4 && r.height >= 4 && s.visibility === 'visible' && Number(s.opacity) > 0.1;
  };
  function find(from) {
    const scope = from.form || document;
    const pw = Array.from(scope.querySelectorAll('input[type="password"]:not([autocomplete="new-password"])')).find(seen);
    if (!pw) return null;
    const inputs = Array.from(scope.querySelectorAll('input'));
    const user = inputs.slice(0, inputs.indexOf(pw)).reverse()
      .find(i => kinds.includes((i.getAttribute('type') || '').toLowerCase()) && seen(i)) || null;
    return { pw, user };
  }
  // The last real press and key, to tell the user's focus and submit from the page's own.
  let press = { at: 0, target: null };
  let key = { at: 0, key: '', target: null };
  document.addEventListener('pointerdown', (e) => {
    if (e.isTrusted) press = { at: performance.now(), target: e.target };
  }, true);
  document.addEventListener('keydown', (e) => {
    if (e.isTrusted) key = { at: performance.now(), key: e.key, target: e.target };
  }, true);
  const lately = (g) => performance.now() - g.at < 1000;
  const inside = (node, scope) => node instanceof Node && (scope === document ? node.isConnected : scope.contains(node));
  // Pressed on the field or its label, or tabbed to it from a field of the same form.
  function userFocused(t, e) {
    if (lately(press) && press.target instanceof Node) {
      if (press.target === t || t.contains(press.target)) return true;
      const label = press.target instanceof Element ? press.target.closest('label') : null;
      if (label && label.control === t) return true;
    }
    if (lately(key) && key.key === 'Tab') {
      const from = e.relatedTarget;
      return from instanceof HTMLInputElement && from !== t && inside(from, t.form || document);
    }
    return false;
  }
  // The form sent by a press inside it or Enter in it, just now.
  function userSent(form) {
    if (lately(press) && inside(press.target, form)) return true;
    return lately(key) && key.key === 'Enter' && inside(key.target, form);
  }
  let asked = null;
  let askedTyped = '';
  document.addEventListener('focusin', (e) => {
    const t = e.target;
    if (!e.isTrusted || !(t instanceof HTMLInputElement) || !userFocused(t, e)) return;
    const f = find(t);
    if (!f || (t !== f.pw && t !== f.user) || f.pw.value) return;
    const typed = f.user ? f.user.value : '';
    // Asked once per field and user name: the user said no, or it was filled. Another name
    // typed since (a second account) is asked about again.
    if (asked === f.pw && askedTyped === typed) return;
    asked = f.pw;
    askedTyped = typed;
    pair = f;
    window.webkit.messageHandlers.ebrowserLogins.postMessage({ kind: 'fill', typed });
  }, true);
  // A sign-in, by the user's own hand: the form sent, a button that sends it clicked, or Enter
  // in it. Nothing is offered until the page moves on or its form goes. A form with three
  // password fields changes a password (the new one is the second); with two it makes an account.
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
  document.addEventListener('submit', (e) => {
    if (e.isTrusted && e.target instanceof HTMLFormElement && userSent(e.target)) capture(e.target);
  }, true);
  // A button that only shows the password, cancels or goes back is not a sign-in.
  const notSending = /\b(show|hide|reveal|vis|skjul|cancel|avbryt|back|tilbake|forgot|glemt)\b/i;
  document.addEventListener('click', (e) => {
    if (!e.isTrusted) return;
    const b = e.target instanceof Element ? e.target.closest('button, input[type="submit"], [role="button"]') : null;
    if (!b) return;
    const type = (b.getAttribute('type') || '').toLowerCase();
    if (type === 'reset') return;
    const label = [b.textContent, b.getAttribute('aria-label'), b.getAttribute('title'), b.value].filter(Boolean).join(' ');
    if (notSending.test(label)) return;
    const form = b.form || b.closest('form');
    if ((form || document).querySelector('input[type="password"]')) capture(form);
  }, true);
  document.addEventListener('keydown', (e) => {
    if (!e.isTrusted || e.key !== 'Enter' || !(e.target instanceof HTMLInputElement)) return;
    const form = e.target.form;
    if ((form || document).querySelector('input[type="password"]')) capture(form);
  }, true);
  window.__ebrowserFill = (username, password) => {
    if (!pair || !seen(pair.pw)) return;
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
/// stays in memory only, until the offer is answered; then it is wiped (Drop).
pub struct PendingLogin {
    page: Retained<WKWebView>,
    realm: String,
    origin_url: String,
    username: String,
    password: String,
    offer: SaveOffer,
    at: std::time::Instant,
    /// The page's profile: the login is saved there.
    profile: Option<Id>,
}

impl Drop for PendingLogin {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.password.zeroize();
    }
}

/// A sign-in the page hasn't moved on from by then is forgotten.
const PENDING_FOR: std::time::Duration = std::time::Duration::from_secs(60);

/// Something to do once ebrowser's key has been read.
type KeyWaiter = Box<dyn FnOnce(&AppDelegate, &LoginKey)>;

#[derive(Default)]
pub struct LoginIvars {
    pub store: RefCell<LoginStore>,
    pending: RefCell<Option<PendingLogin>>,
    /// The "Save password?" card while it shows, and what it offers.
    prompt: RefCell<Option<(Retained<NSBox>, PendingLogin)>>,
    controller: OnceCell<Retained<WKUserContentController>>,
    /// ebrowser's key, read from the Keychain once it can be: a refusal is asked again next time.
    key: RefCell<Option<LoginKey>>,
    /// What waits for the key while it is read off the main thread (the Keychain may ask the
    /// user first), and whether a read is under way.
    waiting_for_key: RefCell<Vec<KeyWaiter>>,
    reading_key: std::cell::Cell<bool>,
    /// The page a fill is being asked for and the question, so one shows at a time and it goes
    /// with its page.
    asking: RefCell<Option<(Retained<WKWebView>, Retained<NSAlert>)>>,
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
fn test_secret(name: &str) -> Option<Zeroizing<String>> {
    if cfg!(debug_assertions) { std::env::var(name).ok().filter(|s| !s.is_empty()).map(Zeroizing::new) } else { None }
}

/// A Chromium browser's "<Name> Safe Storage" secret: macOS asks the user to allow it.
pub fn browser_secret(service: &str, account: &str, name: &str) -> Result<Zeroizing<String>, String> {
    if let Some(s) = test_secret("EBROWSER_TEST_BROWSER_SECRET") {
        return Ok(s);
    }
    security_framework::passwords::get_generic_password(service, account)
        .map_err(|e| format!("macOS did not unlock {name}'s passwords ({}).", e.code()))
        .and_then(|b| String::from_utf8(b).map(Zeroizing::new).map_err(|_| format!("{name}'s Keychain secret is unreadable.")))
}

/// A file to import from, picked in tests without the file panel (debug builds only).
pub fn test_import_file() -> Option<std::path::PathBuf> {
    test_secret("EBROWSER_TEST_IMPORT_FILE").map(|p| std::path::PathBuf::from(p.as_str()))
}

/// Arc's "Arc Safe Storage" secret: macOS asks the user to allow it.
pub fn arc_secret() -> Result<Zeroizing<String>, String> {
    if let Some(s) = test_secret("EBROWSER_TEST_ARC_SECRET") {
        return Ok(s);
    }
    security_framework::passwords::get_generic_password(ARC_SERVICE, ARC_ACCOUNT)
        .map_err(|e| format!("macOS did not unlock Arc's passwords ({}).", e.code()))
        .and_then(|b| String::from_utf8(b).map(Zeroizing::new).map_err(|_| "Arc's Keychain secret is unreadable.".into()))
}

/// ebrowser's own secret, made the first time it is needed.
fn own_secret() -> Option<Zeroizing<String>> {
    if let Some(s) = test_secret("EBROWSER_TEST_SECRET") {
        return Some(s);
    }
    // One reader at a time (the import's thread and the main thread may both ask): two first
    // times would each make a secret, and the second would replace the first in the Keychain
    // after logins were encrypted with it.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    match security_framework::passwords::get_generic_password(OWN_SERVICE, OWN_ACCOUNT) {
        Ok(b) => String::from_utf8(b).ok().map(Zeroizing::new),
        // errSecItemNotFound: the first time.
        Err(e) if e.code() == -25300 => {
            let mut bytes = Zeroizing::new([0u8; 16]);
            security_framework::random::SecRandom::default().copy_bytes(&mut *bytes).ok()?;
            use base64::Engine;
            let secret = Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(*bytes));
            // Added, never updated: if another ebrowser made it meanwhile (two first launches at
            // once), its secret stays and is read, since logins may already be sealed with it.
            use security_framework::item::{ItemAddOptions, ItemAddValue, ItemClass};
            let mut add = ItemAddOptions::new(ItemAddValue::Data {
                class: ItemClass::generic_password(),
                data: core_foundation::data::CFData::from_buffer(secret.as_bytes()),
            });
            add.set_service(OWN_SERVICE).set_account_name(OWN_ACCOUNT);
            match add.add() {
                Ok(()) => Some(secret),
                // errSecDuplicateItem
                Err(e) if e.code() == -25299 => {
                    security_framework::passwords::get_generic_password(OWN_SERVICE, OWN_ACCOUNT).ok().and_then(|b| String::from_utf8(b).ok()).map(Zeroizing::new)
                }
                Err(e) => {
                    eprintln!("ebrowser: adding the {OWN_SERVICE} Keychain item failed ({})", e.code());
                    None
                }
            }
        }
        Err(e) => {
            eprintln!("ebrowser: reading the {OWN_SERVICE} Keychain item failed ({})", e.code());
            None
        }
    }
}

/// ebrowser's key from its Keychain secret (made the first time). Any thread: the Keychain read
/// may wait on macOS asking the user, and the key takes 10 000 PBKDF2 rounds.
pub(crate) fn read_own_key() -> Option<LoginKey> {
    own_secret().and_then(|s| LoginKey::from_secret(&s))
}

/// The site a page is on now, as `passwords::realm` names it.
fn page_realm(page: &WKWebView) -> Option<String> {
    let url = unsafe { page.URL() }?.absoluteString()?.to_string();
    let url = ::url::Url::parse(&url).ok()?;
    Some(passwords::realm(url.scheme(), url.host_str()?, url.port()))
}

impl AppDelegate {
    /// Runs `then` with ebrowser's key: now when it was read already, else once it has been read
    /// on another thread. The main thread never waits on the Keychain, which may be asking the
    /// user. A read that fails drops what waited; the next need reads again.
    pub(crate) fn with_own_key(&self, then: impl FnOnce(&AppDelegate, &LoginKey) + 'static) {
        if let Some(key) = self.cached_own_key() {
            then(self, &key);
            return;
        }
        self.ivars().logins.waiting_for_key.borrow_mut().push(Box::new(then));
        if self.ivars().logins.reading_key.replace(true) {
            return;
        }
        let started = crate::work::alone("keychain", || {
            // Answered whatever happens: what waits would otherwise wait the whole session.
            let key = std::panic::catch_unwind(read_own_key).ok().flatten();
            crate::work::on_main(move |app| app.own_key_read(key));
        });
        if !started {
            self.own_key_read(None);
        }
    }

    fn own_key_read(&self, key: Option<LoginKey>) {
        self.ivars().logins.reading_key.set(false);
        let waiting = std::mem::take(&mut *self.ivars().logins.waiting_for_key.borrow_mut());
        let Some(key) = key else { return };
        let key = self.adopt_own_key(key);
        for then in waiting {
            then(self, &key);
        }
    }

    /// The key, if it was read already this session.
    pub(crate) fn cached_own_key(&self) -> Option<LoginKey> {
        self.ivars().logins.key.borrow().clone()
    }

    /// A key read on another thread: kept, and logins.json's older entries move over to it.
    pub(crate) fn adopt_own_key(&self, key: LoginKey) -> LoginKey {
        if let Some(have) = self.cached_own_key() {
            return have;
        }
        *self.ivars().logins.key.borrow_mut() = Some(key.clone());
        // Entries from before v20 move over the first time the key is at hand.
        let moved = self.ivars().logins.store.borrow_mut().migrate(&key);
        if moved > 0 {
            self.save_logins();
        }
        key
    }

    pub(crate) fn load_logins(&self) {
        let (store, _) = crate::load_file(&data_folder().join("logins.json"), LoginStore::default);
        *self.ivars().logins.store.borrow_mut() = store;
    }

    /// A page closed or gone: what it had pending, its card and its question go with it, its
    /// password with them.
    pub(crate) fn forget_logins_for_page(&self, page: &WKWebView) {
        let logins = &self.ivars().logins;
        let pending = logins.pending.borrow().as_ref().is_some_and(|p| &*p.page == page);
        if pending {
            logins.pending.borrow_mut().take();
        }
        let shown = logins.prompt.borrow().as_ref().is_some_and(|(_, p)| &*p.page == page);
        if shown {
            self.dismiss_save_prompt();
        }
        // A fill asked for on it: the question goes too (its answer then fills nothing).
        let asked = logins.asking.borrow().as_ref().filter(|(p, _)| &**p == page).map(|(_, a)| a.clone());
        if let Some(alert) = asked {
            logins.asking.borrow_mut().take();
            let sheet = alert.window();
            if let Some(parent) = sheet.sheetParent() {
                parent.endSheet(&sheet);
            }
        }
    }

    /// A sign-in not offered within its time is dropped, and its password with it.
    pub(crate) fn expire_pending_login(&self) {
        let logins = &self.ivars().logins;
        let stale = logins.pending.borrow().as_ref().is_some_and(|p| p.at.elapsed() >= PENDING_FOR);
        if stale {
            logins.pending.borrow_mut().take();
        }
    }

    pub(crate) fn save_logins(&self) {
        if let Err(e) = passwords::save_store(&data_folder().join("logins.json"), &self.ivars().logins.store.borrow()) {
            eprintln!("ebrowser: could not save logins.json: {e}");
        }
    }

    /// The content controller every page shares, once a page was made.
    pub(crate) fn shared_content_controller(&self) -> Option<Retained<WKUserContentController>> {
        self.ivars().logins.controller.get().cloned()
    }

    /// Every page's configuration: the login script and its handler, shared by all pages.
    pub(crate) fn page_configuration(&self) -> Retained<WKWebViewConfiguration> {
        let mtm = self.mtm();
        let config = unsafe { WKWebViewConfiguration::new(mtm) };
        // WebKit keeps Picture in Picture for Safari unless asked: video.requestPictureInPicture()
        // answered NotSupportedError (Cra's WebKitBrowser).
        let prefs = unsafe { config.preferences() };
        if prefs.respondsToSelector(objc2::sel!(_setAllowsPictureInPictureMediaPlayback:)) {
            let yes = objc2_foundation::NSNumber::new_bool(true);
            unsafe { objc2_foundation::NSObjectNSKeyValueCoding::setValue_forKey(&**prefs, Some(&yes), &NSString::from_str("allowsPictureInPictureMediaPlayback")) };
        }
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
                // Typed fields, for tab sleeping to leave such a page awake.
                controller.addUserScript(&crate::tab_sleep::typed_script(mtm));
                // Whether a page kept a shortcut's press (Settings ▸ Shortcuts' priorities).
                controller.addUserScript(&crate::keys::key_script(mtm));
                // Where a link was pressed, for a Peek to grow from it.
                controller.addUserScript(&crate::link_rect::link_script(mtm));
                // Each frame below the top one says it is there, for find to search it.
                controller.addUserScript(&crate::find_bar::frame_script(mtm));
                controller.addScriptMessageHandler_contentWorld_name(
                    ProtocolObject::from_ref(&*crate::find_bar::FrameReporter::new(mtm)),
                    &world,
                    &NSString::from_str(crate::find_bar::FRAME_HANDLER),
                );
                controller.addScriptMessageHandler_contentWorld_name(
                    ProtocolObject::from_ref(&*crate::link_rect::LinkRectReporter::new(mtm)),
                    &world,
                    &NSString::from_str(crate::link_rect::HANDLER),
                );
                controller.addScriptMessageHandler_contentWorld_name(
                    ProtocolObject::from_ref(&*crate::keys::KeyReporter::new(mtm)),
                    &world,
                    &NSString::from_str(crate::keys::HANDLER),
                );
                controller.addScriptMessageHandler_contentWorld_name(
                    ProtocolObject::from_ref(&*LoginFiller::new(mtm)),
                    &world,
                    &NSString::from_str(HANDLER),
                );
            }
            // The ad and tracker lists compiled so far (Settings ▸ Privacy).
            for list in self.ivars().blocking.lists.borrow().iter() {
                unsafe { controller.addContentRuleList(list) };
            }
            controller
        });
        unsafe { config.setUserContentController(controller) };
        // A page's own full screen (a video's button, slides): WebKit's, in a window of its own.
        unsafe { config.preferences().setElementFullscreenEnabled(true) };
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
            "fill" => self.fill_login(&page, &frame, &realm, &field("typed")),
            _ => {}
        }
    }

    /// A sign-in sent: kept until the page moves on, when it is offered.
    fn sign_in_seen(&self, page: &WKWebView, realm: &str, username: &str, password: &str) {
        // What to offer is worked out when the page moves on; the key is read meanwhile.
        self.with_own_key(|_, _| {});
        let offer = SaveOffer::Save;
        let origin_url = unsafe { page.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_else(|| realm.to_string());
        *self.ivars().logins.pending.borrow_mut() = Some(PendingLogin {
            page: page.retain(),
            realm: realm.to_string(),
            origin_url,
            username: username.to_string(),
            password: password.to_string(),
            offer,
            at: Instant::now(),
            profile: self.profile_of_page(page),
        });
        // Dropped after its time even if the page never moves on.
        let weak = objc2::rc::Weak::from(self);
        crate::ui::after(PENDING_FOR + std::time::Duration::from_secs(1), move || {
            if let Some(app) = weak.load() {
                app.expire_pending_login();
            }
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
        let Some(mut pending) = pending else { return };
        self.with_own_key(move |app, key| {
            pending.offer = app.ivars().logins.store.borrow().offer(&pending.realm, &pending.username, &pending.password, key, pending.profile);
            // Still in time and on screen, and nothing else asking meanwhile (macOS may have
            // asked about the Keychain for a while).
            let fresh = pending.at.elapsed() < PENDING_FOR;
            if fresh && pending.offer != SaveOffer::Nothing && pending.page.window().is_some() && app.ivars().logins.prompt.borrow().is_none() {
                app.show_save_prompt(pending);
            }
        });
    }

    /// The user focused a login field: asks before anything goes into the page, naming the site
    /// and the user, and fills only on Fill.
    fn fill_login(&self, page: &WKWebView, frame: &objc2_web_kit::WKFrameInfo, realm: &str, typed: &str) {
        if self.ivars().logins.asking.borrow().is_some() {
            return;
        }
        let (choices, chosen) = {
            let store = self.ivars().logins.store.borrow();
            passwords::fill_choices(&store.matching(realm, self.profile_of_page(page)), typed)
        };
        if choices.is_empty() {
            return;
        }
        let (page, frame, realm) = (page.retain(), frame.retain(), realm.to_string());
        self.with_own_key(move |app, key| app.ask_to_fill(&page, &frame, &realm, choices, chosen, key));
    }

    /// "Fill in ada for example.com?": with several accounts saved for the site, a menu of them
    /// in the question, the typed (or newest) one chosen. The password is read only once Fill is
    /// pressed, for the account chosen then.
    fn ask_to_fill(&self, page: &WKWebView, frame: &objc2_web_kit::WKFrameInfo, realm: &str, choices: Vec<(ebrowser_core::codec::Id, String)>, chosen: usize, key: &LoginKey) {
        if self.ivars().logins.asking.borrow().is_some() || page.window().is_none() || page_realm(page).as_deref() != Some(realm) {
            return;
        }
        let key = key.clone();
        let Some(window) = page.window() else { return };
        let mtm = self.mtm();
        let site = ebrowser_core::url::host(realm).unwrap_or(realm).to_string();
        let alert = NSAlert::new(mtm);
        let accounts = if choices.len() > 1 {
            alert.setMessageText(&NSString::from_str(&format!("Fill in a saved login for {site}?")));
            let popup = objc2_app_kit::NSPopUpButton::initWithFrame_pullsDown(objc2_app_kit::NSPopUpButton::alloc(mtm), objc2_foundation::NSRect::new(objc2_foundation::NSPoint::new(0.0, 0.0), objc2_foundation::NSSize::new(260.0, 26.0)), false);
            for (_, user) in &choices {
                popup.addItemWithTitle(&NSString::from_str(passwords::account_label(user)));
            }
            popup.selectItemAtIndex(chosen as isize);
            objc2_app_kit::NSAccessibility::setAccessibilityLabel(&*popup, Some(&NSString::from_str("Account")));
            alert.setAccessoryView(Some(&popup));
            Some(popup)
        } else {
            let who = choices.first().map(|(_, u)| u.as_str()).filter(|u| !u.is_empty()).unwrap_or("the saved password");
            alert.setMessageText(&NSString::from_str(&format!("Fill in {who} for {site}?")));
            None
        };
        alert.setInformativeText(&NSString::from_str("ebrowser fills a saved password only when you ask it to."));
        alert.addButtonWithTitle(&NSString::from_str("Fill"));
        alert.addButtonWithTitle(&NSString::from_str("Not Now"));
        *self.ivars().logins.asking.borrow_mut() = Some((page.retain(), alert.clone()));
        let weak = objc2::rc::Weak::from(self);
        let page = page.retain();
        let frame = frame.retain();
        let realm = realm.to_string();
        let handler = block2::RcBlock::new(move |answer: objc2_app_kit::NSModalResponse| {
            let Some(app) = weak.load() else { return };
            // Ended because its page went: that took it off already, and nothing is filled.
            let ours = app.ivars().logins.asking.borrow().as_ref().is_some_and(|(p, _)| *p == page);
            if !ours {
                return;
            }
            app.ivars().logins.asking.borrow_mut().take();
            // Still in a window and on the site it was asked for: the page may have moved on
            // while the question was open.
            if answer == NSAlertFirstButtonReturn && page.window().is_some() && page_realm(&page).as_deref() == Some(realm.as_str()) {
                let at = accounts.as_ref().map_or(0, |p| p.indexOfSelectedItem().max(0) as usize);
                let Some((id, _)) = choices.get(at) else { return };
                let login = {
                    let store = app.ivars().logins.store.borrow();
                    // Still saved for this site: it may have been deleted while the question was open.
                    store.logins.iter().find(|l| l.id == *id && l.signon_realm == realm).and_then(|l| l.password(&key).map(|p| (l.username.clone(), Zeroizing::new(p))))
                };
                if let Some((username, password)) = login {
                    app.put_login(&page, &frame, &username, &password);
                }
            }
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&handler));
    }

    fn put_login(&self, page: &WKWebView, frame: &objc2_web_kit::WKFrameInfo, username: &str, password: &str) {
        let mtm = self.mtm();
        let world = unsafe { WKContentWorld::defaultClientWorld(mtm) };
        let keys = [NSString::from_str("username"), NSString::from_str("password")];
        let values: [Retained<AnyObject>; 2] = [NSString::from_str(username).into(), NSString::from_str(password).into()];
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
        self.with_own_key(move |app, key| app.store_answer(tag, &pending, key));
    }

    fn store_answer(&self, tag: isize, pending: &PendingLogin, key: &LoginKey) {
        let key = key.clone();
        {
            let mut store = self.ivars().logins.store.borrow_mut();
            match (tag, pending.offer) {
                (ANSWER_SAVE, SaveOffer::Update(id)) => {
                    store.update_password(id, &pending.password, &key, Timestamp::now());
                }
                (ANSWER_SAVE, _) => {
                    if store.save(&pending.realm, &pending.origin_url, &pending.username, &pending.password, &key, pending.profile, Timestamp::now()).is_none() {
                        eprintln!("ebrowser: the password could not be encrypted, so it was not saved");
                        return;
                    }
                }
                (ANSWER_NEVER, _) => store.never(&pending.realm),
                _ => return,
            }
        }
        self.save_logins();
        self.refresh_settings_logins();
    }
}
