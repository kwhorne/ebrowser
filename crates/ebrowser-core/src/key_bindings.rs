//! keybindings.json and the keys of Settings ▸ Shortcuts, as Cra keeps them (Cra's KeyChord,
//! KeyBindingOverrides, ShortcutSearch). A chord's `key` is the lowercase character or a special
//! key, `modifiers` AppKit's device-independent modifier bits. The file holds only what was
//! changed: an action's chords, an empty list for an action given no key.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SHIFT: u64 = 1 << 17;
pub const CONTROL: u64 = 1 << 18;
pub const OPTION: u64 = 1 << 19;
pub const COMMAND: u64 = 1 << 20;
const FOUR: u64 = SHIFT | CONTROL | OPTION | COMMAND;

pub const TAB: &str = "\t";
pub const LEFT: &str = "\u{F702}";
pub const RIGHT: &str = "\u{F703}";
pub const UP: &str = "\u{F700}";
pub const DOWN: &str = "\u{F701}";
/// The Delete key as a menu's key equivalent wants it (NSBackspaceCharacter), shown ⌫.
pub const DELETE: &str = "\u{8}";
pub const FORWARD_DELETE: &str = "\u{F728}";
pub const F12: &str = "\u{F70F}";
pub const SPACE: &str = " ";
pub const ESCAPE: &str = "\u{1B}";
pub const RETURN: &str = "\r";

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct KeyChord {
    pub key: String,
    pub modifiers: u64,
}

impl KeyChord {
    pub fn new(key: &str, modifiers: u64) -> KeyChord {
        KeyChord { key: key.to_string(), modifiers: modifiers & FOUR }
    }

    /// As a menu shows it: ⌃⌥⇧⌘ then the key ("⇧⌘T", "⌥⌘↓").
    pub fn display(&self) -> String {
        let mut s = String::new();
        for (bit, glyph) in [(CONTROL, '⌃'), (OPTION, '⌥'), (SHIFT, '⇧'), (COMMAND, '⌘')] {
            if self.modifiers & bit != 0 {
                s.push(glyph);
            }
        }
        s + &key_glyph(&self.key)
    }
}

/// A key as a key cap shows it.
pub fn key_glyph(key: &str) -> String {
    match key {
        TAB => "⇥".into(),
        LEFT => "←".into(),
        RIGHT => "→".into(),
        UP => "↑".into(),
        DOWN => "↓".into(),
        DELETE | "\u{7F}" => "⌫".into(),
        FORWARD_DELETE => "⌦".into(),
        SPACE => "⎵".into(),
        ESCAPE => "⎋".into(),
        RETURN => "↩".into(),
        F12 => "F12".into(),
        k => {
            // AppKit's other function keys, F1–F11 (U+F704…).
            let c = k.chars().next().map(|c| c as u32).unwrap_or(0);
            if k.chars().count() == 1 && (0xF704..=0xF70E).contains(&c) {
                format!("F{}", c - 0xF703)
            } else {
                k.to_uppercase()
            }
        }
    }
}

/// A key press as recorded: AppKit's charactersIgnoringModifiers with Shift's character turned
/// back into the key's own ("{" is "["), Shift-Tab as Tab and U+007F as the Delete key; ⇧ and a
/// digit keep the digit, whatever the layout types (Cra's Press.recordedKey).
pub fn recorded_key(characters: &str, key_code: u16, modifiers: u64) -> String {
    if modifiers & SHIFT != 0
        && let Some(d) = digit_key(key_code) {
            return d.to_string();
        }
    let lower = characters.to_lowercase();
    match lower.as_str() {
        "\u{19}" => TAB.into(),
        "\u{7f}" => DELETE.into(),
        "{" => "[".into(),
        "}" => "]".into(),
        "<" => ",".into(),
        ">" => ".".into(),
        "?" => "/".into(),
        "+" => "=".into(),
        "_" => "-".into(),
        "~" => "`".into(),
        ":" => ";".into(),
        "\"" => "'".into(),
        "|" => "\\".into(),
        _ => lower,
    }
}

fn digit_key(key_code: u16) -> Option<&'static str> {
    Some(match key_code {
        18 => "1",
        19 => "2",
        20 => "3",
        21 => "4",
        23 => "5",
        22 => "6",
        26 => "7",
        28 => "8",
        25 => "9",
        29 => "0",
        _ => return None,
    })
}

/// What a key press does while a shortcut is recorded: plain Esc stops, plain ⌫/⌦ (or with ⇧
/// alone) clears, anything else is recorded (Cra's recordingStep).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingStep {
    Cancel,
    Clear,
    Record,
}

pub fn recording_step(key_code: u16, modifiers: u64) -> RecordingStep {
    let held = modifiers & FOUR;
    if key_code == 53 {
        return if held == 0 { RecordingStep::Cancel } else { RecordingStep::Record };
    }
    if (key_code == 51 || key_code == 117) && held & (COMMAND | CONTROL | OPTION) == 0 {
        return RecordingStep::Clear;
    }
    RecordingStep::Record
}

/// Whether a press can be a shortcut: ⌘, ⌃ or ⌥ with it, or a function key alone. A bare letter
/// would take the key from every text field.
pub fn is_recordable(key: &str, modifiers: u64) -> bool {
    if key.is_empty() {
        return false;
    }
    if modifiers & (COMMAND | CONTROL | OPTION) != 0 {
        return true;
    }
    let c = key.chars().next().map(|c| c as u32).unwrap_or(0);
    key.chars().count() == 1 && (0xF704..=0xF70F).contains(&c)
}

/// Settings ▸ Shortcuts' search: the name, or a chord typed out ("command e", "⇧⌘t").
pub fn search_matches(query: &str, name: &str, chords: &[KeyChord]) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() || name.to_lowercase().contains(&q) {
        return true;
    }
    let Some(typed) = typed_chord(&q) else { return false };
    chords.iter().any(|c| c.modifiers == typed.modifiers && c.key == typed.key)
}

fn modifier_word(w: &str) -> Option<u64> {
    Some(match w {
        "command" | "cmd" | "⌘" => COMMAND,
        "shift" | "⇧" => SHIFT,
        "option" | "opt" | "alt" | "⌥" => OPTION,
        "control" | "ctrl" | "⌃" => CONTROL,
        _ => return None,
    })
}

fn typed_chord(q: &str) -> Option<KeyChord> {
    let mut mods = 0;
    let mut key: Option<String> = None;
    for word in q.split([' ', '+']).filter(|w| !w.is_empty()) {
        if let Some(m) = modifier_word(word) {
            mods |= m;
            continue;
        }
        let mut rest = word;
        while let Some(c) = rest.chars().next() {
            match modifier_word(&c.to_string()) {
                Some(m) => {
                    mods |= m;
                    rest = &rest[c.len_utf8()..];
                }
                None => break,
            }
        }
        if rest.is_empty() {
            continue;
        }
        if key.is_some() {
            return None;
        }
        key = Some(match rest {
            "tab" => TAB.into(),
            "left" => LEFT.into(),
            "right" => RIGHT.into(),
            "up" => UP.into(),
            "down" => DOWN.into(),
            "delete" | "backspace" => DELETE.into(),
            "space" => SPACE.into(),
            "f12" => F12.into(),
            r if r.chars().count() == 1 => r.into(),
            _ => return None,
        });
    }
    (mods != 0).then_some(KeyChord { key: key?, modifiers: mods })
}

/// keybindings.json: each changed action's chords. Cra's `priority` per chord is read past.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyBindings {
    pub shortcuts: BTreeMap<String, Vec<KeyChord>>,
}

#[derive(Serialize, Deserialize)]
struct StoredChord {
    key: String,
    modifiers: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    priority: Option<String>,
}

impl Serialize for KeyBindings {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let file: BTreeMap<&String, Vec<StoredChord>> = self
            .shortcuts
            .iter()
            .map(|(id, chords)| (id, chords.iter().map(|c| StoredChord { key: c.key.clone(), modifiers: c.modifiers, priority: None }).collect()))
            .collect();
        file.serialize(s)
    }
}

impl<'de> Deserialize<'de> for KeyBindings {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // An entry this version can't read is left out, not the whole file.
        let file = BTreeMap::<String, serde_json::Value>::deserialize(d)?;
        let shortcuts = file
            .into_iter()
            .filter_map(|(id, v)| {
                let chords: Vec<StoredChord> = serde_json::from_value(v).ok()?;
                Some((id, chords.into_iter().map(|c| KeyChord::new(&c.key, c.modifiers)).collect()))
            })
            .collect();
        Ok(KeyBindings { shortcuts })
    }
}

impl KeyBindings {
    /// The chords `id` has: its own when changed, else `defaults`.
    pub fn chords<'a>(&'a self, id: &str, defaults: &'a [KeyChord]) -> &'a [KeyChord] {
        self.shortcuts.get(id).map_or(defaults, |c| c.as_slice())
    }

    /// Gives `id` `chords`; the same as its defaults is no change, so it leaves the file.
    pub fn set(&mut self, id: &str, chords: Vec<KeyChord>, defaults: &[KeyChord]) {
        if chords == defaults {
            self.shortcuts.remove(id);
        } else {
            self.shortcuts.insert(id.to_string(), chords);
        }
    }

    pub fn reset(&mut self, id: &str) {
        self.shortcuts.remove(id);
    }

    pub fn is_changed(&self, id: &str) -> bool {
        self.shortcuts.contains_key(id)
    }
}

/// The other actions holding `chord`, each by its id: a conflict to show.
pub fn conflicts<'a>(chord: &KeyChord, own: &str, actions: impl IntoIterator<Item = (&'a str, &'a [KeyChord])>) -> Vec<&'a str> {
    actions.into_iter().filter(|(id, chords)| *id != own && chords.contains(chord)).map(|(id, _)| id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_show_as_menus_show_them() {
        assert_eq!(KeyChord::new("t", COMMAND | SHIFT).display(), "⇧⌘T");
        assert_eq!(KeyChord::new(DOWN, COMMAND | OPTION).display(), "⌥⌘↓");
        assert_eq!(KeyChord::new("=", CONTROL | SHIFT).display(), "⌃⇧=");
        assert_eq!(KeyChord::new("\u{F704}", 0).display(), "F1");
    }

    #[test]
    fn a_press_is_recorded_as_its_key() {
        assert_eq!(recorded_key("{", 33, COMMAND | SHIFT), "[");
        assert_eq!(recorded_key("!", 18, CONTROL | SHIFT), "1");
        assert_eq!(recorded_key("T", 17, COMMAND | SHIFT), "t");
        assert_eq!(recorded_key("\u{7f}", 51, COMMAND), DELETE);
        assert_eq!(recording_step(53, 0), RecordingStep::Cancel);
        assert_eq!(recording_step(53, SHIFT), RecordingStep::Record);
        assert_eq!(recording_step(51, SHIFT), RecordingStep::Clear);
        assert_eq!(recording_step(51, COMMAND), RecordingStep::Record);
        assert!(!is_recordable("e", SHIFT) && is_recordable("e", OPTION) && is_recordable("\u{F704}", 0));
    }

    #[test]
    fn search_finds_names_and_typed_chords() {
        let t = [KeyChord::new("t", COMMAND)];
        assert!(search_matches("new", "New Tab", &t));
        assert!(search_matches("command t", "New Tab", &t));
        assert!(search_matches("⌘t", "New Tab", &t));
        assert!(!search_matches("⇧⌘t", "New Tab", &t));
        assert!(!search_matches("t", "Close Window", &[]));
    }

    #[test]
    fn the_file_holds_only_changes_as_cra_writes_it() {
        let text = r#"{"newTab":[{"key":"y","modifiers":1048576,"priority":"app"}],"closeTab":[],"broken":"x"}"#;
        let b: KeyBindings = serde_json::from_str(text).unwrap();
        assert_eq!(b.chords("newTab", &[]), [KeyChord::new("y", COMMAND)]);
        assert!(b.chords("closeTab", &[KeyChord::new("w", COMMAND)]).is_empty());
        assert!(!b.is_changed("broken"));
        let mut b = b;
        let defaults = [KeyChord::new("t", COMMAND)];
        b.set("newTab", defaults.to_vec(), &defaults);
        assert!(!b.is_changed("newTab"));
        assert_eq!(serde_json::to_string(&b).unwrap(), r#"{"closeTab":[]}"#);
        let w = KeyChord::new("w", COMMAND);
        let all: Vec<(&str, &[KeyChord])> = vec![("closeTab", &[]), ("closeWindow", std::slice::from_ref(&w))];
        assert_eq!(conflicts(&w, "newTab", all), vec!["closeWindow"]);
    }
}
