//! Profiles (Cra's Profiles pane and WebKitStores): each profile's pages keep their cookies, site
//! storage and cache in a WebKit data store of their own, ~/Library/WebKit/<bundle id>/
//! WebsiteDataStore/<profile id>; Default keeps WebKit's default store, where Arc's cookies were
//! imported. Settings ▸ Profiles lists them with how many spaces use each, makes, renames and
//! deletes them (Default only renamed, a profile only deleted while no space uses it), and moves
//! each space onto one. A space moved loads its pages again in its new profile.

use ebrowser_core::codec::Id;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, sel};
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSButton, NSColor, NSFont, NSPopUpButton, NSTextField, NSView};
use objc2_foundation::{NSString, NSUUID};
use objc2_web_kit::WKWebsiteDataStore;

use crate::AppDelegate;
use crate::ui::{FlippedView, label, rect};

const LEFT: f64 = 24.0;
/// A tag on a profile's buttons: 0 is Default, i + 1 the i-th profile.
fn profile_at(doc: &ebrowser_core::sidebar::SidebarDocument, tag: isize) -> Option<Option<Id>> {
    match tag {
        0 => Some(None),
        t if t > 0 => doc.profile_list().get(t as usize - 1).map(|p| Some(p.id)),
        _ => None,
    }
}

fn uuid(id: Id) -> Retained<NSUUID> {
    // From its text: objc2's from_bytes trips its own argument check in debug builds.
    NSUUID::from_string(&NSString::from_str(&id.0.to_string())).unwrap_or_default()
}

impl AppDelegate {
    /// The WebKit store profile `profile`'s pages use.
    pub(crate) fn data_store(&self, profile: Option<Id>) -> Retained<WKWebsiteDataStore> {
        let mtm = self.mtm();
        match profile {
            None => unsafe { WKWebsiteDataStore::defaultDataStore(mtm) },
            // One store object per profile while the app runs, as Cra's WebKitStores keeps them.
            Some(id) => self
                .ivars()
                .data_stores
                .borrow_mut()
                .entry(id)
                .or_insert_with(|| unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&uuid(id), mtm) })
                .clone(),
        }
    }

    /// The profile a page is on, told by its WebKit store: a tab's, a Peek's or a Little
    /// Window's alike. None is Default.
    pub(crate) fn profile_of_page(&self, page: &objc2_web_kit::WKWebView) -> Option<Id> {
        let store = unsafe { page.configuration().websiteDataStore() };
        self.ivars().data_stores.borrow().iter().find(|(_, s)| ***s == *store).map(|(id, _)| *id)
    }

    /// The profile tab `tab`'s pages load in.
    pub(crate) fn profile_of_tab(&self, tab: Id) -> Option<Id> {
        self.with_doc(|d| d.space_of_item(tab).and_then(|s| d.profile_of_space(s)))
    }

    /// Settings ▸ Profiles, drawn again after each change.
    pub(crate) fn fill_profiles_pane(&self, pane: &FlippedView) {
        let mtm = self.mtm();
        for v in pane.subviews().to_vec() {
            v.removeFromSuperview();
        }
        let target: &AnyObject = self.as_any();
        let bold = NSFont::boldSystemFontOfSize(13.0);
        let body = NSFont::systemFontOfSize(13.0);
        let small = NSFont::systemFontOfSize(11.0);
        let add = |v: &NSView| pane.addSubview(v);
        let heading = label(mtm, "Profiles", &bold, &NSColor::labelColor());
        heading.setFrame(rect(LEFT, 20.0, 400.0, 20.0));
        add(&heading);
        let intro = NSTextField::wrappingLabelWithString(
            &NSString::from_str("Profiles help keep your data separate across Spaces — like logins, cookies and site data. You can use any Profile across one or more Spaces."),
            mtm,
        );
        intro.setFont(Some(&small));
        intro.setTextColor(Some(&NSColor::secondaryLabelColor()));
        intro.setFrame(rect(LEFT, 44.0, 520.0, 32.0));
        add(&intro);
        let (rows, spaces) = self.with_doc(|d| {
            let mut rows = vec![(d.profile_name(None), d.spaces_using(None), false, None)];
            for p in d.profile_list() {
                let used = d.spaces_using(Some(p.id));
                rows.push((p.name.clone(), used, used == 0, Some(p.id)));
            }
            let names: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
            let spaces: Vec<(String, usize)> = d
                .ordered_spaces()
                .iter()
                .map(|s| {
                    let at = match d.profile_of_space(s.id) {
                        None => 0,
                        Some(id) => d.profile_list().iter().position(|p| p.id == id).map_or(0, |i| i + 1),
                    };
                    (format!("{} {}", s.emoji, s.title).trim().to_string(), at)
                })
                .collect();
            (rows, (names, spaces))
        });
        let mut y = 86.0;
        let your = label(mtm, "Your Profiles", &bold, &NSColor::secondaryLabelColor());
        your.setFrame(rect(LEFT, y, 300.0, 18.0));
        add(&your);
        y += 26.0;
        let settings = self.ivars().settings.borrow().clone();
        for (i, (name, used, deletable, id)) in rows.iter().enumerate() {
            let n = label(mtm, name, &body, &NSColor::labelColor());
            n.setFrame(rect(LEFT, y + 4.0, 220.0, 18.0));
            add(&n);
            let count = label(mtm, &if *used == 1 { "1 Space".to_string() } else { format!("{used} Spaces") }, &small, &NSColor::secondaryLabelColor());
            count.setFrame(rect(LEFT + 230.0, y + 5.0, 80.0, 16.0));
            add(&count);
            let rename = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Rename…"), Some(target), Some(sel!(profileRename:)), mtm) };
            rename.setTag(i as isize);
            rename.setFrame(rect(LEFT + 320.0, y, 100.0, 26.0));
            add(&rename);
            if i > 0 {
                let delete = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Delete…"), Some(target), Some(sel!(profileDelete:)), mtm) };
                delete.setTag(i as isize);
                delete.setEnabled(*deletable);
                if !deletable {
                    delete.setToolTip(Some(&NSString::from_str("Move its Spaces to another Profile first.")));
                }
                delete.setFrame(rect(LEFT + 424.0, y, 100.0, 26.0));
                add(&delete);
            }
            y += 30.0;
            // A profile's own search engine and archive time (Cra's ProfileSearchEngine,
            // ProfileAutoArchive); Default's are Settings ▸ General's and Tabs'.
            if let Some(id) = id {
                y = self.profile_choices(pane, *id, &settings, y);
            }
        }
        let create = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("New Profile…"), Some(target), Some(sel!(profileCreate:)), mtm) };
        create.setFrame(rect(LEFT - 6.0, y + 4.0, 140.0, 28.0));
        add(&create);
        y += 52.0;
        let (names, spaces) = spaces;
        let head = label(mtm, "Spaces", &bold, &NSColor::secondaryLabelColor());
        head.setFrame(rect(LEFT, y, 300.0, 18.0));
        add(&head);
        y += 26.0;
        for (i, (title, at)) in spaces.iter().enumerate() {
            let n = label(mtm, title, &body, &NSColor::labelColor());
            n.setFrame(rect(LEFT, y + 4.0, 260.0, 18.0));
            add(&n);
            let popup = NSPopUpButton::new(mtm);
            for name in &names {
                popup.addItemWithTitle(&NSString::from_str(name));
            }
            popup.selectItemAtIndex(*at as isize);
            popup.setTag(i as isize);
            unsafe {
                popup.setTarget(Some(target));
                popup.setAction(Some(sel!(spaceProfileChosen:)));
            }
            popup.setFrame(rect(LEFT + 270.0, y, 220.0, 26.0));
            add(&popup);
            y += 30.0;
        }
        let mut f = pane.frame();
        f.size.height = f.size.height.max(y + 20.0);
        pane.setFrame(f);
    }

    /// A profile's line of choices under its name: "Search with" and "Archive tabs after", each
    /// with "Same as Default" first. Returns the y below it.
    fn profile_choices(&self, pane: &FlippedView, id: Id, settings: &ebrowser_core::settings::AppSettings, y: f64) -> f64 {
        use ebrowser_core::archive::AutoArchiveChoice;
        use ebrowser_core::settings::AutoArchiveThreshold;
        let mtm = self.mtm();
        let target: &AnyObject = self.as_any();
        let small = NSFont::systemFontOfSize(11.0);
        let mark = id.to_string();
        let make = |titles: &[String], chosen: usize, action, x: f64, w: f64| {
            let popup = NSPopUpButton::new(mtm);
            popup.setControlSize(objc2_app_kit::NSControlSize::Small);
            popup.setFont(Some(&small));
            for t in titles {
                popup.addItemWithTitle(&NSString::from_str(t));
            }
            popup.selectItemAtIndex(chosen as isize);
            unsafe {
                popup.setTarget(Some(target));
                popup.setAction(Some(action));
            }
            crate::ui::mark_control(&popup, &mark);
            popup.setFrame(rect(x, y, w, 22.0));
            pane.addSubview(&popup);
        };
        let search = label(mtm, "Search with", &small, &NSColor::secondaryLabelColor());
        search.setFrame(rect(LEFT + 12.0, y + 4.0, 76.0, 14.0));
        pane.addSubview(&search);
        let default_engine = settings.search_engine.label();
        let mut engines = vec![format!("Same as Default ({default_engine})")];
        engines.extend(crate::settings::ENGINES.iter().map(|e| e.label().to_string()));
        let engine_at = settings.own_search_engine(id).and_then(|e| crate::settings::ENGINES.iter().position(|x| *x == e)).map_or(0, |i| i + 1);
        make(&engines, engine_at, sel!(profileSearchEngine:), LEFT + 88.0, 186.0);
        let archive = label(mtm, "Archive after", &small, &NSColor::secondaryLabelColor());
        archive.setFrame(rect(LEFT + 288.0, y + 4.0, 76.0, 14.0));
        pane.addSubview(&archive);
        let mut times = vec!["Same as Default".to_string(), "Never".to_string()];
        times.extend(crate::settings::ARCHIVE_LABELS.iter().map(|s| s.to_string()));
        let time_at = match settings.own_auto_archive(id) {
            None => 0,
            Some(AutoArchiveChoice::Never) => 1,
            Some(AutoArchiveChoice::After(t)) => AutoArchiveThreshold::ALL.iter().position(|x| *x == t).map_or(0, |i| i + 2),
        };
        make(&times, time_at, sel!(profileArchiveAfter:), LEFT + 364.0, 160.0);
        y + 32.0
    }

    /// A profile's "Search with": 0 follows Default.
    pub(crate) fn profile_search_engine_chosen(&self, sender: &NSPopUpButton) {
        let Some(id) = crate::ui::marked_id(sender) else { return };
        let at = sender.indexOfSelectedItem();
        let engine = usize::try_from(at - 1).ok().and_then(|i| crate::settings::ENGINES.get(i)).copied();
        self.ivars().settings.borrow_mut().set_search_engine_for(id, engine);
        self.save_settings();
    }

    /// A profile's "Archive after": 0 follows Default, 1 is Never.
    pub(crate) fn profile_archive_chosen(&self, sender: &NSPopUpButton) {
        use ebrowser_core::archive::AutoArchiveChoice;
        use ebrowser_core::settings::AutoArchiveThreshold;
        let Some(id) = crate::ui::marked_id(sender) else { return };
        {
            let mut s = self.ivars().settings.borrow_mut();
            match sender.indexOfSelectedItem() {
                0 => s.follow_default_auto_archive(id),
                1 => s.set_auto_archive_for(AutoArchiveChoice::Never, Some(id), &[]),
                n => {
                    let Some(t) = usize::try_from(n - 2).ok().and_then(|i| AutoArchiveThreshold::ALL.get(i)) else { return };
                    s.set_auto_archive_for(AutoArchiveChoice::After(*t), Some(id), &[]);
                }
            }
        }
        self.save_settings();
    }

    pub(crate) fn refresh_profiles_pane(&self) {
        let pane = self.ivars().settings_ui.views.borrow().as_ref().map(|v| v.profiles.clone());
        if let Some(pane) = pane {
            self.fill_profiles_pane(&pane);
        }
    }

    /// A name asked in an alert over Settings; None on Cancel.
    fn ask_name(&self, title: &str, message: &str, current: &str, button: &str) -> Option<String> {
        let mtm = self.mtm();
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(title));
        alert.setInformativeText(&NSString::from_str(message));
        alert.addButtonWithTitle(&NSString::from_str(button));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        let field = NSTextField::textFieldWithString(&NSString::from_str(current), mtm);
        field.setPlaceholderString(Some(&NSString::from_str("Profile name")));
        field.setFrame(rect(0.0, 0.0, 260.0, 24.0));
        alert.setAccessoryView(Some(&field));
        alert.window().setInitialFirstResponder(Some(&field));
        (alert.runModal() == NSAlertFirstButtonReturn).then(|| field.stringValue().to_string())
    }

    pub(crate) fn profile_create(&self) {
        let Some(name) = self.ask_name("New Profile", "Its Spaces keep their own logins, cookies and site data.", "", "Create") else { return };
        if self.with_doc(|d| d.create_profile(&name)).is_some() {
            self.save();
            self.refresh_profiles_pane();
        }
    }

    pub(crate) fn profile_rename(&self, tag: isize) {
        let Some(id) = self.with_doc(|d| profile_at(d, tag)) else { return };
        let current = self.with_doc(|d| d.profile_name(id));
        let Some(name) = self.ask_name("Rename your Profile", "This won’t affect the names of any of the Spaces associated with this Profile.", &current, "Save") else { return };
        if self.with_doc(|d| d.rename_profile(id, &name)) {
            self.save();
            self.refresh_profiles_pane();
        }
    }

    pub(crate) fn profile_delete(&self, tag: isize) {
        let Some(Some(id)) = self.with_doc(|d| profile_at(d, tag)) else { return };
        let name = self.with_doc(|d| d.profile_name(Some(id)));
        let alert = NSAlert::new(self.mtm());
        alert.setMessageText(&NSString::from_str(&format!("Delete “{name}”?")));
        alert.setInformativeText(&NSString::from_str("Deleting this Profile will permanently remove any cookies, site data and logins that belong to it."));
        alert.addButtonWithTitle(&NSString::from_str("Delete"));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        if alert.runModal() != NSAlertFirstButtonReturn {
            return;
        }
        if !self.with_doc(|d| d.delete_profile(id)) {
            return;
        }
        self.save();
        self.ivars().data_stores.borrow_mut().remove(&id);
        let done = block2::RcBlock::new(|_: *mut objc2_foundation::NSError| {});
        unsafe { WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(&uuid(id), &done, self.mtm()) };
        self.refresh_profiles_pane();
    }

    /// A space moved onto another profile: its pages load again there.
    pub(crate) fn space_profile_chosen(&self, space_index: isize, choice: isize) {
        let Some(space) = self.with_doc(|d| d.ordered_spaces().get(space_index as usize).map(|s| s.id)) else { return };
        let Some(profile) = self.with_doc(|d| profile_at(d, choice)) else { return };
        if !self.with_doc(|d| d.set_space_profile(space, profile)) {
            return;
        }
        let tabs: Vec<Id> = {
            let pages = self.ivars().pages.borrow();
            pages.keys().copied().filter(|t| self.with_doc(|d| d.space_of_item(*t)) == Some(space)).collect()
        };
        let selected = self.ivars().selected.get();
        self.forget_pages(&tabs);
        self.save();
        if let Some(sel) = selected.filter(|s| tabs.contains(s)) {
            self.ivars().selected.set(None);
            self.select(sel);
        } else {
            self.reload_sidebar();
        }
        self.refresh_profiles_pane();
    }
}
