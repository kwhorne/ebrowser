//! Composed app icons (Settings ▸ Icon, after Cra's AppIconComposition): one of ebrowser's marks
//! on one background, every mark with every background, kept as one id "<mark>-<background>".
//! The marks are ebrowser's own lowercase "e", not Cra's or Arc's. "Auto" follows the Mac's
//! appearance: sand in Light, midnight in Dark.

/// sRGB, 0–1.
pub type Rgb = (f64, f64, f64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Part {
    pub id: &'static str,
    pub name: &'static str,
}

pub const MARKS: [Part; 4] = [
    Part { id: "white", name: "White" },
    Part { id: "ink", name: "Ink" },
    Part { id: "violet", name: "Violet" },
    Part { id: "gold", name: "Gold" },
];

pub const AUTO: &str = "auto";

pub const BACKGROUNDS: [Part; 10] = [
    Part { id: "classic", name: "Classic" },
    Part { id: AUTO, name: "Auto" },
    Part { id: "sand", name: "Sand" },
    Part { id: "silver", name: "Silver" },
    Part { id: "midnight", name: "Midnight" },
    Part { id: "blue", name: "Blue" },
    Part { id: "violet", name: "Violet" },
    Part { id: "forest", name: "Forest" },
    Part { id: "amber", name: "Amber" },
    Part { id: "coral", name: "Coral" },
];

/// The icon ebrowser ships with: the white "e" on its blue-to-violet gradient.
pub const DEFAULT: &str = "white-classic";

/// A pick's mark and background; None for an id that isn't one.
pub fn parse(id: &str) -> Option<(&'static str, &'static str)> {
    let (mark, background) = id.split_once('-')?;
    let mark = MARKS.iter().find(|m| m.id == mark)?.id;
    let background = BACKGROUNDS.iter().find(|b| b.id == background)?.id;
    Some((mark, background))
}

pub fn id(mark: &str, background: &str) -> String {
    format!("{mark}-{background}")
}

/// The background drawn: Auto's by the appearance, any other itself.
pub fn shown_background(background: &str, dark: bool) -> &str {
    match background {
        AUTO if dark => "midnight",
        AUTO => "sand",
        other => other,
    }
}

/// A background's gradient, top colour then bottom.
pub fn background_colours(background: &str) -> (Rgb, Rgb) {
    match background {
        "sand" => ((0.96, 0.92, 0.84), (0.88, 0.81, 0.69)),
        "silver" => ((0.93, 0.94, 0.96), (0.76, 0.78, 0.82)),
        "midnight" => ((0.17, 0.19, 0.27), (0.07, 0.08, 0.13)),
        "blue" => ((0.35, 0.62, 0.98), (0.13, 0.36, 0.86)),
        "violet" => ((0.62, 0.45, 0.98), (0.38, 0.22, 0.80)),
        "forest" => ((0.25, 0.60, 0.44), (0.10, 0.36, 0.25)),
        "amber" => ((0.99, 0.78, 0.33), (0.93, 0.53, 0.13)),
        "coral" => ((0.99, 0.55, 0.50), (0.88, 0.30, 0.35)),
        // classic, and anything unknown
        _ => ((0.33, 0.62, 0.98), (0.38, 0.30, 0.86)),
    }
}

/// A mark's colour on a drawn background: Ink turns light on midnight, where it wouldn't show.
pub fn mark_colour_on(mark: &str, shown_background: &str) -> Rgb {
    if mark == "ink" && shown_background == "midnight" { (0.80, 0.83, 0.90) } else { mark_colour(mark) }
}

/// A mark's colour.
pub fn mark_colour(mark: &str) -> Rgb {
    match mark {
        "ink" => (0.11, 0.12, 0.16),
        "violet" => (0.45, 0.28, 0.90),
        "gold" => (0.95, 0.74, 0.25),
        _ => (1.0, 1.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mark_goes_with_every_background() {
        for m in MARKS {
            for b in BACKGROUNDS {
                assert_eq!(parse(&id(m.id, b.id)), Some((m.id, b.id)));
            }
        }
        assert_eq!(parse(DEFAULT), Some(("white", "classic")));
        assert_eq!(parse("white"), None);
        assert_eq!(parse("pink-classic"), None);
        assert_eq!(parse("white-pink"), None);
    }

    #[test]
    fn auto_follows_the_appearance() {
        assert_eq!(shown_background(AUTO, false), "sand");
        assert_eq!(shown_background(AUTO, true), "midnight");
        assert_eq!(shown_background("forest", true), "forest");
        // Ink shows on Auto's dark side too.
        assert_ne!(mark_colour_on("ink", shown_background(AUTO, true)), mark_colour("ink"));
        assert_eq!(mark_colour_on("ink", "sand"), mark_colour("ink"));
    }
}
