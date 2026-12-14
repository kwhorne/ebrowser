//! A space's colours as the sidebar draws them: Cra's `SpaceTheme.presets`, `SpaceGradient`
//! (Oklab blending along Arc's 45° axis), `HexColor`, and the palette its `fixedPalette` builds
//! (gradient stops with their opacity, text and fill tones). The app only turns these into
//! NSColors.

use crate::theme::SpaceTheme;

/// sRGB, each channel 0...1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub const fn new(r: f64, g: f64, b: f64, a: f64) -> Rgba {
        Rgba { r, g, b, a }
    }

    pub const fn white(a: f64) -> Rgba {
        Rgba::new(1.0, 1.0, 1.0, a)
    }

    pub const fn black(a: f64) -> Rgba {
        Rgba::new(0.0, 0.0, 0.0, a)
    }

    /// "#RRGGBB" (opacity left out).
    pub fn hex(&self) -> String {
        let c = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!("#{:02X}{:02X}{:02X}", c(self.r), c(self.g), c(self.b))
    }

    fn with_alpha(self, a: f64) -> Rgba {
        Rgba { a, ..self }
    }

    /// Straight sRGB interpolation toward `other`, as SwiftUI's blendedToward does.
    fn toward(self, other: Rgba, t: f64) -> Rgba {
        let k = t.clamp(0.0, 1.0);
        Rgba::new(
            self.r + (other.r - self.r) * k,
            self.g + (other.g - self.g) * k,
            self.b + (other.b - self.b) * k,
            self.a + (other.a - self.a) * k,
        )
    }
}

/// Cra's `HexColor`.
pub mod hex {
    use super::Rgba;

    /// "#RRGGBB" or "RRGGBB".
    pub fn components(hex: &str) -> Option<Rgba> {
        let s = hex.trim();
        let s = s.strip_prefix('#').unwrap_or(s);
        if s.len() != 6 {
            return None;
        }
        let v = u32::from_str_radix(s, 16).ok()?;
        let c = |shift: u32| f64::from((v >> shift) & 0xff) / 255.0;
        Some(Rgba::new(c(16), c(8), c(0), 1.0))
    }

    pub fn luminance(hex: &str) -> Option<f64> {
        components(hex).map(|c| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b)
    }

    pub(crate) fn or_grey(hex: &str) -> Rgba {
        components(hex).unwrap_or(Rgba::new(0.5, 0.5, 0.5, 1.0))
    }
}

/// Hue, saturation and brightness, each 0...1.
pub fn hsb(c: Rgba) -> (f64, f64, f64) {
    let (r, g, b) = (c.r, c.g, c.b);
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = mx - mn;
    let mut h = 0.0;
    if d > 0.00001 {
        h = if mx == r {
            ((g - b) / d) % 6.0
        } else if mx == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h /= 6.0;
        if h < 0.0 {
            h += 1.0;
        }
    }
    (h, if mx > 0.0 { d / mx } else { 0.0 }, mx)
}

pub fn from_hsb(h: f64, s: f64, v: f64) -> Rgba {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match (i as i64).rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Rgba::new(r, g, b, 1.0)
}

/// Arc's light-theme ink: the colour at 13.5 % of its brightness, a touch more saturated.
pub fn ink(hex_color: &str) -> Rgba {
    let (h, s, v) = hsb(hex::or_grey(hex_color));
    from_hsb(h, (s + 0.10).min(1.0), v * 0.135)
}

/// Arc's toolbar band: the first theme colour, shaded.
pub fn toolbar_color(hex_color: &str, dark: bool) -> Rgba {
    let (h, mut s, mut v) = hsb(hex::or_grey(hex_color));
    if dark {
        s *= 0.6;
        v *= 0.8;
    } else {
        s = (s + 0.10).min(1.0);
        v *= 0.46;
    }
    from_hsb(h, s, v)
}

/// Cra's `SpaceGradient`: the theme's colours along Arc's 45° axis, blended in Oklab.
pub mod gradient {
    use super::Rgba;

    pub const ANGLE: f64 = 45.0;
    /// The end point's share of the way to the far corner.
    pub const REACH: f64 = 0.76;
    /// How many colours the sidebar's gradient is drawn with.
    pub const SAMPLE_COUNT: usize = 9;

    /// The axis in points from the top-left corner, y down.
    pub fn axis(width: f64, height: f64) -> ((f64, f64), (f64, f64)) {
        let d = REACH * (width.max(0.0) + height.max(0.0)) / 2.0;
        ((0.0, 0.0), (d, d))
    }

    /// The axis' end as a share of the width and height, from the top-left corner, y down.
    pub fn unit_end(width: f64, height: f64) -> (f64, f64) {
        let (w, h) = (width.max(0.0), height.max(0.0));
        let n = w * w + h * h;
        if n <= 0.0 {
            return (1.0, 1.0);
        }
        let d = axis(w, h).1.0;
        (2.0 * d * w / n, 2.0 * d * h / n)
    }

    /// Where a point falls along the axis, 0...1.
    pub fn position(x: f64, y: f64, width: f64, height: f64) -> f64 {
        let (s, e) = axis(width, height);
        let (dx, dy) = (e.0 - s.0, e.1 - s.1);
        let len2 = dx * dx + dy * dy;
        if len2 <= 0.0 {
            return 0.0;
        }
        (((x - s.0) * dx + (y - s.1) * dy) / len2).clamp(0.0, 1.0)
    }

    pub fn mix(x: Rgba, y: Rgba, t: f64) -> Rgba {
        let k = t.clamp(0.0, 1.0);
        if k == 0.0 {
            return x;
        }
        if k == 1.0 {
            return y;
        }
        let (p, q) = (Oklab::from(x), Oklab::from(y));
        let c = Oklab { l: p.l + (q.l - p.l) * k, a: p.a + (q.a - p.a) * k, b: p.b + (q.b - p.b) * k }.rgb();
        Rgba::new(c.0, c.1, c.2, x.a + (y.a - x.a) * k)
    }

    pub fn color(stops: &[Rgba], t: f64) -> Rgba {
        match stops {
            [] => Rgba::new(0.0, 0.0, 0.0, 0.0),
            [only] => *only,
            _ => {
                let p = t.clamp(0.0, 1.0) * (stops.len() - 1) as f64;
                let i = (p as usize).min(stops.len() - 2);
                mix(stops[i], stops[i + 1], p - i as f64)
            }
        }
    }

    /// The tab switcher's fill behind the picked card (Cra's switcherHighlight): the space's
    /// accent at a fixed lightness, greys kept grey, anything with a clear hue near Arc's full
    /// saturation; see-through on the dark switcher.
    pub fn switcher_highlight(color: Rgba, dark: bool) -> Rgba {
        let lab = Oklab::from(color);
        let chroma = (lab.a * lab.a + lab.b * lab.b).sqrt();
        let hue = lab.b.atan2(lab.a);
        let l = if dark { 0.60 } else { 0.885 };
        let target = max_chroma(l, hue) * if dark { 0.87 } else { 0.5 } * (chroma / 0.03).min(1.0);
        let c = Oklab { l, a: target * hue.cos(), b: target * hue.sin() }.rgb();
        Rgba::new(c.0, c.1, c.2, if dark { 0.48 } else { 1.0 })
    }

    /// The most chroma `hue` takes at lightness `l` inside sRGB.
    fn max_chroma(l: f64, hue: f64) -> f64 {
        let (mut lo, mut hi) = (0.0, 0.4);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if (Oklab { l, a: mid * hue.cos(), b: mid * hue.sin() }).in_gamut() { lo = mid } else { hi = mid }
        }
        lo
    }

    pub fn samples(stops: &[Rgba], count: usize) -> Vec<Rgba> {
        let n = count.max(2);
        (0..n).map(|i| color(stops, i as f64 / (n - 1) as f64)).collect()
    }

    struct Oklab {
        l: f64,
        a: f64,
        b: f64,
    }

    impl From<Rgba> for Oklab {
        fn from(c: Rgba) -> Oklab {
            fn lin(v: f64) -> f64 {
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            }
            let (r, g, b) = (lin(c.r), lin(c.g), lin(c.b));
            let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
            let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
            let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
            Oklab {
                l: 0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
                a: 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
                b: 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
            }
        }
    }

    impl Oklab {
        fn linear(&self) -> (f64, f64, f64) {
            let l = (self.l + 0.3963377774 * self.a + 0.2158037573 * self.b).powi(3);
            let m = (self.l - 0.1055613458 * self.a - 0.0638541728 * self.b).powi(3);
            let s = (self.l - 0.0894841775 * self.a - 1.2914855480 * self.b).powi(3);
            (
                4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
                -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
                -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
            )
        }

        fn in_gamut(&self) -> bool {
            let (r, g, b) = self.linear();
            [r, g, b].iter().all(|v| (0.0..=1.0).contains(v))
        }

        fn rgb(&self) -> (f64, f64, f64) {
            let l = (self.l + 0.3963377774 * self.a + 0.2158037573 * self.b).powi(3);
            let m = (self.l - 0.1055613458 * self.a - 0.0638541728 * self.b).powi(3);
            let s = (self.l - 0.0894841775 * self.a - 1.2914855480 * self.b).powi(3);
            fn enc(v: f64) -> f64 {
                let x = v.clamp(0.0, 1.0);
                if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
            }
            (
                enc(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
                enc(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
                enc(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s),
            )
        }
    }
}

// MARK: - Themes

impl SpaceTheme {
    /// Cra's presets, which new spaces take in turn: dark ones first, then lighter Arc-style ones.
    pub fn presets() -> Vec<(&'static str, SpaceTheme)> {
        vec![
            ("Ink", SpaceTheme::new(&["#1C242B", "#3A3660"], 0.85, 0.18, "dark")),
            ("Wall", SpaceTheme::new(&["#1C1712", "#2E2620"], 0.9, 0.22, "dark")),
            ("Phantom", SpaceTheme::new(&["#181818", "#262626"], 0.9, 0.12, "dark")),
            ("Moss", SpaceTheme::new(&["#0F2420", "#2F6F5E"], 0.75, 0.18, "dark")),
            ("Ember", SpaceTheme::new(&["#2A1A14", "#A2481D"], 0.7, 0.2, "dark")),
            ("Gold", SpaceTheme::new(&["#2A2310", "#7A5C0F"], 0.75, 0.2, "dark")),
            ("Brand", SpaceTheme::new(&["#241C3A", "#6944AE"], 0.75, 0.18, "dark")),
            ("Citrus", SpaceTheme::new(&["#F8D558", "#A4F554"], 0.45, 0.25, "light")),
            ("Blossom", SpaceTheme::new(&["#C7CAFF", "#FFE5E5"], 0.5, 0.1, "light")),
            ("Parchment", SpaceTheme::new(&["#F4F1EA", "#E6DCC8"], 0.6, 0.15, "light")),
        ]
    }

    /// The preset a space made now takes, given how many there are.
    pub fn preset_for_new_space(space_count: usize) -> SpaceTheme {
        let presets = SpaceTheme::presets();
        presets[space_count % presets.len()].1.clone()
    }

    /// Arc's one-colour opacity over its material: α = 0.19 + 0.55·intensity.
    pub fn solid_alpha(intensity: f64) -> f64 {
        0.19 + 0.55 * intensity.clamp(0.0, 1.0)
    }

    /// Drawn as Arc draws a theme made in its editor: the colours at `solid_alpha` over Arc's material.
    pub fn drawn_over_material(&self) -> bool {
        self.solid || (self.vibrant && self.key.is_some())
    }

    /// Light or Dark as they are; Auto by the first colour's lightness.
    pub fn is_dark(&self) -> bool {
        let by_colour = || self.colors.first().and_then(|c| hex::luminance(c)).unwrap_or(1.0) < 0.45;
        let picked = self.key.as_ref().is_some_and(|k| !k.is_empty());
        match self.appearance.as_str() {
            "dark" | "light" if picked => by_colour(),
            "dark" => true,
            "light" => false,
            _ => by_colour(),
        }
    }

    /// Whether a one-colour sidebar lies over the light material: Light, or Auto while macOS is light.
    pub fn uses_light_material(&self, system_dark: bool) -> bool {
        match self.appearance.as_str() {
            "light" => true,
            "dark" => false,
            _ => !system_dark,
        }
    }

    /// The sidebar's colours while macOS is dark or light.
    pub fn palette(&self, system_dark: bool) -> SidebarPalette {
        let theme = self.resolved(system_dark);
        let mut p = theme.fixed_palette(self.uses_light_material(system_dark));
        p.light_material = self.uses_light_material(system_dark);
        p
    }

    fn fixed_palette(&self, light_material: bool) -> SidebarPalette {
        let dark = self.is_dark();
        let base: Vec<String> = if self.colors.is_empty() { vec!["#DDDDDD".into()] } else { self.colors.clone() };
        let over_material = self.drawn_over_material();
        let pull = if self.vibrant || self.solid { 0.0 } else { (1.0 - self.intensity) * if dark { 0.35 } else { 0.6 } };
        let toward = if dark { Rgba::black(1.0) } else { Rgba::white(1.0) };
        let mut colours: Vec<Rgba> = base.iter().map(|c| hex::or_grey(c).toward(toward, pull)).collect();
        if colours.len() == 1 {
            colours.push(hex::or_grey(&base[0]).toward(toward, pull + 0.15));
        }
        let vibrant_alpha = |light_scale: f64| {
            if dark { (self.intensity * 2.2).clamp(0.35, 0.9) } else { (self.intensity * light_scale).min(0.95) }
        };
        let (alpha_top, alpha_bottom) = if over_material {
            let a = SpaceTheme::solid_alpha(self.intensity);
            (a, a)
        } else if self.vibrant {
            (vibrant_alpha(1.70), vibrant_alpha(2.35))
        } else {
            (1.0, 1.0)
        };
        let n = colours.len();
        let stops: Vec<Rgba> = colours
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let t = if n > 1 { i as f64 / (n - 1) as f64 } else { 0.0 };
                c.with_alpha((alpha_top + (alpha_bottom - alpha_top) * t).min(1.0))
            })
            .collect();
        // What shows through a see-through theme: Arc's material, light or dark.
        let material = if over_material && light_material { 0.75 } else { 0.2 };
        let ground = if alpha_top < 1.0 { Rgba::new(material, material, material, 1.0).toward(colours[0], alpha_top) } else { colours[0] };
        let accent = self.accent.clone().unwrap_or_else(|| base[0].clone());
        let tone = |white: bool, alpha: f64| if white { Rgba::white(alpha) } else { Rgba::black(alpha) };
        SidebarPalette {
            is_dark: dark,
            stops,
            ground,
            text_primary: if dark { Rgba::white(0.92) } else { ink(&accent) },
            text_secondary: if dark { Rgba::white(0.6) } else { Rgba::black(0.5) },
            text_tertiary: if dark { Rgba::white(0.38) } else { Rgba::black(0.38) },
            hover_fill: if dark { Rgba::white(0.07) } else { Rgba::black(0.045) },
            selected_fill: if dark { Rgba::white(0.13) } else { Rgba::white(0.74) },
            separator: if dark { Rgba::white(0.12) } else { Rgba::black(0.09) },
            section_title: tone(dark, if dark { 0.45 } else { 0.46 }),
            pill_fill: tone(dark, if dark { 0.095 } else { 0.045 }),
            pill_hover_fill: tone(dark, if dark { 0.145 } else { 0.09 }),
            toolbar_fill: toolbar_color(&accent, dark),
            noise: self.noise,
            see_through: over_material || self.vibrant,
            light_material,
        }
    }
}

/// The sidebar's colours for one space.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarPalette {
    /// Light text on a dark sidebar.
    pub is_dark: bool,
    /// The gradient's colours, top-left first, with the opacity they are drawn at.
    pub stops: Vec<Rgba>,
    /// The top colour as it shows over the material.
    pub ground: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub hover_fill: Rgba,
    pub selected_fill: Rgba,
    pub separator: Rgba,
    pub section_title: Rgba,
    /// The address pill and the New Tab row.
    pub pill_fill: Rgba,
    pub pill_hover_fill: Rgba,
    pub toolbar_fill: Rgba,
    pub noise: f64,
    /// The stops are partly transparent and need the window's material behind them.
    pub see_through: bool,
    /// The material behind is the light one.
    pub light_material: bool,
}

impl SidebarPalette {
    /// The gradient as drawn: `gradient::SAMPLE_COUNT` colours, evenly spaced.
    pub fn samples(&self) -> Vec<Rgba> {
        gradient::samples(&self.stops, gradient::SAMPLE_COUNT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn hex_and_hsb() {
        assert_eq!(hex::components("#FF8000"), Some(Rgba::new(1.0, 128.0 / 255.0, 0.0, 1.0)));
        assert_eq!(hex::components("12345"), None);
        assert_eq!(hex::components("#GGGGGG"), None);
        let (h, s, v) = hsb(Rgba::new(1.0, 0.5, 0.0, 1.0));
        assert!(close(h, 30.0 / 360.0) && close(s, 1.0) && close(v, 1.0));
        let back = from_hsb(h, s, v);
        assert!(close(back.r, 1.0) && close(back.g, 0.5) && close(back.b, 0.0));
        assert_eq!(Rgba::new(1.0, 0.5, 0.0, 1.0).hex(), "#FF8000");
    }

    #[test]
    fn the_switcher_fill_saturates_a_hue_and_keeps_grey_grey() {
        let blue = gradient::switcher_highlight(Rgba::new(0.2, 0.3, 0.9, 1.0), true);
        assert!(blue.b > blue.r && blue.b > blue.g && (blue.a - 0.48).abs() < 1e-9);
        let grey = gradient::switcher_highlight(Rgba::new(0.5, 0.5, 0.5, 1.0), false);
        assert!((grey.r - grey.g).abs() < 0.01 && (grey.g - grey.b).abs() < 0.01 && grey.a == 1.0);
    }

    #[test]
    fn oklab_mixing_keeps_its_ends_and_round_trips() {
        let a = Rgba::new(0.2, 0.4, 0.6, 1.0);
        let b = Rgba::new(0.9, 0.1, 0.3, 0.5);
        assert_eq!(gradient::mix(a, b, 0.0), a);
        assert_eq!(gradient::mix(a, b, 1.0), b);
        let same = gradient::mix(a, a, 0.5);
        assert!(close(same.r, a.r) && close(same.g, a.g) && close(same.b, a.b));
        let mid = gradient::mix(a, b, 0.5);
        assert!(close(mid.a, 0.75));
        let s = gradient::samples(&[a, b], 9);
        assert_eq!((s.len(), s[0], s[8]), (9, a, b));
    }

    #[test]
    fn the_axis_reaches_076_of_the_far_corner() {
        let (_, end) = gradient::axis(300.0, 900.0);
        assert!(close(end.0, 0.76 * 600.0));
        let (ux, uy) = gradient::unit_end(100.0, 100.0);
        assert!(close(ux, 0.76) && close(uy, 0.76));
        assert!(close(gradient::position(0.0, 0.0, 300.0, 900.0), 0.0));
        assert!(close(gradient::position(300.0, 900.0, 300.0, 900.0), 1.0));
    }

    #[test]
    fn presets_dark_and_light() {
        let presets = SpaceTheme::presets();
        assert_eq!(presets.len(), 10);
        assert!(presets[..7].iter().all(|(_, t)| t.is_dark()));
        assert!(presets[7..].iter().all(|(_, t)| !t.is_dark()));
        assert_eq!(SpaceTheme::preset_for_new_space(11), presets[1].1);
    }

    #[test]
    fn opaque_themes_pull_toward_white_or_black_by_intensity() {
        let ink = SpaceTheme::presets()[0].1.palette(false);
        assert!(ink.is_dark && !ink.see_through && ink.stops.iter().all(|s| s.a == 1.0));
        // Ink: intensity 0.85, dark: 15 % of 0.35 toward black.
        let first = hex::components("#1C242B").unwrap();
        assert!(close(ink.stops[0].r, first.r * (1.0 - 0.15 * 0.35)));
        assert_eq!(ink.text_primary, Rgba::white(0.92));

        let parchment = SpaceTheme::presets()[9].1.palette(true);
        assert!(!parchment.is_dark);
        assert_eq!(parchment.text_primary, ink_of("#F4F1EA"));
        assert_eq!(parchment.selected_fill, Rgba::white(0.74));
    }

    fn ink_of(hex: &str) -> Rgba {
        ink(hex)
    }

    #[test]
    fn one_colour_themes_lie_over_the_material() {
        let mut t = SpaceTheme::new(&["#6CBAD9"], 0.8, 0.1, "light");
        t.solid = true;
        let p = t.palette(false);
        assert!(p.see_through && p.light_material && p.stops.len() == 2);
        assert!(p.stops.iter().all(|s| close(s.a, SpaceTheme::solid_alpha(0.8))));
        assert!(close(SpaceTheme::solid_alpha(0.5), 0.465));
    }

    #[test]
    fn auto_follows_macos() {
        let first = SpaceTheme::first_space();
        assert!(!first.palette(false).is_dark, "Sky while macOS is light");
        assert!(first.palette(true).is_dark, "Graphite while it is dark");
    }
}
