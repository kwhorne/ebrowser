# ebrowser

A native macOS browser written in Rust, with Arc's sidebar instead of a tab strip. It is a port of
[Cra](https://github.com/VictorKildahl/cra) (MIT, see [NOTICE](NOTICE)) from Swift on Chromium to
Rust on WebKit.

## Decisions

- **macOS only.** The UI is native AppKit through the `objc2` crates.
- **Engine: the system's WebKit** (`WKWebView`). There are no Chrome extensions; WKWebExtension is
  the nearest substitute.
- **Goal: Cra's feature set.** Cra is the reference implementation.
- **The data folder stays compatible with Cra's.** `sidebar.json` and the other files are read and
  written in the same format, byte for byte, and Cra's own fixtures are the tests for that.

## Layout

| Crate | What it holds | Cra's counterpart |
|---|---|---|
| `crates/ebrowser-core` | Models and decisions, with no AppKit and no WebKit, with tests | `Packages/CraCore` |
| `crates/ebrowser-app` | The app: window, sidebar, pages, menus | `Sources/Cra` |

The rule is the same as in Cra: code that decides something without a window or a page goes in
`ebrowser-core`, with a test.

## Build and run

    cargo test                       # core tests, including Cra's fixtures
    cargo run -p ebrowser-app        # the browser

Data is stored in `~/Library/Application Support/ebrowser/`.

## Status

- [x] `sidebar.json`: spaces, containers, tabs, folders, splits, live folders and themes, loaded and
      saved as Cra does (all 8 sidebar fixtures)
- [x] `settings.json`: all 165 of Cra's settings, with its migrations and its strict and lenient keys
      (all 5 settings fixtures), Air Traffic Control routes, Developer Mode hosts, filter list catalog
- [x] Address versus search (`TypedURL`) and search engines
- [x] Minimal app: sidebar with Today tabs, address field, one WKWebView per tab, ⌘T/⌘W/⌘L/⌘R/⌘[/⌘];
      reads settings.json for the search engine and where new tabs go
- [ ] `windows.json`, `archive.json`, `keybindings.json` and the other fixtures
- [ ] Arc's own toolbar preference for the toolbar migration (needs Arc import)
- [ ] Spaces (switching, themes), pinned tabs, favorites, folders in the sidebar
- [ ] Command bar, auto-archive of Today, split view, Peek, Little Windows, ...
- [ ] App bundle (`.app`), signing
