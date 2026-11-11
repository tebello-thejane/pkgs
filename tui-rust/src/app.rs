//! Application state and behaviour. Nothing here touches a terminal or a process: input
//! arrives as key, mouse and [`PkgsMsg`] values, and anything that must happen outside
//! (running pkgs) leaves as an [`Effect`]. Tests drive this type directly.

use std::collections::HashMap;

use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};

use crate::clipboard::Clipboard;
use crate::fuzzy::{Query, RowHit, match_row, match_str};
use crate::model::{Diff, DupCopy, DupGroup, Duplicates, Package, RowKey, Source, Unobserved};
use crate::pkgs::{CacheOutcome, DiffOutcome, Observation, PkgsMsg, SnapshotOutcome};
use crate::sort::{SortKey, Sortable, compare};
use crate::state::{UiState, ViewSort};
use crate::timefmt::parse_ts;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    All,
    Recent,
    Diff,
    Dups,
}

impl View {
    pub const ALL: [View; 4] = [View::All, View::Recent, View::Diff, View::Dups];

    pub fn index(self) -> usize {
        View::ALL.iter().position(|v| *v == self).unwrap_or(0)
    }

    pub fn name(self) -> &'static str {
        match self {
            View::All => "all",
            View::Recent => "recent",
            View::Diff => "diff",
            View::Dups => "dups",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Table,
    Filter,
    Sidebar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    None,
    Help,
    ConfirmSnapshot,
}

/// What is known about one source right now.
#[derive(Debug, Clone, PartialEq)]
pub enum SrcState {
    /// Known from the cache or an earlier run; the current run has not confirmed it.
    Stale,
    /// The live run has started and this source has not reported.
    Pending,
    Done,
    Error(String),
    Unavailable,
    Disabled,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceRow {
    pub id: String,
    pub label: Option<String>,
    pub checked: bool,
    pub state: SrcState,
    pub duration_ms: Option<u64>,
    in_run: bool,
    reported: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub pkg: Package,
    pub key: RowKey,
    pub ts: Option<i64>,
    /// From the cache or an earlier run, not yet confirmed by the current live run.
    pub stale: bool,
}

impl Row {
    fn new(pkg: Package, stale: bool) -> Row {
        Row {
            key: pkg.key(),
            ts: pkg.installed_at.as_deref().and_then(parse_ts),
            pkg,
            stale,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiffRow {
    pub kind: ChangeKind,
    /// The current record; for a removed row, the baseline's.
    pub pkg: Package,
    /// The baseline version of a changed row.
    pub before: Option<String>,
    pub key: RowKey,
    pub ts: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DiffData {
    pub baseline: Option<String>,
    pub rows: Vec<DiffRow>,
    pub unobserved: Vec<Unobserved>,
    pub scope_changed: Vec<String>,
    /// pkgs collected a fresh inventory for this diff, because it cannot diff a named
    /// observation. The table and the diff may then describe different moments.
    pub recollected: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DiffState {
    NotLoaded,
    Loading,
    Loaded(DiffData),
    NoSnapshot(String),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Live {
    Idle,
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Ok,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    until_ms: u64,
}

/// Work for the outside world, drained by the event loop.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    ReadCache,
    StartLive {
        run: u64,
    },
    RunDiff {
        request: u64,
        observation: Observation,
    },
    WriteSnapshot {
        observation: Observation,
    },
    /// Look for the pkgs executable again (retry from the "not found" screen).
    Locate,
}

/// One line of the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Pkg(usize),
    Diff(usize),
    Copy { group: usize, copy: usize },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Vis {
    pub item: Item,
    pub hit: Option<RowHit>,
}

/// Selection identity: `(source, instance_id)` for packages, the copy's path in dups.
#[derive(Debug, Clone, PartialEq)]
enum SelKey {
    Pkg(RowKey),
    Copy(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub all: usize,
    pub recent: usize,
    pub diff: Option<usize>,
    pub dups: Option<usize>,
}

/// Screen regions the renderer last drew, for mouse hit-testing.
#[derive(Debug, Clone, Default)]
pub struct HitMap {
    pub tabs: Vec<(Rect, View)>,
    pub table: Rect,
    pub sidebar: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyWhat {
    Remove,
    Upgrade,
    Info,
    Path,
    Name,
}

/// Start-up options the app needs, already resolved by `main`.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub home: String,
    pub only_sources: Option<Vec<String>>,
    pub use_cache: bool,
    pub query: String,
    /// The pkgs executable in use, for the help view. `None`: it was not found.
    pub pkgs_bin: Option<String>,
}

pub struct App {
    pub opts: Options,
    pub clipboard: Box<dyn Clipboard>,
    pub state: UiState,
    pub view: View,
    pub focus: Focus,
    pub overlay: Overlay,
    pub filter: String,
    query: Query,

    pub rows: Vec<Row>,
    index: HashMap<RowKey, usize>,
    pub sources: Vec<SourceRow>,
    pub sidebar_sel: usize,
    pub duplicates: Option<Duplicates>,
    /// A live run has reached `end`, so the absence of a duplicates object is final.
    pub dups_final: bool,
    dup_marks: HashMap<RowKey, bool>,
    pub diff: DiffState,
    diff_request: u64,
    diff_observation: Observation,

    pub visible: Vec<Vis>,
    pub sel: usize,
    /// The user has moved the selection, so it is followed by identity from now on.
    touched: bool,
    pub offset: usize,
    pub page: usize,
    sel_keys: [Option<SelKey>; 4],
    pub counts: Counts,
    /// Rows in the current view before the text filter.
    pub view_total: usize,

    pub live: Live,
    run: u64,
    run_id: Option<String>,
    pending_run_id: Option<String>,
    pending_generated: Option<String>,
    /// pkgs has shown it knows run ids, so `--cached` and `--run` are accepted.
    named_observations: bool,
    pub cache_loaded: bool,
    /// When the data on screen was collected, and whether it is the cache's.
    pub data_ts: Option<i64>,
    pub data_stamp: Option<String>,
    pub data_from_cache: bool,

    pub alert: Option<String>,
    pub toast: Option<Toast>,
    pub snapshot_busy: bool,
    pub missing: bool,
    pub now: i64,
    pub mono_ms: u64,
    pub quit: bool,
    /// The last frame was drawn below 80×24, without the sources list and details pane.
    pub compact: bool,
    pub hit: HitMap,
    effects: Vec<Effect>,
}

/// How long a toast stays (SPEC-tui §5).
const TOAST_MS: u64 = 3000;

fn source_state(s: &Source, live: bool) -> SrcState {
    if !s.available {
        SrcState::Unavailable
    } else if !s.enabled {
        SrcState::Disabled
    } else if let Some(e) = &s.error {
        SrcState::Error(e.clone())
    } else if live {
        SrcState::Done
    } else {
        SrcState::Stale
    }
}

impl App {
    pub fn new(opts: Options, clipboard: Box<dyn Clipboard>, state: UiState, view: View) -> App {
        let filter = opts.query.clone();
        App {
            query: Query::new(&filter),
            filter,
            missing: opts.pkgs_bin.is_none(),
            opts,
            clipboard,
            state,
            view,
            focus: Focus::Table,
            overlay: Overlay::None,
            rows: Vec::new(),
            index: HashMap::new(),
            sources: Vec::new(),
            sidebar_sel: 0,
            duplicates: None,
            dups_final: false,
            dup_marks: HashMap::new(),
            diff: DiffState::NotLoaded,
            diff_request: 0,
            diff_observation: Observation::Fresh,
            visible: Vec::new(),
            sel: 0,
            touched: false,
            offset: 0,
            page: 10,
            sel_keys: [None, None, None, None],
            counts: Counts::default(),
            view_total: 0,
            live: Live::Idle,
            run: 0,
            run_id: None,
            pending_run_id: None,
            pending_generated: None,
            named_observations: false,
            cache_loaded: false,
            data_ts: None,
            data_stamp: None,
            data_from_cache: false,
            alert: None,
            toast: None,
            snapshot_busy: false,
            now: 0,
            mono_ms: 0,
            quit: false,
            compact: false,
            hit: HitMap::default(),
            effects: Vec::new(),
        }
    }

    /// Ask for the cache and the live run. Called once pkgs is known to exist.
    pub fn start(&mut self) {
        if self.missing {
            return;
        }
        if self.opts.use_cache {
            self.effects.push(Effect::ReadCache);
        }
        self.begin_live();
    }

    fn begin_live(&mut self) {
        self.run += 1;
        self.live = Live::Running;
        self.pending_run_id = None;
        self.pending_generated = None;
        self.effects.push(Effect::StartLive { run: self.run });
    }

    /// pkgs was found after all (retry from the "not found" screen).
    pub fn found(&mut self, pkgs_bin: String) {
        self.opts.pkgs_bin = Some(pkgs_bin);
        self.missing = false;
        self.start();
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Advance the clocks: expire the toast, and let the recent window slide.
    pub fn tick(&mut self, now: i64, mono_ms: u64) {
        let minute_changed = now / 60 != self.now / 60;
        self.now = now;
        self.mono_ms = mono_ms;
        if self.toast.as_ref().is_some_and(|t| mono_ms >= t.until_ms) {
            self.toast = None;
        }
        if minute_changed && self.view == View::Recent {
            self.rebuild(true);
        }
    }

    /// Something on screen moves by itself, so the loop should tick quickly.
    pub fn animating(&self) -> bool {
        self.live == Live::Running
            || self.snapshot_busy
            || matches!(self.diff, DiffState::Loading)
            || self.toast.is_some()
    }

    fn say(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            kind,
            until_ms: self.mono_ms + TOAST_MS,
        });
    }

    // ---------------------------------------------------------------- data in

    pub fn on_pkgs(&mut self, msg: PkgsMsg) {
        match msg {
            PkgsMsg::Cache(outcome) => self.on_cache(outcome),
            PkgsMsg::Start {
                run,
                generated_at,
                run_id,
                sources,
            } if run == self.run => self.on_start(generated_at, run_id, sources),
            PkgsMsg::Source {
                run,
                source,
                packages,
            } if run == self.run => self.on_source(source, packages),
            PkgsMsg::End {
                run,
                exit,
                duplicates,
            } if run == self.run => self.on_end(exit, duplicates),
            PkgsMsg::StreamSchema { run, schema } if run == self.run => {
                self.live_failed(None);
                self.alert = Some(format!("pkgs schema {schema}, this TUI speaks 1"));
            }
            PkgsMsg::StreamFailed { run, message } if run == self.run => {
                self.live_failed(Some(message));
            }
            PkgsMsg::Diff { request, outcome } if request == self.diff_request => {
                self.on_diff(outcome);
            }
            PkgsMsg::Snapshot(outcome) => self.on_snapshot(outcome),
            // A message from a run or request that has been superseded.
            _ => {}
        }
    }

    fn new_source_row(&self, s: &Source, state: SrcState) -> SourceRow {
        let checked = self
            .opts
            .only_sources
            .as_ref()
            .is_none_or(|only| only.contains(&s.id));
        SourceRow {
            id: s.id.clone(),
            label: s.label.clone(),
            checked,
            state,
            duration_ms: s.duration_ms,
            in_run: false,
            reported: false,
        }
    }

    fn on_cache(&mut self, outcome: CacheOutcome) {
        match outcome {
            CacheOutcome::Loaded(env) => {
                let env = *env;
                let held = self.held();
                if env.run_id.is_some() {
                    self.named_observations = true;
                }
                for s in &env.sources {
                    if !self.sources.iter().any(|row| row.id == s.id) {
                        let row = self.new_source_row(s, source_state(s, false));
                        self.sources.push(row);
                    }
                }
                // The live run may already have reported a source; its rows are newer.
                let reported: Vec<String> = self
                    .sources
                    .iter()
                    .filter(|s| s.reported)
                    .map(|s| s.id.clone())
                    .collect();
                for pkg in env.packages {
                    if !reported.contains(&pkg.source) {
                        self.rows.push(Row::new(pkg, true));
                    }
                }
                if !self.dups_final {
                    self.set_duplicates(env.duplicates);
                }
                self.cache_loaded = true;
                if self.live != Live::Done {
                    self.data_ts = env.generated_at.as_deref().and_then(parse_ts);
                    self.data_stamp = env.generated_at;
                    self.data_from_cache = true;
                }
                self.reindex();
                self.rebuild_at(held, true);
                self.ensure_diff();
            }
            CacheOutcome::NoCache => {}
            CacheOutcome::Schema(n) => {
                self.alert = Some(format!("pkgs schema {n}, this TUI speaks 1"));
            }
            CacheOutcome::Failed(message) => {
                self.alert = Some(format!("pkgs failed: {message}"));
            }
        }
    }

    fn on_start(
        &mut self,
        generated_at: Option<String>,
        run_id: Option<String>,
        sources: Vec<Source>,
    ) {
        if run_id.is_some() {
            self.named_observations = true;
        }
        self.pending_run_id = run_id;
        self.pending_generated = generated_at;
        let mut old = std::mem::take(&mut self.sources);
        let mut ordered = Vec::with_capacity(sources.len());
        for s in &sources {
            let mut row = match old.iter().position(|r| r.id == s.id) {
                Some(i) => old.remove(i),
                None => self.new_source_row(s, SrcState::Pending),
            };
            row.label = s.label.clone().or(row.label);
            row.in_run = true;
            row.reported = false;
            row.state = if !s.available {
                SrcState::Unavailable
            } else if !s.enabled {
                SrcState::Disabled
            } else {
                SrcState::Pending
            };
            ordered.push(row);
        }
        // Sources the run does not name stay listed, unconfirmed, until `end`.
        for mut row in old {
            row.in_run = false;
            ordered.push(row);
        }
        self.sources = ordered;
        self.sidebar_sel = self.sidebar_sel.min(self.sources.len().saturating_sub(1));
        self.rebuild(true);
    }

    fn on_source(&mut self, source: Source, packages: Vec<Package>) {
        let held = self.held();
        let state = source_state(&source, true);
        // A source that failed was not observed: what is known about it stays on screen,
        // still marked unconfirmed, with the error beside it.
        if source.error.is_none() {
            self.rows.retain(|r| r.pkg.source != source.id);
            self.rows
                .extend(packages.into_iter().map(|p| Row::new(p, false)));
        }
        match self.sources.iter_mut().find(|r| r.id == source.id) {
            Some(row) => {
                row.state = state;
                row.duration_ms = source.duration_ms;
                row.reported = true;
                row.in_run = true;
            }
            None => {
                let mut row = self.new_source_row(&source, state);
                row.reported = true;
                row.in_run = true;
                self.sources.push(row);
            }
        }
        self.reindex();
        self.rebuild_at(held, true);
    }

    fn on_end(&mut self, exit: i32, duplicates: Option<Duplicates>) {
        if exit != 0 && exit != 2 {
            self.live_failed(Some(format!("exit {exit}")));
            return;
        }
        let held = self.held();
        self.live = Live::Done;
        self.run_id = self.pending_run_id.take();
        // A source pkgs no longer lists is gone, and so are its rows.
        let gone: Vec<String> = self
            .sources
            .iter()
            .filter(|s| !s.in_run)
            .map(|s| s.id.clone())
            .collect();
        if !gone.is_empty() {
            self.sources.retain(|s| s.in_run);
            self.rows.retain(|r| !gone.contains(&r.pkg.source));
            self.sidebar_sel = self.sidebar_sel.min(self.sources.len().saturating_sub(1));
        }
        for s in &mut self.sources {
            if s.state == SrcState::Pending {
                s.state = SrcState::Stale;
            }
        }
        self.dups_final = true;
        if duplicates.is_some() {
            self.set_duplicates(duplicates);
        }
        self.data_ts = self
            .pending_generated
            .as_deref()
            .and_then(parse_ts)
            .or(Some(self.now));
        self.data_stamp = self.pending_generated.take();
        self.data_from_cache = false;
        self.alert = None;
        self.reindex();
        self.rebuild_at(held, true);
        self.invalidate_diff();
    }

    fn live_failed(&mut self, message: Option<String>) {
        self.live = Live::Failed;
        for s in &mut self.sources {
            if s.state == SrcState::Pending {
                s.state = SrcState::Stale;
            }
        }
        if let Some(m) = message {
            self.alert = Some(format!("pkgs failed: {m}"));
        }
        self.ensure_diff();
    }

    fn set_duplicates(&mut self, duplicates: Option<Duplicates>) {
        self.dup_marks.clear();
        if let Some(d) = &duplicates {
            for copy in d.groups.iter().flat_map(|g| g.copies.iter()) {
                if let Some(owner) = copy.owner() {
                    let hidden = self.dup_marks.entry(owner).or_insert(false);
                    *hidden |= !copy.runs();
                }
            }
        }
        self.duplicates = duplicates;
    }

    fn reindex(&mut self) {
        self.index = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.key.clone(), i))
            .collect();
    }

    // ------------------------------------------------------- diff and snapshot

    /// The observation `d` and `w` act on (SPEC-tui §4 item 8): the finished live run by
    /// id, otherwise the cache. A pkgs that has never shown a run id rejects both flags,
    /// so it gets none and collects again; the UI says so.
    pub fn observation(&self) -> Observation {
        if !self.named_observations {
            return Observation::Fresh;
        }
        match (&self.live, &self.run_id) {
            (Live::Done, Some(id)) => Observation::Run(id.clone()),
            _ => Observation::Cached,
        }
    }

    fn has_data(&self) -> bool {
        self.cache_loaded || matches!(self.live, Live::Done | Live::Failed)
    }

    fn ensure_diff(&mut self) {
        if self.view == View::Diff && self.diff == DiffState::NotLoaded && self.has_data() {
            self.request_diff();
        }
    }

    /// Remember which diff row is selected, so it can be found again in the reloaded diff.
    fn remember_diff_selection(&mut self) {
        if self.view == View::Diff
            && let Some(key) = self.held()
        {
            self.sel_keys[View::Diff.index()] = Some(key);
        }
    }

    /// The diff on screen no longer describes the observation on screen. A reply still
    /// in flight was asked about the old observation, so its request number is retired.
    fn invalidate_diff(&mut self) {
        self.remember_diff_selection();
        self.diff_request += 1;
        self.diff = DiffState::NotLoaded;
        if self.view == View::Diff {
            self.rebuild(true);
        }
        self.ensure_diff();
    }

    fn request_diff(&mut self) {
        self.remember_diff_selection();
        self.diff_request += 1;
        self.diff_observation = self.observation();
        self.diff = DiffState::Loading;
        self.effects.push(Effect::RunDiff {
            request: self.diff_request,
            observation: self.diff_observation.clone(),
        });
        self.rebuild(true);
    }

    fn on_diff(&mut self, outcome: DiffOutcome) {
        self.diff = match outcome {
            DiffOutcome::Loaded(d) => DiffState::Loaded(self.diff_data(*d)),
            DiffOutcome::NoSnapshot(m) => DiffState::NoSnapshot(m),
            DiffOutcome::Schema(n) => {
                DiffState::Failed(format!("pkgs schema {n}, this TUI speaks 1"))
            }
            DiffOutcome::Failed(m) => DiffState::Failed(m),
        };
        let key = if self.view == View::Diff && self.touched {
            self.sel_keys[View::Diff.index()].clone()
        } else {
            None
        };
        self.rebuild_at(key, true);
    }

    fn diff_data(&self, d: Diff) -> DiffData {
        let row = |kind, pkg: Package, before| DiffRow {
            kind,
            key: pkg.key(),
            ts: pkg.installed_at.as_deref().and_then(parse_ts),
            pkg,
            before,
        };
        let mut rows = Vec::new();
        rows.extend(d.added.into_iter().map(|p| row(ChangeKind::Added, p, None)));
        rows.extend(
            d.removed
                .into_iter()
                .map(|p| row(ChangeKind::Removed, p, None)),
        );
        rows.extend(d.changed.into_iter().map(|c| {
            let before = c.before.version.clone();
            row(ChangeKind::Changed, c.after, before)
        }));
        DiffData {
            baseline: d.baseline,
            rows,
            unobserved: d.unobserved,
            scope_changed: d.scope_changed.keys().cloned().collect(),
            recollected: self.diff_observation == Observation::Fresh,
        }
    }

    fn on_snapshot(&mut self, outcome: SnapshotOutcome) {
        self.snapshot_busy = false;
        match outcome {
            SnapshotOutcome::Written(s) => {
                let count = s
                    .packages
                    .map(|n| format!(", {n} packages"))
                    .unwrap_or_default();
                if s.complete {
                    self.say(ToastKind::Ok, format!("snapshot {} written{count}", s.id));
                } else {
                    let failed: Vec<&str> = s.errors.keys().map(String::as_str).collect();
                    self.say(
                        ToastKind::Error,
                        format!(
                            "snapshot {} written, incomplete: {} not observed",
                            s.id,
                            if failed.is_empty() {
                                "a source".to_string()
                            } else {
                                failed.join(", ")
                            }
                        ),
                    );
                }
                self.invalidate_diff();
            }
            SnapshotOutcome::Failed(m) => {
                self.say(ToastKind::Error, format!("snapshot failed: {m}"));
            }
        }
    }

    // ------------------------------------------------------------ visible rows

    pub fn view_sort(&self) -> Option<ViewSort> {
        match self.view {
            View::All => Some(self.state.sort_all),
            View::Recent => Some(self.state.sort_recent),
            View::Diff => Some(self.state.sort_diff),
            View::Dups => None,
        }
    }

    fn view_sort_mut(&mut self) -> Option<&mut ViewSort> {
        match self.view {
            View::All => Some(&mut self.state.sort_all),
            View::Recent => Some(&mut self.state.sort_recent),
            View::Diff => Some(&mut self.state.sort_diff),
            View::Dups => None,
        }
    }

    pub fn source_checked(&self, id: &str) -> bool {
        self.sources
            .iter()
            .find(|s| s.id == id)
            .is_none_or(|s| s.checked)
    }

    pub fn in_window(&self, ts: Option<i64>) -> bool {
        ts.is_some_and(|t| {
            self.state
                .recent_window
                .seconds()
                .is_none_or(|s| t >= self.now - s)
        })
    }

    fn group_visible(&self, group: &DupGroup) -> bool {
        let mut owned = group.copies.iter().filter_map(|c| c.source.as_deref());
        let mut any_owned = false;
        let any_checked = owned.by_ref().any(|id| {
            any_owned = true;
            self.source_checked(id)
        });
        any_checked || !any_owned
    }

    fn group_hit(&self, group: &DupGroup) -> Option<Option<RowHit>> {
        if self.query.is_empty() {
            return Some(None);
        }
        if let Some(h) = match_str(&self.query, &group.command) {
            return Some(Some(RowHit {
                rank: h.rank,
                field: crate::fuzzy::Field::Name,
                positions: h.positions,
            }));
        }
        let other = group.copies.iter().any(|c| {
            c.name
                .as_deref()
                .is_some_and(|n| match_str(&self.query, n).is_some())
                || self
                    .copy_owner(c)
                    .is_some_and(|p| p.bins.iter().any(|b| match_str(&self.query, b).is_some()))
        });
        other.then_some(None)
    }

    fn compute(&self) -> (Vec<Vis>, Counts, usize) {
        let mut counts = Counts::default();
        let mut vis: Vec<Vis> = Vec::new();
        let mut total = 0;
        let filtering = !self.query.is_empty();

        for (i, row) in self.rows.iter().enumerate() {
            if !self.source_checked(&row.pkg.source) {
                continue;
            }
            counts.all += 1;
            let recent = self.in_window(row.ts);
            if recent {
                counts.recent += 1;
            }
            let wanted = match self.view {
                View::All => true,
                View::Recent => recent,
                _ => false,
            };
            if !wanted {
                continue;
            }
            total += 1;
            let hit = match_row(&self.query, &row.pkg.name, &row.pkg.bins);
            if filtering && hit.is_none() {
                continue;
            }
            vis.push(Vis {
                item: Item::Pkg(i),
                hit,
            });
        }

        if let DiffState::Loaded(data) = &self.diff {
            let mut shown = 0;
            for (i, row) in data.rows.iter().enumerate() {
                if !self.source_checked(&row.pkg.source) {
                    continue;
                }
                shown += 1;
                if self.view != View::Diff {
                    continue;
                }
                total += 1;
                let hit = match_row(&self.query, &row.pkg.name, &row.pkg.bins);
                if filtering && hit.is_none() {
                    continue;
                }
                vis.push(Vis {
                    item: Item::Diff(i),
                    hit,
                });
            }
            counts.diff = Some(shown);
        }

        if let Some(dups) = &self.duplicates {
            let mut shown = 0;
            for (g, group) in dups.groups.iter().enumerate() {
                if !self.group_visible(group) {
                    continue;
                }
                shown += 1;
                if self.view != View::Dups {
                    continue;
                }
                total += group.copies.len();
                let Some(hit) = self.group_hit(group) else {
                    continue;
                };
                for c in 0..group.copies.len() {
                    vis.push(Vis {
                        item: Item::Copy { group: g, copy: c },
                        hit: if c == 0 { hit.clone() } else { None },
                    });
                }
            }
            counts.dups = Some(shown);
        }

        if let Some(sort) = self.view_sort() {
            let sortable = |item: &Item| -> Option<Sortable<'_>> {
                let (pkg, ts) = match item {
                    Item::Pkg(i) => (&self.rows[*i].pkg, self.rows[*i].ts),
                    Item::Diff(i) => match &self.diff {
                        DiffState::Loaded(d) => (&d.rows[*i].pkg, d.rows[*i].ts),
                        _ => return None,
                    },
                    Item::Copy { .. } => return None,
                };
                Some(Sortable {
                    name: &pkg.name,
                    source: &pkg.source,
                    version: pkg.version.as_deref(),
                    installed: ts,
                })
            };
            vis.sort_by(|a, b| {
                let rank = match (&a.hit, &b.hit) {
                    (Some(x), Some(y)) if filtering => x.rank.cmp(&y.rank),
                    _ => std::cmp::Ordering::Equal,
                };
                rank.then_with(|| match (sortable(&a.item), sortable(&b.item)) {
                    (Some(x), Some(y)) => compare(&x, &y, sort.key, sort.reverse),
                    _ => std::cmp::Ordering::Equal,
                })
            });
        }
        (vis, counts, total)
    }

    fn key_of(&self, item: &Item) -> Option<SelKey> {
        match item {
            Item::Pkg(i) => Some(SelKey::Pkg(self.rows.get(*i)?.key.clone())),
            Item::Diff(i) => match &self.diff {
                DiffState::Loaded(d) => Some(SelKey::Pkg(d.rows.get(*i)?.key.clone())),
                _ => None,
            },
            Item::Copy { group, copy } => {
                let c = self
                    .duplicates
                    .as_ref()?
                    .groups
                    .get(*group)?
                    .copies
                    .get(*copy)?;
                Some(SelKey::Copy(c.path.clone()))
            }
        }
    }

    fn item_is(&self, item: &Item, key: &SelKey) -> bool {
        match (item, key) {
            (Item::Pkg(i), SelKey::Pkg(k)) => self.rows.get(*i).is_some_and(|r| r.key == *k),
            (Item::Diff(i), SelKey::Pkg(k)) => match &self.diff {
                DiffState::Loaded(d) => d.rows.get(*i).is_some_and(|r| r.key == *k),
                _ => false,
            },
            (Item::Copy { group, copy }, SelKey::Copy(path)) => self
                .duplicates
                .as_ref()
                .and_then(|d| d.groups.get(*group))
                .and_then(|g| g.copies.get(*copy))
                .is_some_and(|c| c.path == *path),
            _ => false,
        }
    }

    fn current_key(&self) -> Option<SelKey> {
        self.key_of(&self.visible.get(self.sel)?.item)
    }

    /// Recompute the visible rows. `keep` holds the selection on the same identity;
    /// otherwise the first row (the best match) is selected.
    fn rebuild(&mut self, keep: bool) {
        let key = if keep { self.held() } else { None };
        self.rebuild_at(key, keep);
    }

    /// The identity of the selection, when the user chose it. `visible` holds indices
    /// into `rows` and the diff rows, so this must be taken before either changes.
    fn held(&self) -> Option<SelKey> {
        if self.touched {
            self.current_key()
        } else {
            None
        }
    }

    /// Recompute the visible rows and put the selection back on `key`.
    fn rebuild_at(&mut self, key: Option<SelKey>, keep: bool) {
        // Until the user has moved, the selection is not a choice worth following: data
        // arriving in any order must not drag the view away from the top.
        let keep = keep && self.touched;
        let previous = self.sel;
        let (visible, counts, total) = self.compute();
        self.visible = visible;
        self.counts = counts;
        self.view_total = total;
        let last = self.visible.len().saturating_sub(1);
        self.sel =
            match key.and_then(|k| self.visible.iter().position(|v| self.item_is(&v.item, &k))) {
                Some(i) => i,
                None if keep => previous.min(last),
                None => 0,
            };
        if !keep {
            self.offset = 0;
        }
    }

    // --------------------------------------------------------------- accessors

    pub fn selected(&self) -> Option<&Vis> {
        self.visible.get(self.sel)
    }

    pub fn row(&self, i: usize) -> &Row {
        &self.rows[i]
    }

    pub fn diff_row(&self, i: usize) -> Option<&DiffRow> {
        match &self.diff {
            DiffState::Loaded(d) => d.rows.get(i),
            _ => None,
        }
    }

    pub fn copy_at(&self, group: usize, copy: usize) -> Option<(&DupGroup, &DupCopy)> {
        let g = self.duplicates.as_ref()?.groups.get(group)?;
        Some((g, g.copies.get(copy)?))
    }

    /// The inventory row that owns a duplicate copy, when an adapter owns it.
    pub fn copy_owner(&self, copy: &DupCopy) -> Option<&Package> {
        let i = *self.index.get(&copy.owner()?)?;
        Some(&self.rows[i].pkg)
    }

    /// The package the action keys act on for the selected line.
    pub fn selected_package(&self) -> Option<&Package> {
        match self.selected()?.item {
            Item::Pkg(i) => Some(&self.rows.get(i)?.pkg),
            Item::Diff(i) => Some(&self.diff_row(i)?.pkg),
            Item::Copy { group, copy } => self.copy_owner(self.copy_at(group, copy)?.1),
        }
    }

    /// `Some(true)`: the row owns a copy that is shadowed or off PATH. `Some(false)`:
    /// every copy it owns runs. `None`: not in any duplicate group.
    pub fn dup_mark(&self, key: &RowKey) -> Option<bool> {
        self.dup_marks.get(key).copied()
    }

    pub fn dup_groups(&self) -> usize {
        self.duplicates.as_ref().map_or(0, |d| d.groups.len())
    }

    pub fn source_count(&self, id: &str) -> usize {
        self.rows.iter().filter(|r| r.pkg.source == id).count()
    }

    /// `(reported, expected)` sources of the running live run.
    pub fn progress(&self) -> (usize, usize) {
        let expected = self
            .sources
            .iter()
            .filter(|s| s.in_run && !matches!(s.state, SrcState::Unavailable | SrcState::Disabled))
            .count();
        let reported = self.sources.iter().filter(|s| s.reported).count();
        (reported.min(expected), expected)
    }

    // ------------------------------------------------------------------- input

    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.missing {
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
                KeyCode::Char('r') => self.effects.push(Effect::Locate),
                _ => {}
            }
            return;
        }
        match self.overlay {
            Overlay::Help => {
                self.overlay = Overlay::None;
                return;
            }
            Overlay::ConfirmSnapshot => {
                self.overlay = Overlay::None;
                if matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                    self.snapshot_busy = true;
                    let observation = self.observation();
                    self.effects.push(Effect::WriteSnapshot { observation });
                }
                return;
            }
            Overlay::None => {}
        }
        match self.focus {
            Focus::Filter => self.key_filter(key, ctrl),
            Focus::Sidebar => self.key_sidebar(key, ctrl),
            Focus::Table => self.key_table(key, ctrl),
        }
    }

    fn set_filter(&mut self, text: String) {
        self.filter = text;
        self.query = Query::new(&self.filter);
        self.rebuild(false);
    }

    fn key_filter(&mut self, key: KeyEvent, ctrl: bool) {
        match key.code {
            KeyCode::Esc => {
                self.focus = Focus::Table;
                self.set_filter(String::new());
            }
            KeyCode::Enter | KeyCode::Tab => self.focus = Focus::Table,
            KeyCode::Backspace => {
                let mut text = self.filter.clone();
                text.pop();
                self.set_filter(text);
            }
            KeyCode::Char('u') if ctrl => self.set_filter(String::new()),
            KeyCode::Char('w') if ctrl => {
                // Cut after the last separator. The separator may be several bytes long
                // (a pasted no-break space), so the cut is its end, not its start plus one.
                let trimmed = self.filter.trim_end();
                let cut = trimmed
                    .char_indices()
                    .rev()
                    .find(|(_, c)| c.is_whitespace() || *c == '-' || *c == '_')
                    .map_or(0, |(i, c)| i + c.len_utf8());
                self.set_filter(trimmed[..cut].to_string());
            }
            KeyCode::Down => self.move_by(1),
            KeyCode::Up => self.move_by(-1),
            KeyCode::Char('n') if ctrl => self.move_by(1),
            KeyCode::Char('p') if ctrl => self.move_by(-1),
            KeyCode::PageDown => self.move_by(self.page as isize),
            KeyCode::PageUp => self.move_by(-(self.page as isize)),
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                let mut text = self.filter.clone();
                text.push(c);
                self.set_filter(text);
            }
            _ => {}
        }
    }

    fn key_sidebar(&mut self, key: KeyEvent, ctrl: bool) {
        if ctrl {
            return;
        }
        let last = self.sources.len().saturating_sub(1);
        match key.code {
            KeyCode::Tab | KeyCode::Right | KeyCode::Esc | KeyCode::Char('l') => {
                self.focus = Focus::Table;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.sidebar_sel = (self.sidebar_sel + 1).min(last)
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.sidebar_sel = self.sidebar_sel.saturating_sub(1)
            }
            KeyCode::Home | KeyCode::Char('g') => self.sidebar_sel = 0,
            KeyCode::End | KeyCode::Char('G') => self.sidebar_sel = last,
            KeyCode::Char(' ') => self.toggle_source(self.sidebar_sel),
            KeyCode::Enter => self.solo_source(self.sidebar_sel),
            _ => {
                self.key_common(key, ctrl);
            }
        }
    }

    fn key_table(&mut self, key: KeyEvent, ctrl: bool) {
        let page = self.page.max(1) as isize;
        // A Ctrl chord is never the plain key: Ctrl-X must not copy a remove command.
        if ctrl {
            match key.code {
                KeyCode::Char('d') => self.move_by((page / 2).max(1)),
                KeyCode::Char('u') => self.move_by(-(page / 2).max(1)),
                KeyCode::Char('n') => self.move_by(1),
                KeyCode::Char('p') => self.move_by(-1),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.move_by(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_by(-1),
            KeyCode::Home | KeyCode::Char('g') => self.select(0),
            KeyCode::End | KeyCode::Char('G') => self.select(usize::MAX),
            KeyCode::PageDown => self.move_by(page),
            KeyCode::PageUp => self.move_by(-page),
            KeyCode::Enter => self.state.details = !self.state.details,
            KeyCode::Tab | KeyCode::Left | KeyCode::Char('h') => {
                if self.compact {
                    // The list is not drawn below 80×24; focusing it would make every
                    // key look dead.
                    self.say(ToastKind::Info, "no room for the sources list at this size");
                } else if !self.sources.is_empty() {
                    self.state.sidebar = true;
                    self.focus = Focus::Sidebar;
                }
            }
            KeyCode::Esc => {
                if self.view != View::All {
                    self.set_view(View::All);
                } else if !self.filter.is_empty() {
                    self.set_filter(String::new());
                }
            }
            KeyCode::Char('x') => self.copy(CopyWhat::Remove),
            KeyCode::Char('u') => self.copy(CopyWhat::Upgrade),
            KeyCode::Char('i') => self.copy(CopyWhat::Info),
            KeyCode::Char('y') => self.copy(CopyWhat::Path),
            KeyCode::Char('Y') => self.copy(CopyWhat::Name),
            _ => {
                self.key_common(key, ctrl);
            }
        }
    }

    /// Keys that mean the same with the table or the sidebar focused.
    fn key_common(&mut self, key: KeyEvent, ctrl: bool) {
        if ctrl {
            return;
        }
        match key.code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('?') => self.overlay = Overlay::Help,
            KeyCode::Char('/') => self.focus = Focus::Filter,
            KeyCode::Char('r') => self.refresh(),
            KeyCode::Char('s') => self.cycle_sort(),
            KeyCode::Char('o') => self.reverse_sort(),
            KeyCode::Char('S') => {
                self.state.sidebar = !self.state.sidebar;
                if !self.state.sidebar && self.focus == Focus::Sidebar {
                    self.focus = Focus::Table;
                }
            }
            KeyCode::Char('n') => self.set_view(View::Recent),
            KeyCode::Char('N') => {
                self.state.recent_window = self.state.recent_window.next();
                if self.view == View::Recent {
                    self.rebuild(true);
                } else {
                    self.set_view(View::Recent);
                }
            }
            KeyCode::Char('d') => self.set_view(View::Diff),
            KeyCode::Char('D') => self.set_view(View::Dups),
            KeyCode::Char(']') => self.step_view(1),
            KeyCode::Char('[') => self.step_view(-1),
            KeyCode::Char('w') => {
                if self.snapshot_busy {
                    self.say(ToastKind::Info, "a snapshot is already being written");
                } else if !self.has_data() {
                    self.say(ToastKind::Info, "nothing to snapshot yet");
                } else {
                    self.overlay = Overlay::ConfirmSnapshot;
                }
            }
            KeyCode::Char('a') => {
                for s in &mut self.sources {
                    s.checked = true;
                }
                self.rebuild(true);
            }
            KeyCode::Char(c @ '0'..='9') => {
                let n = c as usize - '0' as usize;
                let i = if n == 0 { 9 } else { n - 1 };
                if i < self.sources.len() {
                    self.toggle_source(i);
                }
            }
            _ => {}
        }
    }

    pub fn on_mouse(&mut self, mouse: MouseEvent) {
        if self.missing {
            return;
        }
        let at = Position::new(mouse.column, mouse.row);
        if self.overlay != Overlay::None {
            if matches!(mouse.kind, MouseEventKind::Down(_)) && self.overlay == Overlay::Help {
                self.overlay = Overlay::None;
            }
            return;
        }
        let over_sidebar = self.hit.sidebar.contains(at);
        match mouse.kind {
            MouseEventKind::ScrollDown if over_sidebar => {
                let last = self.sources.len().saturating_sub(1);
                self.sidebar_sel = (self.sidebar_sel + 1).min(last);
            }
            MouseEventKind::ScrollUp if over_sidebar => {
                self.sidebar_sel = self.sidebar_sel.saturating_sub(1);
            }
            MouseEventKind::ScrollDown => self.move_by(3),
            MouseEventKind::ScrollUp => self.move_by(-3),
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some((_, view)) = self.hit.tabs.iter().find(|(r, _)| r.contains(at)) {
                    self.set_view(*view);
                } else if self.hit.table.contains(at) {
                    let i = self.offset + (mouse.row - self.hit.table.y) as usize;
                    if i < self.visible.len() {
                        self.select(i);
                    }
                    self.focus = Focus::Table;
                } else if over_sidebar {
                    let i = (mouse.row - self.hit.sidebar.y) as usize;
                    if i < self.sources.len() {
                        self.sidebar_sel = i;
                        self.toggle_source(i);
                    }
                }
            }
            _ => {}
        }
    }

    // ----------------------------------------------------------------- actions

    fn move_by(&mut self, delta: isize) {
        if self.visible.is_empty() {
            return;
        }
        let last = self.visible.len() - 1;
        self.sel = (self.sel as isize + delta).clamp(0, last as isize) as usize;
        self.touched = true;
    }

    fn select(&mut self, index: usize) {
        self.sel = index.min(self.visible.len().saturating_sub(1));
        self.touched = true;
    }

    pub fn set_view(&mut self, view: View) {
        if view == self.view {
            return;
        }
        // A view that is still loading has no selection to offer; keep what it had.
        if let Some(key) = self.current_key() {
            self.sel_keys[self.view.index()] = Some(key);
        }
        self.view = view;
        self.rebuild(false);
        if let Some(key) = self.sel_keys[view.index()].clone()
            && let Some(i) = self
                .visible
                .iter()
                .position(|v| self.item_is(&v.item, &key))
        {
            self.sel = i;
        }
        self.ensure_diff();
    }

    fn step_view(&mut self, delta: isize) {
        let n = View::ALL.len() as isize;
        let i = (self.view.index() as isize + delta).rem_euclid(n) as usize;
        self.set_view(View::ALL[i]);
    }

    fn toggle_source(&mut self, i: usize) {
        if let Some(s) = self.sources.get_mut(i) {
            s.checked = !s.checked;
            self.rebuild(true);
        }
    }

    /// Show only this source; pressed again on a lone source, show them all.
    fn solo_source(&mut self, i: usize) {
        if i >= self.sources.len() {
            return;
        }
        let alone = self
            .sources
            .iter()
            .enumerate()
            .all(|(j, s)| s.checked == (j == i));
        for (j, s) in self.sources.iter_mut().enumerate() {
            s.checked = alone || j == i;
        }
        self.rebuild(true);
    }

    fn cycle_sort(&mut self) {
        if let Some(sort) = self.view_sort_mut() {
            sort.key = sort.key.next();
            sort.reverse = false;
            self.rebuild(true);
        }
    }

    fn reverse_sort(&mut self) {
        if let Some(sort) = self.view_sort_mut() {
            sort.reverse = !sort.reverse;
            self.rebuild(true);
        }
    }

    pub fn sort_label(&self) -> String {
        match self.view_sort() {
            Some(s) => s.key.as_str().to_string(),
            None => "command".to_string(),
        }
    }

    pub fn sort_key(&self) -> Option<SortKey> {
        self.view_sort().map(|s| s.key)
    }

    fn refresh(&mut self) {
        if self.live == Live::Running {
            self.say(ToastKind::Info, "already refreshing");
            return;
        }
        for row in &mut self.rows {
            row.stale = true;
        }
        for s in &mut self.sources {
            s.reported = false;
            if matches!(s.state, SrcState::Done | SrcState::Error(_)) {
                s.state = SrcState::Stale;
            }
        }
        self.alert = None;
        self.begin_live();
    }

    fn copy(&mut self, what: CopyWhat) {
        let Some(vis) = self.selected() else {
            return;
        };
        let item = vis.item;
        // In dups a line is a copy. Its path is the copy's own; everything else belongs
        // to the package that owns it, never to the copy that hides it.
        let copy_path = match item {
            Item::Copy { group, copy } => self.copy_at(group, copy).map(|(_, c)| c.path.clone()),
            _ => None,
        };
        let text: Result<String, String> = match (what, &copy_path, self.selected_package()) {
            (CopyWhat::Path, Some(path), _) => Ok(path.clone()),
            (_, Some(path), None) => Err(format!("not in inventory: {path}")),
            (_, _, None) => return,
            (what, _, Some(pkg)) => {
                let missing = |thing: &str| format!("no {thing} for {} ({})", pkg.name, pkg.source);
                match what {
                    CopyWhat::Remove => {
                        pkg.commands.remove.clone().ok_or(missing("remove command"))
                    }
                    CopyWhat::Upgrade => pkg
                        .commands
                        .upgrade
                        .clone()
                        .ok_or(missing("upgrade command")),
                    CopyWhat::Info => pkg.commands.info.clone().ok_or(missing("info command")),
                    CopyWhat::Path => pkg.path.clone().ok_or(missing("path")),
                    CopyWhat::Name => Ok(pkg.name.clone()),
                }
            }
        };
        match text {
            // pkgs writes a byte that is not UTF-8 as an escape JSON cannot carry into a
            // string, and it arrives as U+FFFD. Such text is no longer the real command
            // or path, so copying it would hand over something that looks right and is not.
            Ok(text) if text.contains('\u{fffd}') => self.say(
                ToastKind::Error,
                "not copied: the text holds bytes that are not UTF-8",
            ),
            Ok(text) => match self.clipboard.copy(&text) {
                Ok(()) => self.say(ToastKind::Ok, format!("copied: {text}")),
                Err(e) => self.say(ToastKind::Error, format!("copy failed: {e}")),
            },
            Err(message) => self.say(ToastKind::Info, message),
        }
    }
}
