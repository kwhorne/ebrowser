//! Air Traffic Control beyond links from other apps (Cra's `LinkRouting.swift`): Arc's
//! routes read from its `StorableLinkRouting.json`, the space a URL typed in the ⌘T bar opens
//! in, and the space a new tab a page's link opened moves to.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::Id;
use crate::settings::{AppSettings, LinkDestination, LinkMatchStyle, LinkRoute};

/// Where an imported route sends links, its spaces named by title: Arc's ids are not ours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportedDestination {
    MostRecentSpace,
    Space(String),
    LittleWindow(Option<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedRoute {
    pub style: LinkMatchStyle,
    pub text: String,
    pub destination: ImportedDestination,
}

/// Arc's Air Traffic Control: its routes in order, and where anything else goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportedRouting {
    pub default: ImportedDestination,
    pub routes: Vec<ImportedRoute>,
}

/// `{littleArc: {_0: <profile>}}` or `{space: {_0: {mostRecent: {}} | {space: {_0: id}}}}`. A
/// space is recognised by its id anywhere inside either, as Cra does; an unknown space is the
/// most recent one.
fn destination(value: Option<&Value>, titles: &HashMap<String, String>) -> Option<ImportedDestination> {
    fn title(v: &Value, titles: &HashMap<String, String>) -> Option<String> {
        match v {
            Value::String(s) => titles.get(s).cloned(),
            Value::Object(o) => o.values().find_map(|v| title(v, titles)),
            Value::Array(a) => a.iter().find_map(|v| title(v, titles)),
            _ => None,
        }
    }
    let d = value?.as_object()?;
    if let Some(little) = d.get("littleArc") {
        return Some(ImportedDestination::LittleWindow(title(little, titles)));
    }
    let space = d.get("space")?;
    Some(title(space, titles).map_or(ImportedDestination::MostRecentSpace, ImportedDestination::Space))
}

/// One rule: `sourceComponents[0].componentType.urlMatch` is `{_0: {contains: {}} | {matches:
/// {}}, _1: text}`.
fn route(rule: &Map<String, Value>, titles: &HashMap<String, String>) -> Option<ImportedRoute> {
    let destination = destination(rule.get("destination"), titles)?;
    let component = rule.get("sourceComponents")?.as_array()?.first()?.as_object()?;
    let url_match = component.get("componentType")?.get("urlMatch")?.as_object()?;
    let text = url_match.get("_1")?.as_str()?.to_string();
    let style = if url_match.get("_0").and_then(|s| s.get("matches")).is_some() { LinkMatchStyle::Equals } else { LinkMatchStyle::Contains };
    Some(ImportedRoute { style, text, destination })
}

/// Arc's `StorableLinkRouting.json`, its spaces named through `titles` (Arc's space id to title).
/// None when it can't be read; a rule that can't be read is left out.
pub fn arc_routing(json: &[u8], titles: &HashMap<String, String>) -> Option<ImportedRouting> {
    let root: Value = serde_json::from_slice(json).ok()?;
    let root = root.as_object()?;
    let default = destination(root.get("defaultDestination"), titles).unwrap_or(ImportedDestination::LittleWindow(None));
    let routes = root.get("rules").and_then(Value::as_array).map(|r| r.iter().filter_map(|r| route(r.as_object()?, titles)).collect()).unwrap_or_default();
    Some(ImportedRouting { default, routes })
}

impl ImportedRouting {
    /// The routes and default in this browser's spaces: `space` finds one by Arc's title. A route
    /// to a space that isn't here opens in the most recent space.
    pub fn resolved(&self, space: impl Fn(&str) -> Option<Id>) -> (LinkDestination, Vec<LinkRoute>) {
        let to = |d: &ImportedDestination| match d {
            ImportedDestination::MostRecentSpace => LinkDestination::MostRecentSpace,
            ImportedDestination::Space(t) => space(t).map_or(LinkDestination::MostRecentSpace, LinkDestination::Space),
            ImportedDestination::LittleWindow(t) => LinkDestination::LittleWindow { space: t.as_deref().and_then(&space) },
        };
        let routes = self
            .routes
            .iter()
            .map(|r| LinkRoute { id: Id::new(), match_style: r.style, text: r.text.clone(), destination: to(&r.destination) })
            .collect();
        (to(&self.default), routes)
    }
}

/// The host of an http(s) URL, lowercased and without `www.`; None for any other scheme.
pub fn web_host(url: &str) -> Option<String> {
    let lower = url.trim_start().to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        return None;
    }
    let host = crate::url::host(url)?.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    (!host.is_empty()).then_some(host)
}

impl AppSettings {
    /// The space a URL typed in the ⌘T bar opens in (Arc 1.173): the first matching route's,
    /// when that is a space. None keeps it where it is: no match (the default never applies to a
    /// typed URL), Most Recent Space, or a Little Window.
    pub fn space_for_typed_url(&self, url: &str) -> Option<Id> {
        match self.link_routes.iter().find(|r| r.matches(url))?.destination {
            LinkDestination::Space(id) => Some(id),
            _ => None,
        }
    }

    /// The space a new tab a page's link opened moves to (Cra #868): a web address whose first
    /// matching route names another space that is here. None keeps it in `current`.
    pub fn space_for_link_url(&self, url: &str, current: Option<Id>, available: impl Fn(Id) -> bool) -> Option<Id> {
        web_host(url)?;
        let target = self.space_for_typed_url(url)?;
        (Some(target) != current && available(target)).then_some(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles() -> HashMap<String, String> {
        HashMap::from([("ARC-WORK".to_string(), "Work".to_string()), ("ARC-HOME".to_string(), "Home".to_string())])
    }

    #[test]
    fn reads_arcs_routes() {
        let json = br#"{"version":1,
            "defaultDestination":{"space":{"_0":{"mostRecent":{}}}},
            "rules":[
              {"id":"a","sourceComponents":[{"id":"x","componentType":{"urlMatch":{"_0":{"contains":{}},"_1":"github.com"}}}],
               "destination":{"space":{"_0":{"space":{"_0":"ARC-WORK"}}}}},
              {"id":"b","sourceComponents":[{"id":"y","componentType":{"urlMatch":{"_0":{"matches":{}},"_1":"example.com/a"}}}],
               "destination":{"littleArc":{"_0":{"mostRecent":{}}}}},
              {"id":"c","sourceComponents":[{"id":"z","componentType":{"urlMatch":{"_0":{"contains":{}},"_1":"gone.com"}}}],
               "destination":{"space":{"_0":{"space":{"_0":"ARC-GONE"}}}}},
              {"id":"d","sourceComponents":[],"destination":{"space":{"_0":{"mostRecent":{}}}}}
            ]}"#;
        let r = arc_routing(json, &titles()).unwrap();
        assert_eq!(r.default, ImportedDestination::MostRecentSpace);
        assert_eq!(r.routes.len(), 3, "the rule without a condition is left out");
        assert_eq!(r.routes[0], ImportedRoute { style: LinkMatchStyle::Contains, text: "github.com".into(), destination: ImportedDestination::Space("Work".into()) });
        assert_eq!(r.routes[1].style, LinkMatchStyle::Equals);
        assert_eq!(r.routes[1].destination, ImportedDestination::LittleWindow(None));
        assert_eq!(r.routes[2].destination, ImportedDestination::MostRecentSpace, "a space Arc no longer has");
        assert!(arc_routing(b"not json", &titles()).is_none());
        let no_default = arc_routing(br#"{"rules":[]}"#, &titles()).unwrap();
        assert_eq!(no_default.default, ImportedDestination::LittleWindow(None), "Arc's own default");
    }

    #[test]
    fn resolves_by_title() {
        let work = Id::new();
        let r = ImportedRouting {
            default: ImportedDestination::LittleWindow(Some("Work".into())),
            routes: vec![
                ImportedRoute { style: LinkMatchStyle::Contains, text: "github.com".into(), destination: ImportedDestination::Space("Work".into()) },
                ImportedRoute { style: LinkMatchStyle::Contains, text: "x.com".into(), destination: ImportedDestination::Space("Nowhere".into()) },
            ],
        };
        let (default, routes) = r.resolved(|t| (t == "Work").then_some(work));
        assert_eq!(default, LinkDestination::LittleWindow { space: Some(work) });
        assert_eq!(routes[0].destination, LinkDestination::Space(work));
        assert_eq!(routes[1].destination, LinkDestination::MostRecentSpace);
        assert_ne!(routes[0].id, routes[1].id);
    }

    #[test]
    fn typed_and_link_urls() {
        let (work, home) = (Id::new(), Id::new());
        let s = AppSettings { link_routes: vec![
            LinkRoute { id: Id::new(), match_style: LinkMatchStyle::Contains, text: "meet.google.com".into(), destination: LinkDestination::MostRecentSpace },
            LinkRoute { id: Id::new(), match_style: LinkMatchStyle::Contains, text: "github.com".into(), destination: LinkDestination::Space(work) },
            LinkRoute { id: Id::new(), match_style: LinkMatchStyle::Contains, text: "notes".into(), destination: LinkDestination::LITTLE_WINDOW_IN_USE },
        ], ..AppSettings::default() };
        assert_eq!(s.space_for_typed_url("https://github.com/a"), Some(work));
        assert_eq!(s.space_for_typed_url("https://meet.google.com/x"), None, "Most Recent Space stays put");
        assert_eq!(s.space_for_typed_url("https://example.com/notes"), None, "a Little Window isn't used for typed URLs");
        assert_eq!(s.space_for_typed_url("https://example.com"), None);
        assert_eq!(s.space_for_link_url("https://www.github.com/a", Some(home), |_| true), Some(work));
        assert_eq!(s.space_for_link_url("https://github.com/a", Some(work), |_| true), None, "already there");
        assert_eq!(s.space_for_link_url("https://github.com/a", Some(home), |_| false), None, "a space that's gone");
        assert_eq!(s.space_for_link_url("file:///github.com", Some(home), |_| true), None);
        assert_eq!(web_host("https://WWW.Example.com/x"), Some("example.com".into()));
        assert_eq!(web_host("about:blank"), None);
    }
}
