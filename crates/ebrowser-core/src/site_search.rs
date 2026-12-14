//! The command bar's scopes and the search engine's suggestions (Cra's `SiteSearch`,
//! `TabSearchScope`, `SearchSuggestions` and `SearchSuggestionsNotice`).
//!
//! Arc's Site Search: typing the start of a site it knows ("yt", "github") offers "Search YouTube
//! Tab" at the end of the field; Tab puts the site's pill before the field, and Return searches
//! there. "%" offers the open tabs of the space the same way (Cra #49). Backspace on the empty
//! field leaves the scope with the text it had, Esc returns the bar to how it opened.

use std::collections::HashMap;

use crate::typed::SearchEngine;

/// A site Arc searches from the command bar. `url` holds `%s` where the query goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteSearch {
    pub name: &'static str,
    pub host: &'static str,
    pub url: &'static str,
    /// Its brand colour, "#RRGGBB", for the pill and the wash.
    pub color: Option<&'static str>,
}

const fn site(name: &'static str, host: &'static str, url: &'static str, color: &'static str) -> SiteSearch {
    SiteSearch { name, host, url, color: Some(color) }
}

/// Arc's list, in Arc's order: the first whose host starts with what is typed is offered.
pub const SITES: [SiteSearch; 19] = [
    site("Google Drive", "drive.google.com", "https://drive.google.com/drive/search?q=%s", "#0F9D58"),
    site("Gmail", "mail.google.com", "https://mail.google.com/mail/u/0/#search/%s", "#D44638"),
    site("Google Maps", "maps.google.com", "https://www.google.com/maps/search/%s", "#FBBC05"),
    site("Google Calendar", "calendar.google.com", "https://calendar.google.com/calendar/u/0/r/search?q=%s", "#9C27B0"),
    site("Google Docs", "docs.google.com", "https://docs.google.com/document/u/0/?q=%s", "#4285F4"),
    site("Dropbox", "dropbox.com", "https://www.dropbox.com/search/personal?&query=%s", "#007EE5"),
    site("Amazon", "amazon.com", "https://www.amazon.com/s?k=%s", "#FF9900"),
    site("GitHub", "github.com", "https://github.com/search?q=%s", "#743FC7"),
    site("Figma", "figma.com", "https://www.figma.com/files/search?q=%s", "#F24E1E"),
    site("X", "x.com", "https://x.com/search?q=%s", "#000000"),
    site("X", "twitter.com", "https://x.com/search?q=%s", "#000000"),
    site("YouTube", "youtube.com", "https://www.youtube.com/results?search_query=%s", "#FF0000"),
    site("Wikipedia", "wikipedia.org", "https://wikipedia.org/w/index.php?search=%s", "#FFA500"),
    site("Reddit", "reddit.com", "https://www.reddit.com/search/?q=%s", "#FF4500"),
    site("SoundCloud", "soundcloud.com", "https://soundcloud.com/search?q=%s", "#F85216"),
    site("Asana", "asana.com", "https://app.asana.com/0/search?q=%s", "#F06A6A"),
    site("LinkedIn", "linkedin.com", "https://linkedin.com/search/results/all/?keywords=%s", "#0B66C2"),
    site("Apple Music", "music.apple.com", "https://music.apple.com/us/search?term=%s", "#FA2A44"),
    site("Spotify", "spotify.com", "https://open.spotify.com/search/%s", "#1DB954"),
];

impl SiteSearch {
    /// The site's search for `query`: `.urlQueryAllowed`, with `&` escaped so it stays in the query.
    pub fn search_url(&self, query: &str) -> String {
        let mut q = String::new();
        for b in query.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~!$'()*+,;=:@/?".contains(&b) {
                q.push(b as char);
            } else {
                q.push_str(&format!("%{b:02X}"));
            }
        }
        self.url.replace("%s", &q)
    }

    /// The site offered for what is typed (Cra's `SiteSearch.match`): one word, no path, the
    /// site the field completes to first, else the first whose host starts with it.
    pub fn matching(typed: &str, completion: Option<&str>) -> Option<&'static SiteSearch> {
        let t = typed.trim().to_lowercase();
        let t = t.strip_prefix("www.").unwrap_or(&t);
        if t.is_empty() || t.contains(' ') || t.contains('/') {
            return None;
        }
        let completion = completion.map(|c| {
            let c = c.trim_end_matches('/').to_lowercase();
            c.strip_prefix("www.").map(str::to_string).unwrap_or(c)
        });
        if let Some(c) = completion
            && let Some(s) = SITES.iter().find(|s| s.host == c && s.host.starts_with(t))
        {
            return Some(s);
        }
        SITES.iter().find(|s| s.host.starts_with(t))
    }
}

/// What Tab scopes the bar to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Site(&'static SiteSearch),
    /// The open tabs of the space (Cra #49).
    Tabs,
}

impl Scope {
    /// The pill's text.
    pub fn name(&self) -> &'static str {
        match self {
            Scope::Site(s) => s.name,
            Scope::Tabs => TAB_SCOPE_NAME,
        }
    }

    /// "Search YouTube", before the Tab key cap at the end of the field.
    pub fn hint(&self) -> String {
        format!("Search {}", self.name())
    }

    /// The pill's colour: the site's, else none (the space's).
    pub fn color(&self) -> Option<&'static str> {
        match self {
            Scope::Site(s) => s.color,
            Scope::Tabs => None,
        }
    }

    /// The scope the typed text offers: "%" the tabs, else a site.
    pub fn offered(typed: &str, completion: Option<&str>) -> Option<Scope> {
        if typed.trim() == TAB_SCOPE_TRIGGER {
            return Some(Scope::Tabs);
        }
        SiteSearch::matching(typed, completion).map(Scope::Site)
    }
}

pub const TAB_SCOPE_NAME: &str = "Tabs";
pub const TAB_SCOPE_TRIGGER: &str = "%";
/// A text score below this matched only scattered letters, which confuse a list this short.
pub const TAB_SCOPE_MIN_SCORE: f64 = 50.0;

/// An open tab the tabs scope may list.
#[derive(Clone, Debug, PartialEq)]
pub struct TabCandidate<T> {
    pub id: T,
    /// How well the typed text matches, 0…100; ignored with nothing typed.
    pub score: f64,
    /// Seconds since the epoch the tab was last shown; None for one not opened since launch.
    pub last_active: Option<i64>,
}

/// The tabs scope's rows, best first (Cra's `TabSearchScope.rank`). With nothing typed every
/// tab, the most recently used first and the never opened last, in the sidebar's order. Typed,
/// only those that match, the best first and the more recently used of two equal ones.
pub fn rank_tabs<T: Clone>(tabs: &[TabCandidate<T>], typed: bool) -> Vec<T> {
    let mut kept: Vec<(usize, &TabCandidate<T>)> =
        tabs.iter().enumerate().filter(|(_, t)| !typed || t.score >= TAB_SCOPE_MIN_SCORE).collect();
    kept.sort_by(|(ia, a), (ib, b)| {
        if typed && a.score != b.score {
            return b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal);
        }
        match (a.last_active, b.last_active) {
            (Some(p), Some(q)) if p != q => q.cmp(&p),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => ia.cmp(ib),
        }
    });
    kept.into_iter().map(|(_, t)| t.id.clone()).collect()
}

// MARK: - The search engine's suggestions

/// One of the engine's suggestions: a search, or a site (Google's NAVIGATION).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteItem {
    pub text: String,
    pub url: Option<String>,
}

/// OpenSearch suggestions, `["query", ["one", "two", …], …]`. Google's chrome client adds a fifth
/// element whose "google:suggesttype" marks each QUERY, NAVIGATION, CALCULATOR… A calculation is
/// dropped; a site keeps its address.
pub fn parse_suggestions(data: &[u8]) -> Vec<RemoteItem> {
    let json: serde_json::Value = match serde_json::from_slice(data) {
        Ok(v) => v,
        // Some engines answer in Latin-1.
        Err(_) => match serde_json::from_str(&data.iter().map(|b| *b as char).collect::<String>()) {
            Ok(v) => v,
            Err(_) => return Vec::new(),
        },
    };
    let Some(a) = json.as_array().filter(|a| a.len() > 1) else { return Vec::new() };
    let Some(texts) = a[1].as_array() else { return Vec::new() };
    let types: Vec<&str> = a
        .get(4)
        .and_then(|e| e.get("google:suggesttype"))
        .and_then(|t| t.as_array())
        .map(|t| t.iter().map(|x| x.as_str().unwrap_or("QUERY")).collect())
        .unwrap_or_default();
    texts
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let text = t.as_str()?.to_string();
            match types.get(i).copied().unwrap_or("QUERY") {
                "NAVIGATION" => Some(RemoteItem { text: crate::command_bar::human_url(&text), url: Some(text) }),
                "CALCULATOR" => None,
                _ => Some(RemoteItem { text, url: None }),
            }
        })
        .collect()
}

impl SearchEngine {
    /// The engine's suggestion endpoint for `query` (Cra's templates; Google's plain endpoint).
    pub fn suggest_url(self, query: &str) -> String {
        let template = match self {
            SearchEngine::Google => "https://www.google.com/complete/search?client=chrome&ie=utf-8&oe=utf-8&q={searchTerms}",
            SearchEngine::Duckduckgo => "https://duckduckgo.com/ac/?q={searchTerms}&type=list",
            SearchEngine::Bing => "https://www.bing.com/osjson.aspx?query={searchTerms}",
            SearchEngine::Kagi => "https://kagi.com/api/autosuggest?q={searchTerms}",
            SearchEngine::Startpage => "https://www.startpage.com/osuggestions?q={searchTerms}",
        };
        expand(template, query)
    }
}

/// A `{searchTerms}` template with `query` in it, encoded as Chromium does (letters, digits, -._~).
pub fn expand(template: &str, query: &str) -> String {
    let mut q = String::new();
    for b in query.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            q.push(b as char);
        } else {
            q.push_str(&format!("%{b:02X}"));
        }
    }
    template.replace("{searchTerms}", &q)
}

/// The engine's answers while the bar is open (Cra's `SearchSuggestions`): kept by query, and the
/// newest shown while the next query's answer loads, so the rows don't empty on every keystroke.
#[derive(Debug, Default)]
pub struct RemoteSuggestions {
    cache: HashMap<String, Vec<RemoteItem>>,
    last: Option<(String, Vec<RemoteItem>)>,
    pending: Option<String>,
}

impl RemoteSuggestions {
    /// What to list for `query`: its own answer, else, while it loads, the last answer with the
    /// searches that still start with the text first.
    pub fn items(&self, query: &str) -> Vec<RemoteItem> {
        let q = query.trim().to_lowercase();
        if let Some(hit) = self.cache.get(&q) {
            return hit.clone();
        }
        let Some((_, last)) = self.last.as_ref().filter(|_| self.pending.as_deref() == Some(q.as_str())) else { return Vec::new() };
        let rest: Vec<&RemoteItem> = last.iter().filter(|i| i.text.to_lowercase() != q).collect();
        let narrowed: Vec<RemoteItem> =
            rest.iter().filter(|i| i.url.is_none() && i.text.to_lowercase().starts_with(&q)).map(|i| (*i).clone()).collect();
        let others: Vec<RemoteItem> = rest.into_iter().filter(|i| !narrowed.contains(i)).cloned().collect();
        narrowed.into_iter().chain(others).collect()
    }

    /// The query to ask the engine about, if its answer isn't kept; it is then the one loading.
    pub fn begin(&mut self, query: &str) -> Option<String> {
        let q = query.trim().to_lowercase();
        self.pending = None;
        if q.is_empty() || q.contains("://") || self.cache.contains_key(&q) {
            return None;
        }
        self.pending = Some(q.clone());
        Some(q)
    }

    /// The engine answered `query`; false when a newer query took its place (the answer is kept).
    pub fn answered(&mut self, query: &str, items: Option<Vec<RemoteItem>>) -> bool {
        let current = self.pending.as_deref() == Some(query);
        if current {
            self.pending = None;
        }
        if let Some(items) = items {
            self.cache.insert(query.to_string(), items.clone());
            if current {
                self.last = Some((query.to_string(), items));
            }
        }
        current
    }
}

/// Arc's (i) at the end of the empty field, while suggestions go to the engine and its notice
/// was never dismissed; the banner, a scope and a site offered take its place.
pub fn shows_notice_badge(suggestions_on: bool, dismissed: bool, banner: bool, scoped: bool, offers_site: bool) -> bool {
    suggestions_on && !dismissed && !banner && !scoped && !offers_site
}

pub const NOTICE_TEXT: &str = "We talk to your search engine to help us suggest results.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_offered_from_the_start_of_its_host() {
        assert_eq!(SiteSearch::matching("yo", None).map(|s| s.name), Some("YouTube"));
        assert_eq!(SiteSearch::matching("www.git", None).map(|s| s.name), Some("GitHub"));
        assert_eq!(SiteSearch::matching("Wiki", None).map(|s| s.name), Some("Wikipedia"));
        assert_eq!(SiteSearch::matching("drive", None).map(|s| s.name), Some("Google Drive"));
        // The site the field completes to wins over the list's order.
        assert_eq!(SiteSearch::matching("m", Some("music.apple.com/")).map(|s| s.name), Some("Apple Music"));
        assert_eq!(SiteSearch::matching("m", None).map(|s| s.name), Some("Gmail"));
        for none in ["", "you tube", "youtube.com/watch", "zzz"] {
            assert_eq!(SiteSearch::matching(none, None), None, "{none}");
        }
    }

    #[test]
    fn a_site_search_keeps_the_query_whole() {
        let yt = SiteSearch::matching("youtube", None).unwrap();
        assert_eq!(yt.search_url("cats & dogs"), "https://www.youtube.com/results?search_query=cats%20%26%20dogs");
        let gmail = SiteSearch::matching("mail.google", None).unwrap();
        assert_eq!(gmail.search_url("from:a"), "https://mail.google.com/mail/u/0/#search/from:a");
    }

    #[test]
    fn percent_offers_the_tabs() {
        assert_eq!(Scope::offered(" % ", None), Some(Scope::Tabs));
        assert_eq!(Scope::Tabs.hint(), "Search Tabs");
        assert_eq!(Scope::offered("you", None).map(|s| s.hint()), Some("Search YouTube".into()));
        // "yt" is a keyword the person adds among Chromium's engines in Arc and Cra, not one of the sites.
        assert_eq!(Scope::offered("yt", None), None);
        assert_eq!(Scope::offered("%a", None), None);
    }

    // Cra's TabSearchScopeTests.
    #[test]
    fn tabs_rank_by_match_then_use() {
        let c = |id: u8, score: f64, last: Option<i64>| TabCandidate { id, score, last_active: last };
        let tabs = [c(1, 0.0, None), c(2, 0.0, Some(10)), c(3, 0.0, Some(30)), c(4, 0.0, None)];
        assert_eq!(rank_tabs(&tabs, false), vec![3, 2, 1, 4]);
        let typed = [c(1, 90.0, Some(1)), c(2, 40.0, Some(99)), c(3, 90.0, Some(5)), c(4, 70.0, None)];
        assert_eq!(rank_tabs(&typed, true), vec![3, 1, 4]);
    }

    #[test]
    fn suggestions_parse_as_opensearch_and_google() {
        let plain = br#"["rust", ["rust lang", "rust book"]]"#;
        assert_eq!(parse_suggestions(plain), vec![
            RemoteItem { text: "rust lang".into(), url: None },
            RemoteItem { text: "rust book".into(), url: None },
        ]);
        let google = br#"["ru", ["rust", "https://www.rust-lang.org/", "1+1"], [], [], {"google:suggesttype": ["QUERY", "NAVIGATION", "CALCULATOR"]}]"#;
        let items = parse_suggestions(google);
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].url.as_deref(), Some("https://www.rust-lang.org/"));
        assert_eq!(parse_suggestions(b"<html>"), Vec::new());
        assert_eq!(parse_suggestions(b"[\"q\"]"), Vec::new());
    }

    #[test]
    fn engines_are_asked_with_the_query_encoded() {
        assert_eq!(
            SearchEngine::Google.suggest_url("c++ rust"),
            "https://www.google.com/complete/search?client=chrome&ie=utf-8&oe=utf-8&q=c%2B%2B%20rust"
        );
        assert_eq!(SearchEngine::Duckduckgo.suggest_url("æ"), "https://duckduckgo.com/ac/?q=%C3%A6&type=list");
    }

    #[test]
    fn the_last_answer_holds_the_rows_while_the_next_loads() {
        let item = |t: &str| RemoteItem { text: t.into(), url: None };
        let mut r = RemoteSuggestions::default();
        assert_eq!(r.begin("ca"), Some("ca".into()));
        assert!(r.answered("ca", Some(vec![item("car"), item("cats"), item("ca")])));
        assert_eq!(r.items("ca").len(), 3);
        // "cat" loads: "cats", still started by the text, first; the rest keep the bar's height.
        assert_eq!(r.begin("cat"), Some("cat".into()));
        assert_eq!(r.items("cat"), vec![item("cats"), item("car"), item("ca")]);
        // A late answer for a query typed past still fills the cache, but isn't the one shown.
        assert_eq!(r.begin("cats"), Some("cats".into()));
        assert!(!r.answered("cat", Some(vec![item("cat food")])));
        assert_eq!(r.begin("cat"), None, "kept");
        assert_eq!(r.items("cat"), vec![item("cat food")]);
        assert_eq!(r.begin("https://x"), None);
        assert_eq!(r.begin("  "), None);
    }

    #[test]
    fn the_notice_badge_gives_way() {
        assert!(shows_notice_badge(true, false, false, false, false));
        assert!(!shows_notice_badge(false, false, false, false, false));
        assert!(!shows_notice_badge(true, true, false, false, false));
        assert!(!shows_notice_badge(true, false, true, false, false));
        assert!(!shows_notice_badge(true, false, false, true, false));
        assert!(!shows_notice_badge(true, false, false, false, true));
    }
}
