//! The sidebar's title row (Cra's sidebar header with the toolbar hidden, after Arc): the window's
//! buttons, the sidebar toggle, and ← → ↻ at the right end; below 212 pt, ← → and ••• (Reload,
//! Toggle Sidebar). In full screen the window's buttons are gone and the toggle takes their place.

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::{NSAccessibility, NSButton, NSImageSymbolConfiguration, NSMenu, NSMenuItem, NSView, NSWindowButton};
use objc2_foundation::{NSPoint, NSString};

use ebrowser_core::palette::SidebarPalette;
use ebrowser_core::sidebar_header::{self, TOGGLE_SIZE};

use crate::AppDelegate;
use crate::ui::{self, rect};

#[derive(Default)]
pub struct HeaderIvars {
    /// Toggle, ←, →, ↻, •••.
    buttons: RefCell<Vec<Retained<NSButton>>>,
    /// The window's buttons as last seen in the window, in the sidebar's flipped coordinates: the
    /// row's centre and the last button's right edge. Full screen takes them into a title bar
    /// window of their own, so they are measured while the window is a window.
    lights: Cell<Option<(f64, f64)>>,
}

const TOGGLE: usize = 0;
const BACK: usize = 1;
const FORWARD: usize = 2;
const RELOAD: usize = 3;
const MORE: usize = 4;

/// Arc's 15.5 pt glyphs in the row.
const GLYPH_SIZE: f64 = 15.5;
/// Before the window has measured its buttons.
const ROW_CENTER: f64 = 19.0;
const LIGHTS_END: f64 = 75.0;

impl AppDelegate {
    /// The row's buttons, made once with the sidebar.
    pub(crate) fn build_sidebar_header(&self, sidebar: &NSView) {
        let mtm = self.mtm();
        let parts: [(&str, &str, objc2::runtime::Sel); 5] = [
            ("sidebar.left", "Hide Sidebar (⌘S)", sel!(hideOrShowSidebar:)),
            ("arrow.left", "Go Back (⌘[)", sel!(goBack:)),
            ("arrow.right", "Go Forward (⌘])", sel!(goForward:)),
            ("arrow.clockwise", "Reload (⌘R)", sel!(reloadPage:)),
            ("ellipsis", "More options", sel!(sidebarMore:)),
        ];
        let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(GLYPH_SIZE, unsafe { objc2_app_kit::NSFontWeightRegular });
        let mut buttons = Vec::new();
        for (symbol, help, action) in parts {
            let Some(image) = ui::symbol(symbol).and_then(|i| i.imageWithSymbolConfiguration(&config)) else { continue };
            let button = unsafe { NSButton::buttonWithImage_target_action(&image, Some(self.as_any()), Some(action), mtm) };
            button.setBordered(false);
            button.setToolTip(Some(&NSString::from_str(help)));
            button.setAccessibilityLabel(Some(&NSString::from_str(help.split(" (").next().unwrap_or(help))));
            sidebar.addSubview(&button);
            buttons.push(button);
        }
        *self.ivars().header.buttons.borrow_mut() = buttons;
    }

    /// Where the window's buttons are, in the sidebar: measured while they are in the window.
    fn header_lights(&self) -> (f64, f64) {
        let header = &self.ivars().header;
        let window = self.ivars().window.borrow().clone();
        let sidebar = self.ivars().sidebar.borrow().clone();
        if let (Some(window), Some(sidebar)) = (window, sidebar)
            && !self.full_screen()
            && let (Some(close), Some(zoom)) =
                (window.standardWindowButton(NSWindowButton::CloseButton), window.standardWindowButton(NSWindowButton::ZoomButton))
            && close.window().as_deref() == Some(&*window)
            && let (Some(close_parent), Some(zoom_parent), Some(content)) = (unsafe { close.superview() }, unsafe { zoom.superview() }, window.contentView())
        {
            let c = close_parent.convertRect_toView(close.frame(), None);
            let z = zoom_parent.convertRect_toView(zoom.frame(), None);
            let height = content.bounds().size.height;
            let center = height - (c.origin.y + c.size.height / 2.0);
            let end = z.origin.x + z.size.width - sidebar.frame().origin.x;
            if c.size.height > 0.0 {
                header.lights.set(Some((center, end)));
            }
        }
        header.lights.get().unwrap_or((ROW_CENTER, LIGHTS_END))
    }

    /// Lays the row out for the sidebar's width, and for full screen.
    pub(crate) fn layout_sidebar_header(&self) {
        let Some(sidebar) = self.ivars().sidebar.borrow().clone() else { return };
        let buttons = self.ivars().header.buttons.borrow();
        if buttons.len() != 5 {
            return;
        }
        let width = sidebar.frame().size.width;
        let (center, lights_end) = self.header_lights();
        let narrow = sidebar_header::is_narrow(width);
        let nav = sidebar_header::nav_buttons(width);
        let place = |b: &NSButton, x: f64, size: f64| b.setFrame(rect(x, center - size / 2.0, size, size));
        let toggle_x = sidebar_header::toggle_x(width, sidebar_header::after_lights(self.full_screen(), lights_end));
        place(&buttons[TOGGLE], toggle_x, TOGGLE_SIZE);
        place(&buttons[BACK], nav[0].0, nav[0].1);
        place(&buttons[FORWARD], nav[1].0, nav[1].1);
        place(&buttons[RELOAD], nav[2].0, nav[2].1);
        place(&buttons[MORE], nav[2].0, nav[2].1);
        // With the toolbar shown, ← → ↻ and the address are the toolbar's: the row keeps the toggle.
        let toolbar = self.toolbar_shown();
        buttons[TOGGLE].setHidden(narrow && !toolbar);
        buttons[BACK].setHidden(toolbar);
        buttons[FORWARD].setHidden(toolbar);
        buttons[RELOAD].setHidden(narrow || toolbar);
        buttons[MORE].setHidden(!narrow || toolbar);
        drop(buttons);
        self.layout_sidebar_top(&sidebar, toolbar);
    }

    /// The address field under the row, or the list in its place while the toolbar shows.
    fn layout_sidebar_top(&self, sidebar: &NSView, toolbar: bool) {
        // The Library covers the field: laying the sidebar out again (hiding it, bringing it out)
        // must not show the field over the Library's tabs.
        let covered = toolbar || self.library_page().is_some();
        if let Some(b) = self.ivars().address_box.borrow().as_ref() {
            b.setHidden(covered);
        }
        if let Some(a) = self.ivars().address.borrow().as_ref() {
            a.setHidden(covered);
        }
        if let Some(scroll) = self.ivars().sidebar_scroll.borrow().as_ref() {
            let top = crate::TITLEBAR_INSET + if toolbar { 0.0 } else { crate::ADDRESS_ROW };
            let height = sidebar.frame().size.height;
            let mut f = scroll.frame();
            f.origin.y = top;
            f.size.height = (height - top - crate::DOCK_HEIGHT - 12.0).max(0.0);
            scroll.setFrame(f);
        }
    }

    /// The row's colours, the toggle's words, and whether the page can go back or forward.
    pub(crate) fn refresh_sidebar_header(&self, p: &SidebarPalette) {
        let buttons = self.ivars().header.buttons.borrow();
        if buttons.len() != 5 {
            return;
        }
        let page = self.active_page();
        let back = page.as_ref().is_some_and(|p| unsafe { p.canGoBack() });
        let forward = page.as_ref().is_some_and(|p| unsafe { p.canGoForward() });
        let enabled = [true, back, forward, page.is_some(), true];
        for (button, on) in buttons.iter().zip(enabled) {
            button.setEnabled(on);
            button.setContentTintColor(Some(&ui::ns_color(if on { p.text_secondary } else { p.text_tertiary })));
        }
        let help = if self.sidebar_visible() { "Hide Sidebar (⌘S)" } else { "Show Sidebar (⌘S)" };
        buttons[TOGGLE].setToolTip(Some(&NSString::from_str(help)));
        buttons[TOGGLE].setAccessibilityLabel(Some(&NSString::from_str(help.split(" (").next().unwrap_or(help))));
    }

    /// ••• in a narrow row: Reload and Toggle Sidebar, as in Arc.
    pub(crate) fn show_sidebar_more(&self, sender: &AnyObject) {
        let mtm = self.mtm();
        let Some(button) = sender.downcast_ref::<NSButton>() else { return };
        let menu = NSMenu::new(mtm);
        let toggle = if self.sidebar_visible() { "Hide Sidebar" } else { "Show Sidebar" };
        for (title, action, key) in [("Reload", sel!(reloadPage:), "r"), (toggle, sel!(hideOrShowSidebar:), "s")] {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), Some(action), &NSString::from_str(key))
            };
            unsafe { item.setTarget(Some(self.as_any())) };
            menu.addItem(&item);
        }
        let below = NSPoint::new(0.0, button.bounds().size.height + 4.0);
        menu.popUpMenuPositioningItem_atLocation_inView(None, below, Some(button));
    }
}
