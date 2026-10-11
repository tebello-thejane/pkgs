//! Rendering only (SPEC-tui §5, §6). Every function takes `&App` and draws.

use crate::app::{App, DupRow, Focus, Freshness, SourceState, View};
use crate::timefmt::{abbreviate_home, absolute_local, parse_iso, relative, truncate_left};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row as TRow, Table, TableState, Wrap};
use ratatui::Frame;

pub struct Glyphs {
    pub ellipsis: &'static str,
    pub done: &'static str,
    pub error: &'static str,
    pub pending: &'static str,
    pub unavailable: &'static str,
    pub checked: &'static str,
    pub unchecked: &'static str,
    /// Marker suffix on rows that are copies in a duplicate group (SPEC-tui §5).
    pub dup: &'static str,
    pub arrow: &'static str,
}

impl Glyphs {
    pub fn for_ascii(ascii: bool) -> Glyphs {
        if ascii {
            Glyphs { ellipsis: "...", done: "ok", error: "x", pending: ".", unavailable: "-",
                     checked: "[x]", unchecked: "[ ]", dup: "#", arrow: "->" }
        } else {
            Glyphs { ellipsis: "…", done: "✓", error: "✗", pending: "○", unavailable: "–",
                     checked: "[x]", unchecked: "[ ]", dup: "‡", arrow: "→" }
        }
    }
}

const MIN_W: u16 = 80;
const MIN_H: u16 = 24;
const SIDEBAR_W: u16 = 18;
const DETAILS_H: u16 = 10;

fn home() -> std::path::PathBuf {
    dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("/"))
}

pub fn render(app: &App, frame: &mut Frame) {
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }
    let g = Glyphs::for_ascii(app.ascii);
    let big = area.width >= MIN_W && area.height >= MIN_H;
    let show_sidebar = big && app.state.sidebar_visible;
    let show_details = big && app.details_visible;

    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1), Constraint::Min(1), Constraint::Length(1)])
        .split(area);
    render_header(app, frame, outer[0], &g);
    render_filter(app, frame, outer[1]);

    let body = if show_sidebar {
        Layout::default().direction(Direction::Horizontal)
            .constraints([Constraint::Length(SIDEBAR_W), Constraint::Min(10)]).split(outer[2])
    } else {
        Layout::default().direction(Direction::Horizontal).constraints([Constraint::Min(10)]).split(outer[2])
    };
    if show_sidebar {
        render_sidebar(app, frame, body[0], &g);
    }
    let main = body[body.len() - 1];
    let (table_area, details_area) = if show_details && main.height > DETAILS_H + 3 {
        let v = Layout::default().direction(Direction::Vertical)
            .constraints([Constraint::Min(3), Constraint::Length(DETAILS_H)]).split(main);
        (v[0], Some(v[1]))
    } else {
        (main, None)
    };

    match app.view {
        View::Help => render_help(app, frame, main),
        View::Dups => {
            render_dups(app, frame, table_area, &g);
            if let Some(d) = details_area {
                render_details(app, frame, d, &g);
            }
        }
        _ => {
            render_table(app, frame, table_area, &g);
            if let Some(d) = details_area {
                render_details(app, frame, d, &g);
            }
        }
    }
    render_status(app, frame, outer[3], big);
    if let Some(c) = &app.confirm {
        render_confirm(frame, area, &c.prompt);
    }
}

fn freshness_text(app: &App) -> String {
    match app.freshness {
        Freshness::Live => String::new(),
        Freshness::None => "loading".to_string(),
        Freshness::Cached(t) => {
            let age = (app.now - t).num_seconds().max(0) as u64;
            let label = if age < 60 { "just now".to_string() } else if age < 3600 { format!("{}m ago", age / 60) }
                else if age < 86_400 { format!("{}h ago", age / 3600) } else { format!("{}d ago", age / 86_400) };
            format!("cached {label}")
        }
    }
}

/// A stable accent colour per source id, from an 8-colour palette (spec §10:
/// colour must survive 16-colour terminals; meaning never rides on it alone).
fn source_colour(id: &str) -> Color {
    const PALETTE: [Color; 8] = [
        Color::Cyan, Color::Green, Color::Yellow, Color::Magenta,
        Color::LightCyan, Color::LightGreen, Color::LightYellow, Color::LightMagenta,
    ];
    let h: u32 = id.bytes().map(|b| b as u32).sum::<u32>().wrapping_mul(2654435761);
    PALETTE[(h % 8) as usize]
}

/// Age tint for the INSTALLED column: fresh greener, stale dimmer, recent-ish
/// yellow. The text itself carries the meaning; colour only reinforces.
fn age_colour(age_secs: i64) -> Color {
    if age_secs < 3_600 { Color::LightGreen }
    else if age_secs < 86_400 { Color::Green }
    else if age_secs < 30 * 86_400 { Color::Yellow }
    else { Color::DarkGray }
}

fn state_style(state: &str, base: Style) -> Style {
    match state {
        "runs" => base.fg(Color::Green).add_modifier(Modifier::BOLD),
        "shadowed" => base.fg(Color::Yellow),
        "off-path" => base.fg(Color::DarkGray),
        _ => base,
    }
}

fn render_header(app: &App, frame: &mut Frame, area: Rect, _g: &Glyphs) {
    let n = app.rows_or_dups_len();
    let mut right = Vec::new();
    let fresh = freshness_text(app);
    if !fresh.is_empty() { right.push(fresh); }
    right.push(format!("{n} pkgs"));
    let right = right.join(" · ");
    let left = format!(" pkgs-tui · {}", app.view_label());
    let pad = (area.width as usize).saturating_sub(left.chars().count() + right.chars().count() + 1);
    // full-width title bar, like the Python TUI's primary header
    let bar = Style::default().bg(Color::Blue);
    let line = Line::from(vec![
        Span::styled(left + &" ".repeat(pad), Style::default().fg(Color::White).bg(Color::Blue).add_modifier(Modifier::BOLD)),
        Span::styled(right, Style::default().fg(Color::White).bg(Color::Blue)),
    ]);
    frame.render_widget(ratatui::widgets::Paragraph::new(line).style(bar), area);
}

fn render_filter(app: &App, frame: &mut Frame, area: Rect) {
    let focused = app.focus == Focus::Filter;
    let cursor = if focused { "▌" } else { "" };
    let text = if app.filter.is_empty() && !focused {
        " / filter (fuzzy on name and bins)".to_string()
    } else {
        format!(" / {}{}", app.filter, cursor)
    };
    let style = if focused { Style::default().fg(Color::Yellow) } else { Style::default().fg(Color::DarkGray) };
    frame.render_widget(Paragraph::new(text).style(style), area);
}

fn render_sidebar(app: &App, frame: &mut Frame, area: Rect, g: &Glyphs) {
    let block = Block::default().borders(Borders::RIGHT | Borders::TOP).title(" SOURCES ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines: Vec<Line> = app.sources.iter().enumerate().map(|(i, s)| {
        let glyph = match &s.state {
            SourceState::Done => g.done,
            SourceState::Error(_) => g.error,
            SourceState::Pending => g.pending,
            SourceState::Unavailable => g.unavailable,
        };
        let glyph_style = match &s.state {
            SourceState::Done => Style::default().fg(Color::Green),
            SourceState::Error(_) => Style::default().fg(Color::Red),
            SourceState::Pending => Style::default().fg(Color::Yellow),
            SourceState::Unavailable => Style::default().fg(Color::DarkGray),
        };
        let count = match s.count { Some(c) => c.to_string(), None => g.unavailable.to_string() };
        let box_ = if s.checked { g.checked } else { g.unchecked };
        let mut line = Line::from(vec![
            Span::styled(format!("{box_} "), Style::default().fg(if s.checked { Color::Green } else { Color::DarkGray })),
            Span::styled(format!("{:<7}", truncate_left(&s.id, 7, app.ascii)), Style::default().fg(source_colour(&s.id))),
            Span::raw(format!(" {:>4} ", count)),
            Span::styled(glyph, glyph_style),
        ]);
        if !s.checked {
            line = line.style(Style::default().add_modifier(Modifier::DIM));
        }
        if app.focus == Focus::Sidebar && i == app.sidebar_cursor {
            line = line.style(Style::default().bg(Color::Indexed(236)));
        }
        line
    }).collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn table_block<'a>(app: &'a App, diff_error: Option<&'a str>) -> Block<'a> {
    let mut block = Block::default().borders(Borders::TOP);
    if app.view == View::Diff
        && let Some(e) = diff_error { block = block.title(format!(" {e} ")); }
    block
}

fn render_table(app: &App, frame: &mut Frame, area: Rect, g: &Glyphs) {
    let rows = app.rows();
    let home = home();
    let diff = app.view == View::Diff;
    let fourth = if diff { "CHANGE" } else { "INSTALLED" };
    let header = TRow::new(["NAME", "VERSION", "SOURCE", fourth, "PATH"].iter().map(|h| Cell::from(*h).style(Style::default().add_modifier(Modifier::BOLD))));
    let path_w = area.width.saturating_sub(2 + 22 + 12 + 9 + 14 + 4) as usize;
    let trows: Vec<TRow> = rows.iter().map(|r| {
        let installed = if diff {
            r.change.clone().unwrap_or_default()
        } else if app.view == View::Recent {
            r.pkg.installed_at.as_deref().map(absolute_local).unwrap_or_else(|| g.unavailable.to_string())
        } else {
            relative(r.pkg.installed_at.as_deref(), app.now)
        };
        let path = r.pkg.path.as_deref().map(|p| truncate_left(&abbreviate_home(p, &home), path_w, app.ascii)).unwrap_or_default();
        let name = if r.dup_marker {
            format!("{}{}", r.pkg.name, g.dup)
        } else {
            r.pkg.name.clone()
        };
        let mut style = Style::default();
        if !r.confirmed { style = style.add_modifier(Modifier::DIM | Modifier::ITALIC); }
        else if !r.pkg.requested { style = style.add_modifier(Modifier::DIM); }
        // INSTALLED tint: green fresh, yellow recent, grey old (text carries meaning)
        let installed_style = if diff || app.view == View::Recent {
            Style::default()
        } else {
            Style::default().fg(r.pkg.installed_at.as_deref().and_then(parse_iso)
                .map(|t| age_colour((app.now - t).num_seconds())).unwrap_or(Color::DarkGray))
        };
        TRow::new([
            Cell::from(truncate_left(&name, 22, app.ascii)),
            Cell::from(r.pkg.version.clone().unwrap_or_default()).style(Style::default().fg(Color::DarkGray)),
            Cell::from(r.pkg.source.clone()).style(Style::default().fg(source_colour(&r.pkg.source))),
            Cell::from(installed).style(installed_style),
            Cell::from(path).style(Style::default().fg(Color::DarkGray)),
        ]).style(style)
    }).collect();
    let table = Table::new(trows, [
        Constraint::Length(22), Constraint::Length(12), Constraint::Length(9), Constraint::Length(if diff { 22 } else { 14 }), Constraint::Min(8),
    ])
    .header(header)
    .block(table_block(app, app.diff_error.as_deref()))
    .row_highlight_style(Style::default().bg(Color::Indexed(236)).add_modifier(Modifier::BOLD))
    .column_spacing(1);
    let mut st = TableState::default().with_selected(app.selected_index(&rows));
    frame.render_stateful_widget(table, area, &mut st);
}

/// The dups view: one row per copy, grouped by command; the command name on a
/// group's first row only (SPEC-tui §6).
fn render_dups(app: &App, frame: &mut Frame, area: Rect, g: &Glyphs) {
    if let Some(msg) = app.dups_empty_message() {
        frame.render_widget(Paragraph::new(msg), area);
        return;
    }
    let rows: Vec<DupRow> = app.dup_rows();
    let home = home();
    let header = TRow::new(["COMMAND", "STATE", "SOURCE", "VERSION", "PATH"].iter().map(|h| Cell::from(*h).style(Style::default().add_modifier(Modifier::BOLD))));
    let path_w = area.width.saturating_sub(2 + 22 + 12 + 9 + 14 + 4) as usize;
    let trows: Vec<TRow> = rows.iter().map(|r| {
        let c = r.copy;
        let runs_mark = if app.duplicates.as_ref().map(|d| d.groups.iter().any(|grp| grp.runs.as_deref() == Some(&c.path))).unwrap_or(false) { format!(" {}", g.arrow) } else { String::new() };
        let command = r.command.map(|c| truncate_left(&format!("{c}{runs_mark}"), 22, app.ascii)).unwrap_or_default();
        let path = truncate_left(&abbreviate_home(&c.path, &home), path_w, app.ascii);
        let style = state_style(&c.state, Style::default());
        TRow::new([
            Cell::from(command),
            Cell::from(c.state.clone()).style(state_style(&c.state, Style::default())),
            Cell::from(c.source.clone().unwrap_or_else(|| g.unavailable.to_string()))
                .style(match c.source.as_deref() { Some(s) => Style::default().fg(source_colour(s)), None => Style::default().fg(Color::DarkGray) }),
            Cell::from(c.version.clone().unwrap_or_else(|| g.unavailable.to_string())),
            Cell::from(path).style(Style::default().fg(Color::DarkGray)),
        ]).style(style)
    }).collect();
    let table = Table::new(trows, [
        Constraint::Length(22), Constraint::Length(12), Constraint::Length(9), Constraint::Length(14), Constraint::Min(8),
    ])
    .header(header)
    .block(table_block(app, None))
    .row_highlight_style(Style::default().bg(Color::Indexed(236)).add_modifier(Modifier::BOLD))
    .column_spacing(1);
    let mut st = TableState::default().with_selected(app.selected_dup_index(&rows));
    frame.render_stateful_widget(table, area, &mut st);
}

fn render_details(app: &App, frame: &mut Frame, area: Rect, g: &Glyphs) {
    let block = Block::default().borders(Borders::TOP).title(" DETAILS ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(p) = app.selected_package() else {
        // SPEC-tui §4 item 5: a source with no rows shows its error text here
        let failed: Vec<Line> = app.sources.iter()
            .filter_map(|s| match &s.state {
                SourceState::Error(e) => Some(Line::styled(format!("{}: {e}", s.id), Style::default().fg(Color::Red))),
                _ => None,
            }).collect();
        if failed.is_empty() {
            frame.render_widget(Paragraph::new("nothing selected"), inner);
        } else {
            frame.render_widget(Paragraph::new(failed).wrap(Wrap { trim: false }), inner);
        }
        return;
    };
    let home = home();
    let requested = if p.requested { "requested" } else { "dependency" };
    // every value line stays on one row even in a narrow pane: long values are
    // left-truncated rather than wrapped mid-word
    let basis = p.installed_at_basis.as_str();
    let basis_disp = if basis.chars().count() > 44 { format!("({})", truncate_left(basis, 44, app.ascii)) } else { format!("({basis})") };
    // one row per value line: truncate the path so path + bins fit the pane
    let line_w = inner.width.saturating_sub(2) as usize;
    let bins_disp = if p.bins.is_empty() { g.unavailable.to_string() } else { p.bins.join(" ") };
    let bins_line = format!("  bins  {bins_disp}");
    let path_max = line_w.saturating_sub("path ".len() + bins_line.chars().count()).max(12);
    let path_disp = p.path.as_deref()
        .map(|x| truncate_left(&abbreviate_home(x, &home), path_max, app.ascii))
        .unwrap_or_else(|| g.unavailable.to_string());
    let mut lines = vec![
        Line::from(vec![
            Span::styled(p.name.clone(), Style::default().fg(source_colour(&p.source)).add_modifier(Modifier::BOLD)),
            Span::raw(format!(" {} · ", p.version.as_deref().unwrap_or(g.unavailable))),
            Span::styled(p.source.clone(), Style::default().fg(source_colour(&p.source))),
            Span::raw(format!(" · {} · {requested}", p.scope)),
        ]),
        Line::from(vec![
            Span::styled("installed", Style::default().fg(Color::DarkGray)),
            Span::raw(format!(" {} ", p.installed_at.as_deref().map(absolute_local).unwrap_or_else(|| g.unavailable.to_string()))),
            Span::styled(basis_disp, Style::default().fg(Color::DarkGray)),
        ]),
        Line::from(vec![
            Span::styled("path", Style::default().fg(Color::DarkGray)),
            Span::raw(format!(" {path_disp}")),
            Span::styled(bins_line.clone(), Style::default().fg(Color::DarkGray)),
        ]),
        Line::from(vec![
            Span::styled("origin", Style::default().fg(Color::DarkGray)),
            Span::raw(format!(" {}", p.origin.as_deref().unwrap_or(g.unavailable))),
        ]),
    ];
    // SPEC-tui §4 item 5 (review R19): a failed source's error text must be
    // reachable in the details pane. Failed sources usually have no rows, so
    // it goes right after the identity block — before anything that scrolls.
    for s in &app.sources {
        if let SourceState::Error(e) = &s.state {
            lines.push(Line::styled(format!("{}: {e}", s.id), Style::default().fg(Color::Red)));
            break; // the pane is short; the first failed source is the signpost
        }
    }
    for (label, cmd, key) in [("remove", &p.commands.remove, "x"), ("upgrade", &p.commands.upgrade, "u"), ("info", &p.commands.info, "i")] {
        if let Some(c) = cmd {
            lines.push(Line::from(vec![Span::raw(format!("{label:<8}{c}")), Span::styled(format!("  [{key}]"), Style::default().fg(Color::DarkGray))]));
        }
    }
    if app.view == View::Diff
        && let Some(d) = &app.diff
            && let Some(c) = d.changed.iter().find(|c| c.after.key() == p.key()) {
                lines.push(Line::raw(format!("baseline {}", c.before.version.as_deref().unwrap_or("?"))));
            }
    for (k, v) in &p.extra {
        // skip noise: empty collections and nothing-to-see values
        if matches!(v, serde_json::Value::Array(a) if a.is_empty())
            || matches!(v, serde_json::Value::Object(o) if o.is_empty()) {
            continue;
        }
        let text = match v {
            serde_json::Value::Array(a) if a.len() <= 4 => serde_json::to_string(v).unwrap_or_default(),
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Object(_) | serde_json::Value::Array(_) => {
                let s = serde_json::to_string(v).unwrap_or_default();
                truncate_left(&s, 70, app.ascii)
            }
            other => other.to_string(),
        };
        lines.push(Line::from(vec![
            Span::styled(format!("{k:<8}"), Style::default().fg(Color::DarkGray)),
            Span::raw(text),
        ]));
    }
    if app.view == View::Dups {
        // in dups the row is a copy: show its resolution, not the package's
        let sel = app.selected_dup.clone();
        if let Some(d) = &app.duplicates {
            for grp in &d.groups {
                for c in &grp.copies {
                    if Some(&c.path) == sel.as_ref() {
                        lines.push(Line::raw(format!(
                            "dup    {} · runs via {}{}",
                            c.state,
                            grp.runs.as_deref().unwrap_or("?"),
                            if c.also_via.is_empty() { String::new() } else { format!(", also via {}", c.also_via.join(" ")) },
                        )));
                    }
                }
            }
        }
    }
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_help(app: &App, frame: &mut Frame, area: Rect) {
    let block = Block::default().borders(Borders::ALL).title(" HELP (any key closes) ");
    let lines: Vec<Line> = app.help_lines().into_iter().map(Line::raw).collect();
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_status(app: &App, frame: &mut Frame, area: Rect, big: bool) {
    let n = app.rows_or_dups_len();
    let pos = if app.view == View::Dups {
        app.selected_dup_index(&app.dup_rows()).map(|i| i + 1).unwrap_or(0)
    } else {
        app.selected_index(&app.rows()).map(|i| i + 1).unwrap_or(0)
    };
    let text = if let Some((msg, _)) = &app.toast {
        msg.clone()
    } else if let Some(e) = &app.status_error {
        e.clone()
    } else if !big {
        format!(" {pos} of {n} · {}", app.view_label())
    } else {
        format!(" {pos} of {n} · sort {} · {}  ?:help  x u i:copy  n:recent  d:diff  q:quit",
            app.sort_key().label(), app.view_label())
    };
    let style = if app.status_error.is_some() && app.toast.is_none() {
        Style::default().bg(Color::Red).fg(Color::White)
    } else {
        Style::default().bg(Color::DarkGray).fg(Color::White)
    };
    let text = if text.chars().count() < area.width as usize {
        format!("{text}{}", " ".repeat(area.width as usize - text.chars().count()))
    } else {
        text
    };
    frame.render_widget(Paragraph::new(text).style(style), area);
}

fn render_confirm(frame: &mut Frame, area: Rect, prompt: &str) {
    let w = (prompt.chars().count() as u16 + 4).min(area.width);
    let h = 3.min(area.height);
    let rect = Rect { x: area.x + (area.width.saturating_sub(w)) / 2, y: area.y + (area.height.saturating_sub(h)) / 2, width: w, height: h };
    frame.render_widget(Clear, rect);
    frame.render_widget(Paragraph::new(prompt).block(Block::default().borders(Borders::ALL)).style(Style::default().fg(Color::Yellow)), rect);
}

pub fn render_no_pkgs(frame: &mut Frame, hint: &str) {
    let area = frame.area();
    let text = vec![
        Line::styled("pkgs not found on PATH.", Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)),
        Line::raw(""),
        Line::raw(format!("Install: {hint}")),
        Line::raw("or pass --pkgs-bin PATH / set PKGS_BIN."),
        Line::raw(""),
        Line::styled("q to quit", Style::default().fg(Color::DarkGray)),
    ];
    frame.render_widget(Paragraph::new(text).block(Block::default().borders(Borders::ALL).title(" pkgs-tui ")), area);
}

/// Buffer to plain text, one line per row, trailing spaces trimmed. Test helper.
pub fn buffer_to_string(buf: &Buffer) -> String {
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut line = String::new();
        for x in 0..buf.area.width {
            line.push_str(buf[(x, y)].symbol());
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}