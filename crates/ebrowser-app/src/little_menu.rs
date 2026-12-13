//! A Little Window's "Open in" menu, as Arc's LittleBrowserMoveMenu (Cra's LittleSpacesPopup): a
//! panel hung from the window's top-right corner with "Search Spaces…" and a ∧ over one row per
//! space, each a tile in the space's colour with its icon (its picture, SF Symbol or emoji) and the space's name. The space "Open in"
//! names leads, highlighted; typing keeps the spaces whose names hold it; ↑ ↓ move, Return or a
//! click moves the page there, Esc, the ∧ or a click elsewhere closes it.

use std::cell::RefCell;

use ebrowser_core::Id;
use ebrowser_core::peek::Rect;
use ebrowser_core::toolbar::little_strip::{TILE_EMOJI_SIZE, TILE_RADIUS, TILE_SIZE, TITLE_SIZE, menu_order, tile_fill};
use ebrowser_core::toolbar::move_menu::{self, HEADER_HEIGHT, ROW_HEIGHT, TEXT_X, TILE_X, Tones};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSFont, NSImageView, NSPanel, NSScrollView, NSScroller, NSScrollerStyle, NSTextField,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::{NSObjectProtocol, NSPoint, NSRect, NSString};

use crate::AppDelegate;
use crate::ui::{self, FlippedView, rect};

/// The menu while it is open.
pub(crate) struct SpacesMenu {
    panel: Retained<SpacesPanel>,
    field: Retained<NSTextField>,
    scroll: Retained<NSScrollView>,
    list: Retained<FlippedView>,
    empty: Retained<NSTextField>,
    /// The ∧ that closes it, in the menu's coordinates (top-down).
    close: NSRect,
    rows: Vec<Retained<FlippedView>>,
    /// The spaces in the rows, and all of them in the menu's order with their names.
    shown: Vec<Id>,
    spaces: Vec<ebrowser_core::sidebar::Space>,
    selected: usize,
    /// The Little Window it hangs from.
    window: Retained<NSWindow>,
    tones: Tones,
    opened_dark: bool,
}

#[derive(Default)]
pub(crate) struct MenuIvars {
    pub(crate) menu: RefCell<Option<SpacesMenu>>,
}

define_class!(
    /// The menu's window: borderless, it takes the keys for its search field but never activates
    /// the app or becomes the main window.
    #[unsafe(super(NSPanel, NSWindow, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBSpacesPanel"]
    pub(crate) struct SpacesPanel;

    impl SpacesPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }
    }
);

impl SpacesPanel {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        unsafe {
            msg_send![super(this), initWithContentRect: frame, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false]
        }
    }
}

define_class!(
    /// The menu's face. The rows only draw: clicks, the pointer and the wheel over the list land
    /// here and go to the app.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBSpacesMenuView"]
    pub(crate) struct SpacesMenuView;

    impl SpacesMenuView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let hit: *mut NSView = unsafe { msg_send![super(self), hitTest: point] };
            // SAFETY: hitTest: returns a view in this one's tree, or nil.
            let Some(view) = (unsafe { hit.as_ref() }) else { return hit };
            if view.isKindOfClass(NSScroller::class()) {
                return hit;
            }
            let in_list = self.subviews().iter().any(|s| s.isKindOfClass(NSScrollView::class()) && view.isDescendantOf(&s));
            if in_list { self as *const Self as *mut NSView } else { hit }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {}

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let p = self.convertPoint_fromView(event.locationInWindow(), None);
            if let Some(app) = crate::little::app_delegate(self.mtm()) {
                app.little_menu_clicked(p);
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let p = self.convertPoint_fromView(event.locationInWindow(), None);
            if let Some(app) = crate::little::app_delegate(self.mtm()) {
                app.little_menu_hovered(p);
            }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let p = self.convertPoint_fromView(event.locationInWindow(), None);
            let scroll = self.subviews().iter().find(|s| s.isKindOfClass(NSScrollView::class()));
            if let Some(scroll) = scroll
                && inside(p, scroll.frame())
            {
                scroll.scrollWheel(event);
            }
        }
    }
);

impl SpacesMenuView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        let options = NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
        let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, options, Some(&view as &AnyObject), None) };
        view.addTrackingArea(&area);
        view
    }
}

fn inside(p: NSPoint, r: NSRect) -> bool {
    p.x >= r.origin.x && p.x < r.origin.x + r.size.width && p.y >= r.origin.y && p.y < r.origin.y + r.size.height
}

/// A symbol in `size` pt and `weight`, tinted.
fn glyph(mtm: MainThreadMarker, name: &str, size: f64, weight: f64, color: ebrowser_core::palette::Rgba, frame: NSRect) -> Retained<NSImageView> {
    let view = NSImageView::initWithFrame(NSImageView::alloc(mtm), frame);
    let config = objc2_app_kit::NSImageSymbolConfiguration::configurationWithPointSize_weight(size, weight);
    view.setImage(ui::symbol(name).and_then(|i| i.imageWithSymbolConfiguration(&config)).as_deref());
    view.setContentTintColor(Some(&ui::ns_color(color)));
    view.setImageScaling(objc2_app_kit::NSImageScaling::ScaleNone);
    view
}

impl AppDelegate {
    pub(crate) fn little_menu_is_open(&self) -> bool {
        self.ivars().little_menu.menu.borrow().is_some()
    }

    /// Whether the menu is open over the Little Window `window`.
    pub(crate) fn little_menu_over(&self, window: &NSWindow) -> bool {
        self.ivars().little_menu.menu.borrow().as_ref().is_some_and(|m| &*m.window == window)
    }

    /// Whether `field` is the menu's search field.
    pub(crate) fn is_little_menu_field(&self, field: &NSTextField) -> bool {
        self.ivars().little_menu.menu.borrow().as_ref().is_some_and(|m| &*m.field == field)
    }

    /// The ⌄ beside "Open in" or ⇧⌘O: the menu for the Little Window `index`, or closed if open.
    pub(crate) fn toggle_little_menu(&self, index: usize) {
        if self.little_menu_is_open() {
            self.close_little_menu(true);
            return;
        }
        let mtm = self.mtm();
        let (window, target, opened_dark) = {
            let windows = self.ivars().little.windows.borrow();
            let Some(l) = windows.get(index) else { return };
            (l.window.clone(), self.ivars().space.get().map(|s| l.target.space(s)), l.opened_dark)
        };
        let all = self.with_doc(|d| d.ordered_spaces().into_iter().cloned().collect::<Vec<_>>());
        if !move_menu::shows_chevron(all.len()) {
            return;
        }
        let ids: Vec<Id> = all.iter().map(|s| s.id).collect();
        let spaces: Vec<_> = menu_order(&ids, target).into_iter().filter_map(|id| all.iter().find(|s| s.id == id).cloned()).collect();
        let light = ebrowser_core::toolbar::little_strip::tones(None, opened_dark).light;
        let tones = move_menu::tones(light);

        let f = window.frame();
        let frame = move_menu::frame(spaces.len(), Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height));
        let panel = SpacesPanel::new(mtm, rect(frame.x, frame.y, frame.width, frame.height));
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setFloatingPanel(true);
        panel.setLevel(objc2_app_kit::NSFloatingWindowLevel);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setOpaque(false);
        panel.setHasShadow(true);
        panel.setHidesOnDeactivate(false);
        // Whole in the first frame after the click, as Arc's: no fade.
        panel.setAnimationBehavior(objc2_app_kit::NSWindowAnimationBehavior::None);
        // The search field's caret: dark in the light menu.
        let name = unsafe { if light { objc2_app_kit::NSAppearanceNameAqua } else { objc2_app_kit::NSAppearanceNameDarkAqua } };
        let as_window: &NSWindow = &panel;
        objc2_app_kit::NSAppearanceCustomization::setAppearance(as_window, objc2_app_kit::NSAppearance::appearanceNamed(name).as_deref());
        panel.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(self)));

        let w = frame.width;
        let view = SpacesMenuView::new(mtm, rect(0.0, 0.0, w, frame.height));
        view.setWantsLayer(true);
        if let Some(layer) = view.layer() {
            layer.setBackgroundColor(Some(&ui::ns_color(tones.fill).CGColor()));
            layer.setCornerRadius(move_menu::CORNER_RADIUS);
            layer.setMasksToBounds(true);
            layer.setBorderWidth(move_menu::BORDER);
            layer.setBorderColor(Some(&ui::ns_color(tones.border).CGColor()));
        }
        panel.setContentView(Some(&view));

        let h = HEADER_HEIGHT;
        let medium = unsafe { objc2_app_kit::NSFontWeightMedium };
        let semibold = unsafe { objc2_app_kit::NSFontWeightSemibold };
        view.addSubview(&glyph(mtm, "magnifyingglass", 13.0, medium, tones.glyph, rect(16.0, 0.0, 14.0, h)));
        // Arc 1.172.1: a plain ∧ after an 18 pt rule, measured from the menu's right edge.
        let divider = ui::fill_box(mtm, rect(w - 38.0, (h - 18.0) / 2.0, 1.0, 18.0), Some(tones.border), 0.0);
        view.addSubview(&divider);
        let close = rect(w - 30.0, (h - 16.0) / 2.0, 16.0, 16.0);
        view.addSubview(&glyph(mtm, "chevron.up", 11.0, semibold, tones.glyph, close));

        let field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        field.setBezeled(false);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        let font = NSFont::systemFontOfSize(13.0);
        field.setFont(Some(&font));
        field.setTextColor(Some(&ui::ns_color(tones.title)));
        field.setPlaceholderAttributedString(Some(&ui::attributed("Search Spaces...", tones.placeholder, &font)));
        field.setUsesSingleLineMode(true);
        if let Some(cell) = field.cell() {
            cell.setScrollable(true);
        }
        let fh = field.intrinsicContentSize().height.ceil();
        field.setFrame(rect(TEXT_X - 2.0, (h - fh) / 2.0, (w - 38.0 - 8.0) - TEXT_X + 4.0, fh));
        unsafe { field.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(self))) };
        view.addSubview(&field);

        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(0.0, h, w, frame.height - h));
        scroll.setDrawsBackground(false);
        scroll.contentView().setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        let list = FlippedView::new(mtm, rect(0.0, 0.0, w, 0.0));
        scroll.setDocumentView(Some(&list));
        view.addSubview(&scroll);
        let empty = ui::label(mtm, "No results", &NSFont::systemFontOfSize(13.0), &ui::ns_color(tones.glyph));
        empty.setAlignment(objc2_app_kit::NSTextAlignment::Center);
        empty.setFrame(rect(0.0, h + (move_menu::NO_RESULTS_HEIGHT - 16.0) / 2.0, w, 16.0));
        view.addSubview(&empty);

        *self.ivars().little_menu.menu.borrow_mut() = Some(SpacesMenu {
            panel: panel.clone(),
            field: field.clone(),
            scroll,
            list,
            empty,
            close,
            rows: Vec::new(),
            shown: Vec::new(),
            spaces,
            selected: 0,
            window: window.clone(),
            tones,
            opened_dark,
        });
        self.rebuild_little_menu();
        unsafe { window.addChildWindow_ordered(&panel, NSWindowOrderingMode::Above) };
        panel.makeKeyAndOrderFront(None);
        panel.makeFirstResponder(Some(&field));
    }

    /// The rows for what is typed now, the menu grown or shrunk to them with its top edge kept, and
    /// the first highlighted.
    fn rebuild_little_menu(&self) {
        let mtm = self.mtm();
        let mut menu = self.ivars().little_menu.menu.borrow_mut();
        let Some(m) = menu.as_mut() else { return };
        let typed = m.field.stringValue().to_string();
        let named: Vec<(Id, String)> = m.spaces.iter().map(|s| (s.id, s.title.clone())).collect();
        m.shown = move_menu::matches(&named, &typed);
        for row in m.rows.drain(..) {
            row.removeFromSuperview();
        }
        let w = move_menu::WIDTH;
        let title_font = NSFont::systemFontOfSize_weight(TITLE_SIZE, unsafe { objc2_app_kit::NSFontWeightSemibold });
        for (i, id) in m.shown.iter().enumerate() {
            let Some(space) = m.spaces.iter().find(|s| s.id == *id) else { continue };
            let row = FlippedView::new(mtm, rect(0.0, i as f64 * ROW_HEIGHT, w, ROW_HEIGHT));
            row.setWantsLayer(true);
            let fill = tile_fill(&space.theme, m.opened_dark);
            if let Some(tile) = ui::space_tile(TILE_SIZE, TILE_RADIUS, fill, space.icon(), TILE_EMOJI_SIZE, move_menu::icon_color(fill)) {
                let image = NSImageView::imageViewWithImage(&tile, mtm);
                image.setFrame(rect(TILE_X, (ROW_HEIGHT - TILE_SIZE) / 2.0, TILE_SIZE, TILE_SIZE));
                row.addSubview(&image);
            }
            let name = ui::label(mtm, &space.title, &title_font, &ui::ns_color(m.tones.title));
            name.setFrame(rect(TEXT_X - 2.0, (ROW_HEIGHT - 16.0) / 2.0, w - TEXT_X - 14.0 + 4.0, 16.0));
            row.addSubview(&name);
            m.list.addSubview(&row);
            m.rows.push(row);
        }
        m.list.setFrameSize(objc2_foundation::NSSize::new(w, m.shown.len() as f64 * ROW_HEIGHT));
        m.empty.setHidden(!m.shown.is_empty());
        // The menu grows and shrinks with the list, its top edge where it was.
        let f = m.panel.frame();
        let height = HEADER_HEIGHT + move_menu::list_height(m.shown.len());
        if f.size.height != height {
            let top = f.origin.y + f.size.height;
            m.panel.setFrame_display(rect(f.origin.x, top - height, w, height), true);
            m.scroll.setFrame(rect(0.0, HEADER_HEIGHT, w, height - HEADER_HEIGHT));
        }
        m.selected = 0;
        drop(menu);
        self.show_little_menu_selection();
    }

    /// The highlighted row drawn, and scrolled whole into view.
    fn show_little_menu_selection(&self) {
        let menu = self.ivars().little_menu.menu.borrow();
        let Some(m) = menu.as_ref() else { return };
        for (i, row) in m.rows.iter().enumerate() {
            if let Some(layer) = row.layer() {
                let fill = (i == m.selected).then(|| ui::ns_color(m.tones.hover).CGColor());
                layer.setBackgroundColor(fill.as_deref());
            }
        }
        if m.rows.is_empty() {
            return;
        }
        let clip = m.scroll.contentView();
        let now = clip.bounds().origin.y;
        let y = move_menu::scroll_offset(m.selected, now, m.rows.len());
        if y != now {
            clip.scrollToPoint(NSPoint::new(0.0, y));
            m.scroll.reflectScrolledClipView(&clip);
        }
    }

    /// The row at `p` in the menu's coordinates, if it is over the list's visible part.
    fn little_menu_row_at(m: &SpacesMenu, p: NSPoint) -> Option<usize> {
        let frame = m.scroll.frame();
        if !inside(p, frame) {
            return None;
        }
        let y = p.y - frame.origin.y + m.scroll.contentView().bounds().origin.y;
        let row = (y / ROW_HEIGHT).floor();
        (row >= 0.0 && (row as usize) < m.shown.len()).then_some(row as usize)
    }

    pub(crate) fn little_menu_hovered(&self, p: NSPoint) {
        let changed = {
            let mut menu = self.ivars().little_menu.menu.borrow_mut();
            let Some(m) = menu.as_mut() else { return };
            match Self::little_menu_row_at(m, p) {
                Some(i) if i != m.selected => {
                    m.selected = i;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.show_little_menu_selection();
        }
    }

    pub(crate) fn little_menu_clicked(&self, p: NSPoint) {
        let (close, row) = {
            let menu = self.ivars().little_menu.menu.borrow();
            let Some(m) = menu.as_ref() else { return };
            (inside(p, m.close), Self::little_menu_row_at(m, p))
        };
        if close {
            self.close_little_menu(true);
        } else if let Some(i) = row {
            self.pick_little_menu_row(i);
        }
    }

    /// The search field's text changed.
    pub(crate) fn little_menu_typed(&self) {
        self.rebuild_little_menu();
    }

    /// The search field's keys: ↑ ↓ move round the list, Return moves the page, Esc closes.
    pub(crate) fn little_menu_key(&self, command: objc2::runtime::Sel) -> bool {
        use objc2::sel;
        if command == sel!(insertNewline:) {
            let selected = self.ivars().little_menu.menu.borrow().as_ref().map(|m| m.selected);
            if let Some(i) = selected {
                self.pick_little_menu_row(i);
            }
        } else if command == sel!(cancelOperation:) {
            self.close_little_menu(true);
        } else if command == sel!(moveDown:) || command == sel!(moveUp:) {
            let step = if command == sel!(moveDown:) { 1 } else { -1 };
            if let Some(m) = self.ivars().little_menu.menu.borrow_mut().as_mut() {
                m.selected = move_menu::step(m.selected, step, m.shown.len());
            }
            self.show_little_menu_selection();
        } else {
            return false;
        }
        true
    }

    /// The page moves to the space in row `i`.
    fn pick_little_menu_row(&self, i: usize) {
        let picked = {
            let menu = self.ivars().little_menu.menu.borrow();
            menu.as_ref().and_then(|m| Some((m.shown.get(i).copied()?, m.window.clone())))
        };
        let Some((space, window)) = picked else { return };
        self.close_little_menu(false);
        let index = self.ivars().little.windows.borrow().iter().position(|l| *l.window == *window);
        if let Some(index) = index
            && self.with_doc(|d| d.space(space).is_some())
        {
            self.promote_little(index, Some(space));
        }
    }

    /// Closes the menu; with `refocus` the Little Window takes the keys back (not when another
    /// window or app took them).
    pub(crate) fn close_little_menu(&self, refocus: bool) {
        let Some(m) = self.ivars().little_menu.menu.borrow_mut().take() else { return };
        m.panel.setDelegate(None);
        unsafe { m.field.setDelegate(None) };
        m.window.removeChildWindow(&m.panel);
        m.panel.orderOut(None);
        if refocus && m.window.isVisible() {
            m.window.makeKeyAndOrderFront(None);
        }
    }

    /// A window lost the keys: the menu's closes it, as a click elsewhere closes Arc's.
    pub(crate) fn little_menu_resigned(&self, window: &NSWindow) {
        let ours = self.ivars().little_menu.menu.borrow().as_ref().is_some_and(|m| {
            let panel: &NSWindow = &m.panel;
            panel == window
        });
        if ours {
            self.close_little_menu(false);
        }
    }
}
