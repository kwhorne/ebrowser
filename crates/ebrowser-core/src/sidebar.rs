//! The sidebar model (Cra's `SidebarModel.swift`), as `sidebar.json` holds it. Shape follows what
//! Arc persists in StorableSidebar.json: spaces own a favorites, a pinned and a Today container;
//! tabs, folders and splits are items in a tree keyed by id with explicit child order.

use std::collections::BTreeMap;

use serde::de::Error as _;
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::codec::{Id, Timestamp, base64_data, id_map, lenient};
use crate::live_folder::{LiveFolderData, LiveFolderSource};
use crate::theme::SpaceTheme;
use crate::url;

// MARK: - Containers

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ContainerKind {
    Favorites { space_id: Id },
    Pinned { space_id: Id },
    Today { space_id: Id },
}

impl ContainerKind {
    /// Stands in for the space of a favorites container no one space owns (a profile's shared
    /// list, or the one every space shared in files from before favorites were per space).
    pub const SHARED_FAVORITES_SPACE_ID: Id = Id::NIL;

    pub fn space_id(&self) -> Id {
        match *self {
            ContainerKind::Favorites { space_id } | ContainerKind::Pinned { space_id } | ContainerKind::Today { space_id } => {
                space_id
            }
        }
    }

    fn key(&self) -> &'static str {
        match self {
            ContainerKind::Favorites { .. } => "favorites",
            ContainerKind::Pinned { .. } => "pinned",
            ContainerKind::Today { .. } => "today",
        }
    }
}

impl Serialize for ContainerKind {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut inner = Map::new();
        inner.insert("spaceID".into(), serde_json::to_value(self.space_id()).map_err(serde::ser::Error::custom)?);
        let mut m = s.serialize_map(Some(1))?;
        m.serialize_entry(self.key(), &inner)?;
        m.end()
    }
}

impl<'de> Deserialize<'de> for ContainerKind {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Inner {
            #[serde(rename = "spaceID")]
            space_id: Option<Id>,
        }
        let map = Map::<String, Value>::deserialize(d)?;
        // Foundation takes the first key it knows; a well-formed file has exactly one.
        for (key, value) in &map {
            let inner = || Inner::deserialize(value.clone()).map_err(D::Error::custom);
            let required = |i: Inner| i.space_id.ok_or_else(|| D::Error::missing_field("spaceID"));
            return match key.as_str() {
                "favorites" => Ok(ContainerKind::Favorites {
                    space_id: inner()?.space_id.unwrap_or(ContainerKind::SHARED_FAVORITES_SPACE_ID),
                }),
                "pinned" => Ok(ContainerKind::Pinned { space_id: required(inner()?)? }),
                "today" => Ok(ContainerKind::Today { space_id: required(inner()?)? }),
                _ => continue,
            };
        }
        Err(D::Error::custom("No container kind"))
    }
}

// MARK: - Tabs

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TabData {
    /// Where the tab is now. Restored on relaunch.
    pub url: String,
    /// The tab's home: what a pinned tab resets to; for a Today tab, the URL it was made with.
    #[serde(rename = "savedURL")]
    pub saved_url: String,
    /// Last known page title.
    pub saved_title: String,
    pub muted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_last_active_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "activeTabBeforeCreationID")]
    pub active_tab_before_creation_id: Option<Id>,
    /// The tab a link opened this one from (Arc: referrerID).
    #[serde(skip_serializing_if = "Option::is_none", rename = "referrerID")]
    pub referrer_id: Option<Id>,
    /// Favicon cache key: the host, then the page's own icon once it loads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favicon_key: Option<String>,
    /// Favicon cache key of an image the user picked; wins over the site's favicon.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_icon_key: Option<String>,
    /// Favorite tile background as "#RRGGBB".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tile_color: Option<String>,
    /// The live folder item this tab shows (Arc: liveItemID.url).
    #[serde(skip_serializing_if = "Option::is_none", rename = "liveItemURL")]
    pub live_item_url: Option<String>,
    /// Line under the title that the live folder writes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_subtitle: Option<String>,
    /// When its item left the live folder's results.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_gone_at: Option<Timestamp>,
    /// The page's toolbar colour as last reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub theme_color: Option<String>,
    /// A pinned tab's own page title (Arc: resetTabTitle).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home_title: Option<String>,
}

impl TabData {
    pub fn new(url: &str, title: &str) -> TabData {
        TabData {
            url: url.to_string(),
            saved_url: url.to_string(),
            saved_title: title.to_string(),
            muted: false,
            time_last_active_at: None,
            active_tab_before_creation_id: None,
            referrer_id: None,
            favicon_key: url::host(url).map(str::to_string),
            custom_icon_key: None,
            tile_color: None,
            live_item_url: None,
            live_subtitle: None,
            live_gone_at: None,
            theme_color: None,
            home_title: None,
        }
    }

    pub fn icon_key(&self) -> Option<&str> {
        self.custom_icon_key.as_deref().or(self.favicon_key.as_deref())
    }

    /// A title the page reported. On a pinned tab's own page it is also the home's name.
    pub fn note_title(&mut self, title: &str, pinned: bool) {
        self.saved_title = title.to_string();
        if pinned && self.url == self.saved_url && !title.is_empty() {
            self.home_title = Some(title.to_string());
        }
    }

    /// The tab's page went to `url` (Cra's `updateTab`): a pinned tab keeps its home, unless it never
    /// had a page; the icon follows to another host's section.
    pub fn navigated(&mut self, url: &str, pinned: bool) {
        if url.is_empty() || url == "about:blank" {
            return;
        }
        self.url = url.to_string();
        if !pinned || self.saved_url.is_empty() || self.saved_url == "about:blank" {
            self.saved_url = url.to_string();
        }
        self.favicon_key = crate::favicon::key::after(self.favicon_key.as_deref(), url);
    }

    /// The current page becomes the home (pinning it, Replace Pinned URL with Current).
    pub fn make_current_page_home(&mut self) {
        self.saved_url = self.url.clone();
        self.home_title = (!self.saved_title.is_empty()).then(|| self.saved_title.clone());
    }

    /// The line under the tab's title: host and port in developer mode, else a live folder
    /// pull request's author.
    pub fn sidebar_subtitle(&self, developer_mode: bool) -> Option<String> {
        if developer_mode
            && let Some(host) = url::host(&self.url) {
                let host = host.strip_prefix("www.").unwrap_or(host).to_string();
                return Some(match url::port(&self.url) {
                    Some(p) => format!("{host}:{p}"),
                    None => host,
                });
            }
        if url::host(&self.url) == Some("github.com") {
            return self.live_subtitle.clone();
        }
        None
    }
}

impl<'de> Deserialize<'de> for TabData {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            url: Option<String>,
            #[serde(rename = "savedURL")]
            saved_url: Option<String>,
            saved_title: Option<String>,
            muted: Option<bool>,
            time_last_active_at: Option<Timestamp>,
            #[serde(rename = "activeTabBeforeCreationID")]
            active_tab_before_creation_id: Option<Id>,
            #[serde(rename = "referrerID")]
            referrer_id: Option<Id>,
            favicon_key: Option<String>,
            custom_icon_key: Option<String>,
            tile_color: Option<String>,
            #[serde(rename = "liveItemURL")]
            live_item_url: Option<String>,
            live_subtitle: Option<String>,
            live_gone_at: Option<Timestamp>,
            theme_color: Option<String>,
            home_title: Option<String>,
        }
        let r = Raw::deserialize(d)?;
        let url = r.url.unwrap_or_default();
        Ok(TabData {
            saved_url: r.saved_url.unwrap_or_else(|| url.clone()),
            saved_title: r.saved_title.unwrap_or_default(),
            muted: r.muted.unwrap_or(false),
            time_last_active_at: r.time_last_active_at,
            active_tab_before_creation_id: r.active_tab_before_creation_id,
            referrer_id: r.referrer_id,
            favicon_key: r.favicon_key.or_else(|| url::host(&url).map(str::to_string)),
            custom_icon_key: r.custom_icon_key,
            tile_color: r.tile_color,
            live_item_url: r.live_item_url,
            live_subtitle: r.live_subtitle,
            live_gone_at: r.live_gone_at,
            theme_color: r.theme_color,
            home_title: r.home_title,
            url,
        })
    }
}

// MARK: - Splits

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SplitOrientation {
    /// Panes side by side (Arc's default).
    #[default]
    Horizontal,
    /// Panes stacked top to bottom.
    Vertical,
}

/// A grid split's column and row shares.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SplitGridFactors {
    pub columns: Vec<f64>,
    pub rows: Vec<f64>,
}

/// A split whose panes sit in stacks: its lines, each its panes in order, with their shares.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitStacks {
    pub lines: Vec<Vec<Id>>,
    pub line_factors: Vec<f64>,
    #[serde(with = "id_map")]
    pub pane_factors: BTreeMap<Id, f64>,
}

impl<'de> Deserialize<'de> for SplitStacks {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            lines: Vec<Vec<Id>>,
            #[serde(default)]
            line_factors: Option<Value>,
            #[serde(default)]
            pane_factors: Option<Value>,
        }
        #[derive(Deserialize)]
        struct Panes(#[serde(with = "id_map")] BTreeMap<Id, f64>);
        let r = Raw::deserialize(d)?;
        Ok(SplitStacks {
            lines: r.lines,
            line_factors: lenient(r.line_factors).unwrap_or_default(),
            pane_factors: lenient::<Panes>(r.pane_factors).map(|p| p.0).unwrap_or_default(),
        })
    }
}

/// Arc's SidebarSplitViewData: a split is an item whose children are its pane tabs, in order.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitData {
    #[serde(with = "id_map")]
    pub width_factors: BTreeMap<Id, f64>,
    pub orientation: SplitOrientation,
    /// The pane with keyboard focus (Arc: focusItemID).
    #[serde(skip_serializing_if = "Option::is_none", rename = "focusTabID")]
    pub focus_tab_id: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_last_active_at: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid: Option<SplitGridFactors>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stacks: Option<SplitStacks>,
}

impl<'de> Deserialize<'de> for SplitData {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Widths(#[serde(with = "id_map")] BTreeMap<Id, f64>);
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            width_factors: Option<Widths>,
            orientation: Option<SplitOrientation>,
            #[serde(rename = "focusTabID")]
            focus_tab_id: Option<Id>,
            time_last_active_at: Option<Timestamp>,
            emoji: Option<String>,
            symbol: Option<String>,
            #[serde(default)]
            grid: Option<Value>,
            #[serde(default)]
            stacks: Option<Value>,
        }
        let r = Raw::deserialize(d)?;
        Ok(SplitData {
            width_factors: r.width_factors.map(|w| w.0).unwrap_or_default(),
            orientation: r.orientation.unwrap_or_default(),
            focus_tab_id: r.focus_tab_id,
            time_last_active_at: r.time_last_active_at,
            emoji: r.emoji,
            symbol: r.symbol,
            grid: lenient(r.grid),
            stacks: lenient(r.stacks),
        })
    }
}

// MARK: - Folder looks

/// A fixed folder glyph colour, for when the theme's own doesn't read well.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderIconStyle {
    White,
    Black,
}

/// The 24 symbols of Arc's folder icon picker, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderSymbol {
    Star, Bookmark, Heart, Bolt, Triangle, Asterisk, Bell, Lightbulb,
    Chat, People, Tools, Egg, Circle, Moon, Planet, Leaf,
    Cloud, Paw, Cutlery, Airplane, Music, Video, Code, Skull,
}

impl FolderSymbol {
    /// Arc's order.
    pub const ALL: [FolderSymbol; 24] = [
        FolderSymbol::Star, FolderSymbol::Bookmark, FolderSymbol::Heart, FolderSymbol::Bolt,
        FolderSymbol::Triangle, FolderSymbol::Asterisk, FolderSymbol::Bell, FolderSymbol::Lightbulb,
        FolderSymbol::Chat, FolderSymbol::People, FolderSymbol::Tools, FolderSymbol::Egg,
        FolderSymbol::Circle, FolderSymbol::Moon, FolderSymbol::Planet, FolderSymbol::Leaf,
        FolderSymbol::Cloud, FolderSymbol::Paw, FolderSymbol::Cutlery, FolderSymbol::Airplane,
        FolderSymbol::Music, FolderSymbol::Video, FolderSymbol::Code, FolderSymbol::Skull,
    ];

    /// Its name in sidebar.json.
    pub fn name(self) -> &'static str {
        const NAMES: [&str; 24] = [
            "star", "bookmark", "heart", "bolt", "triangle", "asterisk", "bell", "lightbulb", "chat", "people", "tools", "egg",
            "circle", "moon", "planet", "leaf", "cloud", "paw", "cutlery", "airplane", "music", "video", "code", "skull",
        ];
        NAMES[Self::ALL.iter().position(|s| *s == self).expect("listed")]
    }

    pub fn from_name(name: &str) -> Option<FolderSymbol> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }

    /// Arc's glyph for it: a character of the Ionicons font Arc draws it with.
    pub fn ionicon(self) -> char {
        const GLYPHS: [char; 24] = [
            '\u{f53b}', '\u{f193}', '\u{f33d}', '\u{f2e3}', '\u{f598}', '\u{f3f7}', '\u{f42d}', '\u{f1a8}',
            '\u{f1f3}', '\u{f451}', '\u{f262}', '\u{f29b}', '\u{f29e}', '\u{f40f}', '\u{f472}', '\u{f373}',
            '\u{f23b}', '\u{f448}', '\u{f4e1}', '\u{f109}', '\u{f415}', '\u{f5a4}', '\u{f24d}', '\u{f52c}',
        ];
        GLYPHS[Self::ALL.iter().position(|s| *s == self).expect("listed")]
    }

    /// Its name in the picker's tooltip (Arc's).
    pub fn title(self) -> &'static str {
        const TITLES: [&str; 24] = [
            "Star", "Bookmark", "Heart", "Lightning", "Triangle", "Asterisk", "Bell", "Lightbulb", "Chat", "People", "Tools", "Egg",
            "Circle", "Moon", "Planet", "Leaf", "Cloud", "Paw", "Cutlery", "Airplane", "Music", "Video", "Code", "Skull",
        ];
        TITLES[Self::ALL.iter().position(|x| *x == self).expect("listed")]
    }
}

/// What Change Icon… puts on a folder's front (Cra's FolderIconPick): one of Arc's 24 glyphs, any
/// SF Symbol the picker's search finds, or an emoji (Cra's "More folder icons").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderIconPick {
    Arc(FolderSymbol),
    System(String),
    Emoji(String),
}

impl FolderIconPick {
    /// The picker grid's id: an SF Symbol by its name, an Arc glyph as "folder:<name>", an emoji as
    /// "emoji:<emoji>". No SF Symbol has a colon in its name, and several share one with an Arc
    /// glyph (star, bolt).
    pub fn picker_id(&self) -> String {
        match self {
            FolderIconPick::Arc(s) => format!("folder:{}", s.name()),
            FolderIconPick::System(n) => n.clone(),
            FolderIconPick::Emoji(e) => format!("emoji:{e}"),
        }
    }

    pub fn from_picker_id(id: &str) -> Option<FolderIconPick> {
        if let Some(name) = id.strip_prefix("folder:") {
            return FolderSymbol::from_name(name).map(FolderIconPick::Arc);
        }
        if let Some(e) = id.strip_prefix("emoji:") {
            return (!e.is_empty()).then(|| FolderIconPick::Emoji(e.to_string()));
        }
        (!id.is_empty()).then(|| FolderIconPick::System(id.to_string()))
    }
}

/// A group's colour on Open folders on cards: one of Dia's 8, or a Display P3 0xRRGGBB of one's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GroupColor {
    Neutral,
    Green,
    Blue,
    Purple,
    Amber,
    Rose,
    Red,
    Orange,
    Custom(u32),
}

impl GroupColor {
    pub const DIAS: [GroupColor; 8] = [
        GroupColor::Neutral,
        GroupColor::Green,
        GroupColor::Blue,
        GroupColor::Purple,
        GroupColor::Amber,
        GroupColor::Rose,
        GroupColor::Red,
        GroupColor::Orange,
    ];

    pub fn raw_value(&self) -> String {
        match self {
            GroupColor::Neutral => "neutral".into(),
            GroupColor::Green => "green".into(),
            GroupColor::Blue => "blue".into(),
            GroupColor::Purple => "purple".into(),
            GroupColor::Amber => "amber".into(),
            GroupColor::Rose => "rose".into(),
            GroupColor::Red => "red".into(),
            GroupColor::Orange => "orange".into(),
            GroupColor::Custom(hex) => format!("#{hex:06X}"),
        }
    }

    pub fn from_raw_value(raw: &str) -> Option<GroupColor> {
        if let Some(c) = Self::DIAS.iter().find(|c| c.raw_value() == raw) {
            return Some(*c);
        }
        let digits = raw.strip_prefix('#')?;
        if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        u32::from_str_radix(digits, 16).ok().map(GroupColor::Custom)
    }
}

impl Serialize for GroupColor {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.raw_value())
    }
}

// MARK: - Items

#[derive(Clone, Debug, PartialEq)]
pub enum ItemData {
    Tab(TabData),
    Folder,
    Container(ContainerKind),
    Split(SplitData),
}

/// Foundation's coding of an enum with values: `{"tab": {"_0": …}}`, `{"folder": {}}`.
impl Serialize for ItemData {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        fn wrap<T: Serialize, E: serde::ser::Error>(v: &T) -> Result<Value, E> {
            let mut m = Map::new();
            m.insert("_0".into(), serde_json::to_value(v).map_err(E::custom)?);
            Ok(Value::Object(m))
        }
        let (key, value) = match self {
            ItemData::Tab(t) => ("tab", wrap(t)?),
            ItemData::Folder => ("folder", Value::Object(Map::new())),
            ItemData::Container(c) => ("container", wrap(c)?),
            ItemData::Split(sp) => ("split", wrap(sp)?),
        };
        let mut m = s.serialize_map(Some(1))?;
        m.serialize_entry(key, &value)?;
        m.end()
    }
}

impl<'de> Deserialize<'de> for ItemData {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(d)?;
        if map.len() != 1 {
            return Err(D::Error::custom("Invalid number of keys found, expected one."));
        }
        let (key, value) = map.into_iter().next().unwrap();
        fn unwrap<T: serde::de::DeserializeOwned, E: serde::de::Error>(v: Value) -> Result<T, E> {
            let mut m = Map::<String, Value>::deserialize(v).map_err(E::custom)?;
            let inner = m.remove("_0").ok_or_else(|| E::missing_field("_0"))?;
            serde_json::from_value(inner).map_err(E::custom)
        }
        match key.as_str() {
            "tab" => Ok(ItemData::Tab(unwrap(value)?)),
            "folder" => {
                Map::<String, Value>::deserialize(value).map_err(D::Error::custom)?;
                Ok(ItemData::Folder)
            }
            "container" => Ok(ItemData::Container(unwrap(value)?)),
            "split" => Ok(ItemData::Split(unwrap(value)?)),
            other => Err(D::Error::unknown_variant(other, &["tab", "folder", "container", "split"])),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SidebarItem {
    pub id: Id,
    pub parent_id: Option<Id>,
    /// Custom title set by renaming; None means "use the page title".
    pub title: Option<String>,
    pub children: Vec<Id>,
    pub is_unread: bool,
    pub created_at: Timestamp,
    pub data: ItemData,
    /// A folder's glyph colour; None is Auto.
    pub folder_icon: Option<FolderIconStyle>,
    /// Arc's folder glyph picked with Change Icon….
    pub folder_symbol: Option<FolderSymbol>,
    /// Any SF Symbol picked with Change Icon…'s search.
    pub folder_system_symbol: Option<String>,
    /// An emoji picked under "More folder icons".
    pub folder_emoji: Option<String>,
    /// The icon in the glyph's place, not inside it. Saved only when set.
    pub folder_icon_replaces: Option<bool>,
    /// Set on a folder that fills itself (Arc: list.automaticLiveFolderData).
    pub live_folder: Option<LiveFolderData>,
    /// A Today folder shown as a group header (Tidy Tabs).
    pub tab_group: Option<bool>,
    /// A folder ⌘-clicked links made.
    pub link_group: Option<bool>,
    /// The pinned tab or favorite whose ⌘-clicked links a link group holds.
    pub link_group_source: Option<Id>,
    pub group_color: Option<GroupColor>,
    pub group_icon_key: Option<String>,
    /// Saved only when true.
    pub group_shows_folder: Option<bool>,
    /// The engine's error page title while a tab shows it. Never saved.
    pub error_page_title: Option<String>,
}

impl SidebarItem {
    fn with_data(parent_id: Option<Id>, title: Option<String>, data: ItemData) -> SidebarItem {
        SidebarItem {
            id: Id::new(),
            parent_id,
            title,
            children: Vec::new(),
            is_unread: false,
            created_at: Timestamp::now(),
            data,
            folder_icon: None,
            folder_symbol: None,
            folder_system_symbol: None,
            folder_emoji: None,
            folder_icon_replaces: None,
            live_folder: None,
            tab_group: None,
            link_group: None,
            link_group_source: None,
            group_color: None,
            group_icon_key: None,
            group_shows_folder: None,
            error_page_title: None,
        }
    }

    pub fn new_tab(url: &str, title: &str, parent: Option<Id>) -> SidebarItem {
        Self::with_data(parent, None, ItemData::Tab(TabData::new(url, title)))
    }

    pub fn new_folder(name: &str, parent: Option<Id>) -> SidebarItem {
        Self::with_data(parent, Some(name.to_string()), ItemData::Folder)
    }

    pub fn new_tab_group(name: &str, parent: Option<Id>) -> SidebarItem {
        let mut item = Self::new_folder(name, parent);
        item.tab_group = Some(true);
        item
    }

    pub fn new_split(parent: Option<Id>) -> SidebarItem {
        Self::with_data(parent, None, ItemData::Split(SplitData::default()))
    }

    pub fn new_container(kind: ContainerKind, id: Id) -> SidebarItem {
        let mut item = Self::with_data(None, None, ItemData::Container(kind));
        item.id = id;
        item
    }

    pub fn tab(&self) -> Option<&TabData> {
        match &self.data {
            ItemData::Tab(t) => Some(t),
            _ => None,
        }
    }

    pub fn tab_mut(&mut self) -> Option<&mut TabData> {
        match &mut self.data {
            ItemData::Tab(t) => Some(t),
            _ => None,
        }
    }

    pub fn split(&self) -> Option<&SplitData> {
        match &self.data {
            ItemData::Split(s) => Some(s),
            _ => None,
        }
    }

    pub fn container(&self) -> Option<ContainerKind> {
        match self.data {
            ItemData::Container(c) => Some(c),
            _ => None,
        }
    }

    pub fn is_tab(&self) -> bool {
        self.tab().is_some()
    }
    /// The folder's icon, any kind (Cra's folderIconPick). Only a Cra with the search writes
    /// folderSystemSymbol and clears folderSymbol as it does, so a folder with both was edited by
    /// hand or merged: the SF Symbol is the newer pick, and an emoji newer still.
    pub fn folder_icon_pick(&self) -> Option<FolderIconPick> {
        if let Some(e) = self.folder_emoji.as_ref().filter(|e| !e.is_empty()) {
            return Some(FolderIconPick::Emoji(e.clone()));
        }
        if let Some(n) = self.folder_system_symbol.as_ref().filter(|n| !n.is_empty()) {
            return Some(FolderIconPick::System(n.clone()));
        }
        self.folder_symbol.map(FolderIconPick::Arc)
    }

    /// Sets the folder's icon, clearing the other kinds; None removes it.
    pub fn set_folder_icon_pick(&mut self, pick: Option<FolderIconPick>) {
        self.folder_symbol = None;
        self.folder_system_symbol = None;
        self.folder_emoji = None;
        match pick {
            Some(FolderIconPick::Arc(s)) => self.folder_symbol = Some(s),
            Some(FolderIconPick::System(n)) => self.folder_system_symbol = Some(n),
            Some(FolderIconPick::Emoji(e)) => self.folder_emoji = Some(e),
            None => {}
        }
    }

    /// What the folder's glyph shows (Cra's FolderIconLook), by Settings' "More folder icons": the
    /// icon, and whether it stands alone in the folder's place. Off, a folder looks as in Arc: an
    /// emoji, which Arc's picker never had, isn't drawn, and an icon sits inside the folder. Both
    /// stay saved and show again with the switch on.
    pub fn folder_icon_look(&self, more_folder_icons: bool) -> (Option<FolderIconPick>, bool) {
        let pick = self.folder_icon_pick();
        if !more_folder_icons {
            return (pick.filter(|p| !matches!(p, FolderIconPick::Emoji(_))), false);
        }
        let replaces = pick.is_some() && self.folder_icon_replaces == Some(true);
        (pick, replaces)
    }

    /// Inside Folder | Replace Folder: whether the folder's icon takes the glyph's place, saved only when on.
    pub fn set_folder_icon_replaces(&mut self, on: bool) {
        self.folder_icon_replaces = on.then_some(true);
    }

    pub fn is_folder(&self) -> bool {
        matches!(self.data, ItemData::Folder)
    }
    pub fn is_split(&self) -> bool {
        self.split().is_some()
    }
    pub fn is_live_folder(&self) -> bool {
        self.is_folder() && self.live_folder.is_some()
    }
    pub fn is_tab_group(&self) -> bool {
        self.is_folder() && self.tab_group == Some(true)
    }
    pub fn is_link_group(&self) -> bool {
        self.is_folder() && self.link_group == Some(true)
    }

    /// A tab with no page yet: Arc's empty split pane.
    pub fn is_empty_tab(&self) -> bool {
        self.tab().is_some_and(|t| t.url.is_empty() || t.url == "about:blank")
    }

    /// What the sidebar shows: the custom name, then the page title (the error page's while it
    /// shows), then the host.
    pub fn display_title(&self) -> String {
        if let Some(t) = self.title.as_ref().filter(|t| !t.is_empty()) {
            return t.clone();
        }
        if let Some(tab) = self.tab() {
            if self.is_empty_tab() {
                return "New Tab".into();
            }
            if let Some(e) = self.error_page_title.as_ref().filter(|e| !e.is_empty()) {
                return e.clone();
            }
            // A title with no letter or digit ("-", "|") names nothing: the address does.
            if tab.saved_title.chars().any(char::is_alphanumeric) {
                return tab.saved_title.clone();
            }
            if !tab.saved_title.is_empty() {
                return address_label(&tab.url);
            }
            return url::host(&tab.url).unwrap_or(&tab.url).to_string();
        }
        if self.is_split() {
            return "Split View".into();
        }
        "Untitled".into()
    }

    /// A title the tab's page set. An error page's only shows in the row; any other names the tab.
    pub fn note_page_title(&mut self, title: &str, error_page: bool, pinned: bool) {
        if !self.is_tab() {
            return;
        }
        self.error_page_title = error_page.then(|| title.to_string());
        if !error_page
            && let Some(tab) = self.tab_mut() {
                tab.note_title(title, pinned);
            }
    }
}

/// An address as a row shows it in place of a title: host and path, without the scheme, "www.",
/// the query or the fragment ("inside.example.no/login").
pub fn address_label(address: &str) -> String {
    let rest = address.split_once("://").map(|(_, r)| r).unwrap_or(address);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() { address.to_string() } else { rest.to_string() }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SidebarItemOut<'a> {
    id: Id,
    #[serde(skip_serializing_if = "Option::is_none", rename = "parentID")]
    parent_id: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a String>,
    children: &'a Vec<Id>,
    is_unread: bool,
    created_at: Timestamp,
    data: &'a ItemData,
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_icon: Option<FolderIconStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_symbol: Option<FolderSymbol>,
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_system_symbol: Option<&'a String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_emoji: Option<&'a String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    folder_icon_replaces: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    live_folder: Option<&'a LiveFolderData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plugin_folder: Option<&'a LiveFolderData>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tab_group: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link_group: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link_group_source: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    group_color: Option<GroupColor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    group_icon_key: Option<&'a String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    group_shows_folder: Option<bool>,
}

/// A plugin's folder (no GitHub or GitLab source of its own) saves under `pluginFolder`, so an
/// older Cra, which fails the whole file on a source it doesn't know, reads it as a plain folder.
impl Serialize for SidebarItem {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let plugin = self.live_folder.as_ref().filter(|l| l.source == LiveFolderSource::Plugin);
        let live = self.live_folder.as_ref().filter(|l| l.source != LiveFolderSource::Plugin);
        SidebarItemOut {
            id: self.id,
            parent_id: self.parent_id,
            title: self.title.as_ref(),
            children: &self.children,
            is_unread: self.is_unread,
            created_at: self.created_at,
            data: &self.data,
            folder_icon: self.folder_icon,
            folder_symbol: self.folder_symbol,
            folder_system_symbol: self.folder_system_symbol.as_ref(),
            folder_emoji: self.folder_emoji.as_ref(),
            folder_icon_replaces: self.folder_icon_replaces,
            live_folder: live,
            plugin_folder: plugin,
            tab_group: self.tab_group,
            link_group: self.link_group,
            link_group_source: self.link_group_source,
            group_color: self.group_color,
            group_icon_key: self.group_icon_key.as_ref(),
            group_shows_folder: (self.group_shows_folder == Some(true)).then_some(true),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for SidebarItem {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            id: Id,
            #[serde(rename = "parentID")]
            parent_id: Option<Id>,
            title: Option<String>,
            children: Vec<Id>,
            is_unread: bool,
            created_at: Timestamp,
            data: ItemData,
            folder_icon: Option<FolderIconStyle>,
            folder_symbol: Option<FolderSymbol>,
            folder_system_symbol: Option<String>,
            folder_emoji: Option<String>,
            folder_icon_replaces: Option<bool>,
            live_folder: Option<LiveFolderData>,
            plugin_folder: Option<LiveFolderData>,
            tab_group: Option<bool>,
            link_group: Option<bool>,
            link_group_source: Option<Id>,
            group_color: Option<String>,
            group_icon_key: Option<String>,
            group_shows_folder: Option<bool>,
        }
        let r = Raw::deserialize(d)?;
        Ok(SidebarItem {
            id: r.id,
            parent_id: r.parent_id,
            title: r.title,
            children: r.children,
            is_unread: r.is_unread,
            created_at: r.created_at,
            data: r.data,
            folder_icon: r.folder_icon,
            folder_symbol: r.folder_symbol,
            folder_system_symbol: r.folder_system_symbol,
            folder_emoji: r.folder_emoji,
            folder_icon_replaces: r.folder_icon_replaces,
            live_folder: r.plugin_folder.or(r.live_folder),
            tab_group: r.tab_group,
            link_group: r.link_group,
            link_group_source: r.link_group_source,
            // A colour a newer app adds loads as none, not as a file that can't be read.
            group_color: r.group_color.as_deref().and_then(GroupColor::from_raw_value),
            group_icon_key: r.group_icon_key,
            group_shows_folder: r.group_shows_folder,
            error_page_title: None,
        })
    }
}

// MARK: - Spaces and profiles

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Space {
    pub id: Id,
    pub title: String,
    pub emoji: String,
    pub theme: SpaceTheme,
    #[serde(rename = "favoritesContainerID")]
    pub favorites_container_id: Id,
    #[serde(rename = "pinnedContainerID")]
    pub pinned_container_id: Id,
    #[serde(rename = "todayContainerID")]
    pub today_container_id: Id,
    pub created_at: Timestamp,
    /// The profile its pages load in; None is the Default profile.
    #[serde(skip_serializing_if = "Option::is_none", rename = "profileID")]
    pub profile_id: Option<Id>,
    /// An SF Symbol shown instead of `emoji` (then empty).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// A small PNG the user gave as the space's icon, shown instead of `emoji` and `symbol`.
    #[serde(skip_serializing_if = "Option::is_none", with = "base64_data")]
    pub icon_image: Option<Vec<u8>>,
    /// The Blank Window this space belongs to.
    #[serde(skip_serializing_if = "Option::is_none", rename = "standaloneWindowID")]
    pub standalone_window_id: Option<Id>,
    /// The keyword of the engine the command bar searches in this space.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_engine: Option<String>,
}

/// What a space shows as its icon (Cra's SpaceIconImage.glyph): its picture, else its SF Symbol,
/// else its emoji.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SpaceIcon<'a> {
    /// PNG bytes, as `Space::is_stored_picture` lets through.
    Picture(&'a [u8]),
    Symbol(&'a str),
    Emoji(&'a str),
    None,
}

impl SpaceIcon<'_> {
    /// Arc's planet, pizza and skull have no SF Symbol. A space keeps the stand-in's name (what Cra's
    /// import and picker store, and what older Cra and the iPhone draw), and the Mac draws Arc's own
    /// glyph from the Ionicons font for it, as Arc does (Cra's IoniconSpaceGlyph, #944). The glyph's
    /// character in that font for a stored symbol, None for a real SF Symbol.
    pub fn ionicon(symbol: &str) -> Option<char> {
        match symbol {
            "globe.americas.fill" => Some('\u{f472}'),
            "birthday.cake.fill" => Some('\u{f46f}'),
            "theatermasks.fill" => Some('\u{f52c}'),
            _ => None,
        }
    }
}

impl Space {
    /// The side of the square a chosen picture is scaled to before it is stored (Cra: 96 px).
    pub const ICON_PIXELS: u32 = 96;

    /// Whether `data` is what Cra stores as a space's picture: a PNG no bigger than four times its
    /// square. The bytes come from sidebar.json, which another Mac's sync or a hand edit can fill,
    /// so anything else (a PDF, an SVG, a huge bitmap) is never handed to a decoder.
    pub fn is_stored_picture(data: &[u8]) -> bool {
        const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
        if data.len() < 24 || &data[..8] != SIGNATURE || &data[12..16] != b"IHDR" {
            return false;
        }
        let w = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        let h = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
        let max = 4 * Self::ICON_PIXELS;
        w > 0 && h > 0 && w <= max && h <= max
    }

    /// The icon to draw for the space.
    pub fn icon(&self) -> SpaceIcon<'_> {
        if let Some(data) = self.icon_image.as_deref().filter(|d| Self::is_stored_picture(d)) {
            return SpaceIcon::Picture(data);
        }
        if let Some(name) = self.symbol.as_deref().filter(|s| !s.is_empty()) {
            return SpaceIcon::Symbol(name);
        }
        if self.emoji.is_empty() { SpaceIcon::None } else { SpaceIcon::Emoji(&self.emoji) }
    }

    /// Counted in characters, as Swift counts them (one per grapheme).
    pub const MAXIMUM_TITLE_LENGTH: usize = 60;
    /// The largest `icon_image` a sidebar.json may carry.
    pub const MAX_ICON_IMAGE_BYTES: usize = 256 * 1024;

    /// A typed name, cut to the limit. Loading never cuts: a longer name loads as it was.
    pub fn limited_title(title: &str) -> String {
        // Swift counts grapheme clusters; chars are a close stand-in until a grapheme crate is needed.
        title.chars().take(Self::MAXIMUM_TITLE_LENGTH).collect()
    }

    pub fn rename(&mut self, title: &str) {
        self.title = Self::limited_title(title);
    }
}

impl<'de> Deserialize<'de> for Space {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            id: Id,
            title: String,
            emoji: String,
            theme: SpaceTheme,
            #[serde(rename = "favoritesContainerID")]
            favorites_container_id: Option<Id>,
            #[serde(rename = "pinnedContainerID")]
            pinned_container_id: Id,
            #[serde(rename = "todayContainerID")]
            today_container_id: Id,
            created_at: Timestamp,
            #[serde(rename = "profileID")]
            profile_id: Option<Id>,
            symbol: Option<String>,
            #[serde(default, with = "base64_data")]
            icon_image: Option<Vec<u8>>,
            #[serde(rename = "standaloneWindowID")]
            standalone_window_id: Option<Id>,
            search_engine: Option<String>,
        }
        let r = Raw::deserialize(d)?;
        let mut space = Space {
            id: r.id,
            title: r.title,
            emoji: r.emoji,
            theme: r.theme,
            // Spaces saved while favorites were shared get a container on load (repair).
            favorites_container_id: r.favorites_container_id.unwrap_or_else(Id::new),
            pinned_container_id: r.pinned_container_id,
            today_container_id: r.today_container_id,
            created_at: r.created_at,
            profile_id: r.profile_id,
            symbol: r.symbol,
            // Bytes far past what the app makes came from elsewhere and are dropped.
            icon_image: r.icon_image.filter(|b| b.len() <= Space::MAX_ICON_IMAGE_BYTES),
            standalone_window_id: r.standalone_window_id,
            search_engine: r.search_engine,
        };
        // Cra 0.1.31 and older wrote 🌱 beside a space's symbol; the symbol was its icon.
        if space.symbol.as_ref().is_some_and(|s| !s.is_empty()) {
            space.emoji.clear();
        }
        if space.icon_image.as_ref().is_some_and(|i| !i.is_empty()) {
            space.emoji.clear();
            space.symbol = None;
        }
        Ok(space)
    }
}

/// Arc's Profiles: sign-ins, cookies and site storage kept apart from the Default profile.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrowserProfile {
    pub id: Id,
    pub name: String,
}

impl BrowserProfile {
    /// The engine's data folder for it.
    pub fn directory_name(&self) -> String {
        format!("Profile {}", self.id)
    }
}

/// A profile's favorites list, with shared favorites on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileFavorites {
    /// None is the Default profile.
    #[serde(rename = "profileID", default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<Id>,
    #[serde(rename = "containerID")]
    pub container_id: Id,
}

// MARK: - The document

/// `sidebar.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SidebarDocument {
    pub version: i64,
    pub space_order: Vec<Id>,
    pub spaces: Vec<Space>,
    /// The favorites container all spaces shared in older files. Only read.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "favoritesContainerID")]
    pub favorites_container_id: Option<Id>,
    pub items: Vec<SidebarItem>,
    /// Profiles besides Default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles: Option<Vec<BrowserProfile>>,
    /// The Default profile's name once renamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_profile_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_favorites: Option<Vec<ProfileFavorites>>,
    /// Where each item is in `items`; not in the file.
    #[serde(skip)]
    index: ItemIndex,
}

/// Where each item sits in `items`, so a lookup by id needn't walk the list. `items` stays a
/// plain list anyone may change, so the index never trusts itself: a hit is checked against the
/// list, and a miss is confirmed by a walk, which builds the index again when it finds the item
/// (it moved, or is new). A lookup is as right as walking the list, and as fast as a hash once
/// the list settles.
#[derive(Default)]
struct ItemIndex(std::cell::RefCell<std::collections::HashMap<Id, usize>>);

impl ItemIndex {
    /// Takes the item at `pos` out of `items` by moving the last one into its place, which is
    /// O(1) where shifting every later item up is not (they are some 700 bytes each). The order
    /// of `items` means nothing; Cra keeps them in a dictionary and writes them in its order.
    fn swap_remove(&mut self, items: &mut Vec<SidebarItem>, pos: usize) -> SidebarItem {
        let map = self.0.get_mut();
        let gone = items.swap_remove(pos);
        if map.get(&gone.id) == Some(&pos) {
            map.remove(&gone.id);
        }
        if let Some(moved) = items.get(pos) {
            map.insert(moved.id, pos);
        }
        gone
    }

    fn find(map: &mut std::collections::HashMap<Id, usize>, items: &[SidebarItem], id: Id) -> Option<usize> {
        if let Some(&i) = map.get(&id)
            && items.get(i).is_some_and(|it| it.id == id) {
                return Some(i);
            }
        let at = items.iter().position(|it| it.id == id)?;
        map.clear();
        // The first of a repeated id wins, as the walk finds it.
        for (i, it) in items.iter().enumerate().rev() {
            map.insert(it.id, i);
        }
        Some(at)
    }
}

/// A copy builds its own index; two documents are equal whatever their indexes hold.
impl Clone for ItemIndex {
    fn clone(&self) -> Self {
        ItemIndex::default()
    }
}

impl PartialEq for ItemIndex {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl std::fmt::Debug for ItemIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ItemIndex")
    }
}

impl SidebarDocument {
    /// A fresh install's sidebar: one space, Personal 🌱, with its three containers.
    pub fn fresh() -> SidebarDocument {
        let space_id = Id::new();
        let fav = SidebarItem::new_container(ContainerKind::Favorites { space_id }, Id::new());
        let pinned = SidebarItem::new_container(ContainerKind::Pinned { space_id }, Id::new());
        let today = SidebarItem::new_container(ContainerKind::Today { space_id }, Id::new());
        let space = Space {
            id: space_id,
            title: "Personal".into(),
            emoji: "🌱".into(),
            theme: SpaceTheme::first_space(),
            favorites_container_id: fav.id,
            pinned_container_id: pinned.id,
            today_container_id: today.id,
            created_at: Timestamp::now(),
            profile_id: None,
            symbol: None,
            icon_image: None,
            standalone_window_id: None,
            search_engine: None,
        };
        SidebarDocument {
            version: 1,
            space_order: vec![space_id],
            spaces: vec![space],
            favorites_container_id: None,
            items: vec![fav, pinned, today],
            profiles: None,
            default_profile_name: None,
            profile_favorites: None,
            index: ItemIndex::default(),
        }
    }

    /// Adds `item` to the list, and to the index: looked up next (as a new tab is at once), it
    /// is found without the index being made again, which for a long list in a loop is slow.
    pub fn push_item(&mut self, item: SidebarItem) {
        let at = self.items.len();
        // A repeated id: the first stays the one found, as the walk would find it.
        self.index.0.get_mut().entry(item.id).or_insert(at);
        self.items.push(item);
    }

    /// Takes the item with `id` out of the list (not out of its parent's children), keeping the
    /// index in step.
    pub fn take_item(&mut self, id: Id) -> Option<SidebarItem> {
        let pos = ItemIndex::find(self.index.0.get_mut(), &self.items, id)?;
        Some(self.index.swap_remove(&mut self.items, pos))
    }

    pub fn item(&self, id: Id) -> Option<&SidebarItem> {
        let at = ItemIndex::find(&mut self.index.0.borrow_mut(), &self.items, id)?;
        self.items.get(at)
    }

    pub fn space(&self, id: Id) -> Option<&Space> {
        self.spaces.iter().find(|s| s.id == id)
    }

    /// The items of `container` in order, skipping ids with no item.
    pub fn children(&self, container: Id) -> Vec<&SidebarItem> {
        self.item(container)
            .map(|c| c.children.iter().filter_map(|id| self.item(*id)).collect())
            .unwrap_or_default()
    }
}

// MARK: - Edits

impl SidebarDocument {
    pub fn item_mut(&mut self, id: Id) -> Option<&mut SidebarItem> {
        let at = ItemIndex::find(self.index.0.get_mut(), &self.items, id)?;
        self.items.get_mut(at)
    }

    pub fn tab_mut(&mut self, id: Id) -> Option<&mut TabData> {
        self.item_mut(id).and_then(SidebarItem::tab_mut)
    }

    /// A new tab in `parent` (a container or folder), first or last as Settings ▸ "new tabs at
    /// top" says (on by default, as in Arc). None when `parent` isn't in the sidebar.
    pub fn add_tab(&mut self, parent: Id, url: &str, at_top: bool) -> Option<Id> {
        let item = SidebarItem::new_tab(url, "", Some(parent));
        let id = item.id;
        let p = self.item_mut(parent)?;
        if at_top { p.children.insert(0, id) } else { p.children.push(id) }
        self.push_item(item);
        Some(id)
    }

    /// Takes `id` and everything under it out of the sidebar. Returns what it took, `id` first.
    pub fn remove_item(&mut self, id: Id) -> Vec<SidebarItem> {
        // Each item once, so a file whose children loop can't make this run forever.
        let mut doomed = vec![id];
        let mut seen: std::collections::HashSet<Id> = doomed.iter().copied().collect();
        let mut i = 0;
        while i < doomed.len() {
            if let Some(item) = self.item(doomed[i]) {
                let fresh: Vec<Id> = item.children.iter().copied().filter(|c| seen.insert(*c)).collect();
                doomed.extend(fresh);
            }
            i += 1;
        }
        // Every list is swept, since a corrupt file can hold an id twice. A short doomed list is
        // compared directly: a hash per child of a Today with thousands of tabs costs more.
        if doomed.len() <= 16 {
            for item in &mut self.items {
                item.children.retain(|c| !doomed.contains(c));
            }
        } else {
            for item in &mut self.items {
                item.children.retain(|c| !seen.contains(c));
            }
        }
        let mut taken = Vec::new();
        for d in &doomed {
            if let Some(pos) = ItemIndex::find(self.index.0.get_mut(), &self.items, *d) {
                taken.push(self.index.swap_remove(&mut self.items, pos));
            }
        }
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut d = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        d.extend_from_slice(&w.to_be_bytes());
        d.extend_from_slice(&h.to_be_bytes());
        d.extend_from_slice(&[8, 6, 0, 0, 0]);
        d
    }

    #[test]
    fn a_title_of_only_punctuation_gives_way_to_the_address() {
        let tab = SidebarItem::new_tab("https://www.inside.example.no/orders/42?token=x#top", "-", None);
        assert_eq!(tab.display_title(), "inside.example.no/orders/42");
        let tab = SidebarItem::new_tab("https://example.no/", " | ", None);
        assert_eq!(tab.display_title(), "example.no");
        // A title with a letter or digit stays, in any script.
        assert_eq!(SidebarItem::new_tab("https://example.no/", "Ordre – 42", None).display_title(), "Ordre – 42");
        assert_eq!(SidebarItem::new_tab("https://example.no/", "東京", None).display_title(), "東京");
        assert_eq!(address_label("file:///Users/a/b.html"), "/Users/a/b.html");
    }

    /// Cra's FolderIconLookTests: "More folder icons" off, every folder looks as in Arc.
    #[test]
    fn more_folder_icons_draws_an_emoji_and_replace_only_when_on() {
        let mut folder = SidebarItem::new_folder("Food", None);
        folder.set_folder_icon_pick(Some(FolderIconPick::Emoji("🍕".into())));
        folder.set_folder_icon_replaces(true);
        assert_eq!(folder.folder_icon_look(false), (None, false));
        assert_eq!(folder.folder_icon_look(true), (Some(FolderIconPick::Emoji("🍕".into())), true));
        folder.set_folder_icon_pick(Some(FolderIconPick::Arc(FolderSymbol::Star)));
        assert_eq!(folder.folder_icon_look(false), (Some(FolderIconPick::Arc(FolderSymbol::Star)), false));
        assert_eq!(folder.folder_icon_look(true), (Some(FolderIconPick::Arc(FolderSymbol::Star)), true));
        folder.set_folder_icon_replaces(false);
        assert_eq!(folder.folder_icon_replaces, None);
        assert!(!folder.folder_icon_look(true).1);
        // Nothing to stand in the folder's place: the folder.
        folder.set_folder_icon_replaces(true);
        folder.set_folder_icon_pick(None);
        assert_eq!(folder.folder_icon_look(true), (None, false));
    }

    #[test]
    fn an_emoji_has_a_picker_id_of_its_own_and_wins_over_a_symbol() {
        assert_eq!(FolderIconPick::Emoji("🍕".into()).picker_id(), "emoji:🍕");
        assert_eq!(FolderIconPick::from_picker_id("emoji:🍕"), Some(FolderIconPick::Emoji("🍕".into())));
        assert_eq!(FolderIconPick::from_picker_id("emoji:"), None);
        let mut folder = SidebarItem::new_folder("Both", None);
        folder.folder_system_symbol = Some("leaf.fill".into());
        folder.folder_symbol = Some(FolderSymbol::Star);
        folder.folder_emoji = Some("🌿".into());
        assert_eq!(folder.folder_icon_pick(), Some(FolderIconPick::Emoji("🌿".into())));
        folder.set_folder_icon_pick(Some(FolderIconPick::System("fork.knife".into())));
        assert!(folder.folder_emoji.is_none() && folder.folder_symbol.is_none());
    }

    #[test]
    fn only_a_small_png_is_a_stored_picture() {
        assert!(Space::is_stored_picture(&png(96, 96)));
        assert!(Space::is_stored_picture(&png(384, 200)));
        assert!(!Space::is_stored_picture(&png(385, 96)));
        assert!(!Space::is_stored_picture(&png(0, 96)));
        assert!(!Space::is_stored_picture(b"%PDF-1.7 not a picture at all"));
        assert!(!Space::is_stored_picture(b"<svg xmlns='http://www.w3.org/2000/svg'/>"));
        assert!(!Space::is_stored_picture(&png(96, 96)[..20]));
    }

    #[test]
    fn arcs_planet_pizza_and_skull_are_drawn_from_ionicons() {
        assert_eq!(SpaceIcon::ionicon("globe.americas.fill"), Some('\u{f472}'));
        assert_eq!(SpaceIcon::ionicon("birthday.cake.fill"), Some('\u{f46f}'));
        assert_eq!(SpaceIcon::ionicon("theatermasks.fill"), Some('\u{f52c}'));
        // Every other icon Arc's picker has is a real SF Symbol.
        assert_eq!(SpaceIcon::ionicon("star.fill"), None);
        assert_eq!(SpaceIcon::ionicon("leaf.fill"), None);
    }

    #[test]
    fn a_space_shows_its_picture_else_its_symbol_else_its_emoji() {
        let mut doc = SidebarDocument::fresh();
        let id = doc.spaces[0].id;
        let space = doc.spaces.iter_mut().find(|s| s.id == id).unwrap();
        space.emoji = "🌱".into();
        assert_eq!(space.icon(), SpaceIcon::Emoji("🌱"));
        space.symbol = Some("leaf.fill".into());
        assert_eq!(space.icon(), SpaceIcon::Symbol("leaf.fill"));
        let picture = png(96, 96);
        space.icon_image = Some(picture.clone());
        assert_eq!(space.icon(), SpaceIcon::Picture(&picture));
        // A picture that isn't one Cra stores is passed over.
        space.icon_image = Some(b"%PDF".to_vec());
        assert_eq!(space.icon(), SpaceIcon::Symbol("leaf.fill"));
        space.symbol = Some(String::new());
        space.emoji.clear();
        assert_eq!(space.icon(), SpaceIcon::None);
    }

    #[test]
    fn adds_and_removes_tabs() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let a = doc.add_tab(today, "https://a.example", true).unwrap();
        let b = doc.add_tab(today, "https://b.example", true).unwrap();
        let c = doc.add_tab(today, "https://c.example", false).unwrap();
        assert_eq!(doc.item(today).unwrap().children, vec![b, a, c]);
        assert_eq!(doc.item(a).unwrap().parent_id, Some(today));
        let folder = SidebarItem::new_folder("F", Some(today));
        let f = folder.id;
        doc.items.push(folder);
        doc.item_mut(today).unwrap().children.push(f);
        let inner = doc.add_tab(f, "https://in.example", true).unwrap();
        let taken = doc.remove_item(f);
        assert_eq!(taken.iter().map(|i| i.id).collect::<Vec<_>>(), vec![f, inner]);
        assert!(doc.item(inner).is_none());
        assert_eq!(doc.item(today).unwrap().children, vec![b, a, c]);
        assert!(doc.add_tab(Id::new(), "x", true).is_none());
        // A folder next to the closed tab is passed over for the tab beyond it.
        let folder = SidebarItem::new_folder("G", Some(today));
        let g = folder.id;
        doc.items.push(folder);
        doc.item_mut(today).unwrap().children.insert(1, g);
        assert_eq!(doc.item(today).unwrap().children, vec![b, g, a, c]);
    }

    #[test]
    fn children_that_loop_end() {
        let mut doc = SidebarDocument::fresh();
        let today = doc.spaces[0].today_container_id;
        let a = SidebarItem::new_folder("A", Some(today));
        let b = SidebarItem::new_folder("B", Some(a.id));
        let (a_id, b_id) = (a.id, b.id);
        doc.items.push(a);
        doc.items.push(b);
        doc.item_mut(today).unwrap().children.push(a_id);
        doc.item_mut(a_id).unwrap().children.push(b_id);
        // A corrupt file: B holds A again.
        doc.item_mut(b_id).unwrap().children.push(a_id);
        let tab = doc.add_tab(b_id, "https://t.example", false).unwrap();
        assert_eq!(doc.tabs_under(today).iter().map(|i| i.id).collect::<Vec<_>>(), vec![tab]);
        let taken = doc.remove_item(a_id);
        assert_eq!(taken.len(), 3);
        assert!(doc.item(today).unwrap().children.is_empty());
    }
}
