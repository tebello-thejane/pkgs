//! Pure state machine for the TUI (SPEC-tui §4, §6–§8). No terminal I/O.

use crate::clipboard::Clipboard;
use crate::filter::{rank, Tier};
use crate::model::{DiffEnvelope, Duplicates, Envelope, Key, Package, Source};
use crate::pkgs::{Event, Observation};
use crate::sort::{compare, SortKey};
use crate::state::State;
use crate::timefmt::parse_iso;
use chrono::{DateTime, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const TOAST_TTL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View { All, Recent, Diff, Dups, Help }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus { Table, Filter, Sidebar }

#[derive(Debug, Clone, PartialEq)]
pub enum SourceState { Pending, Done, Error(String), Unavailable }

#[derive(Debug, Clone, PartialEq)]
pub struct SourceRow {
    pub id: String,
    pub label: String,
    pub checked: bool,
    pub count: Option<u64>,
    pub state: SourceState,
}

/// Freshness of the shown rows. `Cached` carries the envelope's own
/// `generated_at` (SPEC-tui §4: the badge ages from the envelope, not the
/// file).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Freshness { Live, Cached(DateTime<Utc>), None }

#[derive(Debug, Clone)]
pub struct Row<'a> {
    pub pkg: &'a Package,
    pub tier: Tier,
    /// Diff view: `added`, `removed`, or `changed a→b`.
    pub change: Option<String>,
    pub confirmed: bool,
    /// Dups view: true when the row is a copy in a duplicate group.
    pub dup_marker: bool,
}

#[derive(Debug, Clone)]
pub struct DupRow<'a> {
    /// The command name, shown on the group's first row only (SPEC-tui §6).
    pub command: Option<&'a str>,
    pub copy: &'a crate::model::DupCopy,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConfirmAction { Snapshot }

#[derive(Debug, Clone, PartialEq)]
pub struct Confirm {
    pub prompt: String,
    pub action: ConfirmAction,
}

pub struct App {
    /// Rows currently shown (cache rows until each source reports live;
    /// live rows replace their source's cache rows).
    pub packages: Vec<Package>,
    pub confirmed: HashSet<Key>,
    pub sources: Vec<SourceRow>,
    pub filter: String,
    pub focus: Focus,
    pub view: View,
    pub prev_view: View,
    pub state: State,
    pub selected: Option<Key>,
    /// Dups view selection: the copy's path (SPEC-tui §7).
    pub selected_dup: Option<String>,
    pub sidebar_cursor: usize,
    pub details_visible: bool,
    pub diff: Option<DiffEnvelope>,
    pub diff_error: Option<String>,
    pub diff_loading: bool,
    /// `Some` when a duplicates object has been supplied (cache frame or live
    /// `end`); `None` means "not computed" (SPEC-tui §4 item 7).
    pub duplicates: Option<Duplicates>,
    pub toast: Option<(String, Instant)>,
    pub freshness: Freshness,
    pub status_error: Option<String>,
    pub confirm: Option<Confirm>,
    pub clipboard: Box<dyn Clipboard>,
    pub copied_log: Vec<String>,
    pub should_quit: bool,
    pub ascii: bool,
    pub now: DateTime<Utc>,
    pub pkgs_bin: PathBuf,
    pub state_path: Option<PathBuf>,
    pub live_done: bool,
    /// The `run_id` of the last started stream, when pkgs carries one.
    pub stream_run_id: Option<String>,
    pub reload_requested: bool,
    pub write_snapshot_requested: bool,
    pub diff_requested: bool,
}

impl App {
    pub fn new(clipboard: Box<dyn Clipboard>, state: State, pkgs_bin: PathBuf, state_path: Option<PathBuf>) -> App {
        App {
            packages: Vec::new(),
            confirmed: HashSet::new(),
            sources: Vec::new(),
            filter: String::new(),
            focus: Focus::Table,
            view: View::All,
            prev_view: View::All,
            state,
            selected: None,
            selected_dup: None,
            sidebar_cursor: 0,
            details_visible: true,
            diff: None,
            diff_error: None,
            diff_loading: false,
            duplicates: None,
            toast: None,
            freshness: Freshness::None,
            status_error: None,
            confirm: None,
            clipboard,
            copied_log: Vec::new(),
            should_quit: false,
            ascii: false,
            now: Utc::now(),
            pkgs_bin,
            state_path,
            live_done: false,
            stream_run_id: None,
            reload_requested: false,
            write_snapshot_requested: false,
            diff_requested: false,
        }
    }

    // ----- data -----------------------------------------------------------

    fn merge_sources(&mut self, sources: &[Source]) {
        for s in sources {
            let state = if s.available { SourceState::Pending } else { SourceState::Unavailable };
            match self.sources.iter_mut().find(|r| r.id == s.id) {
                Some(r) => {
                    r.label = s.label.clone();
                    if !matches!(r.state, SourceState::Done | SourceState::Error(_)) || !self.live_done {
                        r.state = state;
                    }
                }
                None => self.sources.push(SourceRow {
                    id: s.id.clone(),
                    label: s.label.clone(),
                    checked: s.enabled,
                    count: if s.available { Some(s.count) } else { None },
                    state,
                }),
            }
        }
    }

    pub fn load_cache(&mut self, env: Envelope) {
        self.merge_sources(&env.sources);
        for r in &mut self.sources {
            if let Some(s) = env.sources.iter().find(|s| s.id == r.id) {
                r.count = if s.available { Some(s.count) } else { None };
            }
        }
        self.packages = env.packages;
        self.confirmed.clear();
        // The badge ages from the envelope's own generated_at (SPEC-tui §4).
        self.freshness = parse_iso(env.generated_at.as_str())
            .map(Freshness::Cached).unwrap_or(Freshness::None);
        self.duplicates = env.duplicates;
        self.ensure_selection();
    }

    pub fn apply_event(&mut self, ev: Event) {
        match ev {
            Event::Start { sources, run_id } => {
                self.live_done = false;
                self.stream_run_id = run_id;
                self.merge_sources(&sources);
                for r in &mut self.sources {
                    if r.count.is_some() { r.state = SourceState::Pending; }
                }
            }
            Event::Source { source, packages } => {
                self.packages.retain(|p| p.key().0 != source.id);
                for p in &packages { self.confirmed.insert(p.key()); }
                self.packages.extend(packages);
                let row_state = match &source.error {
                    Some(e) => SourceState::Error(e.clone()),
                    None if !source.available => SourceState::Unavailable,
                    None => SourceState::Done,
                };
                match self.sources.iter_mut().find(|r| r.id == source.id) {
                    Some(r) => { r.count = Some(source.count); r.state = row_state; }
                    None => self.sources.push(SourceRow { id: source.id, label: source.label, checked: true, count: Some(source.count), state: row_state }),
                }
                self.ensure_selection();
            }
            Event::End { exit: _, duplicates } => {
                self.live_done = true;
                self.freshness = Freshness::Live;
                self.status_error = None;
                // The live run's duplicates arrive here and only here
                // (SPEC-pkgs §6.6, SPEC-tui §4 item 7).
                if duplicates.is_some() {
                    self.duplicates = duplicates;
                }
                for r in &mut self.sources {
                    if matches!(r.state, SourceState::Pending) {
                        r.state = SourceState::Error("no report from pkgs".to_string());
                    }
                }
            }
            Event::Malformed(line) => self.toast(format!("pkgs: unreadable line: {line}")),
            Event::Schema(n) => {
                self.status_error = Some(format!("pkgs schema {n}, this TUI speaks {}", crate::model::SCHEMA));
                self.live_done = true;
            }
            Event::Failed { code: _, stderr } => {
                self.status_error = Some(format!("pkgs failed: {stderr}"));
                self.live_done = true;
                // A failed run leaves the cache showing (SPEC-tui §4 item 5),
                // including its duplicates object (item 7): nothing is cleared.
                for r in &mut self.sources {
                    if matches!(r.state, SourceState::Pending) {
                        r.state = SourceState::Error("pkgs ended before reporting".to_string());
                    }
                }
            }
            Event::Done => {
                self.live_done = true;
                for r in &mut self.sources {
                    if matches!(r.state, SourceState::Pending) {
                        r.state = SourceState::Error("pkgs ended before reporting".to_string());
                    }
                }
            }
        }
    }

    /// What `diff`/`snapshot` act on: the finished live run when pkgs carries a
    /// run store, otherwise the cache if the rows still are the cache's, else
    /// nothing for pkgs that predates both (SPEC-tui §4 item 8).
    pub fn observation(&self) -> Observation {
        match (&self.stream_run_id, self.live_done) {
            (Some(id), true) => Observation::Run(id.clone()),
            _ if self.freshness_partly_cached() => Observation::Cached,
            (Some(_), false) => Observation::Cached,
            _ => Observation::Legacy,
        }
    }

    fn freshness_partly_cached(&self) -> bool {
        self.stream_run_id.is_some() && !self.live_done
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some((_, at)) = self.toast
            && now.duration_since(at) >= TOAST_TTL { self.toast = None; }
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    /// Everything copied this session, in order (help view shows the last).
    pub fn clipboard_text(&self) -> Vec<String> {
        self.copied_log.clone()
    }

    // ----- duplicates -------------------------------------------------------

    /// `(source, instance_id)` of every copy in the duplicates object.
    pub fn dup_keys(&self) -> HashSet<Key> {
        self.duplicates.as_ref().map(|d| d.groups.iter().flat_map(|g| g.copies.iter()).filter_map(|c| c.key()).collect())
            .unwrap_or_default()
    }

    /// The dups view rows: whole groups only — a matching filter keeps the
    /// group, checkbox filtering keeps every copy of a visible group's
    /// siblings (SPEC-tui §6, §8). Command name on each group's first row.
    pub fn dup_rows(&self) -> Vec<DupRow<'_>> {
        let Some(d) = &self.duplicates else { return Vec::new() };
        let mut out = Vec::new();
        for g in &d.groups {
            if !self.filter.is_empty() && crate::filter::match_tier(&self.filter, &g.command).is_none() {
                continue;
            }
            for (i, c) in g.copies.iter().enumerate() {
                if let Some(src) = &c.source
                    && let Some(s) = self.sources.iter().find(|s| &s.id == src)
                        && !s.checked { continue; }
                out.push(DupRow { command: if i == 0 { Some(&g.command) } else { None }, copy: c });
            }
        }
        out
    }

    fn dup_group_count(&self) -> usize {
        self.duplicates.as_ref().map(|d| d.groups.len()).unwrap_or(0)
    }

    /// One-line message when the dups view has no rows to show (SPEC-tui §6);
    /// None when there are rows.
    pub fn dups_empty_message(&self) -> Option<&'static str> {
        match &self.duplicates {
            None => Some("Duplicate data arrives when the live run finishes."),
            Some(d) if d.groups.is_empty() => Some("No command is installed more than once."),
            Some(_) => None,
        }
    }

    fn package_for_copy(&self, copy: &crate::model::DupCopy) -> Option<&Package> {
        let k = copy.key()?;
        self.packages.iter().find(|p| p.key() == k)
    }

    pub fn sort_key(&self) -> SortKey {
        match self.view {
            View::Recent => self.state.sort_recent,
            View::Diff => self.state.sort_diff,
            View::All | View::Dups | View::Help => self.state.sort_all,
        }
    }

    fn set_sort_key(&mut self, k: SortKey) {
        match self.view {
            View::Recent => self.state.sort_recent = k,
            View::Diff => self.state.sort_diff = k,
            View::All | View::Dups | View::Help => self.state.sort_all = k,
        }
    }

    fn source_checked(&self, id: &str) -> bool {
        self.sources.iter().find(|s| s.id == id).map(|s| s.checked).unwrap_or(true)
    }

    fn within_window(&self, p: &Package) -> bool {
        let Some(t) = p.installed_at.as_deref().and_then(parse_iso) else { return false };
        match self.state.recent_window.seconds() {
            None => true,
            Some(s) => (self.now - t).num_seconds() <= s,
        }
    }

    pub fn rows(&self) -> Vec<Row<'_>> {
        let mut rows: Vec<Row<'_>> = match self.view {
            View::Diff => self.diff_rows(),
            _ => self
                .packages
                .iter()
                .filter(|p| self.view != View::Recent || self.within_window(p))
                .map(|p| Row { pkg: p, tier: Tier::Prefix, change: None, confirmed: self.confirmed.contains(&p.key()), dup_marker: false })
                .collect(),
        };
        rows.retain(|r| self.source_checked(&r.pkg.source));
        rows = rows
            .into_iter()
            .filter_map(|mut r| { r.tier = rank(&self.filter, r.pkg)?; Some(r) })
            .collect();
        let dup_keys = self.dup_keys();
        for r in &mut rows {
            r.dup_marker = dup_keys.contains(&r.pkg.key());
        }
        let key = self.sort_key();
        rows.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| compare(key, a.pkg, b.pkg)));
        rows
    }

    fn diff_rows(&self) -> Vec<Row<'_>> {
        let Some(d) = &self.diff else { return Vec::new() };
        let mut v: Vec<Row<'_>> = Vec::new();
        for p in &d.added { v.push(Row { pkg: p, tier: Tier::Prefix, change: Some("added".to_string()), confirmed: true, dup_marker: false }); }
        for p in &d.removed { v.push(Row { pkg: p, tier: Tier::Prefix, change: Some("removed".to_string()), confirmed: true, dup_marker: false }); }
        for c in &d.changed {
            let label = format!("changed {}→{}", c.before.version.as_deref().unwrap_or("?"), c.after.version.as_deref().unwrap_or("?"));
            v.push(Row { pkg: &c.after, tier: Tier::Prefix, change: Some(label), confirmed: true, dup_marker: false });
        }
        if self.ascii {
            for r in &mut v { if let Some(c) = &mut r.change { *c = c.replace('→', "->"); } }
        }
        v
    }

    pub fn rows_or_dups_len(&self) -> usize {
        if self.view == View::Dups { self.dup_rows().len() } else { self.rows().len() }
    }

    pub fn selected_index(&self, rows: &[Row]) -> Option<usize> {
        let key = self.selected.as_ref()?;
        rows.iter().position(|r| &r.pkg.key() == key)
    }

    pub fn selected_dup_index(&self, rows: &[DupRow]) -> Option<usize> {
        let sel = self.selected_dup.as_ref()?;
        rows.iter().position(|r| &r.copy.path == sel)
    }

    pub fn selected_package(&self) -> Option<&Package> {
        if self.view == View::Dups {
            let rows = self.dup_rows();
            let idx = self.selected_dup_index(&rows)?;
            return self.package_for_copy(rows[idx].copy);
        }
        let key = self.selected.as_ref()?;
        if self.view == View::Diff
            && let Some(d) = &self.diff {
                return d.added.iter().chain(d.removed.iter()).chain(d.changed.iter().map(|c| &c.after)).find(|p| &p.key() == key);
            }
        self.packages.iter().find(|p| &p.key() == key)
    }

    fn ensure_selection(&mut self) {
        if self.view == View::Dups {
            let rows = self.dup_rows();
            if self.selected_dup.as_ref().map(|p| rows.iter().any(|r| &r.copy.path == p)) != Some(true) {
                self.selected_dup = rows.first().map(|r| r.copy.path.clone());
            }
            return;
        }
        let rows = self.rows();
        if self.selected_index(&rows).is_none() {
            self.selected = rows.first().map(|r| r.pkg.key());
        }
    }

    fn move_selection(&mut self, delta: isize) {
        if self.view == View::Dups {
            let rows = self.dup_rows();
            if rows.is_empty() { self.selected_dup = None; return; }
            let cur = self.selected_dup_index(&rows).unwrap_or(0) as isize;
            let next = (cur + delta).clamp(0, rows.len() as isize - 1) as usize;
            self.selected_dup = Some(rows[next].copy.path.clone());
            return;
        }
        let rows = self.rows();
        if rows.is_empty() { self.selected = None; return; }
        let cur = self.selected_index(&rows).unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, rows.len() as isize - 1) as usize;
        self.selected = Some(rows[next].pkg.key());
    }

    fn select_edge(&mut self, last: bool) {
        if self.view == View::Dups {
            let rows = self.dup_rows();
            self.selected_dup = if last { rows.last() } else { rows.first() }.map(|r| r.copy.path.clone());
            return;
        }
        let rows = self.rows();
        self.selected = if last { rows.last() } else { rows.first() }.map(|r| r.pkg.key());
    }

    // ----- keys -----------------------------------------------------------

    pub fn handle_key(&mut self, key: KeyEvent) {
        if let Some(c) = self.confirm.take() {
            if matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                match c.action { ConfirmAction::Snapshot => self.write_snapshot_requested = true }
            } else {
                self.toast("cancelled");
            }
            return;
        }
        if self.view == View::Help {
            self.view = self.prev_view;
            return;
        }
        match self.focus {
            Focus::Filter => self.key_in_filter(key),
            Focus::Sidebar => self.key_in_sidebar(key),
            Focus::Table => self.key_in_table(key),
        }
    }

    fn key_in_filter(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => { self.filter.clear(); self.focus = Focus::Table; self.ensure_selection(); }
            KeyCode::Enter => { self.focus = Focus::Table; self.ensure_selection(); }
            KeyCode::Backspace => { self.filter.pop(); self.ensure_selection(); }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => { self.filter.push(c); self.ensure_selection(); }
            KeyCode::Down => { self.focus = Focus::Table; }
            _ => {}
        }
    }

    fn key_in_sidebar(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Tab | KeyCode::Right => self.focus = Focus::Table,
            KeyCode::Char('j') | KeyCode::Down => { if self.sidebar_cursor + 1 < self.sources.len() { self.sidebar_cursor += 1; } }
            KeyCode::Char('k') | KeyCode::Up => { self.sidebar_cursor = self.sidebar_cursor.saturating_sub(1); }
            KeyCode::Char(' ') | KeyCode::Enter => { self.toggle_source(self.sidebar_cursor); }
            _ => self.common_key(key),
        }
    }

    fn key_in_table(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::PageDown => self.move_selection(20),
            KeyCode::PageUp => self.move_selection(-20),
            KeyCode::Char('g') | KeyCode::Home => self.select_edge(false),
            KeyCode::Char('G') | KeyCode::End => self.select_edge(true),
            KeyCode::Enter => self.details_visible = !self.details_visible,
            KeyCode::Tab | KeyCode::Left => { if self.state.sidebar_visible { self.focus = Focus::Sidebar; } }
            KeyCode::Esc => {
                if self.view != View::All {
                    self.view = View::All;
                    self.ensure_selection();
                }
            }
            _ => self.common_key(key),
        }
    }

    fn toggle_source(&mut self, idx: usize) {
        if let Some(s) = self.sources.get_mut(idx) { s.checked = !s.checked; }
        self.ensure_selection();
    }

    fn common_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('/') => self.focus = Focus::Filter,
            KeyCode::Char('?') => { self.prev_view = self.view; self.view = View::Help; }
            KeyCode::Char('s') => { let k = self.sort_key().next(); self.set_sort_key(k); self.persist(); }
            KeyCode::Char('S') => { self.state.sidebar_visible = !self.state.sidebar_visible; if !self.state.sidebar_visible { self.focus = Focus::Table; } self.persist(); }
            KeyCode::Char('a') => { for s in &mut self.sources { s.checked = true; } self.ensure_selection(); }
            KeyCode::Char(c @ '1'..='9') => { let idx = c as usize - '1' as usize; self.toggle_source(idx); }
            KeyCode::Char('r') => self.reload_requested = true,
            KeyCode::Char('n') => { self.view = View::Recent; self.ensure_selection(); }
            KeyCode::Char('N') => { self.state.recent_window = self.state.recent_window.next(); self.persist(); self.ensure_selection(); }
            KeyCode::Char('d') => { self.view = View::Diff; self.ensure_selection(); if self.diff.is_none() { self.diff_requested = true; } }
            KeyCode::Char('D') => { self.view = View::Dups; self.ensure_selection(); }
            KeyCode::Char('w') => { self.confirm = Some(Confirm { prompt: "Write snapshot? [y/N]".to_string(), action: ConfirmAction::Snapshot }); }
            KeyCode::Char('x') => self.copy_command("remove", |p| p.commands.remove.clone()),
            KeyCode::Char('u') => self.copy_command("upgrade", |p| p.commands.upgrade.clone()),
            KeyCode::Char('i') => self.copy_command("info", |p| p.commands.info.clone()),
            KeyCode::Char('y') => self.copy_command("path", |p| p.path.clone()),
            KeyCode::Char('Y') => self.copy_command("name", |p| Some(p.name.clone())),
            _ => {}
        }
    }

    fn persist(&self) {
        if let Some(p) = &self.state_path { let _ = self.state.save(p); }
    }

    fn copy_command(&mut self, what: &str, pick: impl Fn(&Package) -> Option<String>) {
        // In dups the row is a copy; an ownerless copy (null source) has no
        // commands to copy (SPEC-tui §8).
        if self.view == View::Dups && self.selected_package().is_none() {
            if self.selected_dup.is_some() {
                self.toast("no package owns this copy");
            } else {
                self.toast("nothing selected");
            }
            return;
        }
        let Some(p) = self.selected_package() else { self.toast("nothing selected"); return };
        let (name, source) = (p.name.clone(), p.source.clone());
        let Some(text) = pick(p) else {
            self.toast(format!("no {what} command for {name} ({source})"));
            return;
        };
        match self.clipboard.copy(&text) {
            Ok(()) => {
                self.copied_log.push(text.clone());
                self.toast(format!("copied: {text}"));
            }
            Err(e) => {
                let backend = self.clipboard.name();
                self.toast(format!("clipboard {backend} failed: {e}"));
            }
        }
    }

    // ----- views ----------------------------------------------------------

    pub fn view_label(&self) -> String {
        match self.view {
            View::All => "all".to_string(),
            View::Recent => format!("recent · {}", self.state.recent_window.label()),
            View::Diff => {
                if self.diff_loading { "diff · loading".to_string() } else { "diff".to_string() }
            }
            View::Dups => {
                let n = self.dup_group_count();
                match &self.duplicates {
                    Some(d) if !d.complete => format!("dups · {n} commands · incomplete"),
                    Some(_) => format!("dups · {n} commands"),
                    None => "dups".to_string(),
                }
            }
            View::Help => "help".to_string(),
        }
    }

    pub fn set_diff(&mut self, result: Result<DiffEnvelope, crate::pkgs::PkgsError>) {
        self.diff_requested = false;
        self.diff_loading = false;
        match result {
            Ok(d) => { self.diff = Some(d); self.diff_error = None; }
            Err(e) => { self.diff = None; self.diff_error = Some(e.to_string()); }
        }
        self.ensure_selection();
    }

    pub fn set_snapshot_result(&mut self, result: Result<crate::model::SnapshotResult, crate::pkgs::PkgsError>) {
        self.write_snapshot_requested = false;
        match result {
            Ok(s) => {
                self.toast(format!("snapshot {} written", s.id));
                if self.view == View::Diff { self.diff_requested = true; self.diff_loading = true; }
            }
            Err(e) => self.toast(format!("snapshot failed: {e}")),
        }
    }

    pub fn help_lines(&self) -> Vec<String> {
        let mut v: Vec<String> = [
            "/        focus filter        Esc  clear filter / back to all",
            "j k ↑ ↓  move                g G  first / last      PgUp PgDn",
            "Enter    toggle details      s    cycle sort         S  toggle sidebar",
            "1-9      toggle source       a    all sources        Space  toggle (sidebar)",
            "n        recent view         N    cycle window 1h 24h 7d 30d all",
            "d        diff vs snapshot    D    duplicates view    w  write snapshot (asks y/N)",
            "x        copy remove         u    copy upgrade       i  copy info",
            "y        copy path           Y    copy name          r  refresh",
            "?        this help           q    quit",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        v.push(String::new());
        v.push(format!("clipboard: {}", self.clipboard.name()));
        if let Some(last) = self.copied_log.last() { v.push(format!("last copied: {last}")); }
        v
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::Recording;
    use crate::state::RecentWindow;
    use crate::model::Envelope;
    use std::path::PathBuf;
    

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tui-fixtures").join(name)).unwrap()
    }

    fn app_with_full_cache() -> App {
        let mut app = App::new(Box::new(Recording::default()), State::default(), PathBuf::from("/bin/true"), None);
        let env: Envelope = serde_json::from_str(&fixture("envelope-full.json")).unwrap();
        app.load_cache(env);
        app.now = chrono::DateTime::parse_from_rfc3339("2026-09-23T15:40:00+02:00").unwrap().with_timezone(&Utc);
        app
    }

    fn key(c: char) -> KeyEvent { KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE) }
    fn code(k: KeyCode) -> KeyEvent { KeyEvent::new(k, KeyModifiers::NONE) }

    #[test]
    fn cache_load_marks_rows_unconfirmed_and_sources_pending() {
        let app = app_with_full_cache();
        assert!(matches!(app.freshness, Freshness::Cached(_)));
        assert!(app.rows().iter().all(|r| !r.confirmed));
        assert!(app.sources.iter().all(|s| matches!(s.state, SourceState::Pending | SourceState::Unavailable)));
    }

    #[test]
    fn cache_badge_ages_from_generated_at_not_file_time() {
        // SPEC-tui §4 item 1 age rule, review F01/R13
        let app = app_with_full_cache();
        let t = match app.freshness { Freshness::Cached(t) => t, _ => panic!("cached") };
        assert_eq!(t.to_rfc3339(), "2026-09-23T18:21:41+02:00".parse::<chrono::DateTime<Utc>>().unwrap().to_rfc3339());
    }

    #[test]
    fn source_event_replaces_rows_and_confirms() {
        let mut app = app_with_full_cache();
        let ekphos = app.packages.iter().find(|p| p.name == "ekphos").unwrap().clone();
        let mut newer = ekphos.clone();
        newer.version = Some("0.51.0".to_string());
        let src = app.sources.iter().find(|s| s.id == "cargo").unwrap();
        let source = crate::model::Source { id: src.id.clone(), label: src.label.clone(), available: true, enabled: true, count: 1, duration_ms: 5, error: None };
        app.apply_event(Event::Source { source, packages: vec![newer] });
        let rows = app.rows();
        let e = rows.iter().find(|r| r.pkg.name == "ekphos").unwrap();
        assert_eq!(e.pkg.version.as_deref(), Some("0.51.0"));
        assert!(e.confirmed);
        assert_eq!(app.packages.iter().filter(|p| p.source == "cargo").count(), 1);
        assert!(matches!(app.sources.iter().find(|s| s.id == "cargo").unwrap().state, SourceState::Done));
    }

    #[test]
    fn source_before_start_replaces_source_rows_but_not_other_sources() {
        // streaming merge invariant: one source's rows never touch another's
        let mut app = app_with_full_cache();
        let cargo_before = app.packages.iter().filter(|p| p.source == "cargo").count();
        let source = crate::model::Source { id: "snap".into(), label: "Snap".into(), available: true, enabled: true, count: 2, duration_ms: 1, error: None };
        let snap: Vec<Package> = serde_json::from_str(r#"[{"name":"bare","source":"snap"},{"name":"btop","source":"snap"}]"#).unwrap();
        app.apply_event(Event::Source { source, packages: snap });
        assert_eq!(app.packages.iter().filter(|p| p.source == "cargo").count(), cargo_before);
        assert_eq!(app.packages.iter().filter(|p| p.source == "snap").map(|p| p.name.as_str()).collect::<Vec<_>>(),
                   vec!["bare", "btop"]);
    }

    #[test]
    fn end_event_clears_cached_badge_and_done_fails_pending() {
        let mut app = app_with_full_cache();
        app.apply_event(Event::End { exit: 0, duplicates: None });
        assert!(matches!(app.freshness, Freshness::Live));
        let mut app2 = app_with_full_cache();
        app2.apply_event(Event::Done);
        assert!(app2.sources.iter().filter(|s| s.count.is_some()).all(|s| matches!(s.state, SourceState::Error(_))));
    }

    #[test]
    fn failed_and_schema_events_set_status_and_keep_cache() {
        let mut app = app_with_full_cache();
        let n = app.rows().len();
        app.apply_event(Event::Failed { code: 1, stderr: "boom".into() });
        assert_eq!(app.status_error.as_deref(), Some("pkgs failed: boom"));
        assert_eq!(app.rows().len(), n);
        app.apply_event(Event::Schema(2));
        assert_eq!(app.status_error.as_deref(), Some("pkgs schema 2, this TUI speaks 1"));
    }

    #[test]
    fn filter_typing_ranks_and_esc_clears() {
        let mut app = app_with_full_cache();
        app.handle_key(key('/'));
        assert_eq!(app.focus, Focus::Filter);
        for c in "ekp".chars() { app.handle_key(key(c)); }
        let rows = app.rows();
        assert_eq!(rows[0].pkg.name, "ekphos");
        assert!(rows.iter().all(|r| r.tier <= Tier::Subsequence));
        app.handle_key(code(KeyCode::Enter));
        assert_eq!(app.focus, Focus::Table);
        assert_eq!(app.filter, "ekp");
        app.handle_key(key('/'));
        app.handle_key(code(KeyCode::Esc));
        assert_eq!(app.filter, "");
        assert_eq!(app.focus, Focus::Table);
    }

    #[test]
    fn sort_cycles_and_persists_per_view() {
        let mut app = app_with_full_cache();
        assert_eq!(app.sort_key(), SortKey::Name);
        app.handle_key(key('s'));
        assert_eq!(app.sort_key(), SortKey::Installed);
        assert_eq!(app.state.sort_all, SortKey::Installed);
        app.handle_key(key('n'));
        assert_eq!(app.view, View::Recent);
        assert_eq!(app.sort_key(), SortKey::Installed);
    }

    #[test]
    fn selection_identity_is_source_and_instance() {
        let mut app = app_with_full_cache();
        let mut dup = app.packages[0].clone();
        dup.instance_id = Some(format!("{}:dup", dup.name));
        dup.commands.remove = Some("rm -- '/x'".to_string());
        app.packages.push(dup.clone());
        app.selected = Some(dup.key());
        assert_eq!(app.selected_package().unwrap().key(), dup.key());
        app.handle_key(key('s'));
        assert_eq!(app.selected, Some(dup.key()));
        app.handle_key(key('x'));
        assert_eq!(app.clipboard_text(), vec!["rm -- '/x'".to_string()]);
        // a different instance_id of the same name is a different row
        let mut other = dup.clone();
        other.instance_id = Some(format!("{}:other", dup.name));
        let other_key = other.key();
        app.packages.push(other);
        app.selected = Some(other_key.clone());
        assert_eq!(app.selected_package().unwrap().key(), other_key);
    }

    #[test]
    fn movement_keys_and_first_last() {
        let mut app = app_with_full_cache();
        let n_rows = app.rows().len();
        assert!(n_rows >= 3);
        assert_eq!(app.selected_index(&app.rows()), Some(0));
        app.handle_key(key('j'));
        assert_eq!(app.selected_index(&app.rows()), Some(1));
        app.handle_key(key('G'));
        assert_eq!(app.selected_index(&app.rows()), Some(n_rows - 1));
        app.handle_key(key('g'));
        assert_eq!(app.selected_index(&app.rows()), Some(0));
        app.handle_key(code(KeyCode::Down));
        app.handle_key(code(KeyCode::Up));
        assert_eq!(app.selected_index(&app.rows()), Some(0));
    }

    #[test]
    fn sidebar_toggles_hide_sources() {
        let mut app = app_with_full_cache();
        let total = app.rows().len();
        let first = app.sources[0].id.clone();
        app.handle_key(key('1'));
        assert!(!app.sources[0].checked);
        assert!(app.rows().iter().all(|r| r.pkg.source != first));
        app.handle_key(key('a'));
        assert_eq!(app.rows().len(), total);
        app.handle_key(key('S'));
        assert!(!app.state.sidebar_visible);
    }

    #[test]
    fn quit_and_refresh_flags() {
        let mut app = app_with_full_cache();
        app.handle_key(key('r'));
        assert!(app.reload_requested);
        app.handle_key(key('q'));
        assert!(app.should_quit);
    }

    #[test]
    fn recent_view_filters_by_window_and_n_cycles() {
        let mut app = app_with_full_cache();
        app.handle_key(key('n'));
        assert_eq!(app.view_label(), "recent · 7d");
        let within_7d = app.rows().len();
        assert!(app.rows().iter().all(|r| r.pkg.installed_at.is_some()));
        app.state.recent_window = RecentWindow::H1;
        let within_1h = app.rows().len();
        assert!(within_1h <= within_7d);
        app.handle_key(key('N'));
        assert_eq!(app.state.recent_window, RecentWindow::H24);
        assert_eq!(app.view_label(), "recent · 24h");
    }

    #[test]
    fn diff_view_shows_change_column_or_no_snapshot_message() {
        let mut app = app_with_full_cache();
        app.handle_key(key('d'));
        assert!(app.diff_requested);
        assert!(matches!(app.observation(), Observation::Legacy), "old pkgs: no run_id yet");
        let d: DiffEnvelope = serde_json::from_str(&fixture("diff-full.json")).unwrap();
        app.set_diff(Ok(d));
        let rows = app.rows();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|r| r.change.is_some()));
        app.set_diff(Err(crate::pkgs::PkgsError::NoSnapshot));
        assert!(app.rows().is_empty());
        assert_eq!(app.diff_error.as_deref(), Some("No snapshot yet. Press w to write one."));
    }

    #[test]
    fn observation_follows_run_id_and_live_done() {
        // SPEC-tui §4 item 8: d/w name the observation on screen.
        let mut app = app_with_full_cache();
        app.apply_event(Event::Start { sources: vec![], run_id: Some("20260923T154012-3f9a1c2e".into()) });
        assert_eq!(app.observation(), Observation::Cached); // cache still showing
        app.apply_event(Event::End { exit: 0, duplicates: None });
        assert_eq!(app.observation(), Observation::Run("20260923T154012-3f9a1c2e".into()));
        // a stream without run_id (today's pkgs) never claims a run
        let mut app2 = app_with_full_cache();
        app2.apply_event(Event::Start { sources: vec![], run_id: None });
        app2.apply_event(Event::End { exit: 0, duplicates: None });
        assert_eq!(app2.observation(), Observation::Legacy);
    }

    #[test]
    fn w_prompts_and_y_requests_snapshot_n_cancels() {
        let mut app = app_with_full_cache();
        app.handle_key(key('w'));
        assert_eq!(app.confirm.as_ref().map(|c| c.prompt.as_str()), Some("Write snapshot? [y/N]"));
        app.handle_key(key('n'));
        assert!(app.confirm.is_none());
        assert!(!app.write_snapshot_requested);
        assert_eq!(app.toast.as_ref().map(|t| t.0.as_str()), Some("cancelled"));
        app.handle_key(key('w'));
        app.handle_key(key('y'));
        assert!(app.write_snapshot_requested);
        app.set_snapshot_result(Ok(crate::model::SnapshotResult { schema: 1, id: "20260923T154012".into(), path: None }));
        assert_eq!(app.toast.as_ref().map(|t| t.0.as_str()), Some("snapshot 20260923T154012 written"));
    }

    #[test]
    fn help_opens_and_any_key_closes_to_previous_view() {
        let mut app = app_with_full_cache();
        app.handle_key(key('n'));
        app.handle_key(key('?'));
        assert_eq!(app.view, View::Help);
        assert!(app.help_lines().iter().any(|l| l.contains("x") && l.contains("remove")));
        assert!(app.help_lines().iter().any(|l| l.contains("clipboard: recording")));
        app.handle_key(key('z'));
        assert_eq!(app.view, View::Recent);
    }

    #[test]
    fn copy_keys_copy_exact_command_and_toast() {
        // snap/btop and brew/fzf exist in the real envelope (snap/glow does not)
        let mut app = app_with_full_cache();
        let (bkey, want_x, want_u, want_path) = {
            let p = app.packages.iter().find(|p| p.name == "btop").unwrap().clone();
            (p.key(), p.commands.remove.clone().unwrap(), p.commands.upgrade.clone().unwrap(), p.path.clone().unwrap())
        };
        app.selected = Some(bkey);
        app.handle_key(key('x'));
        assert_eq!(app.clipboard_text(), vec![want_x.clone()]);
        assert_eq!(app.toast.as_ref().map(|t| t.0.as_str()), Some(format!("copied: {want_x}").as_str()));
        app.handle_key(key('u'));
        assert_eq!(app.clipboard_text().last().map(String::as_str), Some(want_u.as_str()));
        app.handle_key(key('y'));
        assert_eq!(app.clipboard_text().last().map(String::as_str), Some(want_path.as_str()));
        app.handle_key(key('Y'));
        assert_eq!(app.clipboard_text().last().map(String::as_str), Some("btop"));
    }

    #[test]
    fn missing_command_toasts_and_copies_nothing() {
        let mut app = app_with_full_cache();
        let (lkey, lname) = {
            let p = app.packages.iter().find(|p| p.source == "loose" && p.commands.upgrade.is_none()).unwrap().clone();
            (p.key(), p.name.clone())
        };
        app.selected = Some(lkey);
        app.handle_key(key('u'));
        assert!(app.clipboard_text().is_empty());
        assert_eq!(app.toast.as_ref().map(|t| t.0.clone()), Some(format!("no upgrade command for {lname} (loose)")));
    }

    #[test]
    fn toast_expires_after_three_seconds() {
        let mut app = app_with_full_cache();
        app.toast("hi");
        let at = app.toast.as_ref().unwrap().1;
        app.tick(at + Duration::from_secs(2));
        assert!(app.toast.is_some());
        app.tick(at + Duration::from_secs(3));
        assert!(app.toast.is_none());
    }

    #[test]
    fn clipboard_failure_is_reported_not_fatal() {
        struct Failing;
        impl Clipboard for Failing {
            fn copy(&mut self, _t: &str) -> Result<(), String> { Err("no display".into()) }
            fn name(&self) -> &'static str { "failing" }
        }
        let mut app = App::new(Box::new(Failing), State::default(), PathBuf::from("/bin/true"), None);
        let env: Envelope = serde_json::from_str(&fixture("envelope-full.json")).unwrap();
        app.load_cache(env);
        app.handle_key(key('Y'));
        assert!(app.toast.as_ref().unwrap().0.starts_with("clipboard failing failed: no display"));
        assert!(app.clipboard_text().is_empty());
    }

    // ----- duplicates (SPEC-tui §4 item 7, §6 dups view; review F11) -----

    fn dups_object() -> serde_json::Value {
        serde_json::json!({
            "path": ["/lo", "/ca"],
            "complete": false,
            "groups": [
                {"command": "zoxide", "runs": "/lo/zoxide", "copies": [
                    {"path": "/lo/zoxide", "also_via": [], "state": "runs", "path_index": 0,
                     "source": "loose", "instance_id": "/lo/zoxide", "name": "zoxide", "version": null},
                    {"path": "/ca/zoxide", "also_via": [], "state": "shadowed", "path_index": 1,
                     "source": "cargo", "instance_id": "zoxide", "name": "zoxide", "version": "0.9.9"},
                    {"path": "/off/zoxide", "also_via": [], "state": "off-path", "path_index": null,
                     "source": null, "instance_id": null, "name": "zoxide", "version": "0.9.8"}
                ]}
            ]
        })
    }

    fn app_with_dups() -> App {
        let mut app = app_with_full_cache();
        let loose_pk: Package = serde_json::from_value(serde_json::json!({
            "name": "zoxide", "source": "loose", "path": "/lo/zoxide", "commands": {"remove": "rm -- /lo/zoxide"},
            "instance_id": "/lo/zoxide",
        })).unwrap();
        let cargo_pk: Package = serde_json::from_value(serde_json::json!({
            "name": "zoxide", "source": "cargo", "commands": {"remove": "cargo uninstall zoxide"},
            "instance_id": "zoxide",
        })).unwrap();
        app.packages.push(loose_pk);
        app.packages.push(cargo_pk);
        app.duplicates = Some(serde_json::from_value(dups_object()).unwrap());
        app
    }

    #[test]
    fn end_carries_duplicates_and_replaces_cached_object() {
        let mut app = app_with_full_cache();
        assert!(app.duplicates.is_none(), "no object in the fixture means not computed");
        app.apply_event(Event::Start { sources: vec![], run_id: None });
        let dups: Duplicates = serde_json::from_value(dups_object()).unwrap();
        app.apply_event(Event::End { exit: 0, duplicates: None });
        assert!(app.duplicates.is_none(), "an end without the object leaves not-computed");
        app.apply_event(Event::End { exit: 0, duplicates: Some(dups) });
        assert!(app.duplicates.is_some());
    }

    #[test]
    fn failed_run_keeps_cached_duplicates() {
        let mut app = app_with_dups();
        app.apply_event(Event::Start { sources: vec![], run_id: None });
        app.apply_event(Event::Failed { code: 1, stderr: "boom".into() });
        assert!(app.duplicates.is_some(), "the cached object stays (SPEC-tui §4 item 7)");
    }

    #[test]
    fn dups_view_lists_copies_grouped_by_command() {
        let mut app = app_with_dups();
        app.handle_key(key('D'));
        assert_eq!(app.view, View::Dups);
        assert_eq!(app.view_label(), "dups · 1 commands · incomplete");
        let rows = app.dup_rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].command, Some("zoxide"));
        assert_eq!(rows[1].command, None, "command printed on the first row only");
        assert_eq!(rows[0].copy.state, "runs");
        assert_eq!(rows[1].copy.state, "shadowed");
        assert_eq!(rows[2].copy.state, "off-path");
    }

    #[test]
    fn dups_empty_states_per_spec() {
        let mut app = app_with_full_cache();
        app.handle_key(key('D'));
        assert!(app.duplicates.is_none());
        assert_eq!(app.dups_empty_message(), Some("Duplicate data arrives when the live run finishes."));
        app.duplicates = Some(Duplicates { path: vec![], complete: true, groups: vec![] });
        assert_eq!(app.dups_empty_message(), Some("No command is installed more than once."));
        let app2 = app_with_dups();
        assert_eq!(app2.dups_empty_message(), None);
    }

    #[test]
    fn dups_copy_actions_act_on_the_copys_own_package() {
        let mut app = app_with_dups();
        app.handle_key(key('D'));
        app.handle_key(key('j'));
        app.handle_key(key('x'));
        assert_eq!(app.clipboard_text(), vec!["cargo uninstall zoxide".to_string()]);
        app.handle_key(key('g'));
        app.handle_key(key('x'));
        assert_eq!(app.clipboard_text(), vec!["cargo uninstall zoxide".to_string(), "rm -- /lo/zoxide".to_string()]);
    }

    #[test]
    fn dups_unowned_copy_toasts_instead_of_copying() {
        let mut app = app_with_dups();
        app.handle_key(key('D'));
        // the off-path copy has no source; move to it and press x
        app.handle_key(key('G'));
        app.handle_key(key('x'));
        assert!(app.copied_log.is_empty());
        assert!(app.toast.as_ref().unwrap().0.contains("no package owns this copy"));
    }

    #[test]
    fn dup_keys_mark_table_rows() {
        let app = app_with_dups();
        let keys = app.dup_keys();
        assert!(keys.contains(&("loose".to_string(), "/lo/zoxide".to_string())));
        assert!(keys.contains(&("cargo".to_string(), "zoxide".to_string())));
    }

    #[test]
    fn dups_filter_matches_command_names() {
        let mut app = app_with_dups();
        app.filter = "fzf".to_string();
        assert_eq!(app.dup_rows().len(), 0);
        app.filter = "zox".to_string();
        assert_eq!(app.dup_rows().len(), 3);
    }

    // helpers ---------------------------------------------------------------
}