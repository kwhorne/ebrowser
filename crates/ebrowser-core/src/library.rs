//! The Library: the sidebar turned to the archive and history. Ports Cra's `LibraryPage`,
//! `ArchiveFilter`, `LibraryShortcut`, `LibraryWidth`, `TabRestoredToast` and the Library's
//! search and day sections.
//!
//! Cra's History is Chromium's own page (chrome://history, ⌘Y); WebKit has none, so ebrowser
//! shows its history.json as a Library page. Downloads lists downloads.json and this session's
//! downloads. Cra's Media, Easels, Spaces and Boosts pages wait for those parts.

use std::collections::HashSet;

use chrono::{Datelike, Duration, FixedOffset, NaiveDate};

use crate::archive::{ArchiveReason, ArchivedItem, HistoryEntry};
use crate::codec::{Id, Timestamp};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LibraryPage {
    Downloads,
    Archive,
    History,
}

impl LibraryPage {
    /// In the order of Cra's rail (Downloads before Archived Tabs), History last.
    pub const ALL: [LibraryPage; 3] = [LibraryPage::Downloads, LibraryPage::Archive, LibraryPage::History];

    pub fn title(self) -> &'static str {
        match self {
            LibraryPage::Downloads => "Downloads",
            LibraryPage::Archive => "Archived Tabs",
            LibraryPage::History => "History",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            LibraryPage::Downloads => "arrow.down.circle",
            LibraryPage::Archive => "archivebox",
            LibraryPage::History => "clock",
        }
    }

    pub fn search_prompt(self) -> &'static str {
        match self {
            LibraryPage::Downloads => "Search Downloads…",
            LibraryPage::Archive => "Search Archive…",
            LibraryPage::History => "Search History…",
        }
    }

    /// What the page says with nothing to list: Arc's words for the archive.
    pub fn empty_text(self, nothing_at_all: bool) -> (&'static str, Option<&'static str>) {
        match (self, nothing_at_all) {
            (_, false) => ("No matches", None),
            (LibraryPage::Downloads, true) => ("Nothing here yet!", Some("Come back after you’ve found some cool stuff to save.")),
            (LibraryPage::Archive, true) => ("Nothing here yet!", Some("Tabs you close end up here.")),
            (LibraryPage::History, true) => ("Nothing here yet!", Some("Pages you visit end up here.")),
        }
    }
}

/// Cra's `LibraryShortcut`: a page's key shows that page, or leaves the Library when it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutStep {
    Show,
    Close,
}

pub fn shortcut_step<P: PartialEq>(requested: Option<P>, shown: Option<P>) -> ShortcutStep {
    match (requested, shown) {
        (_, None) => ShortcutStep::Show,
        (Some(r), Some(s)) if r != s => ShortcutStep::Show,
        _ => ShortcutStep::Close,
    }
}

/// Cra's `LibraryWidth`: the sidebar is wider while it shows the Library.
pub mod width {
    pub const STANDARD: f64 = 417.0;
    pub const PAGE_MINIMUM: f64 = 509.0;
    pub const MINIMUM: f64 = 320.0;

    pub fn sidebar(window: f64) -> f64 {
        STANDARD.min(MINIMUM.max(window - PAGE_MINIMUM))
    }
}

/// Arc's Filter on Downloads: the profiles picked ("Default", or a profile's id). Empty shows all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DownloadFilter {
    pub profiles: HashSet<String>,
}

/// The default profile's key in a download's record and the filter.
pub const DEFAULT_PROFILE_KEY: &str = "Default";

impl DownloadFilter {
    pub fn is_empty(&self) -> bool {
        self.profiles.is_empty()
    }

    /// A download from `profile` (None: one from before profiles were recorded, Default's).
    pub fn shows(&self, profile: Option<&str>) -> bool {
        self.profiles.is_empty() || self.profiles.contains(profile.unwrap_or(DEFAULT_PROFILE_KEY))
    }

    pub fn toggle(&mut self, profile: &str) {
        if !self.profiles.remove(profile) {
            self.profiles.insert(profile.to_string());
        }
    }
}

/// Arc's Filter on Archived Tabs: how a tab was closed and where it was. Empty shows all.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArchiveFilter {
    pub closed: HashSet<Closed>,
    pub places: HashSet<Place>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Closed {
    Auto,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    LittleWindow,
    Space(Id),
}

impl ArchiveFilter {
    pub fn is_empty(&self) -> bool {
        self.closed.is_empty() && self.places.is_empty()
    }

    pub fn shows(&self, e: &ArchivedItem) -> bool {
        if !self.closed.is_empty() {
            // Arc's Auto-Closed is the archiving timer; a Clear or a deleted space counts as by hand.
            let how = if e.reason == ArchiveReason::Auto { Closed::Auto } else { Closed::Manual };
            if !self.closed.contains(&how) {
                return false;
            }
        }
        if !self.places.is_empty() {
            let place =
                if e.from_little_window == Some(true) { Some(Place::LittleWindow) } else { e.source_space_id.map(Place::Space) };
            if !place.is_some_and(|p| self.places.contains(&p)) {
                return false;
            }
        }
        true
    }

    pub fn toggle_closed(&mut self, c: Closed) {
        if !self.closed.remove(&c) {
            self.closed.insert(c);
        }
    }

    pub fn toggle_place(&mut self, p: Place) {
        if !self.places.remove(&p) {
            self.places.insert(p);
        }
    }
}

fn needle(query: &str) -> String {
    query.trim().to_lowercase()
}

/// The archive as the page lists it: newest first as kept, matching the search and the filter.
pub fn archive_shown<'a>(
    archive: impl IntoIterator<Item = &'a ArchivedItem>,
    query: &str,
    filter: &ArchiveFilter,
) -> Vec<&'a ArchivedItem> {
    let n = needle(query);
    archive
        .into_iter()
        .filter(|e| {
            n.is_empty()
                || e.item.display_title().to_lowercase().contains(&n)
                || e.item.tab().is_some_and(|t| t.url.to_lowercase().contains(&n))
        })
        .filter(|e| filter.shows(e))
        .collect()
}

/// History as the page lists it: last visit first, matching the search.
pub fn history_shown<'a>(history: impl IntoIterator<Item = &'a HistoryEntry>, query: &str) -> Vec<&'a HistoryEntry> {
    let n = needle(query);
    let mut out: Vec<&HistoryEntry> = history
        .into_iter()
        // An address typed but never loaded (it redirected elsewhere) is no visit, as in
        // Chromium's history.
        .filter(|h| h.visit_count > 0)
        .filter(|h| n.is_empty() || h.title.to_lowercase().contains(&n) || h.url.to_lowercase().contains(&n))
        .collect();
    out.sort_by(|a, b| b.last_visit.cmp(&a.last_visit).then(a.url.cmp(&b.url)));
    out
}

/// A day's heading: "Today", "Yesterday", else the date as macOS writes it in medium style in
/// English ("Dec 10, 2026"). `offset` is the local time zone's.
pub fn day_label(date: Timestamp, now: Timestamp, offset: FixedOffset) -> String {
    let day = |t: Timestamp| t.as_datetime().with_timezone(&offset).date_naive();
    let (d, today) = (day(date), day(now));
    if d == today {
        "Today".into()
    } else if Some(d) == today.checked_sub_signed(Duration::days(1)) {
        "Yesterday".into()
    } else {
        medium_date(d)
    }
}

fn medium_date(d: NaiveDate) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{} {}, {}", MONTHS[d.month0() as usize], d.day(), d.year())
}

/// Items under their day's heading, in their order; a day seen again joins its heading.
pub fn grouped<T>(items: Vec<T>, date: impl Fn(&T) -> Timestamp, now: Timestamp, offset: FixedOffset) -> Vec<(String, Vec<T>)> {
    let mut out: Vec<(String, Vec<T>)> = Vec::new();
    // Where each day's heading is, so a long history with many days isn't walked per item.
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for item in items {
        let label = day_label(date(&item), now, offset);
        match at.get(&label) {
            Some(&i) => out[i].1.push(item),
            None => {
                at.insert(label.clone(), out.len());
                out.push((label, vec![item]));
            }
        }
    }
    out
}

/// Arc's toast after Restore: "Tab restored to <space>. Click to view."
pub fn tab_restored_text(space_title: &str) -> String {
    format!("Tab restored to {}. Click to view.", if space_title.is_empty() { "Space" } else { space_title })
}

#[cfg(test)]
mod tests {

    #[test]
    fn downloads_filter_by_profile_and_old_ones_count_as_default() {
        let mut f = DownloadFilter::default();
        assert!(f.shows(Some("x")) && f.shows(None));
        f.toggle(DEFAULT_PROFILE_KEY);
        assert!(f.shows(None) && f.shows(Some("Default")) && !f.shows(Some("x")));
        f.toggle("x");
        assert!(f.shows(Some("x")));
        f.toggle(DEFAULT_PROFILE_KEY);
        assert!(!f.shows(None));
    }

    use super::*;
    use crate::sidebar::SidebarDocument;

    fn archived(doc: &mut SidebarDocument, url: &str, reason: ArchiveReason, at: &str) -> ArchivedItem {
        let today = doc.spaces[0].today_container_id;
        let id = doc.add_tab(today, url, true).unwrap();
        let mut archive = crate::archive::Archive::new();
        doc.archive_tab(&mut archive, id, reason, at.parse().unwrap());
        archive.pop_front().unwrap()
    }

    #[test]
    fn the_filter_takes_how_and_where() {
        let mut doc = SidebarDocument::fresh();
        let space = doc.spaces[0].id;
        let auto = archived(&mut doc, "https://a.example/", ArchiveReason::Auto, "2026-12-12T09:00:00Z");
        let manual = archived(&mut doc, "https://b.example/", ArchiveReason::Manual, "2026-12-12T09:00:00Z");
        let mut f = ArchiveFilter::default();
        assert!(f.shows(&auto) && f.shows(&manual));
        f.toggle_closed(Closed::Auto);
        assert!(f.shows(&auto) && !f.shows(&manual));
        f.toggle_place(Place::LittleWindow);
        assert!(!f.shows(&auto), "not from a Little Window");
        f.toggle_place(Place::Space(space));
        assert!(f.shows(&auto));
        f.toggle_closed(Closed::Auto);
        f.toggle_place(Place::LittleWindow);
        f.toggle_place(Place::Space(space));
        assert!(f.is_empty());

        let all = vec![auto, manual];
        let shown = archive_shown(&all, " B.EXAMPLE ", &f);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].item.tab().unwrap().url, "https://b.example/");
    }

    #[test]
    fn days_have_their_headings() {
        let utc = FixedOffset::east_opt(0).unwrap();
        let oslo = FixedOffset::east_opt(3600).unwrap();
        let now: Timestamp = "2026-12-12T10:00:00Z".parse().unwrap();
        let at = |s: &str| -> Timestamp { s.parse().unwrap() };
        assert_eq!(day_label(at("2026-12-12T00:30:00Z"), now, utc), "Today");
        assert_eq!(day_label(at("2026-12-11T23:30:00Z"), now, utc), "Yesterday");
        assert_eq!(day_label(at("2026-12-11T23:30:00Z"), now, oslo), "Today", "half past midnight in Oslo");
        assert_eq!(day_label(at("2026-12-01T12:00:00Z"), now, utc), "Dec 1, 2026");
        let groups = grouped(vec!["2026-12-12T09:00:00Z", "2026-12-10T09:00:00Z", "2026-12-12T08:00:00Z"], |s| at(s), now, utc);
        assert_eq!(groups.iter().map(|(l, g)| (l.as_str(), g.len())).collect::<Vec<_>>(), vec![("Today", 2), ("Dec 10, 2026", 1)]);
    }

    #[test]
    fn history_lists_last_visits_first() {
        let e = |url: &str, title: &str, at: &str| HistoryEntry {
            url: url.into(),
            title: title.into(),
            last_visit: at.parse().unwrap(),
            visit_count: 1,
            profiles: None,
            typed_count: None,
        };
        let mut typed = e("https://c.example/", "", "2026-12-12T10:00:00Z");
        typed.visit_count = 0;
        let all = [e("https://a.example/", "Alpha", "2026-12-10T09:00:00Z"), e("https://b.example/", "Beta", "2026-12-12T09:00:00Z"), typed];
        let shown = history_shown(&all, "");
        assert_eq!(shown.len(), 2, "an address only typed is no visit");
        assert_eq!(shown[0].url, "https://b.example/");
        assert_eq!(history_shown(&all, "alp").len(), 1);
    }

    #[test]
    fn shortcuts_width_and_toast() {
        assert_eq!(shortcut_step(Some(LibraryPage::Archive), None), ShortcutStep::Show);
        assert_eq!(shortcut_step(Some(LibraryPage::Archive), Some(LibraryPage::History)), ShortcutStep::Show);
        assert_eq!(shortcut_step(Some(LibraryPage::Archive), Some(LibraryPage::Archive)), ShortcutStep::Close);
        assert_eq!(shortcut_step::<LibraryPage>(None, Some(LibraryPage::History)), ShortcutStep::Close);
        assert_eq!(width::sidebar(1400.0), 417.0);
        assert_eq!(width::sidebar(800.0), 320.0);
        assert_eq!(tab_restored_text("Work"), "Tab restored to Work. Click to view.");
        assert_eq!(tab_restored_text(""), "Tab restored to Space. Click to view.");
    }
}
