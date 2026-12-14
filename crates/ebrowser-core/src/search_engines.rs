//! The person's search engines with a keyword ("yt" for YouTube), which Tab, or Space where
//! asked, scopes the command bar to (Cra's `SearchEngines`, reading Chromium's `keywords` table).
//!
//! Cra reads them live from its Chromium profile's Web Data. ebrowser has no Chromium: they are
//! kept in search_engines.json, Chromium's built-in engines until Settings ▸ Import from Arc
//! brings Arc's, with Arc's choice of what starts a keyword.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::passwords::{ReadError, chromium_profiles_with, snapshot};
use crate::site_search::Keyword;

/// search_engines.json.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchEngines {
    #[serde(default = "Keyword::defaults")]
    pub keywords: Vec<Keyword>,
    /// Chromium's "Activate keyword shortcuts with: Space or Tab"; Arc ships Tab alone (Cra #854).
    #[serde(default)]
    pub space_triggers: bool,
}

impl Default for SearchEngines {
    fn default() -> Self {
        SearchEngines { keywords: Keyword::defaults(), space_triggers: false }
    }
}

/// Why an engine typed in Settings can't be added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddError {
    NoName,
    /// Empty, or with a space in it.
    BadKeyword,
    /// Another engine has it.
    TakenKeyword,
    /// Not a web address with %s where the query goes.
    BadUrl,
}

impl AddError {
    pub fn message(self) -> &'static str {
        match self {
            AddError::NoName => "Give the search engine a name.",
            AddError::BadKeyword => "A keyword is one word, without spaces.",
            AddError::TakenKeyword => "Another search engine has that keyword.",
            AddError::BadUrl => "The URL must be a web address with %s where the search goes.",
        }
    }
}

/// What Arc's profiles hold: their keywords, and whether Space starts one.
#[derive(Clone, Debug, PartialEq)]
pub struct ChromiumEngines {
    pub keywords: Vec<Keyword>,
    pub space_triggers: bool,
}

impl SearchEngines {
    /// An engine the person typed in Settings: a name, a keyword of one word, and a web address
    /// with `%s` (or Chromium's `{searchTerms}`) where the query goes. Kept as Chromium's template.
    pub fn add(&mut self, name: &str, keyword: &str, url: &str) -> Result<(), AddError> {
        let (name, keyword, url) = (name.trim(), keyword.trim(), url.trim());
        if name.is_empty() {
            return Err(AddError::NoName);
        }
        if keyword.is_empty() || keyword.contains(char::is_whitespace) {
            return Err(AddError::BadKeyword);
        }
        if self.keywords.iter().any(|k| k.keyword.eq_ignore_ascii_case(keyword)) {
            return Err(AddError::TakenKeyword);
        }
        let template = url.replace("%s", "{searchTerms}");
        let web = ::url::Url::parse(&crate::site_search::expand(&template, "q")).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
        if !template.contains("{searchTerms}") || !web {
            return Err(AddError::BadUrl);
        }
        self.keywords.push(Keyword {
            name: name.into(),
            keyword: keyword.into(),
            url: template,
            suggest_url: String::new(),
            safe_for_autoreplace: false,
            is_active: 1,
            prepopulate_id: 0,
            starter_pack_id: 0,
        });
        Ok(())
    }

    /// The engine with this keyword gone; whether there was one.
    pub fn remove(&mut self, keyword: &str) -> bool {
        let before = self.keywords.len();
        self.keywords.retain(|k| k.keyword != keyword);
        self.keywords.len() != before
    }

    /// The engines Settings lists: those Tab takes, as the bar offers them.
    pub fn listed(&self) -> impl Iterator<Item = &Keyword> {
        self.keywords.iter().filter(|k| k.takes_tab())
    }

    /// Arc's engines added to these: one whose keyword is here already (case aside) is kept as it
    /// is, and Chromium's starter pack, which ebrowser has its own of, is left out. Arc's choice of
    /// Space or Tab comes with them. Returns how many were added.
    pub fn import(&mut self, found: &ChromiumEngines) -> usize {
        let mut added = 0;
        for k in &found.keywords {
            if k.starter_pack_id > 0 || k.keyword.trim().is_empty() || k.url.trim().is_empty() {
                continue;
            }
            let key = k.keyword.to_lowercase();
            if self.keywords.iter().any(|have| have.keyword.to_lowercase() == key) {
                continue;
            }
            self.keywords.push(k.clone());
            added += 1;
        }
        self.space_triggers = found.space_triggers;
        added
    }
}

/// Every profile's keywords, the first profile's row for a keyword winning, and whether the first
/// profile with a choice lets Space start one.
pub fn read_chromium_engines(user_data: &Path) -> Result<ChromiumEngines, ReadError> {
    let profiles = chromium_profiles_with(user_data, |p| p.join("Web Data").is_file());
    if profiles.is_empty() {
        return Err(ReadError::NotFound);
    }
    let mut keywords: Vec<Keyword> = Vec::new();
    let mut failed = None;
    let mut read_any = false;
    for profile in &profiles {
        match read_keywords(&profile.join("Web Data")) {
            Ok(rows) => {
                read_any = true;
                for k in rows {
                    if !keywords.iter().any(|have| have.keyword.eq_ignore_ascii_case(&k.keyword)) {
                        keywords.push(k);
                    }
                }
            }
            Err(e) => failed = Some(e),
        }
    }
    if let (Some(e), false) = (failed, read_any) {
        return Err(e);
    }
    let space_triggers = profiles.iter().find_map(|p| space_triggers(&p.join("Preferences"))).unwrap_or(false);
    Ok(ChromiumEngines { keywords, space_triggers })
}

/// How many keywords the profiles hold that would come in: nothing else is read.
pub fn count_chromium_engines(user_data: &Path) -> usize {
    read_chromium_engines(user_data).map_or(0, |e| e.keywords.iter().filter(|k| k.starter_pack_id == 0).count())
}

fn read_keywords(db: &Path) -> Result<Vec<Keyword>, ReadError> {
    let snap = snapshot(db)?;
    let conn = &snap.conn;
    let unreadable = |e: rusqlite::Error| ReadError::Unreadable(e.to_string());
    // starter_pack_id is newer than the rest; an older Web Data lacks it.
    let has_starter = conn.prepare("SELECT starter_pack_id FROM keywords LIMIT 0").is_ok();
    let sql = format!(
        "SELECT short_name, keyword, url, suggest_url, safe_for_autoreplace, is_active, prepopulate_id, {} FROM keywords ORDER BY id",
        if has_starter { "starter_pack_id" } else { "0" }
    );
    let mut stmt = conn.prepare(&sql).map_err(unreadable)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Keyword {
                name: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                keyword: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                url: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                suggest_url: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                safe_for_autoreplace: r.get::<_, Option<i64>>(4)?.unwrap_or(0) != 0,
                is_active: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                prepopulate_id: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
                starter_pack_id: r.get::<_, Option<i64>>(7)?.unwrap_or(0),
            })
        })
        .map_err(unreadable)?;
    let mut out = Vec::new();
    for row in rows {
        let k = row.map_err(unreadable)?;
        // Only engines that search the web, by a template with the query in it.
        let web = ::url::Url::parse(&crate::site_search::expand(&k.url, "q")).is_ok_and(|u| matches!(u.scheme(), "http" | "https"));
        if !k.keyword.is_empty() && !k.name.is_empty() && web {
            out.push(k);
        }
    }
    Ok(out)
}

/// A profile's choice of Space or Tab: `omnibox.keyword_space_triggering_enabled`, nested or
/// flat; None when it made none (Arc's Tab alone then) or the file can't be read.
fn space_triggers(preferences: &Path) -> Option<bool> {
    let data = std::fs::read(preferences).ok()?;
    let root: serde_json::Value = serde_json::from_slice(&data).ok()?;
    root.get("omnibox")
        .and_then(|o| o.get("keyword_space_triggering_enabled"))
        .or_else(|| root.get("omnibox.keyword_space_triggering_enabled"))
        .and_then(serde_json::Value::as_bool)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_db(path: &Path, rows: &[(&str, &str, &str, i64, i64, i64, i64)]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let c = rusqlite::Connection::open(path).unwrap();
        c.execute_batch(
            "CREATE TABLE keywords(id INTEGER PRIMARY KEY, short_name VARCHAR NOT NULL, keyword VARCHAR NOT NULL,
               favicon_url VARCHAR NOT NULL DEFAULT '', url VARCHAR NOT NULL, safe_for_autoreplace INTEGER,
               suggest_url VARCHAR, prepopulate_id INTEGER DEFAULT 0, is_active INTEGER DEFAULT 0,
               starter_pack_id INTEGER DEFAULT 0);",
        )
        .unwrap();
        for (name, keyword, url, safe, active, prepopulate, starter) in rows {
            c.execute(
                "INSERT INTO keywords(short_name, keyword, url, safe_for_autoreplace, suggest_url, is_active, prepopulate_id, starter_pack_id)
                 VALUES (?1, ?2, ?3, ?4, '', ?5, ?6, ?7)",
                rusqlite::params![name, keyword, url, safe, active, prepopulate, starter],
            )
            .unwrap();
        }
    }

    fn folder() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ebrowser-engines-test-{}", crate::Id::new()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_the_profiles_keywords_and_their_space_choice() {
        let dir = folder();
        make_db(
            &dir.join("Default/Web Data"),
            &[
                ("Google", "google.com", "{google:baseURL}search?q={searchTerms}", 0, 1, 1, 0),
                ("YouTube", "yt", "https://www.youtube.com/results?search_query={searchTerms}", 0, 1, 0, 0),
                ("Tabs", "@tabs", "chrome://tabs/?q={searchTerms}", 0, 1, 0, 1),
                ("Bookmarklet", "bm", "javascript:alert(1)", 0, 1, 0, 0),
                ("Shop", "shop.example", "https://shop.example/?q={searchTerms}", 1, 0, 0, 0),
            ],
        );
        make_db(
            &dir.join("Profile 1/Web Data"),
            &[
                ("YouTube again", "YT", "https://youtube.com/?q={searchTerms}", 0, 1, 0, 0),
                ("Wiki", "w", "https://en.wikipedia.org/w/index.php?search={searchTerms}", 0, 1, 0, 0),
            ],
        );
        std::fs::write(dir.join("Profile 1/Preferences"), br#"{"omnibox":{"keyword_space_triggering_enabled":true}}"#).unwrap();
        let got = read_chromium_engines(&dir).unwrap();
        let keys: Vec<&str> = got.keywords.iter().map(|k| k.keyword.as_str()).collect();
        // Not the javascript: one, nor the starter pack's chrome: page; "YT" in the second
        // profile is the first's "yt".
        assert_eq!(keys, ["google.com", "yt", "shop.example", "w"]);
        assert!(got.space_triggers);
        assert_eq!(count_chromium_engines(&dir), 4);

        // Into ebrowser's: Chromium's defaults are here already; the starter pack stays out.
        let mut mine = SearchEngines::default();
        assert!(!mine.space_triggers, "Arc's Tab alone");
        assert_eq!(mine.import(&got), 3, "yt, shop.example and w; google.com is here");
        assert!(mine.space_triggers);
        assert!(mine.keywords.iter().any(|k| k.keyword == "yt"));
        assert!(!mine.keywords.iter().any(|k| k.keyword == "@tabs"));
        assert_eq!(mine.import(&got), 0, "again: nothing twice");
        // Kept as JSON and read back.
        let json = serde_json::to_string(&mine).unwrap();
        assert_eq!(serde_json::from_str::<SearchEngines>(&json).unwrap(), mine);
        assert_eq!(serde_json::from_str::<SearchEngines>("{}").unwrap(), SearchEngines::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn settings_adds_and_removes_engines() {
        let mut mine = SearchEngines::default();
        assert_eq!(mine.add("YouTube", " yt ", "https://www.youtube.com/results?search_query=%s"), Ok(()));
        let yt = mine.keywords.last().unwrap();
        assert_eq!((yt.keyword.as_str(), yt.url.as_str()), ("yt", "https://www.youtube.com/results?search_query={searchTerms}"));
        assert!(yt.takes_tab());
        assert_eq!(mine.add("", "x", "https://x.example/?q=%s"), Err(AddError::NoName));
        assert_eq!(mine.add("X", "two words", "https://x.example/?q=%s"), Err(AddError::BadKeyword));
        assert_eq!(mine.add("Tube", "YT", "https://x.example/?q=%s"), Err(AddError::TakenKeyword));
        assert_eq!(mine.add("X", "x", "https://x.example/"), Err(AddError::BadUrl), "no %s");
        assert_eq!(mine.add("X", "x", "javascript:alert('%s')"), Err(AddError::BadUrl));
        assert_eq!(mine.add("X", "x", "file:///%s"), Err(AddError::BadUrl));
        assert!(mine.remove("yt"));
        assert!(!mine.remove("yt"));
        let picked = Keyword { safe_for_autoreplace: true, is_active: 0, prepopulate_id: 0, ..mine.keywords[0].clone() };
        mine.keywords.push(Keyword { keyword: "picked.example".into(), ..picked });
        assert_eq!(mine.listed().count(), Keyword::defaults().len(), "not one picked up from a site");
    }

    #[test]
    fn no_choice_means_arcs_tab_alone() {
        let dir = folder();
        make_db(&dir.join("Default/Web Data"), &[("YouTube", "yt", "https://www.youtube.com/results?search_query={searchTerms}", 0, 1, 0, 0)]);
        std::fs::write(dir.join("Default/Preferences"), br#"{"omnibox":{}}"#).unwrap();
        assert!(!read_chromium_engines(&dir).unwrap().space_triggers);
        std::fs::write(dir.join("Default/Preferences"), br#"{"omnibox.keyword_space_triggering_enabled":false}"#).unwrap();
        assert!(!read_chromium_engines(&dir).unwrap().space_triggers);
        assert_eq!(read_chromium_engines(&dir.join("nowhere")), Err(ReadError::NotFound));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
