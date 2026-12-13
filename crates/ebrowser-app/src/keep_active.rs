//! Settings ▸ Tabs ▸ Memory ▸ "Always keep these sites active" (Cra's KeepActiveSitesView, #458):
//! Arc's list at arc://settings/performance, in a sheet on Settings. Add Site's menu offers a
//! typed address or a site a tab has open now; each row is the address, whether its subdomains
//! count, and a remove button. The list is tidied when the sheet closes.

use std::collections::BTreeSet;

use ebrowser_core::settings::KeepActiveSite;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSColor, NSFont, NSImageView, NSMenuItem, NSPopUpButton, NSScrollView, NSTextField, NSWindow,
    NSWindowStyleMask,
};
use objc2_foundation::NSString;

use crate::AppDelegate;
use crate::ui::{FlippedView, label, mark_control, mark_item, mark_of, marked_id, rect, symbol};

const WIDTH: f64 = 508.0;
const HEIGHT: f64 = 440.0;
const SIDE: f64 = 24.0;
const ROW: f64 = 36.0;
/// Add Site's first real item: "Type an Address" (the title item sits before it).
const TYPE_AN_ADDRESS: &str = "type";

pub struct SitesSheet {
    window: Retained<NSWindow>,
    list: Retained<FlippedView>,
    scroll: Retained<NSScrollView>,
    empty: Retained<NSTextField>,
    add: Retained<NSPopUpButton>,
}

/// What the Tabs pane says under the row: the lead and how many sites are listed.
pub fn detail(count: usize) -> String {
    let lead = "Tabs on these sites stay in memory and keep running, however long they're hidden.";
    match count {
        0 => lead.to_string(),
        1 => format!("{lead} 1 site listed."),
        n => format!("{lead} {n} sites listed."),
    }
}

impl AppDelegate {
    /// "Sites…": the sheet on the Settings window.
    pub(crate) fn show_keep_active_sites(&self) {
        let Some(parent) = self.ivars().settings_ui.views.borrow().as_ref().map(|v| v.window.clone()) else { return };
        if self.ivars().settings_ui.sites.borrow().is_some() {
            return;
        }
        let mtm = self.mtm();
        let target = self.as_any();
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                rect(0.0, 0.0, WIDTH, HEIGHT),
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        unsafe { window.setReleasedWhenClosed(false) };
        let content = FlippedView::new(mtm, rect(0.0, 0.0, WIDTH, HEIGHT));
        window.setContentView(Some(&content));

        let title = label(mtm, "Always keep these sites active", &NSFont::boldSystemFontOfSize(13.0), &NSColor::labelColor());
        title.setFrame(rect(SIDE, 30.0, 250.0, 18.0));
        content.addSubview(&title);
        let subtitle =
            label(mtm, "Their tabs stay in memory and keep running while hidden.", &NSFont::systemFontOfSize(11.0), &NSColor::secondaryLabelColor());
        subtitle.setFrame(rect(SIDE, 62.0, WIDTH - 2.0 * SIDE, 15.0));
        content.addSubview(&subtitle);

        let add = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), rect(WIDTH - SIDE - 196.0, 24.0, 110.0, 28.0), true);
        unsafe {
            add.setTarget(Some(target));
            add.setAction(Some(sel!(keepActiveAdd:)));
        }
        content.addSubview(&add);
        let done = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Done"), Some(target), Some(sel!(keepActiveDone:)), mtm) };
        done.setFrame(rect(WIDTH - SIDE - 80.0, 24.0, 80.0, 28.0));
        // Esc closes it, as Cra's close button does.
        done.setKeyEquivalent(&NSString::from_str("\u{1b}"));
        content.addSubview(&done);

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(SIDE, 88.0, WIDTH - 2.0 * SIDE, 274.0));
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
        let list = FlippedView::new(mtm, rect(0.0, 0.0, WIDTH - 2.0 * SIDE - 4.0, 10.0));
        scroll.setDocumentView(Some(&list));
        content.addSubview(&scroll);
        let empty = NSTextField::wrappingLabelWithString(
            &NSString::from_str("Tabs on the sites you add here are never put to sleep by the clock, however long they stay hidden."),
            mtm,
        );
        empty.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        empty.setTextColor(Some(&NSColor::secondaryLabelColor()));
        empty.setAlignment(objc2_app_kit::NSTextAlignment::Center);
        empty.setFrame(rect((WIDTH - 300.0) / 2.0, 88.0 + 120.0, 300.0, 34.0));
        content.addSubview(&empty);

        let footnote = NSTextField::wrappingLabelWithString(
            &NSString::from_str(
                "\u{201c}example.com\u{201d} with its subdomains also covers app.example.com, never notexample.com. When the Mac is short of memory, their tabs are the last to go.",
            ),
            mtm,
        );
        footnote.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        footnote.setTextColor(Some(&NSColor::secondaryLabelColor()));
        footnote.setFrame(rect(SIDE, 374.0, WIDTH - 2.0 * SIDE, 44.0));
        content.addSubview(&footnote);

        *self.ivars().settings_ui.sites.borrow_mut() = Some(SitesSheet { window: window.clone(), list, scroll, empty, add });
        self.refresh_keep_active_sites();
        parent.beginSheet_completionHandler(&window, None);
        window.makeFirstResponder(None);
    }

    /// The rows, the empty note and Add Site's menu, from the list as it is now.
    pub(crate) fn refresh_keep_active_sites(&self) {
        let mtm = self.mtm();
        let target = self.as_any();
        let sheet = self.ivars().settings_ui.sites.borrow();
        let Some(s) = sheet.as_ref() else { return };
        let sites = self.ivars().settings.borrow().keep_active_sites.clone();
        for v in s.list.subviews().to_vec() {
            v.removeFromSuperview();
        }
        let width = s.scroll.contentSize().width;
        for (i, site) in sites.iter().enumerate() {
            let y = 10.0 + i as f64 * ROW;
            if let Some(image) = symbol("globe") {
                let globe = NSImageView::imageViewWithImage(&image, mtm);
                globe.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                globe.setFrame(rect(12.0, y + 8.0, 16.0, 16.0));
                s.list.addSubview(&globe);
            }
            let field = NSTextField::textFieldWithString(&NSString::from_str(&site.host), mtm);
            field.setPlaceholderString(Some(&NSString::from_str("example.com")));
            field.setFrame(rect(36.0, y + 4.0, 200.0, 24.0));
            unsafe {
                field.setTarget(Some(target));
                field.setAction(Some(sel!(keepActiveHost:)));
            }
            if let Some(cell) = field.cell() {
                cell.setSendsActionOnEndEditing(true);
            }
            mark_control(&field, &site.id.to_string());
            s.list.addSubview(&field);
            let scope = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), rect(244.0, y + 3.0, 160.0, 26.0), false);
            scope.addItemWithTitle(&NSString::from_str("and its subdomains"));
            scope.addItemWithTitle(&NSString::from_str("this address only"));
            scope.selectItemAtIndex(if site.covers_subdomains() { 0 } else { 1 });
            unsafe {
                scope.setTarget(Some(target));
                scope.setAction(Some(sel!(keepActiveScope:)));
            }
            mark_control(&scope, &site.id.to_string());
            s.list.addSubview(&scope);
            if let Some(image) = symbol("minus.circle") {
                let remove = unsafe { NSButton::buttonWithImage_target_action(&image, Some(target), Some(sel!(keepActiveRemove:)), mtm) };
                remove.setBordered(false);
                remove.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                remove.setToolTip(Some(&NSString::from_str("Remove")));
                remove.setFrame(rect(width - 32.0, y + 6.0, 20.0, 20.0));
                mark_control(&remove, &site.id.to_string());
                s.list.addSubview(&remove);
            }
        }
        let height = (20.0 + sites.len() as f64 * ROW).max(s.scroll.contentSize().height);
        s.list.setFrame(rect(0.0, 0.0, width, height));
        s.empty.setHidden(!sites.is_empty());

        // Add Site: a typed address, or a site a tab has open now that isn't listed.
        let listed: Vec<KeepActiveSite> = sites;
        let open: BTreeSet<String> = self
            .ivars()
            .pages
            .borrow()
            .values()
            .filter_map(|p| unsafe { p.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()))
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .filter_map(|u| ::url::Url::parse(&u).ok()?.host_str().map(str::to_string))
            .filter(|h| !listed.iter().any(|k| k.matches_host(h)))
            .collect();
        s.add.removeAllItems();
        s.add.addItemWithTitle(&NSString::from_str("Add Site"));
        s.add.addItemWithTitle(&NSString::from_str("Type an Address"));
        if let Some(item) = s.add.lastItem() {
            mark_item(&item, TYPE_AN_ADDRESS);
        }
        if let Some(menu) = s.add.menu() {
            menu.setAutoenablesItems(false);
            if !open.is_empty() {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                let header = NSMenuItem::new(mtm);
                header.setTitle(&NSString::from_str("Currently Open Sites"));
                header.setEnabled(false);
                menu.addItem(&header);
                for host in &open {
                    s.add.addItemWithTitle(&NSString::from_str(host));
                    if let Some(item) = s.add.lastItem() {
                        mark_item(&item, &format!("host:{host}"));
                    }
                }
            }
        }
        drop(sheet);
        self.refresh_keep_active_detail();
    }

    /// The Tabs pane's line under "Always keep these sites active".
    pub(crate) fn refresh_keep_active_detail(&self) {
        let n = self.ivars().settings.borrow().keep_active_sites.len();
        if let Some(v) = self.ivars().settings_ui.views.borrow().as_ref() {
            v.keep_active_detail.setStringValue(&NSString::from_str(&detail(n)));
        }
    }

    /// The address being typed goes into the list before the rows are drawn again.
    fn commit_keep_active_typing(&self) {
        let window = self.ivars().settings_ui.sites.borrow().as_ref().map(|s| s.window.clone());
        if let Some(window) = window {
            window.makeFirstResponder(None);
        }
    }

    /// Add Site's menu: a new row to type into, or a site open now.
    pub(crate) fn keep_active_add(&self, sender: &NSPopUpButton) {
        self.commit_keep_active_typing();
        let Some(item) = sender.selectedItem() else { return };
        let Some(mark) = mark_of(&item) else { return };
        let focus = if mark == TYPE_AN_ADDRESS {
            let site = KeepActiveSite::new("", true);
            let id = site.id;
            self.ivars().settings.borrow_mut().keep_active_sites.push(site);
            Some(id)
        } else if let Some(host) = mark.strip_prefix("host:") {
            self.ivars().settings.borrow_mut().add_keep_active_site(host, true);
            None
        } else {
            return;
        };
        self.save_settings();
        self.refresh_keep_active_sites();
        let Some(id) = focus else { return };
        // The new row's field takes the typing.
        let sheet = self.ivars().settings_ui.sites.borrow();
        let Some(s) = sheet.as_ref() else { return };
        let field = s.list.subviews().to_vec().into_iter().find(|v| {
            v.downcast_ref::<NSTextField>().is_some_and(|f| f.isEditable() && mark_of(f).is_some_and(|m| m == id.to_string()))
        });
        if let Some(field) = field {
            s.window.makeFirstResponder(Some(&field));
            let height = s.list.frame().size.height;
            s.list.scrollPoint(objc2_foundation::NSPoint::new(0.0, height));
        }
    }

    /// A row's address, typed.
    pub(crate) fn keep_active_host(&self, sender: &NSTextField) {
        let Some(id) = marked_id(sender) else { return };
        let text = sender.stringValue().to_string();
        let changed = {
            let mut s = self.ivars().settings.borrow_mut();
            match s.keep_active_sites.iter_mut().find(|k| k.id == id) {
                Some(site) if site.host != text => {
                    site.host = text;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.save_settings();
        }
    }

    /// A row's scope: the site and its subdomains, or that address only.
    pub(crate) fn keep_active_scope(&self, sender: &NSPopUpButton) {
        let Some(id) = marked_id(sender) else { return };
        let subdomains = sender.indexOfSelectedItem() == 0;
        {
            let mut s = self.ivars().settings.borrow_mut();
            let Some(site) = s.keep_active_sites.iter_mut().find(|k| k.id == id) else { return };
            // What was typed (`*.`, `.`) gives way to the switch.
            if let Some((host, _)) = KeepActiveSite::parse(&site.host) {
                site.host = host;
            }
            site.includes_subdomains = subdomains;
        }
        self.save_settings();
    }

    pub(crate) fn keep_active_remove(&self, sender: &AnyObject) {
        let Some(id) = marked_id(sender) else { return };
        self.commit_keep_active_typing();
        self.ivars().settings.borrow_mut().keep_active_sites.retain(|k| k.id != id);
        self.save_settings();
        self.refresh_keep_active_sites();
    }

    /// Done (or Esc): the typing in hand is kept, the list tidied, and the sheet closed.
    pub(crate) fn keep_active_done(&self) {
        self.commit_keep_active_typing();
        let Some(s) = self.ivars().settings_ui.sites.borrow_mut().take() else { return };
        self.ivars().settings.borrow_mut().tidy_keep_active_sites();
        self.save_settings();
        self.refresh_keep_active_detail();
        if let Some(parent) = s.window.sheetParent() {
            parent.endSheet(&s.window);
        }
        s.window.orderOut(None);
    }
}
