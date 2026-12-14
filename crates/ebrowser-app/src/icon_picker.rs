//! Change Space Icon…: Arc 1.171's space icon picker (Cra's SpaceIconPicker) in a popover under the
//! space's icon in the sidebar's header, or over it in the dock. Emoji | Icon | Image tabs and a
//! trash button (Remove Icon); the Emoji and Icon tabs have a search field over an 8-wide grid, the
//! Emoji tab its category bar under it; the Image tab takes a picture from a file chooser or dropped
//! on its tile, scaled down once and kept in the space. A pick sets the space's icon and closes the
//! picker; Esc clears a search, then closes it.
//!
//! The Icon tab searches every SF Symbol the Mac draws, by name and by the SF Symbols app's
//! keywords, read from macOS' own metadata the first time the tab opens: nothing of Apple's is
//! copied into ebrowser. If the files can't be read, only the picker's own list is searched.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;

use ebrowser_core::Id;
use ebrowser_core::icon_picker::{self as rules, CELL, COLUMNS, Emoji, GRID_INSET, SIZE, Scope, SymbolCatalog, Tab};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAttributedStringNSExtendedStringDrawing, NSAttributedStringNSStringDrawing, NSBezierPath, NSBitmapImageFileType, NSBitmapImageRep, NSBox, NSBoxType, NSButton, NSColor,
    NSCompositingOperation, NSDeviceRGBColorSpace, NSDragOperation, NSDraggingDestination, NSDraggingInfo, NSEvent, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSGraphicsContext, NSImage, NSImageInterpolation, NSImageScaling, NSImageView, NSOpenPanel,
    NSPasteboardTypeFileURL, NSPopover, NSPopoverBehavior, NSScrollView, NSScrollerStyle, NSSegmentSwitchTracking,
    NSSegmentedControl, NSTextAlignment, NSTextField, NSTitlePosition, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSViewController,
};
use objc2_foundation::{NSArray, NSAttributedString, NSData, NSDictionary, NSObjectProtocol, NSPoint, NSRect, NSRectEdge, NSSize, NSString, NSURL};

use crate::AppDelegate;
use crate::ui::{self, FlippedView, rect};

/// What the picker sets the icon of: a space (Change Space Icon…), a folder (Arc's folder picker:
/// only its Icon grid, Arc's 24 glyphs first), or a tab (Emoji | Icon | Image, as a space's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Target {
    Space(Id),
    Folder(Id),
    Tab(Id),
}

/// What a pick makes the icon.
pub(crate) enum NewIcon {
    Emoji(String),
    Symbol(String),
    Picture(Vec<u8>),
    None,
}

/// What a grid cell shows.
#[derive(Clone)]
enum GridCell {
    Emoji(Emoji),
    Symbol(String),
}

impl GridCell {
    fn key(&self) -> &str {
        match self {
            GridCell::Emoji(e) => e.emoji,
            GridCell::Symbol(s) => s,
        }
    }

    fn tip(&self) -> &str {
        match self {
            GridCell::Emoji(e) => e.name,
            GridCell::Symbol(s) => match ebrowser_core::sidebar::FolderIconPick::from_picker_id(s) {
                Some(ebrowser_core::sidebar::FolderIconPick::Arc(glyph)) => glyph.title(),
                _ => s,
            },
        }
    }
}

/// The picker while it is open.
pub(crate) struct IconPicker {
    popover: Retained<NSPopover>,
    target: Target,
    tab: Tab,
    root: Retained<FlippedView>,
    tabs: Retained<NSSegmentedControl>,
    field: Retained<NSTextField>,
    /// What the current tab added under the tabs, taken away when another opens.
    tab_views: Vec<Retained<NSView>>,
    grid: Option<Retained<IconGrid>>,
    scroll: Option<Retained<NSScrollView>>,
    empty: Option<Retained<NSTextField>>,
    emoji: String,
    symbol: Option<String>,
    picture: Option<Vec<u8>>,
    /// What the Icon tab browses, and the button that opens its menu.
    scope: Scope,
    scope_button: Option<Retained<NSButton>>,
}

#[derive(Default)]
pub(crate) struct PickerIvars {
    picker: RefCell<Option<IconPicker>>,
    symbols: OnceCell<SymbolCatalog>,
}

pub(crate) struct GridIvars {
    cells: RefCell<Vec<GridCell>>,
    current: Cell<Option<usize>>,
    hovered: Cell<Option<usize>>,
    /// Symbols drawn so far, by name: the grid draws only the rows in view.
    images: RefCell<HashMap<String, Retained<NSImage>>>,
}

define_class!(
    /// The Emoji and Icon tabs' grid: it draws only the rows in view, the current cell on a tile and
    /// the hovered one on a fainter one, and a click picks.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBIconGrid"]
    #[ivars = GridIvars]
    pub(crate) struct IconGrid;

    impl IconGrid {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            self.draw(dirty);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {}

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let Some(i) = self.cell_under(event) else { return };
            let Some(cell) = self.ivars().cells.borrow().get(i).cloned() else { return };
            if let Some(app) = crate::little::app_delegate(self.mtm()) {
                app.icon_picker_picked_cell(cell_icon(&cell));
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            let i = self.cell_under(event);
            if i != self.ivars().hovered.get() {
                self.ivars().hovered.set(i);
                let tip = i.and_then(|i| self.ivars().cells.borrow().get(i).map(|c| c.tip().to_string()));
                self.setToolTip(tip.as_deref().map(NSString::from_str).as_deref());
                self.setNeedsDisplay(true);
            }
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            if self.ivars().hovered.replace(None).is_some() {
                self.setNeedsDisplay(true);
            }
        }
    }
);

fn cell_icon(cell: &GridCell) -> NewIcon {
    match cell {
        GridCell::Emoji(e) => NewIcon::Emoji(e.emoji.to_string()),
        GridCell::Symbol(s) => NewIcon::Symbol(s.clone()),
    }
}

impl IconGrid {
    fn new(mtm: MainThreadMarker, width: f64) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(GridIvars {
            cells: RefCell::new(Vec::new()),
            current: Cell::new(None),
            hovered: Cell::new(None),
            images: RefCell::new(HashMap::new()),
        });
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: rect(0.0, 0.0, width, 0.0)] };
        let options = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, options, Some(&view as &AnyObject), None) };
        view.addTrackingArea(&area);
        view
    }

    /// Shows `cells`, `current` on its tile, and fits its height to them (8 pt under the last row).
    fn show(&self, cells: Vec<GridCell>, current: Option<&str>) {
        let current = current.and_then(|c| cells.iter().position(|cell| cell.key() == c));
        let height = rules::grid_height(cells.len()) + 8.0;
        *self.ivars().cells.borrow_mut() = cells;
        self.ivars().current.set(current);
        self.ivars().hovered.set(None);
        let w = self.frame().size.width;
        self.setFrameSize(NSSize::new(w, height));
        self.setNeedsDisplay(true);
    }

    fn cell_under(&self, event: &NSEvent) -> Option<usize> {
        let p = self.convertPoint_fromView(event.locationInWindow(), None);
        rules::cell_at(p.x, p.y, self.ivars().cells.borrow().len())
    }

    fn draw(&self, dirty: NSRect) {
        let cells = self.ivars().cells.borrow();
        if cells.is_empty() {
            return;
        }
        let first_row = (dirty.origin.y / CELL).floor().max(0.0) as usize;
        let last_row = ((dirty.origin.y + dirty.size.height) / CELL).ceil() as usize;
        let current = self.ivars().current.get();
        let hovered = self.ivars().hovered.get();
        let ink = NSColor::labelColor();
        let emoji_font = NSFont::systemFontOfSize(rules::EMOJI_SIZE);
        for row in first_row..=last_row {
            for col in 0..COLUMNS {
                let i = row * COLUMNS + col;
                let Some(cell) = cells.get(i) else { return };
                let (x, y) = (GRID_INSET + col as f64 * CELL, row as f64 * CELL);
                let centred = |w: f64, h: f64| rect(x + (CELL - w) / 2.0, y + (CELL - h) / 2.0, w, h);
                let (tile, hover) = match cell {
                    GridCell::Emoji(_) => (rules::EMOJI_TILE, rules::EMOJI_HOVER_FILL),
                    GridCell::Symbol(_) => (rules::SYMBOL_TILE, rules::SYMBOL_HOVER_FILL),
                };
                let fill = if Some(i) == current {
                    Some(rules::CURRENT_FILL)
                } else if Some(i) == hovered {
                    Some(hover)
                } else {
                    None
                };
                if let Some(alpha) = fill {
                    ink.colorWithAlphaComponent(alpha).setFill();
                    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(centred(tile, tile), rules::TILE_RADIUS, rules::TILE_RADIUS).fill();
                }
                match cell {
                    GridCell::Emoji(e) => {
                        let text = text(e.emoji, &ink, &emoji_font);
                        let s = text.size();
                        text.drawAtPoint(NSPoint::new(x + (CELL - s.width) / 2.0, y + (CELL - s.height) / 2.0));
                    }
                    GridCell::Symbol(name) => {
                        let mut images = self.ivars().images.borrow_mut();
                        if !images.contains_key(name)
                            && let Some(image) = ui::space_symbol_in(name, rules::SYMBOL_SIZE, unsafe { objc2_app_kit::NSFontWeightMedium }, &ink)
                        {
                            images.insert(name.clone(), image);
                        }
                        if let Some(image) = images.get(name) {
                            let s = image.size();
                            image.drawInRect(centred(s.width, s.height));
                        }
                    }
                }
            }
        }
    }
}

pub(crate) struct TileIvars {
    picture: RefCell<Option<Vec<u8>>>,
    targeted: Cell<bool>,
}

define_class!(
    /// The Image tab's tile: the space's picture, or a dashed outline asking for one; a picture file
    /// dropped on it becomes the icon.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBIconImageTile"]
    #[ivars = TileIvars]
    pub(crate) struct ImageTile;

    impl ImageTile {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            self.draw();
        }
    }

    unsafe impl NSObjectProtocol for ImageTile {}

    unsafe impl NSDraggingDestination for ImageTile {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            let ok = dropped_url(sender).is_some();
            self.ivars().targeted.set(ok);
            self.setNeedsDisplay(true);
            if ok { NSDragOperation::Copy } else { NSDragOperation::None }
        }

        #[unsafe(method(draggingExited:))]
        fn dragging_exited(&self, _sender: Option<&ProtocolObject<dyn NSDraggingInfo>>) {
            self.ivars().targeted.set(false);
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, sender: &ProtocolObject<dyn NSDraggingInfo>) -> objc2::runtime::Bool {
            self.ivars().targeted.set(false);
            self.setNeedsDisplay(true);
            let Some(url) = dropped_url(sender) else { return objc2::runtime::Bool::NO };
            if let Some(app) = crate::little::app_delegate(self.mtm()) {
                app.icon_picker_file(&url);
            }
            objc2::runtime::Bool::YES
        }
    }
);

/// The file URL a drag carries.
fn dropped_url(sender: &ProtocolObject<dyn NSDraggingInfo>) -> Option<Retained<NSURL>> {
    let board = sender.draggingPasteboard();
    let text = board.stringForType(unsafe { NSPasteboardTypeFileURL })?;
    NSURL::URLWithString(&text).filter(|u| u.isFileURL())
}

impl ImageTile {
    fn new(mtm: MainThreadMarker, frame: NSRect, picture: Option<Vec<u8>>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TileIvars { picture: RefCell::new(picture), targeted: Cell::new(false) });
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        view.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
        view
    }

    fn draw(&self) {
        let b = self.bounds();
        let targeted = self.ivars().targeted.get();
        let picture = self.ivars().picture.borrow();
        let ink = NSColor::labelColor();
        let path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(b, 12.0, 12.0);
        ink.colorWithAlphaComponent(0.05).setFill();
        path.fill();
        let width = if targeted { 2.0 } else { 1.0 };
        let inner = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
            rect(width / 2.0, width / 2.0, b.size.width - width, b.size.height - width),
            12.0,
            12.0,
        );
        inner.setLineWidth(width);
        if picture.is_none() {
            let dash = [5.0f64, 4.0];
            unsafe { inner.setLineDash_count_phase(dash.as_ptr(), 2, 0.0) };
        }
        if targeted { NSColor::controlAccentColor() } else { ink.colorWithAlphaComponent(0.25) }.setStroke();
        inner.stroke();
        let mid = |w: f64, h: f64, y: f64| rect((b.size.width - w) / 2.0, y, w, h);
        if let Some(image) = picture.as_deref().and_then(|d| ui::space_picture(d, rules::IMAGE_PREVIEW)) {
            image.drawInRect(mid(rules::IMAGE_PREVIEW, rules::IMAGE_PREVIEW, (b.size.height - rules::IMAGE_PREVIEW) / 2.0));
            return;
        }
        let secondary = NSColor::secondaryLabelColor();
        // Wrapped and centred inside the tile, as SwiftUI wraps Cra's.
        let label = centred_text("Drop a PNG or SVG here", &secondary, &NSFont::systemFontOfSize(12.0));
        let text_width = b.size.width - 16.0;
        let ls = label.boundingRectWithSize_options_context(NSSize::new(text_width, 100.0), objc2_app_kit::NSStringDrawingOptions::UsesLineFragmentOrigin, None).size;
        let glyph = ui::space_symbol_in("photo.badge.plus", 22.0, unsafe { objc2_app_kit::NSFontWeightRegular }, &secondary);
        let gh = glyph.as_ref().map(|g| g.size().height).unwrap_or(0.0);
        let top = (b.size.height - (gh + 6.0 + ls.height)) / 2.0;
        if let Some(g) = glyph {
            let s = g.size();
            g.drawInRect(mid(s.width, s.height, top));
        }
        label.drawWithRect_options_context(rect(8.0, top + gh + 6.0, text_width, ls.height.ceil()), objc2_app_kit::NSStringDrawingOptions::UsesLineFragmentOrigin, None);
    }
}

/// `s` in `color` and `font`, centred on its lines.
fn centred_text(s: &str, color: &NSColor, font: &NSFont) -> Retained<NSAttributedString> {
    let style = objc2_app_kit::NSMutableParagraphStyle::new();
    style.setAlignment(NSTextAlignment::Center);
    let keys = unsafe { [NSForegroundColorAttributeName, NSFontAttributeName, objc2_app_kit::NSParagraphStyleAttributeName] };
    let values: [&AnyObject; 3] = [color, font, &style];
    let attrs = NSDictionary::from_slices(&keys, &values);
    unsafe { NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str(s), Some(&attrs)) }
}

/// `s` in `color` and `font`.
fn text(s: &str, color: &NSColor, font: &NSFont) -> Retained<NSAttributedString> {
    let keys = unsafe { [NSForegroundColorAttributeName, NSFontAttributeName] };
    let values: [&AnyObject; 2] = [color, font];
    let attrs = NSDictionary::from_slices(&keys, &values);
    unsafe { NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str(s), Some(&attrs)) }
}

/// The picture at `url` fitted inside a transparent 96-pixel square, as PNG bytes (Cra's
/// SpaceIconImage.normalized), or None when it isn't a picture AppKit reads. An SVG is drawn at that
/// size, so it stays crisp.
fn normalized(url: &NSURL) -> Option<Vec<u8>> {
    let source = NSImage::initWithContentsOfURL(NSImage::alloc(), url)?;
    let bytes = png_of(&source, ebrowser_core::sidebar::Space::ICON_PIXELS as f64)?;
    ebrowser_core::sidebar::Space::is_stored_picture(&bytes).then_some(bytes)
}

/// `source` drawn into a `side` px square PNG, centred and scaled to fit.
pub(crate) fn png_of(source: &NSImage, side: f64) -> Option<Vec<u8>> {
    let size = source.size();
    if size.width <= 0.0 || size.height <= 0.0 {
        return None;
    }
    let scale = (side / size.width).min(side / size.height);
    let (w, h) = ((size.width * scale).round(), (size.height * scale).round());
    if w < 1.0 || h < 1.0 {
        return None;
    }
    let px = side as isize;
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            px,
            px,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;
    rep.setSize(NSSize::new(side, side));
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    context.setImageInterpolation(NSImageInterpolation::High);
    source.drawInRect_fromRect_operation_fraction(rect((side - w) / 2.0, (side - h) / 2.0, w, h), NSRect::ZERO, NSCompositingOperation::SourceOver, 1.0);
    NSGraphicsContext::restoreGraphicsState_class();
    let data: Retained<NSData> = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(data.to_vec())
}

/// A tab's own icon as Cra keeps it (TabCustomIcon): an emoji or a symbol drawn into a 128 px
/// picture, the symbol in black so it turns light on a dark sidebar; a picture as it is.
fn custom_icon_png(icon: &NewIcon) -> Option<(Vec<u8>, &'static str)> {
    match icon {
        NewIcon::Emoji(e) => {
            let image = ui::emoji_image(e, 128.0)?;
            Some((png_of(&image, 128.0)?, rules::CUSTOM_EMOJI_PREFIX))
        }
        NewIcon::Symbol(name) => {
            let image = ui::space_symbol_in(name, 96.0, unsafe { objc2_app_kit::NSFontWeightMedium }, &NSColor::blackColor())?;
            Some((png_of(&image, 128.0)?, rules::CUSTOM_SYMBOL_PREFIX))
        }
        NewIcon::Picture(bytes) => Some((bytes.clone(), rules::CUSTOM_IMAGE_PREFIX)),
        NewIcon::None => None,
    }
}

/// Every SF Symbol this Mac offers, with the SF Symbols app's keywords, from macOS' own metadata
/// (CoreGlyphs): the names in browsing order, less what Apple keeps for its own features and the
/// script variants. None if the files aren't there or aren't what they were.
fn system_symbols() -> Option<SymbolCatalog> {
    const DIR: &str = "/System/Library/CoreServices/CoreGlyphs.bundle/Contents/Resources/";
    let read = |name: &str| -> Option<Retained<AnyObject>> {
        let bytes = std::fs::read(format!("{DIR}{name}")).ok()?;
        let data = NSData::with_bytes(&bytes);
        unsafe {
            objc2_foundation::NSPropertyListSerialization::propertyListWithData_options_format_error(
                &data,
                objc2_foundation::NSPropertyListMutabilityOptions::Immutable,
                std::ptr::null_mut(),
            )
        }
        .ok()
    };
    let order = read("symbol_order.plist")?.downcast::<NSArray>().ok()?;
    let search = read("symbol_search.plist").and_then(|o| o.downcast::<NSDictionary>().ok());
    let restricted = read("symbol_restrictions.strings").and_then(|o| o.downcast::<NSDictionary>().ok());
    let membership = read("symbol_categories.plist").and_then(|o| o.downcast::<NSDictionary>().ok());
    let available = read("name_availability.plist")
        .and_then(|o| o.downcast::<NSDictionary>().ok())
        .and_then(|d| d.objectForKey(&NSString::from_str("symbols")))
        .and_then(|o| o.downcast::<NSDictionary>().ok());
    let mut rows = Vec::new();
    for name in order.iter() {
        let Ok(name) = name.downcast::<NSString>() else { continue };
        let key: &AnyObject = &name;
        if available.as_ref().is_some_and(|a| a.objectForKey(key).is_none()) {
            continue;
        }
        let name_text = name.to_string();
        if !rules::offered(&name_text, restricted.as_ref().is_some_and(|r| r.objectForKey(key).is_some())) {
            continue;
        }
        let keywords: Vec<String> = search
            .as_ref()
            .and_then(|s| s.objectForKey(key))
            .and_then(|o| o.downcast::<NSArray>().ok())
            .map(|a| a.iter().filter_map(|k| k.downcast::<NSString>().ok().map(|k| k.to_string())).collect())
            .unwrap_or_default();
        let categories: Vec<String> = membership
            .as_ref()
            .and_then(|m| m.objectForKey(key))
            .and_then(|o| o.downcast::<NSArray>().ok())
            .map(|a| a.iter().filter_map(|k| k.downcast::<NSString>().ok().map(|k| k.to_string())).collect())
            .unwrap_or_default();
        rows.push((name_text, keywords, categories));
    }
    // The SF Symbols app's categories in its order: (key, icon).
    let categories: Vec<(String, String)> = read("categories.plist")
        .and_then(|o| o.downcast::<NSArray>().ok())
        .map(|a| {
            a.iter()
                .filter_map(|c| c.downcast::<NSDictionary>().ok())
                .filter_map(|c| {
                    let text = |k: &str| c.objectForKey(&NSString::from_str(k)).and_then(|o| o.downcast::<NSString>().ok()).map(|s| s.to_string());
                    Some((text("key")?, text("icon").unwrap_or_else(|| "square.grid.2x2".into())))
                })
                .collect()
        })
        .unwrap_or_default();
    (!rows.is_empty()).then(|| SymbolCatalog::new(rows, &categories))
}

/// Where a picker hangs from: under the header's icon, over the dock's, under a row's icon or a
/// favorite's tile.
pub(crate) enum Anchor {
    Header(Retained<NSView>),
    Dock(Retained<NSView>),
    Row(Retained<NSView>),
    Tile(Retained<NSView>),
}

impl AppDelegate {
    pub(crate) fn icon_picker_is_open(&self) -> bool {
        self.ivars().icon_picker.picker.borrow().is_some()
    }

    pub(crate) fn is_icon_picker_field(&self, field: &NSTextField) -> bool {
        self.ivars().icon_picker.picker.borrow().as_ref().is_some_and(|p| &*p.field == field)
    }

    fn symbol_catalog(&self) -> &SymbolCatalog {
        self.ivars().icon_picker.symbols.get_or_init(|| system_symbols().unwrap_or_else(SymbolCatalog::fallback))
    }

    /// Change Space Icon… for `space`, hung from `anchor`.
    pub(crate) fn show_icon_picker(&self, space: Id, anchor: Anchor) {
        self.show_icon_picker_for(Target::Space(space), anchor);
    }

    /// The suggestions the Icon tab opens on: a folder's start with Arc's 24 glyphs.
    fn icon_picker_suggestions(&self) -> Vec<String> {
        match self.ivars().icon_picker.picker.borrow().as_ref().map(|p| p.target) {
            Some(Target::Folder(_)) => rules::folder_picker_suggestions(),
            _ => rules::picker_symbols().into_iter().map(str::to_string).collect(),
        }
    }

    /// Change Icon… for a space, a folder or a tab, hung from `anchor`.
    pub(crate) fn show_icon_picker_for(&self, target: Target, anchor: Anchor) {
        self.close_icon_picker();
        let current = self.with_doc(|d| match target {
            Target::Space(id) => d.space(id).map(|s| (s.emoji.clone(), s.symbol.clone(), s.icon_image.clone())),
            Target::Folder(id) => d.item(id).filter(|i| i.is_folder()).map(|f| match f.folder_icon_pick() {
                Some(ebrowser_core::sidebar::FolderIconPick::Emoji(e)) => (e, None, None),
                Some(pick) => (String::new(), Some(pick.picker_id()), None),
                None => (String::new(), None, None),
            }),
            // Cra opens a tab's on nothing picked: its icon is a picture of the pick.
            Target::Tab(id) => d.item(id).filter(|i| i.is_tab()).map(|_| (String::new(), None, None)),
        });
        let Some((emoji, symbol, picture)) = current else { return };
        // More folder icons (Cra's FolderIconPicker.showMore): a folder's picker is a tab's Emoji | Icon,
        // with Inside Folder | Replace Folder under it.
        let more = matches!(target, Target::Folder(_)) && self.ivars().settings.borrow().more_folder_icons;
        let folder = matches!(target, Target::Folder(_)) && !more;
        let height = if more { SIZE + rules::FOOTER_HEIGHT } else { SIZE };
        let has_icon = match target {
            Target::Folder(_) => more || symbol.is_some() || !emoji.is_empty(),
            Target::Tab(id) => self.with_doc(|d| d.item(id).and_then(|i| i.tab()).is_some_and(|t| t.custom_icon_key.is_some())),
            Target::Space(_) => true,
        };
        let mtm = self.mtm();
        let root = FlippedView::new(mtm, rect(0.0, 0.0, SIZE, height));

        let names: &[&str] = if more { &["Emoji", "Icon"] } else { &["Emoji", "Icon", "Image"] };
        let labels = NSArray::from_retained_slice(&names.iter().map(|n| NSString::from_str(n)).collect::<Vec<_>>());
        let tabs = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &labels,
                NSSegmentSwitchTracking::SelectOne,
                Some(self.as_any()),
                Some(sel!(iconPickerTab:)),
                mtm,
            )
        };
        let th = tabs.intrinsicContentSize().height;
        let trash = unsafe {
            NSButton::buttonWithImage_target_action(&ui::symbol("trash").unwrap_or_default(), Some(self.as_any()), Some(sel!(iconPickerRemove:)), mtm)
        };
        trash.setBordered(false);
        trash.setToolTip(Some(&NSString::from_str("Remove Icon")));
        trash.setContentTintColor(Some(&NSColor::labelColor()));
        if folder {
            // Arc's folder picker: an "Icon" title, and Remove while the folder has one.
            let title = ui::label(mtm, "Icon", &NSFont::boldSystemFontOfSize(13.0), &NSColor::labelColor());
            let tw = title.intrinsicContentSize().width.ceil() + 4.0;
            let tl = title.intrinsicContentSize().height.ceil();
            let whole = tw + if has_icon { rules::TRASH_GAP + 18.0 } else { 0.0 };
            let left = (SIZE - whole) / 2.0;
            title.setFrame(rect(left, rules::TABS_TOP + (th - tl) / 2.0, tw, tl));
            tabs.setFrame(rect(left, rules::TABS_TOP, rules::TABS_WIDTH, th));
            tabs.setHidden(true);
            trash.setFrame(rect(left + tw + rules::TRASH_GAP, rules::TABS_TOP + (th - 18.0) / 2.0, 18.0, 18.0));
            root.addSubview(&tabs);
            root.addSubview(&title);
            if has_icon {
                root.addSubview(&trash);
            }
        } else {
            let left = (SIZE - (rules::TABS_WIDTH + rules::TRASH_GAP + 18.0)) / 2.0;
            tabs.setFrame(rect(left, rules::TABS_TOP, rules::TABS_WIDTH, th));
            trash.setFrame(rect(left + rules::TABS_WIDTH + rules::TRASH_GAP, rules::TABS_TOP + (th - 18.0) / 2.0, 18.0, 18.0));
            root.addSubview(&tabs);
            root.addSubview(&trash);
        }
        if more {
            // The footer: a rule, then Inside Folder | Replace Folder, 220 pt wide in its middle.
            let replaces = match target {
                Target::Folder(id) => self.with_doc(|d| d.item(id).is_some_and(|f| f.folder_icon_replaces == Some(true))),
                _ => false,
            };
            let rule = ui::fill_box(mtm, rect(0.0, SIZE, SIZE, 1.0), None, 0.0);
            rule.setFillColor(&NSColor::separatorColor());
            root.addSubview(&rule);
            let places = NSArray::from_retained_slice(&[NSString::from_str("Inside Folder"), NSString::from_str("Replace Folder")]);
            let place = unsafe {
                NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                    &places,
                    NSSegmentSwitchTracking::SelectOne,
                    Some(self.as_any()),
                    Some(sel!(iconPickerPlace:)),
                    mtm,
                )
            };
            let ph = place.intrinsicContentSize().height;
            place.setFrame(rect((SIZE - rules::PLACE_WIDTH) / 2.0, SIZE + 1.0 + (rules::FOOTER_HEIGHT - 1.0 - ph) / 2.0, rules::PLACE_WIDTH, ph));
            place.setSelectedSegment(if replaces { 1 } else { 0 });
            root.addSubview(&place);
        }

        let field = NSTextField::textFieldWithString(&NSString::from_str(""), mtm);
        field.setBezeled(false);
        field.setBordered(false);
        field.setDrawsBackground(false);
        field.setFocusRingType(objc2_app_kit::NSFocusRingType::None);
        field.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        field.setPlaceholderString(Some(&NSString::from_str("Search")));
        field.setUsesSingleLineMode(true);
        if let Some(cell) = field.cell() {
            cell.setScrollable(true);
        }
        unsafe { field.setDelegate(Some(ProtocolObject::from_ref(self))) };

        let controller = NSViewController::new(mtm);
        controller.setView(&root);
        let popover = NSPopover::new(mtm);
        popover.setBehavior(NSPopoverBehavior::Transient);
        popover.setContentSize(NSSize::new(SIZE, height));
        popover.setContentViewController(Some(&controller));
        popover.setDelegate(Some(ProtocolObject::from_ref(self)));

        let tab = if folder { Tab::Icon } else { Tab::opening(picture.is_some() && !more, symbol.is_some()) };
        *self.ivars().icon_picker.picker.borrow_mut() = Some(IconPicker {
            popover: popover.clone(),
            target,
            tab,
            root: root.clone(),
            tabs,
            field: field.clone(),
            tab_views: Vec::new(),
            grid: None,
            scroll: None,
            empty: None,
            emoji,
            symbol,
            picture,
            scope: Scope::Suggested,
            scope_button: None,
        });
        self.show_icon_picker_tab(tab, true);

        // Under the header's icon, its arrow pointing up at it; over the dock's (Cra).
        // A button's coordinates run top-down: its bottom edge is MaxY.
        let (view, below) = match &anchor {
            Anchor::Header(v) | Anchor::Row(v) | Anchor::Tile(v) => (v.clone(), true),
            Anchor::Dock(v) => (v.clone(), false),
        };
        let edge = if below == view.isFlipped() { NSRectEdge::MaxY } else { NSRectEdge::MinY };
        let b = view.bounds();
        let at = match anchor {
            Anchor::Header(_) => rect(0.0, 0.0, b.size.height.min(b.size.width), b.size.height),
            // Under a row's icon, its arrow pointing up at it (Cra's iconRect).
            Anchor::Row(_) => rect(0.0, 0.0, 22.0_f64.min(b.size.width), b.size.height),
            Anchor::Dock(_) | Anchor::Tile(_) => b,
        };
        popover.showRelativeToRect_ofView_preferredEdge(at, &view, edge);
        // The search field takes the keys: the popover's own window, not the browser's.
        if let Some(window) = root.window() {
            window.makeKeyWindow();
            if tab != Tab::Image {
                window.makeFirstResponder(Some(&field));
            }
        }
    }

    /// Lays out `tab` under the tabs, the search emptied when `fresh`.
    fn show_icon_picker_tab(&self, tab: Tab, fresh: bool) {
        let mtm = self.mtm();
        let mut guard = self.ivars().icon_picker.picker.borrow_mut();
        let Some(p) = guard.as_mut() else { return };
        for v in p.tab_views.drain(..) {
            v.removeFromSuperview();
        }
        p.grid = None;
        p.scroll = None;
        p.empty = None;
        p.scope_button = None;
        p.tab = tab;
        p.tabs.setSelectedSegment(match tab {
            Tab::Emoji => 0,
            Tab::Icon => 1,
            Tab::Image => 2,
        });
        if fresh {
            p.field.setStringValue(&NSString::from_str(""));
        }
        let tabs_bottom = p.tabs.frame().origin.y + p.tabs.frame().size.height;
        if tab == Tab::Image {
            let picture = p.picture.clone();
            let views = image_tab(mtm, self.as_any(), tabs_bottom, picture);
            for v in &views {
                p.root.addSubview(v);
            }
            p.tab_views = views;
            return;
        }
        // The search field: a faint rounded box with a magnifier.
        let top = tabs_bottom + rules::SEARCH_TOP;
        let width = SIZE - 2.0 * rules::SEARCH_INSET;
        let boxed = NSBox::initWithFrame(NSBox::alloc(mtm), rect(rules::SEARCH_INSET, top, width, rules::SEARCH_HEIGHT));
        boxed.setBoxType(NSBoxType::Custom);
        boxed.setTitlePosition(NSTitlePosition::NoTitle);
        boxed.setBorderWidth(0.0);
        boxed.setCornerRadius(8.0);
        boxed.setFillColor(&NSColor::labelColor().colorWithAlphaComponent(0.07));
        p.root.addSubview(&boxed);
        let glass = NSImageView::initWithFrame(NSImageView::alloc(mtm), rect(rules::SEARCH_INSET + 8.0, top, 14.0, rules::SEARCH_HEIGHT));
        let config = objc2_app_kit::NSImageSymbolConfiguration::configurationWithPointSize_weight(13.0, unsafe { objc2_app_kit::NSFontWeightMedium });
        glass.setImage(ui::symbol("magnifyingglass").and_then(|i| i.imageWithSymbolConfiguration(&config)).as_deref());
        glass.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
        glass.setImageScaling(NSImageScaling::ScaleNone);
        p.root.addSubview(&glass);
        let fh = p.field.intrinsicContentSize().height.ceil();
        let fx = rules::SEARCH_INSET + 8.0 + 14.0 + 5.0;
        p.field.setFrame(rect(fx, top + (rules::SEARCH_HEIGHT - fh) / 2.0, rules::SEARCH_INSET + width - 8.0 - fx, fh));
        p.root.addSubview(&p.field);
        let mut views: Vec<Retained<NSView>> = vec![Retained::into_super(boxed.clone()), Retained::into_super(Retained::into_super(glass))];
        views.push(Retained::into_super(Retained::into_super(p.field.clone())));
        if tab == Tab::Icon {
            // The category menu's button beside the search field (Cra's scopeMenu): 4 pt apart, 27 pt square.
            let side = rules::SEARCH_HEIGHT;
            let narrower = width - 4.0 - side;
            boxed.setFrame(rect(rules::SEARCH_INSET, top, narrower, side));
            p.field.setFrame(rect(fx, top + (side - fh) / 2.0, rules::SEARCH_INSET + narrower - 8.0 - fx, fh));
            if fresh {
                let suggestions: Vec<String> = match p.target {
                    Target::Folder(_) => rules::folder_picker_suggestions(),
                    _ => rules::picker_symbols().into_iter().map(str::to_string).collect(),
                };
                let suggestions: Vec<&str> = suggestions.iter().map(String::as_str).collect();
                p.scope = self.symbol_catalog().opening_scope(p.symbol.as_deref(), &suggestions);
            }
            let button = unsafe { NSButton::buttonWithImage_target_action(&NSImage::new(), Some(self.as_any()), Some(sel!(iconPickerScopeMenu:)), mtm) };
            button.setBordered(false);
            button.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
            button.setToolTip(Some(&NSString::from_str("Symbol Category")));
            button.setFrame(rect(rules::SEARCH_INSET + narrower + 4.0, top, side, side));
            p.root.addSubview(&button);
            views.push(Retained::into_super(Retained::into_super(button.clone())));
            p.scope_button = Some(button);
        }

        let grid_top = top + rules::SEARCH_HEIGHT + rules::GRID_TOP;
        let bar = if tab == Tab::Emoji { 1.0 + rules::CATEGORY_HEIGHT + 4.0 } else { 0.0 };
        let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect(0.0, grid_top, SIZE, SIZE - grid_top - bar));
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        let grid = IconGrid::new(mtm, SIZE);
        scroll.setDocumentView(Some(&grid));
        p.root.addSubview(&scroll);
        views.push(Retained::into_super(scroll.clone()));

        let empty = ui::label(mtm, "", &NSFont::systemFontOfSize(13.0), &NSColor::secondaryLabelColor());
        empty.setAlignment(NSTextAlignment::Center);
        empty.setFrame(rect(0.0, grid_top + (SIZE - grid_top - bar) / 2.0 - 9.0, SIZE, 18.0));
        empty.setHidden(true);
        p.root.addSubview(&empty);
        views.push(Retained::into_super(Retained::into_super(empty.clone())));

        if tab == Tab::Emoji {
            let rule_y = SIZE - bar;
            let rule = ui::fill_box(mtm, rect(GRID_INSET, rule_y, SIZE - 2.0 * GRID_INSET, 1.0), None, 0.0);
            rule.setFillColor(&NSColor::separatorColor());
            p.root.addSubview(&rule);
            views.push(Retained::into_super(rule));
            let categories = rules::emoji_categories();
            let left = (SIZE - categories.len() as f64 * CELL) / 2.0;
            for (i, c) in categories.iter().enumerate() {
                let image = ui::symbol(c.symbol).unwrap_or_default();
                let b = unsafe { NSButton::buttonWithImage_target_action(&image, Some(self.as_any()), Some(sel!(iconPickerCategory:)), mtm) };
                b.setBordered(false);
                b.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
                b.setTag(i as isize);
                b.setToolTip(Some(&NSString::from_str(c.id)));
                b.setFrame(rect(left + i as f64 * CELL, rule_y + 1.0, CELL, rules::CATEGORY_HEIGHT));
                p.root.addSubview(&b);
                views.push(Retained::into_super(Retained::into_super(b)));
            }
        }
        p.tab_views = views;
        p.grid = Some(grid);
        p.scroll = Some(scroll);
        p.empty = Some(empty);
        drop(guard);
        self.show_icon_picker_scope();
        self.fill_icon_picker_grid(true);
    }

    /// The grid for the tab and what is typed; on opening, scrolled to the current icon.
    fn fill_icon_picker_grid(&self, opening: bool) {
        let (tab, query, emoji, symbol, scope) = {
            let guard = self.ivars().icon_picker.picker.borrow();
            let Some(p) = guard.as_ref() else { return };
            (p.tab, p.field.stringValue().to_string(), p.emoji.clone(), p.symbol.clone(), p.scope.clone())
        };
        let (cells, current, anchor, none): (Vec<GridCell>, Option<String>, Option<usize>, &str) = match tab {
            Tab::Emoji => {
                let cells: Vec<GridCell> = if query.trim().is_empty() {
                    rules::all_emoji().iter().copied().map(GridCell::Emoji).collect()
                } else {
                    rules::search_emoji(&query).into_iter().map(GridCell::Emoji).collect()
                };
                let anchor = if opening && query.trim().is_empty() { rules::row_anchor(&emoji) } else { None };
                (cells, Some(emoji), anchor, "No Emoji")
            }
            Tab::Icon => {
                let suggestions = self.icon_picker_suggestions();
                let suggestions: Vec<&str> = suggestions.iter().map(String::as_str).collect();
                let results = self.symbol_catalog().picker_results(&query, &scope, &suggestions);
                let anchor = if opening { symbol.as_ref().and_then(|s| results.iter().position(|r| r == s)) } else { None };
                (results.into_iter().map(GridCell::Symbol).collect(), symbol, anchor, "No Symbols")
            }
            Tab::Image => return,
        };
        let guard = self.ivars().icon_picker.picker.borrow();
        let Some(p) = guard.as_ref() else { return };
        let (Some(grid), Some(scroll), Some(empty)) = (&p.grid, &p.scroll, &p.empty) else { return };
        let count = cells.len();
        grid.show(cells, current.as_deref());
        empty.setStringValue(&NSString::from_str(none));
        empty.setHidden(count > 0);
        let visible = scroll.contentSize().height;
        let y = match (tab, anchor) {
            // The current emoji's row at the top, the current symbol in the middle.
            (Tab::Emoji, Some(i)) => (i / COLUMNS) as f64 * CELL,
            (Tab::Icon, Some(i)) => (i / COLUMNS) as f64 * CELL - (visible - CELL) / 2.0,
            _ => 0.0,
        };
        let max = (grid.frame().size.height - visible).max(0.0);
        grid.scrollPoint(NSPoint::new(0.0, y.clamp(0.0, max)));
    }

    pub(crate) fn icon_picker_typed(&self) {
        self.fill_icon_picker_grid(false);
    }

    /// The search field's keys: Return picks the first symbol a search finds; Esc clears a search,
    /// then closes the picker.
    pub(crate) fn icon_picker_key(&self, command: objc2::runtime::Sel) -> bool {
        let (tab, query, scope) = {
            let guard = self.ivars().icon_picker.picker.borrow();
            let Some(p) = guard.as_ref() else { return false };
            (p.tab, p.field.stringValue().to_string(), p.scope.clone())
        };
        if command == sel!(insertNewline:) {
            let suggestions = self.icon_picker_suggestions();
            let suggestions: Vec<&str> = suggestions.iter().map(String::as_str).collect();
            if tab == Tab::Icon
                && let Some(pick) = self.symbol_catalog().return_pick(&query, &scope, &suggestions)
            {
                self.set_space_icon(NewIcon::Symbol(pick));
            }
            return true;
        }
        if command == sel!(cancelOperation:) {
            match rules::escape(&query) {
                rules::Escape::ClearSearch => {
                    if let Some(p) = self.ivars().icon_picker.picker.borrow().as_ref() {
                        p.field.setStringValue(&NSString::from_str(""));
                    }
                    self.fill_icon_picker_grid(false);
                }
                rules::Escape::Close => self.close_icon_picker(),
            }
            return true;
        }
        false
    }

    /// The category menu's button shows the scope's symbol.
    fn show_icon_picker_scope(&self) {
        let guard = self.ivars().icon_picker.picker.borrow();
        let Some(p) = guard.as_ref() else { return };
        let Some(button) = &p.scope_button else { return };
        let name = self.symbol_catalog().scope_icon(&p.scope);
        let config = objc2_app_kit::NSImageSymbolConfiguration::configurationWithPointSize_weight(13.0, unsafe { objc2_app_kit::NSFontWeightMedium });
        let image = ui::symbol(&name).or_else(|| ui::symbol("square.grid.2x2")).and_then(|i| i.imageWithSymbolConfiguration(&config));
        button.setImage(image.as_deref());
    }

    /// The category menu: Suggested, All Symbols, then the SF Symbols app's categories, the scope
    /// in use checked; under its button.
    pub(crate) fn icon_picker_scope_menu(&self, button: &NSButton) {
        let mtm = self.mtm();
        let current = match self.ivars().icon_picker.picker.borrow().as_ref() {
            Some(p) => p.scope.clone(),
            None => return,
        };
        let menu = objc2_app_kit::NSMenu::new(mtm);
        let add = |title: &str, icon: &str, mark: &str, on: bool| {
            let item = ui::marked_item(mtm, &menu, title, sel!(iconPickerScope:), self.as_any(), mark);
            item.setImage(ui::symbol(icon).as_deref());
            item.setState(if on { objc2_app_kit::NSControlStateValueOn } else { objc2_app_kit::NSControlStateValueOff });
        };
        add("Suggested", "star", "suggested", current == Scope::Suggested);
        add("All Symbols", "square.grid.2x2", "all", current == Scope::All);
        let categories = self.symbol_catalog().categories();
        if !categories.is_empty() {
            menu.addItem(&objc2_app_kit::NSMenuItem::separatorItem(mtm));
        }
        for c in categories {
            add(&c.title, &c.icon, &format!("category:{}", c.id), current == Scope::Category(c.id.clone()));
        }
        let below = if button.isFlipped() { button.bounds().size.height + 4.0 } else { -4.0 };
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, below), Some(button));
    }

    /// A scope from the category menu: the grid shows it from the top, the search kept.
    pub(crate) fn icon_picker_scope_chosen(&self, mark: &str) {
        let scope = match mark {
            "suggested" => Scope::Suggested,
            "all" => Scope::All,
            other => match other.strip_prefix("category:") {
                Some(id) => Scope::Category(id.to_string()),
                None => return,
            },
        };
        match self.ivars().icon_picker.picker.borrow_mut().as_mut() {
            Some(p) if p.tab == Tab::Icon => p.scope = scope,
            _ => return,
        }
        self.show_icon_picker_scope();
        self.fill_icon_picker_grid(false);
        if let Some(p) = self.ivars().icon_picker.picker.borrow().as_ref()
            && let Some(window) = p.root.window()
        {
            window.makeFirstResponder(Some(&p.field));
        }
    }

    pub(crate) fn icon_picker_picked_cell(&self, icon: NewIcon) {
        self.set_space_icon(icon);
    }

    pub(crate) fn icon_picker_tab_chosen(&self, segment: isize) {
        let tab = match segment {
            0 => Tab::Emoji,
            1 => Tab::Icon,
            _ => Tab::Image,
        };
        self.show_icon_picker_tab(tab, true);
        let guard = self.ivars().icon_picker.picker.borrow();
        if let Some(p) = guard.as_ref()
            && tab != Tab::Image
            && let Some(window) = p.root.window()
        {
            window.makeFirstResponder(Some(&p.field));
        }
    }

    /// A category of the bar: the grid scrolls to its first emoji, the search cleared.
    pub(crate) fn icon_picker_category(&self, index: usize) {
        let Some(category) = rules::emoji_categories().get(index) else { return };
        let searching = self.ivars().icon_picker.picker.borrow().as_ref().is_some_and(|p| !p.field.stringValue().to_string().is_empty());
        if searching {
            if let Some(p) = self.ivars().icon_picker.picker.borrow().as_ref() {
                p.field.setStringValue(&NSString::from_str(""));
            }
            self.fill_icon_picker_grid(false);
        }
        let guard = self.ivars().icon_picker.picker.borrow();
        let Some(p) = guard.as_ref() else { return };
        let (Some(grid), Some(scroll)) = (&p.grid, &p.scroll) else { return };
        let max = (grid.frame().size.height - scroll.contentSize().height).max(0.0);
        grid.scrollPoint(NSPoint::new(0.0, ((category.start / COLUMNS) as f64 * CELL).min(max)));
    }

    /// Choose Image…: a picture from a file chooser, outside the picker's popover.
    pub(crate) fn icon_picker_choose_image(&self) {
        let Some(target) = self.ivars().icon_picker.picker.borrow().as_ref().map(|p| p.target) else { return };
        let panel = NSOpenPanel::openPanel(self.mtm());
        panel.setAllowsMultipleSelection(false);
        panel.setCanChooseDirectories(false);
        panel.setCanChooseFiles(true);
        #[allow(deprecated)]
        {
            let types: Vec<Retained<NSString>> = ["png", "svg", "jpg", "jpeg", "heic", "gif", "tiff", "webp", "pdf"].iter().map(|t| NSString::from_str(t)).collect();
            panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&types)));
        }
        let whose = if matches!(target, Target::Tab(_)) { "tab" } else { "space" };
        panel.setMessage(Some(&NSString::from_str(&format!("Choose a PNG or SVG for this {whose}'s icon"))));
        panel.setPrompt(Some(&NSString::from_str("Choose")));
        if panel.runModal() != objc2_app_kit::NSModalResponseOK {
            return;
        }
        let Some(url) = panel.URL() else { return };
        match normalized(&url) {
            Some(bytes) => self.set_icon_of(target, NewIcon::Picture(bytes)),
            None => self.icon_picker_unreadable(),
        }
    }

    /// A file dropped on the Image tab's tile.
    pub(crate) fn icon_picker_file(&self, url: &NSURL) {
        match normalized(url) {
            Some(bytes) => self.set_space_icon(NewIcon::Picture(bytes)),
            None => self.icon_picker_unreadable(),
        }
    }

    /// The Image tab says the file isn't a picture, if it is still open; a beep either way.
    fn icon_picker_unreadable(&self) {
        objc2_app_kit::NSBeep();
        let guard = self.ivars().icon_picker.picker.borrow();
        if let Some(p) = guard.as_ref()
            && p.tab == Tab::Image
            && let Some(note) = p.tab_views.iter().find_map(|v| v.downcast_ref::<NSTextField>().filter(|t| t.tag() == NOTE_TAG).map(objc2::Message::retain))
        {
            note.setStringValue(&NSString::from_str("That file isn't a picture ebrowser can read."));
            note.setTextColor(Some(&NSColor::systemRedColor()));
        }
    }

    /// The open picker's space, folder or tab takes `icon`, and the picker closes.
    pub(crate) fn set_space_icon(&self, icon: NewIcon) {
        let Some(target) = self.ivars().icon_picker.picker.borrow().as_ref().map(|p| p.target) else { return };
        self.set_icon_of(target, icon);
    }

    /// Inside Folder | Replace Folder in the open folder's picker: saved and drawn at once; the
    /// picker stays open.
    pub(crate) fn icon_picker_place(&self, replaces: bool) {
        let Some(Target::Folder(folder)) = self.ivars().icon_picker.picker.borrow().as_ref().map(|p| p.target) else { return };
        let changed = self.with_doc(|d| match d.item_mut(folder).filter(|f| f.is_folder()) {
            Some(f) if (f.folder_icon_replaces == Some(true)) != replaces => {
                f.set_folder_icon_replaces(replaces);
                true
            }
            _ => false,
        });
        if changed {
            self.save();
            // The picker stays open, and the sidebar waits for it: the glyph is redrawn where it is.
            self.repaint_folder_glyph(folder);
            self.reload_sidebar();
        }
    }

    fn set_icon_of(&self, target: Target, icon: NewIcon) {
        match target {
            Target::Space(space) => self.set_space_icon_of(space, icon),
            Target::Folder(folder) => {
                use ebrowser_core::sidebar::FolderIconPick;
                let pick = match icon {
                    NewIcon::Symbol(id) => FolderIconPick::from_picker_id(&id),
                    NewIcon::Emoji(e) => Some(FolderIconPick::Emoji(e)),
                    NewIcon::Picture(_) => return,
                    NewIcon::None => None,
                };
                self.close_icon_picker();
                let changed = self.with_doc(|d| match d.item_mut(folder).filter(|f| f.is_folder()) {
                    Some(f) => {
                        f.set_folder_icon_pick(pick);
                        true
                    }
                    None => false,
                });
                if changed {
                    self.save();
                    self.reload_sidebar();
                }
            }
            Target::Tab(tab) => self.set_tab_icon_of(tab, icon),
        }
    }

    /// A tab's own icon (Cra's TabCustomIcon): the pick drawn into a picture kept in the favicon
    /// cache under a key of its own, so every place that shows the tab's icon shows it; Remove goes
    /// back to the site's. The picture it had before is thrown away.
    fn set_tab_icon_of(&self, tab: Id, icon: NewIcon) {
        let stored = match &icon {
            NewIcon::None => None,
            other => match custom_icon_png(other) {
                Some((png, prefix)) => {
                    let key = format!("{prefix}{}", Id::new().to_string().to_lowercase());
                    self.ivars().favicons.store(&png, &key, true);
                    Some(key)
                }
                None => {
                    objc2_app_kit::NSBeep();
                    return;
                }
            },
        };
        self.close_icon_picker();
        let old = self.with_doc(|d| {
            let t = d.item_mut(tab).and_then(|i| i.tab_mut())?;
            std::mem::replace(&mut t.custom_icon_key, stored)
        });
        if let Some(old) = old.filter(|k| rules::is_custom_icon_key(k)) {
            self.ivars().favicons.forget(&old);
        }
        self.save();
        self.reload_sidebar();
    }

    /// Use Site Icon: the tab's own icon goes, and its site's shows again.
    pub(crate) fn reset_tab_icon(&self, tab: Id) {
        self.set_tab_icon_of(tab, NewIcon::None);
    }

    fn set_space_icon_of(&self, space: Id, icon: NewIcon) {
        self.close_icon_picker();
        let changed = self.with_doc(|d| {
            let Some(s) = d.space_mut(space) else { return false };
            let (emoji, symbol, picture) = match icon {
                NewIcon::Emoji(e) => (e, None, None),
                NewIcon::Symbol(n) => (String::new(), Some(n), None),
                NewIcon::Picture(b) => (String::new(), None, Some(b)),
                NewIcon::None => (String::new(), None, None),
            };
            s.emoji = emoji;
            s.symbol = symbol;
            s.icon_image = picture;
            true
        });
        if changed {
            self.save();
            self.reload_sidebar();
        }
    }

    /// Closes the picker, if open.
    pub(crate) fn close_icon_picker(&self) {
        let picker = self.ivars().icon_picker.picker.borrow_mut().take();
        if let Some(p) = picker {
            unsafe { p.popover.performClose(None) };
        }
        if self.ivars().sidebar_stale.replace(false) {
            self.reload_sidebar();
        }
    }

    /// The popover closed by itself (a click elsewhere, Esc in it).
    pub(crate) fn icon_picker_closed(&self, popover: &NSPopover) {
        let ours = self.ivars().icon_picker.picker.borrow().as_ref().is_some_and(|p| &*p.popover == popover);
        if ours {
            self.ivars().icon_picker.picker.borrow_mut().take();
            if self.ivars().sidebar_stale.replace(false) {
                self.reload_sidebar();
            }
        }
    }
}

/// The Image tab's note, found again to say a file couldn't be read.
const NOTE_TAG: isize = 0x1C0;

/// The Image tab: the tile, Choose Image… (or Choose Another…) and a note, centred under the tabs.
fn image_tab(mtm: MainThreadMarker, target: &AnyObject, top: f64, picture: Option<Vec<u8>>) -> Vec<Retained<NSView>> {
    let has = picture.is_some();
    let title = NSString::from_str(if has { "Choose Another…" } else { "Choose Image…" });
    let button = unsafe { NSButton::buttonWithTitle_target_action(&title, Some(target), Some(sel!(iconPickerChooseImage:)), mtm) };
    let bs = button.intrinsicContentSize();
    let note = ui::label(mtm, "Scaled down and kept in the space, so the file can go.", &NSFont::systemFontOfSize(11.0), &NSColor::secondaryLabelColor());
    note.setAlignment(NSTextAlignment::Center);
    note.setTag(NOTE_TAG);
    let nw = SIZE - 32.0;
    let nh = 30.0;
    let total = rules::IMAGE_TILE + 12.0 + bs.height + 12.0 + nh;
    let y = top + 6.0 + ((SIZE - top - 6.0) - total) / 2.0;
    let tile = ImageTile::new(mtm, rect((SIZE - rules::IMAGE_TILE) / 2.0, y, rules::IMAGE_TILE, rules::IMAGE_TILE), picture);
    button.setFrame(rect((SIZE - bs.width) / 2.0, y + rules::IMAGE_TILE + 12.0, bs.width, bs.height));
    note.setFrame(rect(16.0, y + rules::IMAGE_TILE + 12.0 + bs.height + 12.0, nw, nh));
    if let Some(cell) = note.cell() {
        cell.setWraps(true);
    }
    vec![
        Retained::into_super(tile),
        Retained::into_super(Retained::into_super(button)),
        Retained::into_super(Retained::into_super(note)),
    ]
}
