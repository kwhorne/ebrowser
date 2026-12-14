//! Import from Arc, after Cra's ArcImporter: Arc's spaces with their icons and themes, favorites,
//! pinned tabs and folders (what Arc has instead of bookmarks), Today and split views from
//! StorableSidebar.json, and archived tabs from StorableArchiveItems.json. The plan is read first,
//! so Settings can say what it found; `apply` then adds it to the sidebar as new spaces.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::{Map, Value};

use crate::archive::{ARCHIVE_KEPT, ArchiveReason, ArchivedItem};
use crate::sidebar::{ItemData, SidebarDocument, SidebarItem, SplitOrientation};
use crate::theme::{SpaceTheme, ThemeOverlay};
use crate::{Id, Timestamp};

/// Arc's folder under Application Support.
pub fn arc_support_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Arc")
}

/// Whether Arc's sidebar is on this Mac.
pub fn arc_is_available(dir: &Path) -> bool {
    dir.join("StorableSidebar.json").is_file()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedItem {
    pub custom_title: Option<String>,
    pub page_title: String,
    pub url: Option<String>,
    pub is_folder: bool,
    pub children: Vec<ImportedItem>,
    pub created_at: Timestamp,
    /// Arc's split view: `children` are its panes.
    pub split: Option<ImportedSplit>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportedSplit {
    pub orientation: SplitOrientation,
    pub width_factors: Vec<Option<f64>>,
    pub focus_index: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedSpace {
    pub title: String,
    pub emoji: String,
    pub symbol: Option<String>,
    pub theme: Option<SpaceTheme>,
    pub favorites: Vec<ImportedItem>,
    pub pinned: Vec<ImportedItem>,
    pub today: Vec<ImportedItem>,
    /// The Chromium profile the space was on, when not Default.
    pub profile: Option<ImportedProfile>,
}

/// One of Arc's Chromium profiles: its folder under `User Data` ("Profile 1") and the name Arc
/// shows (from Local State, else the folder).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedProfile {
    pub folder: String,
    pub name: String,
}

/// A space's `profile`: `{"custom": {"_0": {"directoryBasename": "Profile 1"}}}`; Default's is
/// `{"default": true}`. Only a plain "Profile <n>" folder is taken.
pub fn arc_profile_folder(profile: Option<&Value>) -> Option<String> {
    let folder = profile?.get("custom")?.get("_0")?.get("directoryBasename")?.as_str()?;
    (folder.starts_with("Profile ") && !folder.contains('/') && !folder.contains("..")).then(|| folder.to_string())
}

/// Local State's `profile.info_cache`: the name a Chromium browser shows for each profile folder.
pub fn chromium_profile_names(user_data: &Path) -> HashMap<String, String> {
    let Ok(bytes) = std::fs::read(user_data.join("Local State")) else { return HashMap::new() };
    let Ok(root) = serde_json::from_slice::<Value>(&bytes) else { return HashMap::new() };
    pairs_of(root.get("profile").and_then(|p| p.get("info_cache")))
        .into_iter()
        .filter_map(|(folder, v)| Some((folder, v.get("name")?.as_str()?.to_string())))
        .collect()
}

fn pairs_of(v: Option<&Value>) -> Vec<(String, &Value)> {
    v.and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| (k.clone(), v)).collect()).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq)]
pub struct ImportedArchiveEntry {
    pub custom_title: Option<String>,
    pub page_title: String,
    pub url: String,
    pub archived_at: Timestamp,
    pub reason: ArchiveReason,
    pub space_title: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportPlan {
    pub spaces: Vec<ImportedSpace>,
    pub archive: Vec<ImportedArchiveEntry>,
    /// Arc's Air Traffic Control, when its StorableLinkRouting.json was there.
    pub routing: Option<crate::link_routing::ImportedRouting>,
    /// Arc's space ids to their titles, for its routes.
    pub space_titles: HashMap<String, String>,
}

/// What a plan holds, for Settings to show before it is applied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlanCounts {
    pub spaces: usize,
    pub favorites: usize,
    pub pinned: usize,
    pub today: usize,
    pub archived: usize,
}

fn count_tabs(items: &[ImportedItem]) -> usize {
    items.iter().map(|i| if i.is_folder { count_tabs(&i.children) } else { 1 }).sum()
}

impl ImportPlan {
    pub fn counts(&self) -> PlanCounts {
        PlanCounts {
            spaces: self.spaces.len(),
            favorites: self.spaces.iter().map(|s| count_tabs(&s.favorites)).max().unwrap_or(0),
            pinned: self.spaces.iter().map(|s| count_tabs(&s.pinned)).sum(),
            today: self.spaces.iter().map(|s| count_tabs(&s.today)).sum(),
            archived: self.archive.len(),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ImportError {
    NotFound,
    Unreadable,
    /// Nothing of `0` (a browser's name) was found.
    NotFoundIn(String),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportError::NotFound => f.write_str("Arc data was not found on this Mac."),
            ImportError::Unreadable => f.write_str("Could not read Arc's sidebar."),
            ImportError::NotFoundIn(name) => write!(f, "Nothing to import was found in {name}."),
        }
    }
}

/// Cra's ImportedAddress: blank pages, new tab pages and addresses that only work in the source
/// browser (blob:, place:) stay behind.
pub fn keeps_address(url: &str) -> bool {
    let u = url.trim().to_lowercase();
    if u.is_empty() || u == "about:blank" || u.starts_with("about:blank#") || u == "about:newtab" || u == "about:home" {
        return false;
    }
    if u.starts_with("blob:") || u.starts_with("place:") || u.starts_with("cra:") {
        return false;
    }
    let Some(at) = u.find("://") else { return true };
    if ["http", "https"].contains(&&u[..at]) {
        return true;
    }
    let rest = &u[at + 3..];
    let host: String = rest.chars().take_while(|c| !"/?#".contains(*c)).collect();
    !(["newtab", "startpage", "startpageshared"].contains(&host.as_str()) || rest.starts_with("vivaldi-webui/startpage"))
}

/// Seconds since 2001-01-01 (Foundation's reference date), as Arc writes dates.
fn ref_date(v: Option<&Value>) -> Timestamp {
    const REFERENCE: i64 = 978_307_200;
    match v.and_then(Value::as_f64) {
        Some(s) if s.is_finite() => (s as i64)
            .checked_add(REFERENCE)
            .and_then(|t| DateTime::<Utc>::from_timestamp(t, 0))
            .map(Timestamp::from)
            .unwrap_or_else(Timestamp::now),
        Some(_) => Timestamp::now(),
        None => Timestamp::now(),
    }
}

/// Arc stores ordered dictionaries as `[id, object, id, object…]`.
fn pairs(list: Option<&Value>) -> Vec<(String, &Map<String, Value>)> {
    let Some(arr) = list.and_then(Value::as_array) else { return Vec::new() };
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < arr.len() {
        if let (Some(id), Some(obj)) = (arr[i].as_str(), arr[i + 1].as_object()) {
            out.push((id.to_string(), obj));
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn obj(v: Option<&Value>) -> Option<&Map<String, Value>> {
    v.and_then(Value::as_object)
}

fn string(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_string)
}

fn child_ids(item: &Map<String, Value>) -> Vec<String> {
    item.get("childrenIds").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

struct Converter<'a> {
    items: HashMap<String, &'a Map<String, Value>>,
    /// The items being converted on the way down: one met again is a loop in Arc's file.
    path: std::cell::RefCell<HashSet<String>>,
}

impl Converter<'_> {
    fn convert(&self, id: &str) -> Option<ImportedItem> {
        if !self.path.borrow_mut().insert(id.to_string()) {
            return None;
        }
        let out = self.convert_item(id);
        self.path.borrow_mut().remove(id);
        out
    }

    fn convert_item(&self, id: &str) -> Option<ImportedItem> {
        let it = self.items.get(id)?;
        let data = obj(it.get("data"))?;
        let custom = string(it.get("title"));
        let created = ref_date(it.get("createdAt"));
        let children = child_ids(it);
        if let Some(tab) = obj(data.get("tab")) {
            let url = string(tab.get("savedURL")).filter(|u| keeps_address(u))?;
            return Some(ImportedItem {
                custom_title: custom,
                page_title: string(tab.get("savedTitle")).unwrap_or_default(),
                url: Some(url),
                is_folder: false,
                children: Vec::new(),
                created_at: created,
                split: None,
            });
        }
        if data.contains_key("list") {
            return Some(ImportedItem {
                page_title: custom.clone().unwrap_or_else(|| "Folder".into()),
                custom_title: custom,
                url: None,
                is_folder: true,
                children: children.iter().filter_map(|c| self.convert(c)).collect(),
                created_at: created,
                split: None,
            });
        }
        if data.contains_key("splitView") || data.contains_key("tabGroup") {
            // A split with one pane left is that tab; one with none is left out.
            let panes: Vec<(String, ImportedItem)> = children.iter().filter_map(|c| self.convert(c).map(|i| (c.clone(), i))).collect();
            if panes.len() < 2 {
                return panes.into_iter().next().map(|p| p.1);
            }
            let mut split = ImportedSplit { width_factors: vec![None; panes.len()], ..Default::default() };
            if let Some(sv) = obj(data.get("splitView")) {
                if sv.get("layoutOrientation").and_then(Value::as_str) == Some("vertical") {
                    split.orientation = SplitOrientation::Vertical;
                }
                let factors = sv.get("itemWidthFactors").and_then(Value::as_array).cloned().unwrap_or_default();
                let mut i = 0;
                while i + 1 < factors.len() {
                    if let (Some(pid), Some(f)) = (factors[i].as_str(), factors[i + 1].as_f64())
                        && let Some(at) = panes.iter().position(|p| p.0 == pid) {
                            split.width_factors[at] = Some(f);
                        }
                    i += 2;
                }
                split.focus_index = sv.get("focusItemID").and_then(Value::as_str).and_then(|f| panes.iter().position(|p| p.0 == f));
            }
            return Some(ImportedItem {
                custom_title: custom,
                page_title: "Split View".into(),
                url: None,
                is_folder: true,
                children: panes.into_iter().map(|p| p.1).collect(),
                created_at: created,
                split: Some(split),
            });
        }
        None
    }

    fn list(&self, container: Option<&String>) -> Vec<ImportedItem> {
        container.and_then(|c| self.items.get(c)).map(|c| child_ids(c).iter().filter_map(|id| self.convert(id)).collect()).unwrap_or_default()
    }
}

/// Reads Arc's folder: StorableSidebar.json, and StorableArchiveItems.json when it is there.
pub fn arc_plan_from(dir: &Path) -> Result<ImportPlan, ImportError> {
    let sidebar = std::fs::read(dir.join("StorableSidebar.json")).map_err(|_| ImportError::NotFound)?;
    let archive = std::fs::read(dir.join("StorableArchiveItems.json")).ok();
    let mut plan = arc_plan(&sidebar, archive.as_deref())?;
    let names = chromium_profile_names(&dir.join("User Data"));
    for sp in &mut plan.spaces {
        if let Some(p) = &mut sp.profile
            && let Some(name) = names.get(&p.folder).and_then(|n| crate::profiles::cleaned(n))
        {
            p.name = name;
        }
    }
    plan.routing = std::fs::read(dir.join("StorableLinkRouting.json")).ok().and_then(|j| crate::link_routing::arc_routing(&j, &plan.space_titles));
    Ok(plan)
}

/// The plan from a StorableSidebar.json's contents and a StorableArchiveItems.json's.
pub fn arc_plan(sidebar: &[u8], archive: Option<&[u8]>) -> Result<ImportPlan, ImportError> {
    let root: Value = serde_json::from_slice(sidebar).map_err(|_| ImportError::Unreadable)?;
    let containers = root.get("sidebar").and_then(|s| s.get("containers")).and_then(Value::as_array).ok_or(ImportError::Unreadable)?;
    let mut plan = ImportPlan::default();
    // An older spaces container can sit ahead of the real one: the one with the most items wins.
    let mut main: Option<&Map<String, Value>> = None;
    for c in containers.iter().filter_map(Value::as_object).filter(|c| c.contains_key("spaces")) {
        if main.is_none_or(|m| pairs(c.get("items")).len() > pairs(m.get("items")).len()) {
            main = Some(c);
        }
    }
    let Some(main) = main else { return Ok(plan) };
    // A damaged file can list an id twice: the later entry wins, as when Arc decodes it.
    let items: HashMap<String, &Map<String, Value>> = pairs(main.get("items")).into_iter().collect();
    let conv = Converter { items, path: Default::default() };

    // Favorites (topApps): one container per profile, shared by that profile's spaces.
    let mut favorites_by_profile: Vec<(Value, Vec<ImportedItem>)> = Vec::new();
    let mut all_favorites: Vec<ImportedItem> = Vec::new();
    let mut ids: Vec<&String> = conv.items.keys().collect();
    ids.sort();
    for id in ids {
        let it = conv.items[id];
        let Some(top) = obj(it.get("data")).and_then(|d| obj(d.get("itemContainer"))).and_then(|c| obj(c.get("containerType"))).and_then(|t| obj(t.get("topApps"))) else {
            continue;
        };
        let favs: Vec<ImportedItem> = child_ids(it).iter().filter_map(|c| conv.convert(c)).collect();
        all_favorites.extend(favs.iter().cloned());
        if let Some(profile) = top.get("_0") {
            favorites_by_profile.push((profile.clone(), favs));
        }
    }

    let mut space_titles: HashMap<String, String> = HashMap::new();
    for (sid, space) in pairs(main.get("spaces")) {
        let title = string(space.get("title")).unwrap_or_else(|| "Space".into());
        space_titles.insert(sid.clone(), title.clone());
        plan.space_titles.insert(sid.clone(), title.clone());
        let icon = space_icon(obj(space.get("customInfo")).and_then(|c| obj(c.get("iconType"))));
        let (mut pinned_id, mut today_id) = (None, None);
        if let Some(ids) = space.get("containerIDs").and_then(Value::as_array) {
            let mut i = 0;
            while i + 1 < ids.len() {
                if let (Some(k), Some(v)) = (ids[i].as_str(), ids[i + 1].as_str()) {
                    match k {
                        "pinned" => pinned_id = Some(v.to_string()),
                        "unpinned" => today_id = Some(v.to_string()),
                        _ => {}
                    }
                }
                i += 2;
            }
        }
        let profile = space.get("profile");
        let favorites = favorites_by_profile.iter().find(|(p, _)| Some(p) == profile).map(|(_, f)| f.clone()).unwrap_or_else(|| all_favorites.clone());
        plan.spaces.push(ImportedSpace {
            title,
            emoji: icon.0,
            symbol: icon.1,
            // Without a theme a space is Arc's default dark purple.
            theme: arc_theme(space),
            favorites,
            pinned: conv.list(pinned_id.as_ref()),
            today: conv.list(today_id.as_ref()),
            profile: arc_profile_folder(profile).map(|folder| ImportedProfile { name: folder.clone(), folder }),
        });
    }

    if let Some(Ok(aroot)) = archive.map(serde_json::from_slice::<Value>) {
        for e in aroot.get("items").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object) {
            let Some(si) = obj(e.get("sidebarItem")) else { continue };
            let Some(tab) = obj(si.get("data")).and_then(|d| obj(d.get("tab"))) else { continue };
            let Some(url) = string(tab.get("savedURL")).filter(|u| keeps_address(u)) else { continue };
            let reason = if e.get("reason").and_then(Value::as_str) == Some("auto") { ArchiveReason::Auto } else { ArchiveReason::Manual };
            let space_title = obj(e.get("source")).and_then(|s| obj(s.get("space"))).and_then(|s| s.get("_0")).and_then(Value::as_str).and_then(|id| space_titles.get(id).cloned());
            plan.archive.push(ImportedArchiveEntry {
                custom_title: string(si.get("title")),
                page_title: string(tab.get("savedTitle")).unwrap_or_default(),
                url,
                archived_at: ref_date(e.get("archivedAt")),
                reason,
                space_title,
            });
        }
        plan.archive.sort_by_key(|a| std::cmp::Reverse(a.archived_at));
        plan.archive.truncate(1500);
    }
    Ok(plan)
}

// MARK: - Space icons and themes

/// Arc's icon tab names to SF Symbols (Cra's ArcSpaceIcon.picker).
pub(crate) const ARC_ICONS: &[(&str, &str)] = &[
    ("star", "star.fill"), ("bookmark", "bookmark.fill"), ("heart", "heart.fill"), ("flag", "flag.fill"),
    ("flash", "bolt.fill"), ("triangle", "triangle.fill"), ("medical", "asterisk"), ("notifications", "bell.fill"),
    ("bulb", "lightbulb.fill"), ("shapes", "triangle.circle.fill"), ("grid", "square.grid.2x2.fill"),
    ("apps", "circle.grid.3x3.fill"), ("layers", "square.stack.3d.up.fill"), ("server", "cylinder.split.1x2.fill"),
    ("albums", "archivebox.fill"), ("copy", "square.on.square.fill"), ("folder", "folder.fill"),
    ("fileTrayFull", "tray.full.fill"), ("calendar", "calendar"), ("mail", "envelope.fill"),
    ("checkbox", "checkmark.square.fill"), ("document", "doc.fill"), ("book", "book.fill"),
    ("chatBubbleEllipses", "ellipsis.bubble.fill"), ("people", "person.2.fill"), ("terminal", "apple.terminal.fill"),
    ("construction", "wrench.and.screwdriver.fill"), ("square", "square.fill"), ("egg", "oval.portrait.fill"),
    ("ellipse", "circle.fill"), ("moon", "moon.fill"), ("sunny", "sun.max.fill"), ("planet", "globe.americas.fill"),
    ("leaf", "leaf.fill"), ("cloud", "cloud.fill"), ("paw", "pawprint.fill"), ("bag", "basket.fill"),
    ("gift", "gift.fill"), ("bed", "bed.double.fill"), ("restaurant", "fork.knife"), ("barbell", "dumbbell.fill"),
    ("airplane", "airplane"), ("musicalNote", "music.note"), ("colorPallete", "paintpalette.fill"),
    ("video", "video.fill"), ("bandage", "bandage.fill"), ("code", "chevron.left.forwardslash.chevron.right"),
    ("baseball", "baseball.fill"), ("cloudOutline", "cloud"), ("map", "map.fill"), ("bonfire", "flame.fill"),
    ("pizza", "birthday.cake.fill"), ("skull", "theatermasks.fill"), ("receipt", "scroll.fill"),
    ("thumbsUp", "hand.thumbsup.fill"), ("train", "tram.fill"), ("rss", "dot.radiowaves.up.forward"),
    ("search", "magnifyingglass"),
];

/// (emoji, symbol): an emoji, an icon-tab glyph, or nothing (a dot).
fn space_icon(icon: Option<&Map<String, Value>>) -> (String, Option<String>) {
    let Some(icon) = icon else { return (String::new(), None) };
    if let Some(e) = icon.get("emoji_v2").and_then(Value::as_str) {
        return (e.to_string(), None);
    }
    if let Some(c) = icon.get("emoji").and_then(Value::as_u64).and_then(|c| u32::try_from(c).ok()).and_then(char::from_u32) {
        return (c.to_string(), None);
    }
    if let Some(s) = icon.get("icon").and_then(Value::as_str).and_then(|n| ARC_ICONS.iter().find(|(a, _)| *a == n)) {
        return (String::new(), Some(s.1.to_string()));
    }
    if let Some(s) = icon.get("symbol").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        return (String::new(), Some(s.to_string()));
    }
    ("🗂️".into(), None)
}

fn comp(c: &Map<String, Value>, k: &str) -> f64 {
    c.get(k).and_then(Value::as_f64).unwrap_or(0.0).clamp(0.0, 1.0)
}

fn hex3(r: f64, g: f64, b: f64) -> String {
    format!("#{:02X}{:02X}{:02X}", (r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8)
}

fn hex_of(c: &Map<String, Value>) -> String {
    hex3(comp(c, "red"), comp(c, "green"), comp(c, "blue"))
}

fn overlay(mods: Option<&Map<String, Value>>) -> ThemeOverlay {
    mods.and_then(|m| m.get("overlay")).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or(ThemeOverlay::Grain)
}

fn solid_theme(hex: &str, intensity: f64, noise: f64, appearance: &str) -> SpaceTheme {
    let mut t = SpaceTheme::new(&[hex, hex], intensity, noise, appearance);
    t.accent = Some(hex.to_string());
    t.solid = true;
    t
}

/// Cra's ArcThemeImport.theme(from:): Arc's windowTheme as a space theme.
pub fn arc_theme(space: &Map<String, Value>) -> Option<SpaceTheme> {
    let wt = obj(space.get("customInfo")).and_then(|c| obj(c.get("windowTheme")))?;
    let bg = obj(wt.get("background"))?;
    if let Some(ab) = obj(bg.get("appearanceBased")) {
        let light = obj(ab.get("light")).and_then(|v| theme_variant(v, "light", wt));
        let dark = obj(ab.get("dark")).and_then(|v| theme_variant(v, "dark", wt));
        return match (light, dark) {
            (Some(l), Some(d)) => {
                let mut t = SpaceTheme::auto(&l, &d);
                t.set_texture(if l.texture() != ThemeOverlay::Grain { l.texture() } else { d.texture() });
                Some(t)
            }
            (l, d) => d.or(l),
        };
    }
    let single = obj(bg.get("single")).and_then(|s| obj(s.get("_0")))?;
    let mut t = theme_variant(single, "auto", wt)?;
    // A `single` theme never follows macOS in Arc: it takes the side its colours suit.
    if t.follows_system() {
        let dark = t.colors.first().and_then(|c| crate::palette::hex::luminance(c)).is_some_and(|l| l < 0.5);
        t.appearance = if dark { "dark".into() } else { "light".into() };
    }
    Some(t)
}

fn theme_variant(v: &Map<String, Value>, appearance: &str, wt: &Map<String, Value>) -> Option<SpaceTheme> {
    let appearance = v.get("contentOverBackgroundAppearance").and_then(Value::as_str).unwrap_or(appearance).to_string();
    let vibrant = v.get("isVibrant").and_then(Value::as_bool).unwrap_or(false);
    let c0 = obj(v.get("style")).and_then(|s| obj(s.get("color"))).and_then(|c| obj(c.get("_0")));
    if let Some(s) = c0.and_then(|c| obj(c.get("blendedSingleColor"))).and_then(|s| obj(s.get("_0")))
        && let Some(c) = obj(s.get("color")) {
            let mods = obj(s.get("modifiers"));
            let mut t = solid_theme(
                &hex_of(c),
                mods.and_then(|m| m.get("intensityFactor")).and_then(Value::as_f64).unwrap_or(1.0),
                mods.and_then(|m| m.get("noiseFactor")).and_then(Value::as_f64).unwrap_or(0.0),
                &appearance,
            );
            t.set_texture(overlay(mods));
            return Some(t);
        }
    let g = c0.and_then(|c| obj(c.get("blendedGradient"))).and_then(|g| obj(g.get("_0")));
    let base: Vec<&Map<String, Value>> = g.and_then(|g| g.get("baseColors")).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_object).collect()).unwrap_or_default();
    let Some(g) = g.filter(|_| !base.is_empty()) else {
        let mid = obj(wt.get("primaryColorPalette")).and_then(|p| obj(p.get("midTone")))?;
        return Some(solid_theme(&hex_of(mid), 1.0, 0.0, &appearance));
    };
    let overlays: Vec<&Map<String, Value>> = g.get("overlayColors").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_object).collect()).unwrap_or_default();
    let rgb = |c: &Map<String, Value>| (comp(c, "red"), comp(c, "green"), comp(c, "blue"));
    let mix = |a: (f64, f64, f64), b: (f64, f64, f64), t: f64| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t);
    let last = base.len() - 1;
    // Arc blends an overlay gradient onto the base gradient: both baked into two stops.
    let stop = |i: usize| {
        let b = rgb(base[i.min(last)]);
        let other = rgb(base[(if i == 0 { 1 } else { 0 }).min(last)]);
        let mut c = if i == 0 { mix(b, other, 0.1) } else { b };
        if let Some(o) = overlays.get(i) {
            c = mix(c, rgb(o), comp(o, "alpha") * 0.85);
        }
        hex3(c.0, c.1, c.2)
    };
    let mut colors = vec![stop(0), stop(1)];
    let mods = obj(g.get("modifiers"));
    let mut intensity = mods.and_then(|m| m.get("intensityFactor")).and_then(Value::as_f64).unwrap_or(0.5);
    if vibrant && appearance != "dark" {
        let (b0, b1) = (rgb(base[0]), rgb(base[1.min(last)]));
        let end = overlays.iter().rev().find(|o| comp(o, "alpha") > 0.0).map(|o| rgb(o)).unwrap_or(b1);
        let white = (1.0, 1.0, 1.0);
        let top = mix(mix(b0, b1, 0.15), white, 0.30);
        let bottom = mix(mix(b0, end, 0.30), white, 0.20);
        colors = vec![hex3(top.0, top.1, top.2), hex3(bottom.0, bottom.1, bottom.2)];
    }
    let accent = hex_of(base[0]);
    if appearance == "dark" && !vibrant {
        // Arc's dark themes show ~27 % of the colour over #2B2632.
        colors = colors
            .iter()
            .map(|c| {
                let k = crate::palette::hex::components(c).unwrap_or(crate::palette::Rgba::new(0.0, 0.0, 0.0, 1.0));
                let ch = |v: f64, base: f64| ((v * 255.0 * 0.27 + base).round()).min(255.0) as u8;
                format!("#{:02X}{:02X}{:02X}", ch(k.r, 43.0), ch(k.g, 38.0), ch(k.b, 50.0))
            })
            .collect();
        intensity = 1.0;
    }
    let refs: Vec<&str> = colors.iter().map(String::as_str).collect();
    let mut t = SpaceTheme::new(&refs, intensity, mods.and_then(|m| m.get("noiseFactor")).and_then(Value::as_f64).unwrap_or(0.15), &appearance);
    t.vibrant = vibrant;
    t.accent = Some(accent);
    t.set_texture(overlay(mods));
    Some(t)
}

// MARK: - Applying

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportResult {
    pub spaces: usize,
    pub tabs: usize,
    pub folders: usize,
    pub archived: usize,
    /// The spaces made, by Arc's title lowercased.
    pub spaces_by_title: HashMap<String, Id>,
    /// Each source profile folder whose spaces came in, and the profile they went on (None:
    /// Default). Default's folder is always there.
    pub profiles_by_folder: HashMap<String, Option<Id>>,
    /// Profiles made for the import.
    pub profiles_made: usize,
}

impl ImportResult {
    /// The profile what Arc kept in `folder` goes on: the one its spaces went on, else Default.
    pub fn profile_for_folder(&self, folder: &str) -> Option<Id> {
        self.profiles_by_folder.get(folder).copied().flatten()
    }
}

impl ImportResult {
    /// The space Arc called `title`: the one made for it, else one already called that.
    pub fn space_called(&self, doc: &SidebarDocument, title: &str) -> Option<Id> {
        let t = title.to_lowercase();
        self.spaces_by_title.get(&t).copied().or_else(|| doc.spaces.iter().find(|s| s.title.to_lowercase() == t).map(|s| s.id))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ImportChoice {
    pub today: bool,
    pub archive: bool,
}

/// Adds the plan to the sidebar: each Arc space as a new space ("Home 2" when "Home" is taken),
/// with its favorites, pinned tabs and folders, and Today when `choice.today`. A folder already
/// there by name takes the tabs; an address already in a list is not added twice.
pub fn apply(doc: &mut SidebarDocument, archive: &mut crate::archive::Archive, plan: &ImportPlan, choice: ImportChoice, now: Timestamp) -> ImportResult {
    let mut result = ImportResult::default();
    let mut imported: HashMap<String, Id> = HashMap::new();
    result.profiles_by_folder.insert("Default".into(), None);
    for sp in &plan.spaces {
        let title = free_title(doc, &sp.title);
        let space = doc.create_space(&title, &sp.emoji, sp.theme.clone(), now);
        if let Some(s) = doc.space_mut(space) {
            s.symbol = sp.symbol.clone();
        }
        imported.entry(sp.title.to_lowercase()).or_insert(space);
        result.spaces_by_title.entry(sp.title.to_lowercase()).or_insert(space);
        // A source profile's spaces go on the profile of its name, made when there's none (Cra).
        if let Some(source) = &sp.profile {
            let profile = match result.profiles_by_folder.get(&source.folder) {
                Some(p) => *p,
                None => {
                    let found = doc.profile_list().iter().find(|p| p.name.eq_ignore_ascii_case(&source.name)).map(|p| p.id);
                    let p = found.or_else(|| {
                        let made = doc.create_profile(&source.name);
                        result.profiles_made += usize::from(made.is_some());
                        made
                    });
                    result.profiles_by_folder.insert(source.folder.clone(), p);
                    p
                }
            };
            if let Some(p) = profile {
                doc.set_space_profile(space, Some(p));
            }
        }
        result.spaces += 1;
        let Some(s) = doc.space(space).cloned() else { continue };
        insert(doc, &sp.favorites, s.favorites_container_id, true, now, &mut result);
        insert(doc, &sp.pinned, s.pinned_container_id, true, now, &mut result);
        if choice.today {
            insert(doc, &sp.today, s.today_container_id, false, now, &mut result);
        }
    }
    if choice.archive {
        let known: HashSet<String> = archive.iter().filter_map(|a| a.item.tab().map(|t| t.url.clone())).collect();
        let mut added = Vec::new();
        for e in plan.archive.iter().filter(|e| !known.contains(&e.url)) {
            let mut item = SidebarItem::new_tab(&e.url, &e.page_title, None);
            item.title = e.custom_title.clone();
            let space = e.space_title.as_ref().and_then(|t| imported.get(&t.to_lowercase()).copied());
            added.push(ArchivedItem {
                archived_at: e.archived_at,
                reason: e.reason,
                source_space_id: space,
                was_pinned: false,
                item,
                from_little_window: None,
                source_folder_id: None,
                source_index: None,
                source_profile: None,
            });
            result.archived += 1;
        }
        archive.extend(added);
        archive.make_contiguous().sort_by_key(|a| std::cmp::Reverse(a.archived_at));
        archive.truncate(ARCHIVE_KEPT);
    }
    result
}

/// "Home", or "Home 2" when a space is called that already.
fn free_title(doc: &SidebarDocument, title: &str) -> String {
    let taken: HashSet<String> = doc.spaces.iter().map(|s| s.title.to_lowercase()).collect();
    if !taken.contains(&title.to_lowercase()) {
        return title.to_string();
    }
    let mut n = 2;
    while taken.contains(&format!("{title} {n}").to_lowercase()) {
        n += 1;
    }
    format!("{title} {n}")
}

fn urls_under(doc: &SidebarDocument, container: Id) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut seen = HashSet::new();
    let mut stack = vec![container];
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if let Some(item) = doc.item(id) {
            if let Some(t) = item.tab() {
                out.insert(t.url.clone());
                out.insert(t.saved_url.clone());
            }
            stack.extend(item.children.iter().copied());
        }
    }
    out
}

fn insert(doc: &mut SidebarDocument, items: &[ImportedItem], parent: Id, pinned: bool, now: Timestamp, result: &mut ImportResult) {
    let mut skip = urls_under(doc, parent);
    for it in items {
        if let Some(layout) = &it.split {
            let mut panes: Vec<(Id, usize)> = Vec::new();
            for (i, pane) in it.children.iter().enumerate() {
                let Some(url) = pane.url.as_ref().filter(|u| !skip.contains(*u)) else { continue };
                skip.insert(url.clone());
                panes.push((insert_tab(doc, pane, parent, pinned, now, result), i));
            }
            if panes.len() < 2 {
                continue;
            }
            let ids: Vec<Id> = panes.iter().map(|p| p.0).collect();
            let Some(split) = doc.create_split(&ids, None, true, ids.len().max(crate::split::pane_limit(true)), now) else { continue };
            if it.custom_title.is_some()
                && let Some(s) = doc.item_mut(split) {
                    s.title = it.custom_title.clone();
                }
            if let Some(SidebarItem { data: ItemData::Split(data), .. }) = doc.item_mut(split) {
                data.orientation = layout.orientation;
                data.width_factors = panes.iter().filter_map(|(id, i)| layout.width_factors.get(*i).copied().flatten().map(|f| (*id, f))).collect::<BTreeMap<_, _>>();
                if let Some(f) = layout.focus_index {
                    data.focus_tab_id = panes.iter().find(|p| p.1 == f).map(|p| p.0);
                }
            }
        } else if it.is_folder {
            let name = it.custom_title.clone().unwrap_or_else(|| it.page_title.clone());
            let existing = doc.children(parent).into_iter().find(|c| c.is_folder() && c.title.as_deref().unwrap_or("") == name).map(|c| c.id);
            let folder = match existing {
                Some(f) => f,
                None => {
                    // Closed, as folders start.
                    let Some(f) = doc.create_folder(&name, parent, None) else { continue };
                    result.folders += 1;
                    f
                }
            };
            insert(doc, &it.children, folder, pinned, now, result);
        } else if let Some(url) = it.url.as_ref().filter(|u| !skip.contains(*u)) {
            skip.insert(url.clone());
            insert_tab(doc, it, parent, pinned, now, result);
        }
    }
}

fn insert_tab(doc: &mut SidebarDocument, it: &ImportedItem, parent: Id, pinned: bool, now: Timestamp, result: &mut ImportResult) -> Id {
    let mut tab = SidebarItem::new_tab(it.url.as_deref().unwrap_or(""), &it.page_title, Some(parent));
    tab.title = it.custom_title.clone();
    tab.created_at = it.created_at;
    if let Some(t) = tab.tab_mut() {
        t.time_last_active_at = Some(if pinned { it.created_at } else { now });
    }
    let id = tab.id;
    if let Some(p) = doc.item_mut(parent) {
        p.children.push(id);
    }
    doc.push_item(tab);
    result.tabs += 1;
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/cra/arc")
    }

    #[test]
    fn leaves_blank_and_browser_only_addresses() {
        assert!(keeps_address("https://example.com/"));
        assert!(keeps_address("file:///Users/me/a.pdf"));
        assert!(!keeps_address("about:blank"));
        assert!(!keeps_address("blob:https://example.com/x"));
        assert!(!keeps_address("chrome://newtab/"));
        assert!(keeps_address("chrome://settings/"));
    }

    #[test]
    fn reads_arcs_spaces_favorites_folders_and_splits() {
        let plan = arc_plan_from(&fixture()).unwrap();
        let titles: Vec<&str> = plan.spaces.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Home", "Work"]);
        let home = &plan.spaces[0];
        assert_eq!(home.emoji, "🏠");
        assert!(home.pinned.iter().any(|i| i.is_folder && i.split.is_none() && i.children.len() == 2), "{:?}", home.pinned);
        assert_eq!(home.today.len(), 3);
        let work = &plan.spaces[1];
        assert_eq!(work.emoji, "💼");
        let split = work.today.iter().find_map(|i| i.split.as_ref()).expect("Work's split view");
        assert_eq!(split.width_factors, [Some(0.3835), Some(0.6165)]);
        assert_eq!(split.focus_index, Some(1));
        assert!(!plan.spaces[0].favorites.is_empty());
        let c = plan.counts();
        assert_eq!((c.spaces, c.archived), (2, 2), "{c:?}");
    }

    #[test]
    fn applies_a_plan_as_new_spaces() {
        let plan = arc_plan_from(&fixture()).unwrap();
        let mut doc = SidebarDocument::fresh();
        let first = doc.spaces[0].title.clone();
        let mut archive = crate::archive::Archive::new();
        let now = Timestamp::now();
        let r = apply(&mut doc, &mut archive, &plan, ImportChoice { today: true, archive: true }, now);
        assert_eq!(r.spaces, 2);
        assert_eq!(doc.spaces.len(), 3);
        assert_eq!(doc.spaces[0].title, first);
        assert_eq!(r.archived, 2);
        assert!(doc.items.iter().any(|i| i.is_split()));
        // Twice: new spaces with free names, the archive not doubled.
        let again = apply(&mut doc, &mut archive, &plan, ImportChoice { today: false, archive: true }, now);
        assert_eq!(again.archived, 0);
        assert!(doc.spaces.iter().any(|s| s.title == "Home 2"));
    }

    #[test]
    fn spaces_keep_their_arc_profile() {
        let custom = serde_json::json!({"custom": {"_0": {"directoryBasename": "Profile 1"}}});
        assert_eq!(arc_profile_folder(Some(&custom)).as_deref(), Some("Profile 1"));
        assert_eq!(arc_profile_folder(Some(&serde_json::json!({"default": true}))), None);
        let sneaky = serde_json::json!({"custom": {"_0": {"directoryBasename": "Profile 1/../../x"}}});
        assert_eq!(arc_profile_folder(Some(&sneaky)), None);

        let mut plan = arc_plan_from(&fixture()).unwrap();
        plan.spaces[1].profile = Some(ImportedProfile { folder: "Profile 1".into(), name: "Work".into() });
        let mut doc = SidebarDocument::fresh();
        let mut archive = crate::archive::Archive::new();
        let r = apply(&mut doc, &mut archive, &plan, ImportChoice { today: false, archive: false }, Timestamp::now());
        assert_eq!(r.profiles_made, 1);
        let work_profile = r.profile_for_folder("Profile 1");
        assert!(work_profile.is_some());
        assert_eq!(r.profile_for_folder("Default"), None);
        assert_eq!(r.profile_for_folder("Profile 9"), None, "a folder no space came from goes on Default");
        let work = r.spaces_by_title["work"];
        let home = r.spaces_by_title["home"];
        assert_eq!(doc.profile_of_space(work), work_profile);
        assert_eq!(doc.profile_of_space(home), None);
        assert_eq!(doc.profile_name(work_profile), "Work");
        // Again: the profile called that is used, not a second one.
        let again = apply(&mut doc, &mut archive, &plan, ImportChoice { today: false, archive: false }, Timestamp::now());
        assert_eq!(again.profiles_made, 0);
        assert_eq!(again.profile_for_folder("Profile 1"), work_profile);
        assert_eq!(doc.profile_list().len(), 1);
    }
}
