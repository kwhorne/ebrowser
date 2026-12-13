//! Settings ▸ Tabs ▸ Memory ▸ "Always keep these sites active" (Cra's KeepActiveSites, GitHub #458):
//! Arc's and Chrome's list at arc://settings/performance, the sites whose pages tab sleeping
//! never closes by the clock, and closes last when the Mac is short of memory. Chrome reads
//! `example.com` as the site and its subdomains and `.example.com` as that address only; the
//! entry keeps the two apart as a switch, and reads both forms when they are typed.

use crate::settings::{AppSettings, KeepActiveSite};
use crate::codec::Id;

impl KeepActiveSite {
    pub fn new(host: &str, includes_subdomains: bool) -> KeepActiveSite {
        KeepActiveSite { id: Id::new(), host: host.to_string(), includes_subdomains }
    }

    /// The host `text` names and whether it asks for its subdomains itself (`*.` or `[*.]` before
    /// it: yes; Chrome's `.` before it: no; None when it doesn't say). A URL, a port or a path is
    /// read down to its host. None when there is no host.
    pub fn parse(text: &str) -> Option<(String, Option<bool>)> {
        let mut s = text.trim().to_lowercase();
        let mut subdomains = None;
        if let Some(rest) = s.strip_prefix("[*.]") {
            s = rest.to_string();
            subdomains = Some(true);
        } else if let Some(rest) = s.strip_prefix("*.") {
            s = rest.to_string();
            subdomains = Some(true);
        } else if let Some(rest) = s.strip_prefix('.') {
            s = rest.to_string();
            subdomains = Some(false);
        }
        if s.is_empty() || s.chars().any(|c| c.is_whitespace() || c == '*') {
            return None;
        }
        let full = if s.contains("://") { s } else { format!("https://{s}") };
        let host = ::url::Url::parse(&full).ok()?.host_str()?.to_lowercase();
        let host = host.trim_end_matches('.');
        if host.is_empty() || host.starts_with('.') {
            return None;
        }
        Some((host.to_string(), subdomains))
    }

    /// An IP address has no subdomains: `0.0.1` must not count for `127.0.0.1`.
    fn is_address(host: &str) -> bool {
        host.contains(':') || host.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    }

    /// The host the entry stands for, as `parse` reads it.
    pub fn normalized_host(&self) -> Option<String> {
        Self::parse(&self.host).map(|(h, _)| h)
    }

    /// Whether the entry covers its subdomains: what was typed says first, then the switch.
    pub fn covers_subdomains(&self) -> bool {
        Self::parse(&self.host).and_then(|(_, s)| s).unwrap_or(self.includes_subdomains)
    }

    /// Whether `page_host` (a page's URL host) is this entry's.
    pub fn matches_host(&self, page_host: &str) -> bool {
        let Some((rule, _)) = Self::parse(&self.host) else { return false };
        let page = page_host.to_lowercase();
        let page = page.trim_end_matches('.');
        if page == rule {
            return true;
        }
        self.covers_subdomains() && !Self::is_address(&rule) && page.ends_with(&format!(".{rule}"))
    }

    /// Whether a page at `url` is this entry's. Pages with no host (files, blank pages) never are.
    pub fn matches_url(&self, url: &str) -> bool {
        let Ok(u) = ::url::Url::parse(url) else { return false };
        match u.host_str() {
            Some(h) if !h.is_empty() => self.matches_host(h),
            _ => false,
        }
    }

    /// The scope as the list shows it.
    pub fn scope_label(&self) -> &'static str {
        if self.covers_subdomains() { "and its subdomains" } else { "this address only" }
    }

    /// The list as it is kept: entries that name no host go, the rest are written as their host
    /// with the scope they stand for, and a host listed twice with the same scope once.
    pub fn tidied(sites: &[KeepActiveSite]) -> Vec<KeepActiveSite> {
        let mut seen = std::collections::HashSet::new();
        sites
            .iter()
            .filter_map(|site| {
                let (host, typed) = Self::parse(&site.host)?;
                let subdomains = typed.unwrap_or(site.includes_subdomains);
                seen.insert((host.clone(), subdomains)).then_some(KeepActiveSite { id: site.id, host, includes_subdomains: subdomains })
            })
            .collect()
    }
}

impl AppSettings {
    /// Whether tab sleeping leaves a page at `url` alone.
    pub fn keeps_active(&self, url: &str) -> bool {
        self.keep_active_sites.iter().any(|s| s.matches_url(url))
    }

    /// Adds `text` (a host or an address) to the list, with its subdomains unless it says
    /// otherwise. None when `text` names no host or the list already has that host with that scope.
    pub fn add_keep_active_site(&mut self, text: &str, includes_subdomains: bool) -> Option<KeepActiveSite> {
        let (host, typed) = KeepActiveSite::parse(text)?;
        let site = KeepActiveSite::new(&host, typed.unwrap_or(includes_subdomains));
        if self
            .keep_active_sites
            .iter()
            .any(|s| s.normalized_host().as_deref() == Some(host.as_str()) && s.scope_label() == site.scope_label())
        {
            return None;
        }
        self.keep_active_sites.push(site.clone());
        Some(site)
    }

    pub fn tidy_keep_active_sites(&mut self) {
        self.keep_active_sites = KeepActiveSite::tidied(&self.keep_active_sites);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cra's KeepActiveSitesTests.subdomainBoundaries.
    #[test]
    fn subdomain_boundaries() {
        let site = KeepActiveSite::new("example.com", true);
        assert!(site.matches_url("https://example.com/inbox"));
        assert!(site.matches_url("https://app.example.com/dashboard"));
        assert!(site.matches_url("http://a.b.example.com:8080/"));
        assert!(site.matches_url("https://EXAMPLE.com./"));
        assert!(!site.matches_url("https://notexample.com/"));
        assert!(!site.matches_url("https://example.com.other.test/"));
        assert!(!site.matches_url("https://example.co/"));
        let only = KeepActiveSite::new("example.com", false);
        assert!(only.matches_url("https://example.com/"));
        assert!(!only.matches_url("https://app.example.com/"));
        assert!(!only.matches_url("https://www.example.com/"));
    }

    /// Cra's hostlessPagesAndAddresses.
    #[test]
    fn hostless_pages_and_addresses() {
        assert!(!KeepActiveSite::new("example.com", true).matches_url("file:///Users/me/example.com"));
        assert!(!KeepActiveSite::new("example.com", true).matches_url("about:blank"));
        assert!(!KeepActiveSite::new("0.0.1", true).matches_url("http://127.0.0.1/"));
        assert!(KeepActiveSite::new("127.0.0.1", true).matches_url("http://127.0.0.1:3000/"));
        assert!(KeepActiveSite::new("localhost", true).matches_url("http://localhost:5173/"));
    }

    /// Cra's typedForms.
    #[test]
    fn typed_forms() {
        let p = KeepActiveSite::parse;
        assert_eq!(p("  Mail.Example.com ").unwrap().0, "mail.example.com");
        assert_eq!(p("https://app.example.com:8443/inbox?x=1").unwrap().0, "app.example.com");
        assert_eq!(p(".example.com"), Some(("example.com".into(), Some(false))));
        assert_eq!(p("*.example.com").unwrap().1, Some(true));
        assert_eq!(p("[*.]example.com"), Some(("example.com".into(), Some(true))));
        assert_eq!(p("example.com").unwrap().1, None);
        for bad in ["", "   ", "*", "exa mple.com", "https://", "."] {
            assert_eq!(p(bad), None, "{bad:?}");
        }
        assert!(!KeepActiveSite::new(".example.com", true).matches_url("https://app.example.com/"));
        assert!(KeepActiveSite::new("*.example.com", false).matches_url("https://app.example.com/"));
    }

    /// Cra's addAndTidy.
    #[test]
    fn add_and_tidy() {
        let mut s = AppSettings::default();
        assert!(s.keep_active_sites.is_empty() && !s.keeps_active("https://example.com/"));
        let first = s.add_keep_active_site("https://example.com/inbox", true);
        let again = s.add_keep_active_site("example.com", true);
        let only = s.add_keep_active_site(".example.com", true);
        let none = s.add_keep_active_site("not a host", true);
        assert_eq!(first.map(|f| f.host), Some("example.com".into()));
        assert!(again.is_none() && none.is_none());
        assert_eq!(only.map(|o| o.includes_subdomains), Some(false));
        assert!(s.keeps_active("https://app.example.com/") && !s.keeps_active("https://other.test/"));
        s.keep_active_sites.extend([
            KeepActiveSite::new("  ", true),
            KeepActiveSite::new("*.Mail.test/x", false),
            KeepActiveSite::new("mail.test", true),
        ]);
        s.tidy_keep_active_sites();
        assert_eq!(s.keep_active_sites.iter().map(|k| k.host.as_str()).collect::<Vec<_>>(), ["example.com", "example.com", "mail.test"]);
        assert_eq!(s.keep_active_sites.iter().map(|k| k.includes_subdomains).collect::<Vec<_>>(), [true, false, true]);
        s.keep_active_sites.retain(|k| k.host != "mail.test");
        assert!(!s.keeps_active("https://mail.test/"));
    }
}
