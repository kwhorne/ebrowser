//! What is dragged onto the sidebar from outside it (Cra's `SidebarLinkDrop`, #419, #926): a link
//! from a page or another app (Mail, Notes, Safari) opens as a new tab where it is let go, a file
//! the browser shows (from the Finder) too, and selected text searches with the space's engine.
//! And a tab dragged with ⌥ held is copied, not moved (Cra's `SidebarOptionDrop`, #1067).

use crate::Id;
use crate::drag::{DropPlace, DropPointer, DropTarget, HitRow, Sections};
use crate::sidebar::{SidebarDocument, SidebarItem};

/// One pasteboard item, as the types a link comes in: `public.url`, its text (`public.url-name`,
/// which Chromium and Safari write), plain text, and a file's own `public.file-url`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DragItem {
    pub url: Option<String>,
    pub name: Option<String>,
    pub text: Option<String>,
    pub file: Option<String>,
}

/// The tab a drop opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkTab {
    pub url: String,
    /// "" leaves the title to the page.
    pub title: String,
}

/// `text` when it is a web page's address: http or https, with a host, one word.
pub fn web_address(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    let u = ::url::Url::parse(t).ok()?;
    (matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty())).then(|| t.to_string())
}

/// What the browser shows in a tab rather than downloading: images, PDFs, pages, text, audio and
/// video. A disk image, an archive or an app would only be downloaded again.
pub const SHOWN_EXTENSIONS: [&str; 31] = [
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "avif", "apng", "pdf", "html", "htm", "xhtml", "shtml", "txt", "text", "json", "xml",
    "mp4", "m4v", "webm", "ogv", "mp3", "m4a", "wav", "ogg", "oga", "opus", "flac", "aac",
];

/// `address` when it is a file:// URL naming a file (not a folder) the browser shows.
fn shown_file(address: &str) -> Option<String> {
    let u = ::url::Url::parse(address).ok()?;
    if u.scheme() != "file" || address.ends_with('/') {
        return None;
    }
    let ext = u.path().rsplit('/').next()?.rsplit_once('.')?.1.to_lowercase();
    SHOWN_EXTENSIONS.contains(&ext.as_str()).then(|| address.to_string())
}

/// Dropped text as one search: its words on one line, at most 512 characters.
pub fn search_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(512).collect()
}

/// The tab a drop opens (Cra's `SidebarLinkDrop.tab`): the first item holding a file the browser
/// shows, or a web page's address (its URL, else its text), titled by the link's name when it
/// has one of its own. With `search`, text that is no address (words from a page, Notes, Mail)
/// becomes a tab searching for it; an address typed without its scheme opens as itself; text
/// naming another kind of address (file:, javascript:), or a drag carrying a link that isn't a
/// web page's, opens nothing.
pub fn tab_from(items: &[DragItem], search: Option<&dyn Fn(&str) -> String>) -> Option<LinkTab> {
    for item in items {
        if let Some(file) = item.file.as_deref().and_then(shown_file) {
            return Some(LinkTab { url: file, title: String::new() });
        }
        if let Some(url) = item.url.as_deref().and_then(web_address) {
            let name = item.name.as_deref().map(search_text).unwrap_or_default();
            let title = if name == url { String::new() } else { name };
            return Some(LinkTab { url, title });
        }
        if let Some(url) = item.text.as_deref().and_then(web_address) {
            return Some(LinkTab { url, title: String::new() });
        }
    }
    let search = search?;
    if items.iter().any(|i| i.url.is_some() || i.file.is_some()) {
        return None;
    }
    let query = items.iter().filter_map(|i| i.text.as_deref().map(search_text)).find(|q| !q.is_empty())?;
    if query.contains("://") || query.to_lowercase().starts_with("javascript:") {
        return None;
    }
    // As the address bar reads typed text, without file paths: dropped text never opens a file.
    if crate::typed::looks_like_url(&query, false) {
        return web_address(&crate::typed::from_input(&query, "")).map(|url| LinkTab { url, title: String::new() });
    }
    Some(LinkTab { url: search(&query), title: String::new() })
}

/// Where an ⌥-drag would put the dragged row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Slot,
    Folder,
    Split,
    SplitRow,
}

impl Place {
    /// The place a drop target is.
    pub fn of(target: &DropTarget, doc: &SidebarDocument) -> Place {
        match target {
            DropTarget::Insert { .. } => Place::Slot,
            DropTarget::Into(id) if doc.item(*id).is_some_and(|i| i.is_split()) => Place::SplitRow,
            DropTarget::Into(_) => Place::Folder,
            DropTarget::Split { .. } => Place::Split,
        }
    }
}

/// Whether letting go copies the dragged row instead of moving it (Cra's `SidebarOptionDrop`):
/// a single tab, ⌥ held, into a slot of a list or onto a folder. Combining into a split, or onto
/// a split's row, moves as before.
pub fn copies(option: bool, dragged_is_tab: bool, place: Option<Place>) -> bool {
    option && dragged_is_tab && matches!(place, Some(Place::Slot | Place::Folder))
}

impl SidebarDocument {
    /// Where a link let go at the pointer opens (Cra: an outside item takes the places a dragged
    /// row does): before or after a row by its halves, onto a folder's middle at its top, into an
    /// open folder from its bottom quarter; off the rows, Pinned's or Today's end. Never into a
    /// split or a live folder, which hold only their own.
    pub fn resolve_link_drop(&self, at: DropPointer, rows: &[HitRow], sections: &Sections) -> DropPlace {
        let y = at.y;
        let half = sections.half_spacing;
        let target = if let Some(r) = rows.iter().find(|r| y >= r.top - half && y < r.top + r.height + half) {
            let f = (y - r.top) / r.height.max(1.0);
            let before = DropTarget::Insert { parent: r.parent, index: r.index };
            let after = DropTarget::Insert { parent: r.parent, index: r.index + 1 };
            if self.item(r.item).is_some_and(|i| i.is_folder()) {
                if f < 0.25 {
                    before
                } else if f >= 0.75 {
                    if rows.iter().any(|c| c.parent == r.item) { DropTarget::Insert { parent: r.item, index: 0 } } else { after }
                } else {
                    DropTarget::Into(r.item)
                }
            } else if f < 0.5 {
                before
            } else {
                after
            }
        } else if y < (sections.pinned_bottom + sections.today_top) / 2.0 {
            let index = if y < sections.pinned_top { 0 } else { self.children(sections.pinned).len() };
            DropTarget::Insert { parent: sections.pinned, index }
        } else {
            let first = rows.iter().find(|r| r.parent == sections.today).map_or(sections.today_top, |r| r.top);
            let index = if y < first { 0 } else { self.children(sections.today).len() };
            DropTarget::Insert { parent: sections.today, index }
        };
        let parent = match target {
            DropTarget::Insert { parent, .. } | DropTarget::Into(parent) => parent,
            DropTarget::Split { with, .. } => with,
        };
        let takes = self.item(parent).is_some_and(|p| !p.is_split() && !p.is_tab()) && self.live_folder_containing(parent).is_none();
        if !takes {
            return DropPlace::default();
        }
        let mut place = DropPlace { target: Some(target), line: None };
        if let DropTarget::Insert { parent, index } = target {
            place.line = self.drop_line(parent, index, rows, half);
        }
        place
    }

    /// The insertion line for a drop at `index` among `parent`'s children: above the row there,
    /// else below the last row of the one before, else below the parent's own row.
    pub(crate) fn drop_line(&self, parent: Id, index: usize, rows: &[HitRow], half: f64) -> Option<(f64, usize)> {
        let inside = |id: Id, ancestor: Id| id == ancestor || self.is_under(id, ancestor);
        let kids = self.item(parent).map(|p| p.children.clone()).unwrap_or_default();
        let line_y = if let Some(r) = kids.get(index).and_then(|k| rows.iter().find(|r| r.item == *k)) {
            Some(r.top - half)
        } else if let Some(r) = index.checked_sub(1).and_then(|i| kids.get(i)).and_then(|k| rows.iter().rev().find(|r| inside(r.item, *k))) {
            Some(r.top + r.height + half)
        } else {
            rows.iter().find(|r| r.item == parent).map(|r| r.top + r.height + half)
        };
        let depth = rows.iter().find(|r| r.item == parent).map_or(0, |r| r.depth + 1);
        line_y.map(|y| (y, depth))
    }

    /// A new tab of `url`, titled `title` until its page says, where `target` puts it (a slot, or
    /// a folder's top). None for a target that takes no tab.
    pub fn insert_tab_at(&mut self, target: DropTarget, url: &str, title: &str) -> Option<Id> {
        let (parent, index) = match target {
            DropTarget::Insert { parent, index } => (parent, index),
            DropTarget::Into(folder) => (folder, 0),
            DropTarget::Split { .. } => return None,
        };
        let p = self.item(parent)?;
        if p.is_split() || p.is_tab() {
            return None;
        }
        let item = SidebarItem::new_tab(url, title, Some(parent));
        let id = item.id;
        let p = self.item_mut(parent)?;
        let at = index.min(p.children.len());
        p.children.insert(at, id);
        self.push_item(item);
        Some(id)
    }

    /// A copy of the tab `tab`, its page and title, where `target` puts it; the original stays.
    pub fn copy_tab_to(&mut self, tab: Id, target: DropTarget) -> Option<Id> {
        let data = self.item(tab)?.tab()?.clone();
        let title = self.item(tab)?.display_title();
        let id = self.insert_tab_at(target, &data.url, &title)?;
        if let Some(t) = self.tab_mut(id) {
            t.saved_url = if data.saved_url.is_empty() { data.url.clone() } else { data.saved_url.clone() };
            t.saved_title = if data.saved_title.is_empty() { title } else { data.saved_title.clone() };
        }
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(url: &str, name: Option<&str>) -> DragItem {
        DragItem { url: Some(url.into()), name: name.map(Into::into), ..Default::default() }
    }

    fn text(t: &str) -> DragItem {
        DragItem { text: Some(t.into()), ..Default::default() }
    }

    fn search(q: &str) -> String {
        format!("https://search.example/?q={}", q.replace(' ', "+"))
    }

    // Cra's SidebarLinkDropTests.
    #[test]
    fn a_link_opens_with_its_name() {
        assert_eq!(tab_from(&[link("https://example.com/a", Some("A  page\nhere"))], None), Some(LinkTab { url: "https://example.com/a".into(), title: "A page here".into() }));
        assert_eq!(tab_from(&[link("https://example.com/", Some("https://example.com/"))], None).unwrap().title, "");
        assert_eq!(tab_from(&[text(" https://example.com/x ")], None).unwrap().url, "https://example.com/x");
        assert_eq!(tab_from(&[link("javascript:alert(1)", None)], None), None);
        assert_eq!(tab_from(&[link("mailto:a@b.c", None)], Some(&search)), None, "a link that isn't a page's searches nothing");
        assert_eq!(tab_from(&[link("https://", None)], None), None);
    }

    #[test]
    fn files_the_browser_shows_open() {
        let file = |f: &str| DragItem { file: Some(f.into()), ..Default::default() };
        assert_eq!(tab_from(&[file("file:///Users/me/Downloads/report.PDF")], None).unwrap().url, "file:///Users/me/Downloads/report.PDF");
        assert_eq!(tab_from(&[file("file:///Users/me/Downloads/disk.dmg")], None), None);
        assert_eq!(tab_from(&[file("file:///Users/me/Downloads/")], None), None);
        assert_eq!(tab_from(&[file("file:///Users/me/notes")], None), None);
    }

    #[test]
    fn text_searches_or_opens_as_typed() {
        assert_eq!(tab_from(&[text("  rust   async\nbook ")], Some(&search)).unwrap().url, "https://search.example/?q=rust+async+book");
        assert_eq!(tab_from(&[text("example.com/news")], Some(&search)).unwrap().url, "https://example.com/news");
        assert_eq!(tab_from(&[text("/etc/passwd")], Some(&search)).unwrap().url, "https://search.example/?q=/etc/passwd", "a path is searched for");
        assert_eq!(tab_from(&[text("file:///etc/passwd")], Some(&search)), None);
        assert_eq!(tab_from(&[text("javascript:alert(1)")], Some(&search)), None);
        assert_eq!(tab_from(&[text("words")], None), None, "no engine, no search");
        assert_eq!(tab_from(&[text("   ")], Some(&search)), None);
        assert_eq!(search_text(&"a ".repeat(400)).chars().count(), 512);
    }

    // Cra's SidebarOptionDropTests.
    #[test]
    fn option_copies_a_tab_into_a_slot_or_folder() {
        assert!(copies(true, true, Some(Place::Slot)));
        assert!(copies(true, true, Some(Place::Folder)));
        assert!(!copies(true, true, Some(Place::Split)));
        assert!(!copies(true, true, Some(Place::SplitRow)));
        assert!(!copies(false, true, Some(Place::Slot)));
        assert!(!copies(true, false, Some(Place::Slot)), "a folder moves");
        assert!(!copies(true, true, None));
    }

    fn doc() -> (SidebarDocument, Id, Id, Id, Id, Sections) {
        let mut d = SidebarDocument::fresh();
        let space = d.spaces[0].id;
        let (pinned, today) = (d.spaces[0].pinned_container_id, d.spaces[0].today_container_id);
        let a = d.add_tab(today, "https://a.example/", false).unwrap();
        let folder = d.create_folder("Reading", pinned, None).unwrap();
        let _ = space;
        let sections = Sections { pinned, today, pinned_top: 0.0, pinned_bottom: 36.0, today_top: 60.0, half_spacing: 1.0, pane_limit: 2 };
        (d, pinned, today, a, folder, sections)
    }

    #[test]
    fn a_link_goes_where_a_row_would() {
        let (mut d, pinned, today, a, folder, sections) = doc();
        let rows = [
            HitRow { item: folder, parent: pinned, index: 0, depth: 0, top: 0.0, height: 34.0 },
            HitRow { item: a, parent: today, index: 0, depth: 0, top: 60.0, height: 34.0 },
        ];
        let at = |y: f64| DropPointer { y, leading: true, now: 0.0 };
        assert_eq!(d.resolve_link_drop(at(17.0), &rows, &sections).target, Some(DropTarget::Into(folder)));
        assert_eq!(d.resolve_link_drop(at(62.0), &rows, &sections).target, Some(DropTarget::Insert { parent: today, index: 0 }));
        let below = d.resolve_link_drop(at(90.0), &rows, &sections);
        assert_eq!(below.target, Some(DropTarget::Insert { parent: today, index: 1 }));
        assert_eq!(below.line, Some((95.0, 0)));
        assert_eq!(d.resolve_link_drop(at(300.0), &rows, &sections).target, Some(DropTarget::Insert { parent: today, index: 1 }));

        let new = d.insert_tab_at(DropTarget::Into(folder), "https://b.example/", "B").unwrap();
        assert_eq!(d.item(folder).unwrap().children, vec![new]);
        assert_eq!(d.item(new).unwrap().display_title(), "B");
        assert_eq!(d.insert_tab_at(DropTarget::Insert { parent: today, index: 99 }, "https://c.example/", "").map(|id| d.item(today).unwrap().children.last() == Some(&id)), Some(true));

        // ⌥: a copy goes there, the original stays.
        let copy = d.copy_tab_to(a, DropTarget::Insert { parent: pinned, index: 0 }).unwrap();
        assert_ne!(copy, a);
        assert_eq!(d.item(pinned).unwrap().children[0], copy);
        assert!(d.item(today).unwrap().children.contains(&a));
        assert_eq!(d.item(copy).unwrap().tab().unwrap().url, "https://a.example/");
        assert_eq!(d.copy_tab_to(folder, DropTarget::Insert { parent: today, index: 0 }), None, "only a tab");
    }
}
