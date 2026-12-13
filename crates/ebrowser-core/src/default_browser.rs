//! Links from other apps, and being the default browser (Cra's `openExternalURL` and
//! `SystemIntegration`).
//!
//! Every web link another app opens comes to the default browser. Cra sends it where Arc's Air
//! Traffic Control says: the first route that matches, else the default, "Links from other apps
//! open in Little Arc". ebrowser does the same with the routes and default kept in settings.json.

use crate::settings::{AppSettings, LinkDestination};

/// A link another app may open here: a web page with a host, or a file of a kind Info.plist
/// takes (Finder's Open With, a double-click on a page saved to disk). Anything else (`javascript:`,
/// `data:`, an app's own scheme, any other file) is not opened from outside.
pub fn opens_from_other_app(url: &str) -> bool {
    crate::peek::web_page(url).is_some() || local_file_name(url).is_some()
}

/// The kinds of file ebrowser opens from Finder, as Info.plist's document types list them: web
/// pages, and PDFs (as an alternative to Preview, as in Cra).
pub const OPENED_FILE_KINDS: [&str; 5] = ["html", "htm", "xhtml", "xht", "pdf"];

/// A file on this Mac of a kind ebrowser opens: its name, as a Little Window's bar shows it.
/// None for anything else, and for a file on another machine (`file://server/...`).
pub fn local_file_name(url: &str) -> Option<String> {
    let u = ::url::Url::parse(url).ok()?;
    if u.scheme() != "file" || !matches!(u.host_str(), None | Some("") | Some("localhost")) {
        return None;
    }
    let path = u.to_file_path().ok()?;
    let kind = path.extension()?.to_str()?.to_ascii_lowercase();
    if !OPENED_FILE_KINDS.contains(&kind.as_str()) {
        return None;
    }
    path.file_name()?.to_str().map(str::to_string)
}

/// Settings ▸ Links ▸ "Links from other apps": what the pop-up offers, in order.
pub const LINK_CHOICES: [&str; 2] = ["Open in a Little Window", "Open in a new tab"];

/// The pop-up's item for where links go now. A space or a Little Window over a space set in
/// settings.json shows as the kind it is.
pub fn link_choice(settings: &AppSettings) -> usize {
    if settings.default_link_destination.is_little_window() { 0 } else { 1 }
}

/// The default for the pop-up's item `index`; None for an item there isn't. Picking the kind it
/// already is keeps a space set in settings.json.
pub fn destination_for_choice(index: usize, now: LinkDestination) -> Option<LinkDestination> {
    match index {
        0 if now.is_little_window() => Some(now),
        0 => Some(LinkDestination::LITTLE_WINDOW_IN_USE),
        1 if !now.is_little_window() => Some(now),
        1 => Some(LinkDestination::MostRecentSpace),
        _ => None,
    }
}

/// Who opens web links now, as macOS answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DefaultBrowser {
    /// This app.
    Ebrowser,
    /// Another app, by its name when macOS gives one.
    Other(Option<String>),
    /// Run outside an app bundle (`cargo run`): macOS opens links only in apps.
    NotBundled,
}

impl DefaultBrowser {
    /// Settings ▸ General's line under "Default Browser" (Cra's wording).
    pub fn note(&self) -> String {
        match self {
            DefaultBrowser::Ebrowser => "Links you click in other apps open in ebrowser.".into(),
            DefaultBrowser::Other(name) => format!(
                "Links you click in other apps open in {}. ebrowser works best as your default browser.",
                name.as_deref().unwrap_or("another browser")
            ),
            DefaultBrowser::NotBundled => "Only ebrowser.app can be the default browser: this copy runs outside an app bundle.".into(),
        }
    }

    /// Whether "Make Default" has anything to do.
    pub fn can_be_made_default(&self) -> bool {
        matches!(self, DefaultBrowser::Other(_))
    }
}

/// An app's name as Finder shows it, from its bundle's path: `/Applications/Arc.app` is "Arc".
pub fn app_name(path: &str) -> Option<String> {
    let last = path.trim_end_matches('/').rsplit('/').next()?;
    let name = last.strip_suffix(".app").unwrap_or(last);
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Id;

    #[test]
    fn only_web_pages_come_from_other_apps() {
        for url in [
            "https://example.com",
            "http://localhost:8765/page.html?q=1#x",
            "https://bær.no/",
            "file:///Users/me/Saved%20Page.html",
            "file:///tmp/A.HTM",
            "file://localhost/tmp/report.pdf",
            "file:///tmp/page.xhtml",
        ] {
            assert!(opens_from_other_app(url), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "file:///tmp/notes.txt",
            "file:///tmp/",
            "file://server/share/page.html",
            "javascript:alert(1)",
            "data:text/html,hi",
            "ebrowser://settings",
            "https:///path",
            "mailto:a@b.c",
            "",
        ] {
            assert!(!opens_from_other_app(url), "{url}");
        }
        assert_eq!(local_file_name("file:///Users/me/Saved%20Page.html").as_deref(), Some("Saved Page.html"));
        assert_eq!(local_file_name("https://example.com/a.html"), None);
    }

    #[test]
    fn the_pop_up_shows_and_keeps_the_kind() {
        let mut s = AppSettings::default();
        assert_eq!(s.default_link_destination, LinkDestination::LITTLE_WINDOW_IN_USE, "Arc's default");
        assert_eq!(link_choice(&s), 0);
        let space = Id::new();
        s.default_link_destination = LinkDestination::Space(space);
        assert_eq!(link_choice(&s), 1);
        // A space from settings.json stays when its kind is picked again.
        assert_eq!(destination_for_choice(1, s.default_link_destination), Some(LinkDestination::Space(space)));
        assert_eq!(destination_for_choice(0, s.default_link_destination), Some(LinkDestination::LITTLE_WINDOW_IN_USE));
        let over = LinkDestination::LittleWindow { space: Some(space) };
        assert_eq!(destination_for_choice(0, over), Some(over));
        assert_eq!(destination_for_choice(1, over), Some(LinkDestination::MostRecentSpace));
        assert_eq!(destination_for_choice(2, over), None);
    }

    #[test]
    fn notes_and_names() {
        assert_eq!(app_name("/Applications/Arc.app"), Some("Arc".into()));
        assert_eq!(app_name("/Applications/Safari.app/"), Some("Safari".into()));
        assert_eq!(app_name(""), None);
        assert!(DefaultBrowser::Other(Some("Arc".into())).note().contains("open in Arc."));
        assert!(DefaultBrowser::Other(None).note().contains("another browser"));
        assert!(DefaultBrowser::Other(None).can_be_made_default());
        assert!(!DefaultBrowser::Ebrowser.can_be_made_default());
        assert!(!DefaultBrowser::NotBundled.can_be_made_default());
    }
}
