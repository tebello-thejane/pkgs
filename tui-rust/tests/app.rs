//! Behaviour tests: drive the app with keys and pkgs messages, assert what it holds,
//! what it copied and which pkgs invocations it asked for. No process, no terminal.

mod common;

use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use common::*;
use pkgs_tui::app::{
    App, ChangeKind, DiffState, Effect, Focus, Item, Live, Overlay, SrcState, View,
};
use pkgs_tui::model::{SnapshotResult, parse_diff};
use pkgs_tui::pkgs::{CacheOutcome, DiffOutcome, Observation, PkgsMsg, SnapshotOutcome};
use pkgs_tui::sort::SortKey;
use pkgs_tui::state::UiState;
use pkgs_tui::timefmt::{Window, parse_ts};

const RUN_ID: &str = "20260923T154012-3f9a1c2e";

fn stale_count(app: &App) -> usize {
    app.rows.iter().filter(|r| r.stale).count()
}

fn source<'a>(app: &'a App, id: &str) -> &'a pkgs_tui::app::SourceRow {
    app.sources.iter().find(|s| s.id == id).expect("source row")
}

fn last_diff(h: &Harness) -> Option<Observation> {
    h.effects.iter().rev().find_map(|e| match e {
        Effect::RunDiff { observation, .. } => Some(observation.clone()),
        _ => None,
    })
}

fn diff_request(h: &Harness) -> u64 {
    h.effects
        .iter()
        .rev()
        .find_map(|e| match e {
            Effect::RunDiff { request, .. } => Some(*request),
            _ => None,
        })
        .expect("a diff was requested")
}

// ------------------------------------------------------------------ data flow

#[test]
fn start_asks_for_the_cache_then_the_live_run() {
    let h = Harness::new();
    assert_eq!(h.effects, [Effect::ReadCache, Effect::StartLive { run: 1 }]);
    assert_eq!(h.app.live, Live::Running);

    let mut opts = options();
    opts.use_cache = false;
    let h = Harness::with(opts, UiState::default(), View::All);
    assert_eq!(h.effects, [Effect::StartLive { run: 1 }], "--no-cache");
}

#[test]
fn cached_rows_are_unconfirmed_until_their_source_reports() {
    let mut h = Harness::new();
    h.cache(&shared("envelope-full.json"));
    assert_eq!(h.app.rows.len(), 499);
    assert_eq!(stale_count(&h.app), 499);
    assert!(h.app.data_from_cache);
    assert_eq!(h.app.data_ts, parse_ts("2026-09-23T18:21:41+02:00"));

    let msgs = stream(&shared("jsonl-full.txt"), 1);
    let mut msgs = msgs.into_iter();
    h.app.on_pkgs(msgs.next().unwrap());
    assert_eq!(source(&h.app, "apt").state, SrcState::Pending);
    assert_eq!(source(&h.app, "pipx").state, SrcState::Unavailable);
    assert_eq!(stale_count(&h.app), 499, "start confirms nothing");

    h.app.on_pkgs(msgs.next().unwrap());
    assert_eq!(
        source(&h.app, "cargo").state,
        SrcState::Done,
        "cargo reports first"
    );
    assert!(
        h.app
            .rows
            .iter()
            .filter(|r| r.pkg.source == "cargo")
            .all(|r| !r.stale)
    );
    assert_eq!(stale_count(&h.app), 499 - 15);
    assert_eq!(h.app.progress(), (1, 11));

    for m in msgs {
        h.app.on_pkgs(m);
    }
    assert_eq!(h.app.live, Live::Done);
    assert_eq!(stale_count(&h.app), 0);
    assert!(!h.app.data_from_cache);
    assert_eq!(h.app.alert, None);
}

#[test]
fn without_a_cache_the_table_fills_as_sources_report() {
    let mut h = Harness::new();
    h.app.on_pkgs(PkgsMsg::Cache(CacheOutcome::NoCache));
    assert!(h.app.rows.is_empty());
    assert!(h.app.sources.is_empty());

    let mut msgs = stream(&shared("jsonl-full.txt"), 1).into_iter();
    h.app.on_pkgs(msgs.next().unwrap());
    assert_eq!(h.app.sources.len(), 12);
    let pending = h
        .app
        .sources
        .iter()
        .filter(|s| s.state == SrcState::Pending)
        .count();
    assert_eq!(pending, 11);
    assert!(h.screen(120, 30).contains("collecting the inventory"));

    h.app.on_pkgs(msgs.next().unwrap());
    assert_eq!(h.app.rows.len(), 15);
    assert_eq!(h.app.visible.len(), 15);
}

#[test]
fn the_selection_stays_at_the_top_whatever_order_data_arrives_in() {
    let mut h = Harness::new();
    let mut msgs = stream(&shared("jsonl-full.txt"), 1).into_iter();
    h.app.on_pkgs(msgs.next().unwrap());
    h.app.on_pkgs(msgs.next().unwrap());
    // The cache lands after the first live source.
    h.cache(&shared("envelope-full.json"));
    for m in msgs {
        h.app.on_pkgs(m);
    }
    assert_eq!(h.app.sel, 0);
    assert_eq!(h.selected_name(), "@agentclientprotocol/claude-agent-acp");
    assert_eq!(
        h.app.rows.len(),
        499,
        "live cargo rows were not doubled by the cache"
    );
}

#[test]
fn an_adapter_failure_is_normal_and_keeps_what_was_known_about_that_source() {
    let mut h = Harness::new();
    h.cache(&shared("envelope-full.json"));
    h.live(&shared("jsonl-adapter-error.txt"));
    assert_eq!(h.app.live, Live::Done, "exit 2 is a finished run");
    assert_eq!(h.app.alert, None);
    match &source(&h.app, "snap").state {
        SrcState::Error(e) => assert!(e.contains("cannot communicate with server"), "{e}"),
        other => panic!("{other:?}"),
    }
    let snap: Vec<_> = h
        .app
        .rows
        .iter()
        .filter(|r| r.pkg.source == "snap")
        .collect();
    assert_eq!(snap.len(), 26, "the cached snap rows stay");
    assert!(snap.iter().all(|r| r.stale), "and stay marked unconfirmed");
    assert_eq!(stale_count(&h.app), 26, "every other source is live");

    // The error is on screen in the details pane once the source is focused.
    h.key(KeyCode::Tab);
    h.keys("j");
    assert!(h.screen(140, 36).contains("cannot communicate with server"));
}

#[test]
fn a_malformed_stream_keeps_the_data_and_raises_an_alert_until_refresh() {
    let mut h = Harness::new();
    h.cache(&shared("envelope-full.json"));
    h.live(&shared("jsonl-malformed.txt"));
    assert_eq!(h.app.live, Live::Failed);
    let alert = h.app.alert.clone().expect("alert");
    assert!(
        alert.starts_with("pkgs failed: malformed line: this is not json"),
        "{alert}"
    );
    assert_eq!(h.app.rows.len(), 499);
    assert!(h.app.sources.iter().all(|s| s.state != SrcState::Pending));
    assert!(h.screen(120, 30).contains("pkgs failed: malformed line"));

    h.keys("r");
    assert_eq!(h.app.alert, None);
    assert_eq!(h.effects.last(), Some(&Effect::StartLive { run: 2 }));
}

#[test]
fn a_run_that_never_ends_is_a_failure() {
    let mut h = Harness::new();
    h.app.on_pkgs(PkgsMsg::StreamFailed {
        run: 1,
        message: "fake failure".into(),
    });
    assert_eq!(h.app.alert.as_deref(), Some("pkgs failed: fake failure"));
    assert_eq!(h.app.live, Live::Failed);

    let mut h = Harness::new();
    h.app.on_pkgs(PkgsMsg::End {
        run: 1,
        exit: 7,
        duplicates: None,
    });
    assert_eq!(h.app.alert.as_deref(), Some("pkgs failed: exit 7"));
}

#[test]
fn a_schema_mismatch_loads_nothing() {
    let mut h = Harness::new();
    h.live(&shared("start-schema-2.txt"));
    assert_eq!(
        h.app.alert.as_deref(),
        Some("pkgs schema 2, this TUI speaks 1")
    );
    assert!(h.app.rows.is_empty());
    assert!(h.app.sources.is_empty());
    assert_eq!(h.app.live, Live::Failed);

    let mut h = Harness::new();
    h.app.on_pkgs(PkgsMsg::Cache(CacheOutcome::Schema(3)));
    assert_eq!(
        h.app.alert.as_deref(),
        Some("pkgs schema 3, this TUI speaks 1")
    );
    assert!(h.app.rows.is_empty());
}

#[test]
fn a_source_pkgs_no_longer_lists_goes_away_at_end() {
    let mut h = Harness::new();
    h.cache(&shared("envelope-full.json"));
    h.live(&own("jsonl-spec.txt"));
    let ids: Vec<&str> = h.app.sources.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["apt", "snap", "brew", "cargo", "pipx", "loose"]);
    assert_eq!(h.app.rows.len(), 9);
    assert_eq!(stale_count(&h.app), 0);
}

// ------------------------------------------------------------------- refresh

#[test]
fn refresh_keeps_the_selection_by_identity() {
    let mut h = Harness::loaded();
    h.keys("jjjjjjj");
    let name = h.selected_name();
    assert!(!name.is_empty());

    h.keys("s");
    assert_eq!(h.selected_name(), name, "re-sort keeps the row");

    h.keys("r");
    assert_eq!(h.effects.last(), Some(&Effect::StartLive { run: 2 }));
    assert_eq!(stale_count(&h.app), 499, "everything is unconfirmed again");
    h.live_as(&shared("jsonl-full.txt"), 2);
    assert_eq!(h.selected_name(), name);
    assert_eq!(stale_count(&h.app), 0);
}

#[test]
fn messages_from_a_superseded_run_are_ignored() {
    let mut h = Harness::loaded();
    h.keys("r");
    h.live_as(&shared("jsonl-full.txt"), 1);
    assert_eq!(h.app.live, Live::Running);
    assert_eq!(stale_count(&h.app), 499);
}

#[test]
fn refresh_is_refused_while_a_run_is_in_flight() {
    let mut h = Harness::new();
    h.keys("r");
    assert_eq!(h.toast(), "already refreshing");
    let starts = h
        .effects
        .iter()
        .filter(|e| matches!(e, Effect::StartLive { .. }))
        .count();
    assert_eq!(starts, 1);
}

// -------------------------------------------------------------------- filter

#[test]
fn the_filter_ranks_exact_then_prefix_then_substring_then_subsequence() {
    let mut h = Harness::loaded();
    h.keys("/rg");
    assert_eq!(h.app.focus, Focus::Filter);
    assert_eq!(h.selected_name(), "ripgrep", "exact match on the bin rg");
    let ranks: Vec<_> = h
        .app
        .visible
        .iter()
        .map(|v| v.hit.as_ref().unwrap().rank)
        .collect();
    assert!(
        ranks.windows(2).all(|w| w[0] <= w[1]),
        "ranks never go backwards"
    );
    assert!(h.app.visible.len() < 499);
    assert_eq!(h.app.view_total, 499);
}

#[test]
fn filter_editing_keys() {
    let mut h = Harness::loaded();
    h.keys("/ekp");
    assert_eq!(h.selected_name(), "ekphos");
    h.key(KeyCode::Enter);
    assert_eq!(h.app.focus, Focus::Table);
    assert_eq!(h.app.filter, "ekp", "Enter keeps the filter");

    h.keys("/");
    h.key(KeyCode::Backspace);
    assert_eq!(h.app.filter, "ek");
    h.keys("-monitor claude");
    h.ctrl('w');
    assert_eq!(h.app.filter, "ek-monitor ");
    h.ctrl('u');
    assert_eq!(h.app.filter, "");
    assert_eq!(h.app.visible.len(), 499);

    h.keys("zzzz");
    assert!(h.app.visible.is_empty());
    assert!(h.screen(120, 30).contains("No package matches \"zzzz\"."));
    h.key(KeyCode::Esc);
    assert_eq!(h.app.filter, "", "Esc clears");
    assert_eq!(h.app.focus, Focus::Table);
}

#[test]
fn letters_typed_into_the_filter_are_not_commands() {
    let mut h = Harness::loaded();
    h.keys("/qnd");
    assert!(!h.app.quit);
    assert_eq!(h.app.view, View::All);
    assert_eq!(h.app.filter, "qnd");
    h.app.on_key(ratatui::crossterm::event::KeyEvent::new(
        KeyCode::Char('c'),
        KeyModifiers::CONTROL,
    ));
    assert!(h.app.quit, "Ctrl-C quits from anywhere");
}

#[test]
fn the_query_argument_prefills_the_filter() {
    let mut opts = options();
    opts.query = "ekp".to_string();
    let mut h = Harness::with(opts, UiState::default(), View::All);
    h.cache(&shared("envelope-full.json"));
    assert_eq!(h.app.filter, "ekp");
    assert_eq!(h.selected_name(), "ekphos");
}

// ------------------------------------------------------------------- sources

#[test]
fn sources_toggle_by_number_by_space_and_all_at_once() {
    let mut h = Harness::loaded();
    assert_eq!(h.app.visible.len(), 499);
    h.keys("1");
    assert!(!source(&h.app, "apt").checked);
    assert_eq!(h.app.visible.len(), 499 - 351);
    h.keys("a");
    assert_eq!(h.app.visible.len(), 499);

    h.key(KeyCode::Tab);
    assert_eq!(h.app.focus, Focus::Sidebar);
    h.keys("j ");
    assert!(!source(&h.app, "snap").checked);
    assert_eq!(h.app.visible.len(), 499 - 26);

    h.key(KeyCode::Enter);
    assert_eq!(
        h.app.visible.len(),
        26,
        "Enter shows only the focused source"
    );
    h.key(KeyCode::Enter);
    assert_eq!(h.app.visible.len(), 499, "and again shows them all");

    h.key(KeyCode::Esc);
    assert_eq!(h.app.focus, Focus::Table);
    h.key(KeyCode::Left);
    assert_eq!(h.app.focus, Focus::Sidebar);
    h.key(KeyCode::Right);
    assert_eq!(h.app.focus, Focus::Table);
}

#[test]
fn the_source_option_starts_with_only_those_checked() {
    let mut opts = options();
    opts.only_sources = Some(vec!["cargo".into(), "uv".into()]);
    let mut h = Harness::with(opts, UiState::default(), View::All);
    h.cache(&shared("envelope-full.json"));
    h.live(&shared("jsonl-full.txt"));
    assert_eq!(h.app.visible.len(), 15 + 6);
    assert!(source(&h.app, "cargo").checked);
    assert!(!source(&h.app, "apt").checked);
}

#[test]
fn the_sidebar_can_be_hidden_and_focus_brings_it_back() {
    let mut h = Harness::loaded();
    assert!(h.screen(120, 30).contains("Sources"));
    h.keys("S");
    assert!(!h.app.state.sidebar);
    assert!(!h.screen(120, 30).contains("Sources"));
    h.key(KeyCode::Tab);
    assert!(h.app.state.sidebar);
    assert_eq!(h.app.focus, Focus::Sidebar);
    h.keys("S");
    assert_eq!(h.app.focus, Focus::Table, "hiding it gives the focus back");
}

// ---------------------------------------------------------------------- sort

#[test]
fn sort_cycles_and_is_kept_per_view() {
    let mut h = Harness::loaded();
    assert_eq!(h.app.state.sort_all.key, SortKey::Name);
    h.keys("s");
    assert_eq!(h.app.state.sort_all.key, SortKey::Installed);
    h.key(KeyCode::Home);
    assert_eq!(h.selected_name(), "markdown-tui-explorer", "newest first");
    h.keys("o");
    assert!(h.app.state.sort_all.reverse);
    h.key(KeyCode::Home);
    assert_ne!(h.selected_name(), "markdown-tui-explorer");

    h.keys("n");
    assert_eq!(
        h.app.state.sort_recent.key,
        SortKey::Installed,
        "recent has its own"
    );
    h.keys("s");
    assert_eq!(h.app.state.sort_recent.key, SortKey::Source);
    h.key(KeyCode::Esc);
    assert_eq!(h.app.view, View::All);
    assert_eq!(h.app.state.sort_all.key, SortKey::Installed);

    h.keys("sss");
    assert_eq!(
        h.app.state.sort_all.key,
        SortKey::Name,
        "four keys, back to the first"
    );
    assert!(
        !h.app.state.sort_all.reverse,
        "a new key starts in its natural direction"
    );
}

// --------------------------------------------------------------------- views

#[test]
fn n_shows_recent_newest_first_and_capital_n_cycles_the_window() {
    let mut h = Harness::loaded();
    h.keys("n");
    assert_eq!(h.app.view, View::Recent);
    assert_eq!(h.app.state.recent_window, Window::D7);
    assert!(h.screen(120, 30).contains("Recent 7d"));
    assert_eq!(h.selected_name(), "markdown-tui-explorer");

    let now = parse_ts(NOW).unwrap();
    let within = |secs: i64| {
        h.app
            .rows
            .iter()
            .filter(|r| r.ts.is_some_and(|t| t >= now - secs))
            .count()
    };
    let (week, month, dated) = (
        within(7 * 86_400),
        within(30 * 86_400),
        within(i64::MAX / 2),
    );
    assert_eq!(h.app.visible.len(), week);
    assert!(week > 0 && week < month && month < dated);

    h.keys("N");
    assert_eq!(h.app.state.recent_window, Window::D30);
    assert_eq!(h.app.visible.len(), month);
    h.keys("N");
    assert_eq!(h.app.state.recent_window, Window::All);
    assert_eq!(
        h.app.visible.len(),
        dated,
        "rows with no install time are never recent"
    );
    h.keys("N");
    assert_eq!(h.app.state.recent_window, Window::H1);
    h.key(KeyCode::Esc);
    assert_eq!(h.app.view, View::All);

    h.keys("N");
    assert_eq!(h.app.view, View::Recent, "N from another view opens recent");
    assert_eq!(h.app.state.recent_window, Window::H24);
}

#[test]
fn brackets_step_through_the_views() {
    let mut h = Harness::loaded();
    h.keys("]");
    assert_eq!(h.app.view, View::Recent);
    h.keys("]]");
    assert_eq!(h.app.view, View::Dups);
    h.keys("]");
    assert_eq!(h.app.view, View::All);
    h.keys("[");
    assert_eq!(h.app.view, View::Dups);
}

#[test]
fn each_view_remembers_its_own_selection() {
    let mut h = Harness::loaded();
    h.keys("jjj");
    let in_all = h.selected_name();
    h.keys("n");
    h.keys("jj");
    let in_recent = h.selected_name();
    h.key(KeyCode::Esc);
    assert_eq!(h.selected_name(), in_all);
    h.keys("n");
    assert_eq!(h.selected_name(), in_recent);
}

#[test]
fn enter_toggles_the_details_pane() {
    let mut h = Harness::loaded();
    assert!(h.screen(120, 30).contains("Details"));
    h.key(KeyCode::Enter);
    assert!(!h.app.state.details);
    assert!(!h.screen(120, 30).contains("Details"));
}

#[test]
fn help_opens_and_closes_on_any_key() {
    let mut h = Harness::loaded();
    h.keys("?");
    assert_eq!(h.app.overlay, Overlay::Help);
    let screen = h.screen(120, 34);
    assert!(
        screen.contains("clipboard recorder"),
        "the backend is named"
    );
    assert!(screen.contains("Nothing is ever run."));
    h.keys("q");
    assert_eq!(h.app.overlay, Overlay::None);
    assert!(!h.app.quit, "the key that closes help does nothing else");
    h.keys("q");
    assert!(h.app.quit);
}

// ----------------------------------------------------------------- clipboard

#[test]
fn the_action_keys_copy_and_toast_the_full_text() {
    let mut h = Harness::loaded();
    h.keys("/ekphos");
    h.key(KeyCode::Enter);
    h.keys("x");
    assert_eq!(h.toast(), "copied: cargo uninstall ekphos");
    h.keys("uiyY");
    assert_eq!(
        *h.copied.borrow(),
        [
            "cargo uninstall ekphos",
            "cargo install ekphos",
            "cargo info ekphos",
            "/home/wsl/.cargo/bin/ekphos",
            "ekphos",
        ]
    );
    assert!(h.screen(120, 30).contains("copied: ekphos"));
}

#[test]
fn a_missing_command_is_reported_and_nothing_is_copied() {
    let mut h = Harness::loaded_spec();
    h.keys("/fzf");
    h.key(KeyCode::Enter);
    assert_eq!(h.app.visible.len(), 2);
    h.keys("j");
    assert_eq!(h.app.selected_package().unwrap().source, "loose");
    h.keys("u");
    assert_eq!(h.toast(), "no upgrade command for fzf (loose)");
    assert!(h.copied.borrow().is_empty());

    h.key(KeyCode::Esc);
    h.keys("/libgmp");
    h.key(KeyCode::Enter);
    h.keys("y");
    assert_eq!(h.toast(), "no path for libgmp10 (apt)");
}

#[test]
fn a_toast_fades_after_three_seconds() {
    let mut h = Harness::loaded();
    h.keys("Y");
    assert!(h.app.toast.is_some());
    let now = parse_ts(NOW).unwrap();
    h.app.tick(now + 2, 2_900);
    assert!(h.app.toast.is_some());
    h.app.tick(now + 3, 3_000);
    assert!(h.app.toast.is_none());
}

#[test]
fn a_clipboard_failure_is_shown() {
    let mut app = App::new(
        options(),
        Box::new(FailingClipboard),
        UiState::default(),
        View::All,
    );
    app.tick(parse_ts(NOW).unwrap(), 0);
    app.start();
    for m in stream(&own("jsonl-spec.txt"), 1) {
        app.on_pkgs(m);
    }
    app.on_key(key(KeyCode::Char('Y')));
    assert_eq!(app.toast.unwrap().text, "copy failed: no clipboard here");
}

// --------------------------------------------------------- diff and snapshot

#[test]
fn todays_pkgs_gets_no_observation_flag() {
    let mut h = Harness::loaded();
    h.keys("d");
    assert_eq!(h.app.view, View::Diff);
    assert_eq!(h.app.diff, DiffState::Loading);
    assert_eq!(last_diff(&h), Some(Observation::Fresh));
}

#[test]
fn diff_names_the_cache_before_end_and_the_run_after() {
    let mut h = Harness::new();
    h.cache(&own("envelope-spec.json"));
    h.keys("d");
    assert_eq!(
        last_diff(&h),
        Some(Observation::Cached),
        "rows are still the cache's"
    );

    h.live(&own("jsonl-spec.txt"));
    assert_eq!(
        last_diff(&h),
        Some(Observation::Run(RUN_ID.into())),
        "the open diff view reloads against the finished run"
    );
    assert_eq!(h.app.observation(), Observation::Run(RUN_ID.into()));

    h.keys("r");
    assert_eq!(
        h.app.observation(),
        Observation::Cached,
        "a refresh in flight is not yet the observation on screen"
    );
}

#[test]
fn a_failed_run_leaves_the_cache_as_the_observation() {
    let mut h = Harness::new();
    h.cache(&own("envelope-spec.json"));
    h.app.on_pkgs(PkgsMsg::StreamFailed {
        run: 1,
        message: "boom".into(),
    });
    assert_eq!(h.app.observation(), Observation::Cached);
}

#[test]
fn the_diff_view_lists_added_removed_and_changed() {
    let mut h = Harness::loaded();
    h.keys("d");
    let diff = parse_diff(&read(&shared("diff-full.json"))).unwrap();
    // A reply to a request that was never made is dropped.
    h.app.on_pkgs(PkgsMsg::Diff {
        request: 99,
        outcome: DiffOutcome::Failed("stale".into()),
    });
    assert_eq!(h.app.diff, DiffState::Loading);

    let request = diff_request(&h);
    h.app.on_pkgs(PkgsMsg::Diff {
        request,
        outcome: DiffOutcome::Loaded(Box::new(diff)),
    });
    assert_eq!(h.app.counts.diff, Some(3));
    let rows: Vec<(String, ChangeKind)> = h
        .app
        .visible
        .iter()
        .map(|v| match v.item {
            Item::Diff(i) => {
                let r = h.app.diff_row(i).unwrap();
                (r.pkg.name.clone(), r.kind)
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("ekphos".to_string(), ChangeKind::Added),
            ("markdown-tui-explorer".to_string(), ChangeKind::Changed),
            ("tokei".to_string(), ChangeKind::Removed),
        ]
    );
    let screen = h.screen(130, 30);
    assert!(screen.contains("CHANGE"));
    assert!(screen.contains("~ 1.34.74 → 1.34.75"));
    assert!(screen.contains("+ added 0.50.20"));
    assert!(screen.contains("since 20260916T090000"));
    assert!(
        screen.contains("pkgs collected again for this diff"),
        "a diff that is not of the rows on screen says so"
    );

    h.keys("x");
    assert_eq!(h.toast(), "copied: cargo uninstall ekphos");
}

#[test]
fn no_snapshot_is_an_empty_state_with_the_way_out() {
    let mut h = Harness::loaded();
    h.keys("d");
    let request = diff_request(&h);
    h.app.on_pkgs(PkgsMsg::Diff {
        request,
        outcome: DiffOutcome::NoSnapshot("no snapshot yet".into()),
    });
    assert!(
        h.screen(120, 30)
            .contains("No snapshot yet. Press w to write one.")
    );
}

#[test]
fn a_diff_failure_is_shown_in_the_view() {
    let mut h = Harness::loaded();
    h.keys("d");
    let request = diff_request(&h);
    h.app.on_pkgs(PkgsMsg::Diff {
        request,
        outcome: DiffOutcome::Failed("pkgs: run X is no longer in the run store".into()),
    });
    let screen = h.screen(120, 30);
    assert!(screen.contains("diff failed"));
    assert!(screen.contains("no longer in the run store"));
}

#[test]
fn writing_a_snapshot_needs_a_yes() {
    let mut h = Harness::loaded_spec();
    h.keys("w");
    assert_eq!(h.app.overlay, Overlay::ConfirmSnapshot);
    assert!(h.screen(120, 30).contains("Write snapshot? [y/N]"));
    h.keys("n");
    assert_eq!(h.app.overlay, Overlay::None);
    assert!(
        !h.effects
            .iter()
            .any(|e| matches!(e, Effect::WriteSnapshot { .. }))
    );

    h.keys("w");
    h.key(KeyCode::Enter);
    assert!(
        !h.effects
            .iter()
            .any(|e| matches!(e, Effect::WriteSnapshot { .. })),
        "Enter is not a yes: the default is N"
    );

    h.keys("wy");
    assert_eq!(
        h.effects.last(),
        Some(&Effect::WriteSnapshot {
            observation: Observation::Run(RUN_ID.into())
        })
    );
    assert!(h.app.snapshot_busy);
    h.keys("w");
    assert_eq!(h.toast(), "a snapshot is already being written");
}

#[test]
fn a_written_snapshot_reloads_the_open_diff() {
    let mut h = Harness::loaded_spec();
    h.keys("d");
    let before = diff_request(&h);
    h.keys("wy");
    h.app.on_pkgs(PkgsMsg::Snapshot(SnapshotOutcome::Written(
        SnapshotResult {
            id: "20260923T154012".into(),
            packages: Some(9),
            complete: true,
            ..Default::default()
        },
    )));
    h.drain();
    assert_eq!(h.toast(), "snapshot 20260923T154012 written, 9 packages");
    assert!(!h.app.snapshot_busy);
    assert!(diff_request(&h) > before, "the diff view asked again");

    h.app.on_pkgs(PkgsMsg::Snapshot(SnapshotOutcome::Failed(
        "disk full".into(),
    )));
    assert_eq!(h.toast(), "snapshot failed: disk full");
}

#[test]
fn an_incomplete_snapshot_says_what_was_not_observed() {
    let mut h = Harness::loaded_spec();
    h.keys("wy");
    let mut errors = serde_json::Map::new();
    errors.insert("snap".into(), serde_json::Value::String("timeout".into()));
    h.app.on_pkgs(PkgsMsg::Snapshot(SnapshotOutcome::Written(
        SnapshotResult {
            id: "s1".into(),
            complete: false,
            errors,
            ..Default::default()
        },
    )));
    assert_eq!(
        h.toast(),
        "snapshot s1 written, incomplete: snap not observed"
    );
}

// ---------------------------------------------------------------- duplicates

#[test]
fn duplicate_markers_come_from_pkgs_and_flag_the_hidden_copy() {
    let h = Harness::loaded_spec();
    let mark = |name: &str, source: &str| {
        let row = h
            .app
            .rows
            .iter()
            .find(|r| r.pkg.name == name && r.pkg.source == source)
            .unwrap();
        h.app.dup_mark(&row.key)
    };
    assert_eq!(mark("zoxide", "cargo"), Some(true), "shadowed");
    assert_eq!(mark("zoxide", "loose"), Some(false), "runs");
    assert_eq!(mark("haskell-stack", "apt"), Some(true));
    assert_eq!(mark("glow", "snap"), Some(false));
    assert_eq!(mark("ekphos", "cargo"), None);
}

#[test]
fn cached_duplicates_show_from_the_first_frame_and_survive_a_failed_run() {
    let mut h = Harness::new();
    h.cache(&own("envelope-spec.json"));
    assert_eq!(h.app.dup_groups(), 4);
    assert!(!h.app.dups_final);
    h.app.on_pkgs(PkgsMsg::StreamFailed {
        run: 1,
        message: "boom".into(),
    });
    assert_eq!(h.app.dup_groups(), 4);
}

#[test]
fn the_dups_view_lists_every_copy_grouped_by_command() {
    let mut h = Harness::loaded_spec();
    h.keys("D");
    assert_eq!(h.app.view, View::Dups);
    assert_eq!(h.app.visible.len(), 8);
    assert_eq!(h.app.counts.dups, Some(4));
    let screen = h.screen(130, 30);
    for needle in [
        "Dups · 4 commands",
        "COMMAND",
        "◆ runs",
        "◇ shadowed",
        "◇ off-path",
        "sort command",
        "D  dups 4",
    ] {
        assert!(screen.contains(needle), "{needle:?} missing from\n{screen}");
    }

    h.keys("s");
    assert_eq!(h.app.sort_label(), "command", "s does nothing in dups");
}

#[test]
fn in_dups_the_keys_act_on_the_selected_copys_own_package() {
    let mut h = Harness::loaded_spec();
    h.keys("D");
    h.key(KeyCode::End);
    h.keys("x");
    assert_eq!(
        h.toast(),
        "copied: cargo uninstall zoxide",
        "the shadowed cargo copy, never the loose copy's rm"
    );
    h.keys("y");
    assert_eq!(h.toast(), "copied: /home/wsl/.cargo/bin/zoxide");

    // The copy of `stack` that runs belongs to no source.
    h.key(KeyCode::Home);
    h.keys("jjjj");
    h.keys("x");
    assert_eq!(h.toast(), "not in inventory: /home/wsl/.local/bin/stack");
    h.keys("Y");
    assert_eq!(h.toast(), "not in inventory: /home/wsl/.local/bin/stack");
    h.keys("y");
    assert_eq!(h.toast(), "copied: /home/wsl/.local/bin/stack");
    assert_eq!(
        *h.copied.borrow(),
        [
            "cargo uninstall zoxide",
            "/home/wsl/.cargo/bin/zoxide",
            "/home/wsl/.local/bin/stack"
        ]
    );
}

#[test]
fn in_dups_the_filter_and_the_checkboxes_select_whole_groups() {
    let mut h = Harness::loaded_spec();
    h.keys("D/zox");
    assert_eq!(
        h.app.visible.len(),
        2,
        "both copies of the matching command"
    );
    h.key(KeyCode::Esc);
    h.keys("/haskell");
    assert_eq!(
        h.app.visible.len(),
        2,
        "matched through a copy's package name"
    );
    h.key(KeyCode::Esc);
    assert_eq!(h.app.visible.len(), 8);

    // Sources in sidebar order: apt snap brew cargo pipx loose.
    h.keys("46");
    assert!(!source(&h.app, "cargo").checked && !source(&h.app, "loose").checked);
    assert_eq!(
        h.app.counts.dups,
        Some(3),
        "zoxide has no checked source left"
    );
    assert_eq!(h.app.visible.len(), 6, "a shown group shows every copy");
    h.keys("3");
    assert_eq!(
        h.app.counts.dups,
        Some(2),
        "fzf: brew and loose both unchecked"
    );
}

#[test]
fn a_pkgs_without_duplicate_data_says_so() {
    let mut h = Harness::new();
    h.cache(&shared("envelope-full.json"));
    h.keys("D");
    assert!(
        h.screen(120, 30)
            .contains("Duplicate data arrives when the live run finishes.")
    );
    h.live(&shared("jsonl-full.txt"));
    assert!(h.app.dups_final);
    assert_eq!(h.app.duplicates, None, "never inferred by the TUI");
    assert!(
        h.screen(120, 30)
            .contains("This pkgs reports no duplicate data.")
    );
    assert!(h.app.rows.iter().all(|r| h.app.dup_mark(&r.key).is_none()));
}

// -------------------------------------------------------------- missing pkgs

#[test]
fn a_missing_pkgs_shows_how_to_fix_it_and_can_be_retried() {
    let mut opts = options();
    opts.pkgs_bin = None;
    let mut h = Harness::with(opts, UiState::default(), View::All);
    assert!(h.app.missing);
    assert!(h.effects.is_empty(), "nothing is run without pkgs");
    let screen = h.screen(100, 20);
    assert!(screen.contains("pkgs not found on PATH."));
    assert!(screen.contains("pkgs.py ~/.local/bin/pkgs"));
    assert!(screen.contains("--pkgs-bin PATH"));

    h.keys("n/x");
    assert!(h.effects.is_empty(), "only retry and quit work");
    h.keys("r");
    assert_eq!(h.effects, [Effect::Locate]);

    h.app.found("/somewhere/pkgs".into());
    h.drain();
    assert!(!h.app.missing);
    assert_eq!(
        h.effects,
        [
            Effect::Locate,
            Effect::ReadCache,
            Effect::StartLive { run: 1 }
        ]
    );

    let mut opts = options();
    opts.pkgs_bin = None;
    let mut h = Harness::with(opts, UiState::default(), View::All);
    h.keys("q");
    assert!(
        h.app.quit && h.app.missing,
        "main turns this into exit code 4"
    );
}

// --------------------------------------------------------------------- mouse

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn the_mouse_selects_rows_toggles_sources_and_switches_views() {
    let mut h = Harness::loaded();
    h.screen(120, 30);
    let table = h.app.hit.table;
    let sidebar = h.app.hit.sidebar;
    assert!(table.height > 5 && sidebar.height == 12);

    h.app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        table.x + 4,
        table.y + 3,
    ));
    assert_eq!(h.app.sel, 3);
    h.app
        .on_mouse(mouse(MouseEventKind::ScrollDown, table.x + 4, table.y + 3));
    assert_eq!(h.app.sel, 6);
    h.app
        .on_mouse(mouse(MouseEventKind::ScrollUp, table.x + 4, table.y + 3));
    assert_eq!(h.app.sel, 3);

    h.app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        sidebar.x + 2,
        sidebar.y,
    ));
    assert!(!source(&h.app, "apt").checked);

    let (rect, view) = h.app.hit.tabs[1];
    assert_eq!(view, View::Recent);
    h.app.on_mouse(mouse(
        MouseEventKind::Down(MouseButton::Left),
        rect.x + 1,
        rect.y,
    ));
    assert_eq!(h.app.view, View::Recent);
}

#[test]
fn paging_moves_by_the_height_the_table_was_drawn_with() {
    let mut h = Harness::loaded();
    h.screen(120, 30);
    let page = h.app.page;
    assert!(page > 5);
    h.key(KeyCode::PageDown);
    assert_eq!(h.app.sel, page);
    h.screen(120, 30);
    assert!(h.app.offset > 0, "the window follows the selection");
    h.key(KeyCode::PageUp);
    assert_eq!(h.app.sel, 0);
    h.keys("G");
    assert_eq!(h.app.sel, 498);
    h.keys("g");
    assert_eq!(h.app.sel, 0);
}

#[test]
fn incomplete_duplicate_data_is_labelled() {
    let text =
        read(&own("envelope-spec.json")).replace("\"complete\": true", "\"complete\": false");
    let env = pkgs_tui::model::parse_envelope(&text).unwrap();
    let mut h = Harness::new();
    h.app
        .on_pkgs(PkgsMsg::Cache(CacheOutcome::Loaded(Box::new(env))));
    h.keys("D");
    assert!(h.screen(120, 30).contains("Dups · 4 commands · incomplete"));
}

#[test]
fn a_live_end_replaces_the_cached_duplicates() {
    let text = read(&own("envelope-spec.json"));
    let mut env = pkgs_tui::model::parse_envelope(&text).unwrap();
    env.duplicates.as_mut().unwrap().groups.truncate(1);
    let mut h = Harness::new();
    h.app
        .on_pkgs(PkgsMsg::Cache(CacheOutcome::Loaded(Box::new(env))));
    assert_eq!(h.app.dup_groups(), 1);

    let mut msgs = stream(&own("jsonl-spec.txt"), 1);
    let end = msgs.pop().unwrap();
    for m in msgs {
        h.app.on_pkgs(m);
    }
    assert_eq!(h.app.dup_groups(), 1, "the cache's object stays until end");
    h.app.on_pkgs(end);
    assert_eq!(h.app.dup_groups(), 4);
}
