//! A space's theme (Cra's `SpaceTheme.swift`), as `sidebar.json` holds it.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::codec::lenient;

/// Where the theme editor's pad puts a second and third colour (Arc: the saved theme's `wheel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpaceThemeWheel {
    /// +40°, then −40°.
    Analogous,
    /// Across the wheel (Arc's spelling, as its file has it).
    Complimentary,
}

/// The grain's texture (Arc's `overlay`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeOverlay {
    Grain,
    Sand,
    Denim,
    Tweed,
}

/// One half of an Auto theme: everything but the appearance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThemeVariant {
    pub colors: Vec<String>,
    pub intensity: f64,
    #[serde(default)]
    pub noise: f64,
    #[serde(default)]
    pub vibrant: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(default)]
    pub solid: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SpaceTheme {
    /// One or two hex colours blended into a gradient (Arc: blendedGradient.baseColors).
    pub colors: Vec<String>,
    /// 0...1, how saturated the gradient is drawn (Arc: intensityFactor).
    pub intensity: f64,
    /// 0...1 grain overlay (Arc: noiseFactor).
    pub noise: f64,
    /// "auto" | "light" | "dark" (Arc: contentOverBackgroundAppearance).
    pub appearance: String,
    /// The gradient lies over the blurred desktop at `intensity` instead of being opaque.
    pub vibrant: bool,
    /// The theme's raw first colour; drives the toolbar band.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// Arc's one-colour theme: a flat fill over a dark material.
    pub solid: bool,
    /// The half shown while macOS is dark, on an Auto theme.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dark: Option<ThemeVariant>,
    /// The editor pad's colours the theme was built from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wheel: Option<SpaceThemeWheel>,
    /// nil is grain, so a theme with grain saves as it did before textures. Use `texture()`.
    #[serde(skip_serializing_if = "Option::is_none")]
    overlay: Option<ThemeOverlay>,
}

impl SpaceTheme {
    pub fn new(colors: &[&str], intensity: f64, noise: f64, appearance: &str) -> SpaceTheme {
        SpaceTheme {
            colors: colors.iter().map(|c| c.to_string()).collect(),
            intensity,
            noise,
            appearance: appearance.to_string(),
            vibrant: false,
            accent: None,
            solid: false,
            dark: None,
            key: None,
            wheel: None,
            overlay: None,
        }
    }

    /// The theme a fresh install's first space gets: Auto, Sky (pale blue to near-white) while
    /// macOS is light, Graphite (cool near-black greys) while it is dark.
    pub fn first_space() -> SpaceTheme {
        SpaceTheme::auto(
            &SpaceTheme::new(&["#DCEBFF", "#F2F7FF"], 0.55, 0.1, "light"),
            &SpaceTheme::new(&["#1E1F24", "#2C2E36"], 0.9, 0.14, "dark"),
        )
    }

    /// Incognito windows: near-black with a cool violet cast, so they never pass for a space.
    pub fn incognito() -> SpaceTheme {
        SpaceTheme::new(&["#141318", "#2B2638"], 0.9, 0.14, "dark")
    }

    pub fn texture(&self) -> ThemeOverlay {
        self.overlay.unwrap_or(ThemeOverlay::Grain)
    }

    pub fn set_texture(&mut self, texture: ThemeOverlay) {
        self.overlay = (texture != ThemeOverlay::Grain).then_some(texture);
    }

    /// Auto follows macOS; Light and Dark keep their look.
    pub fn follows_system(&self) -> bool {
        self.appearance == "auto"
    }

    fn variant(&self) -> ThemeVariant {
        ThemeVariant {
            colors: self.colors.clone(),
            intensity: self.intensity,
            noise: self.noise,
            vibrant: self.vibrant,
            accent: self.accent.clone(),
            solid: self.solid,
        }
    }

    /// Arc's Auto: a light and a dark half, shown as macOS' appearance says.
    pub fn auto(light: &SpaceTheme, dark: &SpaceTheme) -> SpaceTheme {
        let mut t = light.clone();
        t.appearance = "auto".into();
        t.dark = Some(dark.variant());
        t
    }

    /// The theme as shown while macOS is dark or light.
    pub fn resolved(&self, system_dark: bool) -> SpaceTheme {
        if !self.follows_system() {
            return self.clone();
        }
        match &self.dark {
            Some(d) if system_dark => {
                let mut t = SpaceTheme::new(&[], d.intensity, d.noise, "dark");
                t.colors = d.colors.clone();
                t.vibrant = d.vibrant;
                t.accent = d.accent.clone();
                t.solid = d.solid;
                t.key = self.key.clone();
                t.set_texture(self.texture());
                t
            }
            Some(_) => {
                let mut t = self.clone();
                t.appearance = "light".into();
                t.dark = None;
                t
            }
            None => self.clone(),
        }
    }
}

impl<'de> Deserialize<'de> for SpaceTheme {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            colors: Option<Vec<String>>,
            intensity: Option<f64>,
            noise: Option<f64>,
            appearance: Option<String>,
            vibrant: Option<bool>,
            accent: Option<String>,
            solid: Option<bool>,
            #[serde(default)]
            dark: Option<Value>,
            key: Option<Vec<String>>,
            #[serde(default)]
            wheel: Option<Value>,
            #[serde(default)]
            overlay: Option<Value>,
        }
        let r = Raw::deserialize(d)?;
        let mut theme = SpaceTheme {
            colors: r.colors.unwrap_or_else(|| vec!["#1C242B".into(), "#3A3660".into()]),
            intensity: r.intensity.unwrap_or(0.8),
            noise: r.noise.unwrap_or(0.15),
            appearance: r.appearance.unwrap_or_else(|| "auto".into()),
            vibrant: r.vibrant.unwrap_or(false),
            accent: r.accent,
            solid: r.solid.unwrap_or(false),
            // A dark half that can't be read is dropped, not the whole sidebar.json with it.
            dark: lenient(r.dark),
            key: r.key,
            // A wheel this app doesn't know falls back to the colours' own.
            wheel: lenient(r.wheel),
            overlay: None,
        };
        // So does a texture it doesn't know: grain.
        theme.set_texture(lenient(r.overlay).unwrap_or(ThemeOverlay::Grain));
        Ok(theme)
    }
}
