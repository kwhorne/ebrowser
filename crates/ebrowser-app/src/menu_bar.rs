//! Keep ebrowser in the menu bar (Settings ▸ Advanced): a status item while the setting is on,
//! whose menu opens the window, a Little Window or Settings, and quits. ⌘Q then closes the Little
//! Windows and Settings, puts the window away and leaves the Dock; the window comes back from the
//! item, the Dock or a link opened from another app (Cra's MenuBarItem and stayInMenuBar).

use std::cell::{Cell, RefCell};

use ebrowser_core::menu_bar::{QuitOutcome, QuitSource, outcome};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, msg_send, sel};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength};
use objc2_foundation::NSString;

use crate::AppDelegate;

#[derive(Default)]
pub(crate) struct MenuBarState {
    item: RefCell<Option<Retained<NSStatusItem>>>,
    /// The windows are put away; ebrowser lives in the menu bar.
    pub(crate) away: Cell<bool>,
    /// The item's Quit: this quit quits.
    quitting: Cell<bool>,
}

impl AppDelegate {
    /// The item there while the setting is on, gone when it's off (and the window back, or
    /// nothing of ebrowser would be left to click).
    pub(crate) fn update_menu_bar_item(&self) {
        let mtm = self.mtm();
        let on = self.ivars().settings.borrow().keep_in_menu_bar;
        let state = &self.ivars().menu_bar;
        if on && state.item.borrow().is_none() {
            let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
            if let Some(button) = item.button(mtm) {
                if let Some(image) = crate::ui::symbol("globe") {
                    image.setTemplate(true);
                    button.setImage(Some(&image));
                }
                button.setToolTip(Some(&NSString::from_str("ebrowser")));
                objc2_app_kit::NSAccessibility::setAccessibilityLabel(&*button, Some(&NSString::from_str("ebrowser")));
            }
            let menu = NSMenu::new(mtm);
            let add = |title: &str, action| {
                let i = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), Some(action), &NSString::new()) };
                unsafe { i.setTarget(Some(self)) };
                menu.addItem(&i);
            };
            add("Open ebrowser", sel!(showMainWindow:));
            add("New Little Window", sel!(newLittleWindow:));
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            add("Settings…", sel!(showSettings:));
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            add("Quit ebrowser", sel!(quitFromMenuBar:));
            item.setMenu(Some(&menu));
            *state.item.borrow_mut() = Some(item);
        } else if !on {
            if let Some(item) = state.item.borrow_mut().take() {
                NSStatusBar::systemStatusBar().removeStatusItem(&item);
            }
            if state.away.get() {
                self.come_back_from_menu_bar();
            }
        }
    }

    /// The item's Quit: ebrowser quits for real.
    pub(crate) fn quit_from_menu_bar(&self) {
        self.ivars().menu_bar.quitting.set(true);
        NSApplication::sharedApplication(self.mtm()).terminate(None);
    }

    /// A quit: Quit, or the windows put away with ebrowser left in the menu bar.
    pub(crate) fn quit_outcome(&self) -> QuitOutcome {
        let source = if self.ivars().menu_bar.quitting.get() {
            QuitSource::MenuBarItem
        } else if from_another_app() {
            QuitSource::AppleEvent
        } else {
            QuitSource::AppMenu
        };
        outcome(self.ivars().settings.borrow().keep_in_menu_bar && self.ivars().menu_bar.item.borrow().is_some(), source)
    }

    /// ⌘Q with the setting on: the Little Windows and Settings close, the window goes away and
    /// ebrowser leaves the Dock; what it keeps is written now.
    pub(crate) fn stay_in_menu_bar(&self) {
        let mtm = self.mtm();
        let app = NSApplication::sharedApplication(mtm);
        let main = self.ivars().window.borrow().clone();
        for w in app.windows().iter() {
            if main.as_deref() != Some(&*w) && w.isVisible() {
                w.performClose(None);
            }
        }
        if let Some(window) = main {
            window.orderOut(None);
        }
        self.save();
        self.save_windows();
        self.ivars().menu_bar.away.set(true);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    }

    /// The window back from the menu bar, with ebrowser in the Dock again.
    pub(crate) fn come_back_from_menu_bar(&self) {
        if !self.ivars().menu_bar.away.replace(false) {
            return;
        }
        let app = NSApplication::sharedApplication(self.mtm());
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
    }
}

/// The quit came as an Apple event from another app (a logout, a restart).
fn from_another_app() -> bool {
    let manager = objc2_foundation::NSAppleEventManager::sharedAppleEventManager();
    let Some(event) = manager.currentAppleEvent() else { return false };
    // kCoreEventClass 'aevt', kAEQuitApplication 'quit'.
    let four = |s: &[u8; 4]| u32::from_be_bytes(*s);
    // AEEventClass and AEEventID are FourCharCodes; their getters aren't in the bindings' features.
    let class: u32 = unsafe { msg_send![&*event, eventClass] };
    let id: u32 = unsafe { msg_send![&*event, eventID] };
    class == four(b"aevt") && id == four(b"quit")
}

