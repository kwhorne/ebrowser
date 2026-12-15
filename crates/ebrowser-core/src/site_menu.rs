//! The site menu: the sliders at the end of the sidebar's address field (Arc's Site Control
//! Center, Cra's SiteControlCenter and SiteMoreMenu). It names the site and its connection, copies
//! its address, switches the per-site settings (Ad Blocking, Developer Mode, Automatic Picture in
//! Picture) and clears what the site keeps (cache, cookies, all its data).

use crate::settings::AppSettings;

/// A switch in the menu's Settings group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    /// Off says the page needs a reload to load what blocking held back.
    AdBlocking,
    DeveloperMode,
    AutoPictureInPicture,
}

impl Switch {
    pub fn title(self, on: bool) -> &'static str {
        match (self, on) {
            (Switch::AdBlocking, true) => "Ad Blocking",
            (Switch::AdBlocking, false) => "Ad Blocking (Off · Reload page)",
            (Switch::DeveloperMode, _) => "Developer Mode",
            (Switch::AutoPictureInPicture, _) => "Automatic Picture-In-Picture",
        }
    }
}

/// What the menu shows for one page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteMenu {
    /// The site's name: its host without "www.".
    pub site: String,
    /// An https page.
    pub secure: bool,
    /// The switches in order, each with its state.
    pub switches: Vec<(Switch, bool)>,
}

impl SiteMenu {
    /// The menu for `url`, or None where the page isn't a web site (a new tab, a file).
    pub fn for_page(url: &str, settings: &AppSettings) -> Option<SiteMenu> {
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) {
            return None;
        }
        let site = AppSettings::site_key(url)?;
        let mut switches = vec![(Switch::DeveloperMode, settings.is_developer_mode(url))];
        // Ad Blocking only where blocking is on (Settings ▸ Privacy), after Developer Mode as in Arc.
        if settings.block_ads_and_trackers() && AppSettings::filter_host(url).is_some() {
            switches.push((Switch::AdBlocking, !settings.blocking_paused(url)));
        }
        switches.push((Switch::AutoPictureInPicture, settings.allows_auto_picture_in_picture(url)));
        Some(SiteMenu { site, secure: lower.starts_with("https://"), switches })
    }

    pub fn connection(&self) -> &'static str {
        if self.secure { "Connection is secure" } else { "Connection is not secure" }
    }
}

/// Whether WebKit's data record named `record` (its registrable domain, "example.com", or a bare
/// host or address) belongs to the site `site`: the same name, or one the site's host ends in.
pub fn record_belongs(record: &str, site: &str) -> bool {
    let record = record.trim_end_matches('.').to_ascii_lowercase();
    let site = site.trim_end_matches('.').to_ascii_lowercase();
    !record.is_empty() && (site == record || site.ends_with(&format!(".{record}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_web_page_gets_the_menu_with_its_switches() {
        let mut s = AppSettings::default();
        s.set_block_ads_and_trackers(true);
        let m = SiteMenu::for_page("https://www.example.com/a?b", &s).unwrap();
        assert_eq!(m.site, "example.com");
        assert!(m.secure);
        assert_eq!(m.switches, vec![(Switch::DeveloperMode, false), (Switch::AdBlocking, true), (Switch::AutoPictureInPicture, true)]);
        s.toggle_filters(&AppSettings::filter_host("https://www.example.com/").unwrap());
        let m = SiteMenu::for_page("https://www.example.com/", &s).unwrap();
        assert_eq!(m.switches[1], (Switch::AdBlocking, false));
        assert_eq!(Switch::AdBlocking.title(false), "Ad Blocking (Off · Reload page)");
        // A local server starts in Developer Mode, over http.
        let local = SiteMenu::for_page("http://127.0.0.1:8767/x.html", &s).unwrap();
        assert_eq!(local.switches[0], (Switch::DeveloperMode, true));
        assert_eq!(local.connection(), "Connection is not secure");
        // Without blocking, no Ad Blocking row; no menu off the web.
        s.set_block_ads_and_trackers(false);
        assert!(!SiteMenu::for_page("https://example.com/", &s).unwrap().switches.iter().any(|(w, _)| *w == Switch::AdBlocking));
        assert_eq!(SiteMenu::for_page("about:blank", &s), None);
        assert_eq!(SiteMenu::for_page("file:///tmp/a.html", &s), None);
    }

    #[test]
    fn a_data_record_belongs_to_its_site_and_its_subdomains_only() {
        assert!(record_belongs("example.com", "example.com"));
        assert!(record_belongs("example.com", "mail.example.com"));
        assert!(record_belongs("127.0.0.1", "127.0.0.1"));
        assert!(!record_belongs("ample.com", "example.com"));
        assert!(!record_belongs("other.com", "example.com"));
        assert!(!record_belongs("", "example.com"));
    }
}
