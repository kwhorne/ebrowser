//! AppKit helpers: colours from the core's palette, the window's gradient, flipped containers,
//! styled rows, menus and small dialogs.

use std::cell::RefCell;

use ebrowser_core::palette::{Rgba, gradient};
use objc2::rc::Retained;
use objc2_app_kit::NSUserInterfaceItemIdentification;
use objc2::runtime::{AnyObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSEvent, NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSBox,
    NSBoxType, NSButton, NSColor, NSEventModifierFlags, NSFont, NSFontAttributeName, NSForegroundColorAttributeName,
    NSGradient, NSGradientDrawingOptions, NSImage, NSCellImagePosition, NSLineBreakMode, NSMenu, NSMenuItem, NSTextAlignment,
    NSTextField, NSTitlePosition, NSView,
};
use objc2_foundation::{NSArray, NSAttributedString, NSDictionary, NSPoint, NSRect, NSSize, NSString};

pub fn ns_color(c: Rgba) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(c.r, c.g, c.b, c.a)
}

/// Whether macOS shows dark mode now.
pub fn system_dark(mtm: MainThreadMarker) -> bool {
    let app = NSApplication::sharedApplication(mtm);
    let names = unsafe { NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]) };
    let best = app.effectiveAppearance().bestMatchFromAppearancesWithNames(&names);
    best.is_some_and(|b| &*b == unsafe { NSAppearanceNameDarkAqua })
}

pub fn appearance(dark: bool) -> Option<Retained<NSAppearance>> {
    NSAppearance::appearanceNamed(unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } })
}

pub fn symbol(name: &str) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)
}

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

pub fn attributed(text: &str, color: Rgba, font: &NSFont) -> Retained<NSAttributedString> {
    let color = ns_color(color);
    let keys = unsafe { [NSForegroundColorAttributeName, NSFontAttributeName] };
    let values: [&AnyObject; 2] = [&color, font];
    let attrs = NSDictionary::from_slices(&keys, &values);
    unsafe { NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str(text), Some(&attrs)) }
}

/// `parts` one after another, each in its own colour.
pub fn attributed_parts(parts: &[(&str, Rgba)], font: &NSFont) -> Retained<NSAttributedString> {
    let whole = objc2_foundation::NSMutableAttributedString::new();
    for (text, color) in parts {
        whole.appendAttributedString(&attributed(text, *color, font));
    }
    Retained::into_super(whole)
}

/// A `size`-pt square with `radius` corners in `fill`, the space's icon centred in it: its emoji at
/// `glyph_size`, its SF Symbol at `glyph_size` in `ink`, or its picture a quarter larger (about what
/// an emoji of that size covers, as Cra draws it). Drawn at twice the size for Retina screens (the
/// tiles in a Little Window's "Open in" menu).
pub fn space_tile(size: f64, radius: f64, fill: Rgba, icon: ebrowser_core::sidebar::SpaceIcon, glyph_size: f64, ink: Rgba) -> Option<Retained<objc2_app_kit::NSImage>> {
    use ebrowser_core::sidebar::SpaceIcon;
    use objc2_app_kit::{NSAttributedStringNSStringDrawing, NSBezierPath, NSImage};
    drawn(size, || {
        ns_color(fill).setFill();
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(0.0, 0.0, size, size), radius, radius).fill();
        let centred = |w: f64, h: f64| rect((size - w) / 2.0, (size - h) / 2.0, w, h);
        let text_centred = |text: &NSAttributedString| {
            let b = text.size();
            text.drawAtPoint(objc2_foundation::NSPoint::new((size - b.width) / 2.0, (size - b.height) / 2.0));
        };
        match icon {
            SpaceIcon::Emoji(emoji) => {
                text_centred(&attributed(emoji, Rgba { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, &NSFont::systemFontOfSize(glyph_size)));
            }
            SpaceIcon::Symbol(name) => {
                if let Some((c, font)) = ionicon(name, glyph_size) {
                    text_centred(&attributed(&c.to_string(), ink, &font));
                    return;
                }
                let weight = unsafe { objc2_app_kit::NSFontWeightMedium };
                if let Some(image) = inked_symbol(name, glyph_size, weight, &ns_color(ink)) {
                    let s = image.size();
                    image.drawInRect(centred(s.width, s.height));
                }
            }
            SpaceIcon::Picture(data) => {
                let bytes = objc2_foundation::NSData::with_bytes(data);
                if let Some(image) = NSImage::initWithData(NSImage::alloc(), &bytes) {
                    let side = (glyph_size * 1.25).round();
                    image.drawInRect(centred(side, side));
                }
            }
            SpaceIcon::None => {}
        }
    })
}

/// A `size`-pt square image drawn by `draw` into a bitmap at twice the size, for Retina screens.
pub(crate) fn drawn(size: f64, draw: impl FnOnce()) -> Option<Retained<objc2_app_kit::NSImage>> {
    drawn_in(size, size, draw)
}

/// A `width` × `height` pt image drawn by `draw` into a bitmap at twice the size.
fn drawn_in(width: f64, height: f64, draw: impl FnOnce()) -> Option<Retained<objc2_app_kit::NSImage>> {
    use objc2_app_kit::{NSBitmapImageRep, NSDeviceRGBColorSpace, NSGraphicsContext, NSImage};
    let (pw, ph) = ((width * 2.0).round() as isize, (height * 2.0).round() as isize);
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            pw,
            ph,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;
    // Points, not pixels: the context draws in the rep's size.
    rep.setSize(NSSize::new(width, height));
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    draw();
    NSGraphicsContext::restoreGraphicsState_class();
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(width, height));
    image.addRepresentation(&rep);
    Some(image)
}

/// Arc's own glyph for a space symbol that stands in for one (planet, pizza, skull), and the font
/// to draw it in, the height an SF Symbol of `point_size` takes (Ionicons fill their em square; an SF
/// Symbol is about 1.2 times as tall). None for a real SF Symbol, or when the app's bundle doesn't
/// carry the font (a build run from target/): then the SF Symbol stand-in is drawn.
fn ionicon(symbol: &str, point_size: f64) -> Option<(char, Retained<NSFont>)> {
    // A space's stand-in symbol, or a folder picker's "folder:<name>" (Arc's 24 folder glyphs).
    let c = ebrowser_core::sidebar::SpaceIcon::ionicon(symbol).or_else(|| match ebrowser_core::sidebar::FolderIconPick::from_picker_id(symbol) {
        Some(ebrowser_core::sidebar::FolderIconPick::Arc(glyph)) => Some(glyph.ionicon()),
        _ => None,
    })?;
    // Contents/Resources/fonts/Ionicons.ttf, registered for the app by ATSApplicationFontsPath.
    let font = NSFont::fontWithName_size(&NSString::from_str("ionicons"), (point_size * 1.2).ceil())?;
    Some((c, font))
}

/// A space's SF Symbol at `size` points and `weight` as a template its button tints, or Arc's own
/// Ionicons glyph where the symbol stands in for one.
pub fn space_symbol(name: &str, size: f64, weight: f64) -> Option<Retained<objc2_app_kit::NSImage>> {
    use objc2_app_kit::NSAttributedStringNSStringDrawing;
    let Some((c, font)) = ionicon(name, size) else { return sized_symbol(name, size, weight) };
    let side = (size * 1.2).ceil();
    let image = drawn(side, || {
        let text = attributed(&c.to_string(), Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, &font);
        let b = text.size();
        text.drawAtPoint(objc2_foundation::NSPoint::new((side - b.width) / 2.0, (side - b.height) / 2.0));
    })?;
    image.setTemplate(true);
    Some(image)
}

/// An emoji drawn into a `side` pt square, in its own colours.
pub fn emoji_image(emoji: &str, side: f64) -> Option<Retained<objc2_app_kit::NSImage>> {
    use objc2_app_kit::NSAttributedStringNSStringDrawing;
    let font = NSFont::systemFontOfSize((side * 0.78).floor());
    drawn(side, || {
        let text = attributed(emoji, Rgba { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, &font);
        let b = text.size();
        text.drawAtPoint(objc2_foundation::NSPoint::new((side - b.width) / 2.0, (side - b.height) / 2.0));
    })
}

/// A folder's icon as printed on its glyph's front: `side` pt, Arc's glyphs and symbols in `tint`,
/// an emoji in its own colours.
pub fn folder_mark(pick: &ebrowser_core::sidebar::FolderIconPick, side: f64, tint: &NSColor) -> Option<Retained<objc2_app_kit::NSImage>> {
    match pick {
        ebrowser_core::sidebar::FolderIconPick::Emoji(e) => emoji_image(e, side),
        p => space_symbol_in(&p.picker_id(), (side / 1.2).floor(), unsafe { objc2_app_kit::NSFontWeightMedium }, tint),
    }
}

/// A space's picture (PNG bytes `Space::is_stored_picture` let through) at `side` points, in full
/// colour: never a template, so no tint reaches it.
pub fn space_picture(data: &[u8], side: f64) -> Option<Retained<objc2_app_kit::NSImage>> {
    use objc2_app_kit::NSImage;
    let image = NSImage::initWithData(NSImage::alloc(), &objc2_foundation::NSData::with_bytes(data))?;
    image.setSize(NSSize::new(side, side));
    image.setTemplate(false);
    Some(image)
}

/// An SF Symbol at `size` points and `weight`, a template its button tints.
pub fn sized_symbol(name: &str, size: f64, weight: f64) -> Option<Retained<objc2_app_kit::NSImage>> {
    let config = objc2_app_kit::NSImageSymbolConfiguration::configurationWithPointSize_weight(size, weight);
    symbol(name)?.imageWithSymbolConfiguration(&config)
}

/// A space's SF Symbol at `size` points and `weight` drawn in `ink` (not a template), or Arc's own
/// Ionicons glyph where the symbol stands in for one: for views that draw it themselves.
pub fn space_symbol_in(name: &str, size: f64, weight: f64, ink: &NSColor) -> Option<Retained<objc2_app_kit::NSImage>> {
    use objc2_app_kit::NSAttributedStringNSStringDrawing;
    if let Some((c, font)) = ionicon(name, size) {
        let side = (size * 1.2).ceil();
        return drawn(side, || {
            let keys = unsafe { [NSForegroundColorAttributeName, NSFontAttributeName] };
            let values: [&AnyObject; 2] = [ink, &font];
            let attrs = NSDictionary::from_slices(&keys, &values);
            let text = unsafe { NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str(&c.to_string()), Some(&attrs)) };
            let b = text.size();
            text.drawAtPoint(objc2_foundation::NSPoint::new((side - b.width) / 2.0, (side - b.height) / 2.0));
        });
    }
    inked_symbol(name, size, weight, ink)
}

/// An SF Symbol at `size` and `weight` in `ink`, drawn as a template is: one colour, with what a
/// filled shape holds knocked out of it (a palette colour would fill a circle.fill's glyph too).
fn inked_symbol(name: &str, size: f64, weight: f64, ink: &NSColor) -> Option<Retained<objc2_app_kit::NSImage>> {
    let config = objc2_app_kit::NSImageSymbolConfiguration::configurationWithPointSize_weight(size, weight);
    let image = symbol(name)?.imageWithSymbolConfiguration(&config)?;
    let s = image.size();
    drawn_in(s.width, s.height, || {
        let whole = rect(0.0, 0.0, s.width, s.height);
        image.drawInRect(whole);
        ink.set();
        objc2_app_kit::NSRectFillUsingOperation(whole, objc2_app_kit::NSCompositingOperation::SourceAtop);
    })
}

/// A borderless button reading `title` in `color`, with an optional SF Symbol before it.
pub fn row_button(
    mtm: MainThreadMarker,
    title: &str,
    icon: Option<&str>,
    color: Rgba,
    font: &NSFont,
    target: &AnyObject,
    action: Sel,
) -> Retained<NSButton> {
    let button = unsafe { NSButton::buttonWithTitle_target_action(&NSString::from_str(title), Some(target), Some(action), mtm) };
    style_row_button(&button, title, icon, color, font);
    button
}

/// Gives `button` the look of `row_button`.
pub fn style_row_button(button: &NSButton, title: &str, icon: Option<&str>, color: Rgba, font: &NSFont) {
    button.setBordered(false);
    button.setAlignment(NSTextAlignment::Left);
    button.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    button.setAttributedTitle(&attributed(title, color, font));
    if let Some(image) = icon.and_then(symbol) {
        button.setImage(Some(&image));
        button.setImagePosition(NSCellImagePosition::ImageLeading);
        button.setContentTintColor(Some(&ns_color(color)));
    }
}

/// A copy of `image` drawn `side` points square (the cache's own keeps its size).
pub fn sized(image: &NSImage, side: f64) -> Retained<NSImage> {
    let copy: Retained<NSImage> = unsafe { msg_send![image, copy] };
    copy.setSize(NSSize::new(side, side));
    copy
}

/// A favicon in place of a row button's symbol, in `ink` when it is a glyph drawn so.
pub fn set_favicon(button: &NSButton, image: &NSImage, ink: Option<&NSColor>) {
    button.setImage(Some(image));
    button.setImagePosition(NSCellImagePosition::ImageLeading);
    button.setContentTintColor(ink);
}

/// A rounded fill behind a row; clear when `fill` is None.
pub fn fill_box(mtm: MainThreadMarker, frame: NSRect, fill: Option<Rgba>, radius: f64) -> Retained<NSBox> {
    let b = NSBox::initWithFrame(NSBox::alloc(mtm), frame);
    b.setBoxType(NSBoxType::Custom);
    b.setTitlePosition(NSTitlePosition::NoTitle);
    b.setBorderWidth(0.0);
    b.setCornerRadius(radius);
    b.setFillColor(&fill.map(ns_color).unwrap_or_else(NSColor::clearColor));
    b
}

pub struct GradientIvars {
    colors: RefCell<Vec<Rgba>>,
}

define_class!(
    /// The space's gradient behind the whole window, along Arc's 45° axis from the top-left.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBGradientView"]
    #[ivars = GradientIvars]
    pub struct GradientView;

    impl GradientView {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let colors = self.ivars().colors.borrow();
            if colors.is_empty() {
                return;
            }
            let ns: Vec<Retained<NSColor>> = colors.iter().map(|c| ns_color(*c)).collect();
            let refs: Vec<&NSColor> = ns.iter().map(|c| &**c).collect();
            let array = NSArray::from_slice(&refs);
            let Some(g) = NSGradient::initWithColors(NSGradient::alloc(), &array) else { return };
            let b = self.bounds();
            let (w, h) = (b.size.width, b.size.height);
            let (ex, ey) = gradient::unit_end(w, h);
            let start = NSPoint::new(0.0, h);
            let end = NSPoint::new(ex * w, h - ey * h);
            g.drawFromPoint_toPoint_options(
                start,
                end,
                NSGradientDrawingOptions::DrawsBeforeStartingLocation | NSGradientDrawingOptions::DrawsAfterEndingLocation,
            );
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }

        /// macOS turned light or dark: the app recolours (Auto themes follow).
        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            let app = NSApplication::sharedApplication(self.mtm());
            if let Some(delegate) = app.delegate() {
                let _: () = unsafe { msg_send![&*delegate, appearanceChanged: self] };
            }
        }
    }
);

impl GradientView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(GradientIvars { colors: RefCell::new(Vec::new()) });
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    pub fn set_colors(&self, colors: Vec<Rgba>) {
        *self.ivars().colors.borrow_mut() = colors;
        self.setNeedsDisplay(true);
    }
}

define_class!(
    /// A container laid out from the top down.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBFlippedView"]
    pub struct FlippedView;

    impl FlippedView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        // A link, text or file dragged in from another app or a page. Only the sidebar registers
        // for those types, so only it hears these.
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> objc2_app_kit::NSDragOperation {
            crate::drag::app_delegate(self.mtm()).map_or(objc2_app_kit::NSDragOperation::None, |app| app.link_drag_updated(info))
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> objc2_app_kit::NSDragOperation {
            crate::drag::app_delegate(self.mtm()).map_or(objc2_app_kit::NSDragOperation::None, |app| app.link_drag_updated(info))
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _info: Option<&objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>>) {
            if let Some(app) = crate::drag::app_delegate(self.mtm()) {
                app.link_drag_ended();
            }
        }

        #[unsafe(method(prepareForDragOperation:))]
        fn prepare_for_drag(&self, _info: &objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> bool {
            true
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, info: &objc2::runtime::ProtocolObject<dyn objc2_app_kit::NSDraggingInfo>) -> bool {
            crate::drag::app_delegate(self.mtm()).is_some_and(|app| app.link_dropped(info))
        }
    }
);

impl FlippedView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

/// A one-line label, cut with … when too long.
pub fn label(mtm: MainThreadMarker, text: &str, font: &NSFont, color: &NSColor) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(font));
    l.setTextColor(Some(color));
    l.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    l.setMaximumNumberOfLines(1);
    l
}

define_class!(
    /// The window dimmed behind the command bar: a click outside the bar closes it.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBScrimView"]
    pub struct ScrimView;

    impl ScrimView {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let point = self.convertPoint_fromView(event.locationInWindow(), None);
            let inside = self.subviews().iter().any(|v| {
                let f = v.frame();
                point.x >= f.origin.x && point.x <= f.origin.x + f.size.width && point.y >= f.origin.y && point.y <= f.origin.y + f.size.height
            });
            if !inside {
                let app = NSApplication::sharedApplication(self.mtm());
                unsafe { app.sendAction_to_from(objc2::sel!(closeCommandBar:), None, None) };
            }
        }

        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl ScrimView {
    pub fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

pub fn submenu(mtm: MainThreadMarker, bar: &NSMenu, title: &str) -> Retained<NSMenu> {
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
    let item = NSMenuItem::new(mtm);
    // A nested submenu's row shows the item's own title, not the menu's.
    item.setTitle(&NSString::from_str(title));
    item.setSubmenu(Some(&menu));
    bar.addItem(&item);
    menu
}

pub fn add_item(
    mtm: MainThreadMarker,
    menu: &NSMenu,
    title: &str,
    action: Option<Sel>,
    key: &str,
    mods: NSEventModifierFlags,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), action, &NSString::from_str(key))
    };
    item.setKeyEquivalentModifierMask(mods);
    menu.addItem(&item);
    item
}

/// A context-menu item sent to `target` with `tag`.
pub fn context_item(mtm: MainThreadMarker, menu: &NSMenu, title: &str, action: Sel, target: &AnyObject, tag: isize) -> Retained<NSMenuItem> {
    let item = add_item(mtm, menu, title, Some(action), "", NSEventModifierFlags::empty());
    unsafe { item.setTarget(Some(target)) };
    item.setTag(tag);
    item
}

/// What a menu item or control stands for, kept on itself (its represented object): a row's id,
/// a space's, a URL. A tag that indexes a list goes wrong when the list is rebuilt while a menu
/// is open or a press is held, and points at whatever took the place; a mark does not.
pub fn mark_item(item: &NSMenuItem, mark: &str) {
    unsafe { item.setRepresentedObject(Some(&NSString::from_str(mark))) };
}

pub fn mark_control(control: &objc2_app_kit::NSControl, mark: &str) {
    // A pop-up button's cell hands `representedObject` to the item chosen, so the mark would
    // follow the choice: it goes on the button itself.
    if control.downcast_ref::<objc2_app_kit::NSPopUpButton>().is_some() {
        control.setIdentifier(Some(&NSString::from_str(mark)));
        return;
    }
    if let Some(cell) = control.cell() {
        unsafe { cell.setRepresentedObject(Some(&NSString::from_str(mark))) };
    }
}

/// The mark of a menu item or control, as `mark_item` or `mark_control` put it.
pub fn mark_of(sender: &AnyObject) -> Option<String> {
    if let Some(popup) = sender.downcast_ref::<objc2_app_kit::NSPopUpButton>() {
        return popup.identifier().map(|s| s.to_string());
    }
    let object = if let Some(item) = sender.downcast_ref::<NSMenuItem>() {
        item.representedObject()
    } else if let Some(control) = sender.downcast_ref::<objc2_app_kit::NSControl>() {
        control.cell().and_then(|c| c.representedObject())
    } else {
        None
    }?;
    object.downcast::<NSString>().ok().map(|s| s.to_string())
}

/// The id a menu item or control is marked with.
pub fn marked_id(sender: &AnyObject) -> Option<ebrowser_core::Id> {
    mark_of(sender)?.parse().ok()
}

/// `context_item` for what `mark` names.
pub fn marked_item(mtm: MainThreadMarker, menu: &NSMenu, title: &str, action: Sel, target: &AnyObject, mark: &str) -> Retained<NSMenuItem> {
    let item = context_item(mtm, menu, title, action, target, 0);
    mark_item(&item, mark);
    item
}

/// A key equivalent for an arrow key.
pub fn arrow(right: bool) -> String {
    char::from_u32(if right { 0xF703 } else { 0xF702 }).map(String::from).unwrap_or_default()
}

/// A modal dialog with text fields; the trimmed values when the first button is pressed.
pub fn ask(mtm: MainThreadMarker, message: &str, info: &str, confirm: &str, fields: &[(&str, &str)]) -> Option<Vec<String>> {
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(message));
    alert.setInformativeText(&NSString::from_str(info));
    alert.addButtonWithTitle(&NSString::from_str(confirm));
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    let height = 30.0 * fields.len() as f64;
    let accessory = FlippedView::new(mtm, rect(0.0, 0.0, 260.0, height));
    let mut inputs = Vec::new();
    for (i, (placeholder, value)) in fields.iter().enumerate() {
        let field = NSTextField::textFieldWithString(&NSString::from_str(value), mtm);
        field.setFrame(rect(0.0, 30.0 * i as f64, 260.0, 24.0));
        field.setPlaceholderString(Some(&NSString::from_str(placeholder)));
        accessory.addSubview(&field);
        inputs.push(field);
    }
    if !fields.is_empty() {
        alert.setAccessoryView(Some(&accessory));
        alert.window().setInitialFirstResponder(Some(&inputs[0]));
    }
    let answer = alert.runModal();
    (answer == NSAlertFirstButtonReturn).then(|| inputs.iter().map(|f| f.stringValue().to_string().trim().to_string()).collect())
}

/// Runs `f` once on the main run loop after `delay`.
pub fn after(delay: std::time::Duration, f: impl FnOnce() + 'static) {
    let f = std::cell::Cell::new(Some(f));
    let block = block2::RcBlock::new(move |_: std::ptr::NonNull<objc2_foundation::NSTimer>| {
        if let Some(f) = f.take() {
            f();
        }
    });
    unsafe { objc2_foundation::NSTimer::scheduledTimerWithTimeInterval_repeats_block(delay.as_secs_f64(), false, &block) };
}

/// Puts `text` on the general pasteboard.
pub fn copy_text(text: &str) {
    // The test pasteboard in a debug build given one, so a test never writes the person's own.
    let board = crate::owner::clipboard();
    board.clearContents();
    unsafe { board.setString_forType(&NSString::from_str(text), objc2_app_kit::NSPasteboardTypeString) };
}
