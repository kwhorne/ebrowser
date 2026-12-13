//! Arc's folder glyph (Cra's FolderGlyphView): a back panel with its tab and a front panel, each a
//! shape layer, outlined in the tint and filled; the folder's icon printed on the front. Opening
//! turns both panels in perspective about their bottom-left hinge, as Arc's do: the front leans
//! toward you, the back away, each shaded darker as it turns; closing turns them back.

use std::cell::Cell;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSColor, NSImage, NSView};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGMutablePath, CGPath};
use objc2_foundation::{NSArray, NSRect};
use objc2_quartz_core::{CAGradientLayer, CALayer, CAShapeLayer, CATransaction, CATransform3D};

/// The glyph's side in points.
pub(crate) const SIDE: f64 = 16.0;

pub(crate) struct GlyphLayers {
    icon: Retained<CALayer>,
    back_holder: Retained<CALayer>,
    back: Retained<CAShapeLayer>,
    back_shade: Retained<CAGradientLayer>,
    back_shade_mask: Retained<CAShapeLayer>,
    front: Retained<CALayer>,
    front_panel: Retained<CAShapeLayer>,
    front_shade: Retained<CAGradientLayer>,
    front_shade_mask: Retained<CAShapeLayer>,
    front_hole: Retained<CAShapeLayer>,
    mark: Retained<CALayer>,
    /// The icon alone in the glyph's place (More folder icons' Replace Folder).
    alone: Retained<CALayer>,
    /// Arc's peeked folder: three 2 pt dots on a 4 pt pitch in the closed body.
    dots: Retained<CAShapeLayer>,
}

pub(crate) struct GlyphIvars {
    layers: GlyphLayers,
    expanded: Cell<bool>,
    /// Whether the folder keeps tabs in sight while closed, and whether an icon is on it: Arc's dots
    /// show on a closed, peeked folder without one.
    peeked: Cell<bool>,
    marked: Cell<bool>,
}

define_class!(
    /// The glyph, on a folder's row; clicks go through to the row.
    #[unsafe(super(NSView, objc2_app_kit::NSResponder, objc2_foundation::NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "EBFolderGlyph"]
    #[ivars = GlyphIvars]
    pub(crate) struct FolderGlyph;

    impl FolderGlyph {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _point: objc2_foundation::NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }

        /// The turn, a run loop pass after the glyph was first drawn.
        #[unsafe(method(turnPanels:))]
        fn turn_panels(&self, _sender: Option<&AnyObject>) {
            self.apply(true);
        }
    }
);

fn cg(r: (f64, f64, f64, f64)) -> CGRect {
    CGRect::new(CGPoint::new(r.0, r.1), CGSize::new(r.2, r.3))
}

fn any(c: &NSColor) -> Retained<AnyObject> {
    unsafe { Retained::cast_unchecked::<AnyObject>(c.CGColor()) }
}

/// Arc's turn: perspective, then a slide right and a turn about the vertical axis; each panel then
/// turns about its hinge, the back by `back` degrees and the front by `front`.
fn turned(open: bool, about_x: f64) -> CATransform3D {
    let mut t = unsafe { objc2_quartz_core::CATransform3DIdentity };
    t.m34 = -0.0029129464;
    let t = t.translate(if open { 3.0 } else { 0.0 }, 0.0, 0.0);
    let t = t.rotate(if open { 32.0_f64.to_radians() } else { 0.0 }, 0.0, 1.0, 0.0);
    t.rotate(if open { about_x.to_radians() } else { 0.0 }, 1.0, 0.0, 0.0)
}

impl FolderGlyph {
    /// A glyph `frame` in size, the 16 pt icon in its middle, closed or open.
    pub(crate) fn new(mtm: MainThreadMarker, frame: NSRect, expanded: bool) -> Retained<Self> {
        let layers = GlyphLayers {
            icon: CALayer::new(),
            back_holder: CALayer::new(),
            back: CAShapeLayer::new(),
            back_shade: CAGradientLayer::new(),
            back_shade_mask: CAShapeLayer::new(),
            front: CALayer::new(),
            front_panel: CAShapeLayer::new(),
            front_shade: CAGradientLayer::new(),
            front_shade_mask: CAShapeLayer::new(),
            front_hole: CAShapeLayer::new(),
            mark: CALayer::new(),
            alone: CALayer::new(),
            dots: CAShapeLayer::new(),
        };
        let this = Self::alloc(mtm).set_ivars(GlyphIvars { layers, expanded: Cell::new(expanded), peeked: Cell::new(false), marked: Cell::new(false) });
        let view: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        view.setWantsLayer(true);
        view.build();
        view.layout_layers();
        view.apply(false);
        view
    }

    fn build(&self) {
        let l = &self.ivars().layers;
        let black = |a: f64| any(&NSColor::colorWithWhite_alpha(0.0, a));
        // Arc: black from clear to 0.36 across the back, to 0.15 across the front.
        unsafe {
            l.back_shade.setColors(Some(&NSArray::from_retained_slice(&[black(0.0), black(0.36)])));
            l.back_shade.setMask(Some(&l.back_shade_mask));
            l.front_shade.setColors(Some(&NSArray::from_retained_slice(&[black(0.0), black(0.15)])));
            l.front_shade.setMask(Some(&l.front_shade_mask));
        }
        l.back_shade.setStartPoint(CGPoint::new(0.0, 0.0));
        l.back_shade.setEndPoint(CGPoint::new(0.6, 1.0));
        l.front_shade.setStartPoint(CGPoint::new(0.1, 0.0));
        l.front_shade.setEndPoint(CGPoint::new(0.9, 1.0));
        l.back.addSublayer(&l.back_shade);
        l.front.addSublayer(&l.front_panel);
        // The mark is the panel's: it turns, hinges and shades with it.
        l.front.addSublayer(&l.mark);
        l.front.addSublayer(&l.front_shade);
        for layer in [&*l.back as &CALayer, &l.front, &l.front_hole] {
            // Hinged on the bottom-left corner.
            layer.setAnchorPoint(CGPoint::new(0.0, 1.0));
        }
        l.front_hole.setFillRule(unsafe { objc2_quartz_core::kCAFillRuleEvenOdd });
        l.front_hole.setFillColor(Some(&NSColor::blackColor().CGColor()));
        l.back_holder.addSublayer(&l.back);
        // Everything of the back but what the front panel covers, so a see-through front shows
        // no back behind it.
        unsafe { l.back_holder.setMask(Some(&l.front_hole)) };
        l.icon.addSublayer(&l.back_holder);
        l.icon.addSublayer(&l.front);
        l.mark.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityResizeAspect });
        l.alone.setContentsGravity(unsafe { objc2_quartz_core::kCAGravityResizeAspect });
        l.alone.setHidden(true);
        l.icon.addSublayer(&l.alone);
        l.dots.setHidden(true);
        if let Some(root) = self.layer() {
            root.addSublayer(&l.icon);
            root.addSublayer(&l.dots);
        }
    }

    /// Cra's geometry (top-down, the view being flipped), on whole pixels at 2x.
    fn layout_layers(&self) {
        let l = &self.ivars().layers;
        let scale = self.window().map(|w| w.backingScaleFactor()).unwrap_or(2.0);
        let px = |v: f64| (v * scale).round() / scale;
        let (w, h) = (SIDE, SIDE);
        let b = self.bounds();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for layer in [
            &*l.icon,
            &l.back_holder,
            &l.back,
            &l.back_shade,
            &l.back_shade_mask,
            &l.front,
            &l.front_panel,
            &l.front_shade,
            &l.front_shade_mask,
            &l.front_hole,
            &l.mark,
            &l.alone,
            &l.dots,
        ] {
            layer.setContentsScale(scale);
        }
        l.icon.setFrame(cg((px((b.size.width - w) / 2.0), px((b.size.height - h) / 2.0), w, h)));
        let r = (w / 7.0).round();
        let tab_h = px((h * 0.25).round());
        let t = (tab_h / 1.5).floor();
        let line = px(1.25);
        let path = CGMutablePath::new();
        let p = Some(&*path);
        let none = std::ptr::null();
        let pi = std::f64::consts::PI;
        unsafe {
            CGMutablePath::move_to_point(p, none, r, 0.0);
            CGMutablePath::add_line_to_point(p, none, px(0.41 * w), 0.0);
            CGMutablePath::add_line_to_point(p, none, px(0.58 * w), t);
            CGMutablePath::add_line_to_point(p, none, w - r, t);
            CGMutablePath::add_arc(p, none, w - r, t + r, r, -pi / 2.0, 0.0, false);
            CGMutablePath::add_line_to_point(p, none, w, h - r);
            CGMutablePath::add_arc(p, none, w - r, h - r, r, 0.0, pi / 2.0, false);
            CGMutablePath::add_line_to_point(p, none, r, h);
            CGMutablePath::add_arc(p, none, r, h - r, r, pi / 2.0, pi, false);
            CGMutablePath::add_line_to_point(p, none, 0.0, r);
            CGMutablePath::add_arc(p, none, r, r, r, pi, 1.5 * pi, false);
        }
        CGMutablePath::close_subpath(p);
        l.back.setBounds(cg((0.0, 0.0, w, h)));
        l.back.setPosition(CGPoint::new(0.0, h));
        l.back.setPath(Some(&path));
        l.back.setLineWidth(line);
        l.back_shade.setFrame(l.back.bounds());
        l.back_shade_mask.setFrame(l.back.bounds());
        l.back_shade_mask.setPath(Some(&path));
        let front = (0.0, tab_h, w, h - tab_h);
        l.front.setBounds(cg((0.0, 0.0, front.2, front.3)));
        l.front.setPosition(CGPoint::new(front.0, front.1 + front.3));
        let panel: objc2_core_foundation::CFRetained<CGPath> = unsafe { CGPath::with_rounded_rect(l.front.bounds(), r, r, none) };
        l.front_panel.setFrame(l.front.bounds());
        l.front_panel.setPath(Some(&panel));
        l.front_panel.setLineWidth(line);
        l.front_shade.setFrame(l.front.bounds());
        l.front_shade_mask.setFrame(l.front.bounds());
        l.front_shade_mask.setPath(Some(&panel));
        // In the holder's space (the icon's), everything but the front panel; the margin keeps the
        // turned square over the whole glyph.
        l.back_holder.setFrame(cg((0.0, 0.0, w, h)));
        l.front_hole.setBounds(l.front.bounds());
        l.front_hole.setPosition(l.front.position());
        let hole = CGMutablePath::new();
        let fb = l.front.bounds();
        unsafe {
            CGMutablePath::add_rect(Some(&hole), none, cg((fb.origin.x - w, fb.origin.y - h, fb.size.width + 2.0 * w, fb.size.height + 2.0 * h)));
            CGMutablePath::add_path(Some(&hole), none, Some(&panel));
        }
        l.front_hole.setPath(Some(&hole));
        // The mark: as tall as the front allows, less 2.5 pt, in its middle.
        let side = (fb.size.width.min(fb.size.height) - 2.5).max(0.0);
        l.mark.setBounds(cg((0.0, 0.0, side, side)));
        l.mark.setPosition(CGPoint::new(fb.size.width / 2.0, fb.size.height / 2.0));
        l.alone.setFrame(cg((0.0, 0.0, w, h)));
        // In the middle of the closed front panel, on whole points (Cra's dotPath).
        l.dots.setFrame(b);
        let dots = CGMutablePath::new();
        let y = (l.icon.frame().origin.y + front.1 + front.3 / 2.0).floor() - 1.0;
        for i in -1..=1 {
            let x = (b.size.width / 2.0).floor() + f64::from(i) * 4.0 - 1.0;
            unsafe { CGMutablePath::add_ellipse_in_rect(Some(&dots), none, cg((x, y, 2.0, 2.0))) };
        }
        l.dots.setPath(Some(&dots));
        CATransaction::commit();
    }

    /// The panels' colours and the mark (the folder's icon drawn in its colour, None for none); with
    /// `replaces` the mark stands alone in the glyph's 16 pt square and the folder isn't drawn.
    pub(crate) fn colour(&self, tint: &NSColor, fill: &NSColor, back: &NSColor, mark: Option<&NSImage>, replaces: bool) {
        let l = &self.ivars().layers;
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        l.back.setFillColor(Some(&back.CGColor()));
        l.front_panel.setFillColor(Some(&fill.CGColor()));
        for s in [&l.back, &l.front_panel] {
            s.setStrokeColor(Some(&tint.CGColor()));
        }
        let replaced = replaces && mark.is_some();
        unsafe {
            l.mark.setContents(mark.filter(|_| !replaced).map(|m| m as &AnyObject));
            l.alone.setContents(mark.filter(|_| replaced).map(|m| m as &AnyObject));
        }
        l.mark.setHidden(mark.is_none() || replaced);
        l.alone.setHidden(!replaced);
        l.back_holder.setHidden(replaced);
        l.front.setHidden(replaced);
        l.dots.setFillColor(Some(&tint.CGColor()));
        self.ivars().marked.set(mark.is_some());
        self.update_dots();
        CATransaction::commit();
    }

    /// Whether the closed folder keeps tabs in sight under it: Arc's three dots.
    pub(crate) fn set_peeked(&self, peeked: bool) {
        self.ivars().peeked.set(peeked);
        self.update_dots();
    }

    fn update_dots(&self) {
        let i = self.ivars();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        i.layers.dots.setHidden(!i.peeked.get() || i.expanded.get() || i.marked.get());
        CATransaction::commit();
    }

    /// Opens or closes the glyph, turning its panels when `animated` (Core Animation's quarter
    /// second). A new glyph turns once it has been drawn as it was: set in the same pass, the two
    /// states would fold into one and nothing would turn.
    pub(crate) fn show(&self, expanded: bool, animated: bool) {
        if self.ivars().expanded.replace(expanded) == expanded {
            return;
        }
        if animated {
            unsafe {
                let _: () = msg_send![self, performSelector: objc2::sel!(turnPanels:), withObject: std::ptr::null::<AnyObject>(), afterDelay: 0.0_f64];
            }
        } else {
            self.apply(false);
        }
    }

    fn apply(&self, animated: bool) {
        let l = &self.ivars().layers;
        let open = self.ivars().expanded.get();
        CATransaction::begin();
        CATransaction::setDisableActions(!animated);
        l.back.setTransform(turned(open, 28.0));
        let front = turned(open, -30.0);
        l.front.setTransform(front);
        l.front_hole.setTransform(front);
        l.front_shade.setOpacity(if open { 1.0 } else { 0.0 });
        l.back_shade.setOpacity(if open { 1.0 } else { 0.2 });
        CATransaction::commit();
        self.update_dots();
    }
}
