//! Settings ▸ Privacy ▸ "Block ads and trackers" (Cra's WebKitContentBlocking): the built-in
//! lists, as WebKit content-blocker lists, compiled into the data folder's Blocklists/WebKit
//! store once per change and kept across launches. Each list is named by its rules' digest, so an
//! unchanged selection compiles nothing. Every page shares one content controller, so a paused
//! site is a rule at the end of each list rather than lists taken off one page; the site's own
//! pages then load everything from their next load. View ▸ "Ad Blocking on This Site" pauses one.

use std::cell::{Cell, RefCell};

use block2::RcBlock;
use ebrowser_core::content_blocking::{self, MAX_RULES_PER_LIST};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker};
use objc2_foundation::{NSArray, NSError, NSString, NSURL};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore};

use crate::{AppDelegate, data_folder, work};

/// The built-in lists' text, in the app (no download): Cra's resources/blocklist, sources and
/// licences in NOTICE.
const ADAWAY: &str = include_str!("../../../packaging/blocklist/adaway.txt");
const ANUDEEP: &str = include_str!("../../../packaging/blocklist/anudeep.txt");

#[derive(Default)]
pub struct BlockingIvars {
    /// Bumped for each change: a compile that finishes after a newer one began is dropped.
    generation: Cell<u64>,
    /// The lists' names in use, or being compiled.
    ids: RefCell<Vec<String>>,
    /// The compiled lists every page gets; none while nothing blocks.
    pub lists: RefCell<Vec<Retained<WKContentRuleList>>>,
}

fn store(mtm: MainThreadMarker) -> Option<Retained<WKContentRuleListStore>> {
    let folder = data_folder().join("Blocklists").join("WebKit");
    std::fs::create_dir_all(&folder).ok()?;
    let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(&folder.to_string_lossy()), true);
    unsafe { WKContentRuleListStore::storeWithURL(Some(&url), mtm) }
}

fn kept_path() -> std::path::PathBuf {
    data_folder().join("Blocklists").join("WebKit").join("lists.json")
}

impl AppDelegate {
    /// At launch: the lists the last run compiled, looked up, so restored pages block from their
    /// first loads; then the lists for the settings now.
    pub(crate) fn start_content_blocking(&self) {
        let kept: Vec<String> = std::fs::read(kept_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if !kept.is_empty() && self.ivars().settings.borrow().block_ads_and_trackers() {
            let generation = self.ivars().blocking.generation.get() + 1;
            self.ivars().blocking.generation.set(generation);
            *self.ivars().blocking.ids.borrow_mut() = kept.clone();
            self.load_rule_lists(generation, kept.into_iter().map(|id| (id, None)).collect(), 0, Vec::new());
        }
        self.update_content_blocking();
    }

    /// The lists for the settings now: the built-in lists that are on and the paused sites. The
    /// rules are written on a thread of their own; WebKit compiles them off the main thread too.
    pub(crate) fn update_content_blocking(&self) {
        let generation = self.ivars().blocking.generation.get() + 1;
        self.ivars().blocking.generation.set(generation);
        let (on, paused, own) = {
            let s = self.ivars().settings.borrow();
            let own = if s.personal_filters_enabled { s.personal_block_filters.clone().unwrap_or_default() } else { String::new() };
            (s.built_in_lists(), s.paused_hosts(), own)
        };
        if on.is_empty() && ebrowser_core::my_filters::count(&own) == 0 {
            self.ivars().blocking.ids.borrow_mut().clear();
            self.install_rule_lists(Vec::new());
            self.keep_rule_lists(&[]);
            return;
        }
        work::alone("blocklist", move || {
            let mut lists: Vec<Vec<String>> = on.iter().map(|name| content_blocking::domains(if *name == "adaway" { ADAWAY } else { ANUDEEP })).collect();
            // Tests: hosts of a local server blocked as listed domains, so nothing goes out.
            if let Ok(extra) = std::env::var("EBROWSER_TEST_BLOCK_DOMAINS") {
                lists.push(extra.split(',').map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).collect());
            }
            let domains = content_blocking::merged(&lists);
            // My filters, after the lists' domains (Settings ▸ Privacy ▸ Custom filters).
            let own = ebrowser_core::my_filters::rules(&own);
            let json = content_blocking::lists_with(&domains, &own, &paused, MAX_RULES_PER_LIST);
            let count = domains.len() + own.len();
            work::on_main(move |app| app.rule_lists_written(generation, json, count));
        });
    }

    fn rule_lists_written(&self, generation: u64, json: Vec<String>, domains: usize) {
        if self.ivars().blocking.generation.get() != generation {
            return;
        }
        let items: Vec<(String, Option<String>)> = json.into_iter().map(|j| (content_blocking::identifier(&j), Some(j))).collect();
        let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();
        if *self.ivars().blocking.ids.borrow() == ids && !self.ivars().blocking.lists.borrow().is_empty() {
            return;
        }
        eprintln!("ebrowser: content blocking: {domains} rules in {} list(s)", ids.len());
        *self.ivars().blocking.ids.borrow_mut() = ids;
        self.load_rule_lists(generation, items, 0, Vec::new());
    }

    /// Looks each list up in the store and compiles the ones it lacks, one after another; with
    /// all of them, every page gets them.
    fn load_rule_lists(&self, generation: u64, items: Vec<(String, Option<String>)>, index: usize, found: Vec<Retained<WKContentRuleList>>) {
        if self.ivars().blocking.generation.get() != generation {
            return;
        }
        let Some((id, json)) = items.get(index).cloned() else {
            let complete = found.len() == items.len();
            self.install_rule_lists(found);
            if complete && items.iter().all(|(_, j)| j.is_some()) {
                let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();
                self.keep_rule_lists(&ids);
            }
            return;
        };
        let mtm = self.mtm();
        let Some(store) = store(mtm) else { return };
        let items_for_lookup = items.clone();
        let lookup = RcBlock::new(move |list: *mut WKContentRuleList, _error: *mut NSError| {
            let Some(mtm) = MainThreadMarker::new() else { return };
            let Some(app) = crate::little::app_delegate(mtm) else { return };
            let mut found = found.clone();
            if let Some(list) = unsafe { Retained::retain(list) } {
                found.push(list);
                return app.load_rule_lists(generation, items_for_lookup.clone(), index + 1, found);
            }
            // Not in the store: compiled now, when its rules are known (not for a kept list at launch).
            let Some(json) = json.clone() else {
                return app.load_rule_lists(generation, items_for_lookup.clone(), index + 1, found);
            };
            let Some(store) = store_again(mtm) else { return };
            let items = items_for_lookup.clone();
            let started = std::time::Instant::now();
            let compiled = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
                let Some(mtm) = MainThreadMarker::new() else { return };
                let Some(app) = crate::little::app_delegate(mtm) else { return };
                let mut found = found.clone();
                match unsafe { Retained::retain(list) } {
                    Some(list) => {
                        eprintln!("ebrowser: content blocking: list {} compiled in {:.1} s", index + 1, started.elapsed().as_secs_f64());
                        found.push(list);
                    }
                    None => {
                        let why = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string()).unwrap_or_default();
                        eprintln!("ebrowser: content blocking: list {} not compiled: {why}", index + 1);
                    }
                }
                app.load_rule_lists(generation, items.clone(), index + 1, found);
            });
            unsafe {
                store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
                    Some(&NSString::from_str(&items_for_lookup[index].0)),
                    Some(&NSString::from_str(&json)),
                    Some(&compiled),
                )
            };
        });
        unsafe { store.lookUpContentRuleListForIdentifier_completionHandler(Some(&NSString::from_str(&id)), Some(&lookup)) };
    }

    /// Every page's controller takes `lists` in place of the ones before, for its next load.
    fn install_rule_lists(&self, lists: Vec<Retained<WKContentRuleList>>) {
        *self.ivars().blocking.lists.borrow_mut() = lists;
        if let Some(controller) = self.shared_content_controller() {
            unsafe { controller.removeAllContentRuleLists() };
            for list in self.ivars().blocking.lists.borrow().iter() {
                unsafe { controller.addContentRuleList(list) };
            }
        }
    }

    /// Remembers the lists for the next launch and drops the ones no selection names any more.
    fn keep_rule_lists(&self, ids: &[String]) {
        if let Ok(data) = serde_json::to_vec(ids) {
            let path = kept_path();
            let _ = std::fs::write(&path, data);
        }
        let Some(store) = store(self.mtm()) else { return };
        let keep: Vec<String> = ids.to_vec();
        let done = RcBlock::new(move |available: *mut NSArray<NSString>| {
            let Some(mtm) = MainThreadMarker::new() else { return };
            let Some(store) = store_again(mtm) else { return };
            let Some(available) = (unsafe { available.as_ref() }) else { return };
            for old in available.iter() {
                let old = old.to_string();
                if old.starts_with("ebrowser-") && !keep.contains(&old) {
                    let removed = RcBlock::new(|_e: *mut NSError| {});
                    unsafe { store.removeContentRuleListForIdentifier_completionHandler(Some(&NSString::from_str(&old)), Some(&removed)) };
                }
            }
        });
        unsafe { store.getAvailableContentRuleListIdentifiers(Some(&done)) };
    }

    /// View ▸ "Ad Blocking on This Site": the front page's site paused or blocked again, from its
    /// next load (Cra's site menu row "Ad Blocking", "Off · Reload page").
    pub(crate) fn toggle_site_blocking(&self) {
        let Some(url) = self.active_page().and_then(|p| unsafe { p.URL() }).and_then(|u| u.absoluteString()).map(|s| s.to_string()) else { return };
        let Some(host) = ebrowser_core::settings::AppSettings::filter_host(&url) else { return };
        self.ivars().settings.borrow_mut().toggle_filters(&host);
        self.save_settings();
        self.update_content_blocking();
    }

    /// The menu item's state: on while the front page's site blocks; off where blocking is off or
    /// the page isn't a web site.
    pub(crate) fn site_blocking_state(&self) -> Option<bool> {
        let s = self.ivars().settings.borrow();
        if !s.block_ads_and_trackers() {
            return None;
        }
        let url = self.active_page().and_then(|p| unsafe { p.URL() }).and_then(|u| u.absoluteString()).map(|s| s.to_string())?;
        ebrowser_core::settings::AppSettings::filter_host(&url)?;
        Some(!s.blocking_paused(&url))
    }
}

fn store_again(mtm: MainThreadMarker) -> Option<Retained<WKContentRuleListStore>> {
    store(mtm)
}
