//! How the models hold up with a lot in them: many tabs, a full Archive, a long history.
//! Timings print with `cargo test --release -p ebrowser-core --test scale -- --nocapture`; the
//! assertions are loose ceilings, there to catch work growing with the square of the size.

use std::time::{Duration, Instant};

use ebrowser_core::archive::{ArchiveReason, ArchivedItem, HistoryEntry, RankingData};
use ebrowser_core::command_bar::{Context, History};
use ebrowser_core::typed::SearchEngine;
use ebrowser_core::windows::WindowPrefs;
use ebrowser_core::{AppSettings, Id, SidebarDocument, Timestamp};

fn now() -> Timestamp {
    "2026-12-12T10:00:00Z".parse().unwrap()
}

fn timed<R>(label: &str, f: impl FnOnce() -> R) -> (R, Duration) {
    let start = Instant::now();
    let r = f();
    let took = start.elapsed();
    println!("{label:<44} {:>9.2} ms", took.as_secs_f64() * 1000.0);
    (r, took)
}

struct World {
    doc: SidebarDocument,
    archive: ebrowser_core::archive::Archive,
    history: History,
    today: Id,
    space: Id,
}

fn world(tabs: usize, archived: usize, visits: usize) -> (World, Duration) {
    let mut doc = SidebarDocument::fresh();
    let today = doc.spaces[0].today_container_id;
    let space = doc.spaces[0].id;
    let (_, add) = timed(&format!("add {tabs} tabs"), || {
        for n in 0..tabs {
            doc.add_tab(today, &format!("https://site{}.example/page/{n}", n % 500), false).unwrap();
        }
    });
    let mut archive = ebrowser_core::archive::Archive::new();
    // Tabs made and archived, so the Archive holds real entries.
    let extra: Vec<Id> = (0..archived).map(|n| doc.add_tab(today, &format!("https://old{}.example/{n}", n % 300), false).unwrap()).collect();
    timed(&format!("archive {archived} tabs"), || {
        for id in extra {
            doc.archive_tab(&mut archive, id, ArchiveReason::Manual, now());
        }
    });
    let entries = (0..visits)
        .map(|n| HistoryEntry {
            url: format!("https://visited{}.example/article/{n}", n % 2000),
            title: format!("Article {n} about things"),
            last_visit: now(),
            visit_count: (n % 7) as i64 + 1,
            profiles: None,
            typed_count: None,
        })
        .collect();
    (World { doc, archive, history: History::from_entries(entries), today, space }, add)
}

#[test]
#[ignore = "timing; run with --release --nocapture"]
fn lots_of_everything() {
    let (mut w, add) = world(20_000, 10_000, 50_000);
    let prefs = WindowPrefs::default();
    let (rows, rows_t) = timed("rows of Today", || w.doc.rows(w.today, &prefs));
    assert_eq!(rows.len(), 20_000);
    let (_, under_t) = timed("tabs under Today", || w.doc.tabs_under(w.today).len());
    let ranking = RankingData::default();
    let settings = AppSettings::default();
    let ctx = Context {
        doc: &w.doc,
        archive: &w.archive,
        history: &w.history,
        ranking: &ranking,
        settings: &settings,
        commands: &[],
        current_tab: None,
        focused_space: w.space,
        engine: SearchEngine::Google,
        home: "/Users/me",
        now: now(),
        remote: &[],
        keywords: &[],
        folder_space: None,
    };
    timed("command bar, unindexed: \"site1\"", || ctx.suggestions("site1"));
    let (index, index_t) = timed("command bar: index made when it opens", || ctx.index());
    let (_, bar_t) = timed("command bar: \"site1\"", || ctx.suggestions_in("site1", &index));
    timed("command bar: \"article 4\"", || ctx.suggestions_in("article 4", &index));
    timed("command bar: empty (recent)", || ctx.suggestions_in("", &index));
    let offset = chrono::FixedOffset::east_opt(3600).unwrap();
    let filter = ebrowser_core::library::ArchiveFilter::default();
    let (_, library_t) = timed("Library: Archive listed by day", || {
        let shown = ebrowser_core::library::archive_shown(w.archive.iter(), "", &filter);
        ebrowser_core::library::grouped(shown, |e| e.archived_at, now(), offset).len()
    });
    timed("Library: History listed by day", || {
        let shown = ebrowser_core::library::history_shown(w.history.by_url.values(), "");
        ebrowser_core::library::grouped(shown, |h| h.last_visit, now(), offset).len()
    });
    timed("sidebar copied", || w.doc.clone().items.len());
    timed("archive copied", || w.archive.clone().len());
    let (_, save_t) = timed("sidebar.json written", || ebrowser_core::to_cra_json(&w.doc).unwrap().len());
    timed("archive.json written", || ebrowser_core::to_cra_json(&w.archive).unwrap().len());
    let ids: Vec<Id> = rows.iter().take(200).map(|r| r.id).collect();
    let (_, close_t) = timed("close 200 tabs to the Archive", || {
        for id in ids {
            w.doc.archive_tab(&mut w.archive, id, ArchiveReason::Manual, now());
        }
    });
    // Ceilings far above what a linear model needs, well under what a quadratic one takes.
    for (what, took, max) in [
        ("adding tabs", add, 2000),
        ("rows", rows_t, 200),
        ("tabs under", under_t, 200),
        ("command bar index", index_t, 1000),
        ("command bar", bar_t, 100),
        ("saving", save_t, 1500),
        ("Library", library_t, 300),
        ("closing", close_t, 500),
    ] {
        assert!(took < Duration::from_millis(max), "{what} took {took:?}");
    }
}

#[test]
#[ignore = "timing; run with --release --nocapture"]
fn archive_front_insert_cost() {
    println!("ArchivedItem is {} bytes", std::mem::size_of::<ArchivedItem>());
    let (mut w, _) = world(10, 10_000, 0);
    let ids: Vec<Id> = (0..200).map(|n| w.doc.add_tab(w.today, &format!("https://x.example/{n}"), false).unwrap()).collect();
    timed("archive 200 more into a full Archive", || {
        for id in ids {
            w.doc.archive_tab(&mut w.archive, id, ArchiveReason::Manual, now());
        }
    });
}

#[test]
#[ignore = "timing; run with --release --nocapture"]
fn where_closing_a_tab_goes() {
    println!("SidebarItem is {} bytes", std::mem::size_of::<ebrowser_core::SidebarItem>());
    let (mut w, _) = world(30_000, 0, 0);
    let ids: Vec<Id> = w.doc.item(w.today).unwrap().children.iter().take(500).copied().collect();
    timed("500 × children sweep", || {
        for id in &ids {
            for item in &mut w.doc.items {
                item.children.retain(|c| c != id);
            }
        }
    });
    timed("500 × item lookups", || ids.iter().filter(|id| w.doc.item(**id).is_some()).count());
    timed("500 × remove_item", || {
        for id in &ids {
            w.doc.remove_item(*id);
        }
    });
}

fn context<'a>(w: &'a World, ranking: &'a RankingData, settings: &'a AppSettings) -> Context<'a> {
    Context {
        doc: &w.doc,
        archive: &w.archive,
        history: &w.history,
        ranking,
        settings,
        commands: &[],
        current_tab: None,
        focused_space: w.space,
        engine: SearchEngine::Google,
        home: "/Users/me",
        now: now(),
        remote: &[],
        keywords: &[],
        folder_space: None,
    }
}

fn listed(r: &ebrowser_core::command_bar::SuggestionResult) -> Vec<(String, String)> {
    r.items.iter().map(|s| (s.id.clone(), format!("{:.3}", s.score))).collect()
}

/// An index made when the bar opened lists what indexing on every keystroke does, and passes
/// over what went since.
#[test]
fn a_kept_index_lists_the_same() {
    let (mut w, _) = world(300, 200, 2000);
    let (ranking, settings) = (RankingData::default(), AppSettings::default());
    let index = context(&w, &ranking, &settings).index();
    for q in ["site1", "old2", "article 4", "visited1", "page", "x", "example"] {
        let ctx = context(&w, &ranking, &settings);
        assert_eq!(listed(&ctx.suggestions_in(q, &index)), listed(&ctx.suggestions(q)), "{q}");
    }
    // What each source offers shows up.
    let ctx = context(&w, &ranking, &settings);
    for (q, kind) in [("site1", "tab:"), ("old2", "arch:"), ("visited1", "hist:")] {
        assert!(ctx.suggestions_in(q, &index).items.iter().any(|s| s.id.starts_with(kind)), "{q}");
    }
    // A tab closed and an archived tab restored while the bar is open are passed over.
    let first = w.doc.item(w.today).unwrap().children[0];
    let url = w.doc.item(first).unwrap().tab().unwrap().url.replace("https://", "");
    let back = w.archive[0].id();
    let back_url = w.archive[0].item.tab().unwrap().url.replace("https://", "");
    let ctx = context(&w, &ranking, &settings);
    assert!(ctx.suggestions_in(&url, &index).items.iter().any(|s| s.id == format!("tab:{first}")));
    assert!(ctx.suggestions_in(&back_url, &index).items.iter().any(|s| s.id == format!("arch:{back}")));
    w.doc.archive_tab(&mut w.archive, first, ArchiveReason::Manual, now());
    w.doc.restore_archived(&mut w.archive, back, w.space, false, now());
    let ctx = context(&w, &ranking, &settings);
    assert!(ctx.suggestions_in(&url, &index).items.iter().all(|s| s.id != format!("tab:{first}")));
    assert!(ctx.suggestions_in(&back_url, &index).items.iter().all(|s| s.id != format!("arch:{back}")));
}

#[test]
#[ignore = "timing: cargo test --release --test scale -- --ignored --nocapture"]
fn adding_many_tabs() {
    let mut doc = ebrowser_core::sidebar::SidebarDocument::fresh();
    let today = doc.spaces[0].today_container_id;
    let started = std::time::Instant::now();
    for i in 0..20_000 {
        let id = doc.add_tab(today, &format!("https://example.com/{i}"), false).unwrap();
        // As the app does: the new tab is looked up at once (its title, its selection).
        assert!(doc.item(id).is_some());
    }
    println!("20 000 tabs added in {:?}", started.elapsed());
}
