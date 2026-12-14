//! History from a Chromium browser (Arc), for the command bar and the Library's History.
//!
//! Cra copies Chromium's whole History database into its own Chromium profile and merges the
//! 1000 most typed addresses into history.json, so the bar completes them
//! (ImportedTypedHistory). ebrowser has no Chromium: history.json is its only history, kept to
//! `HISTORY_KEPT` pages. So the typed addresses merge as in Cra, and the most recently visited
//! pages come with them, as many as history.json keeps.

use std::collections::HashMap;
use std::path::Path;

use crate::Timestamp;
use crate::archive::HistoryEntry;
use crate::command_bar::{HISTORY_KEPT, History, typed_completion};
use crate::passwords::{ReadError, chromium_profiles_with, snapshot};

/// Cra's ImportedTypedHistory.limit: the most typed addresses taken.
pub const TYPED_LIMIT: usize = 1000;

/// A page from a History database's `urls` table.
#[derive(Clone, Debug, PartialEq)]
pub struct ChromiumPage {
    pub url: String,
    pub title: String,
    pub typed_count: u32,
    pub visit_count: u32,
    pub last_visit: Timestamp,
}

/// What an import did to history.json.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HistoryImport {
    pub added: usize,
    pub updated: usize,
}

/// Chromium time (microseconds since 1601) as a timestamp; None for none (0) or nonsense.
fn chromium_timestamp(micros: i64) -> Option<Timestamp> {
    const EPOCH_DELTA: i64 = 11_644_473_600;
    let unix = (micros / 1_000_000).checked_sub(EPOCH_DELTA).filter(|s| *s > 0)?;
    chrono::DateTime::from_timestamp(unix, (micros % 1_000_000 * 1000) as u32).map(Timestamp::from)
}

/// Web pages only, and never an address with a user name or password in it.
pub(crate) fn importable(url: &str) -> bool {
    ::url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.username().is_empty() && u.password().is_none())
}

/// Every profile's most typed and most recent pages, one row per address: where profiles share
/// one, counts add up and the latest visit wins (as Cra merges typed rows).
pub fn read_chromium_history(user_data: &Path) -> Result<Vec<ChromiumPage>, ReadError> {
    Ok(merge_pages(read_chromium_history_by_profile(user_data)?.into_iter().flat_map(|(_, p)| p)))
}

/// Pages from several profiles, one row per address: counts add up and the latest visit wins.
pub fn merge_pages(pages: impl IntoIterator<Item = ChromiumPage>) -> Vec<ChromiumPage> {
    let mut by_url: HashMap<String, ChromiumPage> = HashMap::new();
    for r in pages {
        match by_url.get_mut(&r.url) {
            Some(have) => {
                have.typed_count = have.typed_count.saturating_add(r.typed_count);
                have.visit_count = have.visit_count.saturating_add(r.visit_count);
                if r.last_visit > have.last_visit {
                    have.last_visit = r.last_visit;
                }
                if have.title.is_empty() {
                    have.title = r.title;
                }
            }
            None => {
                by_url.insert(r.url.clone(), r);
            }
        }
    }
    let mut out: Vec<ChromiumPage> = by_url.into_values().collect();
    out.sort_by(|a, b| b.last_visit.cmp(&a.last_visit).then_with(|| a.url.cmp(&b.url)));
    out
}

/// Each profile's pages, by its folder's name ("Default", "Profile 1").
pub fn read_chromium_history_by_profile(user_data: &Path) -> Result<Vec<(String, Vec<ChromiumPage>)>, ReadError> {
    let profiles = chromium_profiles_with(user_data, |p| p.join("History").is_file());
    if profiles.is_empty() {
        return Err(ReadError::NotFound);
    }
    let mut out = Vec::new();
    let mut failed = None;
    let mut read_any = false;
    for profile in profiles {
        match read_history_db(&profile.join("History")) {
            Ok(rows) => {
                read_any = true;
                out.push((crate::passwords::folder_name(&profile), rows));
            }
            Err(e) => failed = Some(e),
        }
    }
    match failed {
        Some(e) if !read_any => Err(e),
        _ => Ok(out),
    }
}

/// How many pages the profiles' histories list (not hidden): nothing is read but the count.
pub fn count_chromium_history(user_data: &Path) -> usize {
    chromium_profiles_with(user_data, |p| p.join("History").is_file())
        .iter()
        .filter_map(|p| {
            let snap = snapshot(&p.join("History")).ok()?;
            snap.conn.query_row("SELECT COUNT(*) FROM urls WHERE hidden = 0", [], |r| r.get::<_, i64>(0)).ok()
        })
        .map(|n| n.max(0) as usize)
        .sum()
}

fn read_history_db(db: &Path) -> Result<Vec<ChromiumPage>, ReadError> {
    let snap = snapshot(db)?;
    let conn = &snap.conn;
    // Cra's typed rows, then the most recent: one query, each address once.
    let sql = format!(
        "SELECT url, title, typed_count, visit_count, last_visit_time FROM urls WHERE id IN (
           SELECT id FROM (SELECT id FROM urls WHERE hidden = 0 AND typed_count > 0 ORDER BY typed_count DESC LIMIT {TYPED_LIMIT})
           UNION
           SELECT id FROM (SELECT id FROM urls WHERE hidden = 0 AND last_visit_time > 0 ORDER BY last_visit_time DESC LIMIT {HISTORY_KEPT}))"
    );
    let mut stmt = conn.prepare(&sql).map_err(|e| ReadError::Unreadable(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                r.get::<_, Option<i64>>(4)?.unwrap_or(0),
            ))
        })
        .map_err(|e| ReadError::Unreadable(e.to_string()))?;
    let mut out = Vec::new();
    for (url, title, typed, visits, last) in rows.flatten() {
        let Some(last_visit) = chromium_timestamp(last) else { continue };
        if !importable(&url) {
            continue;
        }
        let count = |n: i64| u32::try_from(n.max(0)).unwrap_or(u32::MAX);
        out.push(ChromiumPage { url, title, typed_count: count(typed), visit_count: count(visits), last_visit });
    }
    Ok(out)
}

impl History {
    /// Merges pages read from another browser, as Cra's ImportedTypedHistory.merging does: a typed
    /// address is kept under its root page and completes; counts and the last visit only grow; a
    /// title is filled only where there was none. They count for `profile`, the one the spaces of
    /// the source profile came in on. History then keeps its `HISTORY_KEPT` most recent pages.
    pub fn import_pages(&mut self, pages: &[ChromiumPage], profile: Option<crate::Id>) -> HistoryImport {
        let mut out = HistoryImport::default();
        for p in pages {
            if !importable(&p.url) {
                continue;
            }
            let key = if p.typed_count > 0 { typed_completion::key(&p.url) } else { p.url.clone() };
            let before = self.by_url.get(&key).cloned();
            let e = self.by_url.entry(key.clone()).or_insert_with(|| HistoryEntry {
                url: key.clone(),
                title: p.title.clone(),
                last_visit: p.last_visit,
                visit_count: 0,
                profiles: None,
                typed_count: None,
            });
            e.visited_in(profile);
            if p.typed_count > 0 {
                e.typed_count = Some(e.typed_count.unwrap_or(0).max(i64::from(p.typed_count)));
            }
            e.visit_count = e.visit_count.max(i64::from(p.visit_count));
            if p.last_visit > e.last_visit {
                e.last_visit = p.last_visit;
            }
            if e.title.is_empty() {
                e.title = p.title.clone();
            }
            match before {
                None => out.added += 1,
                Some(b) if b != *e => out.updated += 1,
                Some(_) => {}
            }
        }
        self.trim();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000_000;

    fn make_db(path: &Path, rows: &[(&str, &str, i64, i64, i64, i64)]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c = rusqlite::Connection::open(path).unwrap();
        c.execute_batch(
            "CREATE TABLE urls(id INTEGER PRIMARY KEY AUTOINCREMENT, url LONGVARCHAR, title LONGVARCHAR,
               visit_count INTEGER DEFAULT 0 NOT NULL, typed_count INTEGER DEFAULT 0 NOT NULL,
               last_visit_time INTEGER NOT NULL, hidden INTEGER DEFAULT 0 NOT NULL);",
        )
        .unwrap();
        for (url, title, visits, typed, last, hidden) in rows {
            c.execute(
                "INSERT INTO urls(url, title, visit_count, typed_count, last_visit_time, hidden) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![url, title, visits, typed, last, hidden],
            )
            .unwrap();
        }
    }

    fn now_chromium() -> i64 {
        crate::cookies::chromium_now()
    }

    fn folder() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ebrowser-history-test-{}", crate::Id::new()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_typed_and_recent_pages_and_merges_profiles() {
        let now = now_chromium();
        let dir = folder();
        make_db(
            &dir.join("Default/History"),
            &[
                ("https://example.com", "Example", 40, 12, now - DAY, 0),
                ("https://example.com/docs", "Docs", 3, 0, now - 2 * DAY, 0),
                ("https://hidden.example/redirect", "", 1, 0, now - DAY, 1),
                ("chrome://settings/", "Settings", 9, 0, now - DAY, 0),
                ("https://user:pw@secret.example/", "Creds", 1, 0, now - DAY, 0),
                ("https://never.example/", "Never visited", 0, 0, 0, 0),
            ],
        );
        make_db(&dir.join("Profile 1/History"), &[("https://example.com", "", 10, 3, now - 3600 * 1_000_000, 0)]);
        let got = read_chromium_history(&dir).unwrap();
        let urls: Vec<&str> = got.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, ["https://example.com", "https://example.com/docs"]);
        // Two profiles' rows for one address: counts add, the latest visit wins, a title stays.
        assert_eq!((got[0].typed_count, got[0].visit_count, got[0].title.as_str()), (15, 50, "Example"));
        assert_eq!(count_chromium_history(&dir), 6, "every page not hidden, in each profile");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn merging_keeps_more_and_fills_titles_only() {
        let t = |days: i64| chromium_timestamp(now_chromium() - days * DAY).unwrap();
        let mut h = History::default();
        h.record_visit("https://example.com/docs", "", None, t(1));
        h.record_visit("https://example.com/docs", "", None, t(1));
        let pages = vec![
            ChromiumPage { url: "https://example.com".into(), title: "Example".into(), typed_count: 12, visit_count: 40, last_visit: t(2) },
            ChromiumPage { url: "https://example.com/docs".into(), title: "Docs".into(), typed_count: 0, visit_count: 1, last_visit: t(5) },
        ];
        let r = h.import_pages(&pages, None);
        assert_eq!(r, HistoryImport { added: 1, updated: 1 });
        // Typed: under its root page, and it completes.
        let root = &h.by_url["https://example.com/"];
        assert_eq!((root.typed_count, root.visit_count, root.title.as_str()), (Some(12), 40, "Example"));
        // Visited here more often and more recently: kept; only the empty title is filled.
        let docs = &h.by_url["https://example.com/docs"];
        assert_eq!((docs.visit_count, docs.last_visit, docs.title.as_str()), (2, t(1), "Docs"));
        // A second import changes nothing.
        assert_eq!(h.import_pages(&pages, None), HistoryImport::default());
    }

    #[test]
    fn the_fixture_arcs_history() {
        // fixtures/make-arc-history.py: Arc's layout and Chromium's urls table.
        let user_data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cra/arc/User Data");
        let got = read_chromium_history(&user_data).unwrap();
        let urls: Vec<&str> = got.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, ["https://arc-typed.example.com/", "https://arc-typed.example.com/reports/q4", "https://news.example.org/story"]);
        let mut h = History::default();
        assert_eq!(h.import_pages(&got, None), HistoryImport { added: 3, updated: 0 });
        assert_eq!(h.by_url["https://arc-typed.example.com/"].typed_count, Some(12));
    }

    #[test]
    fn no_history_is_not_found() {
        let dir = folder();
        assert_eq!(read_chromium_history(&dir), Err(ReadError::NotFound));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
