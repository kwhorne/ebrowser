//! Cookies imported from Arc go into WebKit's cookie store, the one every page uses, so sites
//! Arc was signed in to are signed in here too.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ebrowser_core::cookies::PlainCookie;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::Message;
use objc2_foundation::{
    NSDate, NSDictionary, NSHTTPCookie, NSHTTPCookieDomain, NSHTTPCookieExpires, NSHTTPCookieName, NSHTTPCookieOriginURL, NSHTTPCookiePath,
    NSHTTPCookieSameSiteLax, NSHTTPCookieSameSitePolicy, NSHTTPCookieSameSiteStrict, NSHTTPCookieSecure, NSHTTPCookieValue, NSString, NSURL,
};

use crate::AppDelegate;

/// Told how many cookies went in and how many were refused.
type Stored = Box<dyn FnOnce(&AppDelegate, usize, usize)>;

/// Foundation's cookie for one read from Arc, or None when Foundation won't make one of it.
/// A host-only cookie is given its site's address and no domain, so it stays host-only; a domain
/// cookie keeps its leading dot, so its subdomains get it too.
fn ns_cookie(c: &PlainCookie) -> Option<Retained<NSHTTPCookie>> {
    let mut keys: Vec<&NSString> = Vec::new();
    let mut values: Vec<Retained<AnyObject>> = Vec::new();
    let mut put = |k: &'static NSString, v: Retained<AnyObject>| {
        keys.push(k);
        values.push(v);
    };
    let text = |s: &str| -> Retained<AnyObject> { NSString::from_str(s).into() };
    unsafe {
        put(NSHTTPCookieName, text(&c.name));
        put(NSHTTPCookieValue, text(&c.value));
        put(NSHTTPCookiePath, text(if c.path.is_empty() { "/" } else { &c.path }));
        if c.is_domain() {
            put(NSHTTPCookieDomain, text(&c.host));
        } else {
            let scheme = if c.secure { "https" } else { "http" };
            let url = NSURL::URLWithString(&NSString::from_str(&format!("{scheme}://{}/", c.host)))?;
            put(NSHTTPCookieOriginURL, url.into());
        }
        if c.secure {
            put(NSHTTPCookieSecure, text("TRUE"));
        }
        if let Some(at) = c.expires_unix() {
            put(NSHTTPCookieExpires, NSDate::dateWithTimeIntervalSince1970(at).into());
        }
        match c.same_site {
            1 => put(NSHTTPCookieSameSitePolicy, NSHTTPCookieSameSiteLax.retain().into()),
            2 => put(NSHTTPCookieSameSitePolicy, NSHTTPCookieSameSiteStrict.retain().into()),
            _ => {}
        }
    }
    // No public key for it: Foundation reads "HttpOnly" as Set-Cookie's attribute.
    let http_only = NSString::from_str("HttpOnly");
    if c.http_only {
        keys.push(&http_only);
        values.push(text("TRUE"));
    }
    let dict = NSDictionary::from_retained_objects(&keys, &values);
    unsafe { NSHTTPCookie::cookieWithProperties(&dict) }
}


impl AppDelegate {
    /// Puts each profile's `cookies` into the store its pages use; `done` hears how many went in
    /// and how many Foundation refused, once WebKit has them all.
    pub(crate) fn put_cookies(&self, cookies: Vec<(Option<ebrowser_core::Id>, Vec<PlainCookie>)>, done: impl FnOnce(&AppDelegate, usize, usize) + 'static) {
        let total: usize = cookies.iter().map(|(_, c)| c.len()).sum();
        let made: Vec<(Retained<objc2_web_kit::WKHTTPCookieStore>, Retained<NSHTTPCookie>)> = cookies
            .iter()
            .flat_map(|(profile, list)| {
                let store = unsafe { self.data_store(*profile).httpCookieStore() };
                list.iter().filter_map(ns_cookie).map(move |c| (store.clone(), c)).collect::<Vec<_>>()
            })
            .collect();
        let refused = total - made.len();
        drop(cookies);
        let stored = made.len();
        if stored == 0 {
            done(self, 0, refused);
            return;
        }
        let left = Rc::new(Cell::new(stored));
        let done: Rc<RefCell<Option<Stored>>> = Rc::new(RefCell::new(Some(Box::new(done))));
        let weak = objc2::rc::Weak::from(self);
        for (store, cookie) in made {
            let (left, done, weak) = (left.clone(), done.clone(), weak.clone());
            let handler = block2::RcBlock::new(move || {
                left.set(left.get() - 1);
                if left.get() == 0
                    && let (Some(app), Some(done)) = (weak.load(), done.borrow_mut().take())
                {
                    done(&app, stored, refused);
                }
            });
            unsafe { store.setCookie_completionHandler(&cookie, Some(&handler)) };
        }
    }
}
