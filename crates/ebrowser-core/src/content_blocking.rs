//! Settings ▸ Privacy ▸ "Block ads and trackers" after Cra: the two built-in lists (AdAway and
//! Anudeep's Blacklist, domains only) as WebKit content-blocker lists (WKContentRuleList's JSON).
//! A listed domain is blocked with its subdomains when a page loads it from another site, never
//! when it belongs to the site you're on (third party, as Cra's domain rules), and a tab's own
//! page always loads. Sites whose Ad Blocking is paused load everything (Cra's pausedFilterHosts).
//! Cra's WebKitContentRules, BlocklistRules and WebKitContentBlocking.

use std::collections::BTreeSet;

use crate::settings::AppSettings as Settings;

/// WebKit refuses a list over 150,000 rules; Crest splits at 70,000, and so does Cra.
pub const MAX_RULES_PER_LIST: usize = 70_000;

/// The built-in lists' names, as Cra's BlockLists.builtInSources.
pub const BUILT_IN: [&str; 2] = ["adaway", "anudeep"];

/// The domains of a hosts file or a plain domain list: one a line, comments (`#`, `!`) and blank
/// lines left out, hosts-file addresses ("0.0.0.0 ads.example") read for their name, localhost
/// entries and names that aren't domains dropped. Lower case, each once, in the list's order.
pub fn domains(text: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() || line.starts_with('!') {
            continue;
        }
        let mut words = line.split_whitespace();
        let first = words.next().unwrap_or("");
        let name = if first.parse::<std::net::IpAddr>().is_ok() { words.next().unwrap_or("") } else { first };
        let name = name.trim_end_matches('.').to_ascii_lowercase();
        if is_domain(&name) && !matches!(name.as_str(), "localhost" | "localhost.localdomain" | "local" | "broadcasthost") && seen.insert(name.clone()) {
            out.push(name);
        }
    }
    out
}

fn is_domain(name: &str) -> bool {
    name.contains('.')
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty() && label.len() <= 63 && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') && !label.starts_with('-')
        })
}

/// The domains of every list that is on, each once, without those a listed parent already blocks
/// (a domain blocks its subdomains), sorted.
pub fn merged(lists: &[Vec<String>]) -> Vec<String> {
    let all: BTreeSet<&str> = lists.iter().flatten().map(String::as_str).collect();
    all.iter()
        .filter(|d| {
            // A parent listed: a.b.example is covered by b.example or example.
            let mut rest = **d;
            while let Some((_, parent)) = rest.split_once('.') {
                if parent.contains('.') && all.contains(parent) {
                    return false;
                }
                rest = parent;
            }
            true
        })
        .map(|d| d.to_string())
        .collect()
}

/// A whole host and its subdomains (`||host^`), on any scheme and port (Cra's hostPattern).
pub fn host_pattern(host: &str) -> String {
    format!("^[^:]+://+([^:/]+\\.)?{}[:/]", escape(host))
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for ch in text.chars() {
        if "\\.+?()[]{}$|^*".contains(ch) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// The lists' JSON for `domains`: each a third-party block, then what every list ends with: paused
/// sites' pages load everything (an `ignore-previous-rules` for loads on those pages, which WebKit
/// reads as the page's own host), and a tab's own page and a pop-up's page always load. A big
/// selection is split so each list stays under `max_rules`; none when there is nothing to block.
pub fn lists(domains: &[String], paused: &[String], max_rules: usize) -> Vec<String> {
    lists_with(domains, &[], paused, max_rules)
}

/// `lists`, with My filters: their blocks join the domains' (and are split with them), their
/// exceptions and hidden elements come after every block, before the paused sites and page loads.
pub fn lists_with(domains: &[String], own: &[crate::my_filters::Rule], paused: &[String], max_rules: usize) -> Vec<String> {
    use crate::my_filters::Rule;
    let own_blocks: Vec<serde_json::Value> = own.iter().filter(|r| matches!(r, Rule::Block(_))).map(|r| r.json().clone()).collect();
    let own_after: Vec<serde_json::Value> = own.iter().filter(|r| !matches!(r, Rule::Block(_))).map(|r| r.json().clone()).collect();
    if domains.is_empty() && own.is_empty() {
        return Vec::new();
    }
    let mut after: Vec<serde_json::Value> = own_after;
    if !paused.is_empty() {
        after.push(serde_json::json!({
            "trigger": {"url-filter": ".*", "if-domain": paused},
            "action": {"type": "ignore-previous-rules"},
        }));
    }
    after.push(serde_json::json!({
        "trigger": {"url-filter": ".*", "resource-type": ["document"], "load-context": ["top-frame"]},
        "action": {"type": "ignore-previous-rules"},
    }));
    after.push(serde_json::json!({
        "trigger": {"url-filter": ".*", "resource-type": ["popup"]},
        "action": {"type": "ignore-previous-rules"},
    }));
    let room = max_rules.saturating_sub(after.len()).max(1);
    let blocks: Vec<serde_json::Value> = domains
        .iter()
        .map(|d| {
            serde_json::json!({
                "trigger": {"url-filter": host_pattern(d), "load-type": ["third-party"]},
                "action": {"type": "block"},
            })
        })
        .chain(own_blocks)
        .collect();
    if blocks.is_empty() {
        // Only exceptions and hidden elements: one list.
        return vec![serde_json::Value::Array(after).to_string()];
    }
    blocks
        .chunks(room)
        .map(|chunk| {
            let mut rules = chunk.to_vec();
            rules.extend(after.iter().cloned());
            serde_json::Value::Array(rules).to_string()
        })
        .collect()
}

/// A list's name in WebKit's store: its rules' digest, so an unchanged selection compiles nothing.
pub fn identifier(json: &str) -> String {
    // FNV-1a, 64 bits, twice over (forwards and backwards): a name, not a secret.
    let fnv = |bytes: &mut dyn Iterator<Item = u8>| bytes.fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3));
    format!("ebrowser-{:016x}{:016x}", fnv(&mut json.bytes()), fnv(&mut json.bytes().rev()))
}

impl Settings {
    /// The host Ad Blocking is paused under: an http or https page's host, lower case (Cra's filterHost).
    pub fn filter_host(url: &str) -> Option<String> {
        let scheme = url.split_once(':').map(|(s, _)| s.to_ascii_lowercase())?;
        if scheme != "http" && scheme != "https" {
            return None;
        }
        crate::url::host(url).map(|h| h.to_lowercase()).filter(|h| !h.is_empty())
    }

    /// Whether Ad Blocking is paused on `url`'s site.
    pub fn blocking_paused(&self, url: &str) -> bool {
        Self::filter_host(url).is_some_and(|h| self.paused_filter_hosts.as_ref().is_some_and(|p| p.contains(&h)))
    }

    /// The site's Ad Blocking on or off (Cra's toggleFilters).
    pub fn toggle_filters(&mut self, host: &str) {
        let mut hosts = self.paused_filter_hosts.take().unwrap_or_default();
        if !hosts.insert(host.to_string()) {
            hosts.remove(host);
        }
        self.paused_filter_hosts = (!hosts.is_empty()).then_some(hosts);
    }

    /// The paused hosts, sorted.
    pub fn paused_hosts(&self) -> Vec<String> {
        self.paused_filter_hosts.iter().flatten().cloned().collect()
    }

    /// The built-in lists that are on, by name.
    pub fn built_in_lists(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.ad_away_enabled {
            out.push(BUILT_IN[0]);
        }
        if self.anudeep_enabled {
            out.push(BUILT_IN[1]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn my_filters_join_the_lists_blocks_first_then_exceptions_and_hiding() {
        let own = crate::my_filters::rules("own.test\n@@||ok.test^\n##.ad\n");
        let json = lists_with(&["ads.test".to_string()], &own, &[], 100);
        assert_eq!(json.len(), 1);
        let v: serde_json::Value = serde_json::from_str(&json[0]).unwrap();
        let kinds: Vec<&str> = v.as_array().unwrap().iter().map(|r| r["action"]["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["block", "block", "ignore-previous-rules", "css-display-none", "ignore-previous-rules", "ignore-previous-rules"]);
        // Own filters alone make a list; nothing at all makes none.
        assert_eq!(lists_with(&[], &crate::my_filters::rules("##.ad"), &[], 100).len(), 1);
        assert!(lists_with(&[], &[], &[], 100).is_empty());
    }

    use super::*;

    #[test]
    fn reads_hosts_files_and_domain_lists() {
        let text = "# AdAway\n127.0.0.1 localhost\n0.0.0.0 Ads.Example.com # banner\nads.example.com\n! comment\ntracker.example\n\nnot_a_domain\n::1 ip6-localhost\n";
        assert_eq!(domains(text), vec!["ads.example.com", "tracker.example"]);
    }

    #[test]
    fn merges_without_covered_subdomains() {
        let a = vec!["a.ads.example".to_string(), "tracker.example".to_string()];
        let b = vec!["ads.example".to_string(), "x.y.tracker.example".to_string(), "other.example".to_string()];
        assert_eq!(merged(&[a, b]), vec!["ads.example", "other.example", "tracker.example"]);
    }

    #[test]
    fn host_patterns_match_the_host_and_its_subdomains() {
        let re = regex::Regex::new(&host_pattern("ads.example")).unwrap();
        assert!(re.is_match("https://ads.example/x.js"));
        assert!(re.is_match("https://cdn.ads.example:8443/x"));
        assert!(!re.is_match("https://badads.example/x"));
        assert!(!re.is_match("https://ads.example.org/x"));
    }

    #[test]
    fn lists_block_third_party_and_let_pages_and_paused_sites_load() {
        let d: Vec<String> = (0..5).map(|i| format!("t{i}.example")).collect();
        let out = lists(&d, &["news.example".to_string()], 6);
        // 3 rules at the end of each list, 3 blocks a list.
        assert_eq!(out.len(), 2);
        let first: serde_json::Value = serde_json::from_str(&out[0]).unwrap();
        let rules = first.as_array().unwrap();
        assert_eq!(rules.len(), 6);
        assert_eq!(rules[0]["trigger"]["load-type"][0], "third-party");
        assert_eq!(rules[0]["action"]["type"], "block");
        assert_eq!(rules[3]["trigger"]["if-domain"][0], "news.example");
        assert_eq!(rules[4]["trigger"]["load-context"][0], "top-frame");
        assert_eq!(rules[5]["trigger"]["resource-type"][0], "popup");
        assert!(lists(&[], &[], 10).is_empty());
        // The paused sites change the lists' names, so they compile again.
        assert_ne!(identifier(&lists(&d, &[], 70_000)[0]), identifier(&lists(&d, &["a.example".to_string()], 70_000)[0]));
    }

    #[test]
    fn sites_pause_by_host() {
        let mut s = Settings::default();
        assert_eq!(Settings::filter_host("https://News.Example/a"), Some("news.example".to_string()));
        assert_eq!(Settings::filter_host("file:///x.html"), None);
        s.toggle_filters("news.example");
        assert!(s.blocking_paused("https://news.example/story"));
        assert!(!s.blocking_paused("https://www.news.example/"));
        s.toggle_filters("news.example");
        assert_eq!(s.paused_filter_hosts, None);
        assert_eq!(s.built_in_lists(), vec!["adaway", "anudeep"]);
    }

    #[test]
    fn the_built_in_lists_fit_one_webkit_list() {
        let a = domains(include_str!("../../../packaging/blocklist/adaway.txt"));
        let b = domains(include_str!("../../../packaging/blocklist/anudeep.txt"));
        assert!(a.len() > 4000 && b.len() > 20_000, "{} {}", a.len(), b.len());
        let all = merged(&[a, b]);
        assert!(all.len() < MAX_RULES_PER_LIST);
        assert_eq!(lists(&all, &[], MAX_RULES_PER_LIST).len(), 1);
    }
}
