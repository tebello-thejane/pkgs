mod common;

use pkgs_tui::app::{App, View};
use pkgs_tui::clipboard::Recording;
use pkgs_tui::model::{Duplicates, Envelope};
use pkgs_tui::state::State;
use pkgs_tui::ui;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

fn app() -> App {
    let mut app = App::new(Box::new(Recording::default()), State::default(), std::path::PathBuf::from("/bin/true"), None);
    let env: Envelope = serde_json::from_str(&common::fixture_text("envelope-full.json")).unwrap();
    app.load_cache(env);
    app.now = chrono::DateTime::parse_from_rfc3339("2026-09-24T15:40:00+02:00").unwrap().with_timezone(&chrono::Utc);
    app
}

fn render(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::render(app, f)).unwrap();
    ui::buffer_to_string(term.backend().buffer())
}

fn assert_golden(name: &str, actual: &str) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden {}; run with UPDATE_GOLDEN=1", path.display()));
    if want != actual {
        eprintln!("--- want\n{want}\n--- got\n{actual}");
        panic!("golden mismatch: {name}");
    }
}

#[test]
fn all_view_matches_golden() {
    let mut a = app();
    a.ascii = true;
    assert_golden("all_view.txt", &render(&a, 100, 30));
}

#[test]
fn all_view_unicode_matches_golden() {
    // what a real terminal paints without --ascii
    let mut a = app();
    // one live source so the dim/cached distinction shows
    if let Some(s) = a.sources.get_mut(0) { s.checked = true; }
    assert_golden("all_view_unicode.txt", &render(&a, 100, 30));
}

#[test]
fn recent_view_matches_golden() {
    let mut a = app();
    a.ascii = true;
    a.view = View::Recent;
    assert_golden("recent_view.txt", &render(&a, 100, 30));
}

#[test]
fn help_view_matches_golden() {
    let mut a = app();
    a.ascii = true;
    a.view = View::Help;
    assert_golden("help_view.txt", &render(&a, 100, 30));
}

#[test]
fn dups_view_matches_golden() {
    let mut a = app();
    a.ascii = true;
    a.view = View::Dups;
    // no duplicates object yet: the one-line empty state (SPEC-tui §6)
    assert_golden("dups_view_empty.txt", &render(&a, 100, 30));
    a.duplicates = Some(serde_json::from_str(
        r#"{"path":["/lo","/ca"],"complete":true,"groups":[
            {"command":"zoxide","runs":"/lo/zoxide","copies":[
                {"path":"/lo/zoxide","also_via":[],"state":"runs","path_index":0,"source":"loose","instance_id":"/lo/zoxide","name":"zoxide","version":null},
                {"path":"/ca/zoxide","also_via":[],"state":"shadowed","path_index":1,"source":"cargo","instance_id":"zoxide","name":"zoxide","version":"0.9.9"}]},
            {"command":"fzf","runs":null,"copies":[
                {"path":"/lo/fzf","also_via":[],"state":"runs","path_index":0,"source":"loose","instance_id":"/lo/fzf","name":"fzf","version":null},
                {"path":"/off/fzf","also_via":["/x/fzf"],"state":"off-path","path_index":null,"source":null,"instance_id":null,"name":"fzf","version":"0.71"}]}
        ]}"#).unwrap());
    assert_golden("dups_view.txt", &render(&a, 100, 30));
}

#[test]
fn header_shows_cached_badge_and_count() {
    let a = app();
    let s = render(&a, 100, 30);
    assert!(s.contains("cached"), "{s}");
    assert!(s.contains(&format!("{} pkgs", a.rows().len())), "{s}");
}

#[test]
fn unicode_mode_shows_ellipsis_and_no_ascii_garbage() {
    let a = app();
    let s = render(&a, 100, 30);
    assert!(s.contains('…') || s.contains('✓'), "{s}");
}

#[test]
fn narrow_terminal_collapses_sidebar_and_details() {
    let a = app();
    let s = render(&a, 70, 20);
    assert!(!s.contains("SOURCES"), "sidebar should collapse below 80 cols:\n{s}");
    assert!(!s.contains("DETAILS"), "details should collapse below 80 cols:\n{s}");
}

#[test]
fn renders_at_40x10_without_panic() {
    let mut a = app();
    a.details_visible = true;
    let _ = render(&a, 40, 10);
    let _ = render(&a, 1, 1);
    let _ = render(&a, 0, 0);
}

#[test]
fn dups_empty_state_shows_spec_messages() {
    let mut a = app();
    a.view = View::Dups;
    let s = render(&a, 100, 30);
    assert!(s.contains("Duplicate data arrives when the live run finishes."), "{s}");
    a.duplicates = Some(Duplicates { path: vec![], complete: true, groups: vec![] });
    let s = render(&a, 100, 30);
    assert!(s.contains("No command is installed more than once."), "{s}");
}

#[test]
fn no_pkgs_screen_matches_golden() {
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    term.draw(|f| ui::render_no_pkgs(f, "ln -s ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs")).unwrap();
    assert_golden("no_pkgs.txt", &ui::buffer_to_string(term.backend().buffer()));
}