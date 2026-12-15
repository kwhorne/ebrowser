//! Composed app icons (Settings ▸ Icon): one of ebrowser's marks on one background
//! (`ebrowser_core::app_icon`), drawn here and shown in the Dock and the app switcher. The pick is
//! kept in the data folder; a picture of one's own (Choose Image…) takes its place, and Use the
//! Default Icon goes back to the one in the app. Auto's is drawn again when the Mac's appearance
//! changes.

use ebrowser_core::app_icon::{self, Rgb};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSAttributedStringNSStringDrawing, NSBezierPath, NSColor, NSFont, NSFontAttributeName, NSForegroundColorAttributeName, NSGradient, NSImage};
use objc2_foundation::{NSAttributedString, NSDictionary, NSPoint, NSString};

use crate::{data_folder, ui};

/// The pick's file: "<mark>-<background>".
pub(crate) fn pick_file() -> std::path::PathBuf {
    data_folder().join("app-icon-pick")
}

/// The pick saved, if it is one.
pub(crate) fn saved_pick() -> Option<String> {
    let text = std::fs::read_to_string(pick_file()).ok()?;
    let id = text.trim().to_string();
    app_icon::parse(&id).is_some().then_some(id)
}

fn colour((r, g, b): Rgb) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)
}

/// `id` drawn at 1024 px, on Apple's grid: the shape fills 824 of 1024, centred.
pub(crate) fn draw(id: &str, dark: bool) -> Option<Retained<NSImage>> {
    let (mark, background) = app_icon::parse(id)?;
    let shown = app_icon::shown_background(background, dark);
    let (top, bottom) = app_icon::background_colours(shown);
    let ink = colour(app_icon::mark_colour_on(mark, shown));
    let side = 512.0;
    ui::drawn(side, || {
        let inset = side * 100.0 / 1024.0;
        let w = side - 2.0 * inset;
        let shape = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(ui::rect(inset, inset, w, w), w * 0.225, w * 0.225);
        if let Some(gradient) = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &colour(top), &colour(bottom)) {
            gradient.drawInBezierPath_angle(&shape, -90.0);
        }
        let font = NSFont::systemFontOfSize_weight(w * 0.70, unsafe { objc2_app_kit::NSFontWeightBold });
        let font = font
            .fontDescriptor()
            .fontDescriptorWithDesign(unsafe { objc2_app_kit::NSFontDescriptorSystemDesignRounded })
            .and_then(|d| NSFont::fontWithDescriptor_size(&d, w * 0.70))
            .unwrap_or(font);
        let keys = unsafe { [NSForegroundColorAttributeName, NSFontAttributeName] };
        let values: [&AnyObject; 2] = [&ink, &font];
        let attrs = NSDictionary::from_slices(&keys, &values);
        let text = unsafe { NSAttributedString::initWithString_attributes(NSAttributedString::alloc(), &NSString::from_str("e"), Some(&attrs)) };
        let s = text.size();
        text.drawAtPoint(NSPoint::new(side / 2.0 - s.width / 2.0, side / 2.0 - s.height / 2.0 + w * 0.03));
    })
}

/// The icon the Dock shows now for the saved pick, if there is one.
pub(crate) fn picked_image(mtm: MainThreadMarker) -> Option<Retained<NSImage>> {
    draw(&saved_pick()?, ui::system_dark(mtm))
}
