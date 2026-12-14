//! Settings ▸ Advanced ▸ Export spaces and pinned tabs (Cra's SidebarExport): every space's
//! favorites, pinned tabs and folders as a Netscape bookmarks file, which Chrome, Safari, Firefox
//! and other browsers import. A space is a folder; its favorites a folder in it; a split's panes
//! are each a bookmark.

use crate::sidebar::{SidebarDocument, SidebarItem};
use crate::{Id, Timestamp};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn bookmark(out: &mut String, depth: usize, url: &str, title: &str, at: i64) {
    let pad = "    ".repeat(depth);
    out.push_str(&format!("{pad}<DT><A HREF=\"{}\" ADD_DATE=\"{at}\">{}</A>\n", escape(url), escape(title)));
}

fn folder(out: &mut String, depth: usize, title: &str, at: i64, body: impl FnOnce(&mut String)) {
    let pad = "    ".repeat(depth);
    out.push_str(&format!("{pad}<DT><H3 ADD_DATE=\"{at}\">{}</H3>\n{pad}<DL><p>\n", escape(title)));
    body(out);
    out.push_str(&format!("{pad}</DL><p>\n"));
}

fn items(doc: &SidebarDocument, out: &mut String, depth: usize, list: Vec<&SidebarItem>, at: i64, seen: &mut Vec<Id>) {
    for item in list {
        if seen.contains(&item.id) {
            continue;
        }
        seen.push(item.id);
        if let Some(tab) = item.tab() {
            if !item.is_empty_tab() {
                bookmark(out, depth, &tab.url, &item.display_title(), at);
            }
        } else if item.is_split() {
            for pane in doc.children(item.id) {
                if let Some(tab) = pane.tab().filter(|_| !pane.is_empty_tab()) {
                    bookmark(out, depth, &tab.url, &pane.display_title(), at);
                }
            }
        } else {
            let children = doc.children(item.id);
            let title = item.display_title();
            folder(out, depth, if title.is_empty() { "Folder" } else { &title }, at, |out| items(doc, out, depth + 1, children, at, seen));
        }
    }
}

/// The bookmarks file for `doc`'s spaces, in their order.
pub fn netscape_html(doc: &SidebarDocument, now: Timestamp) -> String {
    let at = now.as_datetime().timestamp();
    let mut out = String::from(
        "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<!-- This is an automatically generated file. -->\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n",
    );
    let mut seen = Vec::new();
    for space in doc.ordered_spaces() {
        let favorites = doc.children(space.favorites_container_id);
        let pinned = doc.children(space.pinned_container_id);
        if favorites.is_empty() && pinned.is_empty() {
            continue;
        }
        let title = if space.title.is_empty() { "Space".to_string() } else { space.title.clone() };
        folder(&mut out, 1, &title, at, |out| {
            if !favorites.is_empty() {
                folder(out, 2, "Favorites", at, |out| items(doc, out, 3, favorites, at, &mut seen));
            }
            items(doc, out, 2, pinned, at, &mut seen);
        });
    }
    out.push_str("</DL><p>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_become_folders_with_their_favorites_and_pinned_tabs() {
        let mut doc = SidebarDocument::fresh();
        let space = doc.ordered_spaces()[0].clone();
        let a = doc.add_tab(space.pinned_container_id, "https://a.example/?x=1&y=<2>", false).unwrap();
        doc.item_mut(a).unwrap().title = Some("A & B".into());
        doc.add_tab(space.favorites_container_id, "https://fav.example/", false).unwrap();
        let html = netscape_html(&doc, Timestamp::now());
        assert!(html.starts_with("<!DOCTYPE NETSCAPE-Bookmark-file-1>"));
        assert!(html.contains("<H3 ADD_DATE=") && html.contains(">Favorites</H3>"));
        assert!(html.contains("HREF=\"https://a.example/?x=1&amp;y=&lt;2&gt;\"") && html.contains(">A &amp; B</A>"));
        assert!(html.contains("HREF=\"https://fav.example/\""));
    }
}
