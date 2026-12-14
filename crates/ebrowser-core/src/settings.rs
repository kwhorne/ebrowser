//! `settings.json` (Cra's `AppSettings`): every switch in Settings, read the way Cra reads it.
//!
//! The decoder follows Cra's key by key. A key whose value has the wrong type fails the whole file
//! where Cra's does (`decodeIfPresent`), and is skipped where Cra's is lenient (`try?`): a newer
//! app's value must not cost someone all their settings. One-time migrations from older files run
//! as the file loads, as in Cra.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use serde::de::Error as _;
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::codec::{Id, Keys, Timestamp};
use crate::sidebar::GroupColor;
use crate::typed::SearchEngine;
use crate::url;

/// A simple enum saved as its case name.
macro_rules! string_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $variant:ident = $raw:literal),+ $(,)? } default $default:ident) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $($(#[$vm])* #[serde(rename = $raw)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub fn raw_value(self) -> &'static str {
                match self { $($name::$variant => $raw),+ }
            }
        }

        impl Default for $name {
            fn default() -> Self { $name::$default }
        }
    };
}

// MARK: - Auto-archive

/// Arc offers 12 hours to 30 days; 90 and 180 days are Cra's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum AutoArchiveThreshold {
    #[default]
    TwelveHours,
    TwentyFourHours,
    SevenDays,
    ThirtyDays,
    NinetyDays,
    OneHundredEightyDays,
}

impl AutoArchiveThreshold {
    pub const ALL: [AutoArchiveThreshold; 6] = [
        AutoArchiveThreshold::TwelveHours,
        AutoArchiveThreshold::TwentyFourHours,
        AutoArchiveThreshold::SevenDays,
        AutoArchiveThreshold::ThirtyDays,
        AutoArchiveThreshold::NinetyDays,
        AutoArchiveThreshold::OneHundredEightyDays,
    ];

    pub fn seconds(self) -> i64 {
        match self {
            AutoArchiveThreshold::TwelveHours => 12 * 3600,
            AutoArchiveThreshold::TwentyFourHours => 24 * 3600,
            AutoArchiveThreshold::SevenDays => 7 * 86400,
            AutoArchiveThreshold::ThirtyDays => 30 * 86400,
            AutoArchiveThreshold::NinetyDays => 90 * 86400,
            AutoArchiveThreshold::OneHundredEightyDays => 180 * 86400,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AutoArchiveThreshold::TwelveHours => "12 hours",
            AutoArchiveThreshold::TwentyFourHours => "24 hours",
            AutoArchiveThreshold::SevenDays => "7 days",
            AutoArchiveThreshold::ThirtyDays => "30 days",
            AutoArchiveThreshold::NinetyDays => "90 days",
            AutoArchiveThreshold::OneHundredEightyDays => "180 days",
        }
    }

    pub fn raw_value(self) -> &'static str {
        match self {
            AutoArchiveThreshold::TwelveHours => "twelveHours",
            AutoArchiveThreshold::TwentyFourHours => "twentyFourHours",
            AutoArchiveThreshold::SevenDays => "sevenDays",
            AutoArchiveThreshold::ThirtyDays => "thirtyDays",
            AutoArchiveThreshold::NinetyDays => "ninetyDays",
            AutoArchiveThreshold::OneHundredEightyDays => "oneHundredEightyDays",
        }
    }

    pub fn longer_than_arc(self) -> bool {
        self.seconds() > AutoArchiveThreshold::ThirtyDays.seconds()
    }

    pub fn days(self) -> i64 {
        self.seconds() / 86400
    }

    /// The shortest threshold that archives no sooner than `days`.
    pub fn from_days(days: i64) -> AutoArchiveThreshold {
        Self::ALL.into_iter().find(|t| t.seconds() >= days.saturating_mul(86400)).unwrap_or(AutoArchiveThreshold::OneHundredEightyDays)
    }
}

/// Cra 0.1.36 and older know Arc's four and set settings.json aside on any other value, so a
/// longer one is saved as 30 days with `autoArchiveDays` beside it.
/// `autoArchive`, and `autoArchiveDays` when the threshold is longer than Arc's.
fn archive_keys<S: Serializer>(t: &AutoArchiveThreshold, s: S) -> Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = s.serialize_map(None)?;
    map.serialize_entry("autoArchive", t)?;
    if t.longer_than_arc() {
        map.serialize_entry("autoArchiveDays", &t.days())?;
    }
    map.end()
}

impl Serialize for AutoArchiveThreshold {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let raw = if self.longer_than_arc() { AutoArchiveThreshold::ThirtyDays } else { *self };
        s.serialize_str(raw.raw_value())
    }
}

/// A value from a newer app loads as the longest one this app knows: it only ever archives later
/// than asked, never sooner.
impl<'de> Deserialize<'de> for AutoArchiveThreshold {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        Ok(Self::ALL.into_iter().find(|t| t.raw_value() == raw).unwrap_or(AutoArchiveThreshold::OneHundredEightyDays))
    }
}

// MARK: - Air Traffic Control

string_enum!(LinkMatchStyle { Equals = "equals", Contains = "contains" } default Contains);

/// Where a link from another app opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinkDestination {
    MostRecentSpace,
    Space(Id),
    /// In a Little Window, over `space` or, without one, the space in use.
    LittleWindow { space: Option<Id> },
}

impl LinkDestination {
    pub const LITTLE_WINDOW_IN_USE: LinkDestination = LinkDestination::LittleWindow { space: None };

    pub fn is_little_window(&self) -> bool {
        matches!(self, LinkDestination::LittleWindow { .. })
    }
}

impl Serialize for LinkDestination {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut inner = BTreeMap::new();
        let key = match self {
            LinkDestination::MostRecentSpace => "mostRecentSpace",
            LinkDestination::Space(id) => {
                inner.insert("_0", *id);
                "space"
            }
            LinkDestination::LittleWindow { space } => {
                if let Some(id) = space {
                    inner.insert("space", *id);
                }
                "littleWindow"
            }
        };
        let mut m = s.serialize_map(Some(1))?;
        m.serialize_entry(key, &inner)?;
        m.end()
    }
}

impl<'de> Deserialize<'de> for LinkDestination {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct SpaceCase {
            #[serde(rename = "_0")]
            id: Id,
        }
        #[derive(Deserialize)]
        struct LittleCase {
            space: Option<Id>,
        }
        let map = Map::<String, Value>::deserialize(d)?;
        if map.len() != 1 {
            return Err(D::Error::custom("Invalid number of keys found, expected one."));
        }
        let (key, value) = map.into_iter().next().unwrap();
        match key.as_str() {
            "mostRecentSpace" => {
                Map::<String, Value>::deserialize(value).map_err(D::Error::custom)?;
                Ok(LinkDestination::MostRecentSpace)
            }
            "space" => Ok(LinkDestination::Space(SpaceCase::deserialize(value).map_err(D::Error::custom)?.id)),
            "littleWindow" => {
                Ok(LinkDestination::LittleWindow { space: LittleCase::deserialize(value).map_err(D::Error::custom)?.space })
            }
            other => Err(D::Error::unknown_variant(other, &["mostRecentSpace", "space", "littleWindow"])),
        }
    }
}

/// One Air Traffic Control route: links that match go to `destination`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinkRoute {
    pub id: Id,
    #[serde(rename = "match")]
    pub match_style: LinkMatchStyle,
    pub text: String,
    pub destination: LinkDestination,
}

/// Arc's Google Meet route, which settings from before Air Traffic Control get. Its id is the same
/// for the whole run, as Cra's `static let` is.
pub static GOOGLE_MEET_ROUTE: LazyLock<LinkRoute> = LazyLock::new(|| LinkRoute {
    id: Id::new(),
    match_style: LinkMatchStyle::Contains,
    text: "meet.google.com".into(),
    destination: LinkDestination::MostRecentSpace,
});

impl LinkRoute {
    pub fn matches(&self, url: &str) -> bool {
        let want = Self::normalized(self.text.trim());
        if want.is_empty() {
            return false;
        }
        let have = Self::normalized(url);
        match self.match_style {
            LinkMatchStyle::Contains => have.contains(&want),
            LinkMatchStyle::Equals => Self::page(&have) == Self::page(&want),
        }
    }

    fn normalized(url: &str) -> String {
        let lower = url.to_lowercase();
        let s = lower.split_once("://").map_or(lower.as_str(), |(_, rest)| rest);
        s.strip_prefix("www.").unwrap_or(s).to_string()
    }

    fn page(s: &str) -> &str {
        let end = s.find(['?', '#']).unwrap_or(s.len());
        s[..end].trim_end_matches('/')
    }
}

// MARK: - Other values

string_enum!(WebAppLinkPolicy { OpenInBrowser = "openInCra", StayInApp = "stayInApp" } default OpenInBrowser);

string_enum!(TabSleepThreshold {
    FifteenMinutes = "fifteenMinutes",
    ThirtyMinutes = "thirtyMinutes",
    OneHour = "oneHour",
    TwoHours = "twoHours",
    FourHours = "fourHours",
    EightHours = "eightHours",
} default FourHours);

impl TabSleepThreshold {
    pub fn seconds(self) -> i64 {
        match self {
            TabSleepThreshold::FifteenMinutes => 15 * 60,
            TabSleepThreshold::ThirtyMinutes => 30 * 60,
            TabSleepThreshold::OneHour => 3600,
            TabSleepThreshold::TwoHours => 2 * 3600,
            TabSleepThreshold::FourHours => 4 * 3600,
            TabSleepThreshold::EightHours => 8 * 3600,
        }
    }
}

string_enum!(WebsiteAppearance { Automatic = "automatic", Light = "light", Dark = "dark" } default Automatic);
string_enum!(MediaFolder { Documents = "documents", Desktop = "desktop", Screenshots = "screenshots", Downloads = "downloads" } default Documents);
string_enum!(LittleWindowArchive { OneHour = "oneHour", SixHours = "sixHours", TwelveHours = "twelveHours" } default SixHours);

impl LittleWindowArchive {
    pub fn label(self) -> &'static str {
        match self {
            LittleWindowArchive::OneHour => "1 hour",
            LittleWindowArchive::SixHours => "6 hours (default)",
            LittleWindowArchive::TwelveHours => "12 hours",
        }
    }

    /// Whether a Little Window idle `idle_seconds` closes now, into the Archive; the key one is in use.
    pub fn expired(self, idle_seconds: f64, is_key: bool) -> bool {
        let rule = match self {
            LittleWindowArchive::OneHour => crate::peek::LittleWindowArchive::OneHour,
            LittleWindowArchive::SixHours => crate::peek::LittleWindowArchive::SixHours,
            LittleWindowArchive::TwelveHours => crate::peek::LittleWindowArchive::TwelveHours,
        };
        rule.expired(idle_seconds, is_key)
    }
}
string_enum!(NewTabOpens { CommandBar = "commandBar", HomePage = "homePage" } default CommandBar);
string_enum!(CalendarLinkTiming {
    Never = "never",
    OnStart = "onStart",
    TwoMinutes = "twoMinutes",
    FiveMinutes = "fiveMinutes",
    TenMinutes = "tenMinutes",
} default TwoMinutes);
string_enum!(NowPlayingTint { Arc = "arc", Theme = "theme" } default Arc);
string_enum!(NowPlayingStyle { Arc = "arc", Island = "island" } default Arc);
string_enum!(SidebarDensity { Arc = "arc", Compact = "compact" } default Arc);
string_enum!(ReaderFont { Serif = "serif", Sans = "sans" } default Serif);
string_enum!(ReaderWidth { Narrow = "narrow", Medium = "medium", Wide = "wide" } default Medium);
string_enum!(ReaderTheme { Automatic = "automatic", Light = "light", Sepia = "sepia", Dark = "dark" } default Automatic);
string_enum!(SidebarSide { Left = "left", Right = "right" } default Left);
string_enum!(CrashReportChoice { Ask = "ask", Send = "send", Never = "never" } default Ask);
string_enum!(NewDocumentApp {
    ConfluencePage = "confluencePage",
    GoogleDoc = "googleDoc",
    NotionPage = "notionPage",
    WordDoc = "wordDoc",
} default GoogleDoc);

/// Tab sizes (Cra's `TabSize`).
pub mod tab_size {
    pub const ARC_HEIGHT: f64 = 40.0;
    pub const ARC_TEXT: f64 = 14.0;
    pub const COMPACT_HEIGHT: f64 = 32.0;
}

impl SidebarDensity {
    pub fn tab_height(self) -> f64 {
        match self {
            SidebarDensity::Compact => tab_size::COMPACT_HEIGHT,
            SidebarDensity::Arc => tab_size::ARC_HEIGHT,
        }
    }
}

pub const PAGE_MARGIN_ARC: f64 = 10.0;
pub const READER_DEFAULT_SIZE: f64 = 19.0;
pub const FAVORITES_ARC_PER_ROW: i64 = 4;
pub const COMMAND_BAR_VISIBLE_ROWS: i64 = 5;
pub const COMMAND_BAR_MAX_SUGGESTIONS: i64 = 15;

pub fn clamped_favorites_per_row(n: i64) -> i64 {
    n.clamp(4, 8)
}

/// A site kept awake (Settings ▸ Tabs ▸ "Keep these sites active").
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepActiveSite {
    pub id: Id,
    pub host: String,
    pub includes_subdomains: bool,
}

impl<'de> Deserialize<'de> for KeepActiveSite {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(d)?;
        let k = Keys(&map);
        Ok(KeepActiveSite {
            id: k.lenient("id").unwrap_or_else(Id::new),
            host: k.required("host").map_err(D::Error::custom)?,
            includes_subdomains: k.lenient("includesSubdomains").unwrap_or(true),
        })
    }
}

/// Where downloads go for a profile.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadLocation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub ask_where_to_save: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_save_folder: Option<String>,
}

impl<'de> Deserialize<'de> for DownloadLocation {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(d)?;
        let k = Keys(&map);
        // Only absolute paths: anything else came from somewhere other than the app.
        let absolute = |p: Option<String>| p.filter(|p| p.starts_with('/'));
        Ok(DownloadLocation {
            folder: absolute(k.strict("folder").map_err(D::Error::custom)?),
            ask_where_to_save: k.strict("askWhereToSave").map_err(D::Error::custom)?.unwrap_or(false),
            last_save_folder: absolute(k.strict("lastSaveFolder").map_err(D::Error::custom)?),
        })
    }
}

impl DownloadLocation {
    /// The key a profile's location is saved under.
    pub fn key(profile_id: Option<Id>) -> String {
        profile_id.map_or_else(|| "Default".to_string(), |id| id.to_string())
    }
}

/// A site pinned to the home page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrequentSite {
    pub host: String,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DefaultBrowserTrial {
    pub started: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_app: Option<String>,
}

/// What the home page shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HomePageChoices {
    pub greeting: bool,
    pub sites: bool,
    pub pinned_sites: Vec<FrequentSite>,
    pub site_order: Vec<String>,
    pub whats_new: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whats_new_dismissed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub whats_new_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_browser_snoozed_until: Option<Timestamp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_browser_trial: Option<DefaultBrowserTrial>,
}

impl Default for HomePageChoices {
    fn default() -> Self {
        HomePageChoices {
            greeting: false,
            sites: false,
            pinned_sites: Vec::new(),
            site_order: Vec::new(),
            whats_new: true,
            whats_new_dismissed: None,
            whats_new_version: None,
            default_browser_snoozed_until: None,
            default_browser_trial: None,
        }
    }
}

impl<'de> Deserialize<'de> for HomePageChoices {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(d)?;
        let k = Keys(&map);
        let dflt = HomePageChoices::default();
        Ok(HomePageChoices {
            greeting: k.lenient("greeting").unwrap_or(dflt.greeting),
            sites: k.lenient("sites").unwrap_or(dflt.sites),
            // Site by site: one that doesn't read is dropped, not every card with it.
            pinned_sites: k
                .lenient::<Vec<Value>>("pinnedSites")
                .map(|sites| sites.into_iter().filter_map(|s| serde_json::from_value(s).ok()).collect())
                .unwrap_or(dflt.pinned_sites),
            site_order: k.lenient("siteOrder").unwrap_or(dflt.site_order),
            whats_new: k.lenient("whatsNew").unwrap_or(dflt.whats_new),
            whats_new_dismissed: k.lenient("whatsNewDismissed"),
            whats_new_version: k.lenient("whatsNewVersion"),
            default_browser_snoozed_until: k.lenient("defaultBrowserSnoozedUntil"),
            default_browser_trial: k.lenient("defaultBrowserTrial"),
        })
    }
}

// MARK: - The settings

/// `settings.json`. Field names are Cra's keys, in snake case; see the serde renames for the few
/// whose case doesn't follow.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    /// Written as `autoArchive`, with `autoArchiveDays` (90 or 180) beside it when longer than
    /// Arc's 30 days: both from this one value, so they can't disagree.
    #[serde(flatten, serialize_with = "archive_keys")]
    pub auto_archive: AutoArchiveThreshold,
    pub search_engine: SearchEngine,
    pub new_tabs_at_top: bool,
    pub new_tab_button_at_top: bool,
    pub new_tab_button_default_migrated: bool,
    pub show_status_bar: bool,
    pub show_toolbar: bool,
    pub toolbar_default_migrated: bool,
    #[serde(rename = "toolbarShowsFullURL")]
    pub toolbar_shows_full_url: bool,
    pub auto_hide_toolbar: bool,
    pub auto_hide_little_window_toolbar: bool,
    pub auto_hide_peek_toolbar: bool,
    pub has_seen_import_prompt: bool,
    pub developer_hosts: BTreeSet<String>,
    pub disabled_default_developer_hosts: BTreeSet<String>,
    pub ignore_cache_hosts: BTreeSet<String>,
    /// Cra's choice between Chrome-style and plain page hosting. Kept so the file reads back in Cra.
    pub chrome_engine: bool,
    pub side_panel_header_above: bool,
    pub extension_popups_attached_to_icon: bool,
    pub default_link_destination: LinkDestination,
    pub link_routes: Vec<LinkRoute>,
    pub app_links: WebAppLinkPolicy,
    pub peek_links_to_other_sites: bool,
    pub peek_in_every_tab: bool,
    pub peek_expand_in_source_tab: bool,
    pub peek_on_shift_click: bool,
    pub little_window_shortcut_everywhere: bool,
    pub little_window_on_option_command_click: bool,
    pub open_links_in_foreground: bool,
    pub split_more_panes: bool,
    pub split_grid: bool,
    pub split_stacks: bool,
    pub split_stacks_default_migrated: bool,
    pub split_middle_click_adds_pane: bool,
    pub group_command_clicked_links: bool,
    pub option_shift_click_opens_tab_in_group: bool,
    pub folder_cards: bool,
    pub site_icons_on_folders: bool,
    pub more_folder_icons: bool,
    pub recent_group_colors: Vec<GroupColor>,
    pub switch_tabs_from_behind: bool,
    pub tab_hover_card: bool,
    pub background_tabs_below_current: bool,
    pub folder_previews: bool,
    pub auto_picture_in_picture: bool,
    pub auto_picture_in_picture_on_space_switch: bool,
    pub fullscreen_videos_own_space: bool,
    pub auto_picture_in_picture_sites: BTreeMap<String, bool>,
    pub ad_away_enabled: bool,
    pub anudeep_enabled: bool,
    pub custom_blocklists: Vec<String>,
    pub disabled_custom_blocklists: Vec<String>,
    pub strict_lists_version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub personal_block_filters: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused_filter_hosts: Option<BTreeSet<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub favorite_badge_off_hosts: Option<BTreeSet<String>>,
    pub personal_filters_enabled: bool,
    pub haptic_feedback_on_reorder: bool,
    pub haptic_feedback_on_space_swipe: bool,
    pub swipe_between_spaces: bool,
    pub warn_before_quitting: bool,
    pub power_saving_mode: bool,
    pub power_saving_on_battery_only: bool,
    pub power_saving_low_battery_only: bool,
    pub keep_in_menu_bar: bool,
    pub auto_archive_enabled: bool,
    pub auto_archive_toast: bool,
    pub tab_sleep_timer_enabled: bool,
    pub tab_sleep_after: TabSleepThreshold,
    pub tab_sleep_on_memory_pressure: bool,
    pub translate_with_google: bool,
    pub keep_active_sites: Vec<KeepActiveSite>,
    pub https_only: bool,
    pub fingerprinting_protection: bool,
    pub website_appearance: WebsiteAppearance,
    pub sound_effects: bool,
    pub media_library_enabled: bool,
    pub media_folders: Vec<MediaFolder>,
    pub media_hidden: Vec<String>,
    pub little_window_archive_after: LittleWindowArchive,
    pub restore_windows: bool,
    pub start_on_new_tab: bool,
    pub new_tab_opens: NewTabOpens,
    pub home_hidden_sites: Vec<String>,
    pub home_page: HomePageChoices,
    pub share_theme_with_websites: bool,
    pub block_cookie_banners: bool,
    pub allow_apple_events_java_script: bool,
    pub page_top_window_drag: bool,
    pub boosts_enabled: bool,
    pub favorite_previews: bool,
    pub recent_pages_previews: bool,
    pub outlook_mail_previews: bool,
    pub outlook_calendar_previews: bool,
    pub notion_calendar_previews: bool,
    pub pull_request_previews: bool,
    pub favorite_logo_outline: bool,
    pub live_calendar: bool,
    pub calendar_hover_preview: bool,
    pub calendar_time_to_next_meeting: bool,
    pub calendar_meeting_link: CalendarLinkTiming,
    pub search_suggestions: bool,
    pub command_bar_current_space_only: bool,
    pub command_bar_recent_rows: i64,
    pub command_bar_rows: i64,
    pub command_bar_scope_migrated: bool,
    pub reopen_closed_tab_current_space_only: bool,
    pub reopen_closed_tab_keeps_selection: bool,
    pub fade_unloaded_pinned_tabs: bool,
    pub fade_unloaded_today_tabs: bool,
    pub reset_pinned_tabs_on_launch: bool,
    pub load_pinned_tabs_on_launch: bool,
    pub show_loaded_tabs_in_closed_folders: bool,
    pub command_bar_site_color: bool,
    pub edit_address_in_place: bool,
    pub suggestions_under_toolbar_address: bool,
    pub show_reader_button: bool,
    pub show_space_header: bool,
    pub show_space_header_on_single_space: bool,
    pub shared_favorites: bool,
    pub edge_to_edge_content: bool,
    pub edge_to_edge_rounded_corners: bool,
    pub page_margin: f64,
    pub darken_websites: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub light_websites: Option<Vec<KeepActiveSite>>,
    pub translucent_sidebar: bool,
    pub floating_sidebar_outline: bool,
    pub now_playing_tint: NowPlayingTint,
    pub now_playing_style: NowPlayingStyle,
    pub sidebar_player: bool,
    pub sidebar_density: SidebarDensity,
    pub tab_height: f64,
    pub tab_text_size: f64,
    pub narrow_sidebar: bool,
    pub favorites_per_row: i64,
    pub stretch_last_favorites_row: bool,
    pub reveal_hidden_sidebar_at_once: bool,
    pub library_click_beside_closes: bool,
    pub reader_font: ReaderFont,
    pub reader_text_size: f64,
    pub reader_width: ReaderWidth,
    pub reader_theme: ReaderTheme,
    pub sidebar_side: SidebarSide,
    pub perf_recording: bool,
    pub perf_hides_site_names: bool,
    pub tidy_tabs: bool,
    pub tidy_tab_titles: bool,
    pub tidy_downloads: bool,
    pub tidy_group_names: bool,
    pub group_auto_color: bool,
    pub group_emoji: bool,
    pub five_second_previews: bool,
    pub ask_on_page: bool,
    pub instant_links: bool,
    #[serde(rename = "chatGPTInCommandBar")]
    pub chat_gpt_in_command_bar: bool,
    pub notify_me: bool,
    pub download_locations: BTreeMap<String, DownloadLocation>,
    pub new_document_apps: BTreeMap<String, NewDocumentApp>,
    pub profile_auto_archive: BTreeMap<String, String>,
    /// Each profile's own search engine (Settings ▸ Profiles), by its id; Default's is
    /// `search_engine`. Cra keeps these in each profile's Chromium Preferences; ebrowser has no
    /// Chromium, so they are here, left out while there are none.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub profile_search_engine: BTreeMap<String, SearchEngine>,
    pub send_anonymous_data: bool,
    pub share_usage_stats: bool,
    pub crash_reports: CrashReportChoice,
    pub asked_to_share: bool,
    pub asked_to_star: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        AppSettings {
            auto_archive: AutoArchiveThreshold::TwelveHours,
            search_engine: SearchEngine::Google,
            new_tabs_at_top: true,
            new_tab_button_at_top: true,
            new_tab_button_default_migrated: true,
            show_status_bar: true,
            show_toolbar: false,
            toolbar_default_migrated: true,
            toolbar_shows_full_url: false,
            auto_hide_toolbar: false,
            auto_hide_little_window_toolbar: false,
            auto_hide_peek_toolbar: false,
            has_seen_import_prompt: false,
            developer_hosts: BTreeSet::new(),
            disabled_default_developer_hosts: BTreeSet::new(),
            ignore_cache_hosts: BTreeSet::new(),
            chrome_engine: true,
            side_panel_header_above: false,
            extension_popups_attached_to_icon: false,
            default_link_destination: LinkDestination::LITTLE_WINDOW_IN_USE,
            link_routes: vec![GOOGLE_MEET_ROUTE.clone()],
            app_links: WebAppLinkPolicy::OpenInBrowser,
            peek_links_to_other_sites: true,
            peek_in_every_tab: false,
            peek_expand_in_source_tab: false,
            peek_on_shift_click: true,
            little_window_shortcut_everywhere: true,
            little_window_on_option_command_click: false,
            open_links_in_foreground: false,
            split_more_panes: false,
            split_grid: false,
            split_stacks: true,
            split_stacks_default_migrated: true,
            split_middle_click_adds_pane: false,
            group_command_clicked_links: false,
            option_shift_click_opens_tab_in_group: false,
            folder_cards: false,
            site_icons_on_folders: true,
            more_folder_icons: false,
            recent_group_colors: Vec::new(),
            switch_tabs_from_behind: false,
            tab_hover_card: false,
            background_tabs_below_current: false,
            folder_previews: true,
            auto_picture_in_picture: true,
            auto_picture_in_picture_on_space_switch: false,
            fullscreen_videos_own_space: false,
            auto_picture_in_picture_sites: BTreeMap::new(),
            ad_away_enabled: true,
            anudeep_enabled: true,
            custom_blocklists: Vec::new(),
            disabled_custom_blocklists: Vec::new(),
            strict_lists_version: 1,
            personal_block_filters: None,
            paused_filter_hosts: None,
            favorite_badge_off_hosts: None,
            personal_filters_enabled: true,
            haptic_feedback_on_reorder: true,
            haptic_feedback_on_space_swipe: true,
            swipe_between_spaces: true,
            warn_before_quitting: false,
            power_saving_mode: false,
            power_saving_on_battery_only: false,
            power_saving_low_battery_only: false,
            keep_in_menu_bar: false,
            auto_archive_enabled: true,
            auto_archive_toast: true,
            tab_sleep_timer_enabled: true,
            tab_sleep_after: TabSleepThreshold::FourHours,
            tab_sleep_on_memory_pressure: false,
            translate_with_google: false,
            keep_active_sites: Vec::new(),
            https_only: false,
            fingerprinting_protection: false,
            website_appearance: WebsiteAppearance::Automatic,
            sound_effects: true,
            media_library_enabled: false,
            media_folders: MediaFolder::ALL.to_vec(),
            media_hidden: Vec::new(),
            little_window_archive_after: LittleWindowArchive::SixHours,
            restore_windows: true,
            start_on_new_tab: false,
            new_tab_opens: NewTabOpens::CommandBar,
            home_hidden_sites: Vec::new(),
            home_page: HomePageChoices::default(),
            share_theme_with_websites: true,
            block_cookie_banners: false,
            allow_apple_events_java_script: false,
            page_top_window_drag: true,
            boosts_enabled: true,
            favorite_previews: true,
            recent_pages_previews: true,
            outlook_mail_previews: true,
            outlook_calendar_previews: true,
            notion_calendar_previews: true,
            pull_request_previews: true,
            favorite_logo_outline: false,
            live_calendar: true,
            calendar_hover_preview: true,
            calendar_time_to_next_meeting: true,
            calendar_meeting_link: CalendarLinkTiming::TwoMinutes,
            search_suggestions: true,
            command_bar_current_space_only: true,
            command_bar_recent_rows: COMMAND_BAR_VISIBLE_ROWS,
            command_bar_rows: COMMAND_BAR_MAX_SUGGESTIONS,
            command_bar_scope_migrated: true,
            reopen_closed_tab_current_space_only: false,
            reopen_closed_tab_keeps_selection: false,
            fade_unloaded_pinned_tabs: false,
            fade_unloaded_today_tabs: false,
            reset_pinned_tabs_on_launch: false,
            load_pinned_tabs_on_launch: false,
            show_loaded_tabs_in_closed_folders: false,
            command_bar_site_color: false,
            edit_address_in_place: false,
            suggestions_under_toolbar_address: false,
            show_reader_button: false,
            show_space_header: true,
            show_space_header_on_single_space: true,
            shared_favorites: false,
            edge_to_edge_content: false,
            edge_to_edge_rounded_corners: false,
            page_margin: PAGE_MARGIN_ARC,
            darken_websites: false,
            light_websites: None,
            translucent_sidebar: false,
            floating_sidebar_outline: true,
            now_playing_tint: NowPlayingTint::Arc,
            now_playing_style: NowPlayingStyle::Arc,
            sidebar_player: true,
            sidebar_density: SidebarDensity::Arc,
            tab_height: tab_size::ARC_HEIGHT,
            tab_text_size: tab_size::ARC_TEXT,
            narrow_sidebar: false,
            favorites_per_row: FAVORITES_ARC_PER_ROW,
            stretch_last_favorites_row: false,
            reveal_hidden_sidebar_at_once: false,
            library_click_beside_closes: false,
            reader_font: ReaderFont::Serif,
            reader_text_size: READER_DEFAULT_SIZE,
            reader_width: ReaderWidth::Medium,
            reader_theme: ReaderTheme::Automatic,
            sidebar_side: SidebarSide::Left,
            perf_recording: true,
            perf_hides_site_names: false,
            tidy_tabs: true,
            tidy_tab_titles: false,
            tidy_downloads: false,
            tidy_group_names: false,
            group_auto_color: false,
            group_emoji: false,
            five_second_previews: false,
            ask_on_page: false,
            instant_links: false,
            chat_gpt_in_command_bar: false,
            notify_me: false,
            download_locations: BTreeMap::new(),
            new_document_apps: BTreeMap::new(),
            profile_auto_archive: BTreeMap::new(),
            profile_search_engine: BTreeMap::new(),
            send_anonymous_data: true,
            share_usage_stats: false,
            crash_reports: CrashReportChoice::Ask,
            asked_to_share: false,
            asked_to_star: false,
        }
    }
}

impl<'de> Deserialize<'de> for AppSettings {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(d)?;
        AppSettings::from_keys(&Keys(&map)).map_err(D::Error::custom)
    }
}

impl AppSettings {
    fn from_keys(k: &Keys) -> Result<AppSettings, String> {
        let mut s = AppSettings::default();
        // Strict reads with a default: `try c.decodeIfPresent(…) ?? default`.
        macro_rules! strict {
            ($key:literal, $default:expr) => {
                k.strict($key)?.unwrap_or($default)
            };
        }
        macro_rules! lenient {
            ($key:literal, $default:expr) => {
                k.lenient($key).unwrap_or($default)
            };
        }

        s.auto_archive = match k.lenient::<i64>("autoArchiveDays") {
            Some(days) => AutoArchiveThreshold::from_days(days),
            None => lenient!("autoArchive", AutoArchiveThreshold::TwelveHours),
        };
        s.search_engine = lenient!("searchEngine", SearchEngine::Google);
        s.new_tabs_at_top = strict!("newTabsAtTop", true);
        // Cra 0.1.15–0.1.23 saved the New Tab row below Today for everyone; without the mark it goes back above.
        if k.strict::<bool>("newTabButtonDefaultMigrated")? == Some(true) {
            s.new_tab_button_at_top = strict!("newTabButtonAtTop", true);
        }
        s.show_status_bar = strict!("showStatusBar", true);
        // Without the mark, `show_toolbar` waits for `migrate_toolbar_default`.
        s.toolbar_default_migrated = k.strict::<bool>("toolbarDefaultMigrated")? == Some(true);
        if s.toolbar_default_migrated {
            s.show_toolbar = strict!("showToolbar", false);
        }
        s.toolbar_shows_full_url = strict!("toolbarShowsFullURL", false);
        s.auto_hide_toolbar = strict!("autoHideToolbar", false);
        s.auto_hide_little_window_toolbar = strict!("autoHideLittleWindowToolbar", false);
        s.auto_hide_peek_toolbar = strict!("autoHidePeekToolbar", false);
        s.has_seen_import_prompt = strict!("hasSeenImportPrompt", false);
        s.developer_hosts = strict!("developerHosts", BTreeSet::new());
        s.disabled_default_developer_hosts = strict!("disabledDefaultDeveloperHosts", BTreeSet::new());
        s.ignore_cache_hosts = strict!("ignoreCacheHosts", BTreeSet::new());
        s.chrome_engine = strict!("chromeEngine", true);
        s.side_panel_header_above = strict!("sidePanelHeaderAbove", false);
        s.extension_popups_attached_to_icon = strict!("extensionPopupsAttachedToIcon", false);
        s.auto_picture_in_picture = strict!("autoPictureInPicture", true);
        s.auto_picture_in_picture_on_space_switch = strict!("autoPictureInPictureOnSpaceSwitch", false);
        s.fullscreen_videos_own_space = strict!("fullscreenVideosOwnSpace", false);
        s.auto_picture_in_picture_sites = lenient!("autoPictureInPictureSites", BTreeMap::new());

        // Before two lists, one switch: blockAdsAndTrackers.
        let old_master: bool = strict!("blockAdsAndTrackers", true);
        s.ad_away_enabled = strict!("adAwayEnabled", old_master);
        s.anudeep_enabled = strict!("anudeepEnabled", old_master);
        s.disabled_custom_blocklists = lenient!("disabledCustomBlocklists", Vec::new());
        s.personal_block_filters = k.strict("personalBlockFilters")?;
        let addresses: Vec<String> = lenient!("customBlocklists", Vec::new());
        s.paused_filter_hosts = k.strict("pausedFilterHosts")?;
        s.favorite_badge_off_hosts = k.strict("favoriteBadgeOffHosts")?;
        let previous_personal_setting: Option<bool> = k.strict("personalFiltersEnabled")?;
        let legacy_master_off = !k.has("adAwayEnabled") && !k.has("anudeepEnabled") && !old_master;
        s.personal_filters_enabled = previous_personal_setting.unwrap_or(!legacy_master_off);
        s.custom_blocklists = addresses;
        s.strict_lists_version = strict!("strictListsVersion", 0);
        s.upgrade_strict_lists();
        if legacy_master_off {
            for address in s.custom_blocklists.clone() {
                s.set_filter_list(&address, false);
            }
        }

        match k.lenient::<LinkDestination>("defaultLinkDestination") {
            Some(d) => s.default_link_destination = d,
            // Arc's "Links from other apps open in Little Arc" switch.
            None => s.set_open_external_links_in_little_window(strict!("openExternalLinksInLittleWindow", true)),
        }
        // Settings from before Air Traffic Control get Arc's Google Meet route once.
        s.link_routes =
            if k.has("linkRoutes") { lenient!("linkRoutes", Vec::new()) } else { vec![GOOGLE_MEET_ROUTE.clone()] };
        s.peek_links_to_other_sites = strict!("peekLinksToOtherSites", true);
        s.app_links = lenient!("appLinks", WebAppLinkPolicy::OpenInBrowser);
        s.peek_in_every_tab = strict!("peekInEveryTab", false);
        s.peek_expand_in_source_tab = strict!("peekExpandInSourceTab", false);
        s.peek_on_shift_click = strict!("peekOnShiftClick", true);
        s.little_window_shortcut_everywhere = strict!("littleWindowShortcutEverywhere", true);
        s.little_window_on_option_command_click = strict!("littleWindowOnOptionCommandClick", false);
        s.open_links_in_foreground = strict!("openLinksInForeground", false);
        s.split_more_panes = strict!("splitMorePanes", false);
        s.split_grid = strict!("splitGrid", false);
        // 0.1.68 saved splitStacks off for everyone; without the mark it turns on once.
        if k.strict::<bool>("splitStacksDefaultMigrated")? == Some(true) {
            s.split_stacks = strict!("splitStacks", true);
        }
        s.split_middle_click_adds_pane = strict!("splitMiddleClickAddsPane", false);
        s.group_command_clicked_links = strict!("groupCommandClickedLinks", false);
        s.option_shift_click_opens_tab_in_group = strict!("optionShiftClickOpensTabInGroup", false);
        s.folder_cards = strict!("folderCards", false);
        s.more_folder_icons = strict!("moreFolderIcons", false);
        s.site_icons_on_folders = strict!("siteIconsOnFolders", true);
        // A colour this app can't read is left out, not a settings.json that can't be read.
        s.recent_group_colors = k
            .lenient::<Vec<String>>("recentGroupColors")
            .map(|c| c.iter().filter_map(|r| GroupColor::from_raw_value(r)).collect())
            .unwrap_or_default();
        s.switch_tabs_from_behind = strict!("switchTabsFromBehind", false);
        s.tab_hover_card = strict!("tabHoverCard", false);
        s.background_tabs_below_current = strict!("backgroundTabsBelowCurrent", false);
        s.folder_previews = strict!("folderPreviews", true);
        s.haptic_feedback_on_reorder = strict!("hapticFeedbackOnReorder", true);
        s.haptic_feedback_on_space_swipe = strict!("hapticFeedbackOnSpaceSwipe", true);
        s.swipe_between_spaces = strict!("swipeBetweenSpaces", true);
        s.warn_before_quitting = strict!("warnBeforeQuitting", false);
        s.power_saving_mode = strict!("powerSavingMode", false);
        s.power_saving_on_battery_only = strict!("powerSavingOnBatteryOnly", false);
        s.power_saving_low_battery_only = strict!("powerSavingLowBatteryOnly", false);
        s.keep_in_menu_bar = strict!("keepInMenuBar", false);
        s.auto_archive_enabled = strict!("autoArchiveEnabled", true);
        s.auto_archive_toast = lenient!("autoArchiveToast", true);
        s.tab_sleep_timer_enabled = strict!("tabSleepTimerEnabled", true);
        s.tab_sleep_after = lenient!("tabSleepAfter", TabSleepThreshold::FourHours);
        s.tab_sleep_on_memory_pressure = strict!("tabSleepOnMemoryPressure", false);
        s.translate_with_google = lenient!("translateWithGoogle", false);
        s.keep_active_sites = lenient!("keepActiveSites", Vec::new());
        s.https_only = strict!("httpsOnly", false);
        s.fingerprinting_protection = strict!("fingerprintingProtection", false);
        s.website_appearance = lenient!("websiteAppearance", WebsiteAppearance::Automatic);
        s.sound_effects = strict!("soundEffects", true);
        s.media_library_enabled = strict!("mediaLibraryEnabled", false);
        s.media_folders = lenient!("mediaFolders", MediaFolder::ALL.to_vec());
        s.media_hidden = lenient!("mediaHidden", Vec::new());
        s.little_window_archive_after = lenient!("littleWindowArchiveAfter", LittleWindowArchive::SixHours);
        s.restore_windows = strict!("restoreWindows", true);
        s.start_on_new_tab = strict!("startOnNewTab", false);
        s.new_tab_opens = lenient!("newTabOpens", NewTabOpens::CommandBar);
        s.home_hidden_sites = lenient!("homeHiddenSites", Vec::new());
        s.home_page = lenient!("homePage", HomePageChoices::default());
        s.share_theme_with_websites = strict!("shareThemeWithWebsites", true);
        s.block_cookie_banners = strict!("blockCookieBanners", false);
        s.allow_apple_events_java_script = strict!("allowAppleEventsJavaScript", false);
        s.page_top_window_drag = strict!("pageTopWindowDrag", true);
        s.boosts_enabled = strict!("boostsEnabled", true);
        s.favorite_previews = strict!("favoritePreviews", true);
        s.recent_pages_previews = strict!("recentPagesPreviews", true);
        s.outlook_mail_previews = strict!("outlookMailPreviews", true);
        s.outlook_calendar_previews = strict!("outlookCalendarPreviews", true);
        s.notion_calendar_previews = strict!("notionCalendarPreviews", true);
        s.pull_request_previews = strict!("pullRequestPreviews", true);
        s.favorite_logo_outline = strict!("favoriteLogoOutline", false);
        s.live_calendar = strict!("liveCalendar", true);
        s.calendar_hover_preview = strict!("calendarHoverPreview", true);
        s.calendar_time_to_next_meeting = strict!("calendarTimeToNextMeeting", true);
        s.calendar_meeting_link = lenient!("calendarMeetingLink", CalendarLinkTiming::TwoMinutes);
        s.search_suggestions = strict!("searchSuggestions", true);
        if k.strict::<bool>("commandBarScopeMigrated")? == Some(true) {
            s.command_bar_current_space_only = strict!("commandBarCurrentSpaceOnly", true);
        }
        s.reopen_closed_tab_current_space_only = strict!("reopenClosedTabCurrentSpaceOnly", false);
        s.command_bar_recent_rows = lenient!("commandBarRecentRows", COMMAND_BAR_VISIBLE_ROWS);
        s.command_bar_rows = lenient!("commandBarRows", COMMAND_BAR_MAX_SUGGESTIONS);
        s.reopen_closed_tab_keeps_selection = strict!("reopenClosedTabKeepsSelection", false);
        s.fade_unloaded_pinned_tabs = strict!("fadeUnloadedPinnedTabs", false);
        s.fade_unloaded_today_tabs = strict!("fadeUnloadedTodayTabs", false);
        s.reset_pinned_tabs_on_launch = strict!("resetPinnedTabsOnLaunch", false);
        s.load_pinned_tabs_on_launch = strict!("loadPinnedTabsOnLaunch", false);
        s.show_loaded_tabs_in_closed_folders = strict!("showLoadedTabsInClosedFolders", false);
        s.command_bar_site_color = strict!("commandBarSiteColor", false);
        s.edit_address_in_place = strict!("editAddressInPlace", false);
        s.suggestions_under_toolbar_address = strict!("suggestionsUnderToolbarAddress", false);
        s.show_reader_button = strict!("showReaderButton", false);
        s.show_space_header_on_single_space = strict!("showSpaceHeaderOnSingleSpace", true);
        s.show_space_header = lenient!("showSpaceHeader", true);
        s.shared_favorites = strict!("sharedFavorites", false);
        s.edge_to_edge_content = strict!("edgeToEdgeContent", false);
        s.edge_to_edge_rounded_corners = strict!("edgeToEdgeRoundedCorners", false);
        s.page_margin = lenient!("pageMargin", PAGE_MARGIN_ARC);
        s.darken_websites = strict!("darkenWebsites", false);
        s.light_websites = k.lenient("lightWebsites");
        s.translucent_sidebar = strict!("translucentSidebar", false);
        s.floating_sidebar_outline = strict!("floatingSidebarOutline", true);
        s.now_playing_tint = lenient!("nowPlayingTint", NowPlayingTint::Arc);
        s.now_playing_style = lenient!("nowPlayingStyle", NowPlayingStyle::Arc);
        s.sidebar_player = lenient!("sidebarPlayer", true);
        s.sidebar_density = lenient!("sidebarDensity", SidebarDensity::Arc);
        // Cra 0.1.60 saved only the switch: Compact tabs on loads as a 32 pt tab height.
        s.tab_height = lenient!("tabHeight", s.sidebar_density.tab_height());
        s.tab_text_size = lenient!("tabTextSize", tab_size::ARC_TEXT);
        s.narrow_sidebar = strict!("narrowSidebar", false);
        s.favorites_per_row = clamped_favorites_per_row(lenient!("favoritesPerRow", FAVORITES_ARC_PER_ROW));
        s.stretch_last_favorites_row = lenient!("stretchLastFavoritesRow", false);
        s.reveal_hidden_sidebar_at_once = strict!("revealHiddenSidebarAtOnce", false);
        s.library_click_beside_closes = strict!("libraryClickBesideCloses", false);
        s.reader_font = lenient!("readerFont", ReaderFont::Serif);
        s.reader_text_size = lenient!("readerTextSize", READER_DEFAULT_SIZE);
        s.reader_width = lenient!("readerWidth", ReaderWidth::Medium);
        s.reader_theme = lenient!("readerTheme", ReaderTheme::Automatic);
        s.sidebar_side = lenient!("sidebarSide", SidebarSide::Left);
        s.perf_recording = strict!("perfRecording", true);
        s.perf_hides_site_names = strict!("perfHidesSiteNames", false);
        s.tidy_tabs = strict!("tidyTabs", true);
        s.tidy_tab_titles = strict!("tidyTabTitles", false);
        s.tidy_downloads = strict!("tidyDownloads", false);
        s.tidy_group_names = strict!("tidyGroupNames", false);
        s.group_auto_color = strict!("groupAutoColor", false);
        s.group_emoji = strict!("groupEmoji", false);
        s.five_second_previews = strict!("fiveSecondPreviews", false);
        s.ask_on_page = strict!("askOnPage", false);
        s.instant_links = strict!("instantLinks", false);
        s.chat_gpt_in_command_bar = strict!("chatGPTInCommandBar", false);
        s.notify_me = strict!("notifyMe", false);
        s.download_locations = lenient!("downloadLocations", BTreeMap::new());
        // An app this version doesn't know is left out.
        s.new_document_apps = k
            .lenient::<BTreeMap<String, String>>("newDocumentApps")
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(key, raw)| NewDocumentApp::ALL.iter().find(|a| a.raw_value() == raw).map(|a| (key, *a)))
            .collect();
        s.profile_auto_archive = lenient!("profileAutoArchive", BTreeMap::new());
        // One unknown engine drops only itself.
        s.profile_search_engine = lenient!("profileSearchEngine", BTreeMap::<String, Value>::new())
            .into_iter()
            .filter_map(|(k, v)| Some((k, serde_json::from_value(v).ok()?)))
            .collect();
        s.send_anonymous_data = strict!("sendAnonymousData", true);
        s.share_usage_stats = strict!("shareUsageStats", false);
        s.crash_reports = lenient!("crashReports", CrashReportChoice::Ask);
        s.asked_to_share = strict!("askedToShare", false);
        s.asked_to_star = strict!("askedToStar", false);
        Ok(s)
    }

    pub fn auto_archive_days(&self) -> Option<i64> {
        self.auto_archive.longer_than_arc().then(|| self.auto_archive.days())
    }

    /// The engine profile `profile`'s spaces search with, unless a space has its own: the
    /// profile's pick, else Settings' (ProfileSearchEngine: a profile without one follows it).
    pub fn search_engine_for(&self, profile: Option<Id>) -> SearchEngine {
        profile.and_then(|p| self.profile_search_engine.get(&DownloadLocation::key(Some(p))).copied()).unwrap_or(self.search_engine)
    }

    /// A profile's own engine, or None to follow Default's (Settings ▸ General).
    pub fn set_search_engine_for(&mut self, profile: Id, engine: Option<SearchEngine>) {
        let key = DownloadLocation::key(Some(profile));
        match engine {
            Some(e) => {
                self.profile_search_engine.insert(key, e);
            }
            None => {
                self.profile_search_engine.remove(&key);
            }
        }
    }

    /// The profile's own engine, None while it follows Default's.
    pub fn own_search_engine(&self, profile: Id) -> Option<SearchEngine> {
        self.profile_search_engine.get(&DownloadLocation::key(Some(profile))).copied()
    }

    pub fn set_auto_archive(&mut self, threshold: AutoArchiveThreshold) {
        self.auto_archive = threshold;
    }

    /// Arc's "Links from other apps open in Little Arc".
    pub fn open_external_links_in_little_window(&self) -> bool {
        self.default_link_destination.is_little_window()
    }

    pub fn set_open_external_links_in_little_window(&mut self, on: bool) {
        if on != self.open_external_links_in_little_window() {
            self.default_link_destination =
                if on { LinkDestination::LITTLE_WINDOW_IN_USE } else { LinkDestination::MostRecentSpace };
        }
    }

    /// Where a link from another app opens: the first route that matches, else the default.
    pub fn destination_for_external_url(&self, url: &str) -> LinkDestination {
        self.link_routes.iter().find(|r| r.matches(url)).map_or(self.default_link_destination, |r| r.destination)
    }

    /// Arc's toolbar preference, read once for settings from before the mark. Never on a first launch.
    pub fn migrate_toolbar_default(&mut self, arc_shows_toolbar: impl FnOnce() -> Option<bool>) {
        if self.toolbar_default_migrated {
            return;
        }
        self.show_toolbar = arc_shows_toolbar().unwrap_or(false);
        self.toolbar_default_migrated = true;
    }

    pub fn block_ads_and_trackers(&self) -> bool {
        self.ad_away_enabled || self.anudeep_enabled
    }

    pub fn set_block_ads_and_trackers(&mut self, on: bool) {
        self.ad_away_enabled = on;
        self.anudeep_enabled = on;
    }

    /// The host a per-site setting is kept under: lower case, without "www.".
    pub fn site_key(url: &str) -> Option<String> {
        // Only a leading "www.": sub.www.localhost stays itself.
        url::host(url).map(|h| {
            let h = h.to_lowercase();
            h.strip_prefix("www.").map(str::to_string).unwrap_or(h)
        })
    }

    pub fn is_default_developer_host(host: &str) -> bool {
        host == "localhost" || host == "127.0.0.1" || host.ends_with(".localhost")
    }

    /// Arc's per-site Developer Mode: local servers start in it.
    pub fn is_developer_mode(&self, url: &str) -> bool {
        let Some(k) = Self::site_key(url) else { return false };
        self.developer_hosts.contains(&k)
            || (Self::is_default_developer_host(&k) && !self.disabled_default_developer_hosts.contains(&k))
    }

    pub fn toggle_developer_mode(&mut self, url: &str) {
        let Some(k) = Self::site_key(url) else { return };
        let on = self.is_developer_mode(url);
        if Self::is_default_developer_host(&k) {
            self.developer_hosts.remove(&k);
            if on {
                self.disabled_default_developer_hosts.insert(k);
            } else {
                self.disabled_default_developer_hosts.remove(&k);
            }
        } else if on {
            self.developer_hosts.remove(&k);
        } else {
            self.developer_hosts.insert(k);
        }
    }

    /// The toolbar shows above `url`'s page: always with Show Toolbar on, else in Developer Mode.
    pub fn shows_bar_above(&self, url: Option<&str>) -> bool {
        self.show_toolbar || url.is_some_and(|u| self.is_developer_mode(u))
    }

    pub fn allows_auto_picture_in_picture(&self, url: &str) -> bool {
        Self::site_key(url)
            .and_then(|k| self.auto_picture_in_picture_sites.get(&k).copied())
            .unwrap_or(self.auto_picture_in_picture)
    }

    pub fn toggle_auto_picture_in_picture(&mut self, url: &str) {
        let Some(k) = Self::site_key(url) else { return };
        let on = !self.allows_auto_picture_in_picture(url);
        if on == self.auto_picture_in_picture {
            self.auto_picture_in_picture_sites.remove(&k);
        } else {
            self.auto_picture_in_picture_sites.insert(k, on);
        }
    }

    pub fn download_location(&self, profile_id: Option<Id>) -> DownloadLocation {
        self.download_locations.get(&DownloadLocation::key(profile_id)).cloned().unwrap_or_default()
    }

    pub fn set_download_location(&mut self, location: DownloadLocation, profile_id: Option<Id>) {
        let key = DownloadLocation::key(profile_id);
        if location == DownloadLocation::default() {
            self.download_locations.remove(&key);
        } else {
            self.download_locations.insert(key, location);
        }
    }
}
