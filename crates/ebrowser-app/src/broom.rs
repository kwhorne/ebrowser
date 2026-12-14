//! Tidy's broom and the divider's squiggle (Cra's TidyButton, BroomGlyph and SquiggleLayer, after
//! Arc's SidebarTidyButton and SquiggleDivider): while Tidy works the broom sweeps, tipping from
//! the top of its handle, and the line before it becomes a sine wave travelling left.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, DefinedClass, MainThreadMarker, Message, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBezierPath, NSButton, NSColor, NSCompositingOperation, NSEvent, NSFont, NSGraphicsContext, NSLineCapStyle, NSTrackingArea, NSTrackingAreaOptions,
    NSView,
};

use ebrowser_core::palette::Rgba;
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{NSArray, NSNumber, NSPoint, NSRect, NSString};
use objc2_quartz_core::{
    CABasicAnimation, CAKeyframeAnimation, CALayer, CAMediaTiming, CAMediaTimingFunction, CAShapeLayer, CATransaction,
    kCAMediaTimingFunctionEaseInEaseOut, kCAMediaTimingFunctionEaseOut, kCAMediaTimingFunctionLinear,
};

/// The squiggle: a sine of 12.75 pt period, 3 pt amplitude, travelling left at 5 periods a second;
/// it grows in over 0.4 s.
const PERIOD: f64 = 12.75;
const AMPLITUDE: f64 = 3.0;
const CYCLES_PER_SECOND: f64 = 5.0;
const RAMP: f64 = 0.4;
/// One sweep: tips 31° from the top of the handle in 0.2 s, holds, swings 7° past upright and
/// settles, 0.9 s in all.
const SWEEP: f64 = 0.9;
/// The wave's flattening, after which the plain line comes back.
pub(crate) const ENDING: f64 = RAMP;
/// The broom's settle back upright, and the button's fade.
const SETTLE: f64 = 0.25;
const FADE: f64 = 0.15;
/// The sweep's keyframes: the angle (degrees, clockwise negative) at each fraction of a sweep.
const KEY_TIMES: [f64; 5] = [0.0, 0.22, 0.39, 0.72, 1.0];
const KEY_ANGLES: [f64; 5] = [0.0, -31.0, -31.0, 7.0, 0.0];

/// The broom: upright, sweeping since a time (Core Animation's clock), or settling back upright
/// from where a sweep since the first time stood at the second.
#[derive(Clone, Copy)]
pub(crate) enum Sweep {
    Still,
    Sweeping(f64),
    Settling(f64, f64),
}

/// The squiggle: waving since a time, or flattening from the second time.
#[derive(Clone, Copy)]
pub(crate) enum Wave {
    Running(f64),
    Flattening(f64, f64),
}

/// The broom's angle in radians `elapsed` seconds into sweeping, its easing as the sweep's.
fn sweep_angle(elapsed: f64) -> f64 {
    let t = (elapsed / SWEEP).rem_euclid(1.0);
    let i = KEY_TIMES.windows(2).position(|w| t >= w[0] && t <= w[1]).unwrap_or(0);
    let f = (t - KEY_TIMES[i]) / (KEY_TIMES[i + 1] - KEY_TIMES[i]);
    let eased = match i {
        0 => 1.0 - (1.0 - f) * (1.0 - f),
        1 => f,
        _ => f * f * (3.0 - 2.0 * f),
    };
    (KEY_ANGLES[i] + (KEY_ANGLES[i + 1] - KEY_ANGLES[i]) * eased).to_radians()
}

/// Fades `view` out from `ended` (Core Animation's clock), as Cra's button goes.
pub(crate) fn fade_out(view: &NSView, ended: f64) {
    view.setWantsLayer(true);
    view.setAlphaValue(0.0);
    let Some(layer) = view.layer() else { return };
    let fade = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
    unsafe {
        fade.setFromValue(Some(&number(1.0)));
        fade.setToValue(Some(&number(0.0)));
    }
    fade.setDuration(FADE);
    fade.setBeginTime(ended);
    layer.addAnimation_forKey(&fade, Some(&NSString::from_str("fade")));
}

/// The broom's box.
pub(crate) const BROOM: f64 = 14.0;
/// Where the broom's box starts in the Tidy button: where AppKit puts a leading image.
pub(crate) const LEAD: f64 = 0.0;
/// The top of the handle in the box's unit square (y up), where a hand holds it.
const PIVOT: (f64, f64) = (9.8 / 14.0, 1.0 - 1.2 / 14.0);

define_class!(
    /// A drawing over the divider; clicks go through to what is under it.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBTidyLayerView"]
    pub(crate) struct LayerView;

    impl LayerView {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }
);

pub(crate) struct HoverIvars {
    button: Retained<NSButton>,
    broom: Retained<LayerView>,
    title: String,
    font: Retained<NSFont>,
    rest: Rgba,
    hover: Rgba,
}

define_class!(
    /// Over the Tidy button and its broom: the pointer on them lights both up, as Cra's TidyButton
    /// (textSecondary to textPrimary). Clicks go through to the button.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBTidyHover"]
    #[ivars = HoverIvars]
    pub(crate) struct TidyHover;

    impl TidyHover {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _event: &NSEvent) {
            self.light(true);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _event: &NSEvent) {
            self.light(false);
        }

        /// Built under the pointer (the sidebar is rebuilt often), it starts lit (Cra #1546).
        #[unsafe(method(viewDidMoveToWindow))]
        fn did_move_to_window(&self) {
            if let Some(window) = self.window() {
                let at = self.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None);
                let b = self.bounds();
                self.light(at.x >= b.origin.x && at.y >= b.origin.y && at.x < b.origin.x + b.size.width && at.y < b.origin.y + b.size.height);
            }
        }
    }
);

impl TidyHover {
    /// Over `frame` (the button and its broom), lighting `button`'s `title` and the broom from the
    /// first ink to the second.
    pub(crate) fn new(mtm: MainThreadMarker, frame: NSRect, button: &NSButton, broom: &LayerView, title: &str, font: &NSFont, (rest, hover): (Rgba, Rgba)) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(HoverIvars {
            button: button.retain(),
            broom: broom.retain(),
            title: title.to_string(),
            font: font.retain(),
            rest,
            hover,
        });
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        let options = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
        let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, options, Some(&view as &AnyObject), None) };
        view.addTrackingArea(&area);
        view
    }

    fn light(&self, on: bool) {
        let i = self.ivars();
        let ink = if on { i.hover } else { i.rest };
        i.button.setAttributedTitle(&crate::ui::attributed(&i.title, ink, &i.font));
        set_ink(&i.broom, &crate::ui::ns_color(ink));
    }
}

/// The broom's colour, at once.
fn set_ink(view: &LayerView, ink: &NSColor) {
    let Some(layer) = view.layer().and_then(|l| unsafe { l.sublayers() }).and_then(|s| s.firstObject()) else { return };
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    layer.setBackgroundColor(Some(&ink.CGColor()));
    CATransaction::commit();
}

impl LayerView {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let view: Retained<Self> = unsafe { msg_send![Self::alloc(mtm), initWithFrame: frame] };
        view.setWantsLayer(true);
        view
    }
}

fn number(v: f64) -> Retained<AnyObject> {
    Retained::into_super(Retained::into_super(NSNumber::new_f64(v))).into()
}

fn timing(name: &objc2_quartz_core::CAMediaTimingFunctionName) -> Retained<CAMediaTimingFunction> {
    CAMediaTimingFunction::functionWithName(name)
}

/// Cra's broom, drawn after Arc's 14 pt template: an almost upright handle leaning right, a band,
/// and bristles fanning out to the bottom left. Black on clear, for a mask.
fn broom_image() -> Option<Retained<objc2_app_kit::NSImage>> {
    // Cra draws it top down; the bitmap here is bottom up.
    let p = |x: f64, y: f64| NSPoint::new(x, BROOM - y);
    crate::ui::drawn(BROOM, || {
        NSColor::blackColor().set();
        let handle = NSBezierPath::bezierPath();
        handle.setLineWidth(1.15);
        handle.setLineCapStyle(NSLineCapStyle::Round);
        handle.moveToPoint(p(9.8, 1.3));
        handle.lineToPoint(p(8.1, 6.7));
        handle.stroke();
        let band = NSBezierPath::bezierPath();
        band.moveToPoint(p(5.3, 6.9));
        band.lineToPoint(p(8.8, 6.6));
        band.lineToPoint(p(9.0, 7.5));
        band.lineToPoint(p(5.0, 7.8));
        band.closePath();
        band.fill();
        let head = NSBezierPath::bezierPath();
        head.moveToPoint(p(4.6, 8.2));
        head.lineToPoint(p(9.9, 8.0));
        head.curveToPoint_controlPoint1_controlPoint2(p(10.6, 12.3), p(10.4, 9.6), p(10.6, 11.0));
        head.lineToPoint(p(7.6, 12.1));
        head.curveToPoint_controlPoint1_controlPoint2(p(3.0, 10.3), p(5.8, 11.6), p(4.2, 11.0));
        head.curveToPoint_controlPoint1_controlPoint2(p(4.6, 8.2), p(3.6, 9.4), p(4.1, 8.7));
        head.closePath();
        head.fill();
        // Gaps between the bristles.
        if let Some(context) = NSGraphicsContext::currentContext() {
            context.setCompositingOperation(NSCompositingOperation::Clear);
        }
        let cuts = NSBezierPath::bezierPath();
        cuts.setLineWidth(0.4);
        cuts.moveToPoint(p(6.3, 10.0));
        cuts.lineToPoint(p(7.3, 12.4));
        cuts.moveToPoint(p(8.2, 9.8));
        cuts.lineToPoint(p(8.9, 12.5));
        cuts.stroke();
    })
}

/// A clear `BROOM` pt image: the Tidy button's room for the broom drawn over it.
pub(crate) fn room() -> Option<Retained<objc2_app_kit::NSImage>> {
    crate::ui::drawn(BROOM, || {})
}

/// The broom in `ink`, a `BROOM` pt box at `origin` (in a flipped list); sweeping since `since`
/// (Core Animation's clock), keeping its beat when the sidebar is rebuilt.
pub(crate) fn broom(mtm: MainThreadMarker, origin: (f64, f64), ink: &NSColor, sweep: Sweep) -> Retained<LayerView> {
    let view = LayerView::new(mtm, NSRect::new(NSPoint::new(origin.0, origin.1), objc2_foundation::NSSize::new(BROOM, BROOM)));
    let Some(host) = view.layer() else { return view };
    let layer = CALayer::new();
    let mask = CALayer::new();
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    layer.setAnchorPoint(CGPoint::new(PIVOT.0, PIVOT.1));
    layer.setBounds(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(BROOM, BROOM)));
    // The view's own layer is bottom up: the pivot's place in it.
    let flipped = view.isFlipped();
    layer.setPosition(CGPoint::new(BROOM * PIVOT.0, BROOM * if flipped { 1.0 - PIVOT.1 } else { PIVOT.1 }));
    mask.setFrame(layer.bounds());
    let scale = view.window().map_or(2.0, |w| w.backingScaleFactor());
    mask.setContentsScale(scale);
    if let Some(image) = broom_image() {
        unsafe { mask.setContents(Some(&image)) };
    }
    unsafe { layer.setMask(Some(&mask)) };
    layer.setBackgroundColor(Some(&ink.CGColor()));
    host.addSublayer(&layer);
    CATransaction::commit();
    if let Sweep::Settling(since, ended) = sweep {
        // Back to upright from wherever the sweep was.
        let settle = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform.rotation.z")));
        unsafe {
            settle.setFromValue(Some(&number(sweep_angle(ended - since))));
            settle.setToValue(Some(&number(0.0)));
        }
        settle.setDuration(SETTLE);
        settle.setBeginTime(ended);
        settle.setTimingFunction(Some(&*unsafe { timing(kCAMediaTimingFunctionEaseOut) }));
        layer.addAnimation_forKey(&settle, Some(&NSString::from_str("settle")));
    }
    if let Sweep::Sweeping(since) = sweep {
        let a = CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str("transform.rotation.z")));
        let values: Vec<Retained<AnyObject>> = KEY_ANGLES.iter().map(|a| number(a.to_radians())).collect();
        unsafe { a.setValues(Some(&NSArray::from_retained_slice(&values))) };
        let times: Vec<Retained<NSNumber>> = KEY_TIMES.iter().map(|t| NSNumber::new_f64(*t)).collect();
        a.setKeyTimes(Some(&NSArray::from_retained_slice(&times)));
        let functions = unsafe {
            [
                timing(kCAMediaTimingFunctionEaseOut),
                timing(kCAMediaTimingFunctionLinear),
                timing(kCAMediaTimingFunctionEaseInEaseOut),
                timing(kCAMediaTimingFunctionEaseInEaseOut),
            ]
        };
        a.setTimingFunctions(Some(&NSArray::from_retained_slice(&functions)));
        a.setDuration(SWEEP);
        a.setRepeatCount(f32::INFINITY);
        a.setBeginTime(since);
        layer.addAnimation_forKey(&a, Some(&NSString::from_str("sweep")));
    }
    view
}

/// The divider's line as a wave in `ink`, from `x0` to `x1` about `mid_y` (in a flipped list):
/// grown in over 0.4 s from when Tidy started (Core Animation's clock) and travelling left in step
/// with it, or flattening over 0.4 s from when it ended.
pub(crate) fn squiggle(mtm: MainThreadMarker, x0: f64, x1: f64, mid_y: f64, ink: &NSColor, wave_of: Wave) -> Retained<LayerView> {
    let (since, ended) = match wave_of {
        Wave::Running(since) => (since, None),
        Wave::Flattening(since, ended) => (since, Some(ended)),
    };
    let h = 2.0 * AMPLITUDE + 4.0;
    let width = (x1 - x0).max(0.0);
    let view = LayerView::new(mtm, NSRect::new(NSPoint::new(x0, mid_y - h / 2.0), objc2_foundation::NSSize::new(width, h)));
    let Some(host) = view.layer() else { return view };
    let wave = CAShapeLayer::new();
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    host.setMasksToBounds(true);
    let total = width + 2.0 * PERIOD;
    wave.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(total, h)));
    wave.setFillColor(None);
    wave.setLineWidth(1.0);
    wave.setStrokeColor(Some(&ink.CGColor()));
    // One point per 0.5 pt, the same count flat or waving, so the path animates point by point.
    let path = |amplitude: f64| {
        let p = CGMutablePath::new();
        let mid = h / 2.0;
        let none = std::ptr::null();
        unsafe {
            CGMutablePath::move_to_point(Some(&p), none, 0.0, mid);
            let mut x = 0.0;
            while x <= total {
                CGMutablePath::add_line_to_point(Some(&p), none, x, mid + amplitude * (2.0 * std::f64::consts::PI * x / PERIOD).sin());
                x += 0.5;
            }
        }
        p
    };
    let full = path(AMPLITUDE);
    let flat = path(0.0);
    wave.setPath(Some(if ended.is_some() { &flat } else { &full }));
    host.addSublayer(&wave);
    CATransaction::commit();
    // A CGPath is a Core Foundation object, which an animation takes as an id.
    let id = |p: &objc2_core_foundation::CFRetained<CGMutablePath>| unsafe { &*(objc2_core_foundation::CFRetained::as_ptr(p).as_ptr() as *const AnyObject) };
    let (from, to, begin, key) = match ended {
        None => (&flat, &full, since, "grow"),
        Some(ended) => (&full, &flat, ended, "flatten"),
    };
    let ramp = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("path")));
    unsafe {
        ramp.setFromValue(Some(id(from)));
        ramp.setToValue(Some(id(to)));
    }
    ramp.setDuration(RAMP);
    ramp.setBeginTime(begin);
    wave.addAnimation_forKey(&ramp, Some(&NSString::from_str(key)));
    // Leftward travel: the wave slides one period left, over and over.
    let travel = CABasicAnimation::animationWithKeyPath(Some(&NSString::from_str("transform.translation.x")));
    unsafe {
        travel.setFromValue(Some(&number(0.0)));
        travel.setToValue(Some(&number(-PERIOD)));
    }
    travel.setDuration(1.0 / CYCLES_PER_SECOND);
    travel.setRepeatCount(f32::INFINITY);
    travel.setBeginTime(since);
    wave.addAnimation_forKey(&travel, Some(&NSString::from_str("travel")));
    view
}
