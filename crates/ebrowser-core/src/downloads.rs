//! Where a download goes and what the window says about it. WebKit names the file from the
//! response; it goes into the Downloads folder under that name, made safe, and numbered as
//! Chromium numbers it when the name is taken: "report.pdf", "report (1).pdf".

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::codec::{Id, Timestamp};

/// A suggested name made safe for one file in one folder: no path, no hidden file, no
/// characters Finder can't show.
pub fn safe_file_name(suggested: &str) -> String {
    let last = suggested.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last.chars().map(|c| if c == ':' || c.is_control() { '-' } else { c }).collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    if trimmed.is_empty() { "download".into() } else { trimmed.chars().take(200).collect() }
}

/// "name.ext" split where Chromium numbers it: before the extension, a ".tar.gz" kept whole.
fn split_extension(name: &str) -> (&str, &str) {
    for double in [".tar.gz", ".tar.bz2", ".tar.xz"] {
        if name.len() > double.len() && name.to_lowercase().ends_with(double) {
            let at = name.len() - double.len();
            return (&name[..at], &name[at..]);
        }
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// The first of "name", "name (1)", "name (2)"… in `folder` that `exists` says is free.
pub fn unique_path(folder: &Path, name: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let first = folder.join(name);
    if !exists(&first) {
        return first;
    }
    let (stem, ext) = split_extension(name);
    (1..10_000).map(|n| folder.join(format!("{stem} ({n}){ext}"))).find(|p| !exists(p)).unwrap_or(first)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadState {
    InProgress,
    Complete,
    Failed,
    Cancelled,
}

/// What the toast says while a file comes in and after.
pub fn toast_text(name: &str, state: DownloadState, fraction: Option<f64>) -> String {
    match state {
        DownloadState::InProgress => match fraction.filter(|f| f.is_finite() && *f > 0.0) {
            Some(f) => format!("Downloading “{name}” – {} %", (f * 100.0).floor().min(99.0) as u32),
            None => format!("Downloading “{name}”…"),
        },
        DownloadState::Complete => format!("Downloaded “{name}” – Show in Finder"),
        DownloadState::Failed => format!("“{name}” couldn’t be downloaded"),
        DownloadState::Cancelled => format!("Download of “{name}” stopped"),
    }
}

/// A response WebKit is to save rather than show: one marked as an attachment, or one it can't show.
pub fn saves(content_disposition: Option<&str>, can_show: bool) -> bool {
    content_disposition.is_some_and(|d| d.trim().to_lowercase().starts_with("attachment")) || !can_show
}

// MARK: Library ▸ Downloads (Cra's DownloadList, DownloadRow and DownloadMenu)

/// A finished download, as downloads.json keeps it (Cra's format: id, path, ISO 8601 date, and
/// the profile it came in).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: Id,
    pub path: String,
    pub date: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

impl Entry {
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
}

/// How many finished downloads downloads.json keeps, as Cra keeps.
pub const KEPT: usize = 200;

/// `entries` with `entry` added at the end, the oldest dropped past `KEPT`.
pub fn added(mut entries: Vec<Entry>, entry: Entry) -> Vec<Entry> {
    entries.push(entry);
    if entries.len() > KEPT {
        entries.drain(..entries.len() - KEPT);
    }
    entries
}

/// A download of this session that is still running, or ended without a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub id: u64,
    pub name: String,
    pub path: String,
    pub started: Timestamp,
    pub received: i64,
    pub total: i64,
    pub state: DownloadState,
    /// The profile it came in ("Default", or a profile's id).
    pub profile: Option<String>,
}

/// A row of Library ▸ Downloads.
#[derive(Clone, Debug, PartialEq)]
pub enum Listed {
    Finished(Entry),
    Live(Live),
}

impl Listed {
    pub fn date(&self) -> Timestamp {
        match self {
            Listed::Finished(e) => e.date,
            Listed::Live(l) => l.started,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Listed::Finished(e) => e.name(),
            Listed::Live(l) => &l.name,
        }
    }
}

/// One entry per file: where several name the same path, the newest, since the file there is
/// that download now (Cra #898).
pub fn newest_per_path(entries: &[Entry]) -> Vec<Entry> {
    let mut newest: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        match newest.get(e.path.as_str()) {
            Some(&j) if entries[j].date > e.date => {}
            _ => {
                newest.insert(&e.path, i);
            }
        }
    }
    entries.iter().enumerate().filter(|(i, e)| newest.get(e.path.as_str()) == Some(i)).map(|(_, e)| e.clone()).collect()
}

/// Library ▸ Downloads, newest first, narrowed to names containing `query`: finished files still
/// on disk, and this session's running, failed and cancelled downloads (Cra #245). A live download
/// that has finished is listed once, as its entry.
impl Listed {
    /// The profile it came in; None is Default.
    pub fn profile(&self) -> Option<&str> {
        match self {
            Listed::Finished(e) => e.profile.as_deref(),
            Listed::Live(l) => l.profile.as_deref(),
        }
    }
}

pub fn library(entries: &[Entry], live: &[Live], query: &str, file_exists: impl Fn(&str) -> bool) -> Vec<Listed> {
    let needle = query.trim().to_lowercase();
    let mut all: Vec<Listed> = newest_per_path(entries).into_iter().filter(|e| file_exists(&e.path)).map(Listed::Finished).collect();
    all.extend(live.iter().filter(|l| l.state != DownloadState::Complete).cloned().map(Listed::Live));
    all.sort_by_key(|r| std::cmp::Reverse(r.date()));
    if needle.is_empty() {
        return all;
    }
    all.into_iter().filter(|r| r.name().to_lowercase().contains(&needle)).collect()
}

/// Finder's sizes, 1000-based: "980 bytes", "12 KB", "3 MB", "1.5 GB".
pub fn bytes(n: i64) -> String {
    if n < 1000 {
        return format!("{} bytes", n.max(0));
    }
    let units = ["KB", "MB", "GB", "TB"];
    let (mut v, mut i) = (n as f64 / 1000.0, 0);
    while v >= 999.95 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        return format!("{} KB", v.round() as i64);
    }
    let r = (v * 10.0).round() / 10.0;
    if r == r.round() { format!("{} {}", r as i64, units[i]) } else { format!("{r:.1} {}", units[i]) }
}

/// Arc's progress while a download runs: both sizes in the total's unit, one decimal ("4.7/24.0 MB").
pub fn progress(received: i64, total: i64) -> String {
    if total < 1000 {
        return format!("{received}/{total} bytes");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let (mut scale, mut i) = (1000.0, 0);
    while total as f64 / scale >= 999.95 && i < units.len() - 1 {
        scale *= 1000.0;
        i += 1;
    }
    format!("{:.1}/{:.1} {}", received.min(total) as f64 / scale, total as f64 / scale, units[i])
}

/// The line under a live download's name: how far it has got, or Arc's words for how it ended.
pub fn live_subtitle(l: &Live) -> String {
    match l.state {
        DownloadState::InProgress if l.total > 0 => progress(l.received, l.total),
        DownloadState::InProgress => bytes(l.received),
        DownloadState::Failed => "Failed to Download".into(),
        DownloadState::Cancelled => "Cancelled".into(),
        DownloadState::Complete => "Downloaded".into(),
    }
}

/// The kinds Arc names a file by, tested in this order (a zip is an archive too).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    DiskImage,
    Pdf,
    Movie,
    Audio,
    Zip,
    Archive,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Image => "Image",
            Kind::DiskImage => "Disk Image",
            Kind::Pdf => "PDF",
            Kind::Movie => "Movie",
            Kind::Audio => "Audio",
            Kind::Zip => "Zip Archive",
            Kind::Archive => "Archive",
        }
    }

    /// A file's kind from its extension. (Cra asks UTType; these are the types it names.)
    pub fn of(file_name: &str) -> Option<Kind> {
        let ext = file_name.rsplit_once('.').map(|(_, e)| e.to_lowercase())?;
        Some(match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "heic" | "heif" | "webp" | "tif" | "tiff" | "bmp" | "svg" | "ico" | "avif" => Kind::Image,
            "dmg" | "iso" | "sparseimage" => Kind::DiskImage,
            "pdf" => Kind::Pdf,
            "mp4" | "mov" | "m4v" | "avi" | "mkv" | "webm" | "mpg" | "mpeg" => Kind::Movie,
            "mp3" | "m4a" | "wav" | "aac" | "flac" | "ogg" | "aiff" | "aif" | "opus" => Kind::Audio,
            "zip" => Kind::Zip,
            "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "rar" | "zst" => Kind::Archive,
            _ => return None,
        })
    }
}

/// The site a host belongs to: its last two labels, or three under a country's "co.", "com." and
/// the like (cdn.pixabay.com → pixabay.com). None for an address, localhost and a name with no dot.
pub fn site_of_host(host: &str) -> Option<String> {
    let host = host.to_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    let top = *labels.last()?;
    if labels.len() < 2 || top == "localhost" || top.chars().all(|c| c.is_ascii_digit()) || host.contains(':') {
        return None;
    }
    let second = labels[labels.len() - 2];
    let generic = ["co", "com", "net", "org", "gov", "edu", "ac", "ne", "or", "go"];
    let keep = if top.len() == 2 && generic.contains(&second) && labels.len() >= 3 { 3 } else { 2 };
    Some(labels[labels.len() - keep..].join("."))
}

/// A finished file's line on Library ▸ Downloads, as Arc's: its kind and the site it came from
/// ("Movie from pixabay.com"), "Download" for a kind Arc doesn't name, the kind alone when the
/// addresses name no site. `where_froms`: the download's address, then its page's.
pub fn library_detail(file_name: &str, where_froms: &[String]) -> String {
    let name = Kind::of(file_name).map_or("Download", Kind::name);
    match where_froms.iter().filter_map(|u| crate::url::host(u)).find_map(site_of_host) {
        Some(site) => format!("{name} from {site}"),
        None => name.to_string(),
    }
}

/// The items of a download row's menu (Arc's "Download Context Menu").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Open,
    Copy,
    ShowInFinder,
    Cancel,
    Hide,
    MoveToTrash,
}

/// The menu's groups, a separator between two: a finished file can be opened, copied, shown,
/// hidden or trashed; a running one shown (once its file is there) and cancelled; a failed or
/// cancelled one only hidden. (Cra's Pause and Resume aren't here: WebKit can't pause one.)
pub fn menu(row: &Listed, file_exists: impl Fn(&str) -> bool) -> Vec<Vec<Action>> {
    match row {
        Listed::Finished(e) if file_exists(&e.path) => vec![vec![Action::Open, Action::Copy, Action::ShowInFinder], vec![Action::Hide, Action::MoveToTrash]],
        Listed::Finished(_) => vec![vec![Action::Hide]],
        Listed::Live(l) if l.state == DownloadState::InProgress => {
            let mut groups = Vec::new();
            if !l.path.is_empty() && file_exists(&l.path) {
                groups.push(vec![Action::ShowInFinder]);
            }
            groups.push(vec![Action::Cancel]);
            groups
        }
        Listed::Live(_) => vec![vec![Action::Hide]],
    }
}

/// An item's title: Open and Copy name the file's kind, or its extension as it is ("Open txt").
pub fn menu_title(action: Action, file_name: &str) -> String {
    let noun = Kind::of(file_name).map(|k| k.name().to_string()).unwrap_or_else(|| match file_name.rsplit_once('.') {
        Some((_, ext)) if !ext.is_empty() => ext.to_string(),
        _ => "File".into(),
    });
    match action {
        Action::Open => format!("Open {noun}"),
        Action::Copy => format!("Copy {noun}"),
        Action::ShowInFinder => "Show in Finder".into(),
        Action::Cancel => "Cancel Download".into(),
        Action::Hide => "Hide from ebrowser".into(),
        Action::MoveToTrash => "Move to Trash".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn entry(path: &str, minutes: i64) -> Entry {
        let date: Timestamp = "2026-12-14T10:00:00Z".parse().unwrap();
        Entry { id: Id::new(), path: path.into(), date: Timestamp::from(date.as_datetime() + chrono::Duration::minutes(minutes)), profile: None }
    }

    #[test]
    fn entries_read_and_write_cras_downloads_json() {
        let json = r#"[{"id":"5B1E2E44-1B0A-4C1B-9A55-0B6C8B9E4B10","path":"/Users/x/Downloads/a.pdf","date":"2026-11-08T09:30:00Z","profile":"Default"},{"id":"6B1E2E44-1B0A-4C1B-9A55-0B6C8B9E4B10","path":"/Users/x/Downloads/b.zip","date":"2026-11-08T09:31:00Z"}]"#;
        let entries: Vec<Entry> = serde_json::from_str(json).unwrap();
        assert_eq!(entries[0].name(), "a.pdf");
        assert_eq!(entries[0].profile.as_deref(), Some("Default"));
        assert_eq!(entries[1].profile, None);
        let back = serde_json::to_string(&entries[1]).unwrap();
        assert!(back.contains(r#""date":"2026-11-08T09:31:00Z""#) && !back.contains("profile"), "{back}");
    }

    #[test]
    fn the_page_lists_files_on_disk_and_this_sessions_downloads_newest_first() {
        let old = entry("/d/a.pdf", 0);
        let again = entry("/d/a.pdf", 5);
        let gone = entry("/d/gone.zip", 3);
        let running = Live { id: 1, name: "big.dmg".into(), path: "/d/big.dmg".into(), started: entry("", 10).date, received: 5, total: 10, state: DownloadState::InProgress, profile: None };
        let done = Live { state: DownloadState::Complete, id: 2, ..running.clone() };
        let exists = |p: &str| p != "/d/gone.zip";
        let rows = library(&[old, again.clone(), gone], &[running.clone(), done], "", exists);
        assert_eq!(rows, vec![Listed::Live(running), Listed::Finished(again)]);
        assert_eq!(library(&[entry("/d/a.pdf", 0)], &[], " A.P", exists).len(), 1);
        assert!(library(&[entry("/d/a.pdf", 0)], &[], "zip", exists).is_empty());
    }

    #[test]
    fn downloads_json_keeps_the_newest_two_hundred() {
        let many = (0..KEPT as i64).map(|i| entry(&format!("/d/{i}"), i)).collect();
        let kept = added(many, entry("/d/new", 999));
        assert_eq!(kept.len(), KEPT);
        assert_eq!(kept[0].path, "/d/1");
        assert_eq!(kept[KEPT - 1].path, "/d/new");
    }

    #[test]
    fn sizes_and_progress_read_as_arcs() {
        assert_eq!(bytes(980), "980 bytes");
        assert_eq!(bytes(12_400), "12 KB");
        assert_eq!(bytes(3_000_000), "3 MB");
        assert_eq!(bytes(1_540_000_000), "1.5 GB");
        assert_eq!(progress(4_700_000, 24_000_000), "4.7/24.0 MB");
        assert_eq!(progress(10, 500), "10/500 bytes");
        let l = Live { id: 1, name: "a".into(), path: String::new(), started: Timestamp::now(), received: 2_000, total: 0, state: DownloadState::InProgress, profile: None };
        assert_eq!(live_subtitle(&l), "2 KB");
        assert_eq!(live_subtitle(&Live { state: DownloadState::Failed, ..l.clone() }), "Failed to Download");
        assert_eq!(live_subtitle(&Live { state: DownloadState::Cancelled, ..l }), "Cancelled");
    }

    #[test]
    fn a_files_line_names_its_kind_and_site() {
        let froms = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(library_detail("clip.MP4", &froms(&["https://cdn.pixabay.com/v/clip.mp4", "https://pixabay.com/videos/"])), "Movie from pixabay.com");
        assert_eq!(library_detail("app.dmg", &froms(&["https://dl.superlogical.com/app.dmg"])), "Disk Image from superlogical.com");
        assert_eq!(library_detail("x.zip", &froms(&["https://files.bbc.co.uk/x.zip"])), "Zip Archive from bbc.co.uk");
        assert_eq!(library_detail("notes.txt", &froms(&["http://127.0.0.1:8767/notes.txt"])), "Download");
        assert_eq!(library_detail("a.pdf", &[]), "PDF");
        assert_eq!(site_of_host("app.localhost"), None);
    }

    #[test]
    fn the_menu_follows_the_row() {
        let f = Listed::Finished(entry("/d/a.pdf", 0));
        assert_eq!(menu(&f, |_| true), vec![vec![Action::Open, Action::Copy, Action::ShowInFinder], vec![Action::Hide, Action::MoveToTrash]]);
        assert_eq!(menu(&f, |_| false), vec![vec![Action::Hide]]);
        let l = Live { id: 1, name: "a".into(), path: "/d/a".into(), started: Timestamp::now(), received: 0, total: 0, state: DownloadState::InProgress, profile: None };
        assert_eq!(menu(&Listed::Live(l.clone()), |_| true), vec![vec![Action::ShowInFinder], vec![Action::Cancel]]);
        assert_eq!(menu(&Listed::Live(l.clone()), |_| false), vec![vec![Action::Cancel]]);
        assert_eq!(menu(&Listed::Live(Live { state: DownloadState::Failed, ..l }), |_| true), vec![vec![Action::Hide]]);
        assert_eq!(menu_title(Action::Open, "a.pdf"), "Open PDF");
        assert_eq!(menu_title(Action::Copy, "notes.txt"), "Copy txt");
        assert_eq!(menu_title(Action::Open, "README"), "Open File");
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_file_name("report.pdf"), "report.pdf");
        assert_eq!(safe_file_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_file_name("a\\b.txt"), "b.txt");
        assert_eq!(safe_file_name(".hidden"), "hidden");
        assert_eq!(safe_file_name("  "), "download");
        assert_eq!(safe_file_name("x:y\n.txt"), "x-y-.txt");
    }

    #[test]
    fn a_taken_name_is_numbered_before_its_extension() {
        let taken: HashSet<PathBuf> = ["/d/report.pdf", "/d/report (1).pdf", "/d/a.tar.gz", "/d/README"].iter().map(PathBuf::from).collect();
        let exists = |p: &Path| taken.contains(p);
        let folder = Path::new("/d");
        assert_eq!(unique_path(folder, "new.pdf", exists), PathBuf::from("/d/new.pdf"));
        assert_eq!(unique_path(folder, "report.pdf", exists), PathBuf::from("/d/report (2).pdf"));
        assert_eq!(unique_path(folder, "a.tar.gz", exists), PathBuf::from("/d/a (1).tar.gz"));
        assert_eq!(unique_path(folder, "README", exists), PathBuf::from("/d/README (1)"));
    }

    #[test]
    fn the_toast_follows_the_download() {
        assert_eq!(toast_text("a.zip", DownloadState::InProgress, None), "Downloading “a.zip”…");
        assert_eq!(toast_text("a.zip", DownloadState::InProgress, Some(0.426)), "Downloading “a.zip” – 42 %");
        assert_eq!(toast_text("a.zip", DownloadState::InProgress, Some(1.0)), "Downloading “a.zip” – 99 %");
        assert_eq!(toast_text("a.zip", DownloadState::Complete, None), "Downloaded “a.zip” – Show in Finder");
    }

    #[test]
    fn attachments_and_what_webkit_cant_show_are_saved() {
        assert!(saves(Some("attachment; filename=a.pdf"), true));
        assert!(saves(Some(" Attachment"), true));
        assert!(!saves(Some("inline"), true));
        assert!(!saves(None, true));
        assert!(saves(None, false));
    }
}
