//! The Archive (`archive.json`, Cra's `ArchivedItem`): tabs that left the sidebar, newest first,
//! with what ⇧⌘T needs to put them back where they were. The automatic archive of idle Today tabs
//! (Cra's `AutoArchive`, per profile) and its toast. History (`history.json`) and the command
//! bar's ranking (`commandbar.json`).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::codec::{Id, Timestamp, id_map};
use crate::settings::{AppSettings, AutoArchiveThreshold, DownloadLocation};
use crate::sidebar::{ContainerKind, ItemData, SidebarDocument, SidebarItem};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArchiveReason {
    /// Closed with ⌘W or Archive Tab.
    Manual,
    /// Idle longer than "Archive tabs after".
    Auto,
    /// Clear on Today.
    Clear,
    /// Its space was deleted.
    SpaceDeleted,
}

/// archive.json: newest first. A deque, so a tab closed into a full Archive (10 000 entries of
/// some 800 bytes) goes in front without moving every other one; it is written as the same list.
pub type Archive = std::collections::VecDeque<ArchivedItem>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivedItem {
    pub archived_at: Timestamp,
    pub reason: ArchiveReason,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "sourceSpaceID")]
    pub source_space_id: Option<Id>,
    pub was_pinned: bool,
    pub item: SidebarItem,
    /// Closed from a Little Window; restoring puts it in the focused space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_little_window: Option<bool>,
    /// The folder it was closed out of, to go back into while that folder is still in the space.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "sourceFolderID")]
    pub source_folder_id: Option<Id>,
    /// Its place in that folder, or right in Today or Pinned when it had no folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_index: Option<i64>,
    /// The profile a Little Window's page was on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_profile: Option<String>,
}

impl ArchivedItem {
    pub fn id(&self) -> Id {
        self.item.id
    }
}

/// How many entries the Archive keeps; the oldest go first.
pub const ARCHIVE_KEPT: usize = 10_000;

// MARK: - Auto-archive

/// "Archive tabs after" for one profile: a threshold, or never.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AutoArchiveChoice {
    After(AutoArchiveThreshold),
    Never,
}

impl AutoArchiveChoice {
    fn stored(self) -> String {
        match self {
            AutoArchiveChoice::Never => "never".into(),
            // The threshold's own name: profileAutoArchive is newer than any Cra that needs 30 days in its place.
            AutoArchiveChoice::After(t) => t.raw_value().to_string(),
        }
    }

    fn from_stored(stored: &str) -> AutoArchiveChoice {
        if stored == "never" {
            return AutoArchiveChoice::Never;
        }
        // A value from a newer app archives later, never sooner.
        AutoArchiveChoice::After(serde_json::from_value(stored.into()).unwrap_or(AutoArchiveThreshold::OneHundredEightyDays))
    }
}

impl AppSettings {
    /// A profile's "Archive tabs after": its own choice, else the Default profile's.
    pub fn auto_archive_for(&self, profile_id: Option<Id>) -> AutoArchiveChoice {
        if let Some(p) = profile_id
            && let Some(stored) = self.profile_auto_archive.get(&DownloadLocation::key(Some(p))) {
                return AutoArchiveChoice::from_stored(stored);
            }
        if self.auto_archive_enabled { AutoArchiveChoice::After(self.auto_archive) } else { AutoArchiveChoice::Never }
    }

    /// The profile's own choice, None while it follows Default's (Settings ▸ Tabs).
    pub fn own_auto_archive(&self, profile: Id) -> Option<AutoArchiveChoice> {
        self.profile_auto_archive.get(&DownloadLocation::key(Some(profile))).map(|s| AutoArchiveChoice::from_stored(s))
    }

    /// Lets profile `profile` follow Default's choice again.
    pub fn follow_default_auto_archive(&mut self, profile: Id) {
        self.profile_auto_archive.remove(&DownloadLocation::key(Some(profile)));
    }

    /// Sets a profile's choice. Changing the Default profile's first pins every other profile
    /// without a choice of its own to what it had, so their tabs don't change with it.
    pub fn set_auto_archive_for(&mut self, choice: AutoArchiveChoice, profile_id: Option<Id>, other_profiles: &[Id]) {
        match profile_id {
            None => {
                let before = self.auto_archive_for(None).stored();
                for p in other_profiles {
                    self.profile_auto_archive.entry(DownloadLocation::key(Some(*p))).or_insert_with(|| before.clone());
                }
                match choice {
                    AutoArchiveChoice::Never => self.auto_archive_enabled = false,
                    AutoArchiveChoice::After(t) => {
                        self.auto_archive_enabled = true;
                        self.set_auto_archive(t);
                    }
                }
            }
            Some(p) => {
                self.profile_auto_archive.insert(DownloadLocation::key(Some(p)), choice.stored());
            }
        }
    }
}

/// A Today tab for the archive pass: when it was last shown (or made).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IdleTab {
    pub id: Id,
    pub last_active: Timestamp,
}

/// The tabs the pass archives: idle past the threshold and selected in no window.
pub fn auto_archive_due(tabs: &[IdleTab], selected: &BTreeSet<Id>, choice: AutoArchiveChoice, now: Timestamp) -> Vec<Id> {
    let AutoArchiveChoice::After(threshold) = choice else { return Vec::new() };
    tabs.iter()
        .filter(|t| !selected.contains(&t.id) && now.seconds_since(t.last_active) > threshold.seconds())
        .map(|t| t.id)
        .collect()
}

/// Arc's "Auto archived N tabs" toast: archives add up while the person is away, and show once
/// they are back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AutoArchiveNotice {
    pending: usize,
}

impl AutoArchiveNotice {
    /// Seconds without input after which the person counts as away.
    pub const PRESENCE_WINDOW: f64 = 60.0;

    pub fn user_present(app_active: bool, idle_seconds: f64) -> bool {
        app_active && idle_seconds < Self::PRESENCE_WINDOW
    }

    pub fn text(count: usize) -> String {
        if count == 1 { "Auto archived 1 tab".into() } else { format!("Auto archived {count} tabs") }
    }

    /// Tabs archived since the toast last showed.
    pub fn pending(&self) -> usize {
        self.pending
    }

    pub fn archived(&mut self, count: usize, toast_on: bool) {
        if toast_on {
            self.pending += count;
        }
    }

    /// The toast to show now, if any; showing it empties the count.
    pub fn take(&mut self, user_present: bool, toast_on: bool) -> Option<String> {
        if !toast_on {
            self.pending = 0;
            return None;
        }
        if !user_present || self.pending == 0 {
            return None;
        }
        let text = Self::text(self.pending);
        self.pending = 0;
        Some(text)
    }
}

// MARK: - Archiving and restoring

impl SidebarDocument {
    /// The container `id` is under, at the top of its tree.
    pub fn root_container(&self, id: Id) -> Option<ContainerKind> {
        let mut current = self.item(id)?;
        for _ in 0..self.items.len() {
            if let Some(kind) = current.container() {
                return Some(kind);
            }
            current = self.item(current.parent_id?)?;
        }
        None
    }

    /// The space `id` is in. A favorite in a shared list has none.
    pub fn space_of_item(&self, id: Id) -> Option<Id> {
        let kind = self.root_container(id)?;
        let space = kind.space_id();
        self.space(space).map(|s| s.id)
    }

    /// Pinned tabs and favorites, which stay when Today is cleared.
    pub fn is_pinned(&self, id: Id) -> bool {
        matches!(self.root_container(id), Some(ContainerKind::Pinned { .. } | ContainerKind::Favorites { .. }))
    }

    /// Every tab under `container`, folders and splits opened up, in sidebar order.
    pub fn tabs_under(&self, container: Id) -> Vec<&SidebarItem> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::from([container]);
        let mut stack: Vec<Id> = self.item(container).map(|c| c.children.iter().rev().copied().collect()).unwrap_or_default();
        while let Some(id) = stack.pop() {
            // Each item once: children that loop end here.
            if !seen.insert(id) {
                continue;
            }
            let Some(item) = self.item(id) else { continue };
            if item.is_tab() {
                out.push(item);
            } else {
                stack.extend(item.children.iter().rev().copied());
            }
        }
        out
    }

    /// Sends tab `id` to the Archive (newest first). An empty tab leaves no entry. Returns whether
    /// the tab left the sidebar. Choosing the tab a window shows next is the caller's.
    pub fn archive_tab(&mut self, archive: &mut Archive, id: Id, reason: ArchiveReason, now: Timestamp) -> bool {
        let Some(item) = self.item(id).filter(|i| i.is_tab()).cloned() else { return false };
        let space_id = self.space_of_item(id);
        let pinned = self.is_pinned(id);
        let folder = item.parent_id.filter(|p| self.item(*p).is_some_and(SidebarItem::is_folder));
        let home = space_id
            .and_then(|s| self.space(s))
            .map(|s| if pinned { s.pinned_container_id } else { s.today_container_id });
        let index = item.parent_id.filter(|p| Some(*p) == folder || Some(*p) == home).and_then(|p| {
            self.item(p).and_then(|parent| parent.children.iter().position(|c| *c == id)).map(|i| i as i64)
        });
        // Closed out of a live folder: the item stays out (Arc: hiddenItems).
        if let (Some(f), Some(url)) = (folder, item.tab().and_then(|t| t.live_item_url.clone()))
            && let Some(live) = self.item_mut(f).and_then(|it| it.live_folder.as_mut())
        {
            if !live.hidden_items.contains(&url) {
                live.hidden_items.push(url);
            }
            // Arc keeps a short list; old pull requests are long closed.
            let over = live.hidden_items.len().saturating_sub(200);
            live.hidden_items.drain(..over);
        }
        let split = item.parent_id.filter(|p| self.item(*p).is_some_and(SidebarItem::is_split));
        self.remove_item(id);
        // A split left with one pane gives way to it.
        if let Some(split) = split {
            self.collapse_split_if_needed(split);
        }
        if !item.is_empty_tab() {
            archive.push_front(
                ArchivedItem {
                    archived_at: now,
                    reason,
                    source_space_id: space_id,
                    was_pinned: pinned,
                    item,
                    from_little_window: None,
                    source_folder_id: folder,
                    source_index: index,
                    source_profile: None,
                },
            );
            archive.truncate(ARCHIVE_KEPT);
        }
        true
    }

    /// Archives the Today tabs of every space idle past their profile's "Archive tabs after".
    /// `selected` holds the tabs some window shows. Returns how many reached the Archive.
    pub fn run_auto_archive(
        &mut self,
        archive: &mut Archive,
        settings: &AppSettings,
        selected: &BTreeSet<Id>,
        now: Timestamp,
    ) -> usize {
        let spaces: Vec<(Id, Option<Id>)> = self.spaces.iter().map(|s| (s.today_container_id, s.profile_id)).collect();
        let mut count = 0;
        for (today, profile) in spaces {
            let idle: Vec<IdleTab> = self
                .tabs_under(today)
                .iter()
                .map(|t| IdleTab { id: t.id, last_active: t.tab().and_then(|d| d.time_last_active_at).unwrap_or(t.created_at) })
                .collect();
            for id in auto_archive_due(&idle, selected, settings.auto_archive_for(profile), now) {
                let empty = self.item(id).is_some_and(SidebarItem::is_empty_tab);
                if self.archive_tab(archive, id, ArchiveReason::Auto, now) && !empty {
                    count += 1;
                }
            }
        }
        count
    }

    /// Puts archived tab `id` back: into the folder it left while that is still in its space,
    /// else Pinned or Today. `in_place` (⇧⌘T) puts it at its old place; the Library and the
    /// command bar put it at the top of Today or the end of Pinned. `fallback_space` takes it when
    /// its own space is gone. Returns the tab's id.
    pub fn restore_archived(
        &mut self,
        archive: &mut Archive,
        id: Id,
        fallback_space: Id,
        in_place: bool,
        now: Timestamp,
    ) -> Option<Id> {
        let at = archive.iter().position(|a| a.id() == id)?;
        let space_id = archive[at].source_space_id.filter(|s| self.space(*s).is_some()).unwrap_or(fallback_space);
        let space = self.space(space_id)?.clone();
        let entry = archive.remove(at)?;
        let mut item = entry.item;
        let folder = entry
            .source_folder_id
            .filter(|f| self.item(*f).is_some_and(SidebarItem::is_folder) && self.space_of_item(*f) == Some(space_id));
        let parent = folder.unwrap_or(if entry.was_pinned { space.pinned_container_id } else { space.today_container_id });
        if self.item(parent).is_none() {
            // A space without its container is damaged: keep the entry rather than lose the tab.
            archive.insert(at, ArchivedItem { item, ..entry });
            return None;
        }
        if let ItemData::Tab(tab) = &mut item.data {
            match (folder, tab.live_item_url.clone()) {
                (Some(f), Some(url)) if self.item(f).is_some_and(SidebarItem::is_live_folder) => {
                    if let Some(live) = self.item_mut(f).and_then(|it| it.live_folder.as_mut()) {
                        live.hidden_items.retain(|h| *h != url);
                    }
                }
                (_, Some(_)) => {
                    tab.live_item_url = None;
                    tab.live_subtitle = None;
                    tab.live_gone_at = None;
                }
                _ => {}
            }
            // It came back now: auto-archive counts from now.
            tab.time_last_active_at = Some(now);
        }
        item.parent_id = Some(parent);
        item.children.clear();
        item.is_unread = false;
        let place = if folder.is_some() {
            Some(entry.source_index.unwrap_or(0))
        } else if in_place && entry.source_folder_id.is_none() && entry.source_space_id == Some(space_id) {
            entry.source_index
        } else {
            None
        };
        let p = self.item_mut(parent)?;
        let index = match place {
            Some(i) => (i.max(0) as usize).min(p.children.len()),
            None if entry.was_pinned => p.children.len(),
            None => 0,
        };
        p.children.insert(index, item.id);
        let restored = item.id;
        self.push_item(item);
        Some(restored)
    }
}

// MARK: - History and ranking

/// `history.json`: one entry per page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub last_visit: Timestamp,
    pub visit_count: i64,
    /// The profiles it was visited on; None for entries from before profiles were kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profiles: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typed_count: Option<i64>,
}

/// `commandbar.json`: what the command bar learns about what you pick.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RankingData {
    #[serde(with = "id_map")]
    pub recently_switched_to_tabs: BTreeMap<Id, Vec<Timestamp>>,
    pub queries_to_selected: BTreeMap<String, String>,
    pub command_usage: BTreeMap<String, i64>,
}
