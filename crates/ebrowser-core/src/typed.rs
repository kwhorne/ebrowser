//! What typed text means as an address (Cra's `TypedURL.swift`): the command bar's rule for
//! telling a URL from a search, and the scheme it gets when it has none. And the search engines
//! a search goes to (Cra's `SearchEngine`).

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

static SCHEME_SLASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-zA-Z][a-zA-Z0-9+.\-]*://").unwrap());
static BARE_SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-zA-Z][a-zA-Z0-9+.\-]*:").unwrap());
static LOCALHOST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^localhost\.?(:\d*)?([/?#].*)?$").unwrap());
static IPV4: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,3}\.){3}\d{1,3}(:\d+)?(/.*)?$").unwrap());
/// An IPv4 address as the whole host: "1.2.3.4.nip.io" is a name, and opens over HTTPS.
static IPV4_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d{1,3}\.){3}\d{1,3}([:/?#]|$)").unwrap());
static HOST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w\-]+(\.[\w\-]+)+(:\d+([/?#]\S*)?|/\S*)?$").unwrap());
static HOST_PORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\w\-]+(\.[\w\-]+)+:\d+([/?#].*)?$").unwrap());

/// Chrome's url_fixer treats absolute and home paths as file addresses.
fn is_file_path(t: &str) -> bool {
    t.starts_with('/') || t == "~" || t.starts_with("~/")
}

/// Swift's `.whitespaces`: spaces and tabs, not newlines.
fn trim_spaces(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() && c != '\n' && c != '\r')
}

pub fn looks_like_url(s: &str, file_paths: bool) -> bool {
    let t = trim_spaces(s);
    if file_paths && is_file_path(t) {
        return true;
    }
    if t.is_empty() || t.contains(' ') {
        return false;
    }
    if SCHEME_SLASHES.is_match(t) {
        return true;
    }
    if LOCALHOST.is_match(t) || ["about:", "view-source:", "data:", "file:"].iter().any(|p| t.starts_with(p)) {
        return true;
    }
    if IPV4.is_match(t) {
        return true;
    }
    // host.tld[:port][/path|?query|#frag] (query and fragment require a port)
    if !HOST.is_match(t) {
        return false;
    }
    // A top-level domain is never all digits: "3.14" or "chapter-2.16" is a search, as in Chrome.
    let host: &str = t.split(['/', ':']).next().unwrap_or("");
    host.rsplit('.').next().unwrap_or("").chars().any(char::is_alphabetic)
}

/// The address typed text opens: as it is with a scheme, `http://` for localhost and IPv4,
/// otherwise `https://`. A path becomes a file URL, `~` under `home`.
pub fn from_input(s: &str, home: &str) -> String {
    let t = trim_spaces(s);
    if is_file_path(t) {
        let path = match t.strip_prefix('~') {
            Some(rest) => format!("{home}{rest}"),
            None => t.to_string(),
        };
        return file_url(&path);
    }
    if SCHEME_SLASHES.is_match(t) {
        return t.to_string();
    }
    // Before the bare-scheme check: "localhost:3000" is a host and port, not a "localhost:" URL.
    if LOCALHOST.is_match(t) || IPV4_START.is_match(t) {
        return format!("http://{t}");
    }
    // A dotted host and port opens over HTTPS.
    if HOST_PORT.is_match(t) {
        return format!("https://{t}");
    }
    if BARE_SCHEME.is_match(t) {
        return t.to_string();
    }
    format!("https://{t}")
}

/// `URL(fileURLWithPath:).absoluteString`.
fn file_url(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What Return in the address field opens: an address, or a search with `engine`.
pub fn destination(typed: &str, engine: SearchEngine, home: &str) -> String {
    if looks_like_url(typed, true) { from_input(typed, home) } else { engine.search_url(trim_spaces(typed)) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngine {
    #[default]
    Google,
    Duckduckgo,
    Bing,
    Kagi,
    Startpage,
}

impl SearchEngine {
    pub fn label(self) -> &'static str {
        match self {
            SearchEngine::Google => "Google",
            SearchEngine::Duckduckgo => "DuckDuckGo",
            SearchEngine::Bing => "Bing",
            SearchEngine::Kagi => "Kagi",
            SearchEngine::Startpage => "Startpage",
        }
    }

    pub fn search_url(self, query: &str) -> String {
        // `.urlQueryAllowed`, then & and + escaped so they stay in the query.
        let mut q = String::new();
        for b in query.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~!$'()*,;=:@/?".contains(&b) {
                q.push(b as char);
            } else {
                q.push_str(&format!("%{b:02X}"));
            }
        }
        match self {
            SearchEngine::Google => format!("https://www.google.com/search?q={q}"),
            SearchEngine::Duckduckgo => format!("https://duckduckgo.com/?q={q}"),
            SearchEngine::Bing => format!("https://www.bing.com/search?q={q}"),
            SearchEngine::Kagi => format!("https://kagi.com/search?q={q}"),
            SearchEngine::Startpage => format!("https://www.startpage.com/sp/search?query={q}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_addresses_from_searches() {
        for url in ["example.com", "https://x", "localhost:3000", "192.168.0.1:80/a", "about:blank", "/tmp", "~/x", "a.b/c d"] {
            let expect = url != "a.b/c d";
            assert_eq!(looks_like_url(url, true), expect, "{url}");
        }
        for search in ["3.14", "chapter-2.16", "hello world", "rust", ""] {
            assert!(!looks_like_url(search, true), "{search}");
        }
    }

    #[test]
    fn gives_a_scheme() {
        assert_eq!(from_input(" example.com ", "/Users/a"), "https://example.com");
        assert_eq!(from_input("localhost:3000", "/Users/a"), "http://localhost:3000");
        assert_eq!(from_input("10.0.0.1", "/Users/a"), "http://10.0.0.1");
        assert_eq!(from_input("example.com:8443/x", "/Users/a"), "https://example.com:8443/x");
        assert_eq!(from_input("mailto:a@b.c", "/Users/a"), "mailto:a@b.c");
        assert_eq!(from_input("~/My File", "/Users/a"), "file:///Users/a/My%20File");
    }

    #[test]
    fn searches_keep_ampersands_and_pluses() {
        assert_eq!(SearchEngine::Google.search_url("c++ & rust"), "https://www.google.com/search?q=c%2B%2B%20%26%20rust");
        assert_eq!(destination("rust lang", SearchEngine::Duckduckgo, "/"), "https://duckduckgo.com/?q=rust%20lang");
    }

    #[test]
    fn only_a_bare_address_or_localhost_opens_over_http() {
        assert_eq!(from_input("1.2.3.4.nip.io", "/h"), "https://1.2.3.4.nip.io");
        assert_eq!(from_input("10.0.0.1.sslip.io/x", "/h"), "https://10.0.0.1.sslip.io/x");
        assert_eq!(from_input("10.0.0.1:8080/x", "/h"), "http://10.0.0.1:8080/x");
        assert_eq!(from_input("192.168.1.1", "/h"), "http://192.168.1.1");
        assert_eq!(from_input("Localhost:3000", "/h"), "http://Localhost:3000");
        assert!(looks_like_url("LOCALHOST:3000", false));
    }
}

/// Settings ▸ Privacy ▸ Always use secure connections (Cra's httpsOnly): the https address for a
/// plain-http one on a public host; None for https, other schemes, and addresses on your own
/// network (localhost, 192.168…, a .local name, a name with no dot) which load as they are.
pub fn https_upgrade(url: &str) -> Option<String> {
    let rest = url.strip_prefix("http://").or_else(|| url.get(..7).filter(|p| p.eq_ignore_ascii_case("http://")).map(|_| &url[7..]))?;
    let host = crate::url::host(url)?;
    if crate::favicon::is_local(host) {
        return None;
    }
    Some(format!("https://{rest}"))
}

#[cfg(test)]
mod https_tests {
    use super::https_upgrade;

    #[test]
    fn public_http_goes_to_https_and_local_addresses_stay() {
        assert_eq!(https_upgrade("http://example.com/a?b=1").as_deref(), Some("https://example.com/a?b=1"));
        assert_eq!(https_upgrade("HTTP://Example.com/").as_deref(), Some("https://Example.com/"));
        assert_eq!(https_upgrade("https://example.com/"), None);
        for local in ["http://localhost:3000/", "http://127.0.0.1:8767/x", "http://192.168.1.4/", "http://printer.local/", "http://router/", "http://10.0.0.2/"] {
            assert_eq!(https_upgrade(local), None, "{local}");
        }
    }
}
