//! ebrowser's models and decisions: everything that decides something without a window or a
//! page. A port of Cra's CraCore (https://github.com/VictorKildahl/cra, MIT). Like CraCore, it
//! never touches AppKit or WebKit, so its tests run anywhere.

pub mod archive;
pub mod browser_import;
pub mod chromium_history;
pub mod close_successor;
pub mod codec;
pub mod downloads;
pub mod default_browser;
pub mod cookies;
pub mod command_bar;
pub mod drag;
pub mod favicon;
pub mod floating;
pub mod folder_peek;
pub mod full_screen;
pub mod icon_picker;
pub mod import;
pub mod keep_active;
pub mod key_bindings;
pub mod library;
pub mod link_drop;
pub mod link_routing;
pub mod link_tab_placement;
pub mod peek;
pub mod picks;
pub mod remove_favorite;
pub mod reopen_group;
pub mod repair;
pub mod reveal;
pub mod search_engines;
pub mod filter_lists;
pub mod live_folder;
pub mod palette;
pub mod permission;
pub mod profiles;
pub mod passwords;
pub mod settings;
pub mod sidebar;
pub mod site_search;
pub mod sidebar_header;
pub mod spaces;
pub mod split;
pub mod store;
pub mod tab_sleep;
pub mod theme;
pub mod tidy_tabs;
pub mod toolbar;
pub mod typed;
pub mod url;
pub mod windows;

pub use codec::{Id, Timestamp, to_cra_json};
pub use sidebar::{ContainerKind, ItemData, SidebarDocument, SidebarItem, Space, TabData};
pub use settings::AppSettings;
pub use theme::SpaceTheme;
pub use windows::WindowPrefs;
