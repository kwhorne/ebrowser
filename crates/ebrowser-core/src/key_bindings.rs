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

/// Who gets a shortcut's keys while a page has the keyboard and wants them too: Arc 1.172's choice
/// per shortcut (Cra's ShortcutPriority, #374). The stored names are Arc's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShortcutPriority {
    /// ebrowser takes the press before the page sees it.
    PreferApp,
    /// The page gets the first press; if it kept it, the next press is ebrowser's.
    UseBoth,
    /// The page gets it; ebrowser only what the page leaves.
    PreferWebsites,
}

impl ShortcutPriority {
    pub const ALL: [ShortcutPriority; 3] = [ShortcutPriority::PreferApp, ShortcutPriority::UseBoth, ShortcutPriority::PreferWebsites];

    pub fn stored(self) -> &'static str {
        match self {
            ShortcutPriority::PreferApp => "overrideWebView",
            ShortcutPriority::UseBoth => "promptAfterConsumedByWebView",
            ShortcutPriority::PreferWebsites => "low",
        }
    }

    pub fn from_stored(s: &str) -> Option<ShortcutPriority> {
        ShortcutPriority::ALL.into_iter().find(|p| p.stored() == s)
    }

    pub fn title(self) -> &'static str {
        match self {
            ShortcutPriority::PreferApp => "Prefer ebrowser",
            ShortcutPriority::UseBoth => "Use Both",
            ShortcutPriority::PreferWebsites => "Prefer Websites",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            ShortcutPriority::PreferApp => "When shortcuts conflict, ebrowser wins.",
            ShortcutPriority::UseBoth => "Press this shortcut once to use the website’s shortcut. Press it twice to use ebrowser’s shortcut.",
            ShortcutPriority::PreferWebsites => "When shortcuts conflict, the website wins.",
        }
    }

    /// Does ebrowser take the press before the page sees it? `repeat_offered`: the second press of
    /// a Use Both shortcut whose first press the page kept.
    pub fn takes_before_page(self, repeat_offered: bool) -> bool {
        match self {
            ShortcutPriority::PreferApp => true,
            ShortcutPriority::UseBoth => repeat_offered,
            ShortcutPriority::PreferWebsites => false,
        }
    }

    /// Until the user picks one: the browser's own commands (Chrome's reserved ones) prefer
    /// ebrowser, the rest prefer websites (Cra's preferCraByDefault).
    pub fn default_for(action: &str) -> ShortcutPriority {
        const APP: &[&str] = &[
            "newTab", "newWindow", "closeTab", "closeWindow", "reopenClosedTab", "editURL", "toggleSidebar", "toggleToolbar",
            "nextTab", "previousTab", "recentTab", "recentTabBackward", "recentTabAllSpaces", "recentTabAllSpacesBackward", "nextSpace", "previousSpace", "viewArchive", "openLibrary",
            "settings", "clearToday", "newLittleWindow", "promoteLittleWindow", "addSplitView", "closeSplitPane", "copyURL",
            "copyURLMarkdown", "pasteAndGo",
        ];
        let numbered = ["item", "space", "moveTabToSpace"].iter().any(|p| {
            action.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.chars().all(|c| ('1'..='9').contains(&c)))
        });
        if numbered || APP.contains(&action) { ShortcutPriority::PreferApp } else { ShortcutPriority::PreferWebsites }
    }
}

/// Use Both's memory between presses (Cra's UseBothPresses): the shortcut a page kept, and until
/// when its next press is ebrowser's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UseBothPresses {
    offered: Option<(String, f64)>,
}

impl UseBothPresses {
    /// How long a page has to say whether it used a press.
    pub const ANSWER_TIME: f64 = 0.5;
    /// How long the offer of the next press stands (the toast's time).
    pub const OFFER_TIME: f64 = 4.0;

    /// A press of a Use Both `action` before the page sees it: true when ebrowser takes it, the
    /// next press of a shortcut the page kept while the offer stands. Repeats of a held key go
    /// where the first went.
    pub fn before_page(&mut self, action: &str, now: f64, is_repeat: bool) -> bool {
        if is_repeat {
            return false;
        }
        match self.offered.take() {
            Some((a, until)) if a == action && now <= until => true,
            Some(other) if other.1 >= now => {
                self.offered = Some(other);
                false
            }
            _ => false,
        }
    }

    /// The page kept a press of `action` at `now`: its next press is ebrowser's for a while.
    pub fn page_kept(&mut self, action: &str, now: f64) {
        self.offered = Some((action.to_string(), now + Self::OFFER_TIME));
    }

    pub fn offered(&self) -> Option<&str> {
        self.offered.as_ref().map(|(a, _)| a.as_str())
    }
}

/// keybindings.json: each changed action's chords, and the priority the user picked for it, kept
/// on each of its chords as Cra writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyBindings {
    pub shortcuts: BTreeMap<String, Vec<KeyChord>>,
    pub priorities: BTreeMap<String, ShortcutPriority>,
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
            .map(|(id, chords)| {
                let priority = self.priorities.get(id).map(|p| p.stored().to_string());
                (id, chords.iter().map(|c| StoredChord { key: c.key.clone(), modifiers: c.modifiers, priority: priority.clone() }).collect())
            })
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
                Some((id, chords))
            })
            .collect::<Vec<_>>();
        let mut b = KeyBindings::default();
        for (id, chords) in shortcuts {
            // A value a later version wrote that this one doesn't know: the default.
            if let Some(p) = chords.iter().find_map(|c| c.priority.as_deref().and_then(ShortcutPriority::from_stored)) {
                b.priorities.insert(id.clone(), p);
            }
            b.shortcuts.insert(id, chords.into_iter().map(|c| KeyChord::new(&c.key, c.modifiers)).collect());
        }
        Ok(b)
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
        self.priorities.remove(id);
    }

    pub fn is_changed(&self, id: &str) -> bool {
        self.shortcuts.contains_key(id) || self.priorities.contains_key(id)
    }

    /// The action's priority: the user's, else its default.
    pub fn priority(&self, id: &str) -> ShortcutPriority {
        self.priorities.get(id).copied().unwrap_or_else(|| ShortcutPriority::default_for(id))
    }

    /// Picks `priority` for `id` (Cra's setPriority): the default again drops it, and the chords
    /// too when they are the defaults; otherwise the chords go in the file to carry it. An action
    /// with no key has none to carry it, and keeps the default.
    pub fn set_priority(&mut self, id: &str, priority: ShortcutPriority, defaults: &[KeyChord]) {
        let current = self.chords(id, defaults).to_vec();
        if priority == ShortcutPriority::default_for(id) || current.is_empty() {
            self.priorities.remove(id);
            if current == defaults {
                self.shortcuts.remove(id);
            }
        } else {
            self.priorities.insert(id.to_string(), priority);
            self.shortcuts.insert(id.to_string(), current);
        }
    }

    /// Gives `id` `chords`; the priority the user picked stays with them.
    pub fn set_keeping_priority(&mut self, id: &str, chords: Vec<KeyChord>, defaults: &[KeyChord]) {
        if chords == defaults && !self.priorities.contains_key(id) {
            self.shortcuts.remove(id);
        } else {
            self.shortcuts.insert(id.to_string(), chords);
        }
        if self.chords(id, defaults).is_empty() {
            self.priorities.remove(id);
        }
    }
}

/// The press as a chord: its key as recorded and the four modifiers.
pub fn press_chord(characters: &str, key_code: u16, modifiers: u64) -> KeyChord {
    KeyChord::new(&recorded_key(characters, key_code, modifiers), modifiers)
}

/// The command a menu item runs, by Cra's ids where ebrowser's selector differs, so a
/// keybindings.json from Cra or Arc fits: `selector` without its colon, `tag` the item's.
pub fn action_id(selector: &str, tag: isize) -> String {
    let n = |p: &str| format!("{p}{tag}");
    match selector {
        "openLocation" => "editURL".into(),
        "hideOrShowSidebar" => "toggleSidebar".into(),
        "showSettings" => "settings".into(),
        "togglePin" => "pinTab".into(),
        "addFavorite" => "favoriteTab".into(),
        "performClose" => "closeWindow".into(),
        "reloadPage" => "reload".into(),
        "goToSpace" => n("space"),
        "selectItem" => n("item"),
        "splitPane" => n("splitPane"),
        "terminate" => "quit".into(),
        s => s.to_string(),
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
    fn priorities_are_kept_on_the_chords_and_default_by_action() {
        assert_eq!(ShortcutPriority::default_for("closeTab"), ShortcutPriority::PreferApp);
        assert_eq!(ShortcutPriority::default_for("space3"), ShortcutPriority::PreferApp);
        assert_eq!(ShortcutPriority::default_for("space10"), ShortcutPriority::PreferWebsites);
        assert_eq!(ShortcutPriority::default_for("reload"), ShortcutPriority::PreferWebsites);
        let w = [KeyChord::new("w", COMMAND)];
        let mut b = KeyBindings::default();
        b.set_priority("closeTab", ShortcutPriority::UseBoth, &w);
        assert_eq!(serde_json::to_string(&b).unwrap(), r#"{"closeTab":[{"key":"w","modifiers":1048576,"priority":"promptAfterConsumedByWebView"}]}"#);
        let back: KeyBindings = serde_json::from_str(&serde_json::to_string(&b).unwrap()).unwrap();
        assert_eq!(back.priority("closeTab"), ShortcutPriority::UseBoth);
        b.set_priority("closeTab", ShortcutPriority::PreferApp, &w);
        assert!(!b.is_changed("closeTab"));
        // No key, nothing to carry it.
        b.set_priority("newFolder", ShortcutPriority::PreferApp, &[]);
        assert!(!b.is_changed("newFolder"));
        // A second key keeps the priority picked.
        b.set_priority("reload", ShortcutPriority::PreferApp, &[KeyChord::new("r", COMMAND)]);
        b.set_keeping_priority("reload", vec![KeyChord::new("r", COMMAND), KeyChord::new("\u{F708}", 0)], &[KeyChord::new("r", COMMAND)]);
        assert_eq!(b.priority("reload"), ShortcutPriority::PreferApp);
        assert_eq!(b.chords("reload", &[]).len(), 2);
    }

    #[test]
    fn use_both_takes_the_press_after_one_the_page_kept() {
        let mut u = UseBothPresses::default();
        assert!(!u.before_page("closeTab", 1.0, false));
        u.page_kept("closeTab", 1.5);
        assert!(!u.before_page("closeTab", 1.6, true), "a held key's repeat");
        assert!(!u.before_page("reload", 1.7, false), "another shortcut leaves the offer");
        assert!(u.before_page("closeTab", 2.0, false));
        assert!(!u.before_page("closeTab", 2.1, false), "taken once");
        u.page_kept("closeTab", 3.0);
        assert!(!u.before_page("closeTab", 3.0 + UseBothPresses::OFFER_TIME + 0.1, false), "too late");
    }

    #[test]
    fn presses_and_menu_items_become_chords_and_cra_ids() {
        assert_eq!(press_chord("}", 30, COMMAND | SHIFT), KeyChord::new("]", COMMAND | SHIFT));
        assert_eq!(action_id("goToSpace", 3), "space3");
        assert_eq!(action_id("openLocation", 0), "editURL");
        assert_eq!(action_id("newTab", 0), "newTab");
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
