//! Import from browsers other than Arc (Cra's BrowserSources, ChromiumImporter, FirefoxImporter,
//! SafariImporter, BookmarksFileImporter and PasswordCSV): Chrome and the browsers built on
//! Chromium, Firefox, what Safari exports itself, any browser's bookmarks file, and a
//! passwords .csv file. Each Chromium profile becomes a space with its bookmarks bar pinned (the
//! rest in an "Other Bookmarks" folder) and its last session's tabs in Today; Firefox's default
//! profile becomes one space the same way.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::Timestamp;
use crate::import::{ImportError, ImportPlan, ImportedItem, ImportedProfile, ImportedSpace, chromium_profile_names, keeps_address};
use crate::passwords::{PlainLogin, ReadError, snapshot};

/// How a source is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// Arc's own files (crate::import).
    Arc,
    /// A Chromium browser's "User Data": its Keychain item "<service>" / "<account>" encrypts
    /// passwords and cookies.
    Chromium { service: &'static str, account: &'static str },
    Firefox,
    /// What Safari exports (File ▸ Export Browsing Data to File…): a .zip or its folder.
    Safari,
    /// A bookmarks .html file any browser exports.
    BookmarksFile,
}

/// A browser to import from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserSource {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: SourceKind,
    /// Its data folder, from the home folder.
    pub folder: &'static str,
}

/// What a source can bring, for Settings' checkboxes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Brings {
    pub spaces: bool,
    pub today: bool,
    pub archive: bool,
    pub passwords: bool,
    pub cookies: bool,
    pub history: bool,
    pub engines: bool,
}


/// Cra's list: Arc, the Chromium browsers, Firefox, Safari, then a bookmarks file from any.
pub fn sources() -> Vec<BrowserSource> {
    fn chromium(id: &'static str, name: &'static str, folder: &'static str, service: &'static str, account: &'static str) -> BrowserSource {
        BrowserSource { id, name, kind: SourceKind::Chromium { service, account }, folder }
    }
    vec![
        BrowserSource { id: "arc", name: "Arc", kind: SourceKind::Arc, folder: "Library/Application Support/Arc" },
        chromium("chrome", "Chrome", "Library/Application Support/Google/Chrome", "Chrome Safe Storage", "Chrome"),
        chromium("brave", "Brave", "Library/Application Support/BraveSoftware/Brave-Browser", "Brave Safe Storage", "Brave"),
        chromium("edge", "Edge", "Library/Application Support/Microsoft Edge", "Microsoft Edge Safe Storage", "Microsoft Edge"),
        chromium("opera", "Opera", "Library/Application Support/com.operasoftware.Opera", "Opera Safe Storage", "Opera"),
        chromium("operagx", "Opera GX", "Library/Application Support/com.operasoftware.OperaGX", "Opera GX Safe Storage", "Opera GX"),
        chromium("vivaldi", "Vivaldi", "Library/Application Support/Vivaldi", "Vivaldi Safe Storage", "Vivaldi"),
        chromium("chromium", "Chromium", "Library/Application Support/Chromium", "Chromium Safe Storage", "Chromium"),
        // Helium names its Keychain item its own way.
        chromium("helium", "Helium", "Library/Application Support/net.imput.helium", "Helium Storage Key", "Helium"),
        BrowserSource { id: "firefox", name: "Firefox", kind: SourceKind::Firefox, folder: "Library/Application Support/Firefox" },
        BrowserSource { id: "safari", name: "Safari", kind: SourceKind::Safari, folder: "Library/Safari" },
        BrowserSource { id: "bookmarks-file", name: "Bookmarks File", kind: SourceKind::BookmarksFile, folder: "" },
    ]
}

impl BrowserSource {
    pub fn data_dir(&self, home: &Path) -> PathBuf {
        home.join(self.folder)
    }

    /// Where its profiles are: a Chromium browser's "User Data" is its folder itself, Arc's is
    /// inside its own.
    pub fn user_data(&self, home: &Path) -> PathBuf {
        match self.kind {
            SourceKind::Arc => self.data_dir(home).join("User Data"),
            _ => self.data_dir(home),
        }
    }

    /// Read from a file the person picks, not from the browser's folder.
    pub fn takes_file(&self) -> bool {
        matches!(self.kind, SourceKind::Safari | SourceKind::BookmarksFile)
    }

    /// Offered in the list: its folder is there. Only the folder is looked at, never inside it
    /// (Cra #757: reading in another browser's folder makes macOS warn). Safari's export and a
    /// bookmarks file always are.
    pub fn is_available(&self, home: &Path) -> bool {
        self.takes_file() || self.data_dir(home).is_dir()
    }

    pub fn brings(&self) -> Brings {
        match self.kind {
            SourceKind::Arc => Brings { spaces: true, today: true, archive: true, passwords: true, cookies: true, history: true, engines: true },
            SourceKind::Chromium { .. } => Brings { spaces: true, today: true, passwords: true, cookies: true, history: true, engines: true, archive: false },
            SourceKind::Firefox => Brings { spaces: true, today: true, history: true, ..Brings::default() },
            SourceKind::Safari => Brings { spaces: true, passwords: true, history: true, ..Brings::default() },
            SourceKind::BookmarksFile => Brings { spaces: true, ..Brings::default() },
        }
    }
}

fn tab(title: &str, url: &str, created: Timestamp) -> ImportedItem {
    ImportedItem {
        custom_title: (!title.is_empty()).then(|| title.to_string()),
        page_title: title.to_string(),
        url: Some(url.to_string()),
        is_folder: false,
        children: Vec::new(),
        created_at: created,
        split: None,
    }
}

fn folder(name: &str, children: Vec<ImportedItem>, created: Timestamp) -> ImportedItem {
    ImportedItem {
        custom_title: Some(name.to_string()),
        page_title: name.to_string(),
        url: None,
        is_folder: true,
        children,
        created_at: created,
        split: None,
    }
}

fn space(title: String, emoji: &str, pinned: Vec<ImportedItem>, today: Vec<ImportedItem>) -> ImportedSpace {
    ImportedSpace { title, emoji: emoji.into(), symbol: None, theme: None, favorites: Vec::new(), pinned, today, profile: None }
}

fn unix_micros(micros: i64) -> Option<Timestamp> {
    chrono::DateTime::from_timestamp(micros.div_euclid(1_000_000), 0).filter(|_| micros > 0).map(Timestamp::from)
}

fn chromium_micros(micros: i64) -> Option<Timestamp> {
    const EPOCH_DELTA: i64 = 11_644_473_600 * 1_000_000;
    micros.checked_sub(EPOCH_DELTA).and_then(unix_micros)
}

// MARK: Chromium

/// A Chromium profile: its folder ("Default", "Profile 1") and the name the browser shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromiumProfile {
    pub folder: String,
    pub name: String,
    pub dir: PathBuf,
}

/// The profiles that hold something to import, Default first.
pub fn chromium_profiles(user_data: &Path) -> Vec<ChromiumProfile> {
    let names = chromium_profile_names(user_data);
    let has_data = |dir: &Path| {
        ["Preferences", "Bookmarks", "AccountBookmarks", "History", "Network/Cookies", "Cookies", "Login Data"].iter().any(|f| dir.join(f).exists())
    };
    crate::passwords::chromium_profiles_with(user_data, has_data)
        .into_iter()
        .map(|dir| {
            let folder = crate::passwords::folder_name(&dir);
            let name = names.get(&folder).and_then(|n| crate::profiles::cleaned(n)).unwrap_or_else(|| folder.clone());
            ChromiumProfile { folder, name, dir }
        })
        .collect()
}

/// Each profile as a space: "Chrome" alone, "Chrome · Work" when there are several.
pub fn chromium_plan(browser: &str, user_data: &Path) -> Result<ImportPlan, ImportError> {
    let profiles = chromium_profiles(user_data);
    if profiles.is_empty() {
        return Err(ImportError::NotFoundIn(browser.into()));
    }
    let mut plan = ImportPlan::default();
    for p in &profiles {
        let title = if profiles.len() == 1 { browser.to_string() } else { format!("{browser} · {}", p.name) };
        let (bar, other) = chromium_bookmarks(&p.dir);
        let mut pinned = bar;
        if !other.is_empty() {
            pinned.push(folder("Other Bookmarks", other, Timestamp::now()));
        }
        let mut s = space(title, "🌐", pinned, chromium_open_tabs(&p.dir));
        // Its sign-ins go on a profile of its name, as Arc's do; Default's stay on Default.
        if p.folder != "Default" {
            s.profile = Some(ImportedProfile { folder: p.folder.clone(), name: p.name.clone() });
        }
        if !s.pinned.is_empty() || !s.today.is_empty() {
            plan.spaces.push(s);
        }
    }
    Ok(plan)
}

/// The bookmarks bar, and the other and synced bookmarks, of a profile (Bookmarks and
/// AccountBookmarks).
pub fn chromium_bookmarks(profile: &Path) -> (Vec<ImportedItem>, Vec<ImportedItem>) {
    let mut bar = Vec::new();
    let mut other = Vec::new();
    for file in ["Bookmarks", "AccountBookmarks"] {
        let Ok(bytes) = std::fs::read(profile.join(file)) else { continue };
        let Ok(root) = serde_json::from_slice::<serde_json::Value>(&bytes) else { continue };
        let Some(roots) = root.get("roots") else { continue };
        let children = |key: &str| -> Vec<ImportedItem> {
            roots.get(key).and_then(|r| r.get("children")).and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|n| chromium_node(n, 0)).collect()).unwrap_or_default()
        };
        bar.extend(children("bookmark_bar"));
        other.extend(children("other"));
        other.extend(children("synced"));
    }
    (bar, other)
}

fn chromium_node(node: &serde_json::Value, depth: usize) -> Option<ImportedItem> {
    if depth > 64 {
        return None;
    }
    let name = node.get("name").and_then(|n| n.as_str()).unwrap_or("");
    let created = node.get("date_added").and_then(|d| d.as_str()).and_then(|d| d.parse::<i64>().ok()).and_then(chromium_micros).unwrap_or_else(Timestamp::now);
    match node.get("type").and_then(|t| t.as_str()) {
        Some("url") => {
            let url = node.get("url").and_then(|u| u.as_str()).filter(|u| keeps_address(u))?;
            Some(tab(name, url, created))
        }
        Some("folder") => {
            let kids: Vec<ImportedItem> = node.get("children").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|n| chromium_node(n, depth + 1)).collect()).unwrap_or_default();
            (!kids.is_empty()).then(|| folder(name, kids, created))
        }
        _ => None,
    }
}

/// The tabs open when the profile last closed: its newest Sessions/Session_* (or "Current
/// Session"). An encrypted session (versions 2 and 4) has none to give.
pub fn chromium_open_tabs(profile: &Path) -> Vec<ImportedItem> {
    let sessions = profile.join("Sessions");
    let newest = std::fs::read_dir(&sessions)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("Session_"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
        .unwrap_or_else(|| profile.join("Current Session"));
    std::fs::read(newest).map(|b| parse_session(&b)).unwrap_or_default()
}

fn le32(b: &[u8], i: usize) -> Option<i32> {
    b.get(i..i + 4).map(|s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// base::Pickle: a 4-byte size, then 4-byte aligned fields.
struct Pickle<'a> {
    b: &'a [u8],
    p: usize,
}

impl Pickle<'_> {
    fn int(&mut self) -> Option<i32> {
        let v = le32(self.b, self.p)?;
        self.p += 4;
        Some(v)
    }
    fn string(&mut self) -> Option<String> {
        let n = usize::try_from(self.int()?).ok()?;
        let s = self.b.get(self.p..self.p.checked_add(n)?)?;
        self.p += (n + 3) & !3;
        Some(String::from_utf8_lossy(s).into_owned())
    }
    fn string16(&mut self) -> Option<String> {
        let n = usize::try_from(self.int()?).ok()?;
        let s = self.b.get(self.p..self.p.checked_add(n.checked_mul(2)?)?)?;
        self.p += (n * 2 + 3) & !3;
        let units: Vec<u16> = s.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        Some(String::from_utf16_lossy(&units))
    }
}

/// An SNSS session file: the tabs still open, in their windows' order, each at the page it
/// showed.
pub fn parse_session(b: &[u8]) -> Vec<ImportedItem> {
    #[derive(Default)]
    struct Tab {
        window: i32,
        index: i32,
        selected: i32,
        navs: HashMap<i32, (String, String)>,
    }
    if b.len() <= 8 || &b[..4] != b"SNSS" || !matches!(le32(b, 4), Some(1 | 3)) {
        return Vec::new();
    }
    let mut tabs: HashMap<i32, Tab> = HashMap::new();
    let mut closed_tabs = std::collections::HashSet::new();
    let mut closed_windows = std::collections::HashSet::new();
    let mut p = 8;
    while p + 3 <= b.len() {
        let size = u16::from_le_bytes([b[p], b[p + 1]]) as usize;
        if size < 1 || p + 2 + size > b.len() {
            break;
        }
        let id = b[p + 2];
        let body = &b[p + 3..p + 2 + size];
        p += 2 + size;
        let new = || Tab { selected: -1, ..Tab::default() };
        match id {
            // SetTabWindow {window, tab}
            0 => {
                if let (Some(w), Some(t)) = (le32(body, 0), le32(body, 4)) {
                    tabs.entry(t).or_insert_with(new).window = w;
                }
            }
            // SetTabIndexInWindow {tab, index}
            2 => {
                if let (Some(t), Some(i)) = (le32(body, 0), le32(body, 4)) {
                    tabs.entry(t).or_insert_with(new).index = i;
                }
            }
            // UpdateTabNavigation (a pickle)
            6 => {
                let mut r = Pickle { b: body, p: 4 };
                let (Some(t), Some(i), Some(url)) = (r.int(), r.int(), r.string()) else { continue };
                let title = r.string16().unwrap_or_default();
                tabs.entry(t).or_insert_with(new).navs.insert(i, (url, title));
            }
            // SetSelectedNavigationIndex {tab, index}
            7 => {
                if let (Some(t), Some(i)) = (le32(body, 0), le32(body, 4)) {
                    tabs.entry(t).or_insert_with(new).selected = i;
                }
            }
            16 => {
                if let Some(t) = le32(body, 0) {
                    closed_tabs.insert(t);
                }
            }
            17 => {
                if let Some(w) = le32(body, 0) {
                    closed_windows.insert(w);
                }
            }
            _ => {}
        }
    }
    let mut open: Vec<(i32, Tab)> = tabs.into_iter().filter(|(id, t)| !closed_tabs.contains(id) && !closed_windows.contains(&t.window)).collect();
    open.sort_by_key(|(id, t)| (t.window, t.index, *id));
    open.into_iter()
        .filter_map(|(_, t)| {
            let (url, title) = t.navs.get(&t.selected).or_else(|| t.navs.iter().max_by_key(|(i, _)| **i).map(|(_, n)| n))?;
            keeps_address(url).then(|| tab(title, url, Timestamp::now()))
        })
        .collect()
}

// MARK: Firefox

/// The profile Firefox opens: profiles.ini's Install section, else the Default=1 profile, else
/// the first with a places.sqlite.
pub fn firefox_profile(root: &Path) -> Option<PathBuf> {
    let ini = std::fs::read_to_string(root.join("profiles.ini")).ok()?;
    let mut sections: Vec<(String, HashMap<String, String>)> = Vec::new();
    for line in ini.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((name.to_string(), HashMap::new()));
        } else if let (Some((k, v)), Some(last)) = (line.split_once('='), sections.last_mut()) {
            last.1.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    let resolve = |path: &str, relative: bool| -> Option<PathBuf> {
        if path.contains("..") {
            return None;
        }
        let dir = if relative { root.join(path) } else { PathBuf::from(path) };
        dir.join("places.sqlite").is_file().then_some(dir)
    };
    if let Some(dir) = sections.iter().filter(|(n, _)| n.starts_with("Install")).find_map(|(_, v)| v.get("Default").and_then(|p| resolve(p, !p.starts_with('/')))) {
        return Some(dir);
    }
    let mut profiles: Vec<&(String, HashMap<String, String>)> = sections.iter().filter(|(n, _)| n.starts_with("Profile")).collect();
    profiles.sort_by_key(|(_, v)| v.get("Default").map(String::as_str) != Some("1"));
    profiles.iter().find_map(|(_, v)| resolve(v.get("Path")?, v.get("IsRelative").map(String::as_str) != Some("0")))
}

/// Firefox's default profile as one space: the bookmarks toolbar pinned, the Bookmarks Menu and
/// Other Bookmarks as folders after it, and its last session's tabs in Today.
pub fn firefox_plan(root: &Path) -> Result<ImportPlan, ImportError> {
    let profile = firefox_profile(root).ok_or_else(|| ImportError::NotFoundIn("Firefox".into()))?;
    let pinned = firefox_bookmarks(&profile.join("places.sqlite")).unwrap_or_default();
    let today = firefox_open_tabs(&profile);
    let mut plan = ImportPlan::default();
    if !pinned.is_empty() || !today.is_empty() {
        plan.spaces.push(space("Firefox".into(), "🦊", pinned, today));
    }
    Ok(plan)
}

pub fn firefox_bookmarks(places: &Path) -> Result<Vec<ImportedItem>, ReadError> {
    struct Row {
        id: i64,
        kind: i64,
        title: String,
        guid: String,
        added: i64,
        url: Option<String>,
        page_title: String,
    }
    let snap = snapshot(places)?;
    let mut stmt = snap
        .conn
        .prepare("SELECT b.id, b.type, b.parent, b.title, b.guid, b.dateAdded, p.url, p.title FROM moz_bookmarks b LEFT JOIN moz_places p ON b.fk = p.id ORDER BY b.parent, b.position")
        .map_err(|e| ReadError::Unreadable(e.to_string()))?;
    let mut children: HashMap<i64, Vec<Row>> = HashMap::new();
    let mut by_guid: HashMap<String, i64> = HashMap::new();
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(2).unwrap_or(-1),
                Row {
                    id: r.get(0)?,
                    kind: r.get::<_, Option<i64>>(1)?.unwrap_or(0),
                    title: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    guid: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                    added: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                    url: r.get(6)?,
                    page_title: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                },
            ))
        })
        .map_err(|e| ReadError::Unreadable(e.to_string()))?;
    for (parent, row) in rows.flatten() {
        by_guid.insert(row.guid.clone(), row.id);
        children.entry(parent).or_default().push(row);
    }
    fn convert(r: &Row, children: &HashMap<i64, Vec<Row>>, depth: usize) -> Option<ImportedItem> {
        let created = unix_micros(r.added).unwrap_or_else(Timestamp::now);
        match r.kind {
            1 => {
                let url = r.url.as_deref().filter(|u| keeps_address(u))?;
                let title = if r.title.is_empty() { &r.page_title } else { &r.title };
                Some(tab(title, url, created))
            }
            2 if depth < 64 => {
                let kids: Vec<ImportedItem> = children.get(&r.id).into_iter().flatten().filter_map(|c| convert(c, children, depth + 1)).collect();
                (!kids.is_empty()).then(|| folder(&r.title, kids, created))
            }
            _ => None,
        }
    }
    let items = |guid: &str| -> Vec<ImportedItem> {
        by_guid.get(guid).and_then(|id| children.get(id)).into_iter().flatten().filter_map(|r| convert(r, &children, 1)).collect()
    };
    let mut out = items("toolbar_____");
    for (guid, name) in [("menu________", "Bookmarks Menu"), ("unfiled_____", "Other Bookmarks")] {
        let kids = items(guid);
        if !kids.is_empty() {
            out.push(folder(name, kids, Timestamp::now()));
        }
    }
    Ok(out)
}

/// The tabs of Firefox's last session (sessionstore, compressed as mozLz4).
pub fn firefox_open_tabs(profile: &Path) -> Vec<ImportedItem> {
    let data = ["sessionstore-backups/recovery.jsonlz4", "sessionstore.jsonlz4", "sessionstore-backups/previous.jsonlz4"].iter().find_map(|f| std::fs::read(profile.join(f)).ok());
    let Some(json) = data.as_deref().and_then(moz_lz4) else { return Vec::new() };
    let Ok(root) = serde_json::from_slice::<serde_json::Value>(&json) else { return Vec::new() };
    let mut out = Vec::new();
    for w in root.get("windows").and_then(|w| w.as_array()).into_iter().flatten() {
        for t in w.get("tabs").and_then(|t| t.as_array()).into_iter().flatten() {
            let Some(entries) = t.get("entries").and_then(|e| e.as_array()).filter(|e| !e.is_empty()) else { continue };
            let at = t.get("index").and_then(|i| i.as_i64()).unwrap_or(entries.len() as i64);
            let e = &entries[(at - 1).clamp(0, entries.len() as i64 - 1) as usize];
            let Some(url) = e.get("url").and_then(|u| u.as_str()).filter(|u| keeps_address(u)) else { continue };
            out.push(tab(e.get("title").and_then(|t| t.as_str()).unwrap_or(""), url, Timestamp::now()));
        }
    }
    out
}

/// Firefox's mozLz4: "mozLz40\0", the size as 4 bytes, then one LZ4 block.
pub fn moz_lz4(data: &[u8]) -> Option<Vec<u8>> {
    let rest = data.strip_prefix(b"mozLz40\0")?;
    let size = u32::from_le_bytes(rest.get(..4)?.try_into().ok()?) as usize;
    if size == 0 || size > 512 << 20 {
        return None;
    }
    let out = lz4_block(&rest[4..], size)?;
    (out.len() == size).then_some(out)
}

/// An LZ4 block, decompressed: sequences of literals and matches, up to `size` bytes.
pub fn lz4_block(src: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(size);
    let mut i = 0;
    let length = |i: &mut usize, mut n: usize| -> Option<usize> {
        if n == 15 {
            loop {
                let b = *src.get(*i)?;
                *i += 1;
                n = n.checked_add(b as usize)?;
                if b != 255 {
                    break;
                }
            }
        }
        Some(n)
    };
    while i < src.len() {
        let token = src[i];
        i += 1;
        let literals = length(&mut i, (token >> 4) as usize)?;
        out.extend_from_slice(src.get(i..i.checked_add(literals)?)?);
        i += literals;
        if out.len() > size {
            return None;
        }
        // The last sequence has literals only.
        if i >= src.len() {
            break;
        }
        let offset = u16::from_le_bytes([*src.get(i)?, *src.get(i + 1)?]) as usize;
        i += 2;
        if offset == 0 || offset > out.len() {
            return None;
        }
        let len = length(&mut i, (token & 15) as usize)?.checked_add(4)?;
        if out.len() + len > size {
            return None;
        }
        let start = out.len() - offset;
        for k in 0..len {
            out.push(out[start + k]);
        }
    }
    Some(out)
}

/// Firefox's history: the most recent pages, typed ones counted as typed once.
pub fn firefox_history(root: &Path) -> Result<Vec<crate::chromium_history::ChromiumPage>, ReadError> {
    let profile = firefox_profile(root).ok_or(ReadError::NotFound)?;
    let snap = snapshot(&profile.join("places.sqlite"))?;
    let sql = format!(
        "SELECT url, title, typed, visit_count, last_visit_date FROM moz_places WHERE hidden = 0 AND last_visit_date > 0 ORDER BY last_visit_date DESC LIMIT {}",
        crate::command_bar::HISTORY_KEPT
    );
    let mut stmt = snap.conn.prepare(&sql).map_err(|e| ReadError::Unreadable(e.to_string()))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                r.get::<_, Option<i64>>(4)?.unwrap_or(0),
            ))
        })
        .map_err(|e| ReadError::Unreadable(e.to_string()))?;
    Ok(rows
        .flatten()
        .filter(|(url, ..)| crate::chromium_history::importable(url))
        .filter_map(|(url, title, typed, visits, last)| {
            Some(crate::chromium_history::ChromiumPage {
                url,
                title,
                typed_count: u32::try_from(typed.max(0)).unwrap_or(0),
                visit_count: u32::try_from(visits.max(0)).unwrap_or(u32::MAX),
                last_visit: unix_micros(last)?,
            })
        })
        .collect())
}

// MARK: Bookmarks files and Safari

/// A Netscape bookmarks file (what every browser exports): the bar's or Favorites' bookmarks,
/// then the other folders. The Reading List stays out.
pub fn bookmarks_html(html: &str) -> (Vec<ImportedItem>, Vec<ImportedItem>) {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?is)<DT><H3([^>]*)>(.*?)</H3>|<DT><A [^>]*?HREF="([^"]*)"[^>]*>(.*?)</A>|</DL>"#).expect("bookmarks pattern")
    });
    struct Open {
        name: String,
        items: Vec<ImportedItem>,
        bar: bool,
    }
    let now = Timestamp::now();
    let mut stack = vec![Open { name: String::new(), items: Vec::new(), bar: false }];
    let mut bar_items = Vec::new();
    let close = |stack: &mut Vec<Open>, bar_items: &mut Vec<ImportedItem>| {
        let done = stack.pop().expect("an open folder");
        if done.bar {
            bar_items.extend(done.items);
        } else if !done.items.is_empty()
            && let Some(parent) = stack.last_mut()
        {
            parent.items.push(folder(&done.name, done.items, now));
        }
    };
    for m in RE.captures_iter(html) {
        if let Some(name) = m.get(2) {
            let attrs = m.get(1).map_or("", |a| a.as_str());
            let bar = stack.len() == 1 && attrs.to_ascii_uppercase().contains("PERSONAL_TOOLBAR_FOLDER=\"TRUE\"");
            stack.push(Open { name: unescape(name.as_str()), items: Vec::new(), bar });
        } else if let Some(url) = m.get(3) {
            let url = unescape(url.as_str());
            if keeps_address(&url) && !url.to_ascii_lowercase().starts_with("javascript:") {
                let title = unescape(m.get(4).map_or("", |t| t.as_str()));
                if let Some(open) = stack.last_mut() {
                    open.items.push(tab(&title, &url, now));
                }
            }
        } else if stack.len() > 1 {
            close(&mut stack, &mut bar_items);
        }
    }
    while stack.len() > 1 {
        close(&mut stack, &mut bar_items);
    }
    let mut favorites = bar_items;
    let mut folders = Vec::new();
    for item in stack.pop().map(|o| o.items).unwrap_or_default() {
        let name = item.page_title.to_lowercase();
        if item.is_folder && ["favorites", "favourites", "favorites bar", "favourites bar", "bookmarks bar", "bookmarks toolbar"].contains(&name.as_str()) {
            favorites.extend(item.children);
        } else if item.is_folder && name == "reading list" {
            continue;
        } else if item.is_folder {
            folders.push(item);
        } else {
            favorites.push(item);
        }
    }
    (favorites, folders)
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&").trim().to_string()
}

/// A bookmarks file as one space, its bar's bookmarks first, pinned.
pub fn bookmarks_file_plan(html: &str, title: &str) -> ImportPlan {
    let (mut pinned, folders) = bookmarks_html(html);
    pinned.extend(folders);
    let mut plan = ImportPlan::default();
    if !pinned.is_empty() {
        plan.spaces.push(space(title.into(), "🔖", pinned, Vec::new()));
    }
    plan
}

/// RFC 4180: quoted fields may hold commas, quotes ("") and newlines.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' {
            quoted = true;
        } else if c == ',' {
            row.push(std::mem::take(&mut field));
        } else if c == '\n' || c == '\r' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut field));
            if row.iter().any(|f| !f.is_empty()) {
                rows.push(std::mem::take(&mut row));
            }
            row.clear();
        } else {
            field.push(c);
        }
    }
    row.push(field);
    if row.iter().any(|f| !f.is_empty()) {
        rows.push(row);
    }
    rows
}

/// The logins in a passwords .csv file (Chrome's, Firefox's, Safari's, and most password
/// managers' exports): its url (or origin), username (or login) and password columns. A row
/// without a web address or a password is left out.
pub fn password_csv(text: &str, created: i64) -> Vec<PlainLogin> {
    let mut rows = parse_csv(text).into_iter();
    let Some(header) = rows.next() else { return Vec::new() };
    let header: Vec<String> = header.iter().map(|h| h.trim().to_lowercase()).collect();
    let col = |names: &[&str]| header.iter().position(|h| names.contains(&h.as_str()));
    let (Some(url_at), Some(user_at), Some(pass_at)) = (col(&["url", "origin", "login_uri", "website"]), col(&["username", "login", "login_username", "user name"]), col(&["password", "login_password"])) else {
        return Vec::new();
    };
    rows.filter_map(|r| {
        let address = r.get(url_at)?.trim();
        let password = r.get(pass_at)?;
        if password.is_empty() {
            return None;
        }
        let u = ::url::Url::parse(address).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?;
        Some(PlainLogin {
            origin_url: crate::passwords::page_address(address),
            signon_realm: crate::passwords::realm(u.scheme(), u.host_str()?, u.port()),
            username: r.get(user_at).cloned().unwrap_or_default(),
            username_element: String::new(),
            password_element: String::new(),
            password: password.clone(),
            created,
        })
    })
    .collect()
}

/// What Safari exported: its bookmarks as a space, its passwords and its history.
pub struct SafariExport {
    pub plan: ImportPlan,
    pub logins: Vec<PlainLogin>,
    pub pages: Vec<crate::chromium_history::ChromiumPage>,
}

const SAFARI_FILES: [&str; 3] = ["Bookmarks.html", "History.json", "Passwords.csv"];

/// The folder of Safari's export (unpacked): the files may sit in one folder inside it.
pub fn safari_export_folder(folder: &Path) -> Option<PathBuf> {
    let has = |d: &Path| SAFARI_FILES.iter().any(|f| d.join(f).is_file());
    if has(folder) {
        return Some(folder.to_path_buf());
    }
    std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path()).find(|p| p.is_dir() && has(p))
}

/// Reads Safari's export folder.
pub fn safari_export(folder: &Path, created: i64) -> Result<SafariExport, ImportError> {
    let root = safari_export_folder(folder).ok_or_else(|| ImportError::NotFoundIn("Safari's export".into()))?;
    let mut plan = ImportPlan::default();
    if let Ok(html) = std::fs::read_to_string(root.join("Bookmarks.html")) {
        let (mut pinned, folders) = bookmarks_html(&html);
        pinned.extend(folders);
        if !pinned.is_empty() {
            plan.spaces.push(space("Safari".into(), "🧭", pinned, Vec::new()));
        }
    }
    let logins = std::fs::read_to_string(root.join("Passwords.csv")).map(|t| password_csv(&t, created)).unwrap_or_default();
    let pages = std::fs::read(root.join("History.json")).map(|b| safari_history(&b)).unwrap_or_default();
    Ok(SafariExport { plan, logins, pages })
}

/// History.json: {"history": [{"url", "title", "time_usec", "visit_count"}, …]}.
pub fn safari_history(data: &[u8]) -> Vec<crate::chromium_history::ChromiumPage> {
    let Ok(root) = serde_json::from_slice::<serde_json::Value>(data) else { return Vec::new() };
    let pages = root.get("history").and_then(|h| h.as_array()).into_iter().flatten().filter_map(|e| {
        let url = e.get("url")?.as_str()?;
        crate::chromium_history::importable(url).then_some(())?;
        Some(crate::chromium_history::ChromiumPage {
            url: url.to_string(),
            title: e.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string(),
            typed_count: 0,
            visit_count: e.get("visit_count").and_then(|v| v.as_u64()).map_or(1, |v| u32::try_from(v).unwrap_or(u32::MAX)),
            last_visit: unix_micros(e.get("time_usec")?.as_i64()?)?,
        })
    });
    crate::chromium_history::merge_pages(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("ebrowser-browser-import-{}", crate::Id::new()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_folders_that_are_there_are_offered() {
        let home = temp();
        let list = sources();
        let chrome = list.iter().find(|s| s.id == "chrome").unwrap();
        assert!(!chrome.is_available(&home));
        std::fs::create_dir_all(chrome.data_dir(&home)).unwrap();
        assert!(chrome.is_available(&home));
        assert!(list.iter().find(|s| s.id == "safari").unwrap().is_available(&home), "Safari's export is always offered");
        assert_eq!(list.first().map(|s| s.id), Some("arc"));
        assert!(!chrome.brings().archive && chrome.brings().passwords);
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn reads_chromes_profiles_bookmarks_and_open_tabs() {
        let ud = temp();
        std::fs::write(ud.join("Local State"), r#"{"profile":{"info_cache":{"Default":{"name":"Personal"},"Profile 1":{"name":"Work"}}}}"#).unwrap();
        for (p, bar) in [("Default", "Home site"), ("Profile 1", "Work site")] {
            std::fs::create_dir_all(ud.join(p)).unwrap();
            let bm = serde_json::json!({"roots": {
                "bookmark_bar": {"children": [
                    {"type": "url", "name": bar, "url": "https://example.com/", "date_added": "13300000000000000"},
                    {"type": "folder", "name": "Docs", "children": [{"type": "url", "name": "Spec", "url": "https://spec.example.com/"}]},
                    {"type": "folder", "name": "Empty", "children": []},
                    {"type": "url", "name": "New Tab", "url": "chrome://newtab/"}
                ]},
                "other": {"children": [{"type": "url", "name": "Later", "url": "https://later.example.com/"}]}
            }});
            std::fs::write(ud.join(p).join("Bookmarks"), bm.to_string()).unwrap();
        }
        let plan = chromium_plan("Chrome", &ud).unwrap();
        let titles: Vec<&str> = plan.spaces.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Chrome · Personal", "Chrome · Work"]);
        let home = &plan.spaces[0];
        let pinned: Vec<&str> = home.pinned.iter().map(|i| i.page_title.as_str()).collect();
        assert_eq!(pinned, ["Home site", "Docs", "Other Bookmarks"]);
        assert_eq!(home.profile, None);
        assert_eq!(plan.spaces[1].profile, Some(ImportedProfile { folder: "Profile 1".into(), name: "Work".into() }));
        assert!(chromium_plan("Chrome", &ud.join("nothing")).is_err());
        std::fs::remove_dir_all(ud).ok();
    }

    /// An SNSS file with one window's two tabs, a third closed.
    fn session() -> Vec<u8> {
        fn command(id: u8, body: &[u8]) -> Vec<u8> {
            let mut c = ((body.len() + 1) as u16).to_le_bytes().to_vec();
            c.push(id);
            c.extend_from_slice(body);
            c
        }
        fn ints(v: &[i32]) -> Vec<u8> {
            v.iter().flat_map(|i| i.to_le_bytes()).collect()
        }
        fn nav(tab: i32, index: i32, url: &str, title: &str) -> Vec<u8> {
            let mut p = ints(&[tab, index, url.len() as i32]);
            p.extend_from_slice(url.as_bytes());
            p.resize(p.len().div_ceil(4) * 4, 0);
            p.extend(ints(&[title.encode_utf16().count() as i32]));
            p.extend(title.encode_utf16().flat_map(|u| u.to_le_bytes()));
            p.resize(p.len().div_ceil(4) * 4, 0);
            let mut out = ints(&[p.len() as i32]);
            out.extend(p);
            out
        }
        let mut b = b"SNSS".to_vec();
        b.extend(ints(&[1]));
        for (tab, index) in [(7, 1), (8, 0), (9, 2)] {
            b.extend(command(0, &ints(&[1, tab])));
            b.extend(command(2, &ints(&[tab, index])));
        }
        b.extend(command(6, &nav(7, 0, "https://old.example.com/", "Old")));
        b.extend(command(6, &nav(7, 1, "https://b.example.com/", "Bee")));
        b.extend(command(7, &ints(&[7, 1])));
        b.extend(command(6, &nav(8, 0, "https://a.example.com/", "Ay")));
        b.extend(command(6, &nav(9, 0, "https://closed.example.com/", "Gone")));
        b.extend(command(16, &ints(&[9])));
        b
    }

    #[test]
    fn reads_a_chromium_session() {
        let tabs = parse_session(&session());
        let got: Vec<(&str, &str)> = tabs.iter().map(|t| (t.page_title.as_str(), t.url.as_deref().unwrap())).collect();
        assert_eq!(got, [("Ay", "https://a.example.com/"), ("Bee", "https://b.example.com/")]);
        assert!(parse_session(b"SNSS\x02\0\0\0garbage").is_empty(), "an encrypted session has nothing");
        // A file cut short gives what it has, without reading past its end.
        assert!(parse_session(&session()[..40]).is_empty());
    }

    #[test]
    fn decompresses_lz4() {
        // "abcabcabcabc!" : 3 literals, a match of 9 at offset 3, then 1 literal.
        let block = [0x35, b'a', b'b', b'c', 3, 0, 0x10, b'!'];
        assert_eq!(lz4_block(&block, 13).as_deref(), Some(&b"abcabcabcabc!"[..]));
        let mut moz = b"mozLz40\0".to_vec();
        moz.extend(13u32.to_le_bytes());
        moz.extend(block);
        assert_eq!(moz_lz4(&moz).as_deref(), Some(&b"abcabcabcabc!"[..]));
        assert_eq!(lz4_block(&[0x35, b'a', b'b', b'c', 9, 0], 13), None, "an offset before the start");
    }

    #[test]
    fn reads_firefoxs_bookmarks_and_history() {
        let root = temp();
        let profile = root.join("Profiles/abc.default-release");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::write(root.join("profiles.ini"), "[Install123]\nDefault=Profiles/abc.default-release\n\n[Profile0]\nName=default\nIsRelative=1\nPath=Profiles/abc.default-release\n").unwrap();
        let db = rusqlite::Connection::open(profile.join("places.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT, typed INTEGER, visit_count INTEGER, last_visit_date INTEGER, hidden INTEGER DEFAULT 0);
             CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER, parent INTEGER, position INTEGER, title TEXT, guid TEXT, dateAdded INTEGER);
             INSERT INTO moz_places VALUES (1, 'https://mozilla.org/', 'Mozilla', 1, 5, 1700000000000000, 0), (2, 'https://news.example.com/', 'News', 0, 2, 1700000100000000, 0), (3, 'place:sort=8', '', 0, 0, NULL, 0);
             INSERT INTO moz_bookmarks VALUES (1, 2, NULL, 0, 0, '', 'root________', 0), (2, 2, NULL, 1, 0, 'toolbar', 'toolbar_____', 0), (3, 2, NULL, 1, 1, 'menu', 'menu________', 0),
               (4, 1, 1, 2, 0, 'Moz', 'a', 1700000000000000), (5, 1, 3, 2, 1, 'Recent', 'b', 0), (6, 1, 2, 3, 0, '', 'c', 0);",
        )
        .unwrap();
        drop(db);
        assert_eq!(firefox_profile(&root), Some(profile.clone()));
        let plan = firefox_plan(&root).unwrap();
        let pinned: Vec<&str> = plan.spaces[0].pinned.iter().map(|i| i.page_title.as_str()).collect();
        assert_eq!(pinned, ["Moz", "Bookmarks Menu"]);
        assert_eq!(plan.spaces[0].pinned[1].children[0].page_title, "News", "an untitled bookmark takes its page's title");
        let pages = firefox_history(&root).unwrap();
        let urls: Vec<&str> = pages.iter().map(|p| p.url.as_str()).collect();
        assert_eq!(urls, ["https://news.example.com/", "https://mozilla.org/"]);
        assert_eq!(pages[1].typed_count, 1);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn reads_a_bookmarks_file() {
        let html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<DL><p>
  <DT><H3 PERSONAL_TOOLBAR_FOLDER="true">Bookmarks Bar</H3>
  <DL><p>
    <DT><A HREF="https://bar.example.com/" ADD_DATE="1">Bar &amp; more</A>
  </DL><p>
  <DT><H3>Work</H3>
  <DL><p>
    <DT><A HREF="https://work.example.com/">Work</A>
    <DT><A HREF="javascript:alert(1)">Bookmarklet</A>
  </DL><p>
  <DT><H3>Reading List</H3>
  <DL><p><DT><A HREF="https://later.example.com/">Later</A></DL><p>
  <DT><A HREF="https://loose.example.com/">Loose</A>
</DL>"#;
        let (favorites, folders) = bookmarks_html(html);
        let f: Vec<&str> = favorites.iter().map(|i| i.page_title.as_str()).collect();
        assert_eq!(f, ["Bar & more", "Loose"]);
        assert_eq!(folders.len(), 1);
        assert_eq!(folders[0].page_title, "Work");
        assert_eq!(folders[0].children.len(), 1, "a bookmarklet stays out");
        let plan = bookmarks_file_plan(html, "Bookmarks");
        assert_eq!(plan.spaces[0].pinned.len(), 3);
    }

    #[test]
    fn reads_a_passwords_csv() {
        let csv = "\u{feff}Title,URL,Username,Password,Notes,OTPAuth\r\nShop,https://shop.example.com/login?next=x,ada,\"pa,ss\"\"word\",\"two\nlines\",\nNo password,https://x.example.com/,bob,,,\nApp,ftp://files.example.com/,c,secret,,\n";
        let logins = password_csv(csv, 13_300_000_000_000_000);
        assert_eq!(logins.len(), 1);
        assert_eq!(logins[0].signon_realm, "https://shop.example.com/");
        assert_eq!(logins[0].origin_url, "https://shop.example.com/login");
        assert_eq!((logins[0].username.as_str(), logins[0].password.as_str()), ("ada", "pa,ss\"word"));
        let firefox = "\"url\",\"username\",\"password\",\"httpRealm\"\n\"http://localhost:8080\",\"me\",\"pw\",\"\"\n";
        assert_eq!(password_csv(firefox, 0)[0].signon_realm, "http://localhost:8080/");
        assert!(password_csv("name,note\nx,y\n", 0).is_empty());
    }

    #[test]
    fn reads_safaris_export() {
        let dir = temp();
        let inner = dir.join("Safari Export");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("Bookmarks.html"), r#"<DL><DT><H3>Favorites</H3><DL><DT><A HREF="https://fav.example.com/">Fav</A></DL></DL>"#).unwrap();
        std::fs::write(inner.join("Passwords.csv"), "Title,URL,Username,Password\nA,https://a.example.com/,ada,pw\n").unwrap();
        std::fs::write(inner.join("History.json"), r#"{"history":[{"url":"https://a.example.com/","title":"A","time_usec":1700000000000000,"visit_count":3},{"url":"https://a.example.com/","title":"","time_usec":1700000500000000,"visit_count":2}]}"#).unwrap();
        let e = safari_export(&dir, 0).unwrap();
        assert_eq!(e.plan.spaces[0].title, "Safari");
        assert_eq!(e.plan.spaces[0].pinned[0].page_title, "Fav");
        assert_eq!(e.logins.len(), 1);
        assert_eq!((e.pages.len(), e.pages[0].visit_count), (1, 5));
        assert!(safari_export(&dir.join("nothing"), 0).is_err());
        std::fs::remove_dir_all(dir).ok();
    }
}
