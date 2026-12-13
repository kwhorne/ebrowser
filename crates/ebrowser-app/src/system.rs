//! Links from other apps, and being the default browser (Cra's `openExternalURL` and
//! `SystemIntegration`).
//!
//! macOS sends a web link another app opens to the default browser as `application:openURLs:`.
//! At a cold start that can come before the browser window is there: such links wait, and open
//! once it is. Each goes where Air Traffic Control says (settings.json's routes, else the default:
//! a Little Window, as in Arc).

use std::cell::{Cell, RefCell};

use block2::RcBlock;
use objc2::DefinedClass;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSWorkspace};
use objc2_foundation::{NSBundle, NSError, NSString, NSURL};

use ebrowser_core::default_browser::{self, DefaultBrowser};
use ebrowser_core::settings::LinkDestination;

use crate::{AppDelegate, work};

#[derive(Default)]
pub struct LinkIvars {
    /// The browser window is up: links open at once from here on.
    launched: Cell<bool>,
    /// Links that came before it was.
    waiting: RefCell<Vec<String>>,
    /// macOS's "change your default web browser" question is up.
    asking_default: Cell<bool>,
}

/// What macOS is asked about: who opens https links.
const PROBE: &str = "https://example.com";

/// This app's bundle, or None run outside one (`cargo run`), where it can't open links.
fn own_bundle() -> Option<(Retained<NSURL>, Retained<NSString>)> {
    let main = NSBundle::mainBundle();
    let id = main.bundleIdentifier()?;
    Some((main.bundleURL(), id))
}

/// Who opens web links now. Apps are told apart by bundle id: macOS hands links to an id, so
/// another copy of ebrowser (a build next to the one in Applications) counts as ebrowser.
pub(crate) fn default_browser() -> DefaultBrowser {
    let Some((_, ours)) = own_bundle() else { return DefaultBrowser::NotBundled };
    let Some(probe) = NSURL::URLWithString(&NSString::from_str(PROBE)) else { return DefaultBrowser::Other(None) };
    let Some(handler) = NSWorkspace::sharedWorkspace().URLForApplicationToOpenURL(&probe) else { return DefaultBrowser::Other(None) };
    let id = NSBundle::bundleWithURL(&handler).and_then(|b| b.bundleIdentifier());
    if id.is_some_and(|id| id.to_string() == ours.to_string()) {
        return DefaultBrowser::Ebrowser;
    }
    DefaultBrowser::Other(handler.path().and_then(|p| default_browser::app_name(&p.to_string())))
}

/// Asks macOS to open `scheme` links in this app; it confirms with the person first. The answer
/// comes on any thread.
fn ask_for(app: &NSURL, scheme: &'static str) {
    let answered = RcBlock::new(move |error: *mut NSError| {
        let ok = error.is_null();
        work::on_main(move |app| app.default_browser_answered(scheme, ok));
    });
    NSWorkspace::sharedWorkspace().setDefaultApplicationAtURL_toOpenURLsWithScheme_completionHandler(app, &NSString::from_str(scheme), Some(&answered));
}

impl AppDelegate {
    /// Links another app opened: now, or once the browser window is up.
    pub(crate) fn links_from_other_app(&self, urls: Vec<String>) {
        let links = &self.ivars().links;
        if !links.launched.get() {
            links.waiting.borrow_mut().extend(urls);
            return;
        }
        for url in urls {
            self.open_from_other_app(&url);
        }
    }

    /// The browser window is up: links that came before it open.
    pub(crate) fn ready_for_links(&self) {
        let links = &self.ivars().links;
        links.launched.set(true);
        let waiting: Vec<String> = std::mem::take(&mut *links.waiting.borrow_mut());
        for url in waiting {
            self.open_from_other_app(&url);
        }
    }

    /// One link from another app, where Air Traffic Control sends it; the app comes forward.
    fn open_from_other_app(&self, url: &str) {
        if !default_browser::opens_from_other_app(url) {
            eprintln!("ebrowser: a link from another app was neither a web page nor a file ebrowser opens; not opened");
            return;
        }
        let exists = |id| self.with_doc(|d| d.space(id).is_some());
        let destination = self.ivars().settings.borrow().destination_for_external_url(url);
        match destination {
            LinkDestination::LittleWindow { space } => {
                let space = space.filter(|s| exists(*s));
                if let Some(page) = self.open_little_window(Some(url), None)
                    && let Some(space) = space
                {
                    self.pick_little_space(&page, space);
                }
            }
            LinkDestination::Space(id) if exists(id) => {
                self.show_main_window();
                if self.ivars().space.get() != Some(id) {
                    self.focus_space(id);
                }
                self.open_tab(url);
            }
            LinkDestination::Space(_) | LinkDestination::MostRecentSpace => {
                self.show_main_window();
                self.open_tab(url);
            }
        }
        NSApplication::sharedApplication(self.mtm()).activate();
    }

    /// Settings ▸ General ▸ Make Default.
    pub(crate) fn make_default_browser(&self) {
        let links = &self.ivars().links;
        if links.asking_default.get() || !default_browser().can_be_made_default() {
            return;
        }
        let Some((app, _)) = own_bundle() else { return };
        links.asking_default.set(true);
        self.refresh_default_browser();
        ask_for(&app, "http");
    }

    /// One confirmation usually covers http, https and HTML files; https is asked for on its own
    /// only if macOS left it with the browser before (as Cra does).
    fn default_browser_answered(&self, scheme: &'static str, ok: bool) {
        if scheme == "http" && ok && default_browser() != DefaultBrowser::Ebrowser
            && let Some((app, _)) = own_bundle()
        {
            ask_for(&app, "https");
            return;
        }
        if !ok {
            eprintln!("ebrowser: the default browser was not changed");
        }
        self.ivars().links.asking_default.set(false);
        self.refresh_default_browser();
    }

    pub(crate) fn asking_default_browser(&self) -> bool {
        self.ivars().links.asking_default.get()
    }
}
