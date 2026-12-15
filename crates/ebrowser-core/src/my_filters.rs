//! My filters (Settings ▸ Privacy ▸ Custom filters, Cra's personalBlockFilters): the person's own
//! rules, one per line, in the Adblock syntax that block lists use, turned into WebKit content
//! rules. Read here:
//! - a bare domain (`ads.example.com`) or `||ads.example.com^`: its loads blocked, its subdomains'
//!   too; `$third-party` only where another site loads it, `$first-party` only on its own pages;
//! - another pattern (`||example.com/banner*`, `/ads/track.js`, `|https://x.test/a|`): loads
//!   whose address matches, `*` any text and `^` a separator;
//! - `@@` before any of those: an exception, loaded after all; `@@||example.org^$document` lets
//!   every load on that site's pages through;
//! - `example.com##.ad` or `##.ad`: elements hidden, on those sites (`~site` leaves one out) or
//!   everywhere.
//!
//! Comments (`!`), headers (`[Adblock Plus]`), element exceptions (`#@#`), scriptlets and rules
//! with any other option are left out, as WebKit can't do what they ask.

use serde_json::{Value, json};

use crate::content_blocking::host_pattern;

/// A filter's place among the lists' rules: blocks first, then exceptions and hiding.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    Block(Value),
    Exception(Value),
    Hide(Value),
}

impl Rule {
    pub fn json(&self) -> &Value {
        match self {
            Rule::Block(v) | Rule::Exception(v) | Rule::Hide(v) => v,
        }
    }
}

/// The rules of `text`, line by line, the ones WebKit can't take left out.
pub fn rules(text: &str) -> Vec<Rule> {
    text.lines().filter_map(|l| rule(l.trim())).collect()
}

/// How many of `text`'s lines are rules that work (the line under My filters).
pub fn count(text: &str) -> usize {
    rules(text).len()
}

fn rule(line: &str) -> Option<Rule> {
    if line.is_empty() || line.starts_with('!') || line.starts_with('[') || line.contains("#@#") || line.contains("#$#") || line.contains("#?#") || line.contains("##+js") {
        return None;
    }
    if let Some(at) = line.find("##") {
        return hide(&line[..at], &line[at + 2..]);
    }
    let (exception, body) = match line.strip_prefix("@@") {
        Some(rest) => (true, rest),
        None => (false, line),
    };
    let (pattern, options) = match body.rfind('$') {
        // A `$` inside a regular expression's text isn't an option list.
        Some(at) if !body.starts_with('/') || !body.ends_with('/') => (&body[..at], Some(&body[at + 1..])),
        _ => (body, None),
    };
    let mut load_type: Option<&str> = None;
    let mut document = false;
    for option in options.into_iter().flat_map(|o| o.split(',')).map(str::trim) {
        match option {
            "third-party" | "3p" | "~first-party" | "~1p" => load_type = Some("third-party"),
            "first-party" | "1p" | "~third-party" | "~3p" => load_type = Some("first-party"),
            "document" | "doc" if exception => document = true,
            _ => return None,
        }
    }
    let host = plain_host(pattern);
    if document {
        // Every load on the site's pages.
        let host = host?;
        return Some(Rule::Exception(json!({
            "trigger": {"url-filter": ".*", "if-domain": [format!("*{host}")]},
            "action": {"type": "ignore-previous-rules"},
        })));
    }
    let filter = match host {
        Some(h) => host_pattern(&h),
        None => url_filter(pattern)?,
    };
    let mut trigger = json!({"url-filter": filter});
    if let Some(t) = load_type {
        trigger["load-type"] = json!([t]);
    }
    if exception {
        Some(Rule::Exception(json!({"trigger": trigger, "action": {"type": "ignore-previous-rules"}})))
    } else {
        Some(Rule::Block(json!({"trigger": trigger, "action": {"type": "block"}})))
    }
}

/// `ads.example.com` or `||ads.example.com^`: the host, lower case.
fn plain_host(pattern: &str) -> Option<String> {
    let host = pattern.strip_prefix("||").map(|p| p.strip_suffix('^').unwrap_or(p)).unwrap_or(pattern);
    let bare = !pattern.starts_with("||");
    let ok = host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    // A bare word with a dot is a domain only without a path; `||` names one outright.
    (ok && (!bare || !pattern.contains('/'))).then(|| host.to_ascii_lowercase())
}

/// An Adblock address pattern as WebKit's regular expression; None where it can't be one.
fn url_filter(pattern: &str) -> Option<String> {
    if pattern.is_empty() || pattern == "*" {
        return None;
    }
    if pattern.len() > 2 && pattern.starts_with('/') && pattern.ends_with('/') {
        // A list's own regular expression: WebKit's dialect has no alternation.
        let re = &pattern[1..pattern.len() - 1];
        return (!re.contains('|') && !re.contains("(?")).then(|| re.to_string());
    }
    let mut out = String::new();
    let mut rest = pattern;
    if let Some(r) = rest.strip_prefix("||") {
        out.push_str("^[^:]+://+([^:/]+\\.)?");
        rest = r;
    } else if let Some(r) = rest.strip_prefix('|') {
        out.push('^');
        rest = r;
    }
    let end = rest.ends_with('|');
    let rest = rest.strip_suffix('|').unwrap_or(rest);
    for ch in rest.chars() {
        match ch {
            '*' => out.push_str(".*"),
            '^' => out.push_str("[^a-zA-Z0-9_.%-]"),
            c if "\\.+?()[]{}$|".contains(c) => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    if end {
        out.push('$');
    }
    Some(out)
}

/// `sites##selector`: the selector hidden, on the sites named or everywhere.
fn hide(sites: &str, selector: &str) -> Option<Rule> {
    let selector = selector.trim();
    // Procedural selectors (`:has-text`, `:style`, `:remove`) aren't CSS WebKit knows.
    if selector.is_empty() || selector.contains(":has-text(") || selector.contains(":style(") || selector.contains(":remove(") || selector.contains(":-abp-") {
        return None;
    }
    let mut only = Vec::new();
    let mut unless = Vec::new();
    for site in sites.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        match site.strip_prefix('~') {
            Some(s) => unless.push(format!("*{}", s.to_ascii_lowercase())),
            None => only.push(format!("*{}", site.to_ascii_lowercase())),
        }
    }
    let mut trigger = json!({"url-filter": ".*"});
    // WebKit takes one of the two: sites named win, as a list's own does.
    if !only.is_empty() {
        trigger["if-domain"] = json!(only);
    } else if !unless.is_empty() {
        trigger["unless-domain"] = json!(unless);
    }
    Some(Rule::Hide(json!({"trigger": trigger, "action": {"type": "css-display-none", "selector": selector}})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Value {
        let r = rules(line);
        assert_eq!(r.len(), 1, "{line}");
        r[0].json().clone()
    }

    #[test]
    fn domains_and_host_rules_block_the_host_and_its_subdomains() {
        let want = json!({"trigger": {"url-filter": host_pattern("ads.example.com")}, "action": {"type": "block"}});
        assert_eq!(one("ads.example.com"), want);
        assert_eq!(one("||ADS.example.com^"), want);
        assert!(matches!(rules("||ads.example.com^")[0], Rule::Block(_)));
        let third = one("||tracker.test^$third-party");
        assert_eq!(third["trigger"]["load-type"], json!(["third-party"]));
    }

    #[test]
    fn patterns_become_webkit_expressions() {
        assert_eq!(one("||example.com/banner*")["trigger"]["url-filter"], "^[^:]+://+([^:/]+\\.)?example\\.com/banner.*");
        assert_eq!(one("/ads/track.js")["trigger"]["url-filter"], "/ads/track\\.js");
        assert_eq!(one("|https://x.test/a|")["trigger"]["url-filter"], "^https://x\\.test/a$");
        assert_eq!(one("/ad[0-9]+\\.png/")["trigger"]["url-filter"], "ad[0-9]+\\.png");
    }

    #[test]
    fn exceptions_come_after_and_document_lets_a_site_load_everything() {
        let r = rules("@@||cdn.example.com^");
        assert!(matches!(&r[0], Rule::Exception(v) if v["action"]["type"] == "ignore-previous-rules"));
        assert_eq!(
            one("@@||example.org^$document"),
            json!({"trigger": {"url-filter": ".*", "if-domain": ["*example.org"]}, "action": {"type": "ignore-previous-rules"}})
        );
    }

    #[test]
    fn element_rules_hide_on_their_sites_or_everywhere() {
        assert_eq!(one("##.ad-banner"), json!({"trigger": {"url-filter": ".*"}, "action": {"type": "css-display-none", "selector": ".ad-banner"}}));
        assert_eq!(one("example.com,news.test##div.sponsor")["trigger"]["if-domain"], json!(["*example.com", "*news.test"]));
        assert_eq!(one("~example.com##.ad")["trigger"]["unless-domain"], json!(["*example.com"]));
    }

    #[test]
    fn what_webkit_cant_do_is_left_out() {
        let text = "! a comment\n[Adblock Plus 2.0]\n\nexample.com#@#.ad\nexample.com##+js(nostif)\n||x.test^$script,domain=a.com\n##div:has-text(Ad)\n/a|b/\n*\n";
        assert_eq!(count(text), 0);
        assert_eq!(count("ads.example.com\n##.ad\n@@||ok.test^\n"), 3);
    }
}
