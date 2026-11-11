//! pkgs-tui entry point: arguments, the pkgs children, the terminal, the event loop.

use std::io::{IsTerminal, stdout};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use ratatui::crossterm::execute;

use pkgs_tui::app::{App, Effect, Options, View};
use pkgs_tui::cli::{self, Args, Parsed, StartView};
use pkgs_tui::clipboard::{self, SystemClipboard};
use pkgs_tui::pkgs::{self, PkgsMsg};
use pkgs_tui::state;
use pkgs_tui::theme::{self, Glyphs, Theme};
use pkgs_tui::timefmt::now_unix;
use pkgs_tui::ui::Ui;

enum Msg {
    Input(Event),
    Pkgs(PkgsMsg),
}

/// Runs the app's effects: one short-lived thread per pkgs child.
struct Runner {
    tx: Sender<Msg>,
    explicit: Option<PathBuf>,
    bin: Option<PathBuf>,
}

fn locate(explicit: Option<&PathBuf>) -> Option<PathBuf> {
    pkgs::locate(
        explicit.map(PathBuf::as_path),
        std::env::var_os("PKGS_BIN").as_deref(),
        std::env::var_os("PATH").as_deref(),
    )
}

impl Runner {
    fn run(&mut self, app: &mut App) {
        loop {
            let effects = app.take_effects();
            if effects.is_empty() {
                return;
            }
            for effect in effects {
                self.one(effect, app);
            }
        }
    }

    fn one(&mut self, effect: Effect, app: &mut App) {
        if effect == Effect::Locate {
            self.bin = locate(self.explicit.as_ref());
            if let Some(bin) = &self.bin {
                app.found(bin.display().to_string());
            }
            return;
        }
        let Some(bin) = self.bin.clone() else {
            return;
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || match effect {
            Effect::ReadCache => {
                let _ = tx.send(Msg::Pkgs(PkgsMsg::Cache(pkgs::read_cache(&bin))));
            }
            Effect::StartLive { run } => pkgs::stream_live(&bin, run, |m| {
                let _ = tx.send(Msg::Pkgs(m));
            }),
            Effect::RunDiff {
                request,
                observation,
            } => {
                let outcome = pkgs::diff(&bin, &observation);
                let _ = tx.send(Msg::Pkgs(PkgsMsg::Diff { request, outcome }));
            }
            Effect::WriteSnapshot { observation } => {
                let outcome = pkgs::snapshot(&bin, &observation);
                let _ = tx.send(Msg::Pkgs(PkgsMsg::Snapshot(outcome)));
            }
            Effect::Locate => {}
        });
    }
}

fn handle(app: &mut App, msg: Msg) {
    match msg {
        Msg::Input(Event::Key(key)) => app.on_key(key),
        Msg::Input(Event::Mouse(mouse)) => app.on_mouse(mouse),
        Msg::Input(_) => {}
        Msg::Pkgs(m) => app.on_pkgs(m),
    }
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    ui: &Ui,
    rx: &Receiver<Msg>,
    runner: &mut Runner,
) -> std::io::Result<()> {
    let started = Instant::now();
    while !app.quit {
        app.tick(now_unix(), started.elapsed().as_millis() as u64);
        terminal.draw(|frame| ui.render(frame, app))?;
        let wait = if app.animating() {
            Duration::from_millis(80)
        } else {
            Duration::from_secs(1)
        };
        match rx.recv_timeout(wait) {
            Ok(msg) => {
                handle(app, msg);
                while let Ok(more) = rx.try_recv() {
                    handle(app, more);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        runner.run(app);
    }
    Ok(())
}

fn run(args: Args) -> ExitCode {
    if !stdout().is_terminal() {
        eprintln!("pkgs-tui: stdout is not a terminal");
        return ExitCode::from(1);
    }
    let (tx, rx) = mpsc::channel();
    let bin = locate(args.pkgs_bin.as_ref());

    let home = std::env::var("HOME").unwrap_or_default();
    let state_path = state::state_path(
        std::env::var("XDG_STATE_HOME").ok().as_deref(),
        Some(home.as_str()),
    );
    let loaded = state_path.as_deref().map(state::load).unwrap_or_default();
    let mut ui_state = loaded.clone();
    if let Some(window) = args.since {
        ui_state.recent_window = window;
    }

    let probe = clipboard::Probe::from_system();
    let backend = args
        .clipboard
        .as_deref()
        .and_then(|name| clipboard::forced(name, &probe))
        .unwrap_or_else(|| clipboard::select(&probe));

    let view = match args.view {
        StartView::All => View::All,
        StartView::Recent => View::Recent,
        StartView::Diff => View::Diff,
        StartView::Dups => View::Dups,
    };
    let opts = Options {
        home,
        only_sources: args.sources.clone(),
        use_cache: !args.no_cache,
        query: args.query.clone(),
        pkgs_bin: bin.as_ref().map(|b| b.display().to_string()),
    };
    let mut app = App::new(opts, Box::new(SystemClipboard { backend }), ui_state, view);
    app.tick(now_unix(), 0);

    // The pkgs children start before the terminal is touched, so the cache read
    // overlaps terminal set-up instead of following it (SPEC-tui §4 item 1).
    let mut runner = Runner {
        tx: tx.clone(),
        explicit: args.pkgs_bin.clone(),
        bin,
    };
    app.start();
    runner.run(&mut app);

    let depth = theme::depth(args.color, &theme::ColorEnv::from_system());
    let ui = Ui::new(Theme::new(depth), Glyphs::new(args.ascii));

    let mut terminal = ratatui::init();
    let mouse = !args.no_mouse;
    if mouse {
        let _ = execute!(stdout(), EnableMouseCapture);
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = execute!(stdout(), DisableMouseCapture);
            previous(info);
        }));
    }
    std::thread::spawn(move || {
        while let Ok(ev) = event::read() {
            if tx.send(Msg::Input(ev)).is_err() {
                break;
            }
        }
    });

    let result = event_loop(&mut terminal, &mut app, &ui, &rx, &mut runner);

    if mouse {
        let _ = execute!(stdout(), DisableMouseCapture);
    }
    ratatui::restore();

    if let Err(e) = result {
        eprintln!("pkgs-tui: terminal error: {e}");
        return ExitCode::from(1);
    }
    if app.state != loaded
        && let Some(path) = &state_path
        && let Err(e) = state::save(path, &app.state)
    {
        eprintln!("pkgs-tui: state not saved to {}: {e}", path.display());
    }
    if app.missing {
        ExitCode::from(4)
    } else {
        ExitCode::SUCCESS
    }
}

fn main() -> ExitCode {
    match cli::parse(std::env::args_os().skip(1)) {
        Ok(Parsed::Version) => {
            println!("pkgs-tui {}", cli::VERSION);
            ExitCode::SUCCESS
        }
        Ok(Parsed::Help) => {
            println!("{}\n\n{}", cli::USAGE, cli::HELP);
            ExitCode::SUCCESS
        }
        Ok(Parsed::Run(args)) => run(args),
        Err(message) => {
            eprintln!("pkgs-tui: {message}\n{}", cli::USAGE);
            ExitCode::from(1)
        }
    }
}
