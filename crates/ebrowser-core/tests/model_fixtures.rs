//! Port of Cra's `ModelFixtureTests`. `fixtures/cra/model/input` holds data-folder files, current
//! ones and the shapes older Cra versions wrote; `recorded` is what Cra saved after loading each.
//! A file that loads differently from its recording changes what people's sidebars turn into, and
//! a file this app writes differently from Cra can't be shared between the two.

use std::path::PathBuf;

use ebrowser_core::live_folder::LiveFolderSource;
use ebrowser_core::sidebar::{FolderSymbol, GroupColor, SidebarItem};
use ebrowser_core::{Id, SidebarDocument, to_cra_json};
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

fn id(s: &str) -> Id {
    s.parse().unwrap()
}

const SIDEBARS: [&str; 8] = [
    "sidebar.json",
    "sidebar-legacy.json",
    "sidebar-stacked-icon.json",
    "sidebar-auto-theme.json",
    "sidebar-plugin-folder.json",
    "sidebar-image-icon.json",
    "sidebar-folder-system-symbol.json",
    "sidebar-folder-emoji.json",
];

/// Cra's sidebarLoadsAsRecorded: the input loads as the recording does, and saving it and loading
/// it again changes nothing.
#[test]
fn sidebar_loads_as_recorded() {
    for name in SIDEBARS {
        let (loaded, recorded) = load::<SidebarDocument>(name);
        assert_eq!(loaded, recorded, "{name}");
        let again: SidebarDocument = serde_json::from_str(&to_cra_json(&loaded).unwrap()).unwrap();
        assert_eq!(again, loaded, "{name} round trip");
    }
}

/// Not in Cra: what this app writes is what Cra wrote, byte for byte. Only for recordings that
/// Foundation's encoder wrote: sidebar-image-icon.json was written by hand (`[]`, a final newline).
#[test]
fn sidebar_saves_as_cra_does() {
    for name in SIDEBARS.into_iter().filter(|n| *n != "sidebar-image-icon.json") {
        let recorded_text = read("recorded", name);
        let recorded: SidebarDocument = serde_json::from_str(&recorded_text).unwrap();
        assert_eq!(to_cra_json(&recorded).unwrap(), recorded_text, "{name}");
    }
}

fn saved_items(doc: &SidebarDocument) -> Vec<Value> {
    let v: Value = serde_json::from_str(&to_cra_json(doc).unwrap()).unwrap();
    v["items"].as_array().unwrap().clone()
}

/// A plugin's folder (Jira here) saves under `pluginFolder`, so an older Cra still opens the
/// sidebar; a migrated GitHub folder stays a GitHub one.
#[test]
fn plugin_folders_stay_readable_by_older_cra() {
    let (loaded, _) = load::<SidebarDocument>("sidebar-plugin-folder.json");
    let jira = id("D0000000-0000-0000-0000-0000000000A1");
    let github = id("D0000000-0000-0000-0000-000000000005");
    let items = saved_items(&loaded);
    let saved = |i: Id| items.iter().find(|v| v["id"] == i.to_string()).unwrap().clone();
    assert!(saved(jira).get("liveFolder").is_none());
    assert!(saved(jira).get("pluginFolder").is_some());
    assert_eq!(saved(github)["liveFolder"]["source"], "github");

    let reloaded: SidebarDocument = serde_json::from_str(&to_cra_json(&loaded).unwrap()).unwrap();
    let live = reloaded.item(jira).unwrap().live_folder.as_ref().unwrap();
    assert_eq!(live.source, LiveFolderSource::Plugin);
    assert_eq!(live.plugin.as_ref().unwrap()["id"], "cra.jira");
}

/// Arc's glyph, an SF Symbol and an emoji each have a key of their own.
#[test]
fn folder_icons_load() {
    let (loaded, _) = load::<SidebarDocument>("sidebar-folder-system-symbol.json");
    let folder = |n: u32| loaded.item(id(&format!("D0000000-0000-0000-0000-00000000000{n}"))).unwrap();
    assert_eq!(folder(1).folder_system_symbol.as_deref(), Some("house.fill"));
    assert_eq!(folder(2).folder_symbol, Some(FolderSymbol::Code));
    assert_eq!(folder(3).folder_system_symbol.as_deref(), Some("leaf.fill"));

    let (loaded, _) = load::<SidebarDocument>("sidebar-folder-emoji.json");
    let items = saved_items(&loaded);
    assert_eq!(items.iter().filter(|v| v.get("folderEmoji").is_some()).count(), 2, "saved only when set");
    assert_eq!(items.iter().filter(|v| v.get("folderIconReplaces").is_some()).count(), 2, "saved only when set");
}

/// A group's colour saves under a key of its own only when set, and one a newer app adds loads as
/// none, not as a file that can't be read.
#[test]
fn group_colors_stay_readable() {
    let (loaded, _) = load::<SidebarDocument>("sidebar.json");
    let reading = id("D0000000-0000-0000-0000-000000000002");
    assert_eq!(loaded.item(reading).unwrap().group_color, Some(GroupColor::Blue));
    let items = saved_items(&loaded);
    assert_eq!(items.iter().filter(|v| v.get("groupColor").is_some()).count(), 1);
    assert_eq!(items.iter().filter(|v| v.get("groupIconKey").is_some()).count(), 1);

    let (legacy, _) = load::<SidebarDocument>("sidebar-legacy.json");
    assert!(!legacy.items.is_empty() && legacy.items.iter().all(|i| i.group_color.is_none()));

    let newer = r#"{"id": "D0000000-0000-0000-0000-000000000002", "children": [], "isUnread": false, "createdAt": "2026-10-03T08:00:00Z", "data": {"folder": {}}, "groupColor": "teal"}"#;
    let item: SidebarItem = serde_json::from_str(newer).unwrap();
    assert!(item.is_folder() && item.group_color.is_none());

    let custom: SidebarItem = serde_json::from_str(&newer.replace("teal", "#12abEF")).unwrap();
    assert_eq!(custom.group_color, Some(GroupColor::Custom(0x12ABEF)));
}

/// A folder symbol this app doesn't know fails the whole file, as it does in Cra: an older Cra
/// that reads such a file sets it aside, and so must this one until it knows the symbol.
#[test]
fn unknown_folder_symbol_fails_the_file() {
    let text = read("input", "sidebar.json").replace(r#""folderSymbol": "code""#, r#""folderSymbol": "rocket""#);
    assert!(serde_json::from_str::<SidebarDocument>(&text).is_err());
}

#[test]
fn display_titles() {
    let mut tab = SidebarItem::new_tab("https://Example.com/a", "", None);
    assert_eq!(tab.display_title(), "Example.com");
    tab.note_page_title("Not found", true, false);
    assert_eq!(tab.display_title(), "Not found");
    assert_eq!(tab.tab().unwrap().saved_title, "", "an error page's title is never saved");
    tab.note_page_title("Page", false, false);
    assert_eq!(tab.display_title(), "Page");
    assert_eq!(SidebarItem::new_tab("about:blank", "", None).display_title(), "New Tab");
    assert_eq!(SidebarItem::new_split(None).display_title(), "Split View");
}

#[test]
fn fresh_sidebar_round_trips() {
    let doc = SidebarDocument::fresh();
    let again: SidebarDocument = serde_json::from_str(&to_cra_json(&doc).unwrap()).unwrap();
    assert_eq!(again, doc);
    assert_eq!(doc.children(doc.spaces[0].today_container_id).len(), 0);
}

/// Repair (run on every load) over each of Cra's sidebar files: no tab is lost, the result is
/// whole (a second repair has nothing to do), and it still reads back.
#[test]
fn repair_keeps_every_tab_of_cras_files_and_settles() {
    use ebrowser_core::sidebar::SidebarDocument;
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cra/model/input");
    let mut seen = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !name.starts_with("sidebar") {
            continue;
        }
        seen += 1;
        let mut doc: SidebarDocument = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let urls = |d: &SidebarDocument| {
            let mut u: Vec<String> = d.items.iter().filter_map(|i| i.tab()).map(|t| t.url.clone()).collect();
            u.sort();
            u.dedup();
            u
        };
        let before = urls(&doc);
        let r = doc.repair(None);
        assert_eq!(urls(&doc), before, "{name}: tabs changed");
        assert!(!doc.repair(None).changed, "{name}: a second repair changed it");
        let json = serde_json::to_vec(&doc).unwrap();
        let back: SidebarDocument = serde_json::from_slice(&json).unwrap();
        assert_eq!(back.items.len(), doc.items.len(), "{name}");
        eprintln!("{name}: changed={} copies={}", r.changed, r.favorite_copies.len());
    }
    assert_eq!(seen, 9);
}
