//! Tabs picked with ⌘/⇧-click in the sidebar, and what their menu does to all of them at once
//! (Cra's SidebarUIState.pick and PickedTabsMenu).

use crate::AppDelegate;
use ebrowser_core::archive::ArchiveReason;
use ebrowser_core::{Id, Timestamp};
use objc2::{sel, DefinedClass};
use objc2_app_kit::{NSMenu, NSMenuItem};
use objc2::rc::Retained;

impl AppDelegate {
    /// ⌘-click (`range` false) or ⇧-click on a tab row.
    pub(crate) fn pick_row(&self, id: Id, range: bool) {
        let order = self.listed_tabs();
        let open = self.ivars().selected.get();
        self.ivars().picks.borrow_mut().pick(id, range, &order, open);
        self.reload_sidebar();
    }

    /// Whether `id`'s row draws as picked: one of several picks.
    pub(crate) fn is_picked(&self, id: Id) -> bool {
        let picks = self.ivars().picks.borrow();
        picks.several() && picks.contains(id)
    }

    /// The tabs an action on `id`'s row acts on.
    pub(crate) fn picked_group(&self, id: Id) -> Vec<Id> {
        let order = self.listed_tabs();
        self.ivars().picks.borrow().group(id, &order)
    }

    /// The menu of a row among several picks, as Arc draws it (Cra's PickedTabsMenu): Copy Links,
    /// Share N Items…; Change Icon…, Mute; Open in Split View, Duplicate, Move to ▸, New Folder
    /// with N Items; Archive Tabs, Archive Tabs Below.
    pub(crate) fn picked_menu(&self, id: Id) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        let group = self.picked_group(id);
        let n = group.len();
        let mark = id.to_string();
        let target = self.as_any();
        let item = |menu: &NSMenu, title: &str, action| crate::ui::marked_item(mtm, menu, title, action, target, &mark);
        item(&menu, "Copy Links", sel!(copyPickedLinks:));
        item(&menu, &format!("Share {n} Items…"), sel!(sharePicked:));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        // Arc shows Change Icon… for picks, never enabled.
        item(&menu, "Change Icon…", sel!(copyPickedLinks:)).setEnabled(false);
        let (in_split, all_muted, in_today) = self.with_doc(|d| {
            let tabs: Vec<_> = group.iter().filter_map(|t| d.item(*t).and_then(|i| i.tab())).collect();
            (
                group.iter().any(|t| d.split_containing(*t).is_some()),
                !tabs.is_empty() && tabs.iter().all(|t| t.muted),
                matches!(d.root_container(id), Some(ebrowser_core::ContainerKind::Today { .. })),
            )
        });
        item(&menu, if all_muted { "Unmute" } else { "Mute" }, sel!(mutePicked:));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        // Only for picks that aren't in a split already (Cra's shows).
        if !in_split {
            let split = item(&menu, "Open in Split View", sel!(splitPicked:));
            split.setEnabled(n <= self.pane_limit());
        }
        item(&menu, "Duplicate", sel!(duplicatePicked:));
        let sub = crate::ui::submenu(mtm, &menu, "Move to");
        let (spaces, own) = self.with_doc(|d| {
            let spaces: Vec<(Id, String)> = d.ordered_spaces().iter().map(|s| (s.id, s.title.clone())).collect();
            (spaces, d.space_of_item(id))
        });
        for (space, title) in spaces {
            let row = crate::ui::marked_item(mtm, &sub, &title, sel!(movePickedToSpace:), target, &format!("{id} {space}"));
            if Some(space) == own {
                row.setState(objc2_app_kit::NSControlStateValueOn);
            }
        }
        item(&menu, &format!("New Folder with {n} Items"), sel!(newFolderWithPicks:));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        // Arc archives pinned picks too, without asking ("Archive Items" is for picks with an Easel).
        item(&menu, "Archive Tabs", sel!(archivePicked:));
        // Arc shows it for a row in Today, never enabled.
        if in_today {
            item(&menu, "Archive Tabs Below", sel!(archivePicked:)).setEnabled(false);
        }
        menu.setAutoenablesItems(false);
        menu
    }

    /// Copy Links: every pick's link, one per line (Cra #322).
    pub(crate) fn copy_picks(&self, id: Id) {
        let group = self.picked_group(id);
        let links: Vec<String> = self.with_doc(|d| {
            group.iter().filter_map(|t| d.item(*t).and_then(|i| i.tab())).map(|t| if t.url.is_empty() { t.saved_url.clone() } else { t.url.clone() }).filter(|u| !u.is_empty()).collect()
        });
        if !links.is_empty() {
            crate::ui::copy_text(&links.join("\n"));
        }
    }

    /// Mute or Unmute: every pick's page, and its tab remembers (Cra's setMuted).
    pub(crate) fn mute_picks(&self, id: Id) {
        let group = self.picked_group(id);
        let all_muted = self.with_doc(|d| group.iter().filter_map(|t| d.item(*t).and_then(|i| i.tab())).all(|t| t.muted));
        self.with_doc(|d| d.set_muted(&group, !all_muted));
        for t in &group {
            if let Some(page) = self.ivars().pages.borrow().get(t) {
                set_page_muted(page, !all_muted);
            }
        }
        self.save();
        self.reload_sidebar();
    }

    /// Duplicate: a copy of each pick after it; the picks end.
    pub(crate) fn duplicate_picks(&self, id: Id) {
        let group = self.picked_group(id);
        let Some(today) = self.ivars().space.get().and_then(|s| self.with_doc(|d| d.space(s).map(|s| s.today_container_id))) else { return };
        self.with_doc(|d| {
            for t in &group {
                d.duplicate_tab(*t, today);
            }
        });
        self.ivars().picks.borrow_mut().clear(None);
        self.save();
        self.reload_sidebar();
    }

    /// Share N Items…: macOS's share menu with every pick's link, at the pointer.
    pub(crate) fn share_picks(&self, id: Id) {
        let group = self.picked_group(id);
        let links: Vec<String> = self.with_doc(|d| {
            group.iter().filter_map(|t| d.item(*t).and_then(|i| i.tab())).map(|t| if t.url.is_empty() { t.saved_url.clone() } else { t.url.clone() }).filter(|u| u.starts_with("http")).collect()
        });
        let urls: Vec<Retained<objc2_foundation::NSURL>> = links.iter().filter_map(|u| objc2_foundation::NSURL::URLWithString(&objc2_foundation::NSString::from_str(u))).collect();
        let Some(list) = self.ivars().sidebar_list.borrow().clone() else { return };
        let Some(window) = list.window() else { return };
        if urls.is_empty() {
            return;
        }
        let items: Vec<Retained<objc2::runtime::AnyObject>> = urls.into_iter().map(|u| u.into_super().into()).collect();
        let array = objc2_foundation::NSArray::from_retained_slice(&items);
        let picker = unsafe { objc2_app_kit::NSSharingServicePicker::initWithItems(<objc2_app_kit::NSSharingServicePicker as objc2::AllocAnyThread>::alloc(), &array) };
        let at = list.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
        picker.showRelativeToRect_ofView_preferredEdge(objc2_foundation::NSRect::new(at, objc2_foundation::NSSize::new(1.0, 1.0)), &list, objc2_foundation::NSRectEdge::MaxX);
    }

    /// Open in Split View: the picks become one split, shown; the picks end (#386).
    pub(crate) fn split_picks(&self, id: Id) {
        let group = self.picked_group(id);
        if group.len() < 2 {
            return;
        }
        let limit = self.pane_limit();
        let made = self.with_doc(|d| d.create_split(&group, Some(group[0]), false, limit, Timestamp::now()));
        self.ivars().picks.borrow_mut().clear(None);
        if made.is_some() {
            self.save();
            self.select(group[0]);
        } else {
            self.reload_sidebar();
        }
    }

    /// Move to ▸ a space: the picks go to the top of its Today, in their order.
    pub(crate) fn move_picks_to_space(&self, id: Id, space: Id) {
        let group = self.picked_group(id);
        let selected = self.ivars().selected.get();
        if !self.with_doc(|d| d.move_picks_to_space(&group, space)) {
            return;
        }
        self.ivars().picks.borrow_mut().clear(None);
        self.save();
        if let Some(window) = self.ivars().window_id.get()
            && let Some(w) = self.ivars().prefs.borrow_mut().window_mut(window) {
                w.selected_tab_per_space.retain(|s, t| *s == space || !group.contains(t));
            }
        // The tab shown goes with them, and the window to their space.
        match selected.filter(|s| group.contains(s)) {
            Some(tab) => self.select(tab),
            None => self.reload_sidebar(),
        }
        self.save_windows();
    }

    /// New Folder with N Items: the picks in a new folder at the top of Pinned.
    pub(crate) fn folder_picks(&self, id: Id) {
        let group = self.picked_group(id);
        let cards = self.ivars().settings.borrow().folder_cards;
        let made = self.with_doc(|d| d.create_folder_with_picks(&group, "New Folder", cards));
        self.ivars().picks.borrow_mut().clear(None);
        if made.is_some() {
            self.with_doc(|d| self.ivars().prefs.borrow_mut().peek_open_tabs(d, &group));
            self.save();
            self.save_windows();
        }
        self.reload_sidebar();
    }

    /// Archive Tabs: every pick goes to the Archive (a pinned one too, as Arc does); the tab
    /// shown goes last, so the window moves on once, past them all.
    pub(crate) fn archive_picks(&self, id: Id) {
        let group = self.picked_group(id);
        self.ivars().picks.borrow_mut().clear(None);
        let shown = self.ivars().selected.get().filter(|s| group.contains(s));
        let others: Vec<Id> = group.iter().copied().filter(|t| Some(*t) != shown).collect();
        let now = Timestamp::now();
        {
            let mut archive = self.ivars().archive.borrow_mut();
            self.with_doc(|d| {
                for t in &others {
                    d.archive_tab(&mut archive, *t, ArchiveReason::Manual, now);
                }
            });
        }
        self.forget_pages(&others);
        if let Some(s) = shown {
            let pinned = self.with_doc(|d| d.is_pinned(s));
            self.close(s);
            if pinned {
                let mut archive = self.ivars().archive.borrow_mut();
                self.with_doc(|d| d.archive_tab(&mut archive, s, ArchiveReason::Manual, now));
                drop(archive);
                self.forget_pages(&[s]);
            }
        }
        self.save();
        self.save_archive();
        self.reload_sidebar();
    }
}

/// A page's sound off or on: WebKit's own page mute (no public API on macOS), when it has it.
pub(crate) fn set_page_muted(page: &objc2_web_kit::WKWebView, muted: bool) {
    let sel = sel!(_setPageMuted:);
    let responds: bool = unsafe { objc2::msg_send![page, respondsToSelector: sel] };
    if responds {
        // _WKMediaAudioMuted is 1.
        let state: usize = if muted { 1 } else { 0 };
        let _: () = unsafe { objc2::msg_send![page, _setPageMuted: state] };
    }
}
