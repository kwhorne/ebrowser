//! Arc 1.171's space icon picker (Cra's SpaceIconPicker): a popover with Emoji | Icon | Image tabs
//! and a trash button, a search field, an 8-wide grid, and the emoji's category bar. The rules and
//! sizes are Cra's, measured from Arc (1 Nov 2026); the drawing is the app's.

use std::sync::OnceLock;

/// The popover's content, without a footer.
/// More folder icons' footer under a folder's picker (Cra's footerHeight), and its Inside Folder |
/// Replace Folder control's width.
pub const FOOTER_HEIGHT: f64 = 40.0;
pub const PLACE_WIDTH: f64 = 220.0;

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
    categories: Vec<String>,
}

/// A category of the Icon tab's menu, as the SF Symbols app has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SymbolCategory {
    pub id: String,
    pub title: String,
    /// The SF Symbol beside it in the menu, and on the menu's button while it is chosen.
    pub icon: String,
}

/// What the Icon tab browses and searches: the picker's own list until something is typed (a
/// search then covers every symbol), every symbol, or one category (Cra's SFSymbolCatalog.Scope).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Suggested,
    All,
    Category(String),
}

/// The SF Symbols app's showcase categories, whose symbols all sit in a real one too.
const SKIPPED_CATEGORIES: &[&str] = &["all", "whatsnew", "draw", "variable", "multicolor"];

/// A category's title: its key, capitalised, but for the four the SF Symbols app spells out.
pub fn category_title(id: &str) -> String {
    match id {
        "objectsandtools" => "Objects & Tools".into(),
        "cameraandphotos" => "Camera & Photos".into(),
        "privacyandsecurity" => "Privacy & Security".into(),
        "textformatting" => "Text Formatting".into(),
        _ => {
            let mut chars = id.chars();
            chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
        }
    }
}

/// The folder picker's grid before anything is typed (Cra's FolderIconPick.pickerSuggestions):
/// Arc's 24 folder glyphs in Arc's order, then the space picker's symbols, so a folder can match
/// its space; less the three a space draws as Arc's own artwork, which on a folder would be the
/// plain SF Symbol.
pub fn folder_picker_suggestions() -> Vec<String> {
    use crate::sidebar::{FolderIconPick, FolderSymbol, SpaceIcon};
    FolderSymbol::ALL
        .into_iter()
        .map(|s| FolderIconPick::Arc(s).picker_id())
        .chain(picker_symbols().into_iter().filter(|s| SpaceIcon::ionicon(s).is_none()).map(str::to_string))
        .collect()
}

/// A tab's own icon from Change Icon… is kept in the favicon cache under a key of its own (Cra's
/// TabCustomIcon): its prefix says what was picked. A symbol is drawn in black, so it turns light on
/// a dark sidebar as a site's dark glyph does; an emoji and a picture keep their colours.
pub const CUSTOM_EMOJI_PREFIX: &str = "custom-emoji-";
pub const CUSTOM_SYMBOL_PREFIX: &str = "custom-symbol-";
pub const CUSTOM_IMAGE_PREFIX: &str = "custom-";

/// Whether a favicon key is a tab's own icon from Change Icon….
pub fn is_custom_icon_key(key: &str) -> bool {
    key.starts_with(CUSTOM_IMAGE_PREFIX)
}

/// The SF Symbols the Mac draws, searched by name and by the SF Symbols app's keywords, and browsed
/// by its categories (Cra's SFSymbolCatalog). The app reads them from macOS' own metadata; with
/// none, only the picker's own list is searched, by name.
pub struct SymbolCatalog {
    entries: Vec<SymbolEntry>,
    categories: Vec<SymbolCategory>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    Part,
    PartPrefix,
    Keyword,
    Inside,
}

impl SymbolCatalog {
    /// From (name, keywords, categories) in the SF Symbols app's order, and its categories as
    /// (key, icon) in its order. The showcase categories and any with no symbol are left out. All
    /// browses category by category, as the SF Symbols app groups them, then the rest.
    pub fn new(rows: impl IntoIterator<Item = (String, Vec<String>, Vec<String>)>, categories: &[(String, String)]) -> SymbolCatalog {
        let rows: Vec<SymbolEntry> = rows
            .into_iter()
            .map(|(name, keywords, categories)| SymbolEntry {
                parts: name.split('.').map(str::to_string).collect(),
                words: keywords.iter().flat_map(|k| k.to_lowercase().split([' ', ',']).filter(|w| !w.is_empty()).map(str::to_string).collect::<Vec<_>>()).collect(),
                categories: categories.into_iter().filter(|c| !SKIPPED_CATEGORIES.contains(&c.as_str())).collect(),
                name,
            })
            .collect();
        let categories: Vec<SymbolCategory> = categories
            .iter()
            .filter(|(id, _)| !SKIPPED_CATEGORIES.contains(&id.as_str()) && rows.iter().any(|r| r.categories.contains(id)))
            .map(|(id, icon)| SymbolCategory { id: id.clone(), title: category_title(id), icon: icon.clone() })
            .collect();
        let mut order: Vec<usize> = Vec::with_capacity(rows.len());
        let mut placed = vec![false; rows.len()];
        for c in &categories {
            for (i, r) in rows.iter().enumerate() {
                if !placed[i] && r.categories.contains(&c.id) {
                    placed[i] = true;
                    order.push(i);
                }
            }
        }
        order.extend((0..rows.len()).filter(|i| !placed[*i]));
        let mut rows: Vec<Option<SymbolEntry>> = rows.into_iter().map(Some).collect();
        let entries = order.into_iter().filter_map(|i| rows[i].take()).collect();
        SymbolCatalog { entries, categories }
    }

    /// The picker's own list, with no keywords or categories: what is searched when macOS'
    /// metadata can't be read.
    pub fn fallback() -> SymbolCatalog {
        SymbolCatalog::new(picker_symbols().into_iter().map(|s| (s.to_string(), Vec::new(), Vec::new())), &[])
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn categories(&self) -> &[SymbolCategory] {
        &self.categories
    }

    /// Symbols matching every typed word, in `category` if one is given, closest first: a word that
    /// is a whole part of the name, then one a part starts with, then a keyword, then letters inside
    /// the name; a name whose first part starts with a word before others; shorter names first;
    /// then browsing order. An empty query browses them all in order.
    pub fn search(&self, query: &str, category: Option<&str>) -> Vec<&str> {
        let query = query.to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        let within = |e: &SymbolEntry| category.is_none_or(|c| e.categories.iter().any(|x| x == c));
        if terms.is_empty() {
            return self.entries.iter().filter(|e| within(e)).map(|e| e.name.as_str()).collect();
        }
        let mut ranked: Vec<(Match, bool, usize, usize)> = Vec::new();
        'entries: for (index, entry) in self.entries.iter().enumerate() {
            if !within(entry) {
                continue;
            }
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

    /// What the Icon tab's grid shows for `scope`: Suggested is the picker's list until something
    /// is typed, then a search of every symbol; All and a category browse or search theirs. The
    /// three symbols that stand in for Arc's Ionicons glyphs stay out of the browsing and the
    /// searches (a search for "globe" shouldn't offer a planet).
    pub fn picker_results(&self, query: &str, scope: &Scope, suggestions: &[&str]) -> Vec<String> {
        let found = match scope {
            Scope::Suggested if query.trim().is_empty() => return suggestions.iter().map(|s| s.to_string()).collect(),
            Scope::Suggested | Scope::All => self.search(query, None),
            Scope::Category(id) => self.search(query, Some(id)),
        };
        found.into_iter().filter(|s| crate::sidebar::SpaceIcon::ionicon(s).is_none()).map(str::to_string).collect()
    }

    /// Return in the search field picks the first match of a search.
    pub fn return_pick(&self, query: &str, scope: &Scope, suggestions: &[&str]) -> Option<String> {
        if query.trim().is_empty() {
            return None;
        }
        self.picker_results(query, scope, suggestions).into_iter().next()
    }

    /// The scope the Icon tab opens on: All when the space's symbol isn't among the suggestions
    /// but is a symbol this Mac has, so the grid can show it; else Suggested.
    pub fn opening_scope(&self, current: Option<&str>, suggestions: &[&str]) -> Scope {
        match current {
            Some(c) if !suggestions.contains(&c) && self.entries.iter().any(|e| e.name == c) => Scope::All,
            _ => Scope::Suggested,
        }
    }

    /// The SF Symbol on the scope menu's button.
    pub fn scope_icon(&self, scope: &Scope) -> String {
        match scope {
            Scope::Suggested => "star".into(),
            Scope::All => "square.grid.2x2".into(),
            Scope::Category(id) => self.categories.iter().find(|c| &c.id == id).map(|c| c.icon.clone()).unwrap_or_else(|| "square.grid.2x2".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> SymbolCatalog {
        let row = |n: &str, k: &[&str], c: &[&str]| (n.to_string(), k.iter().map(|s| s.to_string()).collect(), c.iter().map(|s| s.to_string()).collect());
        SymbolCatalog::new(
            [
                row("moon.stars", &["night"], &["weather", "nature"]),
                row("star", &["favorite", "rating"], &["shapes", "whatsnew"]),
                row("star.fill", &["favorite", "rating"], &["shapes"]),
                row("tachometer", &[], &[]),
                row("house", &["home", "building"], &["home"]),
                row("house.fill", &["home", "building"], &["home"]),
                row("sparkles", &["star", "magic"], &["weather"]),
                row("syringe", &["covid vaccine", "medicine"], &["health"]),
                row("creditcard", &["credit card", "payment"], &["commerce"]),
                row("globe.americas.fill", &["world"], &["maps"]),
            ],
            &[
                ("all".into(), "square.grid.2x2".into()),
                ("whatsnew".into(), "sparkles".into()),
                ("weather".into(), "cloud.sun".into()),
                ("home".into(), "house".into()),
                ("shapes".into(), "square.on.circle".into()),
                ("health".into(), "heart".into()),
                ("commerce".into(), "cart".into()),
                ("maps".into(), "map".into()),
                ("math".into(), "x.squareroot".into()),
            ],
        )
    }

    impl SymbolCatalog {
        fn search_all(&self, query: &str) -> Vec<&str> {
            self.search(query, None)
        }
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
        assert!(c.search_all("home").contains(&"house"));
        assert!(c.search_all("HOME").contains(&"house"));
        assert!(c.search_all("favorite").contains(&"star.fill"));
        // Every word of a keyword matches, and in any case.
        assert!(c.search_all("card").contains(&"creditcard"));
        assert!(c.search_all("covid").contains(&"syringe"));
    }

    #[test]
    fn every_word_has_to_match() {
        let c = catalog();
        let both = c.search_all("house fill");
        assert!(both.contains(&"house.fill"));
        assert!(!both.contains(&"house"));
        assert!(c.search_all("house zzzz").is_empty());
        assert_eq!(c.search_all("fill house").first(), Some(&"house.fill"));
    }

    #[test]
    fn closer_names_come_first() {
        let c = catalog();
        let results = c.search_all("star");
        // Whole parts, then a part that starts with the word, then a keyword.
        assert_eq!(results, ["star", "star.fill", "moon.stars", "sparkles"]);
        assert_eq!(c.search_all("house").first(), Some(&"house"));
    }

    #[test]
    fn keywords_come_before_letters_inside_a_word() {
        let c = catalog();
        assert_eq!(c.search_all("home"), ["house", "house.fill", "tachometer"]);
    }

    #[test]
    fn an_empty_query_browses_in_order() {
        let c = catalog();
        assert_eq!(c.search_all("  ").len(), c.len());
        assert_eq!(c.search_all("")[0], "moon.stars");
    }

    #[test]
    fn the_picker_shows_its_list_until_something_is_typed() {
        let c = catalog();
        let suggestions = ["star.fill", "globe.americas.fill"];
        let s = Scope::Suggested;
        assert_eq!(c.picker_results(" ", &s, &suggestions), ["star.fill", "globe.americas.fill"]);
        // A search leaves out the stand-ins for Arc's own glyphs.
        assert!(c.picker_results("world", &s, &suggestions).is_empty());
        assert_eq!(c.return_pick("star", &s, &suggestions).as_deref(), Some("star"));
        assert_eq!(c.return_pick("", &s, &suggestions), None);
        assert_eq!(c.return_pick("zzzz", &s, &suggestions), None);
    }

    #[test]
    fn the_folder_picker_opens_on_arcs_24_glyphs_then_the_space_symbols() {
        use crate::sidebar::{FolderIconPick, FolderSymbol};
        let s = folder_picker_suggestions();
        assert_eq!(s[0], "folder:star");
        assert_eq!(s[23], "folder:skull");
        assert_eq!(s.len(), 24 + picker_symbols().len() - 3);
        // Planet, pizza and skull are Arc's artwork on a space only.
        assert!(!s.iter().any(|x| x == "globe.americas.fill" || x == "theatermasks.fill"));
        assert_eq!(FolderIconPick::from_picker_id("folder:bolt"), Some(FolderIconPick::Arc(FolderSymbol::Bolt)));
        assert_eq!(FolderIconPick::from_picker_id("bolt"), Some(FolderIconPick::System("bolt".into())));
        assert_eq!(FolderIconPick::from_picker_id("emoji:🍕"), Some(FolderIconPick::Emoji("🍕".into())));
        assert_eq!(FolderIconPick::from_picker_id("folder:nosuch"), None);
        assert_eq!(FolderIconPick::from_picker_id("emoji:"), None);
        assert_eq!(FolderIconPick::from_picker_id(""), None);
        assert_eq!(FolderSymbol::Bolt.title(), "Lightning");
        assert_eq!(FolderSymbol::Planet.ionicon(), '\u{f472}');
        for s in FolderSymbol::ALL {
            assert_eq!(FolderSymbol::from_name(s.name()), Some(s));
        }
    }

    #[test]
    fn a_folders_pick_clears_the_other_kinds() {
        use crate::sidebar::{FolderIconPick, FolderSymbol, SidebarItem};
        let mut f = SidebarItem::new_folder("F", None);
        f.folder_symbol = Some(FolderSymbol::Star);
        f.folder_system_symbol = Some("leaf".into());
        // Both set: the SF Symbol is the newer pick.
        assert_eq!(f.folder_icon_pick(), Some(FolderIconPick::System("leaf".into())));
        f.set_folder_icon_pick(Some(FolderIconPick::Arc(FolderSymbol::Moon)));
        assert_eq!((f.folder_symbol, f.folder_system_symbol.as_deref()), (Some(FolderSymbol::Moon), None));
        f.set_folder_icon_pick(None);
        assert_eq!(f.folder_icon_pick(), None);
    }

    #[test]
    fn the_menu_has_the_sf_symbols_apps_categories_but_its_showcases() {
        let c = catalog();
        let ids: Vec<&str> = c.categories().iter().map(|x| x.id.as_str()).collect();
        // Showcases (all, whatsnew) and a category with no symbol (math) stay out.
        assert_eq!(ids, ["weather", "home", "shapes", "health", "commerce", "maps"]);
        assert_eq!(c.categories()[0].title, "Weather");
        assert_eq!(category_title("objectsandtools"), "Objects & Tools");
        assert_eq!(category_title("privacyandsecurity"), "Privacy & Security");
    }

    #[test]
    fn all_browses_category_by_category_then_the_rest() {
        let c = catalog();
        assert_eq!(
            c.search_all(""),
            ["moon.stars", "sparkles", "house", "house.fill", "star", "star.fill", "syringe", "creditcard", "globe.americas.fill", "tachometer"]
        );
        // All leaves out the stand-ins for Arc's glyphs.
        assert!(!c.picker_results("", &Scope::All, &[]).contains(&"globe.americas.fill".to_string()));
    }

    #[test]
    fn a_category_narrows_the_search() {
        let c = catalog();
        let weather = Scope::Category("weather".into());
        assert_eq!(c.picker_results("", &weather, &[]), ["moon.stars", "sparkles"]);
        assert_eq!(c.picker_results("star", &weather, &[]), ["moon.stars", "sparkles"]);
        assert!(c.picker_results("house", &weather, &[]).is_empty());
        assert!(c.picker_results("", &Scope::Category("nosuchcategory".into()), &[]).is_empty());
        assert_eq!(c.return_pick("star", &weather, &[]).as_deref(), Some("moon.stars"));
    }

    #[test]
    fn the_tab_opens_on_all_for_a_symbol_past_the_suggestions() {
        let c = catalog();
        let suggestions = ["star.fill"];
        assert_eq!(c.opening_scope(Some("star.fill"), &suggestions), Scope::Suggested);
        assert_eq!(c.opening_scope(Some("syringe"), &suggestions), Scope::All);
        // One this Mac doesn't have can't be shown anyway.
        assert_eq!(c.opening_scope(Some("no.such.symbol"), &suggestions), Scope::Suggested);
        assert_eq!(c.opening_scope(None, &suggestions), Scope::Suggested);
        assert_eq!(c.scope_icon(&Scope::Suggested), "star");
        assert_eq!(c.scope_icon(&Scope::All), "square.grid.2x2");
        assert_eq!(c.scope_icon(&Scope::Category("home".into())), "house");
    }

    #[test]
    fn without_macos_metadata_the_pickers_own_list_is_searched() {
        let c = SymbolCatalog::fallback();
        assert_eq!(c.len(), 120);
        assert_eq!(c.search_all("house").first(), Some(&"house.fill"));
    }
}
