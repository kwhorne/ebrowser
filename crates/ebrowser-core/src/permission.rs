//! What a page's request for the camera or microphone asks (Cra's `PermissionPrompt`, Arc 1.174's
//! question, #943): "Allow meet.google.com to access your camera, microphone?". The kinds are
//! Cra's bits: 1 camera, 2 microphone, 4 location.

use std::collections::BTreeSet;

pub const CAMERA: u32 = 1;
pub const MICROPHONE: u32 = 2;
pub const LOCATION: u32 = 4;

/// The question, with the site as its host (and its port when it has one).
pub fn question(origin: &str, kinds: u32) -> String {
    let mut devices = Vec::new();
    if kinds & CAMERA != 0 {
        devices.push("camera");
    }
    if kinds & MICROPHONE != 0 {
        devices.push("microphone");
    }
    if kinds & LOCATION != 0 {
        devices.push("location");
    }
    let site = host(origin);
    if devices.is_empty() {
        return format!("Allow {site} to use a browser permission?");
    }
    format!("Allow {site} to access your {}?", devices.join(", "))
}

/// "https://meet.google.com" → "meet.google.com"; "http://localhost:3000" → "localhost:3000".
pub fn host(origin: &str) -> String {
    let rest = origin.split_once("://").map_or(origin, |(_, r)| r);
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() { origin.trim_end_matches('/').to_string() } else { rest.to_string() }
}

/// The SF Symbol for the first thing asked for.
pub fn symbol(kinds: u32) -> &'static str {
    if kinds & CAMERA != 0 {
        "camera.fill"
    } else if kinds & MICROPHONE != 0 {
        "mic.fill"
    } else if kinds & LOCATION != 0 {
        "location.fill"
    } else {
        "hand.raised.fill"
    }
}

/// "https://meet.google.com", as WebKit's security origin gives it: scheme, host, and a port
/// that isn't the scheme's own (WebKit gives 0 for that).
pub fn origin(scheme: &str, host: &str, port: i64) -> String {
    if port == 0 { format!("{scheme}://{host}") } else { format!("{scheme}://{host}:{port}") }
}

/// What Allow granted while the app runs: a site asks for its camera or microphone once per
/// launch, as a Chromium profile remembers it (Not Now asks again next time).
#[derive(Debug, Default)]
pub struct Granted(BTreeSet<(String, u32)>);

impl Granted {
    /// Every kind asked for was allowed before.
    pub fn covers(&self, origin: &str, kinds: u32) -> bool {
        [CAMERA, MICROPHONE, LOCATION].iter().filter(|k| kinds & **k != 0).all(|k| self.0.contains(&(origin.to_string(), *k)))
    }

    pub fn allow(&mut self, origin: &str, kinds: u32) {
        for k in [CAMERA, MICROPHONE, LOCATION] {
            if kinds & k != 0 {
                self.0.insert((origin.to_string(), k));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_the_site_and_the_devices() {
        assert_eq!(question("https://meet.google.com", CAMERA | MICROPHONE), "Allow meet.google.com to access your camera, microphone?");
        assert_eq!(question("http://localhost:3000/", MICROPHONE), "Allow localhost:3000 to access your microphone?");
        assert_eq!(question("https://x.com", 0), "Allow x.com to use a browser permission?");
        assert_eq!(symbol(MICROPHONE | CAMERA), "camera.fill");
        assert_eq!(symbol(MICROPHONE), "mic.fill");
        assert_eq!(origin("https", "meet.google.com", 0), "https://meet.google.com");
        assert_eq!(origin("http", "localhost", 3000), "http://localhost:3000");
    }

    #[test]
    fn allow_is_kept_per_site_and_device() {
        let mut g = Granted::default();
        assert!(!g.covers("https://a.com", CAMERA));
        g.allow("https://a.com", CAMERA);
        assert!(g.covers("https://a.com", CAMERA));
        assert!(!g.covers("https://a.com", CAMERA | MICROPHONE), "the microphone wasn't allowed");
        assert!(!g.covers("https://b.com", CAMERA));
        g.allow("https://a.com", MICROPHONE);
        assert!(g.covers("https://a.com", CAMERA | MICROPHONE));
    }
}
