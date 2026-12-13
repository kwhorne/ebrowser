//! Arc 1.171's space icon picker (Cra's SpaceIconPicker): a popover with Emoji | Icon | Image tabs
//! and a trash button, a search field, an 8-wide grid, and the emoji's category bar. The rules and
//! sizes are Cra's, measured from Arc (1 Nov 2026); the drawing is the app's.

use std::sync::OnceLock;

/// The popover's content, without a footer.
pub const SIZE: f64 = 272.0;
/// The tab control with the Image tab, and the trash button beside it.
pub const TABS_WIDTH: f64 = 160.0;
pub const TABS_TOP: f64 = 13.5;
pub const TRASH_GAP: f64 = 14.0;
/// The search field: inset from the sides, under the tabs.
pub const SEARCH_INSET: f64 = 8.0;
pub const SEARCH_TOP: f64 = 9.5;
pub const SEARCH_HEIGHT: f64 = 27.0;
/// The grid: cells on a 31 pt pitch, 8 across, inset 11 pt.
pub const CELL: f64 = 31.0;
pub const COLUMNS: usize = 8;
pub const GRID_INSET: f64 = 11.0;
pub const GRID_TOP: f64 = 8.5;
/// An emoji cell's glyph, and the tile under the current or hovered one.
pub const EMOJI_SIZE: f64 = 21.0;
pub const EMOJI_TILE: f64 = 27.5;
/// A symbol cell's glyph, and its tile.
pub const SYMBOL_SIZE: f64 = 13.0;
pub const SYMBOL_TILE: f64 = 29.0;
pub const TILE_RADIUS: f64 = 5.0;
/// The tile's opacity of the text colour: the current cell, a hovered emoji, a hovered symbol.
pub const CURRENT_FILL: f64 = 0.16;
pub const EMOJI_HOVER_FILL: f64 = 0.08;
pub const SYMBOL_HOVER_FILL: f64 = 0.1;
/// The emoji's category bar: one 31 × 30 button per category.
pub const CATEGORY_HEIGHT: f64 = 30.0;
/// The Image tab's drop tile and the picture in it.
pub const IMAGE_TILE: f64 = 120.0;
pub const IMAGE_PREVIEW: f64 = 64.0;

/// The picker's tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Emoji,
    Icon,
    Image,
}

impl Tab {
    /// The tab a picker opens on: Image for a space with a picture, Icon for one with a symbol,
    /// else Emoji.
    pub fn opening(has_picture: bool, has_symbol: bool) -> Tab {
        if has_picture {
            Tab::Image
        } else if has_symbol {
            Tab::Icon
        } else {
            Tab::Emoji
        }
    }
}

/// What Esc does in the picker (Cra's IconPickerEscape): it clears a search first, then closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escape {
    ClearSearch,
    Close,
}

pub fn escape(search: &str) -> Escape {
    if search.is_empty() { Escape::Close } else { Escape::ClearSearch }
}

// MARK: - Emoji

/// An emoji of the picker and its Unicode name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Emoji {
    pub emoji: &'static str,
    pub name: &'static str,
}

/// A category of the bar under the emoji, and where its run starts in `all_emoji`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiCategory {
    pub id: &'static str,
    /// The SF Symbol on its button.
    pub symbol: &'static str,
    pub start: usize,
    pub len: usize,
}

struct EmojiCatalog {
    all: Vec<Emoji>,
    categories: Vec<EmojiCategory>,
}

/// Emoji 15.0 and older, in Unicode's order and grouped like Arc's category bar (Cra's
/// EmojiCatalog, generated from Unicode's emoji-test.txt).
static EMOJI_DATA: &str = include_str!("emoji.txt");

fn emoji_catalog() -> &'static EmojiCatalog {
    static CATALOG: OnceLock<EmojiCatalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut all = Vec::new();
        let mut categories: Vec<EmojiCategory> = Vec::new();
        for line in EMOJI_DATA.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            if let Some(id) = line.strip_prefix("= ") {
                categories.push(EmojiCategory { id, symbol: category_symbol(id), start: all.len(), len: 0 });
                continue;
            }
            let Some((emoji, name)) = line.split_once(' ') else { continue };
            all.push(Emoji { emoji, name });
            if let Some(c) = categories.last_mut() {
                c.len += 1;
            }
        }
        EmojiCatalog { all, categories }
    })
}

fn category_symbol(id: &str) -> &'static str {
    match id {
        "smileys" => "face.smiling",
        "nature" => "sun.max",
        "food" => "mug",
        "activities" => "rosette",
        "travel" => "box.truck",
        "objects" => "gift",
        "symbols" => "heart",
        "flags" => "flag",
        _ => "circle",
    }
}

/// Every emoji, one run across the categories, as Arc shows them.
pub fn all_emoji() -> &'static [Emoji] {
    &emoji_catalog().all
}

pub fn emoji_categories() -> &'static [EmojiCategory] {
    &emoji_catalog().categories
}

/// The emoji whose name holds every typed word.
pub fn search_emoji(query: &str) -> Vec<Emoji> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    all_emoji().iter().filter(|e| words.iter().all(|w| e.name.contains(w))).copied().collect()
}

/// The grid opens with the current emoji's row at the top: the index of that row's first emoji.
pub fn row_anchor(current: &str) -> Option<usize> {
    let i = all_emoji().iter().position(|e| e.emoji == current)?;
    Some(i - i % COLUMNS)
}

/// The grid's height for `cells` cells.
pub fn grid_height(cells: usize) -> f64 {
    cells.div_ceil(COLUMNS) as f64 * CELL
}

/// The cell at a point in the grid (inset from its left edge), if there is one.
pub fn cell_at(x: f64, y: f64, cells: usize) -> Option<usize> {
    let x = x - GRID_INSET;
    if x < 0.0 || y < 0.0 || x >= COLUMNS as f64 * CELL {
        return None;
    }
    let i = (y / CELL) as usize * COLUMNS + (x / CELL) as usize;
    (i < cells).then_some(i)
}

// MARK: - Icons

/// Cra's Icon-tab glyphs past Arc's 56.
const EXTRA_SYMBOLS: &[&str] = &[
    "house.fill", "building.2.fill", "briefcase.fill", "graduationcap.fill",
    "cart.fill", "creditcard.fill", "lock.fill", "key.fill",
    "wifi", "antenna.radiowaves.left.and.right", "desktopcomputer", "laptopcomputer",
    "iphone", "headphones", "camera.fill", "photo.fill",
    "mic.fill", "speaker.wave.2.fill", "tv.fill", "gamecontroller.fill",
    "car.fill", "bicycle", "bus.fill", "ferry.fill",
    "figure.walk", "figure.run", "cup.and.saucer.fill", "drop.fill",
    "snowflake", "umbrella.fill", "tree.fill", "mountain.2.fill",
    "tent.fill", "binoculars.fill", "location.fill", "tag.fill",
    "link", "paperplane.fill", "printer.fill", "scissors",
    "pencil", "paintbrush.pointed.fill", "sparkles", "crown.fill",
    "trophy.fill", "medal.fill", "target", "puzzlepiece.fill",
    "chart.bar.fill", "clock.fill", "hourglass", "magnifyingglass",
    "newspaper.fill", "hammer.fill", "stethoscope", "cross.case.fill",
    "pill.fill", "flask.fill", "atom", "cat.fill",
    "dog.fill", "fish.fill", "bird.fill", "tortoise.fill",
];

/// The Icon tab before anything is typed: Arc's 56 glyphs in its order (7 rows of 8), then Cra's
/// extras. Arc's planet, pizza and skull are among them, drawn from Ionicons.
pub fn picker_symbols() -> Vec<&'static str> {
    crate::import::ARC_ICONS[..56].iter().map(|(_, s)| *s).chain(EXTRA_SYMBOLS.iter().copied()).collect()
}

/// The script and right-to-left variants of a glyph, which the SF Symbols app keeps apart.
const LOCALE_SUFFIXES: &[&str] = &[
    "ar", "bn", "el", "gu", "he", "hi", "ja", "km", "kn", "ko", "ml", "mni", "mr", "my", "or", "pa", "rtl", "ru", "sat", "si",
    "ta", "te", "th", "zh",
];

/// Whether the picker offers a symbol: not one Apple keeps for its own features, nor a script
/// variant (Cra's make-sf-symbol-catalog.py).
pub fn offered(name: &str, restricted: bool) -> bool {
    if restricted {
        return false;
    }
    match name.rsplit_once('.') {
        Some((_, last)) => !LOCALE_SUFFIXES.contains(&last),
        None => true,
    }
}

struct SymbolEntry {
    name: String,
    parts: Vec<String>,
    words: Vec<String>,
}

/// The SF Symbols the Mac draws, searched by name and by the SF Symbols app's keywords (Cra's
/// SFSymbolCatalog). The app reads them from macOS' own metadata; with none, only the picker's
/// own list is searched, by name.
pub struct SymbolCatalog {
    entries: Vec<SymbolEntry>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    Part,
    PartPrefix,
    Keyword,
    Inside,
}

impl SymbolCatalog {
    /// From (name, keywords) in browsing order.
    pub fn new(rows: impl IntoIterator<Item = (String, Vec<String>)>) -> SymbolCatalog {
        let entries = rows
            .into_iter()
            .map(|(name, keywords)| SymbolEntry {
                parts: name.split('.').map(str::to_string).collect(),
                words: keywords.iter().flat_map(|k| k.to_lowercase().split([' ', ',']).filter(|w| !w.is_empty()).map(str::to_string).collect::<Vec<_>>()).collect(),
                name,
            })
            .collect();
        SymbolCatalog { entries }
    }

    /// The picker's own list, with no keywords: what is searched when macOS' metadata can't be read.
    pub fn fallback() -> SymbolCatalog {
        SymbolCatalog::new(picker_symbols().into_iter().map(|s| (s.to_string(), Vec::new())))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Symbols matching every typed word, closest first: a word that is a whole part of the name,
    /// then one a part starts with, then a keyword, then letters inside the name; a name whose
    /// first part starts with a word before others; shorter names first; then browsing order. An
    /// empty query browses everything in order.
    pub fn search(&self, query: &str) -> Vec<&str> {
        let query = query.to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        if terms.is_empty() {
            return self.entries.iter().map(|e| e.name.as_str()).collect();
        }
        let mut ranked: Vec<(Match, bool, usize, usize)> = Vec::new();
        'entries: for (index, entry) in self.entries.iter().enumerate() {
            let mut weakest = Match::Part;
            for term in &terms {
                let Some(m) = Self::matches(term, entry) else { continue 'entries };
                weakest = weakest.max(m);
            }
            let leads = terms.iter().any(|t| entry.parts[0].starts_with(t));
            ranked.push((weakest, !leads, entry.name.len(), index));
        }
        ranked.sort();
        ranked.into_iter().map(|(_, _, _, i)| self.entries[i].name.as_str()).collect()
    }

    fn matches(term: &str, entry: &SymbolEntry) -> Option<Match> {
        let mut best = None;
        for part in entry.parts.iter().filter(|p| p.starts_with(term)) {
            if part.len() == term.len() {
                return Some(Match::Part);
            }
            best = Some(Match::PartPrefix);
        }
        if best.is_some() {
            return best;
        }
        if entry.words.iter().any(|w| w.starts_with(term)) {
            return Some(Match::Keyword);
        }
        entry.name.contains(term).then_some(Match::Inside)
    }

    /// What the Icon tab's grid shows: the picker's list until something is typed, then the
    /// matches, leaving out the three symbols that stand in for Arc's Ionicons glyphs (a search for
    /// "globe" shouldn't offer a planet).
    pub fn picker_results(&self, query: &str, suggestions: &[&str]) -> Vec<String> {
        if query.trim().is_empty() {
            return suggestions.iter().map(|s| s.to_string()).collect();
        }
        self.search(query)
            .into_iter()
            .filter(|s| crate::sidebar::SpaceIcon::ionicon(s).is_none())
            .map(str::to_string)
            .collect()
    }

    /// Return in the search field picks the first match of a search.
    pub fn return_pick(&self, query: &str, suggestions: &[&str]) -> Option<String> {
        if query.trim().is_empty() {
            return None;
        }
        self.picker_results(query, suggestions).into_iter().next()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> SymbolCatalog {
        let row = |n: &str, k: &[&str]| (n.to_string(), k.iter().map(|s| s.to_string()).collect());
        SymbolCatalog::new([
            row("moon.stars", &["night"]),
            row("star", &["favorite", "rating"]),
            row("star.fill", &["favorite", "rating"]),
            row("tachometer", &[]),
            row("house", &["home", "building"]),
            row("house.fill", &["home", "building"]),
            row("sparkles", &["star", "magic"]),
            row("syringe", &["covid vaccine", "medicine"]),
            row("creditcard", &["credit card", "payment"]),
            row("globe.americas.fill", &["world"]),
        ])
    }

    #[test]
    fn the_emoji_run_across_arcs_eight_categories() {
        let categories = emoji_categories();
        let ids: Vec<&str> = categories.iter().map(|c| c.id).collect();
        assert_eq!(ids, ["smileys", "nature", "food", "activities", "travel", "objects", "symbols", "flags"]);
        assert_eq!(categories.iter().map(|c| c.len).sum::<usize>(), all_emoji().len());
        assert!(all_emoji().len() > 1800);
        assert_eq!(all_emoji()[0], Emoji { emoji: "😀", name: "grinning face" });
        assert_eq!(categories[1].symbol, "sun.max");
        // Each category's run starts where the last one ended.
        for pair in categories.windows(2) {
            assert_eq!(pair[0].start + pair[0].len, pair[1].start);
        }
        // No skin-tone variants.
        assert!(!all_emoji().iter().any(|e| e.emoji.contains('\u{1F3FB}')));
    }

    #[test]
    fn an_emoji_search_needs_every_word() {
        let found = search_emoji("Grinning Sweat");
        assert_eq!(found.iter().map(|e| e.emoji).collect::<Vec<_>>(), ["😅"]);
        assert!(search_emoji("  ").is_empty());
        assert!(search_emoji("bird").iter().any(|e| e.emoji == "🐦"));
        assert!(search_emoji("zzzz").is_empty());
    }

    #[test]
    fn the_grid_opens_on_the_current_emojis_row() {
        let bird = all_emoji().iter().position(|e| e.emoji == "🐦").unwrap();
        assert_eq!(row_anchor("🐦"), Some(bird - bird % 8));
        assert_eq!(row_anchor("😀"), Some(0));
        assert_eq!(row_anchor("not an emoji"), None);
    }

    #[test]
    fn a_point_finds_its_cell() {
        assert_eq!(cell_at(GRID_INSET + 1.0, 1.0, 20), Some(0));
        assert_eq!(cell_at(GRID_INSET + CELL * 7.5, CELL * 1.5, 20), Some(15));
        // Past the last cell, the inset, or the eighth column.
        assert_eq!(cell_at(GRID_INSET + CELL * 5.5, CELL * 2.5, 20), None);
        assert_eq!(cell_at(5.0, 1.0, 20), None);
        assert_eq!(cell_at(GRID_INSET + CELL * 8.0 + 1.0, 1.0, 20), None);
        assert_eq!(grid_height(17), CELL * 3.0);
    }

    #[test]
    fn the_icon_tab_opens_on_arcs_56_then_cras_extras() {
        let symbols = picker_symbols();
        assert_eq!(symbols.len(), 120);
        assert_eq!(symbols[0], "star.fill");
        assert_eq!(symbols[55], "tram.fill");
        assert_eq!(symbols[56], "house.fill");
        assert!(symbols.contains(&"globe.americas.fill"));
    }

    #[test]
    fn a_picker_opens_on_the_tab_of_the_spaces_icon() {
        assert_eq!(Tab::opening(true, true), Tab::Image);
        assert_eq!(Tab::opening(false, true), Tab::Icon);
        assert_eq!(Tab::opening(false, false), Tab::Emoji);
    }

    #[test]
    fn esc_clears_a_search_before_it_closes() {
        assert_eq!(escape("sta"), Escape::ClearSearch);
        assert_eq!(escape(""), Escape::Close);
    }

    #[test]
    fn script_variants_and_restricted_symbols_stay_out() {
        assert!(offered("character.book.closed", false));
        assert!(!offered("character.book.closed.ja", false));
        assert!(!offered("text.alignright.rtl", false));
        assert!(!offered("house", true));
        assert!(offered("house", false));
    }

    #[test]
    fn keywords_find_symbols_by_what_they_show() {
        let c = catalog();
        assert!(c.search("home").contains(&"house"));
        assert!(c.search("HOME").contains(&"house"));
        assert!(c.search("favorite").contains(&"star.fill"));
        // Every word of a keyword matches, and in any case.
        assert!(c.search("card").contains(&"creditcard"));
        assert!(c.search("covid").contains(&"syringe"));
    }

    #[test]
    fn every_word_has_to_match() {
        let c = catalog();
        let both = c.search("house fill");
        assert!(both.contains(&"house.fill"));
        assert!(!both.contains(&"house"));
        assert!(c.search("house zzzz").is_empty());
        assert_eq!(c.search("fill house").first(), Some(&"house.fill"));
    }

    #[test]
    fn closer_names_come_first() {
        let c = catalog();
        let results = c.search("star");
        // Whole parts, then a part that starts with the word, then a keyword.
        assert_eq!(results, ["star", "star.fill", "moon.stars", "sparkles"]);
        assert_eq!(c.search("house").first(), Some(&"house"));
    }

    #[test]
    fn keywords_come_before_letters_inside_a_word() {
        let c = catalog();
        assert_eq!(c.search("home"), ["house", "house.fill", "tachometer"]);
    }

    #[test]
    fn an_empty_query_browses_in_order() {
        let c = catalog();
        assert_eq!(c.search("  ").len(), c.len());
        assert_eq!(c.search("")[0], "moon.stars");
    }

    #[test]
    fn the_picker_shows_its_list_until_something_is_typed() {
        let c = catalog();
        let suggestions = ["star.fill", "globe.americas.fill"];
        assert_eq!(c.picker_results(" ", &suggestions), ["star.fill", "globe.americas.fill"]);
        // A search leaves out the stand-ins for Arc's own glyphs.
        assert!(c.picker_results("world", &suggestions).is_empty());
        assert_eq!(c.return_pick("star", &suggestions).as_deref(), Some("star"));
        assert_eq!(c.return_pick("", &suggestions), None);
        assert_eq!(c.return_pick("zzzz", &suggestions), None);
    }

    #[test]
    fn without_macos_metadata_the_pickers_own_list_is_searched() {
        let c = SymbolCatalog::fallback();
        assert_eq!(c.len(), 120);
        assert_eq!(c.search("house").first(), Some(&"house.fill"));
    }
}
