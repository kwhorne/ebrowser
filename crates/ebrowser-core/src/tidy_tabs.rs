//! Arc's Tidy Tabs (Arc Max, `createUnpinnedTabGroups()`), done with the Mac's own Apple
//! Intelligence model as Cra does (Cra's TidyTabs): the divider's Tidy button sorts a space's loose
//! Today tabs under named groups. The model only proposes a group name per tab; everything here
//! decides what the sidebar does with that answer.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

use crate::codec::Id;
use crate::sidebar::{SidebarDocument, SidebarItem};

/// Tidy shows once Today holds six tabs, grouped ones included (Arc 1.171).
pub const MINIMUM_TABS: usize = 6;
/// A model answer can't hold a sidebar's worth of tabs: the on-device model reads ~4K tokens.
pub const MAXIMUM_TABS: usize = 60;
const MAXIMUM_TITLE_LENGTH: usize = 80;
const MAXIMUM_NAME_LENGTH: usize = 32;
/// The prompt's budget on macOS 26.0–26.3, and from 26.4, where the SDK counts tokens itself.
pub const FALLBACK_PROMPT_BYTES: usize = 2304;
pub const MAXIMUM_PROMPT_BYTES: usize = 8192;
pub const MINIMUM_RESPONSE_TOKENS: usize = 768;
pub const FALLBACK_SCHEMA_TOKENS: usize = 512;
pub const FRAMING_TOKENS: usize = 256;

/// Arc's request and its example tabs (Arc 1.173), asking for a group name per tab, in order.
pub const INSTRUCTIONS: &str = "You sort a person's open browser tabs into groups, like tidying loose papers into labelled folders. \
Go through the tabs in order and give each one a group name. Tabs about the same topic, task, trip or project \
get exactly the same group name, even when they come from different websites. A tab that shares nothing with the \
others gets a short name of its own, like \"Calendar\". Name groups by topic, not by website.

For example, if these were my tabs:
0: nitehawk cinema - Google Search
1: Amazon: Amazing Deals on Home Goods, Gifts and More
2: toaster reviews wirecutter
3: What you should look for in buying a toaster
4: June 25 | Weekly View
5: Barbie Movie | Pavilion Theater
You would answer:
{\"assignments\":[{\"tab\":0,\"group\":\"Movies\"},{\"tab\":1,\"group\":\"Toaster Shopping\"},\
{\"tab\":2,\"group\":\"Toaster Shopping\"},{\"tab\":3,\"group\":\"Toaster Shopping\"},\
{\"tab\":4,\"group\":\"Calendar\"},{\"tab\":5,\"group\":\"Movies\"}]}";

/// One loose Today tab as the model sees it: its place in the prompt is its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub id: Id,
    pub title: String,
    pub host: String,
}

/// One group of the model's answer: tab ids from the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub name: String,
    pub tabs: Vec<usize>,
}

impl Proposal {
    pub fn new(name: &str, tabs: &[usize]) -> Proposal {
        Proposal { name: name.to_string(), tabs: tabs.to_vec() }
    }
}

/// A group Today has when the run starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExistingGroup {
    pub id: Id,
    pub name: String,
}

/// What the sidebar does: new groups, in order, and tabs added to groups Today already has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub new_groups: Vec<Proposal>,
    pub joins: HashMap<Id, Vec<usize>>,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.new_groups.is_empty() && self.joins.is_empty()
    }
}

/// Whether the divider offers Tidy: Today holds enough tabs, one of them loose, and a loose tab came
/// in since the last run (`tidied`: Today's tabs then).
pub fn offers<I: Eq + Hash>(today_tabs: usize, loose: &[I], tidied: Option<&HashSet<I>>) -> bool {
    if today_tabs < MINIMUM_TABS || loose.is_empty() {
        return false;
    }
    match tidied {
        None => true,
        Some(t) => loose.iter().any(|id| !t.contains(id)),
    }
}

/// Unseen tabs first, so a capped request reaches the whole sidebar in time; each part keeps its order.
pub fn request_order<I: Eq + Hash + Clone>(loose: &[I], tidied: Option<&HashSet<I>>) -> Vec<I> {
    match tidied {
        Some(t) if !t.is_empty() => {
            loose.iter().filter(|i| !t.contains(i)).chain(loose.iter().filter(|i| t.contains(i))).cloned().collect()
        }
        _ => loose.to_vec(),
    }
}

/// One fitted attempt: the prompt's tabs and the groups Today had.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub tabs: Vec<Tab>,
    /// They stay out of the prompt (listed, the model filed almost every tab into them); a name the
    /// model gives that matches one joins it.
    pub existing_groups: Vec<ExistingGroup>,
}

impl Request {
    pub fn tab_ids(&self) -> Vec<Id> {
        self.tabs.iter().map(|t| t.id).collect()
    }

    pub fn prompt(&self) -> String {
        let mut lines = vec!["Here are my tabs, in the format 'id: title':".to_string()];
        lines.extend(self.tabs.iter().enumerate().map(|(i, t)| format!("{i}: {}", t.title)));
        lines.join("\n")
    }

    pub fn prompt_bytes(&self) -> usize {
        INSTRUCTIONS.len() + self.prompt().len()
    }

    /// Room for one assignment per tab.
    pub fn response_tokens(&self) -> usize {
        MINIMUM_RESPONSE_TOKENS.max(self.tabs.len() * 32)
    }

    /// Each prompt byte taken as one token, plus fixed reserves.
    pub fn estimated_tokens(&self) -> usize {
        self.prompt_bytes() + self.response_tokens() + FALLBACK_SCHEMA_TOKENS + FRAMING_TOKENS
    }

    pub fn fitting_estimated_context(&self, context_size: usize) -> Option<Request> {
        let mut request = self.clone();
        while request.estimated_tokens() > context_size {
            request = request.reduced()?;
        }
        Some(request)
    }

    pub fn plan(&self, proposals: &[Proposal]) -> Plan {
        plan(proposals, self.tabs.len(), &self.existing_groups)
    }

    /// The first half: what comes first keeps its place.
    pub fn reduced(&self) -> Option<Request> {
        if self.tabs.len() <= 1 {
            return None;
        }
        Some(Request { tabs: self.tabs[..self.tabs.len() / 2].to_vec(), existing_groups: self.existing_groups.clone() })
    }
}

/// The tabs that fit the prompt's budget, in the order given.
pub fn request(tabs: &[Tab], existing_groups: &[ExistingGroup], maximum_bytes: usize) -> Option<Request> {
    let mut fitted = Request { tabs: Vec::new(), existing_groups: existing_groups.to_vec() };
    for tab in tabs.iter().take(MAXIMUM_TABS) {
        let host = bounded(&tab.host, 160);
        let title = bounded(&tab.title, 160);
        let safe = Tab { id: tab.id, title: clip(if title.is_empty() { &host } else { &title }, MAXIMUM_TITLE_LENGTH), host };
        fitted.tabs.push(safe);
        if fitted.prompt_bytes() > maximum_bytes {
            fitted.tabs.pop();
            break;
        }
    }
    (!fitted.tabs.is_empty()).then_some(fitted)
}

/// The model's answer, one group name per tab id, as one-tab proposals.
pub fn proposals(assignments: &[(usize, String)]) -> Vec<Proposal> {
    assignments.iter().map(|(tab, group)| Proposal { name: group.clone(), tabs: vec![*tab] }).collect()
}

/// Text cut to `limit` bytes, control characters made spaces, trimmed.
fn bounded(text: &str, limit: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = if c.is_control() { ' ' } else { c };
        if out.len() + c.len_utf8() > limit {
            break;
        }
        out.push(c);
    }
    out.trim().to_string()
}

/// One line, at most `n` characters, an ellipsis where it was cut.
fn clip(s: &str, n: usize) -> String {
    let one = s.lines().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= n {
        return one;
    }
    let mut out: String = one.chars().take(n - 1).collect();
    out.push('…');
    out
}

/// Unicode punctuation, as Foundation's punctuationCharacters (the general categories P*).
fn is_punctuation(c: char) -> bool {
    matches!(c, '!' | '"' | '#' | '%' | '&' | '\'' | '(' | ')' | '*' | ',' | '-' | '.' | '/' | ':' | ';' | '?' | '@' | '[' | '\\' | ']' | '_' | '{' | '}')
        || matches!(c, '¡' | '§' | '«' | '¶' | '·' | '»' | '¿' | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205E}' | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}')
}

/// How names compare: any case, any accents, any width.
fn key(name: &str) -> String {
    let decomposed = icu_normalizer::DecomposingNormalizerBorrowed::new_nfkd().normalize(name);
    let folded: String = decomposed
        .chars()
        .filter(|c| !matches!(c, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}'))
        .collect();
    folded.to_lowercase().trim().to_string()
}

/// The model's answer made safe: ids in range and used once (first group wins), names trimmed and
/// capped, a name that matches an existing group (any case) adds to it, two new groups with one name
/// merge, and empty groups are dropped. New groups keep the order of their first tab.
pub fn plan(proposals: &[Proposal], tab_count: usize, existing_groups: &[ExistingGroup]) -> Plan {
    let mut used = HashSet::new();
    let mut joins: HashMap<Id, Vec<usize>> = HashMap::new();
    let mut new_groups: Vec<Proposal> = Vec::new();
    let existing: Vec<String> = existing_groups.iter().map(|g| key(&g.name)).collect();
    let limit = tab_count.min(MAXIMUM_TABS);
    for p in proposals {
        let name = clip(p.name.trim_matches(|c: char| c.is_whitespace() || is_punctuation(c)), MAXIMUM_NAME_LENGTH);
        if name.is_empty() {
            continue;
        }
        let ids: Vec<usize> = p.tabs.iter().copied().filter(|id| *id < limit && used.insert(*id)).collect();
        if ids.is_empty() {
            continue;
        }
        let k = key(&name);
        if let Some(e) = existing.iter().position(|x| *x == k) {
            joins.entry(existing_groups[e].id).or_default().extend(ids);
        } else if let Some(n) = new_groups.iter().position(|g| key(&g.name) == k) {
            new_groups[n].tabs.extend(ids);
        } else {
            new_groups.push(Proposal { name, tabs: ids });
        }
    }
    for g in &mut new_groups {
        g.tabs.sort();
    }
    new_groups.sort_by_key(|g| g.tabs.first().copied().unwrap_or(0));
    if names_each_tab(&new_groups) {
        new_groups.retain(|g| g.tabs.len() >= 2);
    }
    for tabs in joins.values_mut() {
        tabs.sort();
    }
    Plan { new_groups, joins }
}

/// How many group names an answer used (any case).
pub fn distinct_names(proposals: &[Proposal]) -> usize {
    proposals.iter().map(|p| key(&p.name)).collect::<HashSet<_>>().len()
}

/// Whether the model named the tabs rather than grouping them: three or more one-tab groups, and more
/// of them than real ones (Cra #594). Then the one-tab groups are left out and their tabs stay loose.
pub fn names_each_tab(groups: &[Proposal]) -> bool {
    let singles = groups.iter().filter(|g| g.tabs.len() < 2).count();
    singles >= 3 && singles * 2 > groups.len()
}

/// Today's top level after a tidy: loose tabs left over first, in their order (Arc keeps new tabs
/// above the groups), then the groups Today had, then the new ones.
pub fn order<I: Clone + Eq + Hash>(today: &[I], is_group: impl Fn(&I) -> bool, grouped: &HashSet<I>, new_groups: &[I]) -> Vec<I> {
    let loose = today.iter().filter(|i| !is_group(i) && !grouped.contains(i));
    let groups = today.iter().filter(|i| is_group(i));
    loose.chain(groups).chain(new_groups.iter()).cloned().collect()
}

/// What ⌘Z takes back right after a tidy (Cra's lastTidy): Today's top level before it, and the
/// tabs it moved. Until a tab closes or comes back, which ⌘Z takes back first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TidyUndo {
    pub space: Id,
    pub today_before: Vec<Id>,
    pub moved: Vec<Id>,
}

impl SidebarDocument {
    /// ⌘Z after a tidy (Cra's undoTidy): the tabs it moved go back to Today, Today's rows in their
    /// order before it, and its new groups, empty now, go with them.
    pub fn undo_tidy(&mut self, undo: &TidyUndo) -> bool {
        let Some(today) = self.space(undo.space).map(|s| s.today_container_id) else { return false };
        for id in &undo.moved {
            if self.item(*id).is_some_and(|i| i.parent_id != Some(today)) {
                self.move_item(*id, today, None, false);
            }
        }
        if let Some(t) = self.item_mut(today) {
            let old: Vec<Id> = undo.today_before.iter().copied().filter(|c| t.children.contains(c)).collect();
            t.children.retain(|c| !old.contains(c));
            t.children.extend(old);
        }
        self.prune_empty_tab_groups();
        true
    }

    /// The tabs right in a space's Today, not in a group or folder.
    pub fn loose_today_tabs(&self, space: Id) -> Vec<Id> {
        let Some(today) = self.space(space).map(|s| s.today_container_id) else { return Vec::new() };
        self.children(today).iter().filter(|i| i.is_tab()).map(|i| i.id).collect()
    }

    /// The Tidy Tabs groups in a space's Today, in order.
    pub fn tab_groups(&self, space: Id) -> Vec<&SidebarItem> {
        let Some(today) = self.space(space).map(|s| s.today_container_id) else { return Vec::new() };
        self.children(today).into_iter().filter(|i| i.is_tab_group()).collect()
    }

    /// How many tabs are under a space's Today, groups and folders opened up.
    pub fn today_tab_count(&self, space: Id) -> usize {
        self.space(space).map_or(0, |s| self.tabs_under(s.today_container_id).len())
    }

    /// A group whose last tab closed or moved out goes too: Arc never shows an empty header (Cra's
    /// pruneEmptyGroups). Returns whether one went.
    pub fn prune_empty_tab_groups(&mut self) -> bool {
        let todays: Vec<Id> = self.spaces.iter().map(|s| s.today_container_id).collect();
        let mut pruned = false;
        for today in todays {
            let empty: Vec<Id> = self.children(today).iter().filter(|i| i.is_tab_group() && i.children.is_empty()).map(|i| i.id).collect();
            if empty.is_empty() {
                continue;
            }
            if let Some(t) = self.item_mut(today) {
                t.children.retain(|c| !empty.contains(c));
            }
            self.items.retain(|i| !empty.contains(&i.id));
            pruned = true;
        }
        pruned
    }

    /// Carries out a tidy (Cra's applyTidy): tabs joining groups Today has go last into them, new
    /// groups follow Today's loose tabs and its groups, each holding its tabs in Today's order.
    /// `tab_ids` are the request's tabs by prompt id. Returns the tabs that moved.
    pub fn apply_tidy(&mut self, plan: &Plan, tab_ids: &[Id], space: Id) -> Vec<Id> {
        let Some(today) = self.space(space).map(|s| s.today_container_id) else { return Vec::new() };
        let loose: HashMap<Id, usize> = self.loose_today_tabs(space).into_iter().enumerate().map(|(i, id)| (id, i)).collect();
        let ids = |indices: &[usize]| -> Vec<Id> {
            let mut v: Vec<Id> = indices.iter().filter_map(|i| tab_ids.get(*i).copied()).filter(|id| loose.contains_key(id)).collect();
            v.sort_by_key(|id| loose[id]);
            v
        };
        let mut moved = Vec::new();
        let groups: Vec<Id> = self.tab_groups(space).iter().map(|g| g.id).collect();
        for group in groups {
            let Some(indices) = plan.joins.get(&group) else { continue };
            for tab in ids(indices) {
                if self.move_item(tab, group, None, false) {
                    moved.push(tab);
                }
            }
        }
        let mut proposals: Vec<(String, Vec<Id>)> =
            plan.new_groups.iter().map(|p| (p.name.clone(), ids(&p.tabs))).filter(|(_, t)| !t.is_empty()).collect();
        proposals.sort_by_key(|(_, t)| loose[&t[0]]);
        let mut new_groups = Vec::new();
        for (name, tabs) in proposals {
            let group = SidebarItem::new_tab_group(&name, Some(today));
            let gid = group.id;
            self.push_item(group);
            if let Some(t) = self.item_mut(today) {
                t.children.push(gid);
            }
            for tab in tabs {
                if self.move_item(tab, gid, None, false) {
                    moved.push(tab);
                }
            }
            new_groups.push(gid);
        }
        let rest: Vec<Id> = self.item(today).map(|t| t.children.iter().copied().filter(|c| !new_groups.contains(c)).collect()).unwrap_or_default();
        let ordered = order(&rest, |c| self.item(*c).is_some_and(|i| i.is_tab_group()), &HashSet::new(), &new_groups);
        if let Some(t) = self.item_mut(today) {
            t.children = ordered;
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(title: &str, host: &str) -> Tab {
        Tab { id: Id::new(), title: title.into(), host: host.into() }
    }

    #[test]
    fn offered_from_six_today_tabs_until_tidied() {
        let six = ["a", "b", "c", "d", "e", "f"];
        let all: HashSet<&str> = six.into_iter().collect();
        assert!(offers(6, &six, None));
        assert!(!offers(5, &six[..5], None));
        assert!(offers(8, &["a", "b"], None));
        assert!(!offers::<&str>(8, &[], None));
        let reversed: Vec<&str> = six.iter().rev().copied().collect();
        assert!(!offers(6, &reversed, Some(&all)));
        assert!(!offers(6, &["a"], Some(&all)));
        assert!(offers(7, &["a", "g"], Some(&all)));
    }

    #[test]
    fn request_order_prioritizes_unseen_ids_without_reordering_either_part() {
        let loose = ["old1", "new1", "old2", "new2"];
        assert_eq!(request_order(&loose, None), loose);
        assert_eq!(request_order(&loose, Some(&HashSet::new())), loose);
        assert_eq!(request_order(&loose, Some(&loose.into_iter().collect())), loose);
        let seen: HashSet<&str> = ["old1", "old2", "gone"].into_iter().collect();
        assert_eq!(request_order(&loose, Some(&seen)), ["new1", "new2", "old1", "old2"]);
    }

    #[test]
    fn prompt_lists_captured_ids_titles_and_existing_names() {
        let tabs = [tab("Mars - Wikipedia", "en.wikipedia.org"), tab("", "example.com"), tab("Line one\nline two", "")];
        let bread = ExistingGroup { id: Id::new(), name: "Bread".into() };
        let request = request(&tabs, std::slice::from_ref(&bread), FALLBACK_PROMPT_BYTES).unwrap();
        assert_eq!(request.tab_ids(), tabs.iter().map(|t| t.id).collect::<Vec<_>>());
        assert_eq!(request.prompt(), "Here are my tabs, in the format 'id: title':\n0: Mars - Wikipedia\n1: example.com\n2: Line one line two");
        assert!(!request.prompt().contains("en.wikipedia.org"));
        assert_eq!(request.plan(&[Proposal::new("bread", &[1])]).joins, HashMap::from([(bread.id, vec![1])]));
    }

    #[test]
    fn combined_prompt_context_is_bounded() {
        let tabs: Vec<Tab> = (0..60).map(|_| tab(&"予定".repeat(80), &"host".repeat(500))).collect();
        let groups: Vec<ExistingGroup> = (0..100).map(|_| ExistingGroup { id: Id::new(), name: "group".repeat(500) }).collect();
        let request = request(&tabs, &groups, FALLBACK_PROMPT_BYTES).unwrap();
        assert!(request.prompt_bytes() <= 2304);
        assert_eq!(request.tab_ids(), tabs[..request.tabs.len()].iter().map(|t| t.id).collect::<Vec<_>>());
        assert!(request.tabs.iter().all(|t| t.title.len() <= 160 && t.host.len() <= 160));
        assert!(!request.prompt().contains("group"));
    }

    #[test]
    fn fitting_bounds_cjk_emoji_controls_and_combining_runs() {
        for title in ["予定".repeat(1000), "🧹".repeat(1000), format!("e{}", "\u{301}".repeat(10000)), "Quote\"\n99: fake\t\0row".to_string()] {
            let tabs: Vec<Tab> = (0..100).map(|_| tab(&title, "host")).collect();
            let request = request(&tabs, &[], MAXIMUM_PROMPT_BYTES).unwrap();
            assert!(request.tabs.len() <= MAXIMUM_TABS);
            assert!(request.prompt_bytes() <= MAXIMUM_PROMPT_BYTES);
            assert!(request.tabs.iter().all(|t| t.title.chars().count() <= 80 && t.title.len() <= 160));
            assert_eq!(request.prompt().split('\n').count(), request.tabs.len() + 1);
            assert!(!request.prompt().contains("\n99: fake"));
        }
    }

    #[test]
    fn fitting_preserves_meaningful_unicode_joiners() {
        for title in ["Family 👨\u{200D}👩\u{200D}👧\u{200D}👦", "می\u{200C}روم"] {
            let request = request(&[tab(title, "")], &[], FALLBACK_PROMPT_BYTES).unwrap();
            assert_eq!(request.tabs[0].title, title);
            assert!(request.prompt().contains(&format!("0: {title}")));
        }
    }

    #[test]
    fn answer_names_join_the_first_matching_group_only() {
        let long = ExistingGroup { id: Id::new(), name: "n".repeat(40) };
        let safe = ExistingGroup { id: Id::new(), name: "n".repeat(31) };
        let first = ExistingGroup { id: Id::new(), name: "Bréad".into() };
        let duplicate = ExistingGroup { id: Id::new(), name: "BREAD".into() };
        let request = request(&[tab("A", "")], &[long.clone(), safe.clone(), first.clone(), duplicate], FALLBACK_PROMPT_BYTES).unwrap();
        assert_eq!(request.plan(&[Proposal::new(&safe.name, &[0])]).joins, HashMap::from([(safe.id, vec![0])]));
        assert_eq!(request.plan(&[Proposal::new("bread", &[0])]).joins, HashMap::from([(first.id, vec![0])]));
        assert!(request.plan(&[Proposal::new(&long.name, &[0])]).joins.is_empty());
    }

    #[test]
    fn reduced_requests_keep_priority_and_mapping_until_no_smaller_input_fits() {
        let tabs: Vec<Tab> = (0..12).map(|i| tab(&format!("Tab {i}"), "h")).collect();
        let groups: Vec<ExistingGroup> = (0..4).map(|i| ExistingGroup { id: Id::new(), name: format!("Group {i}") }).collect();
        let mut req = request(&tabs, &groups, FALLBACK_PROMPT_BYTES).unwrap();
        while let Some(reduced) = req.reduced() {
            assert_eq!(reduced.tab_ids(), req.tab_ids()[..(req.tabs.len() / 2).max(1)].to_vec());
            assert_eq!(reduced.existing_groups, groups);
            assert!(reduced.prompt_bytes() < req.prompt_bytes());
            assert!(reduced.prompt().split('\n').nth(1).unwrap().starts_with("0: "));
            req = reduced;
        }
        assert_eq!(req.tabs.len(), 1);
        assert!(request(&[], &groups, FALLBACK_PROMPT_BYTES).is_none());
        assert!(request(&tabs, &groups, 1).is_none());
    }

    #[test]
    fn arc_example_is_answered_one_tab_at_a_time() {
        assert!(INSTRUCTIONS.contains("0: nitehawk cinema - Google Search\n"));
        assert!(INSTRUCTIONS.contains("1: Amazon: Amazing Deals on Home Goods, Gifts and More\n"));
        assert!(INSTRUCTIONS.contains(
            r#"{"assignments":[{"tab":0,"group":"Movies"},{"tab":1,"group":"Toaster Shopping"},{"tab":2,"group":"Toaster Shopping"},{"tab":3,"group":"Toaster Shopping"},{"tab":4,"group":"Calendar"},{"tab":5,"group":"Movies"}]}"#
        ));
    }

    fn assigned(a: &[(usize, &str)]) -> Vec<Proposal> {
        proposals(&a.iter().map(|(t, g)| (*t, g.to_string())).collect::<Vec<_>>())
    }

    #[test]
    fn assignments_become_groups_by_name() {
        let p = plan(
            &assigned(&[(0, "Movies"), (1, "Toaster Shopping"), (2, "toaster shopping"), (3, "Toaster Shopping"), (4, "Calendar"), (5, "Movies")]),
            6,
            &[],
        );
        assert_eq!(p.new_groups, vec![Proposal::new("Movies", &[0, 5]), Proposal::new("Toaster Shopping", &[1, 2, 3]), Proposal::new("Calendar", &[4])]);
    }

    #[test]
    fn existing_groups_join_by_name_without_being_listed() {
        let tabs: Vec<Tab> = (0..8).map(|i| tab(&format!("Lisbon tab {i}"), "")).collect();
        let lisbon = ExistingGroup { id: Id::new(), name: "Lisbon Trip".into() };
        let request = request(&tabs, std::slice::from_ref(&lisbon), FALLBACK_PROMPT_BYTES).unwrap();
        assert!(!request.prompt().contains("Lisbon Trip"));
        assert_eq!(request.plan(&[Proposal::new("lisbon trip", &[0, 1])]).joins, HashMap::from([(lisbon.id, vec![0, 1])]));
        assert_eq!(request.reduced().unwrap().plan(&[Proposal::new("Lisbon Trip", &[0])]).joins, HashMap::from([(lisbon.id, vec![0])]));
    }

    #[test]
    fn fallback_reserve_accounts_for_many_potential_singletons() {
        let tabs: Vec<Tab> = (0..60).map(|i| tab(&format!("Tab {i}"), "")).collect();
        let request = request(&tabs, &[], MAXIMUM_PROMPT_BYTES).unwrap();
        assert!(request.tabs.len() == 60 && request.response_tokens() == 1920);
        let fallback = request.fitting_estimated_context(4096).unwrap();
        assert!(fallback.estimated_tokens() <= 4096);
        assert_eq!(fallback.tab_ids(), request.tab_ids()[..fallback.tabs.len()].to_vec());
        assert!(fallback.response_tokens() >= MINIMUM_RESPONSE_TOKENS);
        assert!(request.fitting_estimated_context(1).is_none());
    }

    #[test]
    fn a_model_that_names_every_tab_leaves_them_loose() {
        let ai = ExistingGroup { id: Id::new(), name: "Reading".into() };
        let a = assigned(&[(0, "AI"), (1, "AI"), (2, "AI"), (3, "Coding"), (4, "Course"), (5, "Model"), (6, "Telepathy"), (7, "Music"), (8, "reading")]);
        let p = plan(&a, 9, std::slice::from_ref(&ai));
        assert_eq!(p.new_groups, vec![Proposal::new("AI", &[0, 1, 2])]);
        assert_eq!(p.joins, HashMap::from([(ai.id, vec![8])]));
        let names: Vec<(usize, String)> = (0..24).map(|i| (i, if i < 3 { "AI".to_string() } else { format!("Topic {i}") })).collect();
        assert_eq!(distinct_names(&proposals(&names)), 22);
        assert_eq!(plan(&proposals(&names), 24, &[]).new_groups, vec![Proposal::new("AI", &[0, 1, 2])]);
    }

    #[test]
    fn a_few_singles_stay_groups() {
        let p = |n: &str, t: &[usize]| Proposal::new(n, t);
        assert!(!names_each_tab(&[p("Calendar", &[4])]));
        assert!(!names_each_tab(&[p("A", &[0]), p("B", &[1]), p("C", &[2, 3])]));
        assert!(!names_each_tab(&[p("A", &[0]), p("B", &[1]), p("C", &[2]), p("D", &[3, 4]), p("E", &[5, 6]), p("F", &[7, 8])]));
        assert!(names_each_tab(&[p("A", &[0]), p("B", &[1]), p("C", &[2]), p("D", &[3, 4])]));
    }

    #[test]
    fn plan_drops_bad_ids_duplicates_and_empty_names() {
        let p = plan(
            &[Proposal { name: "Planets".into(), tabs: vec![6, 0, 3, 99] }, Proposal::new("Bread", &[1, 4, 7, 0]), Proposal::new("Email", &[8]), Proposal::new("  ", &[2, 5])],
            9,
            &[],
        );
        assert_eq!(p.new_groups, vec![Proposal::new("Planets", &[0, 3, 6]), Proposal::new("Bread", &[1, 4, 7]), Proposal::new("Email", &[8])]);
        assert!(p.joins.is_empty());
    }

    #[test]
    fn plan_merges_same_names_and_joins_existing_groups() {
        let planets = ExistingGroup { id: Id::new(), name: "Planets".into() };
        let bread = ExistingGroup { id: Id::new(), name: "Bread".into() };
        let p = plan(
            &[Proposal::new("Python", &[4]), Proposal::new("bread.", &[0]), Proposal::new("python", &[2]), Proposal::new("Travel", &[3, 1])],
            5,
            &[planets, bread.clone()],
        );
        assert_eq!(p.joins, HashMap::from([(bread.id, vec![0])]));
        assert_eq!(p.new_groups, vec![Proposal::new("Travel", &[1, 3]), Proposal::new("Python", &[2, 4])]);
    }

    #[test]
    fn duplicate_existing_names_keep_the_first_original_identity() {
        let first = ExistingGroup { id: Id::new(), name: "Bréad".into() };
        let duplicate = ExistingGroup { id: Id::new(), name: "BREAD".into() };
        let p = plan(&[Proposal::new("bread", &[0])], 1, &[first.clone(), duplicate]);
        assert_eq!(p.joins, HashMap::from([(first.id, vec![0])]));
        assert!(p.new_groups.is_empty());
    }

    #[test]
    fn plan_caps_names() {
        let p = plan(&[Proposal::new(&"n".repeat(50), &[0, 1])], 2, &[]);
        assert_eq!(p.new_groups[0].name.chars().count(), 32);
        assert!(plan(&[], 3, &[]).is_empty());
    }

    #[test]
    fn order_keeps_loose_tabs_above_the_groups() {
        let today = ["t1", "G", "t2", "t3", "t4"];
        let grouped: HashSet<&str> = ["t2", "t4"].into_iter().collect();
        let o = order(&today, |i| i.starts_with('G') || i.starts_with('N'), &grouped, &["N1", "N2"]);
        assert_eq!(o, ["t1", "t3", "G", "N1", "N2"]);
    }

    /// Cra's applyTidy: joins go last into Today's groups, new groups follow, loose tabs stay on top.
    #[test]
    fn a_tidy_files_todays_loose_tabs_under_groups() {
        let mut doc = SidebarDocument::fresh();
        let space = doc.spaces[0].id;
        let today = doc.spaces[0].today_container_id;
        let tabs: Vec<Id> = (0..6).map(|i| doc.add_tab(today, &format!("https://{i}.example/"), false).unwrap()).collect();
        let existing = SidebarItem::new_tab_group("Bread", Some(today));
        let bread = existing.id;
        doc.push_item(existing);
        doc.item_mut(today).unwrap().children.push(bread);
        let loose = doc.loose_today_tabs(space);
        assert_eq!(loose.len(), 6);
        let plan = Plan {
            new_groups: vec![Proposal::new("Movies", &[loose.iter().position(|t| *t == tabs[1]).unwrap(), loose.iter().position(|t| *t == tabs[4]).unwrap()])],
            joins: HashMap::from([(bread, vec![loose.iter().position(|t| *t == tabs[2]).unwrap()])]),
        };
        let moved = doc.apply_tidy(&plan, &loose, space);
        assert_eq!(moved.len(), 3);
        let top: Vec<Id> = doc.item(today).unwrap().children.clone();
        let movies = doc.tab_groups(space).iter().find(|g| g.title.as_deref() == Some("Movies")).unwrap().id;
        let still_loose: Vec<Id> = loose.iter().copied().filter(|t| ![tabs[1], tabs[2], tabs[4]].contains(t)).collect();
        assert_eq!(top, [still_loose, vec![bread, movies]].concat(), "loose tabs, then Today's group, then the new one");
        assert_eq!(doc.item(tabs[2]).unwrap().parent_id, Some(bread));
        let in_movies: Vec<Id> = doc.item(movies).unwrap().children.clone();
        let mut want = vec![tabs[1], tabs[4]];
        want.sort_by_key(|t| loose.iter().position(|l| l == t));
        assert_eq!(in_movies, want, "in Today's order");
        // Its last tab moved out, a group goes; a plain empty folder stays.
        let folder = SidebarItem::new_folder("Kept", Some(today));
        let kept = folder.id;
        doc.push_item(folder);
        doc.item_mut(today).unwrap().children.push(kept);
        assert!(doc.move_item(tabs[2], today, None, false));
        assert!(doc.prune_empty_tab_groups());
        assert!(doc.item(bread).is_none() && !doc.item(today).unwrap().children.contains(&bread));
        assert!(doc.item(kept).is_some());
        assert!(!doc.prune_empty_tab_groups());
    }

    /// Cra's undoTidy: Today as it was, the joined tab back out of its group, the new group gone.
    #[test]
    fn undoing_a_tidy_puts_today_back() {
        let mut doc = SidebarDocument::fresh();
        let space = doc.spaces[0].id;
        let today = doc.spaces[0].today_container_id;
        let tabs: Vec<Id> = (0..6).map(|i| doc.add_tab(today, &format!("https://{i}.example/"), false).unwrap()).collect();
        let existing = SidebarItem::new_tab_group("Bread", Some(today));
        let bread = existing.id;
        doc.push_item(existing);
        doc.item_mut(today).unwrap().children.push(bread);
        let keep = doc.add_tab(bread, "https://bread.example/", false).unwrap();
        let before = doc.item(today).unwrap().children.clone();
        let loose = doc.loose_today_tabs(space);
        let at = |t: Id| loose.iter().position(|l| *l == t).unwrap();
        let plan = Plan {
            new_groups: vec![Proposal::new("Movies", &[at(tabs[0]), at(tabs[3])])],
            joins: HashMap::from([(bread, vec![at(tabs[5])])]),
        };
        let moved = doc.apply_tidy(&plan, &loose, space);
        assert_eq!(doc.tab_groups(space).len(), 2);
        assert!(doc.undo_tidy(&TidyUndo { space, today_before: before.clone(), moved }));
        assert_eq!(doc.item(today).unwrap().children, before);
        assert_eq!(doc.tab_groups(space).iter().map(|g| g.id).collect::<Vec<_>>(), vec![bread]);
        assert_eq!(doc.item(bread).unwrap().children, vec![keep], "the group Today had keeps its own tab");
        assert!(!doc.undo_tidy(&TidyUndo { space: Id::new(), today_before: vec![], moved: vec![] }));
    }
}
