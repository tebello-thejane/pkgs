//! Drawing. One pass per frame over the app state; the only state written back is what
//! the frame decided (scroll offset, page height, mouse hit regions).

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use unicode_width::UnicodeWidthChar;

use crate::app::{
    App, ChangeKind, DiffState, Focus, Item, Live, Overlay, SrcState, ToastKind, View,
};
use crate::cli::VERSION;
use crate::fuzzy::{Field, RowHit};
use crate::model::{DupCopy, DupGroup, Package, flat_value};
use crate::pkgs::Observation;
use crate::sort::SortKey;
use crate::text::{plural, tilde, truncate_left, truncate_right, width};
use crate::theme::{Glyphs, Theme};
use crate::timefmt::{absolute, absolute_short, recency, relative};

/// Below this size the sidebar and details pane collapse (SPEC-tui §5).
pub const MIN_WIDTH: u16 = 80;
pub const MIN_HEIGHT: u16 = 24;
/// From this width the details pane docks on the right instead of the bottom.
const WIDE: u16 = 150;
const SIDEBAR_WIDTH: u16 = 24;
const GAP: usize = 2;

pub struct Ui {
    pub theme: Theme,
    pub glyphs: Glyphs,
}

/// Characters with their styles, cut and padded to a cell width at the end.
#[derive(Default)]
struct Cell {
    chars: Vec<(char, Style)>,
}

impl Cell {
    fn plain(text: &str, style: Style) -> Cell {
        let mut c = Cell::default();
        c.push(text, style);
        c
    }

    fn push(&mut self, text: &str, style: Style) {
        self.chars.extend(text.chars().map(|ch| (ch, style)));
    }

    /// Push `text`, giving the characters at `positions` the highlight style.
    fn push_marked(&mut self, text: &str, positions: &[usize], base: Style, mark: Style) {
        for (i, ch) in text.chars().enumerate() {
            let style = if positions.contains(&i) {
                base.patch(mark)
            } else {
                base
            };
            self.chars.push((ch, style));
        }
    }

    /// Width as the terminal draws it. Measured on the whole string, not summed per
    /// character: a variation selector widens the character before it (`❤` + VS16 is two
    /// cells), which a per-character sum cannot see.
    fn width(&self) -> usize {
        width(&self.chars.iter().map(|(c, _)| *c).collect::<String>())
    }

    /// Spans exactly `w` cells wide: cut on the right with an ellipsis, padded with spaces.
    fn spans(mut self, w: usize, ellipsis: &str, pad: Style) -> Vec<Span<'static>> {
        if self.width() > w {
            let room = w.saturating_sub(width(ellipsis));
            let mut prefix = String::new();
            let mut keep = 0;
            for (ch, _) in &self.chars {
                prefix.push(*ch);
                if width(&prefix) > room {
                    break;
                }
                keep += 1;
            }
            // Never leave a base character without the mark that follows it.
            while keep > 0 && keep < self.chars.len() && self.chars[keep].0.width() == Some(0) {
                keep -= 1;
            }
            self.chars.truncate(keep);
            if w >= width(ellipsis) {
                self.push(ellipsis, pad);
            }
        }
        let used = self.width();
        let mut out: Vec<Span<'static>> = Vec::new();
        let mut run = String::new();
        let mut run_style: Option<Style> = None;
        for (ch, style) in self.chars {
            if run_style != Some(style) {
                if let Some(s) = run_style {
                    out.push(Span::styled(std::mem::take(&mut run), s));
                }
                run_style = Some(style);
            }
            run.push(ch);
        }
        if let Some(s) = run_style {
            out.push(Span::styled(run, s));
        }
        if used < w {
            out.push(Span::styled(" ".repeat(w - used), pad));
        }
        out
    }
}

fn gap() -> Span<'static> {
    Span::raw(" ".repeat(GAP))
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

/// Column widths of the package table for the current frame.
struct Columns {
    name: usize,
    version: usize,
    source: usize,
    when: usize,
    path: usize,
}

impl Ui {
    pub fn new(theme: Theme, glyphs: Glyphs) -> Ui {
        Ui { theme, glyphs }
    }

    fn panel(&self, title: Line<'static>, focused: bool) -> Block<'static> {
        Block::bordered()
            .border_set(self.glyphs.border)
            .border_style(if focused {
                self.theme.border_focus()
            } else {
                self.theme.border()
            })
            .title(title)
    }

    fn title(&self, text: &str, focused: bool) -> Line<'static> {
        let style = if focused {
            self.theme.accent().patch(self.theme.bold())
        } else {
            self.theme.bold()
        };
        Line::from(vec![Span::styled(format!(" {text} "), style)])
    }

    fn keycap(&self, key: &str) -> Span<'static> {
        Span::styled(format!(" {key} "), self.theme.key())
    }

    pub fn render(&self, frame: &mut Frame, app: &mut App) {
        let area = frame.area();
        app.hit = Default::default();
        if area.width < 20 || area.height < 5 {
            frame.render_widget(Paragraph::new("pkgs-tui: terminal too small"), area);
            return;
        }
        if app.missing {
            self.missing(frame, app, area);
            return;
        }
        let compact = area.width < MIN_WIDTH || area.height < MIN_HEIGHT;
        app.compact = compact;
        if compact && app.focus == Focus::Sidebar {
            // The terminal shrank under a focused list that is no longer drawn.
            app.focus = Focus::Table;
        }
        let [header, filter, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .areas(area);

        self.header(frame, app, header);
        self.filter(frame, app, filter);

        let (side, main) = if app.state.sidebar && !compact {
            let [s, m] =
                Layout::horizontal([Constraint::Length(SIDEBAR_WIDTH), Constraint::Min(20)])
                    .areas(body);
            (Some(s), m)
        } else {
            (None, body)
        };
        if let Some(side) = side {
            self.sidebar(frame, app, side);
        }
        let (table, details) = if app.state.details && !compact {
            if area.width >= WIDE {
                let w = (main.width * 2 / 5).clamp(48, 72);
                let [t, d] =
                    Layout::horizontal([Constraint::Min(40), Constraint::Length(w)]).areas(main);
                (t, Some(d))
            } else {
                // Ten lines inside: the facts, the three commands and a duplicates block.
                // The table keeps at least nine lines of its own.
                let h = 12.min(main.height.saturating_sub(9));
                let [t, d] =
                    Layout::vertical([Constraint::Min(5), Constraint::Length(h)]).areas(main);
                (t, Some(d))
            }
        } else {
            (main, None)
        };
        self.table(frame, app, table);
        if let Some(details) = details {
            self.details(frame, app, details, area.width >= WIDE);
        }
        self.footer(frame, app, footer, compact);

        match app.overlay {
            Overlay::Help => self.help(frame, app, area),
            Overlay::ConfirmSnapshot => self.confirm(frame, app, area),
            Overlay::None => {}
        }
    }

    // ------------------------------------------------------------------ header

    fn freshness(&self, app: &App) -> Vec<Span<'static>> {
        let t = &self.theme;
        let g = &self.glyphs;
        let age = |app: &App| -> Option<String> {
            let ts = app.data_ts?;
            let rel = relative(app.now, ts);
            Some(if app.data_from_cache {
                format!("cached {rel}")
            } else {
                format!("from {rel}")
            })
        };
        let mut spans = Vec::new();
        match app.live {
            Live::Running => {
                let (done, total) = app.progress();
                spans.push(Span::styled(g.spin(app.mono_ms).to_string(), t.accent()));
                let what = if total == 0 {
                    " refreshing".to_string()
                } else {
                    format!(" refreshing {done}/{total}")
                };
                spans.push(Span::styled(what, t.accent()));
                if let Some(a) = age(app) {
                    spans.push(Span::styled(format!(" {} ", g.dot), t.muted()));
                    spans.push(Span::styled(a, t.warn()));
                }
            }
            Live::Done => {
                spans.push(Span::styled(format!("{} live", g.live), t.ok()));
                if let Some(hm) = app.data_stamp.as_deref().and_then(|s| s.get(11..16)) {
                    spans.push(Span::styled(format!(" {hm}"), t.muted()));
                }
            }
            Live::Failed => {
                spans.push(Span::styled(format!("{} pkgs failed", g.error), t.err()));
                if let Some(a) = age(app) {
                    spans.push(Span::styled(format!(" {} ", g.dot), t.muted()));
                    spans.push(Span::styled(a, t.warn()));
                }
            }
            Live::Idle => {}
        }
        spans
    }

    fn header(&self, frame: &mut Frame, app: &mut App, area: Rect) {
        let t = &self.theme;
        let buf = frame.buffer_mut();
        let mut x = area.x + 1;
        let brand = Span::styled("pkgs", t.header());
        buf.set_span(x, area.y, &brand, area.width);
        x += 6;

        let count = |n: Option<usize>| n.map(|n| format!(" {n}")).unwrap_or_default();
        let tabs = [
            (View::All, "All".to_string(), count(Some(app.counts.all))),
            (
                View::Recent,
                format!("Recent {}", app.state.recent_window.as_str()),
                count(Some(app.counts.recent)),
            ),
            (View::Diff, "Diff".to_string(), count(app.counts.diff)),
            (View::Dups, "Dups".to_string(), count(app.counts.dups)),
        ];
        let right = Line::from(self.freshness(app));
        let right_w = right.width() as u16;
        let limit = area.right().saturating_sub(right_w + 2);
        for (view, label, n) in tabs {
            let active = view == app.view;
            let w = (label.chars().count() + n.chars().count() + 2) as u16;
            if x + w > limit {
                break;
            }
            let (label_style, count_style) = if active {
                (t.chip(), t.chip())
            } else {
                (t.text(), t.muted())
            };
            let line = Line::from(vec![
                Span::styled(format!(" {label}"), label_style),
                Span::styled(format!("{n} "), count_style),
            ]);
            buf.set_line(x, area.y, &line, w);
            app.hit.tabs.push((Rect::new(x, area.y, w, 1), view));
            x += w + 1;
        }
        if right_w + 2 <= area.width {
            buf.set_line(area.right() - right_w - 1, area.y, &right, right_w);
        }
    }

    fn filter(&self, frame: &mut Frame, app: &App, area: Rect) {
        let t = &self.theme;
        let focused = app.focus == Focus::Filter;
        let prompt_style = if focused {
            t.accent().patch(t.bold())
        } else {
            t.muted()
        };
        let mut spans = vec![Span::styled(" / ", prompt_style)];
        if app.filter.is_empty() && !focused {
            spans.push(Span::styled("filter by name or command", t.muted()));
        } else {
            spans.push(Span::styled(app.filter.clone(), t.bold()));
        }
        let shown = app.visible.len();
        let unit = if app.view == View::Dups {
            "copies"
        } else {
            "packages"
        };
        let right = if app.filter.is_empty() {
            format!("{shown} {unit}")
        } else {
            format!("{shown} of {} {unit}", app.view_total)
        };
        let right_w = width(&right) as u16;
        let buf = frame.buffer_mut();
        buf.set_line(
            area.x,
            area.y,
            &Line::from(spans),
            area.width.saturating_sub(right_w + 2),
        );
        if right_w + 2 < area.width {
            buf.set_string(area.right() - right_w - 1, area.y, &right, t.muted());
        }
        if focused {
            let x = area.x + 3 + width(&app.filter) as u16;
            frame.set_cursor_position((x.min(area.right().saturating_sub(1)), area.y));
        }
    }

    // ----------------------------------------------------------------- sidebar

    fn sidebar(&self, frame: &mut Frame, app: &mut App, area: Rect) {
        let t = &self.theme;
        let g = &self.glyphs;
        let focused = app.focus == Focus::Sidebar;
        let block = self.panel(self.title("Sources", focused), focused);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let buf = frame.buffer_mut();
        let w = inner.width as usize;
        let rows = app.sources.len().min(inner.height as usize);
        app.hit.sidebar = Rect::new(inner.x, inner.y, inner.width, rows as u16);

        for (i, s) in app.sources.iter().take(rows).enumerate() {
            let y = inner.y + i as u16;
            let hint = match i {
                0..=8 => (i + 1).to_string(),
                9 => "0".to_string(),
                _ => " ".to_string(),
            };
            let (check, check_style) = if s.checked {
                (g.checked, t.source(&s.id))
            } else {
                (g.unchecked, t.muted())
            };
            let (count, count_style, state, state_style) = match &s.state {
                SrcState::Unavailable => (g.none.to_string(), t.muted(), " ", t.muted()),
                SrcState::Disabled => ("off".to_string(), t.muted(), " ", t.muted()),
                SrcState::Pending => (
                    app.source_count(&s.id).to_string(),
                    t.stale(),
                    g.spin(app.mono_ms),
                    t.accent(),
                ),
                SrcState::Stale => (
                    app.source_count(&s.id).to_string(),
                    t.stale(),
                    " ",
                    t.muted(),
                ),
                SrcState::Error(_) => (
                    app.source_count(&s.id).to_string(),
                    t.stale(),
                    g.error,
                    t.err(),
                ),
                SrcState::Done => (
                    app.source_count(&s.id).to_string(),
                    t.text(),
                    g.done,
                    t.ok(),
                ),
            };
            let name_style = if s.checked { t.text() } else { t.muted() };
            let fixed = 1 + 1 + width(&hint) + 1 + width(check) + 1 + 1 + width(state) + 1;
            let room = w.saturating_sub(fixed);
            let count_w = width(&count).min(room);
            let id_w = room.saturating_sub(count_w + 1);
            let mut spans = vec![
                Span::raw(" "),
                Span::styled(hint, t.muted()),
                Span::raw(" "),
                Span::styled(check, check_style),
                Span::raw(" "),
            ];
            spans.extend(Cell::plain(&s.id, name_style).spans(id_w, g.ellipsis, Style::default()));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(count, count_style));
            spans.push(Span::raw(" "));
            spans.push(Span::styled(state, state_style));
            buf.set_line(inner.x, y, &Line::from(spans), inner.width);
            if i == app.sidebar_sel && focused {
                buf.set_style(Rect::new(inner.x, y, inner.width, 1), t.selected());
            }
        }
    }

    // ------------------------------------------------------------------- table

    fn table_title(&self, app: &App) -> (Line<'static>, Option<Line<'static>>) {
        let t = &self.theme;
        let focused = app.focus == Focus::Table;
        let mut bottom: Option<Line<'static>> = None;
        let text = match app.view {
            View::All => "Packages".to_string(),
            View::Recent => format!(
                "Recent {} {}",
                self.glyphs.dot,
                app.state.recent_window.as_str()
            ),
            View::Diff => match &app.diff {
                DiffState::Loaded(d) => {
                    let mut notes = Vec::new();
                    if !d.unobserved.is_empty() {
                        let ids: Vec<&str> =
                            d.unobserved.iter().map(|u| u.source.as_str()).collect();
                        notes.push(format!("not compared: {}", ids.join(", ")));
                    }
                    if !d.scope_changed.is_empty() {
                        notes.push(format!("scope changed: {}", d.scope_changed.join(", ")));
                    }
                    if d.recollected {
                        notes.push("pkgs collected again for this diff".to_string());
                    }
                    if !notes.is_empty() {
                        bottom = Some(Line::from(Span::styled(
                            format!(" {} ", notes.join(&format!(" {} ", self.glyphs.dot))),
                            t.warn(),
                        )));
                    }
                    match &d.baseline {
                        Some(b) => format!("Diff {} since {b}", self.glyphs.dot),
                        None => "Diff".to_string(),
                    }
                }
                _ => "Diff".to_string(),
            },
            View::Dups => match &app.duplicates {
                Some(d) => {
                    let n = app.counts.dups.unwrap_or(0);
                    let mut s = format!(
                        "Dups {} {}",
                        self.glyphs.dot,
                        plural(n, "command", "commands")
                    );
                    if !d.complete {
                        s.push_str(&format!(" {} incomplete", self.glyphs.dot));
                    }
                    s
                }
                None => "Dups".to_string(),
            },
        };
        (self.title(&text, focused), bottom)
    }

    fn sort_title(&self, app: &App) -> Line<'static> {
        let t = &self.theme;
        let arrow = match app.view_sort() {
            Some(s) => {
                // Installed runs newest first, so its natural direction points down.
                let down = (s.key == SortKey::Installed) != s.reverse;
                if down {
                    self.glyphs.desc
                } else {
                    self.glyphs.asc
                }
            }
            None => self.glyphs.asc,
        };
        Line::from(vec![
            Span::styled(" sort ", t.muted()),
            Span::styled(format!("{} {arrow} ", app.sort_label()), t.accent()),
        ])
        .right_aligned()
    }

    fn table(&self, frame: &mut Frame, app: &mut App, area: Rect) {
        let focused = app.focus != Focus::Sidebar;
        let (title, bottom) = self.table_title(app);
        let mut block = self.panel(title, focused).title_top(self.sort_title(app));
        if let Some(b) = bottom {
            block = block.title_bottom(b);
        }
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.height < 2 || inner.width < 10 {
            return;
        }
        let head = Rect::new(inner.x, inner.y, inner.width, 1);
        let body = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);

        // Keep the selection inside the window.
        let h = body.height as usize;
        app.page = h.max(1);
        let len = app.visible.len();
        if app.sel < app.offset {
            app.offset = app.sel;
        } else if app.sel >= app.offset + h {
            app.offset = app.sel + 1 - h;
        }
        app.offset = app.offset.min(len.saturating_sub(h));

        if len == 0 {
            self.empty(frame, app, body);
            return;
        }
        let scroll = len > h;
        let rows_w = if scroll {
            body.width.saturating_sub(2)
        } else {
            body.width
        };
        app.hit.table = Rect::new(body.x, body.y, rows_w, h.min(len) as u16);

        let buf = frame.buffer_mut();
        match app.view {
            View::Dups => self.dup_rows(buf, app, head, body, rows_w),
            _ => self.package_rows(buf, app, head, body, rows_w),
        }
        if scroll {
            self.scrollbar(buf, body, app.offset, len);
        }
    }

    fn scrollbar(&self, buf: &mut Buffer, body: Rect, offset: usize, len: usize) {
        let h = body.height as usize;
        let thumb = (h * h / len).clamp(1, h);
        let travel = h - thumb;
        let top = if len > h {
            (offset * travel + (len - h) / 2) / (len - h)
        } else {
            0
        };
        let x = body.right() - 1;
        for i in 0..h {
            let (glyph, style) = if i >= top && i < top + thumb {
                (self.glyphs.thumb, self.theme.accent())
            } else {
                (self.glyphs.track, self.theme.border())
            };
            buf.set_string(x, body.y + i as u16, glyph, style);
        }
    }

    fn message(&self, frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
        let h = lines.len() as u16;
        let y = area.y + area.height.saturating_sub(h) / 2;
        let rect = Rect::new(area.x, y, area.width, h.min(area.height));
        frame.render_widget(Paragraph::new(lines).centered(), rect);
    }

    fn empty(&self, frame: &mut Frame, app: &App, area: Rect) {
        let t = &self.theme;
        let g = &self.glyphs;
        let plain = |s: String| Line::from(Span::styled(s, t.text()));
        let muted = |s: String| Line::from(Span::styled(s, t.muted()));
        let busy = |s: &str| {
            Line::from(vec![
                Span::styled(g.spin(app.mono_ms).to_string(), t.accent()),
                Span::styled(format!(" {s}"), t.muted()),
            ])
        };
        let lines: Vec<Line> = if !app.sources.is_empty() && app.sources.iter().all(|s| !s.checked)
        {
            vec![
                plain("Every source is unchecked.".into()),
                muted("Press a to show them all.".into()),
            ]
        } else {
            match app.view {
                View::Diff => match &app.diff {
                    DiffState::NotLoaded | DiffState::Loading => {
                        vec![busy("comparing with the newest snapshot")]
                    }
                    DiffState::NoSnapshot(detail) => {
                        let mut v = vec![plain("No snapshot yet. Press w to write one.".into())];
                        if !detail.is_empty() {
                            v.push(muted(detail.clone()));
                        }
                        v
                    }
                    DiffState::Failed(m) => vec![
                        Line::from(Span::styled(format!("{} diff failed", g.error), t.err())),
                        muted(m.clone()),
                    ],
                    DiffState::Loaded(d) if app.view_total == 0 => vec![plain(match &d.baseline {
                        Some(b) => format!("Nothing changed since {b}."),
                        None => "Nothing changed.".to_string(),
                    })],
                    DiffState::Loaded(_) => {
                        vec![plain(format!("No change matches {}.", quote(&app.filter)))]
                    }
                },
                View::Dups => match &app.duplicates {
                    None if !app.dups_final => {
                        vec![plain(
                            "Duplicate data arrives when the live run finishes.".into(),
                        )]
                    }
                    None => vec![
                        plain("This pkgs reports no duplicate data.".into()),
                        muted("Its output carries no duplicates object.".into()),
                    ],
                    Some(d) if d.groups.is_empty() => {
                        vec![plain("No command is installed more than once.".into())]
                    }
                    Some(_) if app.view_total == 0 => {
                        vec![plain("No duplicate belongs to a checked source.".into())]
                    }
                    Some(_) => vec![plain(format!(
                        "No duplicate matches {}.",
                        quote(&app.filter)
                    ))],
                },
                View::All | View::Recent => {
                    if app.rows.is_empty() && app.live == Live::Running {
                        vec![busy("collecting the inventory")]
                    } else if app.rows.is_empty() {
                        vec![plain("No packages.".into())]
                    } else if app.view_total == 0 && app.view == View::Recent {
                        vec![
                            plain(format!(
                                "Nothing installed in the last {}.",
                                app.state.recent_window.as_str()
                            )),
                            muted("Press N to widen the window.".into()),
                        ]
                    } else {
                        vec![plain(format!("No package matches {}.", quote(&app.filter)))]
                    }
                }
            }
        };
        self.message(frame, area, lines);
    }

    fn columns(&self, app: &App, w: usize) -> Columns {
        let mut name = 4;
        let mut version = 7;
        let mut source = 6;
        let mut change = 6;
        for v in &app.visible {
            let (pkg, extra, chg) = match v.item {
                Item::Pkg(i) => {
                    let row = app.row(i);
                    let marked = app.dup_mark(&row.key).is_some();
                    (&row.pkg, if marked { 2 } else { 0 }, 0)
                }
                Item::Diff(i) => match app.diff_row(i) {
                    Some(r) => (
                        &r.pkg,
                        0,
                        width(&self.change_text(r.kind, r.before.as_deref(), &r.pkg)),
                    ),
                    None => continue,
                },
                Item::Copy { .. } => continue,
            };
            let via = match &v.hit {
                Some(RowHit {
                    field: Field::Bin(b),
                    ..
                }) => pkg.bins.get(*b).map_or(0, |bin| width(bin) + 2),
                _ => 0,
            };
            name = name.max(width(&pkg.name) + extra + via);
            version = version.max(pkg.version.as_deref().map_or(1, width));
            source = source.max(width(&pkg.source));
            change = change.max(chg);
        }
        // Every minimum leaves room for the column title and its sort arrow.
        let name = name.clamp(6, 34);
        let source = source.clamp(8, 10);
        if app.view == View::Diff {
            // The change cell carries both versions, so the version column would repeat
            // it. The name is sure of two fifths of the room (ten columns at least), the
            // change takes what it needs of the remainder, and the name gets back whatever
            // the change leaves. The path gets the rest if that is enough to be useful.
            let room = w.saturating_sub(2 + source + GAP * 2);
            let share = name.min((room * 2 / 5).max(10));
            let when = change.clamp(8, room.saturating_sub(share).max(8));
            let name = name.min(room.saturating_sub(when)).max(6);
            let rest = room.saturating_sub(name + when + GAP);
            return Columns {
                name,
                version: 0,
                source,
                when,
                path: if rest >= 14 { rest } else { 0 },
            };
        }
        let version = version.clamp(9, 16);
        let when = if app.view == View::Recent && w >= 88 {
            24
        } else {
            11
        };
        let fixed = 2 + version + source + when + GAP * 4;
        let avail = w.saturating_sub(fixed);
        if avail >= name + 12 {
            Columns {
                name,
                version,
                source,
                when,
                path: avail - name,
            }
        } else {
            // Too narrow for a useful path: the name takes what is left.
            Columns {
                name: (avail + GAP).max(4),
                version,
                source,
                when,
                path: 0,
            }
        }
    }

    fn change_text(&self, kind: ChangeKind, before: Option<&str>, pkg: &Package) -> String {
        let g = &self.glyphs;
        let version = pkg
            .version
            .as_deref()
            .map(|v| format!(" {v}"))
            .unwrap_or_default();
        match kind {
            ChangeKind::Added => format!("{} added{version}", g.added),
            ChangeKind::Removed => format!("{} removed{version}", g.removed),
            ChangeKind::Changed => format!(
                "{} {} {} {}",
                g.changed,
                before.unwrap_or(g.none),
                g.arrow,
                pkg.version.as_deref().unwrap_or(g.none)
            ),
        }
    }

    fn head_label(&self, app: &App, label: &str, key: Option<SortKey>) -> String {
        match (key, app.view_sort()) {
            (Some(k), Some(s)) if s.key == k => {
                let down = (k == SortKey::Installed) != s.reverse;
                format!(
                    "{label} {}",
                    if down {
                        self.glyphs.desc
                    } else {
                        self.glyphs.asc
                    }
                )
            }
            _ => label.to_string(),
        }
    }

    fn package_rows(&self, buf: &mut Buffer, app: &App, head: Rect, body: Rect, rows_w: u16) {
        let t = &self.theme;
        let g = &self.glyphs;
        let cols = self.columns(app, rows_w as usize);
        let when_label = if app.view == View::Diff {
            "CHANGE"
        } else {
            "INSTALLED"
        };
        let when_key = (app.view != View::Diff).then_some(SortKey::Installed);

        let hs = t.header();
        let mut spans = vec![Span::raw("  ")];
        let head_cell = |text: String, w: usize, spans: &mut Vec<Span<'static>>| {
            spans.extend(Cell::plain(&text, hs).spans(w, g.ellipsis, Style::default()));
            spans.push(gap());
        };
        head_cell(
            self.head_label(app, "NAME", Some(SortKey::Name)),
            cols.name,
            &mut spans,
        );
        if cols.version > 0 {
            head_cell(
                self.head_label(app, "VERSION", Some(SortKey::Version)),
                cols.version,
                &mut spans,
            );
        }
        head_cell(
            self.head_label(app, "SOURCE", Some(SortKey::Source)),
            cols.source,
            &mut spans,
        );
        head_cell(
            self.head_label(app, when_label, when_key),
            cols.when,
            &mut spans,
        );
        if cols.path > 0 {
            head_cell("PATH".to_string(), cols.path, &mut spans);
        }
        buf.set_line(head.x, head.y, &Line::from(spans), rows_w);

        let h = body.height as usize;
        for (line, v) in app.visible.iter().enumerate().skip(app.offset).take(h) {
            let y = body.y + (line - app.offset) as u16;
            let selected = line == app.sel;
            let (pkg, stale, key, ts, diff) = match v.item {
                Item::Pkg(i) => {
                    let r = app.row(i);
                    (&r.pkg, r.stale, &r.key, r.ts, None)
                }
                Item::Diff(i) => match app.diff_row(i) {
                    Some(r) => (&r.pkg, false, &r.key, r.ts, Some(r)),
                    None => continue,
                },
                Item::Copy { .. } => continue,
            };
            let base = if stale {
                t.stale()
            } else if !pkg.requested {
                t.dimmed()
            } else {
                t.text()
            };
            let quiet = stale || !pkg.requested;

            let mut spans: Vec<Span<'static>> = Vec::new();
            spans.push(if selected {
                Span::styled(format!("{} ", g.cursor), t.accent())
            } else {
                Span::raw("  ")
            });

            // NAME, with the matched characters, the duplicate marker and the matching bin.
            let mut name = Cell::default();
            let name_style = if quiet { base } else { base.patch(t.bold()) };
            match &v.hit {
                Some(hit) if hit.field == Field::Name => {
                    name.push_marked(&pkg.name, &hit.positions, name_style, t.matched());
                }
                _ => name.push(&pkg.name, name_style),
            }
            if diff.is_none() {
                match app.dup_mark(key) {
                    Some(true) => name.push(&format!(" {}", g.dup_hidden), t.warn()),
                    Some(false) => name.push(&format!(" {}", g.dup_runs), t.accent()),
                    None => {}
                }
            }
            if let Some(RowHit {
                field: Field::Bin(b),
                positions,
                ..
            }) = &v.hit
                && let Some(bin) = pkg.bins.get(*b)
            {
                name.push("  ", base);
                name.push_marked(bin, positions, t.muted(), t.matched());
            }
            spans.extend(name.spans(cols.name, g.ellipsis, base));
            spans.push(gap());

            if cols.version > 0 {
                let version = pkg.version.as_deref().unwrap_or(g.none);
                spans.extend(Cell::plain(version, base).spans(cols.version, g.ellipsis, base));
                spans.push(gap());
            }

            let source_style = if quiet { base } else { t.source(&pkg.source) };
            spans.extend(Cell::plain(&pkg.source, source_style).spans(
                cols.source,
                g.ellipsis,
                base,
            ));
            spans.push(gap());

            let when = match diff {
                Some(r) => {
                    let style = match r.kind {
                        ChangeKind::Added => t.ok(),
                        ChangeKind::Removed => t.err(),
                        ChangeKind::Changed => t.warn(),
                    };
                    Cell::plain(&self.change_text(r.kind, r.before.as_deref(), pkg), style)
                }
                None => match ts {
                    Some(ts) => {
                        let style = if quiet {
                            base
                        } else {
                            t.recency(recency(app.now, ts))
                        };
                        let mut c = Cell::plain(&relative(app.now, ts), style);
                        if cols.when >= 22 {
                            let pad = 8usize.saturating_sub(c.width());
                            c.push(&" ".repeat(pad + 1), base);
                            let abs = pkg.installed_at.as_deref().and_then(absolute_short);
                            c.push(&abs.unwrap_or_default(), t.muted());
                        }
                        c
                    }
                    None => Cell::plain(g.none, t.muted()),
                },
            };
            spans.extend(when.spans(cols.when, g.ellipsis, base));

            if cols.path > 0 {
                spans.push(gap());
                let path = match &pkg.path {
                    Some(p) => truncate_left(&tilde(p, &app.opts.home), cols.path, g.ellipsis),
                    None => g.none.to_string(),
                };
                let style = if quiet { base } else { t.muted() };
                spans.extend(Cell::plain(&path, style).spans(cols.path, g.ellipsis, base));
            }
            buf.set_line(body.x, y, &Line::from(spans), rows_w);
            if selected {
                let style = if app.focus == Focus::Sidebar {
                    t.selected_unfocused()
                } else {
                    t.selected()
                };
                buf.set_style(Rect::new(body.x, y, rows_w, 1), style);
            }
        }
    }

    fn state_style(&self, copy: &DupCopy) -> Style {
        match copy.state.as_str() {
            "runs" => self.theme.ok(),
            "shadowed" => self.theme.warn(),
            _ => self.theme.muted(),
        }
    }

    fn dup_rows(&self, buf: &mut Buffer, app: &App, head: Rect, body: Rect, rows_w: u16) {
        let t = &self.theme;
        let g = &self.glyphs;
        let mut command = 7;
        let mut source = 6;
        let mut version = 7;
        for v in &app.visible {
            if let Item::Copy { group, copy } = v.item
                && let Some((grp, c)) = app.copy_at(group, copy)
            {
                command = command.max(width(&grp.command));
                source = source.max(c.source.as_deref().map_or(1, width));
                version = version.max(c.version.as_deref().map_or(1, width));
            }
        }
        let command = command.min(28);
        let version = version.min(16);
        let source = source.min(10);
        let state = 10;
        let fixed = 2 + command + state + source + version + GAP * 4;
        let path_w = (rows_w as usize).saturating_sub(fixed);

        let hs = t.header();
        let mut spans = vec![Span::raw("  ")];
        for (label, w) in [
            ("COMMAND", command),
            ("STATE", state),
            ("SOURCE", source),
            ("VERSION", version),
        ] {
            spans.extend(Cell::plain(label, hs).spans(w, g.ellipsis, Style::default()));
            spans.push(gap());
        }
        if path_w >= 4 {
            spans.extend(Cell::plain("PATH", hs).spans(path_w, g.ellipsis, Style::default()));
        }
        buf.set_line(head.x, head.y, &Line::from(spans), rows_w);

        let h = body.height as usize;
        for (line, v) in app.visible.iter().enumerate().skip(app.offset).take(h) {
            let Item::Copy { group, copy } = v.item else {
                continue;
            };
            let Some((grp, c)) = app.copy_at(group, copy) else {
                continue;
            };
            let y = body.y + (line - app.offset) as u16;
            let selected = line == app.sel;
            let mut spans: Vec<Span<'static>> = Vec::new();
            spans.push(if selected {
                Span::styled(format!("{} ", g.cursor), t.accent())
            } else {
                Span::raw("  ")
            });
            // The command is printed on a group's first row, and on the first row of the
            // window so a group cut by scrolling still has its name.
            let mut cmd = Cell::default();
            if copy == 0 || line == app.offset {
                let style = if copy == 0 { t.bold() } else { t.muted() };
                match &v.hit {
                    Some(hit) => cmd.push_marked(&grp.command, &hit.positions, style, t.matched()),
                    None => cmd.push(&grp.command, style),
                }
            }
            spans.extend(cmd.spans(command, g.ellipsis, Style::default()));
            spans.push(gap());
            let mark = if c.runs() { g.dup_runs } else { g.dup_hidden };
            spans.extend(
                Cell::plain(&format!("{mark} {}", c.state), self.state_style(c)).spans(
                    state,
                    g.ellipsis,
                    Style::default(),
                ),
            );
            spans.push(gap());
            let (src, src_style) = match &c.source {
                Some(s) => (s.as_str(), t.source(s)),
                None => (g.none, t.muted()),
            };
            spans.extend(Cell::plain(src, src_style).spans(source, g.ellipsis, Style::default()));
            spans.push(gap());
            spans.extend(
                Cell::plain(c.version.as_deref().unwrap_or(g.none), t.text()).spans(
                    version,
                    g.ellipsis,
                    Style::default(),
                ),
            );
            if path_w >= 4 {
                spans.push(gap());
                let path = truncate_left(&tilde(&c.path, &app.opts.home), path_w, g.ellipsis);
                spans.extend(Cell::plain(&path, t.muted()).spans(
                    path_w,
                    g.ellipsis,
                    Style::default(),
                ));
            }
            buf.set_line(body.x, y, &Line::from(spans), rows_w);
            if selected {
                let style = if app.focus == Focus::Sidebar {
                    t.selected_unfocused()
                } else {
                    t.selected()
                };
                buf.set_style(Rect::new(body.x, y, rows_w, 1), style);
            }
        }
    }

    // ----------------------------------------------------------------- details

    fn field(&self, label: &str, value: Vec<Span<'static>>) -> Line<'static> {
        let mut spans = vec![Span::styled(format!(" {label:<12}"), self.theme.muted())];
        spans.extend(value);
        Line::from(spans)
    }

    fn command_line(&self, key: &str, label: &str, command: Option<&str>) -> Line<'static> {
        let t = &self.theme;
        let mut spans = vec![
            Span::raw(" "),
            self.keycap(key),
            Span::styled(format!(" {label:<8}"), t.muted()),
        ];
        match command {
            Some(c) => spans.push(Span::styled(c.to_string(), t.text())),
            None => spans.push(Span::styled(self.glyphs.none.to_string(), t.muted())),
        }
        Line::from(spans)
    }

    /// The `duplicates` block for one command: the copy that runs, then one line for
    /// every other copy. Paths are cut on the left to `w` columns, so a copy's state,
    /// which is the point of the block, is never the part that falls off the pane.
    fn dup_lines(&self, app: &App, group: &DupGroup, w: usize) -> Vec<Line<'static>> {
        let t = &self.theme;
        let g = &self.glyphs;
        let home = &app.opts.home;
        let src = |c: &DupCopy| c.source.clone().unwrap_or_else(|| g.none.to_string());
        let fit = |path: &str, taken: usize| {
            truncate_left(
                &tilde(path, home),
                w.saturating_sub(taken).max(8),
                g.ellipsis,
            )
        };
        let mut lines = Vec::new();
        let mut head = vec![
            Span::styled(format!(" {} ", g.dup_hidden), t.warn()),
            Span::styled(group.command.clone(), t.bold()),
        ];
        match group.copies.iter().find(|c| c.runs()) {
            Some(c) => {
                let tail = format!(" ({})", src(c));
                let taken = 3 + width(&group.command) + 6 + width(&tail);
                head.push(Span::styled(" runs ", t.muted()));
                head.push(Span::styled(fit(&c.path, taken), t.text()));
                head.push(Span::styled(tail, t.muted()));
            }
            None => head.push(Span::styled(" has no copy on PATH", t.text())),
        }
        lines.push(Line::from(head));
        for c in group.copies.iter().filter(|c| !c.runs()) {
            let version = c
                .version
                .as_deref()
                .map(|v| format!(" {v}"))
                .unwrap_or_default();
            let lead = format!("   also {}{version} ", src(c));
            let tail = format!(", {}", c.state);
            let taken = width(&lead) + width(&tail);
            lines.push(Line::from(vec![
                Span::styled(lead, t.muted()),
                Span::styled(fit(&c.path, taken), t.text()),
                Span::styled(tail, self.state_style(c)),
            ]));
        }
        lines
    }

    fn package_lines(
        &self,
        app: &App,
        pkg: &Package,
        extra_lines: Vec<Line<'static>>,
        tall: bool,
        w: usize,
    ) -> Vec<Line<'static>> {
        let t = &self.theme;
        let g = &self.glyphs;
        let home = &app.opts.home;
        let sep = || Span::styled(format!(" {} ", g.dot), t.muted());

        let mut head = vec![
            Span::raw(" "),
            Span::styled(pkg.name.clone(), t.bold()),
            Span::raw(" "),
            Span::styled(
                pkg.version.clone().unwrap_or_else(|| g.none.to_string()),
                t.accent(),
            ),
            sep(),
            Span::styled(pkg.source.clone(), t.source(&pkg.source)),
        ];
        if let Some(scope) = &pkg.scope {
            head.push(sep());
            head.push(Span::styled(scope.clone(), t.text()));
        }
        head.push(sep());
        head.push(if pkg.requested {
            Span::styled("requested", t.text())
        } else {
            Span::styled("dependency", t.muted())
        });
        // `instance_id` is shown when it says something the name and the path do not.
        let id = pkg
            .instance_id
            .as_deref()
            .filter(|id| *id != pkg.name && Some(*id) != pkg.path.as_deref());
        if let (Some(id), false) = (id, tall) {
            head.push(Span::styled(format!("   id {id}"), t.muted()));
        }
        let mut lines = vec![Line::from(head)];
        lines.extend(extra_lines);

        let installed = match &pkg.installed_at {
            Some(iso) => {
                let mut v = vec![Span::styled(
                    absolute(iso).unwrap_or_else(|| iso.clone()),
                    t.text(),
                )];
                if let Some(ts) = crate::timefmt::parse_ts(iso) {
                    v.push(sep());
                    v.push(Span::styled(
                        relative(app.now, ts),
                        t.recency(recency(app.now, ts)),
                    ));
                }
                v
            }
            None => vec![Span::styled("unknown", t.muted())],
        };
        // The bottom dock has nine lines, so related facts share one. The right dock is
        // tall and narrow, so every fact gets its own line.
        let mut installed = installed;
        let basis = pkg
            .installed_at_basis
            .as_deref()
            .filter(|b| *b != "unknown")
            .map(|basis| match basis.split_once(':') {
                Some((kind, path)) => format!("{kind}:{}", tilde(path, home)),
                None => basis.to_string(),
            });
        match basis {
            Some(b) if tall => {
                lines.push(self.field("installed", installed));
                lines.push(self.field("basis", vec![Span::styled(b, t.muted())]));
            }
            Some(b) => {
                installed.push(Span::styled(format!("  ({b})"), t.muted()));
                lines.push(self.field("installed", installed));
            }
            None => lines.push(self.field("installed", installed)),
        }

        let path = match &pkg.path {
            Some(p) => Span::styled(tilde(p, home), t.text()),
            None => Span::styled(g.none.to_string(), t.muted()),
        };
        lines.push(self.field("path", vec![path]));
        if let (Some(id), true) = (id, tall) {
            lines.push(self.field("id", vec![Span::styled(id.to_string(), t.text())]));
        }
        let bins = (!pkg.bins.is_empty()).then(|| Span::styled(pkg.bins.join(", "), t.text()));
        let origin = pkg
            .origin
            .as_ref()
            .map(|o| Span::styled(o.clone(), t.text()));
        match (bins, origin) {
            (Some(b), Some(o)) if !tall => {
                lines.push(self.field("bins", vec![b, Span::styled("   origin ", t.muted()), o]))
            }
            (b, o) => {
                if let Some(b) = b {
                    lines.push(self.field("bins", vec![b]));
                }
                if let Some(o) = o {
                    lines.push(self.field("origin", vec![o]));
                }
            }
        }

        if tall {
            lines.push(Line::default());
        }
        lines.push(self.command_line("x", "remove", pkg.commands.remove.as_deref()));
        lines.push(self.command_line("u", "upgrade", pkg.commands.upgrade.as_deref()));
        lines.push(self.command_line("i", "info", pkg.commands.info.as_deref()));
        if tall {
            lines.push(Line::default());
        }

        if let (Some(dups), Some(_)) = (&app.duplicates, app.dup_mark(&pkg.key())) {
            let key = pkg.key();
            let before = lines.len();
            for group in &dups.groups {
                if group
                    .copies
                    .iter()
                    .any(|c| c.owner().as_ref() == Some(&key))
                {
                    lines.extend(self.dup_lines(app, group, w));
                }
            }
            if tall && lines.len() > before {
                lines.push(Line::default());
            }
        }

        if tall {
            for (k, val) in &pkg.extra {
                let value = tilde(&flat_value(val, g.none), home);
                lines.push(self.field(k, vec![Span::styled(value, t.text())]));
            }
        } else if !pkg.extra.is_empty() {
            let mut v = Vec::new();
            for (i, (k, val)) in pkg.extra.iter().enumerate() {
                if i > 0 {
                    v.push(sep());
                }
                v.push(Span::styled(format!("{k}: "), t.muted()));
                v.push(Span::styled(
                    tilde(&flat_value(val, g.none), home),
                    t.text(),
                ));
            }
            lines.push(self.field("extra", v));
        }
        lines
    }

    fn source_lines(&self, app: &App) -> Vec<Line<'static>> {
        let t = &self.theme;
        let Some(s) = app.sources.get(app.sidebar_sel) else {
            return vec![];
        };
        let label = s.label.clone().unwrap_or_else(|| s.id.clone());
        let mut lines = vec![Line::from(vec![
            Span::raw(" "),
            Span::styled(label, t.bold()),
            Span::styled(format!(" {} ", self.glyphs.dot), t.muted()),
            Span::styled(s.id.clone(), t.source(&s.id)),
        ])];
        let (state, style) = match &s.state {
            SrcState::Stale => ("not confirmed by a live run yet".to_string(), t.warn()),
            SrcState::Pending => ("collecting".to_string(), t.accent()),
            SrcState::Done => ("collected".to_string(), t.ok()),
            SrcState::Error(_) => ("failed".to_string(), t.err()),
            SrcState::Unavailable => ("not installed on this box".to_string(), t.muted()),
            SrcState::Disabled => ("disabled in the pkgs config".to_string(), t.muted()),
        };
        lines.push(self.field("state", vec![Span::styled(state, style)]));
        lines.push(self.field(
            "packages",
            vec![Span::styled(app.source_count(&s.id).to_string(), t.text())],
        ));
        if let Some(ms) = s.duration_ms {
            lines.push(self.field("took", vec![Span::styled(format!("{ms} ms"), t.text())]));
        }
        lines.push(self.field(
            "shown",
            vec![Span::styled(if s.checked { "yes" } else { "no" }, t.text())],
        ));
        if let SrcState::Error(e) = &s.state {
            lines.push(self.field("error", vec![Span::styled(e.clone(), t.err())]));
        }
        lines
    }

    fn details(&self, frame: &mut Frame, app: &App, area: Rect, wrap: bool) {
        let t = &self.theme;
        let block = self.panel(self.title("Details", false), false);
        let w = area.width.saturating_sub(2) as usize;
        let lines: Vec<Line> = if app.focus == Focus::Sidebar {
            self.source_lines(app)
        } else {
            match app.selected().map(|v| v.item) {
                Some(Item::Pkg(i)) => self.package_lines(app, &app.row(i).pkg, vec![], wrap, w),
                Some(Item::Diff(i)) => match app.diff_row(i) {
                    Some(r) => {
                        let style = match r.kind {
                            ChangeKind::Added => t.ok(),
                            ChangeKind::Removed => t.err(),
                            ChangeKind::Changed => t.warn(),
                        };
                        let mut v = vec![Span::styled(
                            self.change_text(r.kind, r.before.as_deref(), &r.pkg),
                            style,
                        )];
                        if let DiffState::Loaded(d) = &app.diff
                            && let Some(b) = &d.baseline
                        {
                            v.push(Span::styled(format!("  since {b}"), t.muted()));
                        }
                        self.package_lines(app, &r.pkg, vec![self.field("change", v)], wrap, w)
                    }
                    None => vec![],
                },
                Some(Item::Copy { group, copy }) => match app.copy_at(group, copy) {
                    Some((grp, c)) => match app.copy_owner(c) {
                        Some(pkg) => self.package_lines(app, pkg, vec![], wrap, w),
                        None => {
                            let mut lines = self.dup_lines(app, grp, w);
                            lines.extend([
                                self.field(
                                    "path",
                                    vec![Span::styled(tilde(&c.path, &app.opts.home), t.text())],
                                ),
                                Line::from(Span::styled(
                                    " No source owns this copy: it is not in the inventory.",
                                    t.muted(),
                                )),
                                Line::from(vec![
                                    Span::raw(" "),
                                    self.keycap("y"),
                                    Span::styled(" copies its path", t.muted()),
                                ]),
                            ]);
                            lines
                        }
                    },
                    None => vec![],
                },
                None => vec![Line::from(Span::styled(" Nothing selected.", t.muted()))],
            }
        };
        let mut p = Paragraph::new(lines).block(block);
        if wrap {
            p = p.wrap(Wrap { trim: false });
        }
        frame.render_widget(p, area);
    }

    // ------------------------------------------------------------------ footer

    fn hints(&self, app: &App) -> Vec<(&'static str, String)> {
        match app.focus {
            Focus::Filter => vec![
                ("enter", "keep".into()),
                ("esc", "clear".into()),
                (
                    if self.glyphs.ascii {
                        "up/down"
                    } else {
                        "↑↓"
                    },
                    "move".into(),
                ),
            ],
            Focus::Sidebar => vec![
                ("space", "toggle".into()),
                ("enter", "only this".into()),
                ("a", "all".into()),
                ("tab", "back".into()),
                ("?", "help".into()),
            ],
            Focus::Table => {
                let mut v: Vec<(&'static str, String)> = vec![
                    ("?", "help".into()),
                    ("/", "filter".into()),
                    ("x", "remove".into()),
                    ("u", "upgrade".into()),
                    ("n", "recent".into()),
                    ("d", "diff".into()),
                ];
                let groups = app.dup_groups();
                if groups > 0 {
                    v.push(("D", format!("dups {groups}")));
                }
                v.push(("s", "sort".into()));
                v.push(("r", "refresh".into()));
                v.push(("q", "quit".into()));
                v
            }
        }
    }

    fn footer(&self, frame: &mut Frame, app: &App, area: Rect, compact: bool) {
        let t = &self.theme;
        let g = &self.glyphs;
        let buf = frame.buffer_mut();
        let left: Line = if let Some(toast) = &app.toast {
            let style = match toast.kind {
                ToastKind::Ok => t.ok(),
                ToastKind::Error => t.err(),
                ToastKind::Info => t.warn(),
            };
            Line::from(Span::styled(format!(" {}", toast.text), style))
        } else if app.snapshot_busy {
            Line::from(vec![
                Span::styled(format!(" {}", g.spin(app.mono_ms)), t.accent()),
                Span::styled(" writing snapshot", t.muted()),
            ])
        } else if let Some(alert) = &app.alert {
            Line::from(Span::styled(format!(" {} {alert}", g.error), t.err()))
        } else if compact {
            Line::default()
        } else {
            let position = if app.visible.is_empty() {
                "0 of 0".to_string()
            } else {
                format!("{} of {}", app.sel + 1, app.visible.len())
            };
            Line::from(vec![
                Span::styled(format!(" {position}"), t.text()),
                Span::styled(
                    format!(
                        " {} sort {} {} {}",
                        g.dot,
                        app.sort_label(),
                        g.dot,
                        app.view.name()
                    ),
                    t.muted(),
                ),
            ])
        };
        let left_w = (left.width() as u16).min(area.width);
        buf.set_line(area.x, area.y, &left, area.width);
        if compact {
            return;
        }
        // Hints fill what is left, most useful first.
        let mut spans: Vec<Span> = Vec::new();
        let mut used = 0u16;
        let room = area.width.saturating_sub(left_w + 3);
        for (key, label) in self.hints(app) {
            let w = (width(key) + 2 + 1 + width(&label) + 2) as u16;
            if used + w > room {
                break;
            }
            spans.push(self.keycap(key));
            spans.push(Span::styled(format!(" {label}  "), t.muted()));
            used += w;
        }
        if used > 0 {
            buf.set_line(area.right() - used, area.y, &Line::from(spans), used);
        }
    }

    // ---------------------------------------------------------------- overlays

    fn help(&self, frame: &mut Frame, app: &App, area: Rect) {
        let t = &self.theme;
        let g = &self.glyphs;
        let head = |s: &str| Line::from(Span::styled(format!(" {s}"), t.header()));
        let row = |keys: &str, what: &str| {
            Line::from(vec![
                Span::styled(format!("  {keys:<11}"), t.accent().patch(t.bold())),
                Span::styled(what.to_string(), t.text()),
            ])
        };
        let (up, down, left) = if g.ascii {
            ("Up", "Down", "Left")
        } else {
            ("↑", "↓", "←")
        };
        let left_col = vec![
            head("Move"),
            row(&format!("j k {down} {up}"), "down, up"),
            row("g G", "first, last"),
            row("PgDn PgUp", "page"),
            row("^d ^u", "half a page"),
            row("Enter", "show or hide details"),
            Line::default(),
            head("Find"),
            row("/", "filter by name or command"),
            row("Esc", "clear filter, back to all"),
            row(&format!("{up} {down}"), "move while typing"),
            row("s  o", "next sort key, reverse it"),
            Line::default(),
            head("Sources"),
            row("1-9 0", "toggle the nth source"),
            row(&format!("Tab {left}"), "focus the list"),
            row("Space", "toggle the focused source"),
            row("Enter", "only the focused source"),
            row("a  S", "all on, hide the list"),
        ];
        let right_col = vec![
            head("Views"),
            row("n  N", "recent, cycle its window"),
            row("d", "diff since newest snapshot"),
            row("Esc", "back to all"),
            row("D", "duplicate commands"),
            row("[ ]", "previous, next view"),
            Line::default(),
            head("Copy to the clipboard"),
            row("x", "remove command"),
            row("u", "upgrade command"),
            row("i", "info command"),
            row("y  Y", "path, name"),
            Line::default(),
            head("Other"),
            row("r", "refresh from pkgs"),
            row("w", "write a snapshot"),
            row("?", "this help"),
            row("q", "quit"),
        ];
        let rows = left_col.len().max(right_col.len()) as u16;
        // Key rows, a blank line, two lines of facts, the border: 23 lines, so the whole
        // overlay fits the 80×24 minimum. On anything shorter the facts keep their two
        // lines and the key rows are what is cut: the clipboard backend must stay visible.
        let rect = centered(area, 84, rows + 5);
        frame.render_widget(Clear, rect);
        let block = self
            .panel(self.title("Keys", true), true)
            .title_bottom(Line::from(Span::styled(" any key closes ", t.muted())).right_aligned());
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        let [cols, _, foot] = Layout::vertical([
            Constraint::Min(0),
            Constraint::Length(1),
            Constraint::Length(2),
        ])
        .areas(inner);
        let [l, r] = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
            .areas(cols);
        frame.render_widget(Paragraph::new(left_col), l);
        frame.render_widget(Paragraph::new(right_col), r);

        let kv = |k: &str, v: String| {
            vec![
                Span::styled(format!(" {k} "), t.muted()),
                Span::styled(v, t.text()),
                Span::raw("  "),
            ]
        };
        let pkgs = app
            .opts
            .pkgs_bin
            .as_deref()
            .map(|p| tilde(p, &app.opts.home))
            .unwrap_or_else(|| g.none.to_string());
        let mut facts = Vec::new();
        facts.extend(kv("clipboard", app.clipboard.name()));
        facts.extend(kv("pkgs", pkgs));
        facts.extend(kv("pkgs-tui", VERSION.to_string()));
        let note = Line::from(Span::styled(
            " The copy keys put a command on the clipboard. Nothing is ever run.",
            t.muted(),
        ));
        frame.render_widget(Paragraph::new(vec![note, Line::from(facts)]), foot);
    }

    fn confirm(&self, frame: &mut Frame, app: &App, area: Rect) {
        let t = &self.theme;
        let what = match app.observation() {
            Observation::Run(id) => vec![
                Line::from(Span::styled(" Saves exactly the rows on screen:", t.text())),
                Line::from(Span::styled(format!(" live run {id}"), t.muted())),
            ],
            Observation::Cached => vec![
                Line::from(Span::styled(" Saves exactly the rows on screen:", t.text())),
                Line::from(Span::styled(" the cached inventory", t.muted())),
            ],
            Observation::Fresh => vec![
                Line::from(Span::styled(
                    " pkgs will collect the inventory again.",
                    t.text(),
                )),
                Line::from(Span::styled(
                    " This pkgs cannot snapshot the rows on screen.",
                    t.warn(),
                )),
            ],
        };
        let mut lines = vec![Line::default()];
        lines.extend(what);
        lines.push(Line::default());
        lines.push(Line::from(vec![
            Span::raw(" "),
            self.keycap("y"),
            Span::styled(" write   ", t.text()),
            self.keycap("n"),
            Span::styled(" cancel", t.text()),
        ]));
        let rect = centered(area, 54, lines.len() as u16 + 3);
        frame.render_widget(Clear, rect);
        let block = self.panel(self.title("Write snapshot? [y/N]", true), true);
        frame.render_widget(Paragraph::new(lines).block(block), rect);
    }

    fn missing(&self, frame: &mut Frame, app: &App, area: Rect) {
        let t = &self.theme;
        let source = install_source(&app.opts.home);
        let lines = vec![
            Line::default(),
            Line::from(Span::styled(
                format!(" {} pkgs not found on PATH.", self.glyphs.error),
                t.err(),
            )),
            Line::default(),
            Line::from(vec![
                Span::styled(" Install:  ", t.muted()),
                Span::styled(format!("ln -s {source} ~/.local/bin/pkgs"), t.text()),
            ]),
            Line::from(vec![
                Span::styled(" Or name it:  ", t.muted()),
                Span::styled("pkgs-tui --pkgs-bin PATH", t.text()),
                Span::styled("  or  ", t.muted()),
                Span::styled("PKGS_BIN=PATH", t.text()),
            ]),
            Line::default(),
            Line::from(vec![
                Span::raw(" "),
                self.keycap("r"),
                Span::styled(" look again   ", t.text()),
                self.keycap("q"),
                Span::styled(" quit", t.text()),
            ]),
        ];
        let w = lines.iter().map(|l| l.width()).max().unwrap_or(40) as u16 + 4;
        let rect = centered(area, w, lines.len() as u16 + 3);
        let block = self.panel(self.title("pkgs-tui", true), true);
        frame.render_widget(Paragraph::new(lines).block(block), rect);
    }
}

fn quote(s: &str) -> String {
    format!("\"{}\"", truncate_right(s, 30, "..."))
}

/// Where pkgs lives in this checkout, for the "not found" hint: the sibling `pkgs/pkgs.py`
/// of the directory this binary was built from.
fn install_source(home: &str) -> String {
    let built_from = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    match built_from.parent() {
        Some(repo) => tilde(&repo.join("pkgs").join("pkgs.py").to_string_lossy(), home),
        None => "pkgs/pkgs.py".to_string(),
    }
}
