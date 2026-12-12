//! `windows.json` (Cra's `WindowPrefs` and `WindowSession`): the open windows, each with its
//! space and the tab it shows in every space, and what the sidebar remembers across windows.

use std::collections::{BTreeMap, BTreeSet};

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::codec::{Id, Keys, id_map};
use crate::url;

/// One window as it was at quit.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowSession {
    pub id: Id,
    #[serde(skip_serializing_if = "Option::is_none", rename = "focusedSpaceID")]
    pub focused_space_id: Option<Id>,
    /// The tab each space shows in this window.
    #[serde(with = "id_map")]
    pub selected_tab_per_space: BTreeMap<Id, Id>,
    /// `NSStringFromRect`: "{{x, y}, {width, height}}".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    pub sidebar_visible: bool,
    /// Quit in macOS full screen: opens in full screen again.
    pub full_screen: bool,
    /// Saved, but never read back: incognito windows are left out of what is saved.
    pub is_incognito: bool,
}

impl Default for WindowSession {
    fn default() -> Self {
        WindowSession {
            id: Id::new(),
            focused_space_id: None,
            selected_tab_per_space: BTreeMap::new(),
            frame: None,
            sidebar_visible: true,
            full_screen: false,
            is_incognito: false,
        }
    }
}

impl<'de> Deserialize<'de> for WindowSession {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(d)?;
        let k = Keys(&map);
        let e = D::Error::custom;
        Ok(WindowSession {
            id: k.strict("id").map_err(e)?.unwrap_or_else(Id::new),
            focused_space_id: k.strict("focusedSpaceID").map_err(e)?,
            selected_tab_per_space: k.strict::<id_map::IdMap<Id>>("selectedTabPerSpace").map_err(e)?.unwrap_or_default().0,
            frame: k.strict("frame").map_err(e)?,
            sidebar_visible: k.strict("sidebarVisible").map_err(e)?.unwrap_or(true),
            full_screen: k.strict("fullScreen").map_err(e)?.unwrap_or(false),
            is_incognito: false,
        })
    }
}

/// The profile picked for each site in a Little Window (Arc: domainToProfilePreferences).
/// Saved as site → profile id, or "default" for the Default profile.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SiteProfiles {
    by_site: BTreeMap<String, String>,
}

/// A profile remembered for a site: `id` None is the Default profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RememberedProfile {
    pub id: Option<Id>,
}

impl SiteProfiles {
    const DEFAULT_KEY: &'static str = "default";

    /// The host a pick is kept under: lower case, without "www.".
    pub fn site_of(url: &str) -> Option<String> {
        let host = url::host(url)?.to_lowercase();
        Some(host.strip_prefix("www.").map(str::to_string).unwrap_or(host))
    }

    fn key(profile: Option<Id>) -> String {
        profile.map_or_else(|| Self::DEFAULT_KEY.to_string(), |id| id.to_string())
    }

    pub fn profile_for(&self, url: &str) -> Option<RememberedProfile> {
        let key = self.by_site.get(&Self::site_of(url)?)?;
        if key == Self::DEFAULT_KEY {
            return Some(RememberedProfile { id: None });
        }
        key.parse().ok().map(|id| RememberedProfile { id: Some(id) })
    }

    pub fn remember(&mut self, profile: Option<Id>, url: &str) {
        if let Some(site) = Self::site_of(url) {
            self.by_site.insert(site, Self::key(profile));
        }
    }
}

/// `windows.json`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowPrefs {
    pub sidebar_width: f64,
    pub expanded_folders: BTreeSet<Id>,
    /// Tidy Tabs groups closed on Open folders on cards.
    pub collapsed_tab_groups: BTreeSet<Id>,
    pub collapsed_pinned_spaces: BTreeSet<Id>,
    pub favorites_empty_state_dismissed: BTreeSet<Id>,
    pub search_suggestions_notice_dismissed: bool,
    /// The tabs a closed folder shows while it is peeked open.
    #[serde(with = "id_map")]
    pub peeked_folders: BTreeMap<Id, Vec<Id>>,
    pub windows: Vec<WindowSession>,
    /// `NSStringFromSize` of the last Little Window.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub little_window_size: Option<String>,
    /// The sidebar choice made last, which a new window takes.
    pub sidebar_visible_in_new_windows: bool,
    pub site_profiles: SiteProfiles,
}

impl WindowPrefs {
    pub const DEFAULT_SIDEBAR_WIDTH: f64 = 328.0;

    /// What is saved: incognito windows leave no trace.
    pub fn without_incognito(&self) -> WindowPrefs {
        let mut p = self.clone();
        p.windows.retain(|w| !w.is_incognito);
        p
    }

    pub fn window(&self, id: Id) -> Option<&WindowSession> {
        self.windows.iter().find(|w| w.id == id)
    }

    pub fn window_mut(&mut self, id: Id) -> Option<&mut WindowSession> {
        self.windows.iter_mut().find(|w| w.id == id)
    }
}

impl Default for WindowPrefs {
    fn default() -> Self {
        WindowPrefs {
            sidebar_width: Self::DEFAULT_SIDEBAR_WIDTH,
            expanded_folders: BTreeSet::new(),
            collapsed_tab_groups: BTreeSet::new(),
            collapsed_pinned_spaces: BTreeSet::new(),
            favorites_empty_state_dismissed: BTreeSet::new(),
            search_suggestions_notice_dismissed: false,
            peeked_folders: BTreeMap::new(),
            windows: vec![WindowSession::default()],
            little_window_size: None,
            sidebar_visible_in_new_windows: true,
            site_profiles: SiteProfiles::default(),
        }
    }
}

impl<'de> Deserialize<'de> for WindowPrefs {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let map = Map::<String, Value>::deserialize(d)?;
        let k = Keys(&map);
        let e = D::Error::custom;
        // Window by window: one that can't be read costs only itself.
        let saved: Vec<WindowSession> = map
            .get("windows")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|w| serde_json::from_value(w.clone()).ok()).collect())
            .unwrap_or_default();
        let windows = match saved {
            saved if !saved.is_empty() => saved,
            // Single-window builds kept the window's state at the top level.
            _ => vec![WindowSession {
                focused_space_id: k.strict("focusedSpaceID").map_err(e)?,
                selected_tab_per_space: k
                    .strict::<id_map::IdMap<Id>>("selectedTabPerSpace")
                    .map_err(e)?
                    .unwrap_or_default()
                    .0,
                frame: k.strict("windowFrame").map_err(e)?,
                sidebar_visible: k.strict("sidebarVisible").map_err(e)?.unwrap_or(true),
                ..WindowSession::default()
            }],
        };
        // Files from before the choice carry none: the first saved window's sidebar stands in for it.
        let first_sidebar = windows.first().is_none_or(|w| w.sidebar_visible);
        Ok(WindowPrefs {
            sidebar_width: k.strict("sidebarWidth").map_err(e)?.unwrap_or(Self::DEFAULT_SIDEBAR_WIDTH),
            expanded_folders: k.strict("expandedFolders").map_err(e)?.unwrap_or_default(),
            collapsed_tab_groups: k.strict("collapsedTabGroups").map_err(e)?.unwrap_or_default(),
            collapsed_pinned_spaces: k.strict("collapsedPinnedSpaces").map_err(e)?.unwrap_or_default(),
            favorites_empty_state_dismissed: k.strict("favoritesEmptyStateDismissed").map_err(e)?.unwrap_or_default(),
            search_suggestions_notice_dismissed: k.strict("searchSuggestionsNoticeDismissed").map_err(e)?.unwrap_or(false),
            peeked_folders: k.lenient::<id_map::IdMap<Vec<Id>>>("peekedFolders").unwrap_or_default().0,
            little_window_size: k.strict("littleWindowSize").map_err(e)?,
            sidebar_visible_in_new_windows: k.strict("sidebarVisibleInNewWindows").map_err(e)?.unwrap_or(first_sidebar),
            // An unreadable entry costs only the picks, not the windows.
            site_profiles: k.lenient("siteProfiles").unwrap_or_default(),
            windows,
        })
    }
}

/// A window frame as `NSStringFromRect` writes it and `NSRectFromString` reads it:
/// "{{x, y}, {width, height}}".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl FrameRect {
    pub fn to_ns_string(self) -> String {
        fn g(v: f64) -> String {
            if v.fract() == 0.0 && v.abs() < 1e15 { format!("{}", v as i64) } else { format!("{v}") }
        }
        format!("{{{{{}, {}}}, {{{}, {}}}}}", g(self.x), g(self.y), g(self.width), g(self.height))
    }

    /// The four numbers in order, as `NSRectFromString` takes them; None unless there are four
    /// and the size is positive.
    pub fn parse(s: &str) -> Option<FrameRect> {
        let numbers: Vec<f64> = s
            .split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E'))
            .filter(|p| !p.is_empty())
            .map(|p| p.parse::<f64>())
            .collect::<Result<_, _>>()
            .ok()?;
        let [x, y, width, height] = numbers[..] else { return None };
        // 1e999 reads as infinity: no window is that big or that far.
        let finite = numbers.iter().all(|n| n.is_finite());
        (finite && width > 0.0 && height > 0.0).then_some(FrameRect { x, y, width, height })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_read_and_write_as_appkit_does() {
        let f = FrameRect::parse("{{100, 100}, {1400, 880}}").unwrap();
        assert_eq!(f, FrameRect { x: 100.0, y: 100.0, width: 1400.0, height: 880.0 });
        assert_eq!(f.to_ns_string(), "{{100, 100}, {1400, 880}}");
        assert_eq!(FrameRect { x: -12.5, y: 0.0, width: 800.0, height: 600.0 }.to_ns_string(), "{{-12.5, 0}, {800, 600}}");
        assert_eq!(FrameRect::parse("{{0, 0}, {0, 0}}"), None);
        assert_eq!(FrameRect::parse("{480, 640}"), None);
        assert_eq!(FrameRect::parse("{{0, 0}, {1e999, 800}}"), None);
        assert_eq!(FrameRect::parse("{{0, 0}, {1e+03, 8e+02}}"), Some(FrameRect { x: 0.0, y: 0.0, width: 1000.0, height: 800.0 }));
        // One window that can't be read costs only itself.
        let prefs: WindowPrefs = serde_json::from_str(r#"{"windows": [{"id": 5}, {"id": "11111111-1111-1111-1111-111111111111"}]}"#).unwrap();
        assert_eq!(prefs.windows.len(), 1);
    }
}
