//! The command bar (⌘T, ⌘L): what it lists for what is typed, in Cra's order. Ports Cra's
//! `CommandBarScore`, `CommandBarRanking`, `CommandBarDedupe`, `TypedCompletion`,
//! `CommandBarProfileScope`, `PopularDomains` and the pure part of its `SuggestionEngine`, and the
//! history and ranking records the bar learns from.
//!
//! Left out until their parts are ported: suggestions fetched from the search engine, Chromium's
//! own history and "Ask ChatGPT".

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::archive::{ArchivedItem, HistoryEntry, RankingData};
use crate::codec::{Id, Timestamp};
use crate::settings::AppSettings;
use crate::sidebar::{SidebarDocument, SidebarItem};
use crate::typed::{self, SearchEngine};

// MARK: - Text score

/// Cra's `CommandBarScore`: how well typed text matches a row's title, address and host, 0...100.
pub mod score {
    /// A row's lowercased title, readable address and host.
    #[derive(Clone, Debug)]
    pub struct Key {
        pub title: String,
        pub url: String,
        pub host: String,
        pub bare_host: String,
        words: Vec<String>,
    }

    /// `text` in NFC, so "é" typed as one code point or as "e" and an accent match (Cra keeps
    /// every key's and query's bytes in NFC, `CommandBarScore`). ASCII is already.
    pub fn nfc(text: &str) -> std::borrow::Cow<'_, str> {
        if text.is_ascii() {
            std::borrow::Cow::Borrowed(text)
        } else {
            icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(text)
        }
    }

    impl Key {
        pub fn new(title: &str, url: &str, host: &str) -> Key {
            let (title, url, host) = (&*nfc(title), &*nfc(url), &*nfc(host));
            Key {
                title: title.to_string(),
                url: url.to_string(),
                host: host.to_string(),
                bare_host: host.strip_prefix("www.").unwrap_or(host).to_string(),
                words: words(title),
            }
        }

        pub fn words(&self) -> &[String] {
            &self.words
        }
    }

    /// The title's runs of letters and digits.
    pub fn words(text: &str) -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
    }

    pub fn score(q: &str, key: &Key) -> f64 {
        let (t, u) = (key.title.as_str(), key.url.as_str());
        let tokens: Vec<&str> = q.split(' ').filter(|s| !s.is_empty()).collect();
        if tokens.len() > 1 {
            let hits = tokens.iter().filter(|tok| t.contains(**tok) || u.contains(**tok)).count();
            let mut score = if hits == tokens.len() {
                75.0
            } else if hits > 0 {
                30.0 * hits as f64 / tokens.len() as f64
            } else {
                0.0
            };
            if t.starts_with(q) {
                score = 95.0;
            }
            return score;
        }
        let mut score = if t.starts_with(q) {
            100.0
        } else if word_start(q, key) {
            85.0
        } else if t.contains(q) {
            65.0
        } else if let Some(f) = fuzzy(q, t) {
            25.0 + 25.0 * f
        } else {
            0.0
        };
        if key.bare_host.starts_with(q) || key.host.starts_with(q) {
            score = score.max(95.0);
        } else if key.bare_host.contains(q) {
            score = score.max(70.0);
        } else if u.contains(q) {
            score = score.max(55.0);
        }
        score
    }

    /// A word of the title starts with `q`. In ASCII a query with anything but letters and
    /// digits is no word's prefix, as Cra's byte path has it.
    fn word_start(q: &str, key: &Key) -> bool {
        if q.is_ascii() && key.title.is_ascii() && !q.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
        key.words.iter().any(|w| w.starts_with(q))
    }

    /// The typed characters in order with gaps between them: 1 with none, less with each gap.
    /// None under three characters or when they are not all there.
    pub fn fuzzy(q: &str, text: &str) -> Option<f64> {
        let n = q.chars().count();
        if n < 3 {
            return None;
        }
        let mut it = text.chars();
        let (mut gaps, mut in_gap) = (0usize, false);
        for c in q.chars() {
            let mut found = false;
            for x in it.by_ref() {
                if x == c {
                    found = true;
                    break;
                }
                in_gap = true;
            }
            if !found {
                return None;
            }
            if in_gap {
                gaps += 1;
                in_gap = false;
            }
        }
        Some((1.0 - gaps as f64 / n as f64).max(0.0))
    }
}

// MARK: - Ranking

pub const SWITCH_WINDOW_SECONDS: f64 = 7.0 * 86400.0;

/// More for what was used lately: 30 within ten minutes, down to 7 within a week.
pub fn recency_boost(age_seconds: Option<f64>) -> f64 {
    match age_seconds {
        None => 0.0,
        Some(a) if a < 600.0 => 30.0,
        Some(a) if a < 3600.0 => 22.0,
        Some(a) if a < 86400.0 => 14.0,
        Some(a) if a < SWITCH_WINDOW_SECONDS => 7.0,
        Some(_) => 0.0,
    }
}

/// Switches to a tab in the last week, at most ten.
pub fn recent_switches(switches: Option<&Vec<Timestamp>>, now: Timestamp) -> usize {
    switches.map_or(0, |s| s.iter().filter(|d| (now.seconds_since(**d) as f64) < SWITCH_WINDOW_SECONDS).count().min(10))
}

/// The typed words start the name's words ("lo s" names LONG SPACE NAME), or the name starts so.
pub fn names_space(q: &str, name: &str) -> bool {
    if q.trim().is_empty() {
        return false;
    }
    let (q, name) = (q.to_lowercase(), name.to_lowercase());
    if name.starts_with(&q) {
        return true;
    }
    let typed: Vec<&str> = q.split(' ').filter(|s| !s.is_empty()).collect();
    let words = score::words(&name);
    typed.len() <= words.len() && typed.iter().zip(&words).all(|(t, w)| w.starts_with(t))
}

fn names_whole_words(q: &str, name: &str) -> bool {
    let typed = score::words(&q.to_lowercase());
    let words = score::words(&name.to_lowercase());
    !typed.is_empty() && typed.len() <= words.len() && typed.iter().zip(&words).all(|(t, w)| t == w)
}

/// The row of the space the text names best: the exact name, else the shortest.
pub fn leading_space<'a>(q: &str, ends_in_space: bool, titles: impl Iterator<Item = Option<&'a str>>) -> Option<usize> {
    if q.chars().count() < 2 || typed::looks_like_url(q, true) {
        return None;
    }
    let typed = q.to_lowercase();
    let mut best: Option<(usize, bool, usize)> = None;
    for (i, name) in titles.enumerate() {
        let Some(name) = name.map(str::to_lowercase) else { continue };
        if !names_space(&typed, &name) || (ends_in_space && !names_whole_words(&typed, &name)) {
            continue;
        }
        let exact = name == typed;
        let len = name.chars().count();
        if let Some((_, b_exact, b_len)) = best
            && (b_exact || (!exact && b_len <= len)) {
                continue;
            }
        best = Some((i, exact, len));
    }
    best.map(|b| b.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstRow {
    Space(usize),
    Completion(usize),
    Command,
    Typed,
}

/// Arc's first row: a space the text names, else the row that completes the text, else a command
/// the text names, else what was typed.
pub fn first_row(typed: &str, space: Option<(usize, &str)>, completion: Option<usize>, command: bool) -> FirstRow {
    let command_leads = command && completion.is_none();
    if let Some((i, name)) = space
        && (!command_leads || (typed.ends_with(' ') && names_whole_words(typed, name))) {
            return FirstRow::Space(i);
        }
    match completion {
        Some(c) => FirstRow::Completion(c),
        None if command => FirstRow::Command,
        None => FirstRow::Typed,
    }
}

/// The latest `count` of `items` by `date`, newest first; ties keep their order.
pub fn most_recent<T: Clone>(items: impl IntoIterator<Item = T>, count: usize, date: impl Fn(&T) -> Option<Timestamp>) -> Vec<T> {
    let mut all: Vec<(usize, T, Option<Timestamp>)> = items.into_iter().enumerate().map(|(i, t)| {
        let d = date(&t);
        (i, t, d)
    }).collect();
    all.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    all.into_iter().take(count).map(|(_, t, _)| t).collect()
}

/// Rows the bar shows at once; the rest scroll.
pub const VISIBLE_ROWS: usize = 5;

/// The first row shown so that `selected` is in sight, moving as little as possible from `previous`.
pub fn first_shown_row(selected: usize, count: usize, shown: usize, previous: usize) -> usize {
    if shown == 0 || count <= shown {
        return 0;
    }
    let last = count - shown;
    let mut first = previous.min(last);
    let s = selected.min(count - 1);
    if s < first {
        first = s;
    }
    if s >= first + shown {
        first = s + 1 - shown;
    }
    first.min(last)
}

// MARK: - Addresses

struct Parts<'a> {
    scheme: &'a str,
    user: Option<&'a str>,
    host: &'a str,
    port: Option<&'a str>,
    path: &'a str,
    rest: &'a str,
}

fn parts(url: &str) -> Option<Parts<'_>> {
    let (scheme, after) = url.split_once("://")?;
    let end = after.find(['/', '?', '#']).unwrap_or(after.len());
    let (authority, tail) = after.split_at(end);
    let (user, hostport) = match authority.rsplit_once('@') {
        Some((u, h)) => (Some(u), h),
        None => (None, authority),
    };
    let (host, port) = if hostport.starts_with('[') {
        match hostport.split_once("]:") {
            Some((h, p)) => (&hostport[..h.len() + 1], Some(p)),
            None => (hostport, None),
        }
    } else {
        match hostport.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        }
    };
    if host.is_empty() {
        return None;
    }
    let path_end = tail.find(['?', '#']).unwrap_or(tail.len());
    Some(Parts { scheme, user, host, port, path: &tail[..path_end], rest: &tail[path_end..] })
}

/// One page however it was written: host lowercased without `www.`, no trailing `/`.
pub fn comparable_url(url: &str) -> String {
    let Some(p) = parts(url) else { return url.to_string() };
    let host = p.host.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path = p.path.strip_suffix('/').unwrap_or(p.path);
    let user = p.user.map(|u| format!("{u}@")).unwrap_or_default();
    let port = p.port.map(|p| format!(":{p}")).unwrap_or_default();
    format!("{}://{user}{host}{port}{path}{}", p.scheme.to_ascii_lowercase(), p.rest)
}

/// What an inline completion writes for a page: its comparable address without the scheme.
pub fn completion_address(url: &str) -> String {
    let s = comparable_url(url);
    s.split_once("://").map_or(s.clone(), |(_, r)| r.to_string())
}

/// Sites where one page's address changes while it stays the same page: they also match by title.
const TITLE_AND_HOST_HOSTS: [&str; 13] = [
    "figma.com", "www.figma.com", "notion.so", "www.notion.so", "github.com", "zoom.us", "maps.google.com",
    "console.cloud.google.com", "app.slack.com", "linear.app", "www.youtube.com", "docs.google.com", "mail.google.com",
];

/// What makes two rows the same page.
pub fn dedupe_keys(id: &str, url: Option<&str>, title: &str) -> Vec<String> {
    let Some(url) = url else { return vec![id.to_string()] };
    let Some(host) = crate::url::host(url).map(str::to_lowercase) else { return vec![id.to_string()] };
    let page = comparable_url(url);
    if TITLE_AND_HOST_HOSTS.contains(&host.as_str()) { vec![page, format!("{host}|{}", title.to_lowercase())] } else { vec![page] }
}

/// A row for `kept_rows`.
#[derive(Clone, Debug, PartialEq)]
pub struct DedupeRow {
    pub keys: Vec<String>,
    pub score: f64,
    pub is_open_tab: bool,
}

/// Rows sharing a key are one: an open tab wins, else the better score; the group keeps its best
/// score. Returns (row index, score), best first, ties in order.
pub fn kept_rows(rows: &[DedupeRow]) -> Vec<(usize, f64)> {
    let mut parent: Vec<usize> = (0..rows.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut by_key: HashMap<&str, usize> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        for k in &row.keys {
            if let Some(&j) = by_key.get(k.as_str()) {
                let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                if a != b {
                    parent[a.max(b)] = a.min(b);
                }
            } else {
                by_key.insert(k, i);
            }
        }
    }
    let mut best: HashMap<usize, (usize, f64)> = HashMap::new();
    let mut order = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let g = root(&mut parent, i);
        match best.get(&g).copied() {
            None => {
                best.insert(g, (i, row.score));
                order.push(g);
            }
            Some((held, score)) => {
                let current = &rows[held];
                let wins = if row.is_open_tab != current.is_open_tab { row.is_open_tab } else { row.score > current.score };
                best.insert(g, (if wins { i } else { held }, score.max(row.score)));
            }
        }
    }
    let mut kept: Vec<(usize, (usize, f64))> = order.iter().enumerate().map(|(o, g)| (o, best[g])).collect();
    kept.sort_by(|a, b| b.1.1.partial_cmp(&a.1.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    kept.into_iter().map(|(_, k)| k).collect()
}

/// An address as the bar shows it: no scheme or `www.`, no trailing `/`, at most 70 characters.
pub fn human_url(url: &str) -> String {
    let mut s = url;
    for p in ["https://www.", "http://www.", "https://", "http://"] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest;
            break;
        }
    }
    let s = s.strip_suffix('/').unwrap_or(s);
    if s.chars().count() > 70 { format!("{}…", s.chars().take(67).collect::<String>()) } else { s.to_string() }
}

/// Cra's `TypedCompletion`: the address typed most often on a site that starts as typed.
pub mod typed_completion {
    use super::completion_address;

    #[derive(Clone, Debug, PartialEq)]
    pub struct Page {
        pub url: String,
        pub typed_count: i64,
        site: String,
        address: String,
    }

    impl Page {
        pub fn new(url: &str, typed_count: i64) -> Option<Page> {
            let host = crate::url::host(url)?.to_lowercase();
            if host.is_empty() {
                return None;
            }
            let host = host.strip_prefix("www.").map(str::to_string).unwrap_or(host);
            let site = match crate::url::port(url) {
                Some(p) => format!("{host}:{p}"),
                None => host,
            };
            Some(Page { url: url.to_string(), typed_count, site, address: completion_address(url) })
        }
    }

    /// (page, completion) for `query`.
    pub fn lead(query: &str, pages: &[Page]) -> Option<(String, String)> {
        let q = query.to_lowercase();
        let www = q.starts_with("www.");
        let name = if www { &q[4..] } else { q.as_str() };
        if name.is_empty() || name.contains(' ') || name.contains('/') {
            return None;
        }
        let mut typed: std::collections::BTreeMap<&str, i64> = std::collections::BTreeMap::new();
        for p in pages.iter().filter(|p| p.typed_count > 0 && p.site.starts_with(name)) {
            *typed.entry(&p.site).or_default() += p.typed_count;
        }
        // Most typed; on a tie the site first in order.
        let site = typed.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))?.0.to_string();
        let best = pages.iter().filter(|p| p.site == site && p.typed_count > 0).min_by(|a, b| {
            a.address
                .chars()
                .count()
                .cmp(&b.address.chars().count())
                .then(b.typed_count.cmp(&a.typed_count))
                .then(a.address.cmp(&b.address))
        })?;
        let completion = format!("{}{}", if www { "www." } else { "" }, best.address);
        (completion.chars().count() > q.chars().count() && completion.starts_with(&q)).then(|| (best.url.clone(), completion))
    }

    /// A typed address is kept under its root page: `https://x.com` as `https://x.com/`.
    pub fn key(url: &str) -> String {
        match super::parts(url) {
            Some(p) if p.path.is_empty() && p.rest.is_empty() => format!("{url}/"),
            _ => url.to_string(),
        }
    }
}

/// Sites the bar offers by name before they were ever visited (Cra's list, less the author's own).
pub const POPULAR_DOMAINS: &[&str] = &[
    "google.com", "youtube.com", "github.com", "gmail.com", "mail.google.com", "docs.google.com", "drive.google.com",
    "calendar.google.com", "maps.google.com", "chatgpt.com", "claude.ai", "x.com", "twitter.com", "reddit.com",
    "wikipedia.org", "en.wikipedia.org", "amazon.com", "apple.com", "developer.apple.com", "netflix.com", "linkedin.com",
    "facebook.com", "instagram.com", "notion.so", "figma.com", "slack.com", "app.slack.com", "discord.com", "zoom.us",
    "vercel.com", "stackoverflow.com", "npmjs.com", "medium.com", "nytimes.com", "bbc.com", "spotify.com",
    "open.spotify.com", "dr.dk", "tv2.dk", "jysk.com", "jysk.dk", "stripe.com", "dashboard.stripe.com", "cloudflare.com",
    "aws.amazon.com", "console.cloud.google.com", "linear.app", "trello.com", "asana.com", "dropbox.com",
    "icloud.com", "twitch.tv", "pinterest.com", "ebay.com", "booking.com", "airbnb.com", "paypal.com",
    "convex.dev", "supabase.com", "openai.com", "platform.openai.com", "anthropic.com", "huggingface.co",
    "producthunt.com", "news.ycombinator.com", "arc.net",
];

// MARK: - History and ranking records

/// A profile as history entries name it.
pub fn profile_key(profile: Option<Id>) -> String {
    profile.map_or_else(|| "default".to_string(), |p| p.to_string())
}

/// How many pages history keeps; the least recent go.
pub const HISTORY_KEPT: usize = 5000;

impl HistoryEntry {
    pub fn visited_in(&mut self, profile: Option<Id>) {
        let k = profile_key(profile);
        let known = self.profiles.get_or_insert_with(Vec::new);
        if !known.contains(&k) {
            known.push(k);
        }
    }

    /// Whether the bar on `profile` lists it: entries from before profiles were kept, everywhere.
    pub fn suggested_on(&self, profile: Option<Id>) -> bool {
        self.profiles.as_ref().is_none_or(|p| p.contains(&profile_key(profile)))
    }
}

/// `history.json` kept by address.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub by_url: BTreeMap<String, HistoryEntry>,
}

impl History {
    pub fn from_entries(entries: Vec<HistoryEntry>) -> History {
        History { by_url: entries.into_iter().map(|e| (e.url.clone(), e)).collect() }
    }

    pub fn entries(&self) -> Vec<HistoryEntry> {
        self.by_url.values().cloned().collect()
    }

    fn entry(&mut self, url: &str, now: Timestamp) -> &mut HistoryEntry {
        self.by_url.entry(url.to_string()).or_insert_with(|| HistoryEntry {
            url: url.to_string(),
            title: String::new(),
            last_visit: now,
            visit_count: 0,
            profiles: None,
            typed_count: None,
        })
    }

    /// A page was visited. Only web pages count.
    pub fn record_visit(&mut self, url: &str, title: &str, profile: Option<Id>, now: Timestamp) {
        if !url.starts_with("http") {
            return;
        }
        let e = self.entry(url, now);
        e.visited_in(profile);
        e.visit_count += 1;
        e.last_visit = now;
        if !title.is_empty() {
            e.title = title.to_string();
        }
        self.trim();
    }

    /// Settings ▸ Privacy ▸ Clear browsing data (Cra's BrowsingDataClear): the pages visited on
    /// `profile` since `since` leave the history; a page also visited on another profile stays
    /// there. Entries from before profiles were kept count as every profile's. How many went.
    pub fn clear_since(&mut self, profile: Option<Id>, since: Timestamp) -> usize {
        let key = profile_key(profile);
        let before = self.by_url.len();
        self.by_url.retain(|_, e| {
            if e.last_visit < since {
                return true;
            }
            match e.profiles.as_mut() {
                None => false,
                Some(p) => {
                    p.retain(|k| *k != key);
                    !p.is_empty()
                }
            }
        });
        before - self.by_url.len()
    }

    /// A page's title came after its visit was recorded.
    pub fn retitle(&mut self, url: &str, title: &str) {
        if let Some(e) = self.by_url.get_mut(url).filter(|_| !title.is_empty()) {
            e.title = title.to_string();
        }
    }

    /// An address was typed and opened from the bar: it completes from then on.
    pub fn record_typed(&mut self, url: &str, profile: Option<Id>, now: Timestamp) {
        if !url.starts_with("http") {
            return;
        }
        let key = typed_completion::key(url);
        let e = self.entry(&key, now);
        e.visited_in(profile);
        e.typed_count = Some(e.typed_count.unwrap_or(0) + 1);
    }

    pub(crate) fn trim(&mut self) {
        if self.by_url.len() <= HISTORY_KEPT {
            return;
        }
        let mut by_age: Vec<(Timestamp, String)> = self.by_url.values().map(|e| (e.last_visit, e.url.clone())).collect();
        by_age.sort();
        let drop = by_age.len() - HISTORY_KEPT;
        for (_, url) in by_age.into_iter().take(drop) {
            self.by_url.remove(&url);
        }
    }
}

impl RankingData {
    /// A tab was switched to: its last ten switches are kept.
    pub fn record_switch(&mut self, tab: Id, now: Timestamp) {
        let dates = self.recently_switched_to_tabs.entry(tab).or_default();
        dates.push(now);
        if dates.len() > 10 {
            let extra = dates.len() - 10;
            dates.drain(..extra);
        }
    }

    /// `query` led to `url`: the next time it ranks first. At most 500 queries are kept.
    pub fn record_query(&mut self, query: &str, url: &str) {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return;
        }
        self.queries_to_selected.insert(q.clone(), url.to_string());
        // Over the cap another query goes (the file keeps no order to pick the oldest by, as in
        // Cra), never the one just learned.
        if self.queries_to_selected.len() > 500
            && let Some(k) = self.queries_to_selected.keys().find(|k| **k != q).cloned() {
                self.queries_to_selected.remove(&k);
            }
    }

    pub fn record_command(&mut self, id: &str) {
        *self.command_usage.entry(id.to_string()).or_default() += 1;
    }
}

// MARK: - Suggestions

/// A command the bar can run: a menu action.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandSpec {
    pub id: String,
    pub name: String,
    /// Other words that find it.
    pub triggers: Vec<String>,
    /// Its key, as the menu shows it.
    pub shortcut: Option<String>,
    pub symbol: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SuggestionKind {
    SwitchToTab(Id),
    Archived(Id),
    History,
    Navigate,
    Search,
    TopDomain,
    Command(String),
    SwitchSpace(Id),
    MoveToSpace(Id),
    /// ⌘T's "Show in Sidebar" row for a folder of the space shown (Cra's revealFolder).
    RevealFolder(Id),
    /// "Pin to <space> / <folder>": the tab shown goes into the folder (Cra's moveToFolder, #1040).
    MoveToFolder(Id),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub id: String,
    pub kind: SuggestionKind,
    pub title: String,
    pub subtitle: String,
    pub url: Option<String>,
    /// An SF Symbol for rows without a page.
    pub symbol: Option<String>,
    /// What Return does, on the right: "Switch to Tab", "Restore", a key.
    pub trailing: Option<String>,
    pub score: f64,
    pub space_id: Option<Id>,
    /// The icon the row shows, from the favicon cache.
    pub favicon_key: Option<String>,
    /// A weak text match, below which search suggestions may go.
    pub loose: bool,
}

impl Suggestion {
    fn new(id: String, kind: SuggestionKind, title: String, url: Option<String>, score: f64) -> Suggestion {
        let favicon_key = url.as_deref().and_then(crate::favicon::key::section);
        Suggestion { id, kind, title, subtitle: String::new(), url, symbol: None, trailing: None, score, space_id: None, favicon_key, loose: false }
    }

    pub fn tab_id(&self) -> Option<Id> {
        match self.kind {
            SuggestionKind::SwitchToTab(id) => Some(id),
            _ => None,
        }
    }

    /// A site the bar offers on its own rather than one the person has been to.
    pub fn is_preset_site(&self) -> bool {
        !matches!(self.kind, SuggestionKind::SwitchToTab(_) | SuggestionKind::Archived(_) | SuggestionKind::History)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SuggestionResult {
    pub items: Vec<Suggestion>,
    /// The text the field completes to, the part past what was typed selected.
    pub inline_completion: Option<String>,
    pub completion_row_id: Option<String>,
    pub query: String,
    /// The scope Tab would enter for this text: "Search YouTube  Tab" at the end of the field.
    pub scope: Option<crate::site_search::Scope>,
}

/// Everything the bar reads.
pub struct Context<'a> {
    pub doc: &'a SidebarDocument,
    pub archive: &'a crate::archive::Archive,
    pub history: &'a History,
    pub ranking: &'a RankingData,
    pub settings: &'a AppSettings,
    pub commands: &'a [CommandSpec],
    /// The tab shown, which the bar doesn't offer.
    pub current_tab: Option<Id>,
    pub focused_space: Id,
    pub engine: SearchEngine,
    /// `~` in a typed path.
    pub home: &'a str,
    pub now: Timestamp,
    /// The search engine's suggestions for the text, as far as they came in.
    pub remote: &'a [crate::site_search::RemoteItem],
    /// The person's engines with a keyword ("yt"), which Tab scopes the bar to.
    pub keywords: &'a [crate::site_search::Keyword],
    /// ⌘T's space, whose folders the bar offers to show in the sidebar; None for ⌘L.
    pub folder_space: Option<Id>,
}

/// How well `q` (lower-cased) names a command: its start, a word's start, one of its other words,
/// anywhere in it; 0 when not at all.
fn command_score(q: &str, name: &str, triggers: &[String]) -> f64 {
    let n = name.to_lowercase();
    if n.starts_with(q) {
        80.0
    } else if n.split(' ').any(|w| w.starts_with(q)) {
        68.0
    } else if triggers.iter().any(|t| t.starts_with(q)) {
        70.0
    } else if n.contains(q) {
        50.0
    } else {
        0.0
    }
}

const LOOSE_BELOW: f64 = 50.0;

/// What the bar scores a query against: a key for every open tab, archived tab and page in the
/// history it may offer. Making the keys is most of the work of a keystroke with a long history,
/// so the app makes the index once when the bar opens and scores each keystroke against it.
/// Entries are found again by id (a tab), id and place (the Archive) or URL (history) only once
/// they score, and one that went meanwhile is passed over.
#[derive(Debug, Default)]
pub struct SearchIndex {
    tabs: Vec<(Id, score::Key)>,
    archive: Vec<(Id, usize, score::Key)>,
    history: Vec<(String, score::Key)>,
}

fn searchable(title: &str, url: &str) -> score::Key {
    score::Key::new(&title.to_lowercase(), &human_url(url).to_lowercase(), &crate::url::host(url).unwrap_or("").to_lowercase())
}

impl Context<'_> {
    fn age(&self, t: Option<Timestamp>) -> Option<f64> {
        t.map(|t| self.now.seconds_since(t) as f64)
    }

    fn profile(&self) -> Option<Id> {
        self.doc.space(self.focused_space).and_then(|s| s.profile_id)
    }

    /// The tabs the bar searches: the focused space's, or every space's on the same profile.
    fn tabs(&self) -> Vec<&SidebarItem> {
        let profile = self.profile();
        self.doc
            .ordered_spaces()
            .into_iter()
            .filter(|s| {
                if self.settings.command_bar_current_space_only { s.id == self.focused_space } else { s.profile_id == profile }
            })
            .flat_map(|s| {
                [s.favorites_container_id, s.pinned_container_id, s.today_container_id]
                    .into_iter()
                    .flat_map(|c| self.doc.tabs_under(c))
                    .collect::<Vec<_>>()
            })
            // Spaces on one profile share its favorites: each tab once.
            .scan(std::collections::HashSet::new(), |seen, t| Some(seen.insert(t.id).then_some(t)))
            .flatten()
            .collect()
    }

    fn archive_suggested(&self, e: &ArchivedItem) -> bool {
        let profile = self.profile();
        if let Some(space) = e.source_space_id {
            // A deleted space's tabs are offered everywhere.
            return self.doc.space(space).is_none_or(|s| s.profile_id == profile);
        }
        e.source_profile.as_ref().is_none_or(|p| *p == profile_key(profile))
    }

    fn space_title(&self, id: Option<Id>) -> String {
        id.and_then(|s| self.doc.space(s)).map(|s| s.title.clone()).unwrap_or_default()
    }

    fn typed_row(&self, query: &str) -> Suggestion {
        if typed::looks_like_url(query, true) {
            let url = typed::from_input(query, self.home);
            let mut s = Suggestion::new("typed".into(), SuggestionKind::Navigate, query.into(), Some(url), 1000.0);
            s.subtitle = "Open URL".into();
            s.symbol = Some("globe".into());
            return s;
        }
        let mut s = Suggestion::new("typed".into(), SuggestionKind::Search, query.into(), Some(self.engine.search_url(query)), 1000.0);
        s.subtitle = format!("Search {}", self.engine.label());
        s.symbol = Some("magnifyingglass".into());
        s
    }

    /// The empty bar: the tabs used last, then the two tabs archived last.
    fn recent(&self) -> Vec<Suggestion> {
        let rows = (self.settings.command_bar_recent_rows.clamp(1, 20)) as usize;
        let tabs: Vec<&SidebarItem> = self.tabs().into_iter().filter(|t| Some(t.id) != self.current_tab).collect();
        let mut out: Vec<Suggestion> = most_recent(tabs, rows.max(7), |t| t.tab().and_then(|d| d.time_last_active_at))
            .into_iter()
            .take(rows)
            .map(|t| self.tab_row(t, 0.0))
            .collect();
        for e in self.archive.iter().filter(|e| e.item.is_tab() && self.archive_suggested(e)).take(2) {
            out.push(self.archive_row(e, 0.0));
        }
        out
    }

    fn tab_row(&self, tab: &SidebarItem, score: f64) -> Suggestion {
        let url = tab.tab().map(|t| t.url.clone()).unwrap_or_default();
        let mut s = Suggestion::new(format!("tab:{}", tab.id), SuggestionKind::SwitchToTab(tab.id), tab.display_title(), Some(url.clone()), score);
        let space = self.doc.space_of_item(tab.id);
        s.space_id = space;
        let pinned = if self.doc.is_pinned(tab.id) { "Pinned" } else { "" };
        s.subtitle = [self.space_title(space).as_str(), pinned, &human_url(&url)].iter().filter(|p| !p.is_empty()).copied().collect::<Vec<_>>().join(" · ");
        s.trailing = Some("Switch to Tab".into());
        s.favicon_key = tab.tab().and_then(|t| t.icon_key()).map(str::to_string).or(s.favicon_key);
        s
    }

    fn archive_row(&self, e: &ArchivedItem, score: f64) -> Suggestion {
        let url = e.item.tab().map(|t| t.url.clone()).unwrap_or_default();
        let mut s = Suggestion::new(format!("arch:{}", e.id()), SuggestionKind::Archived(e.id()), e.item.display_title(), Some(url.clone()), score);
        let space = self.space_title(e.source_space_id);
        s.space_id = (!space.is_empty()).then_some(e.source_space_id).flatten();
        s.subtitle = [format!("Archived {}", relative(e.archived_at, self.now)), space, human_url(&url)]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        s.trailing = Some("Restore".into());
        s.favicon_key = e.item.tab().and_then(|t| t.icon_key()).map(str::to_string).or(s.favicon_key);
        s
    }

    fn command_rows(&self, q: &str) -> Vec<Suggestion> {
        if q.chars().count() < 2 {
            return Vec::new();
        }
        let name_score = |name: &str, triggers: &[String]| command_score(q, name, triggers);
        let mut out = Vec::new();
        for c in self.commands {
            let s = name_score(&c.name, &c.triggers);
            if s <= 0.0 {
                continue;
            }
            let uses = self.ranking.command_usage.get(&c.id).copied().unwrap_or(0).clamp(0, 10);
            let mut row = Suggestion::new(format!("cmd:{}", c.id), SuggestionKind::Command(c.id.clone()), c.name.clone(), None, s + uses as f64 * 2.0);
            row.subtitle = "Command".into();
            row.symbol = Some(c.symbol.clone().unwrap_or_else(|| "command".into()));
            row.trailing = c.shortcut.clone();
            out.push(row);
        }
        for space in self.doc.ordered_spaces() {
            let title = format!("Focus on {}", space.title);
            let s = name_score(&title, &[space.title.to_lowercase()]).max(if names_space(q, &space.title) { 68.0 } else { 0.0 });
            if s > 0.0 && space.id != self.focused_space {
                let mut row = Suggestion::new(format!("space:{}", space.id), SuggestionKind::SwitchSpace(space.id), title, None, s);
                row.subtitle = "Space".into();
                row.space_id = Some(space.id);
                out.push(row);
            }
            if self.current_tab.is_some() && space.id != self.focused_space {
                let title = format!("Move Tab to {}", space.title);
                let m = name_score(&title, &["move".to_string()]);
                if m > 0.0 {
                    let mut row = Suggestion::new(format!("move:{}", space.id), SuggestionKind::MoveToSpace(space.id), title, None, m - 5.0);
                    row.subtitle = "Space".into();
                    row.symbol = Some("arrow.right.square".into());
                    out.push(row);
                }
            }
        }
        out
    }

    /// Arc's "Pin to <space> / <folder path>" rows (Cra #1040): every pinned folder of every space,
    /// nested ones too, found by the start of a word of its own name, not its path.
    fn pin_to_folder_rows(&self, q: &str) -> Vec<Suggestion> {
        if self.current_tab.is_none() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for space in self.doc.ordered_spaces() {
            let space_name = if space.title.is_empty() { "Space".to_string() } else { space.title.clone() };
            let mut stack: Vec<(Id, Vec<String>)> = self.doc.children(space.pinned_container_id).iter().rev().map(|c| (c.id, vec![space_name.clone()])).collect();
            let mut seen = HashSet::new();
            while let Some((id, above)) = stack.pop() {
                let Some(item) = self.doc.item(id) else { continue };
                if !seen.insert(id) || !item.is_folder() || item.is_live_folder() || item.is_tab_group() {
                    continue;
                }
                let name = item.display_title();
                let mut path = above;
                path.push(name.clone());
                let n = score::nfc(&name.to_lowercase()).into_owned();
                let m = if n.starts_with(q) {
                    80.0
                } else if n.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
                    68.0
                } else {
                    0.0
                };
                if m > 0.0 {
                    let kind = if self.settings.folder_cards { "Group" } else { "Folder" };
                    let mut row = Suggestion::new(format!("folder:{id}"), SuggestionKind::MoveToFolder(id), format!("Pin to {}", path.join(" / ")), None, m - 5.0);
                    row.subtitle = kind.into();
                    row.symbol = Some("folder".into());
                    row.space_id = Some(space.id);
                    out.push(row);
                }
                stack.extend(item.children.iter().rev().map(|c| (*c, path.clone())));
            }
        }
        out
    }

    /// ⌘T's folder rows for the space shown (Cra's searchableFolders): a folder named as typed
    /// first, else at most one with a word starting with it, so a letter or two never pushes the
    /// tabs out. Each says "Show in Sidebar". The second value: one was named exactly.
    fn folder_rows(&self, q: &str) -> (Vec<Suggestion>, bool) {
        let Some(space) = self.folder_space.and_then(|s| self.doc.space(s)) else { return (Vec::new(), false) };
        let kind = if self.settings.folder_cards { "Group" } else { "Folder" };
        let mut folders = Vec::new();
        for root in [space.pinned_container_id, space.today_container_id] {
            let mut stack: Vec<Id> = self.doc.children(root).iter().rev().map(|c| c.id).collect();
            let mut seen = HashSet::new();
            while let Some(id) = stack.pop() {
                let Some(item) = self.doc.item(id) else { continue };
                if !seen.insert(id) || !item.is_folder() || item.is_tab_group() {
                    continue;
                }
                folders.push(item);
                stack.extend(item.children.iter().rev().copied());
            }
        }
        let row = |f: &SidebarItem| {
            let mut s = Suggestion::new(format!("reveal:{}", f.id), SuggestionKind::RevealFolder(f.id), f.display_title(), None, 0.0);
            s.subtitle = kind.into();
            s.symbol = Some("folder".into());
            s.trailing = Some("Show in Sidebar".into());
            s
        };
        let lower = |f: &SidebarItem| score::nfc(&f.display_title().to_lowercase()).into_owned();
        let named: Vec<Suggestion> = folders.iter().filter(|f| lower(f) == q).map(|f| row(f)).collect();
        let begins = folders.iter().find(|f| {
            let t = lower(f);
            t != q && t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q))
        });
        let exact = !named.is_empty();
        let mut out = named;
        out.extend(begins.map(|f| row(f)));
        (out, exact)
    }

    /// The keys the bar scores against, for the focused space's profile.
    pub fn index(&self) -> SearchIndex {
        let tabs = self.tabs().into_iter().filter_map(|t| Some((t.id, searchable(&t.display_title(), &t.tab()?.url)))).collect();
        let archive = self
            .archive
            .iter()
            .enumerate()
            .filter(|(_, e)| e.item.is_tab() && self.archive_suggested(e))
            .map(|(at, e)| (e.id(), at, searchable(&e.item.display_title(), e.item.tab().map_or("", |t| t.url.as_str()))))
            .collect();
        let profile = self.profile();
        let history = self
            .history
            .by_url
            .values()
            .filter(|h| h.suggested_on(profile))
            .map(|h| (h.url.clone(), searchable(&h.title, &h.url)))
            .collect();
        SearchIndex { tabs, archive, history }
    }

    /// What the bar lists for `raw`.
    pub fn suggestions(&self, raw: &str) -> SuggestionResult {
        if raw.trim().is_empty() {
            return self.suggestions_in(raw, &SearchIndex::default());
        }
        self.suggestions_in(raw, &self.index())
    }

    /// What the bar lists for `raw`, scored against `index` (from `index()` on this data).
    pub fn suggestions_in(&self, raw: &str, index: &SearchIndex) -> SuggestionResult {
        let query = raw.trim();
        let q = score::nfc(&query.to_lowercase()).into_owned();
        let mut result = SuggestionResult { query: query.to_string(), ..Default::default() };
        if q.is_empty() {
            result.items = self.recent();
            return result;
        }

        let open_urls: HashSet<&str> =
            index.tabs.iter().filter_map(|(id, _)| self.doc.item(*id)?.tab().map(|d| d.url.as_str())).collect();
        let mut dedupe: HashMap<String, Vec<String>> = HashMap::new();

        let mut items: Vec<Suggestion> = Vec::new();
        for (id, key) in &index.tabs {
            if Some(*id) == self.current_tab {
                continue;
            }
            let Some(item) = self.doc.item(*id).filter(|i| i.is_tab()) else { continue };
            let mut s = score::score(&q, key);
            let custom = item.title.as_ref().map(|c| c.to_lowercase());
            let loose = s < LOOSE_BELOW && !custom.as_ref().is_some_and(|c| c.starts_with(&q));
            if custom.is_some_and(|c| c.starts_with(&q)) {
                s += 40.0;
            }
            if s < 30.0 {
                continue;
            }
            s += recency_boost(self.age(item.tab().and_then(|d| d.time_last_active_at)));
            s += recent_switches(self.ranking.recently_switched_to_tabs.get(&item.id), self.now) as f64 * 3.0;
            let mut row = self.tab_row(item, s);
            row.loose = loose;
            let url = item.tab().map(|d| d.url.as_str());
            dedupe.insert(row.id.clone(), dedupe_keys(&row.id, url, &item.display_title()));
            items.push(row);
        }
        for (id, at, key) in &index.archive {
            let text = score::score(&q, key);
            let mut s = text * 0.85;
            if s < 30.0 {
                continue;
            }
            // Where it was when the index was made, else wherever it went.
            let entry = self.archive.get(*at).filter(|e| e.id() == *id).or_else(|| self.archive.iter().find(|e| e.id() == *id));
            let Some(item) = entry else { continue };
            s += recency_boost(self.age(Some(item.archived_at))) * 0.5;
            let mut row = self.archive_row(item, s);
            row.loose = text < LOOSE_BELOW;
            let url = item.item.tab().map_or("", |d| d.url.as_str());
            dedupe.insert(row.id.clone(), dedupe_keys(&row.id, Some(url), &item.item.display_title()));
            items.push(row);
        }
        for (url, key) in &index.history {
            if open_urls.contains(url.as_str()) {
                continue;
            }
            let text = score::score(&q, key);
            let mut s = text * 0.8;
            if s < 30.0 {
                continue;
            }
            let Some(item) = self.history.by_url.get(url) else { continue };
            s += (item.visit_count as f64).min(20.0) * 1.5 + recency_boost(self.age(Some(item.last_visit))) * 0.6;
            let title = if item.title.is_empty() { human_url(&item.url) } else { item.title.clone() };
            let id = format!("hist:{}", item.url);
            dedupe.insert(id.clone(), dedupe_keys(&id, Some(&item.url), &title));
            let mut row = Suggestion::new(id, SuggestionKind::History, title, Some(item.url.clone()), s);
            row.subtitle = human_url(&item.url);
            row.symbol = Some("clock".into());
            row.loose = text < LOOSE_BELOW;
            items.push(row);
        }
        if !q.contains(' ') {
            for (i, d) in POPULAR_DOMAINS.iter().enumerate() {
                let bare = d.strip_prefix("www.").unwrap_or(d);
                if !(bare.starts_with(&q) || d.starts_with(&q)) {
                    continue;
                }
                let mut row = Suggestion::new(format!("top:{d}"), SuggestionKind::TopDomain, bare.into(), Some(format!("https://{d}/")), 72.0 - i as f64 * 0.1);
                row.subtitle = "Open URL".into();
                row.symbol = Some("globe".into());
                items.push(row);
            }
        }
        items.extend(self.command_rows(&q));
        items.extend(self.pin_to_folder_rows(&q));

        // Learned: the person picked this page for this text before.
        if let Some(learned) = self.ranking.queries_to_selected.get(&q) {
            for s in items.iter_mut().filter(|s| s.url.as_ref() == Some(learned)) {
                s.score += 150.0;
            }
        }

        let rows: Vec<DedupeRow> = items
            .iter()
            .map(|s| {
                let command = matches!(s.kind, SuggestionKind::Command(_));
                let keys = if command { None } else { dedupe.remove(&s.id) };
                DedupeRow {
                    keys: keys.unwrap_or_else(|| dedupe_keys(&s.id, if command { None } else { s.url.as_deref() }, &s.title)),
                    score: s.score,
                    is_open_tab: s.tab_id().is_some(),
                }
            })
            .collect();
        // Each row is kept at most once, so it is moved, not copied.
        let mut found: Vec<Option<Suggestion>> = items.into_iter().map(Some).collect();
        let mut items: Vec<Suggestion> = kept_rows(&rows)
            .into_iter()
            .filter_map(|(i, score)| found[i].take().map(|s| Suggestion { score, ..s }))
            .collect();

        let profile = self.profile();
        let typed_pages: Vec<(typed_completion::Page, &HistoryEntry)> = self
            .history
            .by_url
            .values()
            .filter_map(|h| {
                let n = h.typed_count.filter(|n| *n > 0)?;
                if !h.suggested_on(profile) {
                    return None;
                }
                typed_completion::Page::new(&h.url, n).map(|p| (p, h))
            })
            .collect();
        let mut completion = self.typed_completion(&q, &mut items, &typed_pages).or_else(|| inline_completion(&q, &items));

        let named_command = items.first().is_some_and(|t| matches!(t.kind, SuggestionKind::Command(_)) && t.score >= 68.0);
        let titles: Vec<Option<String>> = items
            .iter()
            .map(|r| match r.kind {
                SuggestionKind::SwitchSpace(id) => self.doc.space(id).map(|s| s.title.clone()),
                _ => None,
            })
            .collect();
        let space = leading_space(&q, raw.ends_with(' '), titles.iter().map(|t| t.as_deref()));
        let space_arg = space.and_then(|i| titles[i].as_deref().map(|n| (i, n)));
        let completion_index = completion.as_ref().and_then(|(_, id)| items.iter().position(|s| &s.id == id));
        let typed = self.typed_row(query);
        match first_row(raw, space_arg, completion_index, named_command) {
            FirstRow::Space(lead) => {
                let focus = items.remove(lead);
                let completing = completion.as_ref().and_then(|(_, id)| items.iter().position(|s| &s.id == id)).map(|i| items.remove(i));
                let mut front = vec![focus];
                front.extend(completing);
                front.push(typed);
                items.splice(0..0, front);
                completion = None;
            }
            FirstRow::Completion(i) => {
                let row = items.remove(i);
                items.insert(0, row);
                items.insert(1, typed);
            }
            FirstRow::Command => items.insert(1.min(items.len()), typed),
            FirstRow::Typed => items.insert(0, typed),
        }
        let (folders, exact) = self.folder_rows(&q);
        if !folders.is_empty() {
            let at = if exact { 0 } else { items.len().min(2) };
            items.splice(at..at, folders);
            if exact {
                completion = None;
            }
        }
        // The engine's suggestions go before the first loose match, as long as they reach the rows shown.
        if self.settings.search_suggestions {
            let at = items.iter().position(|s| s.loose).unwrap_or(items.len());
            if at < VISIBLE_ROWS {
                let found = self.search_suggestions(query, &items);
                let room = VISIBLE_ROWS - at;
                items.splice(at..at, found.into_iter().take(room));
            }
        }
        let rows = (self.settings.command_bar_rows.clamp(5, 30)) as usize;
        items.truncate(rows);
        result.items = items;
        result.completion_row_id = completion.as_ref().map(|(_, id)| id.clone());
        result.scope = crate::site_search::Scope::offered(query, completion.as_ref().map(|(text, _)| text.as_str()), self.keywords);
        result.inline_completion = completion.map(|(text, _)| text);
        result
    }

    /// The engine's suggestions not already listed, as search rows, or site rows for its sites.
    fn search_suggestions(&self, query: &str, items: &[Suggestion]) -> Vec<Suggestion> {
        let q = query.to_lowercase();
        let titles: HashSet<String> = items.iter().map(|s| s.title.to_lowercase()).collect();
        let urls: HashSet<&str> = items.iter().filter_map(|s| s.url.as_deref()).collect();
        self.remote
            .iter()
            .filter_map(|r| {
                let t = r.text.to_lowercase();
                if t == q || titles.contains(&t) {
                    return None;
                }
                let Some(url) = &r.url else {
                    let mut s = Suggestion::new(format!("sugg:{t}"), SuggestionKind::Search, r.text.clone(), Some(self.engine.search_url(&r.text)), 0.0);
                    s.symbol = Some("magnifyingglass".into());
                    return Some(s);
                };
                if urls.contains(url.as_str()) {
                    return None;
                }
                let mut s = Suggestion::new(format!("sugg:{url}"), SuggestionKind::History, r.text.clone(), Some(url.clone()), 0.0);
                s.symbol = Some("globe".into());
                Some(s)
            })
            .collect()
    }

    /// The bar scoped to a site (after Tab): one row, the typed text searched there.
    pub fn suggestions_in_site(&self, raw: &str, site: &crate::site_search::SiteSearch) -> SuggestionResult {
        let query = raw.trim();
        let mut result = SuggestionResult { query: query.to_string(), ..Default::default() };
        if query.is_empty() {
            return result;
        }
        let mut s = Suggestion::new("typed".into(), SuggestionKind::Search, query.into(), Some(site.search_url(query)), 1000.0);
        s.subtitle = format!("Search {}", site.name);
        s.symbol = Some("magnifyingglass".into());
        s.favicon_key = None;
        result.items = vec![s];
        result
    }

    /// The bar scoped to the browser's actions (Tab on the empty field, Arc's `typeTravel`): every
    /// command with its key, the most used first; typed, the ones the text names.
    pub fn suggestions_in_actions(&self, raw: &str) -> SuggestionResult {
        let query = raw.trim();
        let q = query.to_lowercase();
        let mut result = SuggestionResult { query: query.to_string(), ..Default::default() };
        let listed: Vec<&CommandSpec> = self.commands.iter().filter(|c| !crate::site_search::ACTIONS_REOPENING_THE_BAR.contains(&c.id.as_str())).collect();
        let candidates: Vec<(usize, f64, i64)> = listed
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let score = if q.is_empty() { 0.0 } else { command_score(&q, &c.name, &c.triggers) };
                (i, score, self.ranking.command_usage.get(&c.id).copied().unwrap_or(0))
            })
            .collect();
        let rows = (self.settings.command_bar_rows.clamp(5, 30)) as usize;
        result.items = crate::site_search::rank_actions(&candidates, !q.is_empty())
            .into_iter()
            .take(rows)
            .map(|i| {
                let c = listed[i];
                let mut row = Suggestion::new(format!("cmd:{}", c.id), SuggestionKind::Command(c.id.clone()), c.name.clone(), None, 0.0);
                row.subtitle = "Command".into();
                row.symbol = Some(c.symbol.clone().unwrap_or_else(|| "command".into()));
                row.trailing = c.shortcut.clone();
                row
            })
            .collect();
        result
    }

    /// The bar scoped to the space's open tabs ("%" Tab): its favorites, pinned and Today tabs but
    /// the one in front, and nothing from history, the Archive or the network.
    pub fn suggestions_in_tabs(&self, raw: &str) -> SuggestionResult {
        let query = raw.trim();
        let q = query.to_lowercase();
        let mut result = SuggestionResult { query: query.to_string(), ..Default::default() };
        let Some(space) = self.doc.space(self.focused_space) else { return result };
        let tabs: Vec<&SidebarItem> = [space.favorites_container_id, space.pinned_container_id, space.today_container_id]
            .into_iter()
            .flat_map(|c| self.doc.tabs_under(c))
            .filter(|t| Some(t.id) != self.current_tab)
            .scan(HashSet::new(), |seen, t| Some(seen.insert(t.id).then_some(t)))
            .flatten()
            .collect();
        let candidates: Vec<crate::site_search::TabCandidate<Id>> = tabs
            .iter()
            .map(|t| {
                let url = t.tab().map_or("", |d| d.url.as_str());
                let score = if q.is_empty() { 0.0 } else { score::score(&q, &searchable(&t.display_title(), url)) };
                crate::site_search::TabCandidate { id: t.id, score, last_active: t.tab().and_then(|d| d.time_last_active_at).map(|t| t.as_datetime().timestamp()) }
            })
            .collect();
        result.items = crate::site_search::rank_tabs(&candidates, !q.is_empty())
            .into_iter()
            .take(VISIBLE_ROWS)
            .filter_map(|id| tabs.iter().find(|t| t.id == id))
            .map(|t| {
                let mut row = self.tab_row(t, 0.0);
                row.subtitle = human_url(t.tab().map_or("", |d| d.url.as_str()));
                row
            })
            .collect();
        result
    }

    /// A site the person typed before completes first.
    fn typed_completion(
        &self,
        q: &str,
        items: &mut Vec<Suggestion>,
        pages: &[(typed_completion::Page, &HistoryEntry)],
    ) -> Option<(String, String)> {
        if typed::looks_like_url(q, true) && q.contains('/') {
            return None;
        }
        let only_pages: Vec<typed_completion::Page> = pages.iter().map(|(p, _)| p.clone()).collect();
        let (url, text) = typed_completion::lead(q, &only_pages)?;
        let page = comparable_url(&url);
        // A row is on the page by its own address: the dedupe keys are spent by then.
        let on = |s: &Suggestion| s.url.as_deref().map(comparable_url).as_deref() == Some(page.as_str());
        if let Some(tab) = items.iter().find(|s| s.tab_id().is_some() && on(s)) {
            return Some((text, tab.id.clone()));
        }
        if let Some(row) = items.iter().find(|s| s.kind == SuggestionKind::History && on(s)) {
            return Some((text, row.id.clone()));
        }
        let entry = pages.iter().find(|(p, _)| p.url == url)?.1;
        // The history row stands for the page: an archived or popular-site row for it goes.
        items.retain(|s| !(matches!(s.kind, SuggestionKind::Archived(_) | SuggestionKind::TopDomain) && on(s)));
        let title = if entry.title.is_empty() { human_url(&entry.url) } else { entry.title.clone() };
        let mut row = Suggestion::new(format!("hist:{}", entry.url), SuggestionKind::History, title, Some(entry.url.clone()), 100.0);
        row.subtitle = human_url(&entry.url);
        row.symbol = Some("clock".into());
        let id = row.id.clone();
        items.push(row);
        Some((text, id))
    }
}

/// The host a strong row completes the typed text to. One letter completes only to a site the
/// person has been to, and only from a row strong enough to complete from two letters too.
fn inline_completion(q: &str, candidates: &[Suggestion]) -> Option<(String, String)> {
    if q.is_empty() || q.contains(' ') || (typed::looks_like_url(q, true) && q.contains('/')) {
        return None;
    }
    let first_character = q.chars().count() == 1;
    let completion = |c: &Suggestion| -> Option<String> {
        let ok = if first_character { c.score >= 90.0 && !c.is_preset_site() } else { c.score >= 90.0 || c.kind == SuggestionKind::TopDomain };
        if !ok {
            return None;
        }
        let host = crate::url::host(c.url.as_deref()?)?.to_lowercase();
        let bare = host.strip_prefix("www.").unwrap_or(&host).to_string();
        if bare.starts_with(q) && bare != q {
            return Some(bare);
        }
        if !first_character && host.starts_with(q) && host != q {
            return Some(host);
        }
        None
    };
    let (text, id) = candidates.iter().find_map(|c| completion(c).map(|t| (t, c.id.clone())))?;
    // An open tab on that host leads, completing to its whole address.
    if let Some(tab) = candidates.iter().find(|c| c.tab_id().is_some() && completion(c).as_deref() == Some(text.as_str()))
        && let Some(url) = &tab.url {
            let address = completion_address(url);
            let text = if address.to_lowercase().starts_with(q) && address.chars().count() > q.chars().count() { address } else { text };
            return Some((text, tab.id.clone()));
        }
    Some((text, id))
}

/// "5 min. ago", "2 hr. ago", "3 days ago": the short relative date the bar shows.
pub fn relative(date: Timestamp, now: Timestamp) -> String {
    let s = (now.seconds_since(date) as f64).max(0.0);
    let (n, unit) = if s < 60.0 {
        return "now".into();
    } else if s < 3600.0 {
        ((s / 60.0) as i64, "min.")
    } else if s < 86400.0 {
        ((s / 3600.0) as i64, "hr.")
    } else if s < 7.0 * 86400.0 {
        ((s / 86400.0) as i64, if s < 2.0 * 86400.0 { "day" } else { "days" })
    } else {
        ((s / (7.0 * 86400.0)) as i64, "wk.")
    };
    format!("{n} {unit} ago")
}

#[cfg(test)]
mod tests {

    #[test]
    fn clearing_a_profiles_history_since_a_time_keeps_older_pages_and_other_profiles() {
        let mut h = History::default();
        let t = |m: i64| Timestamp::from(chrono::DateTime::from_timestamp(1_800_000_000 + m * 60, 0).unwrap());
        let work = Id::new();
        h.record_visit("https://old.example/", "Old", None, t(0));
        h.record_visit("https://new.example/", "New", None, t(100));
        h.record_visit("https://both.example/", "Both", None, t(100));
        h.record_visit("https://both.example/", "Both", Some(work), t(101));
        h.record_visit("https://work.example/", "Work", Some(work), t(102));
        assert_eq!(h.clear_since(None, t(50)), 1);
        assert!(h.by_url.contains_key("https://old.example/") && !h.by_url.contains_key("https://new.example/"));
        assert!(h.by_url["https://both.example/"].suggested_on(Some(work)) && !h.by_url["https://both.example/"].suggested_on(None));
        assert!(h.by_url.contains_key("https://work.example/"));
    }

    use super::score::{Key, fuzzy, score};
    use super::*;

    fn key(title: &str, url: &str) -> Key {
        searchable(title, url)
    }

    #[test]
    fn scores_as_cra() {
        let k = key("GitHub - rust-lang/rust", "https://github.com/rust-lang/rust");
        assert_eq!(score("github", &k), 100.0);
        assert_eq!(score("rust", &k), 85.0, "a word starts so");
        assert_eq!(score("ust-l", &k), 65.0, "inside the title");
        assert_eq!(score("ub - ", &k), 75.0, "a space makes words of it");
        assert_eq!(score("gh", &k), 0.0);
        assert_eq!(score("rust lang", &k), 75.0, "every word somewhere");
        assert_eq!(score("rust zebra", &k), 15.0);
        let k = key("Inbox", "https://mail.google.com/mail/u/0");
        assert_eq!(score("mail", &k), 95.0, "the host starts so");
        assert_eq!(score("google", &k), 70.0, "in the host");
        assert_eq!(score("u/0", &k), 55.0, "in the address");
        assert_eq!(fuzzy("gthb", "github"), Some(0.5));
        assert_eq!(fuzzy("gh", "github"), None);
        let k = key("Blåbærsyltetøy oppskrift", "https://example.no/");
        assert_eq!(score("blåbær", &k), 100.0);
        assert_eq!(score("oppsk", &k), 85.0);
    }

    #[test]
    fn recency_and_switches() {
        assert_eq!(recency_boost(Some(10.0)), 30.0);
        assert_eq!(recency_boost(Some(7200.0)), 14.0);
        assert_eq!(recency_boost(Some(8.0 * 86400.0)), 0.0);
        let now: Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();
        let old: Timestamp = "2026-11-01T10:00:00Z".parse().unwrap();
        assert_eq!(recent_switches(Some(&vec![now, now, old]), now), 2);
    }

    #[test]
    fn spaces_named_by_their_words() {
        assert!(names_space("fin", "Finance"));
        assert!(names_space("lo s", "LONG SPACE NAME"));
        assert!(!names_space("space long", "LONG SPACE NAME"));
        let titles = [None, Some("Work stuff"), Some("Work")];
        assert_eq!(leading_space("work", false, titles.iter().copied()), Some(2), "the exact name wins");
        assert_eq!(leading_space("w", false, titles.iter().copied()), None, "two letters at least");
        assert_eq!(first_row("work", Some((2, "Work")), Some(0), false), FirstRow::Space(2));
        assert_eq!(first_row("sett", None, None, true), FirstRow::Command);
        assert_eq!(first_row("git", None, Some(3), false), FirstRow::Completion(3));
    }

    #[test]
    fn addresses_compare_and_complete() {
        assert_eq!(comparable_url("https://WWW.Example.com/a/"), "https://example.com/a");
        assert_eq!(comparable_url("https://example.com/?q=1"), "https://example.com?q=1");
        assert_eq!(completion_address("https://www.semrush.com/projects/"), "semrush.com/projects");
        assert_eq!(dedupe_keys("x", Some("https://github.com/a"), "Repo"), vec!["https://github.com/a", "github.com|repo"]);
        assert_eq!(dedupe_keys("x", None, "T"), vec!["x"]);
        assert_eq!(human_url("https://www.example.com/"), "example.com");
        assert_eq!(typed_completion::key("https://x.com"), "https://x.com/");
        assert_eq!(typed_completion::key("https://x.com/a"), "https://x.com/a");
    }

    #[test]
    fn dedupe_keeps_open_tabs_and_best_scores() {
        let row = |k: &str, score: f64, tab: bool| DedupeRow { keys: vec![k.into()], score, is_open_tab: tab };
        let kept = kept_rows(&[row("a", 50.0, false), row("b", 60.0, false), row("a", 40.0, true)]);
        assert_eq!(kept, vec![(1, 60.0), (2, 50.0)], "the tab stands for its page with the page's best score");
    }

    #[test]
    fn typed_sites_complete_to_their_shortest_address() {
        let pages = [
            typed_completion::Page::new("https://github.com/", 3).unwrap(),
            typed_completion::Page::new("https://github.com/rust-lang", 5).unwrap(),
            typed_completion::Page::new("https://gitlab.com/", 1).unwrap(),
        ];
        assert_eq!(typed_completion::lead("gi", &pages), Some(("https://github.com/".into(), "github.com".into())));
        assert_eq!(typed_completion::lead("gitl", &pages), Some(("https://gitlab.com/".into(), "gitlab.com".into())));
        assert_eq!(typed_completion::lead("github.com", &pages), None);
    }

    #[test]
    fn history_records_visits_and_typing() {
        let now: Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();
        let mut h = History::default();
        h.record_visit("https://a.example/", "A", None, now);
        h.record_visit("https://a.example/", "", None, now);
        h.record_visit("about:blank", "x", None, now);
        let e = &h.by_url["https://a.example/"];
        assert_eq!((e.visit_count, e.title.as_str(), e.profiles.clone()), (2, "A", Some(vec!["default".into()])));
        h.record_typed("https://b.example", None, now);
        assert_eq!(h.by_url["https://b.example/"].typed_count, Some(1));
        let mut r = RankingData::default();
        for _ in 0..12 {
            r.record_switch(Id::NIL, now);
        }
        assert_eq!(r.recently_switched_to_tabs[&Id::NIL].len(), 10);
        r.record_query("  GitHub ", "https://github.com/");
        assert_eq!(r.queries_to_selected["github"], "https://github.com/");
    }

    static NO_ARCHIVE: crate::archive::Archive = crate::archive::Archive::new();

    fn context<'a>(
        doc: &'a SidebarDocument,
        history: &'a History,
        ranking: &'a RankingData,
        settings: &'a AppSettings,
        commands: &'a [CommandSpec],
        now: Timestamp,
    ) -> Context<'a> {
        Context {
            doc,
            archive: &NO_ARCHIVE,
            history,
            ranking,
            settings,
            commands,
            current_tab: None,
            focused_space: doc.spaces[0].id,
            engine: SearchEngine::Google,
            home: "/Users/me",
            now,
            remote: &[],
            keywords: &[],
            folder_space: None,
        }
    }

    #[test]
    fn folders_show_in_the_sidebar_and_take_the_tab_shown() {
        let now: Timestamp = "2026-12-14T10:00:00Z".parse().unwrap();
        let mut doc = SidebarDocument::fresh();
        let s = doc.spaces[0].clone();
        let trip = doc.create_folder("Trip to Bergen", s.pinned_container_id, None).unwrap();
        let receipts = doc.create_folder("Receipts", trip, None).unwrap();
        let tab = doc.add_tab(s.today_container_id, "https://example.com/", true).unwrap();
        let (history, ranking, settings) = (History::default(), RankingData::default(), AppSettings::default());
        let mut ctx = context(&doc, &history, &ranking, &settings, &[], now);
        // ⌘L: no Show in Sidebar rows.
        assert!(!ctx.suggestions("trip").items.iter().any(|r| matches!(r.kind, SuggestionKind::RevealFolder(_))));
        ctx.folder_space = Some(s.id);
        // Named exactly: first, and no inline completion.
        let named = ctx.suggestions("receipts");
        assert_eq!(named.items[0].kind, SuggestionKind::RevealFolder(receipts));
        assert_eq!(named.items[0].trailing.as_deref(), Some("Show in Sidebar"));
        assert!(named.inline_completion.is_none());
        // A word's start: one row, third.
        let begins = ctx.suggestions("berg");
        let at = begins.items.iter().position(|r| r.kind == SuggestionKind::RevealFolder(trip));
        assert!(at.is_some_and(|i| i <= 2));
        // Pin to <space> / <path>, with a tab shown, by the folder's own name.
        ctx.current_tab = Some(tab);
        let pin = ctx.suggestions("rece");
        let row = pin.items.iter().find(|r| r.kind == SuggestionKind::MoveToFolder(receipts)).unwrap();
        assert_eq!(row.title, format!("Pin to {} / Trip to Bergen / Receipts", s.title));
        assert!(!pin.items.iter().any(|r| r.kind == SuggestionKind::MoveToFolder(trip)));
    }

    #[test]
    fn text_typed_either_way_in_unicode_matches() {
        let now: Timestamp = "2026-12-14T10:00:00Z".parse().unwrap();
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let tab = doc.add_tab(today, "https://cafe.example/", true).unwrap();
        // The title in NFC, "é" as one code point.
        doc.item_mut(tab).unwrap().note_page_title("Caf\u{e9} Menu", false, false);
        let (history, ranking, settings) = (History::default(), RankingData::default(), AppSettings::default());
        let ctx = context(&doc, &history, &ranking, &settings, &[], now);
        // Typed as "e" and a combining accent.
        let found = ctx.suggestions("cafe\u{301} m");
        assert!(found.items.iter().any(|r| r.kind == SuggestionKind::SwitchToTab(tab)));
        assert_eq!(score::nfc("e\u{301}"), "\u{e9}");
    }

    #[test]
    fn the_bar_lists_tabs_history_domains_and_commands() {
        let now: Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let tab = doc.add_tab(today, "https://github.com/rust-lang/rust", true).unwrap();
        doc.item_mut(tab).unwrap().note_page_title("GitHub - rust-lang/rust", false, false);
        let work = doc.create_space("Work", "", None, now);
        let mut history = History::default();
        history.record_visit("https://github.com/rust-lang/rust", "GitHub - rust-lang/rust", None, now);
        history.record_visit("https://gitlab.com/", "GitLab", None, now);
        let ranking = RankingData::default();
        let settings = AppSettings::default();
        let commands = [CommandSpec { id: "newSpace".into(), name: "New Space…".into(), triggers: vec!["space".into()], shortcut: None, symbol: None }];
        let ctx = context(&doc, &history, &ranking, &settings, &commands, now);

        let r = ctx.suggestions("git");
        assert_eq!(r.items[0].tab_id(), Some(tab), "the open tab completes and leads");
        assert_eq!(r.inline_completion.as_deref(), Some("github.com/rust-lang/rust"));
        assert_eq!(r.items[1].id, "typed");
        assert!(!r.items.iter().any(|s| s.id == "hist:https://github.com/rust-lang/rust"), "the tab stands for its page");
        assert!(r.items.iter().any(|s| s.id == "hist:https://gitlab.com/"));

        let r = ctx.suggestions("work");
        assert_eq!(r.items[0].kind, SuggestionKind::SwitchSpace(work));
        assert_eq!(r.items[0].title, "Focus on Work");

        let r = ctx.suggestions("new sp");
        assert_eq!(r.items[0].kind, SuggestionKind::Command("newSpace".into()));

        let r = ctx.suggestions("rust tutorials");
        assert_eq!((r.items[0].id.as_str(), r.items[0].kind.clone()), ("typed", SuggestionKind::Search));
        assert!(r.items[0].url.as_deref().unwrap().starts_with("https://www.google.com/search?q=rust"));
        let r = ctx.suggestions("example.no");
        assert_eq!(r.items[0].kind, SuggestionKind::Navigate);

        let r = ctx.suggestions("y");
        assert_eq!(r.inline_completion, None, "one letter never completes to a site not visited");
        let r = ctx.suggestions("yo");
        assert_eq!(r.inline_completion.as_deref(), Some("youtube.com"));

        let empty = ctx.suggestions("");
        assert_eq!(empty.items.iter().map(|s| s.tab_id()).collect::<Vec<_>>(), vec![Some(tab)]);
    }

    #[test]
    fn a_typed_page_completes_to_its_open_tab_or_stands_for_it() {
        let now: Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();
        let mut history = History::default();
        history.record_visit("https://github.com/", "GitHub", None, now);
        history.record_typed("https://github.com/", None, now);
        let ranking = RankingData::default();
        let settings = AppSettings::default();

        // Open in a tab: the completion picks the tab, and no history row is added for it.
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let tab = doc.add_tab(today, "https://github.com/", true).unwrap();
        let ctx = context(&doc, &history, &ranking, &settings, &[], now);
        let r = ctx.suggestions("gith");
        let picked = r.items.iter().find(|s| Some(&s.id) == r.completion_row_id.as_ref()).unwrap();
        assert_eq!(picked.tab_id(), Some(tab));
        assert!(!r.items.iter().any(|s| s.id == "hist:https://github.com/"));

        // Not open: one history row stands for it, and the popular-site row for it goes.
        let doc = SidebarDocument::fresh();
        let ctx = context(&doc, &history, &ranking, &settings, &[], now);
        let r = ctx.suggestions("gith");
        assert_eq!(r.completion_row_id.as_deref(), Some("hist:https://github.com/"));
        let on_page = r.items.iter().filter(|s| s.url.as_deref().map(comparable_url).as_deref() == Some(comparable_url("https://github.com/").as_str())).count();
        assert_eq!(on_page, 1, "{:?}", r.items.iter().map(|s| (&s.id, &s.kind)).collect::<Vec<_>>());
    }

    #[test]
    fn a_learned_pick_ranks_first() {
        let now: Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();
        let doc = SidebarDocument::fresh();
        let mut history = History::default();
        // Pages whose hosts don't complete "serde": the order is the bar's own.
        history.record_visit("https://a.example/serde", "Serde guide", None, now);
        history.record_visit("https://b.example/serde", "Serde docs", None, now);
        let mut ranking = RankingData::default();
        let settings = AppSettings::default();
        let ctx = context(&doc, &history, &ranking, &settings, &[], now);
        let first = |r: &SuggestionResult| r.items.iter().find(|s| s.id != "typed").unwrap().url.clone();
        assert_eq!(first(&ctx.suggestions("serde")).as_deref(), Some("https://a.example/serde"));
        ranking.record_query("serde", "https://b.example/serde");
        let ctx = context(&doc, &history, &ranking, &settings, &[], now);
        assert_eq!(first(&ctx.suggestions("serde")).as_deref(), Some("https://b.example/serde"));
    }

    #[test]
    fn the_engines_suggestions_and_the_scopes() {
        use crate::site_search::{RemoteItem, Scope, SiteSearch};
        let now: Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let cats = doc.add_tab(today, "https://cats.example/", true).unwrap();
        doc.item_mut(cats).unwrap().note_page_title("Cats", false, false);
        let dogs = doc.add_tab(today, "https://dogs.example/", true).unwrap();
        doc.item_mut(dogs).unwrap().note_page_title("Dogs", false, false);
        let history = History::default();
        let ranking = RankingData::default();
        let mut settings = AppSettings::default();
        let remote = vec![
            RemoteItem { text: "cats".into(), url: None },
            RemoteItem { text: "cat food".into(), url: None },
            RemoteItem { text: "cats.example".into(), url: Some("https://cats.example/".into()) },
            RemoteItem { text: "cat videos".into(), url: None },
        ];
        let mut ctx = context(&doc, &history, &ranking, &settings, &[], now);
        ctx.remote = &remote;
        let r = ctx.suggestions("cats");
        let ids: Vec<&str> = r.items.iter().map(|s| s.id.as_str()).collect();
        // The typed text and the open tab's page aren't offered twice.
        assert!(ids.contains(&"sugg:cat food") && ids.contains(&"sugg:cat videos"), "{ids:?}");
        assert!(!ids.contains(&"sugg:cats") && !ids.iter().any(|i| i.starts_with("sugg:https")), "{ids:?}");
        let food = r.items.iter().find(|s| s.id == "sugg:cat food").unwrap();
        assert_eq!(food.url.as_deref(), Some("https://www.google.com/search?q=cat%20food"));
        settings.search_suggestions = false;
        let mut ctx = context(&doc, &history, &ranking, &settings, &[], now);
        ctx.remote = &remote;
        assert!(!ctx.suggestions("cats").items.iter().any(|s| s.id.starts_with("sugg:")));

        // The scope the text offers.
        assert_eq!(ctx.suggestions("youtu").scope.map(|s| s.name().to_string()).as_deref(), Some("YouTube"));
        assert_eq!(ctx.suggestions("%").scope, Some(Scope::Tabs));
        assert_eq!(ctx.suggestions("cats food").scope, None);

        // In a site: one row, searched there.
        let yt = &SiteSearch::matching("youtube", None, &[]).unwrap();
        let r = ctx.suggestions_in_site(" lofi ", yt);
        assert_eq!(r.items.len(), 1);
        assert_eq!(r.items[0].url.as_deref(), Some("https://www.youtube.com/results?search_query=lofi"));
        assert!(ctx.suggestions_in_site("  ", yt).items.is_empty());

        // A keyword of the person's own, typed out in full.
        let yt_keyword = crate::site_search::Keyword {
            name: "YouTube".into(),
            keyword: "yt".into(),
            url: "https://www.youtube.com/results?search_query={searchTerms}".into(),
            suggest_url: String::new(),
            safe_for_autoreplace: false,
            is_active: 1,
            prepopulate_id: 0,
            starter_pack_id: 0,
        };
        let keywords = [yt_keyword];
        let mut ctx = context(&doc, &history, &ranking, &settings, &[], now);
        ctx.keywords = &keywords;
        assert_eq!(ctx.suggestions("yt").scope.map(|s| s.name().to_string()).as_deref(), Some("YouTube"));

        // In the actions: every command but the ones that only open the bar, the most used first.
        let spec = |id: &str, name: &str| CommandSpec { id: id.into(), name: name.into(), triggers: Vec::new(), shortcut: Some("⌘X".into()), symbol: None };
        let commands = [spec("newTab", "New Tab"), spec("split", "Add Split View"), spec("pin", "Pin Tab"), spec("copy", "Copy URL")];
        let mut used = RankingData::default();
        used.record_command("copy");
        let ctx = context(&doc, &history, &used, &settings, &commands, now);
        let ids = |r: SuggestionResult| r.items.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(ctx.suggestions_in_actions("")), ["cmd:copy", "cmd:split", "cmd:pin"]);
        assert_eq!(ids(ctx.suggestions_in_actions("spl")), ["cmd:split"]);
        assert_eq!(ctx.suggestions_in_actions("pin").items[0].trailing.as_deref(), Some("⌘X"));

        // In the tabs: the space's tabs only, the one shown left out.
        let mut ctx = context(&doc, &history, &ranking, &settings, &[], now);
        ctx.current_tab = Some(dogs);
        assert_eq!(ctx.suggestions_in_tabs("").items.iter().map(|s| s.tab_id()).collect::<Vec<_>>(), vec![Some(cats)]);
        assert!(ctx.suggestions_in_tabs("zebra").items.is_empty());
        ctx.current_tab = None;
        assert_eq!(ctx.suggestions_in_tabs("dog").items.first().and_then(|s| s.tab_id()), Some(dogs));
    }

    #[test]
    fn the_shown_rows_follow_the_selection() {
        assert_eq!(first_shown_row(0, 3, 5, 0), 0);
        assert_eq!(first_shown_row(6, 10, 5, 0), 2);
        assert_eq!(first_shown_row(3, 10, 5, 2), 2);
        assert_eq!(first_shown_row(1, 10, 5, 2), 1);
    }

    #[test]
    fn relative_dates() {
        let now: Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();
        let at = |s: &str| -> Timestamp { s.parse().unwrap() };
        assert_eq!(relative(at("2026-12-12T09:59:30Z"), now), "now");
        assert_eq!(relative(at("2026-12-12T09:55:00Z"), now), "5 min. ago");
        assert_eq!(relative(at("2026-12-11T09:00:00Z"), now), "1 day ago");
        assert_eq!(relative(at("2026-11-01T10:00:00Z"), now), "5 wk. ago");
    }
}
