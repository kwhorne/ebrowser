//! The site menu: the sliders at the end of the sidebar's address field (Arc's Site Control
//! Center). Its rows come from the core (`ebrowser_core::site_menu`): the site and its connection,
//! Copy URL, the per-site switches, and clearing the site's cache, cookies or all its data from
//! the page's own data store. A menu, where Arc and Cra show a popover of tiles and rows.

use block2::RcBlock;
use ebrowser_core::settings::AppSettings;
use ebrowser_core::site_menu::{SiteMenu, Switch, record_belongs};
use objc2::rc::Retained;
use objc2::DefinedClass;
use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSAccessibility, NSButton, NSControlStateValueOff, NSControlStateValueOn, NSImageScaling, NSMenu, NSMenuItem};
use objc2_foundation::{NSArray, NSPoint, NSSet, NSString};
use objc2_web_kit::{WKWebView, WKWebsiteDataRecord, WKWebsiteDataStore};

use crate::AppDelegate;
use crate::ui;

/// The button's size and its gap to the field's end.
pub(crate) const BUTTON: f64 = 24.0;
pub(crate) const BUTTON_GAP: f64 = 6.0;

/// What a Clear row takes from the site.
#[derive(Clone, Copy)]
pub(crate) enum Clear {
    Cache,
    Cookies,
    Everything,
}

impl AppDelegate {
    /// The sliders, at the end of the address field; shown only with a web page.
    pub(crate) fn build_site_button(&self, mtm: MainThreadMarker, sidebar: &objc2_app_kit::NSView, field_end: f64, top: f64) {
        let button = NSButton::new(mtm);
        button.setFrame(ui::rect(field_end - BUTTON, top + 5.0, BUTTON, BUTTON));
        button.setBordered(false);
        if let Some(image) = ui::symbol("slider.horizontal.3") {
            button.setImage(Some(&image));
        }
        button.setImageScaling(NSImageScaling::ScaleProportionallyDown);
        button.setToolTip(Some(&NSString::from_str("Site Controls")));
        unsafe {
            button.setAccessibilityLabel(Some(&NSString::from_str("Site Controls")));
            button.setTarget(Some(self));
            button.setAction(Some(sel!(siteControls:)));
        }
        button.setHidden(true);
        sidebar.addSubview(&button);
        *self.ivars().site_button.borrow_mut() = Some(button);
    }

    /// The button follows the address: there with a web page, gone on a new tab or a file.
    pub(crate) fn update_site_button(&self, url: &str) {
        let shown = SiteMenu::for_page(url, &self.ivars().settings.borrow()).is_some();
        if let Some(b) = self.ivars().site_button.borrow().as_ref() {
            b.setHidden(!shown);
        }
    }

    /// The page the menu is for, and its address.
    fn site_page(&self) -> Option<(Retained<WKWebView>, String)> {
        let page = self.active_page()?;
        let url = unsafe { page.URL() }.and_then(|u| u.absoluteString())?.to_string();
        Some((page, url))
    }

    /// The menu, under the sliders.
    pub(crate) fn show_site_menu(&self) {
        let mtm = self.mtm();
        let Some((_, url)) = self.site_page() else { return };
        let Some(model) = SiteMenu::for_page(&url, &self.ivars().settings.borrow()) else { return };
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        let item = |title: &str, action: Option<objc2::runtime::Sel>| {
            let i = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), action, &NSString::new()) };
            if action.is_some() {
                unsafe { i.setTarget(Some(self)) };
            } else {
                i.setEnabled(false);
            }
            menu.addItem(&i);
            i
        };
        item(&model.site, None);
        item(model.connection(), None);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        item("Copy URL", Some(sel!(copyURL:)));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        for (switch, on) in &model.switches {
            let action = match switch {
                Switch::AdBlocking => sel!(toggleSiteBlocking:),
                Switch::DeveloperMode => sel!(siteDeveloperMode:),
                Switch::AutoPictureInPicture => sel!(sitePictureInPicture:),
            };
            let row = item(switch.title(*on), Some(action));
            row.setState(if *on { NSControlStateValueOn } else { NSControlStateValueOff });
        }
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        item("Clear Cache", Some(sel!(clearSiteCache:)));
        item("Clear Cookies", Some(sel!(clearSiteCookies:)));
        item("Clear Site Data", Some(sel!(clearSiteData:)));
        let button = self.ivars().site_button.borrow().clone();
        if let Some(button) = button {
            menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, button.frame().size.height + 4.0), Some(&button));
        }
    }

    /// Developer Mode on or off for the page's site; the toolbar and the sidebar follow.
    pub(crate) fn toggle_site_developer_mode(&self) {
        let Some((_, url)) = self.site_page() else { return };
        self.ivars().settings.borrow_mut().toggle_developer_mode(&url);
        self.save_settings();
        self.refresh_toolbars();
        self.reload_sidebar();
    }

    /// Automatic Picture in Picture allowed or not for the page's site.
    pub(crate) fn toggle_site_picture_in_picture(&self) {
        let Some((_, url)) = self.site_page() else { return };
        self.ivars().settings.borrow_mut().toggle_auto_picture_in_picture(&url);
        self.save_settings();
    }

    /// The site's cache, cookies or everything it keeps, from the page's data store. Clearing it
    /// all loads the page again past the cache, as Cra's Clear Site Data does.
    pub(crate) fn clear_site(&self, what: Clear) {
        let Some((page, url)) = self.site_page() else { return };
        let Some(site) = AppSettings::site_key(&url) else { return };
        let store: Retained<WKWebsiteDataStore> = unsafe { page.configuration().websiteDataStore() };
        let types: Retained<NSSet<NSString>> = unsafe {
            match what {
                Clear::Cache => NSSet::from_slice(&[
                    objc2_web_kit::WKWebsiteDataTypeDiskCache,
                    objc2_web_kit::WKWebsiteDataTypeMemoryCache,
                    objc2_web_kit::WKWebsiteDataTypeFetchCache,
                ]),
                Clear::Cookies => NSSet::from_slice(&[objc2_web_kit::WKWebsiteDataTypeCookies]),
                Clear::Everything => WKWebsiteDataStore::allWebsiteDataTypes(self.mtm()),
            }
        };
        let reload = matches!(what, Clear::Everything);
        let done_text = match what {
            Clear::Cache => format!("Cleared {site}’s cache"),
            Clear::Cookies => format!("Cleared {site}’s cookies"),
            Clear::Everything => format!("Cleared {site}’s data"),
        };
        let store2 = store.clone();
        let types2 = types.clone();
        let fetched = RcBlock::new(move |records: std::ptr::NonNull<NSArray<WKWebsiteDataRecord>>| {
            let records = unsafe { records.as_ref() };
            let mine: Vec<Retained<WKWebsiteDataRecord>> =
                records.iter().filter(|r| record_belongs(&unsafe { r.displayName() }.to_string(), &site)).collect();
            let mine = NSArray::from_retained_slice(&mine);
            let page = page.clone();
            let done_text = done_text.clone();
            let removed = RcBlock::new(move || {
                if reload {
                    unsafe { page.reloadFromOrigin() };
                }
                let text = done_text.clone();
                crate::work::on_main(move |app| app.show_toast(&text, None));
            });
            unsafe { store2.removeDataOfTypes_forDataRecords_completionHandler(&types2, &mine, &removed) };
        });
        unsafe { store.fetchDataRecordsOfTypes_completionHandler(&types, &fetched) };
    }
}

