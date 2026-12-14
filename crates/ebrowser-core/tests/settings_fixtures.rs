//! Port of Cra's settings tests in `ModelFixtureTests`: settings.json files from several Cra
//! versions load as Cra loaded them, migrations run once, and keys are Cra's.

use std::path::PathBuf;

use ebrowser_core::settings::{
    AutoArchiveThreshold, GOOGLE_MEET_ROUTE, LinkDestination, LinkMatchStyle, NewDocumentApp, TabSleepThreshold,
};
use ebrowser_core::sidebar::GroupColor;
use ebrowser_core::typed::SearchEngine;
use ebrowser_core::{AppSettings, Id, to_cra_json};
use serde_json::Value;

fn read(folder: &str, name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cra/model").join(folder).join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn decode(text: &str) -> AppSettings {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// What the store does with settings.json: decode, then the one-time toolbar migration (Arc's
/// View ▸ Show Toolbar stubbed on, as in Cra's recordings). The Meet route's id is random per run;
/// the recordings have it zeroed.
fn load_settings(name: &str) -> (AppSettings, AppSettings) {
    let mut loaded = decode(&read("input", name));
    loaded.migrate_toolbar_default(|| Some(true));
    for route in &mut loaded.link_routes {
        if route.id == GOOGLE_MEET_ROUTE.id {
            route.id = Id::NIL;
        }
    }
    (loaded, decode(&read("recorded", name)))
}

#[test]
fn settings_load_as_recorded() {
    for name in ["settings.json", "settings-legacy.json", "settings-empty.json", "settings-bad-routes.json", "settings-long-archive.json"] {
        let (loaded, recorded) = load_settings(name);
        assert_eq!(loaded, recorded, "{name}");
        let again = decode(&to_cra_json(&loaded).unwrap());
        assert_eq!(again, loaded, "{name} round trip");
    }
}

#[test]
fn current_settings_read_as_written() {
    let (s, _) = load_settings("settings.json");
    assert_eq!(s.auto_archive, AutoArchiveThreshold::SevenDays);
    assert_eq!(s.search_engine, SearchEngine::Kagi);
    assert_eq!(s.default_link_destination, LinkDestination::Space("A0000000-0000-0000-0000-000000000002".parse().unwrap()));
    assert_eq!(s.link_routes[1].match_style, LinkMatchStyle::Equals);
    assert_eq!(s.link_routes[1].destination, LinkDestination::LITTLE_WINDOW_IN_USE);
    assert_eq!(s.tab_sleep_after, TabSleepThreshold::OneHour);
    assert!(!s.tab_sleep_timer_enabled && s.show_toolbar && !s.new_tab_button_at_top);
    // The one switch from before two blocklists, off, turns both lists and personal filters off.
    assert!(!s.ad_away_enabled && !s.anudeep_enabled && !s.personal_filters_enabled);
    // figmaFile is no app this version knows.
    assert_eq!(s.new_document_apps.len(), 1);
    assert_eq!(s.new_document_apps["Default"], NewDocumentApp::GoogleDoc);
    assert_eq!(s.keep_active_sites.len(), 2);
    assert!(!s.keep_active_sites[0].includes_subdomains && s.keep_active_sites[1].includes_subdomains);
}

/// Cra's legacySettingsMigrate.
#[test]
fn legacy_settings_migrate() {
    let (legacy, _) = load_settings("settings-legacy.json");
    assert_eq!(legacy.default_link_destination, LinkDestination::MostRecentSpace, "Little Window off becomes the most recent space");
    assert!(!legacy.open_external_links_in_little_window());
    assert_eq!(legacy.link_routes.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["meet.google.com"]);
    assert!(legacy.new_tab_button_at_top, "the New Tab row goes back above Today once");
    assert!(legacy.show_toolbar, "Arc's toolbar preference wins over the 0.1.0 value");

    let (bad, _) = load_settings("settings-bad-routes.json");
    assert_eq!(bad.default_link_destination, LinkDestination::LITTLE_WINDOW_IN_USE);
    assert!(bad.link_routes.is_empty());
}

/// 90 days saves as 30 with autoArchiveDays beside it, so Cra 0.1.36 and older still read the file.
#[test]
fn long_archive_saves_for_older_cra() {
    let (s, _) = load_settings("settings-long-archive.json");
    assert_eq!(s.auto_archive, AutoArchiveThreshold::NinetyDays);
    assert_eq!(s.search_engine, SearchEngine::Bing);
    let saved: Value = serde_json::from_str(&to_cra_json(&s).unwrap()).unwrap();
    assert_eq!(saved["autoArchive"], "thirtyDays");
    assert_eq!(saved["autoArchiveDays"], 90);
    let unknown = decode(r#"{"autoArchive": "oneYear"}"#);
    assert_eq!(unknown.auto_archive, AutoArchiveThreshold::OneHundredEightyDays, "a newer value archives later, never sooner");
    assert_eq!(decode(r#"{"autoArchive": 3}"#).auto_archive, AutoArchiveThreshold::TwelveHours);
}

#[test]
fn decoding_never_reads_arc() {
    let s = decode(&read("input", "settings-empty.json"));
    assert!(!s.toolbar_default_migrated && !s.show_toolbar, "the decoder leaves the toolbar for the migration");
}

#[test]
fn unmarked_settings_take_arcs_toolbar_once() {
    for (arc, shown) in [(Some(true), true), (Some(false), false), (None, false)] {
        let mut s = decode(&read("input", "settings-legacy.json"));
        s.migrate_toolbar_default(|| arc);
        assert!(s.show_toolbar == shown && s.toolbar_default_migrated);
        s.migrate_toolbar_default(|| Some(!shown));
        assert_eq!(s.show_toolbar, shown, "a second launch keeps the migrated value");
    }
}

#[test]
fn marked_settings_never_ask_arc() {
    let mut s = decode(&read("input", "settings.json"));
    s.migrate_toolbar_default(|| panic!("Arc's preference was read"));
    assert!(s.show_toolbar);
    let mut fresh = AppSettings::default();
    fresh.migrate_toolbar_default(|| panic!("Arc's preference was read"));
    assert!(!fresh.show_toolbar, "a first launch starts with the toolbar off");
}

/// Cra's aCustomGroupColorAndTheRecentOnesSaveAsTheirDisplayP3Hex, the settings half.
#[test]
fn recent_group_colors() {
    let s = AppSettings { recent_group_colors: vec![GroupColor::Custom(0x12A5A8), GroupColor::Custom(0xA0B020)], ..Default::default() };
    let file = to_cra_json(&s).unwrap();
    let v: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(v["recentGroupColors"], serde_json::json!(["#12A5A8", "#A0B020"]));
    assert_eq!(decode(&file).recent_group_colors, s.recent_group_colors);
    let odd = decode(r##"{"recentGroupColors": ["#12A5A8", "chartreuse"], "folderCards": true}"##);
    assert!(odd.recent_group_colors == [GroupColor::Custom(0x12A5A8)] && odd.folder_cards);
    let wrong = decode(r#"{"recentGroupColors": 3, "folderCards": true}"#);
    assert!(wrong.recent_group_colors.is_empty() && wrong.folder_cards);
}

/// A key Cra reads strictly fails the whole file on a wrong type, as Cra's does; a lenient one
/// is skipped.
#[test]
fn strict_and_lenient_keys() {
    assert!(serde_json::from_str::<AppSettings>(r#"{"showStatusBar": "yes"}"#).is_err());
    assert!(serde_json::from_str::<AppSettings>(r#"{"showStatusBar": null}"#).unwrap().show_status_bar);
    let s = decode(r#"{"searchEngine": "altavista", "tabSleepAfter": "forever", "favoritesPerRow": 99}"#);
    assert_eq!((s.search_engine, s.tab_sleep_after, s.favorites_per_row), (SearchEngine::Google, TabSleepThreshold::FourHours, 8));
}

/// Every key a default settings.json holds, as Cra's `AppSettings` names its stored properties.
#[test]
fn keys_are_cras() {
    const CRA_KEYS: &str = "autoArchive searchEngine newTabsAtTop newTabButtonAtTop newTabButtonDefaultMigrated showStatusBar showToolbar toolbarDefaultMigrated toolbarShowsFullURL autoHideToolbar autoHideLittleWindowToolbar autoHidePeekToolbar hasSeenImportPrompt developerHosts disabledDefaultDeveloperHosts ignoreCacheHosts chromeEngine sidePanelHeaderAbove extensionPopupsAttachedToIcon defaultLinkDestination linkRoutes appLinks peekLinksToOtherSites peekInEveryTab peekExpandInSourceTab peekOnShiftClick littleWindowShortcutEverywhere littleWindowOnOptionCommandClick openLinksInForeground splitMorePanes splitGrid splitStacks splitStacksDefaultMigrated splitMiddleClickAddsPane groupCommandClickedLinks optionShiftClickOpensTabInGroup folderCards siteIconsOnFolders moreFolderIcons recentGroupColors switchTabsFromBehind tabHoverCard backgroundTabsBelowCurrent folderPreviews autoPictureInPicture autoPictureInPictureOnSpaceSwitch fullscreenVideosOwnSpace autoPictureInPictureSites adAwayEnabled anudeepEnabled customBlocklists disabledCustomBlocklists strictListsVersion personalFiltersEnabled hapticFeedbackOnReorder hapticFeedbackOnSpaceSwipe swipeBetweenSpaces warnBeforeQuitting powerSavingMode powerSavingOnBatteryOnly powerSavingLowBatteryOnly keepInMenuBar autoArchiveEnabled autoArchiveToast tabSleepTimerEnabled tabSleepAfter tabSleepOnMemoryPressure translateWithGoogle keepActiveSites httpsOnly fingerprintingProtection websiteAppearance soundEffects mediaLibraryEnabled mediaFolders mediaHidden littleWindowArchiveAfter restoreWindows startOnNewTab newTabOpens homeHiddenSites homePage shareThemeWithWebsites blockCookieBanners allowAppleEventsJavaScript pageTopWindowDrag boostsEnabled favoritePreviews recentPagesPreviews outlookMailPreviews outlookCalendarPreviews notionCalendarPreviews pullRequestPreviews favoriteLogoOutline liveCalendar calendarHoverPreview calendarTimeToNextMeeting calendarMeetingLink searchSuggestions commandBarCurrentSpaceOnly commandBarRecentRows commandBarRows commandBarScopeMigrated reopenClosedTabCurrentSpaceOnly reopenClosedTabKeepsSelection fadeUnloadedPinnedTabs fadeUnloadedTodayTabs resetPinnedTabsOnLaunch loadPinnedTabsOnLaunch showLoadedTabsInClosedFolders commandBarSiteColor editAddressInPlace suggestionsUnderToolbarAddress showReaderButton showSpaceHeader showSpaceHeaderOnSingleSpace sharedFavorites edgeToEdgeContent edgeToEdgeRoundedCorners pageMargin darkenWebsites translucentSidebar floatingSidebarOutline nowPlayingTint nowPlayingStyle sidebarPlayer sidebarDensity tabHeight tabTextSize narrowSidebar favoritesPerRow stretchLastFavoritesRow revealHiddenSidebarAtOnce libraryClickBesideCloses readerFont readerTextSize readerWidth readerTheme sidebarSide perfRecording perfHidesSiteNames tidyTabs tidyTabTitles tidyDownloads tidyGroupNames groupAutoColor groupEmoji fiveSecondPreviews askOnPage instantLinks chatGPTInCommandBar notifyMe downloadLocations newDocumentApps profileAutoArchive sendAnonymousData shareUsageStats crashReports askedToShare askedToStar";
    // Optional keys Cra leaves out while they hold nothing.
    const OPTIONAL: [&str; 5] = ["autoArchiveDays", "personalBlockFilters", "pausedFilterHosts", "favoriteBadgeOffHosts", "lightWebsites"];
    let v: Value = serde_json::to_value(AppSettings::default()).unwrap();
    let mut ours: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    let mut cra: Vec<&str> = CRA_KEYS.split(' ').collect();
    ours.sort();
    cra.sort();
    assert_eq!(ours, cra);
    assert_eq!(cra.len() + OPTIONAL.len(), 165);
}

#[test]
fn developer_mode_and_routes() {
    let mut s = AppSettings::default();
    assert!(s.is_developer_mode("http://localhost:3000/"), "local servers start in Developer Mode");
    s.toggle_developer_mode("http://localhost:3000/");
    assert!(!s.is_developer_mode("http://localhost:3000/"));
    assert!(s.disabled_default_developer_hosts.contains("localhost"));
    s.toggle_developer_mode("https://www.Example.com/a");
    assert!(s.is_developer_mode("https://example.com/b"));
    assert!(s.shows_bar_above(Some("https://example.com/")) && !s.shows_bar_above(None));

    assert_eq!(s.destination_for_external_url("https://meet.google.com/abc-def"), LinkDestination::MostRecentSpace);
    assert_eq!(s.destination_for_external_url("https://example.com/"), LinkDestination::LITTLE_WINDOW_IN_USE);
}

#[test]
fn strict_ad_blocking_upgrades_once() {
    let s = decode(r#"{"customBlocklists": ["https://easylist.to/easylist/easylist.txt", "https://easylist.to/easylist/easyprivacy.txt"]}"#);
    assert_eq!(s.strict_lists_version, 1);
    assert_eq!(s.custom_blocklists.len(), 5, "strict from before version 1 gets the page lists");
    let mut s = decode(r#"{"strictListsVersion": 1, "customBlocklists": ["https://example.com/mine.txt"]}"#);
    s.set_filter_list("https://example.com/mine.txt", false);
    assert_eq!(s.custom_filter_addresses(), ["https://example.com/mine.txt"], "a list of one's own is remembered while off");
}

#[test]
fn each_profile_has_its_own_search_engine() {
    use ebrowser_core::Id;
    let (work, home) = (Id::new(), Id::new());
    let mut s = AppSettings::default();
    assert_eq!(s.search_engine_for(Some(work)), SearchEngine::Google, "a profile without a pick follows Settings'");
    s.set_search_engine_for(work, Some(SearchEngine::Kagi));
    assert_eq!((s.search_engine_for(Some(work)), s.search_engine_for(None)), (SearchEngine::Kagi, SearchEngine::Google));
    // Default's pick reaches a profile that follows it, not one with its own.
    s.search_engine = SearchEngine::Bing;
    assert_eq!((s.search_engine_for(Some(work)), s.search_engine_for(Some(home))), (SearchEngine::Kagi, SearchEngine::Bing));
    assert_eq!((s.own_search_engine(work), s.own_search_engine(home)), (Some(SearchEngine::Kagi), None));
    // Kept in settings.json, and an unknown engine drops only itself.
    let mut v: Value = serde_json::to_value(&s).unwrap();
    v["profileSearchEngine"].as_object_mut().unwrap().insert("x".into(), Value::String("altavista".into()));
    let back: AppSettings = serde_json::from_value(v).unwrap();
    assert_eq!(back.search_engine_for(Some(work)), SearchEngine::Kagi);
    assert_eq!(back.profile_search_engine.len(), 1);
    s.set_search_engine_for(work, None);
    assert_eq!(s.search_engine_for(Some(work)), SearchEngine::Bing);
    assert!(serde_json::to_value(&s).unwrap().get("profileSearchEngine").is_none());

    use ebrowser_core::archive::AutoArchiveChoice;
    assert_eq!(s.own_auto_archive(work), None);
    s.set_auto_archive_for(AutoArchiveChoice::Never, Some(work), &[]);
    assert_eq!((s.own_auto_archive(work), s.auto_archive_for(Some(work))), (Some(AutoArchiveChoice::Never), AutoArchiveChoice::Never));
    s.follow_default_auto_archive(work);
    assert_eq!(s.auto_archive_for(Some(work)), s.auto_archive_for(None));
}
