//! Port of Cra's tests for windows.json, archive.json, history.json and commandbar.json, and
//! tests of archiving and restoring tabs.

use std::collections::BTreeSet;
use std::path::PathBuf;

use ebrowser_core::archive::{
    ArchiveReason, AutoArchiveChoice, AutoArchiveNotice, HistoryEntry, IdleTab, RankingData, auto_archive_due,
};
use ebrowser_core::settings::AutoArchiveThreshold;
use ebrowser_core::sidebar::SidebarItem;
use ebrowser_core::windows::{RememberedProfile, SiteProfiles};
use ebrowser_core::{AppSettings, Id, SidebarDocument, Timestamp, WindowPrefs, to_cra_json};
use serde::de::DeserializeOwned;
use serde_json::Value;

fn read(folder: &str, name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cra/model").join(folder).join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn load<T: DeserializeOwned>(name: &str) -> (T, T) {
    let loaded = serde_json::from_str(&read("input", name)).unwrap_or_else(|e| panic!("input/{name}: {e}"));
    let recorded = serde_json::from_str(&read("recorded", name)).unwrap_or_else(|e| panic!("recorded/{name}: {e}"));
    (loaded, recorded)
}

fn round_trips<T: DeserializeOwned + serde::Serialize + PartialEq + std::fmt::Debug>(value: &T) {
    let again: T = serde_json::from_str(&to_cra_json(value).unwrap()).unwrap();
    assert_eq!(&again, value);
}

fn id(s: &str) -> Id {
    s.parse().unwrap()
}

fn t(s: &str) -> Timestamp {
    s.parse().unwrap()
}

// MARK: windows.json

#[test]
fn windows_load_as_recorded() {
    let (loaded, recorded) = load::<WindowPrefs>("windows.json");
    assert_eq!(loaded, recorded);
    round_trips(&loaded);
    // No byte comparison: the recording predates searchSuggestionsNoticeDismissed, and its
    // siteProfiles key was added by hand out of Foundation's order.

    let (mut legacy, legacy_recorded) = load::<WindowPrefs>("windows-legacy.json");
    legacy.windows[0].id = Id::NIL;
    assert_eq!(legacy, legacy_recorded);
}

/// Cra's legacyWindowsBecomeOneWindow.
#[test]
fn legacy_windows_become_one_window() {
    let (prefs, _) = load::<WindowPrefs>("windows-legacy.json");
    assert!(prefs.windows.len() == 1 && prefs.sidebar_width == 300.0 && prefs.little_window_size.is_none());
    let w = &prefs.windows[0];
    assert!(!w.sidebar_visible && w.frame.as_deref() == Some("{{0, 0}, {1200, 800}}") && !w.is_incognito);
    assert!(w.selected_tab_per_space.contains_key(&w.focused_space_id.unwrap()));
}

#[test]
fn closed_tab_groups_load_as_recorded() {
    let (loaded, recorded) = load::<WindowPrefs>("windows.json");
    let group = id("D0000000-0000-0000-0000-00000000000A");
    assert_eq!(loaded.collapsed_tab_groups, BTreeSet::from([group]));
    assert_eq!(recorded.collapsed_tab_groups, BTreeSet::from([group]));
    assert!(load::<WindowPrefs>("windows-legacy.json").0.collapsed_tab_groups.is_empty());
}

#[test]
fn windows_remember_full_screen_and_sidebar_choice() {
    let (loaded, recorded) = load::<WindowPrefs>("windows.json");
    assert_eq!(loaded.windows.iter().map(|w| w.full_screen).collect::<Vec<_>>(), [true, false]);
    assert_eq!(loaded.windows.iter().map(|w| w.sidebar_visible).collect::<Vec<_>>(), [false, true]);
    assert!(!loaded.sidebar_visible_in_new_windows && !recorded.sidebar_visible_in_new_windows);
    let legacy = load::<WindowPrefs>("windows-legacy.json").0;
    assert!(legacy.windows.iter().all(|w| !w.full_screen));
    assert!(!legacy.sidebar_visible_in_new_windows, "the first saved window's sidebar stands in");
    assert!(WindowPrefs::default().sidebar_visible_in_new_windows);
}

#[test]
fn little_window_site_profiles() {
    let (loaded, recorded) = load::<WindowPrefs>("windows.json");
    let work = id("C0000000-0000-0000-0000-000000000001");
    assert_eq!(loaded.site_profiles.profile_for("https://www.youtube.com/watch"), Some(RememberedProfile { id: Some(work) }));
    assert_eq!(loaded.site_profiles.profile_for("https://gitlab.example.com/a"), Some(RememberedProfile { id: None }));
    assert_eq!(recorded.site_profiles, loaded.site_profiles);
    assert_eq!(load::<WindowPrefs>("windows-legacy.json").0.site_profiles, SiteProfiles::default());

    let broken: WindowPrefs = serde_json::from_str(r#"{"siteProfiles": ["youtube.com"], "littleWindowSize": "{480, 640}"}"#).unwrap();
    assert!(broken.site_profiles == SiteProfiles::default() && broken.little_window_size.as_deref() == Some("{480, 640}"));
}

#[test]
fn incognito_windows_are_not_saved() {
    let mut prefs = WindowPrefs::default();
    prefs.windows.push(ebrowser_core::windows::WindowSession { is_incognito: true, ..Default::default() });
    assert_eq!(prefs.without_incognito().windows.len(), 1);
}

// MARK: archive.json, history.json, commandbar.json

#[test]
fn archive_history_and_ranking_load_as_recorded() {
    let (archive, archive_recorded) = load::<ebrowser_core::archive::Archive>("archive.json");
    assert_eq!(archive, archive_recorded);
    let (history, history_recorded) = load::<Vec<HistoryEntry>>("history.json");
    assert_eq!(history, history_recorded);
    let (ranking, ranking_recorded) = load::<RankingData>("commandbar.json");
    assert_eq!(ranking, ranking_recorded);
    round_trips(&archive);
    round_trips(&history);
    round_trips(&ranking);
    for (name, text) in [
        ("archive.json", to_cra_json(&archive_recorded).unwrap()),
        ("history.json", to_cra_json(&history_recorded).unwrap()),
        ("commandbar.json", to_cra_json(&ranking_recorded).unwrap()),
    ] {
        assert_eq!(text, read("recorded", name), "{name} byte for byte");
    }
    assert_eq!(archive[1].from_little_window, Some(true));
    assert_eq!(archive[0].source_index, Some(1));
}

#[test]
fn ranking_needs_all_its_keys() {
    assert!(serde_json::from_str::<RankingData>(r#"{"queriesToSelected": {}, "commandUsage": {}}"#).is_err());
}

// MARK: Archiving

fn sidebar_with_tabs() -> (SidebarDocument, Id, [Id; 3]) {
    let mut doc = SidebarDocument::fresh();
    let today = doc.spaces[0].today_container_id;
    let c = doc.add_tab(today, "https://c.example/", true).unwrap();
    let b = doc.add_tab(today, "https://b.example/", true).unwrap();
    let a = doc.add_tab(today, "https://a.example/", true).unwrap();
    (doc, today, [a, b, c])
}

#[test]
fn shift_command_t_puts_a_tab_back_in_its_place() {
    let (mut doc, today, [a, b, c]) = sidebar_with_tabs();
    let space = doc.spaces[0].id;
    let mut archive = ebrowser_core::archive::Archive::new();
    let now = t("2026-12-12T10:00:00Z");
    assert!(doc.archive_tab(&mut archive, b, ArchiveReason::Manual, now));
    assert_eq!(doc.item(today).unwrap().children, vec![a, c]);
    assert_eq!((archive[0].source_index, archive[0].was_pinned, archive[0].source_space_id), (Some(1), false, Some(space)));

    assert_eq!(doc.restore_archived(&mut archive, b, space, true, now), Some(b));
    assert_eq!(doc.item(today).unwrap().children, vec![a, b, c], "⇧⌘T: back at its place");
    assert!(archive.is_empty());

    doc.archive_tab(&mut archive, b, ArchiveReason::Manual, now);
    doc.restore_archived(&mut archive, b, space, false, now);
    assert_eq!(doc.item(today).unwrap().children, vec![b, a, c], "the Library: top of Today");
}

#[test]
fn a_tab_goes_back_into_its_folder_and_pinned_tabs_to_pinned() {
    let mut doc = SidebarDocument::fresh();
    let space = doc.spaces[0].clone();
    let folder = SidebarItem::new_folder("Reading", Some(space.pinned_container_id));
    let f = folder.id;
    doc.items.push(folder);
    doc.item_mut(space.pinned_container_id).unwrap().children.push(f);
    let x = doc.add_tab(f, "https://x.example/", false).unwrap();
    let y = doc.add_tab(f, "https://y.example/", false).unwrap();
    let p = doc.add_tab(space.pinned_container_id, "https://p.example/", false).unwrap();
    let mut archive = ebrowser_core::archive::Archive::new();
    let now = t("2026-12-12T10:00:00Z");
    doc.archive_tab(&mut archive, x, ArchiveReason::Manual, now);
    doc.archive_tab(&mut archive, p, ArchiveReason::Manual, now);
    assert!(archive.iter().all(|a| a.was_pinned));
    assert_eq!(archive[1].source_folder_id, Some(f));

    doc.restore_archived(&mut archive, x, space.id, false, now);
    assert_eq!(doc.item(f).unwrap().children, vec![x, y]);
    doc.restore_archived(&mut archive, p, space.id, false, now);
    assert_eq!(doc.item(space.pinned_container_id).unwrap().children.last(), Some(&p), "end of Pinned");
}

#[test]
fn empty_tabs_leave_no_entry() {
    let mut doc = SidebarDocument::fresh();
    let today = doc.spaces[0].today_container_id;
    let blank = doc.add_tab(today, "about:blank", true).unwrap();
    let mut archive = ebrowser_core::archive::Archive::new();
    assert!(doc.archive_tab(&mut archive, blank, ArchiveReason::Manual, t("2026-12-12T10:00:00Z")));
    assert!(archive.is_empty() && doc.item(blank).is_none());
}

#[test]
fn idle_today_tabs_are_archived_unless_selected() {
    let (mut doc, _, [a, b, c]) = sidebar_with_tabs();
    let now = t("2026-12-12T12:00:00Z");
    for (tab, at) in [(a, "2026-12-12T11:00:00Z"), (b, "2026-12-11T10:00:00Z"), (c, "2026-12-01T10:00:00Z")] {
        doc.tab_mut(tab).unwrap().time_last_active_at = Some(t(at));
    }
    let settings = AppSettings::default();
    let mut archive = ebrowser_core::archive::Archive::new();
    let selected = BTreeSet::from([c]);
    assert_eq!(doc.run_auto_archive(&mut archive, &settings, &selected, now), 1);
    assert_eq!(archive.iter().map(|e| (e.id(), e.reason)).collect::<Vec<_>>(), [(b, ArchiveReason::Auto)]);
    assert!(doc.item(a).is_some() && doc.item(c).is_some());
}

#[test]
fn auto_archive_per_profile() {
    let mut s = AppSettings::default();
    let work = Id::new();
    assert_eq!(s.auto_archive_for(Some(work)), AutoArchiveChoice::After(AutoArchiveThreshold::TwelveHours));
    s.set_auto_archive_for(AutoArchiveChoice::Never, None, &[work]);
    assert_eq!(s.auto_archive_for(None), AutoArchiveChoice::Never);
    assert_eq!(s.auto_archive_for(Some(work)), AutoArchiveChoice::After(AutoArchiveThreshold::TwelveHours), "other profiles keep theirs");
    s.set_auto_archive_for(AutoArchiveChoice::After(AutoArchiveThreshold::NinetyDays), Some(work), &[]);
    assert_eq!(s.auto_archive_for(Some(work)), AutoArchiveChoice::After(AutoArchiveThreshold::NinetyDays));
    assert_eq!(s.profile_auto_archive[&work.to_string()], "ninetyDays");

    let tabs = [IdleTab { id: work, last_active: t("2026-12-01T00:00:00Z") }];
    assert!(auto_archive_due(&tabs, &BTreeSet::new(), AutoArchiveChoice::Never, t("2026-12-12T00:00:00Z")).is_empty());
}

#[test]
fn auto_archive_toast_waits_for_the_person() {
    let mut n = AutoArchiveNotice::default();
    n.archived(2, true);
    assert_eq!(n.take(false, true), None);
    n.archived(1, true);
    assert_eq!(n.take(true, true).as_deref(), Some("Auto archived 3 tabs"));
    assert_eq!(n.take(true, true), None);
    assert!(AutoArchiveNotice::user_present(true, 10.0) && !AutoArchiveNotice::user_present(true, 61.0));
    let v: Value = serde_json::to_value(AutoArchiveNotice::text(1)).unwrap();
    assert_eq!(v, "Auto archived 1 tab");
}
