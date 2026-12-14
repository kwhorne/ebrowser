//! Settings ▸ Links ▸ Air Traffic Control… (Cra's AirTrafficControlView, Arc 1.170): a sheet on
//! Settings with "New Route" over the routes, each two lines ("🔗 URL [Contains] [text] ⊖" and
//! "↳ Open in [space]"), and "Default" below. A Little Window destination gets a second popup that
//! names its space (Cra #258). Routes are checked in order; the first match wins.

use ebrowser_core::Id;
use ebrowser_core::settings::{LinkDestination, LinkMatchStyle, LinkRoute};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSButton, NSColor, NSFont, NSMenuItem, NSPopUpButton, NSScrollView, NSTextField, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::NSString;

use crate::AppDelegate;
use crate::ui::{FlippedView, label, mark_control, mark_item, mark_of, rect, symbol};

const WIDTH: f64 = 508.0;
const HEIGHT: f64 = 440.0;
const SIDE: f64 = 24.0;
/// The mark of the Default row's popups.
const DEFAULT: &str = "default";

pub struct RoutesSheet {
    window: Retained<NSWindow>,
    list: Retained<FlippedView>,
    scroll: Retained<NSScrollView>,
    empty: Retained<NSTextField>,
    default_row: Retained<FlippedView>,
}

/// A destination menu item's mark.
fn destination_mark(d: LinkDestination) -> String {
    match d {
        LinkDestination::MostRecentSpace => "recent".into(),
        LinkDestination::Space(id) => format!("space:{id}"),
        LinkDestination::LittleWindow { .. } => "little".into(),
    }
}

impl AppDelegate {
    /// Air Traffic Control…: the sheet on the Settings window.
    pub(crate) fn show_air_traffic_control(&self) {
        let Some(parent) = self.ivars().settings_ui.views.borrow().as_ref().map(|v| v.window.clone()) else { return };
        if self.ivars().settings_ui.routes.borrow().is_some() {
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

        let title = label(mtm, "Air Traffic Control", &NSFont::boldSystemFontOfSize(13.0), &NSColor::labelColor());
        title.setFrame(rect(SIDE, 30.0, 200.0, 18.0));
        content.addSubview(&title);
        let add = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("New Route"), Some(target), Some(sel!(routeAdd:)), mtm) };
        add.setFrame(rect(WIDTH - SIDE - 196.0, 24.0, 110.0, 28.0));
        content.addSubview(&add);
        let done = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str("Done"), Some(target), Some(sel!(routesDone:)), mtm) };
        done.setFrame(rect(WIDTH - SIDE - 80.0, 24.0, 80.0, 28.0));
        done.setKeyEquivalent(&NSString::from_str("\u{1b}"));
        content.addSubview(&done);

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(SIDE, 68.0, WIDTH - 2.0 * SIDE, 270.0));
        scroll.setHasVerticalScroller(true);
        scroll.setBorderType(objc2_app_kit::NSBorderType::BezelBorder);
        let list = FlippedView::new(mtm, rect(0.0, 0.0, WIDTH - 2.0 * SIDE - 4.0, 10.0));
        scroll.setDocumentView(Some(&list));
        content.addSubview(&scroll);
        let empty = NSTextField::wrappingLabelWithString(
            &NSString::from_str("Add a route to open matching links from other apps in a chosen space."),
            mtm,
        );
        empty.setFont(Some(&NSFont::systemFontOfSize(12.0)));
        empty.setTextColor(Some(&NSColor::secondaryLabelColor()));
        empty.setAlignment(objc2_app_kit::NSTextAlignment::Center);
        empty.setFrame(rect((WIDTH - 300.0) / 2.0, 68.0 + 115.0, 300.0, 34.0));
        content.addSubview(&empty);

        let default_row = FlippedView::new(mtm, rect(SIDE, 350.0, WIDTH - 2.0 * SIDE, 80.0));
        content.addSubview(&default_row);

        *self.ivars().settings_ui.routes.borrow_mut() = Some(RoutesSheet { window: window.clone(), list, scroll, empty, default_row });
        self.refresh_routes();
        parent.beginSheet_completionHandler(&window, None);
        // Arc opens it with nothing focused.
        window.makeFirstResponder(None);
    }

    /// Arc's destination menu, `mark` on the popup: an "Open in Space" header over Most Recent
    /// Space and every space, then Little Window. With a Little Window, a second popup below
    /// names its space. Returns how tall they are.
    fn destination_popups(&self, into: &FlippedView, x: f64, y: f64, mark: &str, now: LinkDestination) -> f64 {
        let mtm = self.mtm();
        let target = self.as_any();
        let spaces: Vec<(Id, String)> =
            self.with_doc(|d| d.ordered_spaces().into_iter().map(|s| (s.id, format!("{} {}", s.emoji, s.title).trim().to_string())).collect());
        let known = |id: Option<Id>| id.filter(|id| spaces.iter().any(|(s, _)| s == id));
        let header = |popup: &NSPopUpButton, title: &str| {
            if let Some(menu) = popup.menu() {
                menu.setAutoenablesItems(false);
                let h = NSMenuItem::new(mtm);
                h.setTitle(&NSString::from_str(title));
                h.setEnabled(false);
                menu.addItem(&h);
            }
        };
        let popup = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), rect(x, y, 180.0, 26.0), false);
        popup.removeAllItems();
        header(&popup, "Open in Space");
        let mut items: Vec<LinkDestination> = vec![LinkDestination::MostRecentSpace];
        items.extend(spaces.iter().map(|(id, _)| LinkDestination::Space(*id)));
        for (i, d) in items.iter().enumerate() {
            let title = if i == 0 { "Most Recent Space".to_string() } else { spaces[i - 1].1.clone() };
            popup.addItemWithTitle(&NSString::from_str(&title));
            if let Some(item) = popup.lastItem() {
                mark_item(&item, &destination_mark(*d));
            }
        }
        if let Some(menu) = popup.menu() {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }
        popup.addItemWithTitle(&NSString::from_str("Little Window"));
        if let Some(item) = popup.lastItem() {
            mark_item(&item, "little");
        }
        // A route to a space that's gone shows as the most recent space, where it opens.
        let shown = match now {
            LinkDestination::Space(id) if known(Some(id)).is_none() => LinkDestination::MostRecentSpace,
            other => other,
        };
        if let Some(i) = popup.itemArray().iter().position(|it| mark_of(&it).as_deref() == Some(destination_mark(shown).as_str())) {
            popup.selectItemAtIndex(i as isize);
        }
        unsafe {
            popup.setTarget(Some(target));
            popup.setAction(Some(sel!(routeDestination:)));
        }
        mark_control(&popup, mark);
        into.addSubview(&popup);
        let LinkDestination::LittleWindow { space } = now else { return 26.0 };
        let little = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), rect(x, y + 30.0, 180.0, 26.0), false);
        little.removeAllItems();
        header(&little, "Little Window in");
        little.addItemWithTitle(&NSString::from_str("Most Recent Space"));
        if let Some(item) = little.lastItem() {
            mark_item(&item, "lspace:");
        }
        for (id, title) in &spaces {
            little.addItemWithTitle(&NSString::from_str(title));
            if let Some(item) = little.lastItem() {
                mark_item(&item, &format!("lspace:{id}"));
            }
        }
        let want = format!("lspace:{}", known(space).map(|s| s.to_string()).unwrap_or_default());
        if let Some(i) = little.itemArray().iter().position(|it| mark_of(&it).as_deref() == Some(want.as_str())) {
            little.selectItemAtIndex(i as isize);
        }
        little.setToolTip(Some(&NSString::from_str("The space the Little Window opens in: the page loads with its sign-ins, and ⌘O moves it there")));
        unsafe {
            little.setTarget(Some(target));
            little.setAction(Some(sel!(routeLittleSpace:)));
        }
        mark_control(&little, mark);
        into.addSubview(&little);
        56.0
    }

    /// The routes and the Default row, as they are now.
    pub(crate) fn refresh_routes(&self) {
        let mtm = self.mtm();
        let target = self.as_any();
        let (routes, default) = {
            let s = self.ivars().settings.borrow();
            (s.link_routes.clone(), s.default_link_destination)
        };
        let (list, scroll, empty, default_row) = {
            let sheet = self.ivars().settings_ui.routes.borrow();
            let Some(s) = sheet.as_ref() else { return };
            (s.list.clone(), s.scroll.clone(), s.empty.clone(), s.default_row.clone())
        };
        for v in list.subviews().to_vec() {
            v.removeFromSuperview();
        }
        let width = scroll.contentSize().width;
        let secondary = |text: &str, x: f64, y: f64, w: f64| {
            let l = label(mtm, text, &NSFont::systemFontOfSize(13.0), &NSColor::secondaryLabelColor());
            l.setFrame(rect(x, y, w, 18.0));
            l
        };
        let mut y = 14.0;
        for route in &routes {
            let mark = route.id.to_string();
            list.addSubview(&secondary("🔗 URL", 10.0, y + 4.0, 56.0));
            let style = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), rect(66.0, y, 120.0, 26.0), false);
            style.addItemWithTitle(&NSString::from_str("Contains"));
            style.addItemWithTitle(&NSString::from_str("Is equal to"));
            style.selectItemAtIndex(if route.match_style == LinkMatchStyle::Equals { 1 } else { 0 });
            unsafe {
                style.setTarget(Some(target));
                style.setAction(Some(sel!(routeStyle:)));
            }
            mark_control(&style, &mark);
            list.addSubview(&style);
            let field = NSTextField::textFieldWithString(&NSString::from_str(&route.text), mtm);
            field.setPlaceholderString(Some(&NSString::from_str("example.com")));
            field.setFrame(rect(192.0, y + 1.0, (width - 192.0 - 36.0).max(120.0), 24.0));
            unsafe {
                field.setTarget(Some(target));
                field.setAction(Some(sel!(routeText:)));
            }
            if let Some(cell) = field.cell() {
                cell.setSendsActionOnEndEditing(true);
            }
            mark_control(&field, &mark);
            list.addSubview(&field);
            if let Some(image) = symbol("minus.circle") {
                let remove = unsafe { NSButton::buttonWithImage_target_action(&image, Some(target), Some(sel!(routeRemove:)), mtm) };
                remove.setBordered(false);
                remove.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                remove.setToolTip(Some(&NSString::from_str("Remove")));
                remove.setFrame(rect(width - 30.0, y + 3.0, 20.0, 20.0));
                mark_control(&remove, &mark);
                list.addSubview(&remove);
            }
            list.addSubview(&secondary("↳ Open in", 66.0, y + 34.0, 80.0));
            let h = self.destination_popups(&list, 150.0, y + 30.0, &mark, route.destination);
            y += 30.0 + h + 20.0;
        }
        let height = (y + 6.0).max(scroll.contentSize().height);
        list.setFrame(rect(0.0, 0.0, width, height));
        empty.setHidden(!routes.is_empty());

        for v in default_row.subviews().to_vec() {
            v.removeFromSuperview();
        }
        let l = label(mtm, "Default", &NSFont::systemFontOfSize(13.0), &NSColor::labelColor());
        l.setFrame(rect(12.0, 4.0, 90.0, 18.0));
        default_row.addSubview(&l);
        self.destination_popups(&default_row, 150.0, 0.0, DEFAULT, default);
        let note = label(mtm, "Links that match no route open here.", &NSFont::systemFontOfSize(11.0), &NSColor::secondaryLabelColor());
        note.setFrame(rect(12.0, 26.0, 130.0, 30.0));
        note.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByWordWrapping);
        default_row.addSubview(&note);
    }

    /// The text being typed goes into its route before the rows are drawn again.
    fn commit_route_typing(&self) {
        let window = self.ivars().settings_ui.routes.borrow().as_ref().map(|s| s.window.clone());
        if let Some(window) = window {
            window.makeFirstResponder(None);
        }
    }

    /// Changes the route `mark` names, or the default for [`DEFAULT`]; saves when it changed.
    fn change_route(&self, mark: &str, change: impl FnOnce(&mut LinkRoute)) -> bool {
        let changed = {
            let mut s = self.ivars().settings.borrow_mut();
            let Some(route) = s.link_routes.iter_mut().find(|r| r.id.to_string() == mark) else { return false };
            let before = route.clone();
            change(route);
            *route != before
        };
        if changed {
            self.save_settings();
        }
        changed
    }

    /// New Route: Contains, empty, Most Recent Space at the bottom, its field taking the typing.
    pub(crate) fn route_add(&self) {
        self.commit_route_typing();
        let route = LinkRoute { id: Id::new(), match_style: LinkMatchStyle::Contains, text: String::new(), destination: LinkDestination::MostRecentSpace };
        let id = route.id.to_string();
        self.ivars().settings.borrow_mut().link_routes.push(route);
        self.save_settings();
        self.refresh_routes();
        let sheet = self.ivars().settings_ui.routes.borrow();
        let Some(s) = sheet.as_ref() else { return };
        let field = s.list.subviews().to_vec().into_iter().find(|v| {
            v.downcast_ref::<NSTextField>().is_some_and(|f| f.isEditable() && mark_of(f).is_some_and(|m| m == id))
        });
        if let Some(field) = field {
            s.window.makeFirstResponder(Some(&field));
            let height = s.list.frame().size.height;
            s.list.scrollPoint(objc2_foundation::NSPoint::new(0.0, height));
        }
    }

    pub(crate) fn route_text(&self, sender: &NSTextField) {
        let Some(mark) = mark_of(sender) else { return };
        let text = sender.stringValue().to_string();
        self.change_route(&mark, |r| r.text = text);
    }

    pub(crate) fn route_style(&self, sender: &NSPopUpButton) {
        let Some(mark) = mark_of(sender) else { return };
        let style = if sender.indexOfSelectedItem() == 1 { LinkMatchStyle::Equals } else { LinkMatchStyle::Contains };
        self.change_route(&mark, |r| r.match_style = style);
    }

    /// A route's or the default's destination. Choosing Little Window again keeps its space.
    pub(crate) fn route_destination(&self, sender: &NSPopUpButton) {
        let (Some(mark), Some(item)) = (mark_of(sender), sender.selectedItem()) else { return };
        let Some(chosen) = mark_of(&item) else { return };
        let pick = |now: LinkDestination| -> LinkDestination {
            match chosen.as_str() {
                "recent" => LinkDestination::MostRecentSpace,
                "little" if now.is_little_window() => now,
                "little" => LinkDestination::LITTLE_WINDOW_IN_USE,
                s => s.strip_prefix("space:").and_then(|id| id.parse().ok()).map_or(now, LinkDestination::Space),
            }
        };
        self.commit_route_typing();
        if mark == DEFAULT {
            let now = self.ivars().settings.borrow().default_link_destination;
            self.ivars().settings.borrow_mut().default_link_destination = pick(now);
            self.save_settings();
            self.refresh_links_from_apps();
        } else {
            self.change_route(&mark, |r| r.destination = pick(r.destination));
        }
        // A Little Window gains or loses its space popup.
        self.refresh_routes();
    }

    /// The space a Little Window destination opens in.
    pub(crate) fn route_little_space(&self, sender: &NSPopUpButton) {
        let (Some(mark), Some(item)) = (mark_of(sender), sender.selectedItem()) else { return };
        let Some(chosen) = mark_of(&item) else { return };
        let space: Option<Id> = chosen.strip_prefix("lspace:").and_then(|id| id.parse().ok());
        let d = LinkDestination::LittleWindow { space };
        if mark == DEFAULT {
            self.ivars().settings.borrow_mut().default_link_destination = d;
            self.save_settings();
        } else {
            self.change_route(&mark, |r| r.destination = d);
        }
    }

    pub(crate) fn route_remove(&self, sender: &AnyObject) {
        let Some(mark) = mark_of(sender) else { return };
        self.commit_route_typing();
        self.ivars().settings.borrow_mut().link_routes.retain(|r| r.id.to_string() != mark);
        self.save_settings();
        self.refresh_routes();
    }

    /// Done (or Esc): the typing in hand is kept and the sheet closed.
    pub(crate) fn routes_done(&self) {
        self.commit_route_typing();
        let Some(s) = self.ivars().settings_ui.routes.borrow_mut().take() else { return };
        if let Some(parent) = s.window.sheetParent() {
            parent.endSheet(&s.window);
        }
        s.window.orderOut(None);
        self.refresh_links_from_apps();
    }
}
