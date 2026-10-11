use clap::Parser;
use crossterm::event::{self, Event as CEvent, KeyEventKind};
use pkgs_tui::app::{App, View};
use pkgs_tui::clipboard::{self, Backend};
use pkgs_tui::pkgs::{self, Event, PkgsError};
use pkgs_tui::state::{RecentWindow, State};
use pkgs_tui::ui;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const INSTALL_HINT: &str = "ln -s ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs";

#[derive(Parser, Debug)]
#[command(name = "pkgs-tui", version, about = "Terminal browser over the pkgs inventory. Copies commands; never runs them.")]
struct Cli {
    /// Path to the pkgs executable (default: $PKGS_BIN, then PATH)
    #[arg(long, value_name = "PATH")]
    pkgs_bin: Option<PathBuf>,
    /// Force a clipboard backend
    #[arg(long, value_name = "clip|wl|x|osc52", value_parser = parse_backend)]
    clipboard: Option<Backend>,
    /// Do not show the cached inventory first; wait for the live run
    #[arg(long)]
    no_cache: bool,
    /// Start with only these sources checked in the sidebar
    #[arg(long, value_name = "S[,S...]", value_delimiter = ',')]
    source: Vec<String>,
    /// Initial view
    #[arg(long, value_name = "all|recent|diff|dups", default_value = "all", value_parser = ["all", "recent", "diff", "dups"])]
    view: String,
    /// Recent window
    #[arg(long, value_name = "1h|24h|7d|30d", value_parser = parse_window)]
    since: Option<RecentWindow>,
    /// ASCII glyphs only
    #[arg(long)]
    ascii: bool,
    /// Pre-fill the filter
    query: Option<String>,
}

fn parse_backend(s: &str) -> Result<Backend, String> { s.parse() }
fn parse_window(s: &str) -> Result<RecentWindow, String> {
    match s.parse::<RecentWindow>() {
        Ok(RecentWindow::All) => Err("unknown window \"all\" (1h|24h|7d|30d)".to_string()),
        other => other,
    }
}

fn main() {
    // Usage errors exit 1 (SPEC-tui §9); clap's default is 2, and 2 must stay
    // free for the "a source failed" streaming case.
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            let code = match e.kind() {
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion => 0,
                _ => 1,
            };
            let _ = e.print();
            std::process::exit(code);
        }
    };
    std::process::exit(run(cli));
}

fn run(cli: Cli) -> i32 {
    let pkgs_bin = match pkgs::locate(cli.pkgs_bin.as_deref()) {
        Ok(p) => p,
        Err(PkgsError::NotFound(what)) => {
            eprintln!("pkgs not found ({what}). Install: {INSTALL_HINT}  or pass --pkgs-bin.");
            if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
                show_no_pkgs_screen();
            }
            return 4;
        }
        Err(e) => { eprintln!("{e}"); return 4; }
    };

    let backend = cli.clipboard.unwrap_or_else(|| clipboard::choose(&clipboard::Env::detect()));
    let state_path = State::path();
    let mut state = state_path.as_deref().map(State::load).unwrap_or_default();
    if let Some(w) = cli.since { state.recent_window = w; }
    let mut app = App::new(clipboard::open(backend), state, pkgs_bin.clone(), state_path);
    app.ascii = cli.ascii;
    if let Some(q) = cli.query { app.filter = q; }
    app.view = match cli.view.as_str() {
        "recent" => View::Recent,
        "diff" => View::Diff,
        "dups" => View::Dups,
        _ => View::All,
    };
    if app.view == View::Diff { app.diff_loading = true; app.diff_requested = true; }

    // Cache-first: the cache child is spawned before any UI work so the first
    // frame can show it (SPEC-tui §4 item 1).
    if !cli.no_cache {
        match pkgs::run_cached(&pkgs_bin) {
            Ok(Some(env)) => app.load_cache(env),
            Ok(None) => {} // no cache yet: the live run fills in
            Err(e) => app.status_error = Some(e.to_string()),
        }
    }
    if !cli.source.is_empty() {
        for s in &mut app.sources { s.checked = cli.source.contains(&s.id); }
    }

    // A TUI needs a terminal; without one, fail cleanly instead of panicking
    // inside ratatui's init (seen when run with no tty). Checked after the
    // pkgs lookup so "pkgs not found" keeps its exit 4 (SPEC-tui §9).
    if !std::io::IsTerminal::is_terminal(&std::io::stdin())
        || !std::io::IsTerminal::is_terminal(&std::io::stdout())
    {
        eprintln!("pkgs-tui: needs a terminal (stdin and stdout must be ttys)");
        return 1;
    }

    let mut terminal = ratatui::init();
    let code = event_loop(&mut app, &mut terminal, &cli.source);
    ratatui::restore();
    code
}

/// Apply every queued stream event to the app; reconnect on reload. A dropped
/// channel (app dropped the earlier receiver) stops the reader thread, which
/// then kills the child (review R05).
fn reconnect(app: &mut App, rx: &mut Option<Receiver<Event>>) {
    let mut disconnected = false;
    if let Some(r) = rx.as_ref() {
        loop {
            match r.try_recv() {
                Ok(ev) => app.apply_event(ev),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => { disconnected = true; break; }
            }
        }
    }
    if disconnected { *rx = None; }
}

fn event_loop(app: &mut App, terminal: &mut ratatui::DefaultTerminal, only_sources: &[String]) -> i32 {
    let mut rx = start_stream(app);
    if rx.is_none() { app.status_error = Some("pkgs failed: could not start".to_string()); }
    loop {
        reconnect(app, &mut rx);
        // --source applies to the live stream's sources too (SPEC-tui §9):
        // re-applied whenever a Start event resets the sidebar.
        if !only_sources.is_empty() && app.stream_run_id.is_some() && !app.live_done
            && app.sources.iter().any(|s| s.checked != only_sources.contains(&s.id)) {
                for s in &mut app.sources { s.checked = only_sources.contains(&s.id); }
            }
        if app.diff_requested && !app.diff_loading {
            app.diff_loading = true;
            let obs = app.observation();
            let result = pkgs::run_diff(&app.pkgs_bin, &obs);
            app.set_diff(result);
        }
        if app.write_snapshot_requested {
            let obs = app.observation();
            let result = pkgs::run_snapshot(&app.pkgs_bin, &obs);
            app.set_snapshot_result(result);
        }
        if app.reload_requested {
            app.reload_requested = false;
            app.live_done = false;
            rx = start_stream(app); // dropping the old receiver stops its reader
            if rx.is_none() { app.status_error = Some("pkgs failed: could not start".to_string()); }
        }
        app.now = chrono::Utc::now();
        app.tick(Instant::now());
        if terminal.draw(|f| ui::render(app, f)).is_err() { return 1; }
        if event::poll(Duration::from_millis(50)).unwrap_or(false) {
            match event::read() {
                Ok(CEvent::Key(k)) if k.kind == KeyEventKind::Press => app.handle_key(k),
                Ok(CEvent::Resize(_, _)) => {}
                Ok(_) => {}
                Err(_) => return 1,
            }
        }
        if app.should_quit { return 0; }
    }
}

fn start_stream(app: &App) -> Option<Receiver<Event>> {
    let (tx, rx) = mpsc::channel();
    match pkgs::spawn_jsonl(&app.pkgs_bin, tx) {
        Ok(_handle) => Some(rx),
        Err(_) => None,
    }
}

fn show_no_pkgs_screen() {
    let mut terminal = ratatui::init();
    loop {
        if terminal.draw(|f| ui::render_no_pkgs(f, INSTALL_HINT)).is_err() { break; }
        if event::poll(Duration::from_millis(100)).unwrap_or(false)
            && let Ok(CEvent::Key(k)) = event::read()
                && k.kind == KeyEventKind::Press && matches!(k.code, event::KeyCode::Char('q') | event::KeyCode::Esc) { break; }
    }
    ratatui::restore();
}