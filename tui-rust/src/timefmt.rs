//! Time and path formatting helpers (SPEC-tui §7): relative age, local
//! absolute stamp, `~` abbreviation, left truncation with ellipsis.

use chrono::{DateTime, Local, Utc};
use std::path::Path;

pub fn parse_iso(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

pub fn relative(iso: Option<&str>, now: DateTime<Utc>) -> String {
    let Some(t) = iso.and_then(parse_iso) else { return "–".to_string() };
    let secs = (now - t).num_seconds().max(0);
    const MIN: i64 = 60;
    const HOUR: i64 = 3600;
    const DAY: i64 = 86_400;
    const MONTH: i64 = 30 * DAY;
    const YEAR: i64 = 365 * DAY;
    match secs {
        s if s < MIN => "just now".to_string(),
        s if s < HOUR => format!("{}m ago", s / MIN),
        s if s < DAY => format!("{}h ago", s / HOUR),
        s if s < MONTH => format!("{}d ago", s / DAY),
        s if s < YEAR => format!("{}mo ago", s / MONTH),
        s => format!("{}y ago", s / YEAR),
    }
}

pub fn absolute_local(iso: &str) -> String {
    match parse_iso(iso) {
        Some(t) => t.with_timezone(&Local).format("%d %b %Y %H:%M").to_string(),
        None => "–".to_string(),
    }
}

pub fn abbreviate_home(path: &str, home: &Path) -> String {
    let home = home.to_string_lossy();
    if path == home {
        return "~".to_string();
    }
    match path.strip_prefix(&*home) {
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}

pub fn truncate_left(s: &str, width: usize, ascii: bool) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= width {
        return s.to_string();
    }
    let ellipsis: &str = if ascii { "..." } else { "…" };
    let ell_len = ellipsis.chars().count();
    if width <= ell_len {
        return ellipsis.chars().take(width).collect();
    }
    let keep = width - ell_len;
    let tail: String = chars[chars.len() - keep..].iter().collect();
    format!("{ellipsis}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> { Utc.with_ymd_and_hms(2026, 9, 23, 13, 40, 0).unwrap() }

    #[test]
    fn relative_table() {
        let cases = [
            (Some("2026-09-23T15:39:30+02:00"), "just now"),
            (Some("2026-09-23T15:10:00+02:00"), "30m ago"),
            (Some("2026-09-23T10:44:42+02:00"), "4h ago"),
            (Some("2026-09-17T01:29:47+02:00"), "6d ago"),
            (Some("2026-05-14T11:35:47+02:00"), "4mo ago"),
            (Some("2024-05-30T10:39:00+02:00"), "2y ago"),
            (Some("not a date"), "–"),
            (None, "–"),
        ];
        for (input, want) in cases {
            assert_eq!(relative(input, now()), want, "input {input:?}");
        }
    }

    #[test]
    fn future_installed_at_reads_just_now_never_negative() {
        // review: clock skew / restored snapshot must not print a negative count
        let future = now() + chrono::Duration::hours(2);
        assert_eq!(relative(Some(&future.to_rfc3339()), now()), "just now");
    }

    #[test]
    fn absolute_local_renders_day_month_year_time() {
        let s = absolute_local("2026-09-23T10:44:42+02:00");
        assert_eq!(s.len(), "23 Sep 2026 10:44".len(), "{s}");
        assert!(s.contains("Sep 2026"));
    }

    #[test]
    fn abbreviate_home_table() {
        let home = Path::new("/home/wsl");
        assert_eq!(abbreviate_home("/home/wsl/.cargo/bin/ekphos", home), "~/.cargo/bin/ekphos");
        assert_eq!(abbreviate_home("/home/wsl", home), "~");
        assert_eq!(abbreviate_home("/home/wslx/bin", home), "/home/wslx/bin");
        assert_eq!(abbreviate_home("/snap/bin/glow", home), "/snap/bin/glow");
    }

    #[test]
    fn truncate_left_table() {
        assert_eq!(truncate_left("~/.cargo/bin/ekphos", 30, false), "~/.cargo/bin/ekphos");
        assert_eq!(truncate_left("~/.cargo/bin/ekphos", 10, false), "…in/ekphos");
        assert_eq!(truncate_left("~/.cargo/bin/ekphos", 10, true), ".../ekphos");
        assert_eq!(truncate_left("abc", 0, false), "");
        assert_eq!(truncate_left("abcdef", 1, false), "…");
    }
}