//! Asks the search engine what it suggests for the command bar's text (Cra's `SearchSuggestions`).
//! One thread does it, for the newest text only: a keystroke takes the place of a request that
//! hasn't gone out, and an answer to text typed past is still kept for when it comes back.
//! No cookies and no proxy: the request carries the text, the languages and nothing else.

use std::io::Read;
use std::sync::{Condvar, LazyLock, Mutex, Once};
use std::time::Duration;

use ebrowser_core::site_search::{self, RemoteItem};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

/// Chrome's omnibox waits about as long.
const TIMEOUT: Duration = Duration::from_secs(3);
const LIMIT: u64 = 256 * 1024;

struct Request {
    serial: u64,
    query: String,
    url: String,
    languages: String,
}

static NEXT: LazyLock<(Mutex<Option<Request>>, Condvar)> = LazyLock::new(|| (Mutex::new(None), Condvar::new()));
static STARTED: Once = Once::new();

static AGENT: LazyLock<Agent> = LazyLock::new(|| {
    Agent::config_builder()
        .proxy(None)
        .user_agent(crate::icon_fetch::USER_AGENT)
        .timeout_global(Some(TIMEOUT))
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .build()
        .into()
});

/// Asks for `query` for the bar opened as `serial`; the answer comes to
/// `search_suggestions_arrived` on the main thread.
pub(crate) fn ask(serial: u64, query: String, url: String, languages: String) {
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("ebrowser-suggest".into()).spawn(run);
    });
    let (lock, ready) = &*NEXT;
    if let Ok(mut next) = lock.lock() {
        *next = Some(Request { serial, query, url, languages });
        ready.notify_one();
    }
}

fn run() {
    let (lock, ready) = &*NEXT;
    loop {
        let request = {
            let Ok(mut next) = lock.lock() else { return };
            while next.is_none() {
                next = match ready.wait(next) {
                    Ok(n) => n,
                    Err(_) => return,
                };
            }
            next.take()
        };
        let Some(r) = request else { continue };
        let items = objc2::rc::autoreleasepool(|_| fetch(&r.url, &r.languages));
        let (serial, query) = (r.serial, r.query);
        crate::work::on_main(move |d| d.search_suggestions_arrived(serial, query, items));
    }
}

/// None for no answer: the rows stop holding the previous one.
fn fetch(url: &str, languages: &str) -> Option<Vec<RemoteItem>> {
    let mut response = AGENT.get(url).header("Accept-Language", languages).call().ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let mut data = Vec::new();
    response.body_mut().as_reader().take(LIMIT).read_to_end(&mut data).ok()?;
    Some(site_search::parse_suggestions(&data))
}

/// The Mac's languages, as Chrome sends them: "nb-NO,en-GB;q=0.8,…".
pub(crate) fn accept_language() -> String {
    let langs = objc2_foundation::NSLocale::preferredLanguages();
    let langs: Vec<String> = langs.iter().take(4).map(|l| l.to_string()).collect();
    if langs.is_empty() {
        return "en".into();
    }
    langs
        .iter()
        .enumerate()
        .map(|(i, l)| if i == 0 { l.clone() } else { format!("{l};q={:.1}", 1.0 - i as f64 * 0.2) })
        .collect::<Vec<_>>()
        .join(",")
}
