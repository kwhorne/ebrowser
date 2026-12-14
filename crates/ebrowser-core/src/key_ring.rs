//! Arc's Reveal Current Tab (⌃Space) with the address in the sidebar (Cra's SidebarKeyRing, after
//! Arc 1.176.1): the page lets go of the keys and a ring in the space's ink goes round the open
//! tab. ↓ and ↑ walk the ring through the sidebar as it is drawn: the favorites in order, then
//! Pinned's rows (a folder is a stop of its own; its rows follow it while it is open), then Today's
//! with its New Tab row, and on from the last row round to the first favorite. Return opens the
//! ringed row as a click does, Esc gives the keys back to the page, a click anywhere ends it, and
//! typing opens the command bar with what was typed. With the toolbar shown, ⌃Space only reveals
//! the tab, as Arc's does.

use crate::Id;

/// A row the ring can stand on: a favorite, tab, split or folder, or Today's New Tab row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stop {
    Item(Id),
    NewTab,
}

/// Whether ⌃Space starts the ring: the address is in the sidebar (the toolbar hidden) and the
/// sidebar is docked. A hidden sidebar slides out to show the tab instead.
pub fn starts(address_in_sidebar: bool, sidebar_docked: bool) -> bool {
    address_in_sidebar && sidebar_docked
}

/// The stops as the sidebar draws them, each once.
pub fn stops(favorites: &[Id], rows: &[Stop]) -> Vec<Stop> {
    let mut out: Vec<Stop> = Vec::new();
    for stop in favorites.iter().copied().map(Stop::Item).chain(rows.iter().copied()) {
        if !out.contains(&stop) {
            out.push(stop);
        }
    }
    out
}

/// Where the ring starts: the first stop that stands for the open tab (the tab, or the split or
/// favorite holding it, `open` listing all of them), else the first stop.
pub fn start(stops: &[Stop], open: &[Id]) -> Option<Stop> {
    stops.iter().copied().find(|s| matches!(s, Stop::Item(id) if open.contains(id))).or_else(|| stops.first().copied())
}

/// The ring `delta` stops on from `from`, round from the last to the first and back. A ring on a
/// row that has gone starts again from the first stop going down, the last going up.
pub fn step(from: Option<Stop>, delta: isize, stops: &[Stop]) -> Option<Stop> {
    if stops.is_empty() {
        return None;
    }
    let Some(at) = from.and_then(|f| stops.iter().position(|s| *s == f)) else {
        return if delta < 0 { stops.last().copied() } else { stops.first().copied() };
    };
    let n = stops.len() as isize;
    Some(stops[(((at as isize + delta) % n + n) % n) as usize])
}

/// A key while the ring is up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Choose,
    End,
    /// A printable key: the command bar opens with it.
    Text(String),
    /// A key the field keeps without doing anything (← →, Tab, Delete).
    Keep,
    /// A shortcut (⌘ or ⌃): the ring ends and the key goes on.
    Pass,
}

pub fn key(key_code: u16, characters: Option<&str>, command: bool, control: bool) -> Key {
    if command || control {
        return Key::Pass;
    }
    match key_code {
        125 => return Key::Down,
        126 => return Key::Up,
        36 | 76 => return Key::Choose,
        53 => return Key::End,
        _ => {}
    }
    match characters {
        Some(c) if !c.is_empty() && c.chars().all(|ch| !ch.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&ch)) => Key::Text(c.to_string()),
        _ => Key::Keep,
    }
}

/// What a key does with the ring on `ring`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Ring(Option<Stop>),
    Choose(Stop),
    End,
    Type(String),
    Keep,
    Pass,
}

pub fn outcome(key: Key, ring: Option<Stop>, stops: &[Stop]) -> Outcome {
    match key {
        Key::Down => Outcome::Ring(step(ring, 1, stops)),
        Key::Up => Outcome::Ring(step(ring, -1, stops)),
        Key::Choose => ring.map_or(Outcome::End, Outcome::Choose),
        Key::End => Outcome::End,
        Key::Text(s) => Outcome::Type(s),
        Key::Keep => Outcome::Keep,
        Key::Pass => Outcome::Pass,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<Id> {
        (0..n).map(|_| Id::new()).collect()
    }

    #[test]
    fn walks_the_sidebar_round_and_back() {
        let f = ids(2);
        let r = ids(2);
        let s = stops(&f, &[Stop::Item(r[0]), Stop::NewTab, Stop::Item(r[1]), Stop::Item(f[0])]);
        assert_eq!(s, vec![Stop::Item(f[0]), Stop::Item(f[1]), Stop::Item(r[0]), Stop::NewTab, Stop::Item(r[1])]);
        assert_eq!(start(&s, &[r[1]]), Some(Stop::Item(r[1])));
        assert_eq!(start(&s, &[]), Some(Stop::Item(f[0])));
        assert_eq!(step(Some(Stop::Item(r[1])), 1, &s), Some(Stop::Item(f[0])));
        assert_eq!(step(Some(Stop::Item(f[0])), -1, &s), Some(Stop::Item(r[1])));
        assert_eq!(step(Some(Stop::Item(r[0])), 1, &s), Some(Stop::NewTab));
        // A row that went: from the top down, the bottom up.
        let gone = Some(Stop::Item(Id::new()));
        assert_eq!(step(gone, 1, &s), Some(Stop::Item(f[0])));
        assert_eq!(step(gone, -1, &s), Some(Stop::Item(r[1])));
        assert_eq!(step(None, 1, &[]), None);
    }

    #[test]
    fn keys_move_choose_end_type_and_pass() {
        let r = ids(2);
        let s = vec![Stop::Item(r[0]), Stop::Item(r[1])];
        let at = Some(Stop::Item(r[0]));
        assert_eq!(outcome(key(125, None, false, false), at, &s), Outcome::Ring(Some(Stop::Item(r[1]))));
        assert_eq!(outcome(key(126, None, false, false), at, &s), Outcome::Ring(Some(Stop::Item(r[1]))));
        assert_eq!(outcome(key(36, Some("\r"), false, false), at, &s), Outcome::Choose(Stop::Item(r[0])));
        assert_eq!(outcome(key(36, Some("\r"), false, false), None, &s), Outcome::End);
        assert_eq!(outcome(key(53, Some("\u{1b}"), false, false), at, &s), Outcome::End);
        assert_eq!(outcome(key(0, Some("a"), false, false), at, &s), Outcome::Type("a".into()));
        assert_eq!(outcome(key(123, Some("\u{F702}"), false, false), at, &s), Outcome::Keep);
        assert_eq!(outcome(key(48, Some("\t"), false, false), at, &s), Outcome::Keep);
        assert_eq!(outcome(key(17, Some("t"), true, false), at, &s), Outcome::Pass);
        assert!(starts(true, true) && !starts(false, true) && !starts(true, false));
    }
}
