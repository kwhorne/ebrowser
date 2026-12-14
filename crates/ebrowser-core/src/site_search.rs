//! The command bar's scopes and the search engine's suggestions (Cra's `SiteSearch`,
//! `TabSearchScope`, `SearchSuggestions` and `SearchSuggestionsNotice`).
//!
//! Arc's Site Search: typing the start of a site it knows ("you", "github"), or a keyword of the
//! person's own engines ("yt"), offers "Search YouTube  Tab" at the end of the field; Tab puts the site's pill before the field, and Return searches
//! there. "%" offers the open tabs of the space the same way (Cra #49). Backspace on the empty
//! field leaves the scope with the text it had, Esc returns the bar to how it opened.

use std::collections::HashMap;

use crate::typed::SearchEngine;

/// What Tab scopes the bar to on a site: one of Arc's sites, or one of the person's keywords.
/// `url` holds `%s` (Arc's list) or `{searchTerms}` (a keyword's template) where the query goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SiteSearch {
    pub name: String,
    /// What the typed text has to start: the site's host, or the keyword.
    pub host: String,
    pub url: String,
    /// Its brand colour, "#RRGGBB", for the pill and the wash; none takes the space's.
    pub color: Option<String>,
}

/// Arc's list, in Arc's order: the first whose host starts with what is typed is offered.
const SITE_LIST: [(&str, &str, &str, &str); 19] = [
    ("Google Drive", "drive.google.com", "https://drive.google.com/drive/search?q=%s", "#0F9D58"),
    ("Gmail", "mail.google.com", "https://mail.google.com/mail/u/0/#search/%s", "#D44638"),
    ("Google Maps", "maps.google.com", "https://www.google.com/maps/search/%s", "#FBBC05"),
    ("Google Calendar", "calendar.google.com", "https://calendar.google.com/calendar/u/0/r/search?q=%s", "#9C27B0"),
    ("Google Docs", "docs.google.com", "https://docs.google.com/document/u/0/?q=%s", "#4285F4"),
    ("Dropbox", "dropbox.com", "https://www.dropbox.com/search/personal?&query=%s", "#007EE5"),
    ("Amazon", "amazon.com", "https://www.amazon.com/s?k=%s", "#FF9900"),
    ("GitHub", "github.com", "https://github.com/search?q=%s", "#743FC7"),
    ("Figma", "figma.com", "https://www.figma.com/files/search?q=%s", "#F24E1E"),
    ("X", "x.com", "https://x.com/search?q=%s", "#000000"),
    ("X", "twitter.com", "https://x.com/search?q=%s", "#000000"),
    ("YouTube", "youtube.com", "https://www.youtube.com/results?search_query=%s", "#FF0000"),
    ("Wikipedia", "wikipedia.org", "https://wikipedia.org/w/index.php?search=%s", "#FFA500"),
    ("Reddit", "reddit.com", "https://www.reddit.com/search/?q=%s", "#FF4500"),
    ("SoundCloud", "soundcloud.com", "https://soundcloud.com/search?q=%s", "#F85216"),
    ("Asana", "asana.com", "https://app.asana.com/0/search?q=%s", "#F06A6A"),
    ("LinkedIn", "linkedin.com", "https://linkedin.com/search/results/all/?keywords=%s", "#0B66C2"),
    ("Apple Music", "music.apple.com", "https://music.apple.com/us/search?term=%s", "#FA2A44"),
    ("Spotify", "spotify.com", "https://open.spotify.com/search/%s", "#1DB954"),
];

/// Arc's sites.
pub fn sites() -> &'static [SiteSearch] {
    static SITES: std::sync::LazyLock<Vec<SiteSearch>> = std::sync::LazyLock::new(|| {
        SITE_LIST
            .iter()
            .map(|(name, host, url, color)| SiteSearch { name: (*name).into(), host: (*host).into(), url: (*url).into(), color: Some((*color).into()) })
            .collect()
    });
    &SITES
}

/// One of the person's search engines with a keyword (Chromium's `keywords` table, Cra's
/// `ChromiumSearchEngine`): "yt" for YouTube, "duckduckgo.com" for DuckDuckGo. Kept in
/// search_engines.json; Settings ▸ Import from Arc brings Arc's.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Keyword {
    pub name: String,
    pub keyword: String,
    /// Chromium's template, `{searchTerms}` where the query goes.
    pub url: String,
    #[serde(default)]
    pub suggest_url: String,
    /// Chromium's: picked up from a site while browsing, not added by the person.
    #[serde(default)]
    pub safe_for_autoreplace: bool,
    /// Chromium's: 1 active, 2 turned off, 0 not yet decided.
    #[serde(default = "one")]
    pub is_active: i64,
    /// Above 0 for one of Chromium's built-in engines.
    #[serde(default)]
    pub prepopulate_id: i64,
    /// Above 0 for Chromium's starter pack (@tabs, @history…), which ebrowser has its own of.
    #[serde(default)]
    pub starter_pack_id: i64,
}

fn one() -> i64 {
    1
}

impl Keyword {
    /// Whether Tab takes it (Cra's `takesTab`): an engine the person added or turned on, or a
    /// built-in one; not one picked up from a site nor turned off, nor the starter pack.
    pub fn takes_tab(&self) -> bool {
        self.starter_pack_id == 0 && self.is_active != 2 && (self.is_active == 1 || !self.safe_for_autoreplace || self.prepopulate_id > 0)
    }

    /// Its scope: named after the engine, coloured as Arc's site whose results it searches, so
    /// YouTube keeps its red when its keyword is "yt" (Arc keys the colour on the URL).
    pub fn site(&self) -> SiteSearch {
        let target = crate::url::host(&expand(&self.url, "")).map(|h| h.to_lowercase());
        let color = target.and_then(|h| sites().iter().find(|s| h == s.host || h.ends_with(&format!(".{}", s.host)))).and_then(|s| s.color.clone());
        SiteSearch { name: self.name.clone(), host: self.keyword.clone(), url: self.url.clone(), color }
    }

    /// Chromium's built-in engines, before any are read from Arc: their keyword is their domain.
    pub fn defaults() -> Vec<Keyword> {
        let builtin = |id: i64, name: &str, keyword: &str, url: &str| Keyword {
            name: name.into(),
            keyword: keyword.into(),
            url: url.into(),
            suggest_url: String::new(),
            safe_for_autoreplace: false,
            is_active: 1,
            prepopulate_id: id,
            starter_pack_id: 0,
        };
        vec![
            builtin(1, "Google", "google.com", "https://www.google.com/search?q={searchTerms}"),
            builtin(3, "Bing", "bing.com", "https://www.bing.com/search?q={searchTerms}"),
            builtin(92, "DuckDuckGo", "duckduckgo.com", "https://duckduckgo.com/?q={searchTerms}"),
            builtin(2, "Yahoo!", "yahoo.com", "https://search.yahoo.com/search?p={searchTerms}"),
            builtin(101, "Ecosia", "ecosia.org", "https://www.ecosia.org/search?q={searchTerms}"),
        ]
    }
}

fn bare(typed: &str) -> String {
    let t = typed.trim().to_lowercase();
    t.strip_prefix("www.").map(str::to_string).unwrap_or(t)
}

impl SiteSearch {
    /// The site's search for `query`: a keyword's template as Chromium fills it; else `%s` with
    /// `.urlQueryAllowed`, `&` escaped so it stays in the query.
    pub fn search_url(&self, query: &str) -> String {
        if self.url.contains('{') {
            return expand(&self.url, query);
        }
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

    /// The site offered for what is typed (Cra's `SiteSearch.match`): one word, no path. A keyword
    /// typed out in full wins; then the site the field completes to, then the first of Arc's sites
    /// it starts; a keyword only started comes last, from two letters on.
    pub fn matching(typed: &str, completion: Option<&str>, keywords: &[Keyword]) -> Option<SiteSearch> {
        let t = bare(typed);
        if t.is_empty() || t.contains(' ') || t.contains('/') {
            return None;
        }
        let offered: Vec<&Keyword> = keywords.iter().filter(|k| k.takes_tab()).collect();
        if let Some(k) = offered.iter().find(|k| k.keyword.to_lowercase() == t) {
            return Some(k.site());
        }
        let completion = completion.map(|c| bare(c.trim_end_matches('/')));
        if let Some(c) = completion
            && let Some(s) = sites().iter().find(|s| s.host == c && s.host.starts_with(&t))
        {
            return Some(s.clone());
        }
        if let Some(s) = sites().iter().find(|s| s.host.starts_with(&t)) {
            return Some(s.clone());
        }
        if t.chars().count() < 2 {
            return None;
        }
        offered.iter().find(|k| k.keyword.to_lowercase().starts_with(&t)).map(|k| k.site())
    }

    /// Space typed at the end of a keyword typed out in full scopes the bar to its engine, as
    /// Chromium's omnibox does when "Space or Tab" starts a keyword (Cra's `spaceMatch`, #944):
    /// only a keyword that takes Tab, typed (not pasted), and the text before it unchanged.
    pub fn space_match(before: &str, after: &str, typed: bool, keywords: &[Keyword], space_triggers: bool) -> Option<SiteSearch> {
        if !space_triggers || !typed || after != format!("{before} ") {
            return None;
        }
        let t = bare(before);
        if t.is_empty() || t.contains(' ') {
            return None;
        }
        keywords.iter().find(|k| k.takes_tab() && k.keyword.to_lowercase() == t).map(Keyword::site)
    }
}

/// What Tab scopes the bar to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Site(SiteSearch),
    /// The open tabs of the space (Cra #49).
    Tabs,
    /// The browser's actions, Arc's `typeTravel` scope (Cra's `ActionSearchScope`, #195): Tab on
    /// the empty field.
    Actions,
}

impl Scope {
    /// The pill's text.
    pub fn name(&self) -> &str {
        match self {
            Scope::Site(s) => &s.name,
            Scope::Tabs => TAB_SCOPE_NAME,
            Scope::Actions => ACTION_SCOPE_NAME,
        }
    }

    /// "Search YouTube", before the Tab key cap at the end of the field.
    pub fn hint(&self) -> String {
        format!("Search {}", self.name())
    }

    /// The pill's colour: the site's, else none (the space's).
    pub fn color(&self) -> Option<&str> {
        match self {
            Scope::Site(s) => s.color.as_deref(),
            Scope::Tabs | Scope::Actions => None,
        }
    }

    /// The scope the typed text offers: "%" the tabs, else a site or keyword. (The actions scope
    /// shows no hint, as in Arc 1.171: Tab on the empty field takes it.)
    pub fn offered(typed: &str, completion: Option<&str>, keywords: &[Keyword]) -> Option<Scope> {
        if typed.trim() == TAB_SCOPE_TRIGGER {
            return Some(Scope::Tabs);
        }
        SiteSearch::matching(typed, completion, keywords).map(Scope::Site)
    }
}

pub const TAB_SCOPE_NAME: &str = "Tabs";
pub const TAB_SCOPE_TRIGGER: &str = "%";
pub const ACTION_SCOPE_NAME: &str = "Actions";
/// A text score below this matched only scattered letters, which confuse a list this short.
pub const TAB_SCOPE_MIN_SCORE: f64 = 50.0;

/// Actions that only open the command bar the scope is already in: Arc lists neither.
pub const ACTIONS_REOPENING_THE_BAR: [&str; 2] = ["newTab", "editURL"];

/// The actions scope's rows, best first (Cra's `ActionSearchScope.rank`): with nothing typed every
/// action, the most used first and the rest in the order given; typed, only those the text names,
/// the best match first, use nudging it (capped, so a habit can't bury a name typed in full).
pub fn rank_actions<T: Clone>(actions: &[(T, f64, i64)], typed: bool) -> Vec<T> {
    let mut kept: Vec<(usize, &(T, f64, i64))> = actions.iter().enumerate().filter(|(_, a)| !typed || a.1 > 0.0).collect();
    let value = |a: &(T, f64, i64)| if typed { a.1 + a.2.clamp(0, 10) as f64 * 2.0 } else { a.2 as f64 };
    kept.sort_by(|(i, a), (j, b)| value(b).partial_cmp(&value(a)).unwrap_or(std::cmp::Ordering::Equal).then(i.cmp(j)));
    kept.into_iter().map(|(_, a)| a.0.clone()).collect()
}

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

/// A Chromium template with `query` in it (Cra's `ChromiumSearchEngine.expand`): `{searchTerms}`
/// encoded as Chromium does (letters, digits, -._~), Google's own fields filled in, any other
/// field left empty, and the query's empty parameters dropped.
pub fn expand(template: &str, query: &str) -> String {
    let mut q = String::new();
    for b in query.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            q.push(b as char);
        } else {
            q.push_str(&format!("%{b:02X}"));
        }
    }
    let fixed = |name: &str| match name {
        "inputEncoding" | "outputEncoding" => "UTF-8",
        "google:baseURL" => "https://www.google.com/",
        "google:baseSuggestURL" => "https://www.google.com/complete/",
        "google:suggestPath" => "search",
        "google:suggestClient" => "chrome",
        "language" => "en",
        _ => "",
    };
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('}') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let name = &rest[open + 1..open + close];
        // Chromium's optional fields end in "?": "{startIndex?}".
        let name = name.strip_suffix('?').unwrap_or(name);
        out.push_str(if name == "searchTerms" { &q } else { fixed(name) });
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    tidy_query(&out)
}

/// The query without its empty parameters ("a=&b=1" is "b=1"), the fragment kept.
fn tidy_query(url: &str) -> String {
    let Some(q) = url.find('?') else { return url.to_string() };
    let hash = url[q..].find('#').map_or(url.len(), |h| q + h);
    let parts: Vec<&str> = url[q + 1..hash].split('&').filter(|p| !p.is_empty() && !p.ends_with('=')).collect();
    let query = if parts.is_empty() { String::new() } else { format!("?{}", parts.join("&")) };
    format!("{}{query}{}", &url[..q], &url[hash..])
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
        assert_eq!(SiteSearch::matching("yo", None, &[]).map(|s| s.name).as_deref(), Some("YouTube"));
        assert_eq!(SiteSearch::matching("www.git", None, &[]).map(|s| s.name).as_deref(), Some("GitHub"));
        assert_eq!(SiteSearch::matching("Wiki", None, &[]).map(|s| s.name).as_deref(), Some("Wikipedia"));
        assert_eq!(SiteSearch::matching("drive", None, &[]).map(|s| s.name).as_deref(), Some("Google Drive"));
        // The site the field completes to wins over the list's order.
        assert_eq!(SiteSearch::matching("m", Some("music.apple.com/"), &[]).map(|s| s.name).as_deref(), Some("Apple Music"));
        assert_eq!(SiteSearch::matching("m", None, &[]).map(|s| s.name).as_deref(), Some("Gmail"));
        for none in ["", "you tube", "youtube.com/watch", "zzz"] {
            assert_eq!(SiteSearch::matching(none, None, &[]), None, "{none}");
        }
    }

    #[test]
    fn a_site_search_keeps_the_query_whole() {
        let yt = SiteSearch::matching("youtube", None, &[]).unwrap();
        assert_eq!(yt.search_url("cats & dogs"), "https://www.youtube.com/results?search_query=cats%20%26%20dogs");
        let gmail = SiteSearch::matching("mail.google", None, &[]).unwrap();
        assert_eq!(gmail.search_url("from:a"), "https://mail.google.com/mail/u/0/#search/from:a");
    }

    #[test]
    fn percent_offers_the_tabs() {
        assert_eq!(Scope::offered(" % ", None, &[]), Some(Scope::Tabs));
        assert_eq!(Scope::Tabs.hint(), "Search Tabs");
        assert_eq!(Scope::offered("you", None, &[]).map(|s| s.hint()), Some("Search YouTube".into()));
        // "yt" is a keyword the person adds among Chromium's engines in Arc and Cra, not one of the sites.
        assert_eq!(Scope::offered("yt", None, &[]), None);
        assert_eq!(Scope::Actions.name(), "Actions");
        assert_eq!(Scope::offered("%a", None, &[]), None);
    }

    // Cra's SiteSearchTests for keywords (#944).
    fn keyword(name: &str, keyword: &str, url: &str) -> Keyword {
        Keyword { name: name.into(), keyword: keyword.into(), url: url.into(), suggest_url: String::new(), safe_for_autoreplace: false, is_active: 1, prepopulate_id: 0, starter_pack_id: 0 }
    }

    #[test]
    fn keywords_come_in_around_arcs_sites() {
        let yt = keyword("YouTube", "yt", "https://www.youtube.com/results?search_query={searchTerms}");
        let goo = keyword("My Google", "goo", "https://www.google.com/search?q={searchTerms}");
        let wiki = keyword("Wikipedia (da)", "wda", "https://da.wikipedia.org/w/index.php?search={searchTerms}");
        let keys = [yt.clone(), goo.clone(), wiki.clone()];
        // Typed out in full, a keyword wins, and keeps the colour of the site it searches.
        let s = SiteSearch::matching("YT", None, &keys).unwrap();
        assert_eq!((s.name.as_str(), s.color.as_deref()), ("YouTube", Some("#FF0000")));
        assert_eq!(s.search_url("cats & dogs"), "https://www.youtube.com/results?search_query=cats%20%26%20dogs");
        assert_eq!(SiteSearch::matching("goo", None, &keys).map(|s| s.name).as_deref(), Some("My Google"));
        assert_eq!(SiteSearch::matching("wd", None, &keys).map(|s| (s.name, s.color)), Some(("Wikipedia (da)".into(), Some("#FFA500".into()))));
        // Only started: Arc's sites first, and a keyword only from two letters on.
        assert_eq!(SiteSearch::matching("g", None, &keys).map(|s| s.name).as_deref(), Some("GitHub"));
        assert_eq!(SiteSearch::matching("w", None, &keys).map(|s| s.name).as_deref(), Some("Wikipedia"));
        // One picked up from a site, or turned off, doesn't take Tab.
        let picked = Keyword { safe_for_autoreplace: true, is_active: 0, ..keyword("Shop", "shop.example", "https://shop.example/?q={searchTerms}") };
        let off = Keyword { is_active: 2, ..keyword("Off", "off", "https://off.example/?q={searchTerms}") };
        assert_eq!(SiteSearch::matching("shop.example", None, &[picked]), None);
        assert_eq!(SiteSearch::matching("off", None, &[off]), None);
        assert!(Keyword::defaults().iter().all(Keyword::takes_tab));
        assert_eq!(SiteSearch::matching("duckduckgo.com", None, &Keyword::defaults()).map(|s| s.name).as_deref(), Some("DuckDuckGo"));
    }

    #[test]
    fn space_after_a_keyword_scopes_when_asked() {
        let keys = [keyword("YouTube", "yt", "https://www.youtube.com/results?search_query={searchTerms}")];
        assert_eq!(SiteSearch::space_match("yt", "yt ", true, &keys, true).map(|s| s.name).as_deref(), Some("YouTube"));
        assert_eq!(SiteSearch::space_match("yt", "yt ", true, &keys, false), None, "Tab alone, Arc's default");
        assert_eq!(SiteSearch::space_match("yt", "yt ", false, &keys, true), None, "pasted");
        assert_eq!(SiteSearch::space_match("y", "y ", true, &keys, true), None, "only started");
        assert_eq!(SiteSearch::space_match("yt", "ytx", true, &keys, true), None);
    }

    // Cra's ActionSearchScopeTests.
    #[test]
    fn actions_rank_by_use_then_by_name() {
        let all = [("split", 0.0, 0), ("pin", 0.0, 5), ("copy", 0.0, 2), ("new", 0.0, 0)];
        assert_eq!(rank_actions(&all, false), vec!["pin", "copy", "split", "new"]);
        let typed = [("split", 80.0, 0), ("pin", 0.0, 9), ("top split", 68.0, 30), ("copy", 50.0, 0)];
        assert_eq!(rank_actions(&typed, true), vec!["top split", "split", "copy"]);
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
        // Chromium's own templates (Cra's SiteSearchTests).
        assert_eq!(
            expand("{google:baseURL}search?q={searchTerms}&{google:RLZ}{google:originalQueryForSuggestion}ie={inputEncoding}", "a b"),
            "https://www.google.com/search?q=a%20b&ie=UTF-8"
        );
        assert_eq!(expand("https://example.com/?q={searchTerms}&start={startIndex?}#top", "x"), "https://example.com/?q=x#top");
        assert_eq!(expand("https://example.com/{searchTerms", "x"), "https://example.com/{searchTerms");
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
