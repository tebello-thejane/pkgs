//! Time handling for the ISO 8601 stamps pkgs emits (`2026-09-23T10:44:00+02:00`).
//!
//! Relative ages need an instant; absolute display uses the civil time exactly as pkgs
//! wrote it, which is this box's local time. No time-zone database is consulted.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since the Unix epoch, now.
pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

struct Civil {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
}

fn num(s: &str, range: std::ops::Range<usize>) -> Option<u32> {
    let part = s.get(range)?;
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

fn civil(iso: &str) -> Option<Civil> {
    let b = iso.as_bytes();
    if b.len() < 16 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') {
        return None;
    }
    if b[13] != b':' {
        return None;
    }
    let c = Civil {
        year: num(iso, 0..4)? as i64,
        month: num(iso, 5..7)?,
        day: num(iso, 8..10)?,
        hour: num(iso, 11..13)?,
        minute: num(iso, 14..16)?,
        second: if b.get(16) == Some(&b':') {
            num(iso, 17..19)?
        } else {
            0
        },
    };
    let ok = (1..=12).contains(&c.month)
        && (1..=31).contains(&c.day)
        && c.hour < 24
        && c.minute < 60
        && c.second < 61;
    ok.then_some(c)
}

/// Days from 1970-01-01 to a proleptic Gregorian date.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (month as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The UTC offset, in seconds, written at the end of the stamp. A stamp with no offset
/// is rejected: pkgs always writes one, and guessing would shift every age.
fn offset_seconds(iso: &str) -> Option<i64> {
    let tail = iso.get(16..)?;
    if tail.ends_with('Z') || tail.ends_with('z') {
        return Some(0);
    }
    let at = tail.rfind(['+', '-'])?;
    let sign = if tail.as_bytes()[at] == b'-' { -1 } else { 1 };
    let digits: String = tail[at + 1..].chars().filter(|c| *c != ':').collect();
    if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let h: i64 = digits[0..2].parse().ok()?;
    let m: i64 = digits[2..4].parse().ok()?;
    Some(sign * (h * 3600 + m * 60))
}

/// Unix seconds for an ISO 8601 stamp with an offset, or `None` when it is not one.
pub fn parse_ts(iso: &str) -> Option<i64> {
    let c = civil(iso)?;
    let offset = offset_seconds(iso)?;
    let days = days_from_civil(c.year, c.month, c.day);
    Some(days * 86_400 + c.hour as i64 * 3600 + c.minute as i64 * 60 + c.second as i64 - offset)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `23 Sep 2026 10:44`, the civil time as pkgs wrote it.
pub fn absolute(iso: &str) -> Option<String> {
    let c = civil(iso)?;
    Some(format!(
        "{} {} {} {:02}:{:02}",
        c.day,
        MONTHS[c.month as usize - 1],
        c.year,
        c.hour,
        c.minute
    ))
}

/// `23 Sep 10:44`, for a table column where the year is noise.
pub fn absolute_short(iso: &str) -> Option<String> {
    let c = civil(iso)?;
    Some(format!(
        "{:>2} {} {:02}:{:02}",
        c.day,
        MONTHS[c.month as usize - 1],
        c.hour,
        c.minute
    ))
}

/// `5h ago`, `6d ago`, `2y ago`. A stamp in the future reads `now`.
pub fn relative(now: i64, ts: i64) -> String {
    let age = now - ts;
    const MIN: i64 = 60;
    const HOUR: i64 = 3600;
    const DAY: i64 = 86_400;
    if age < MIN {
        "now".into()
    } else if age < HOUR {
        format!("{}m ago", age / MIN)
    } else if age < 2 * DAY {
        format!("{}h ago", age / HOUR)
    } else if age < 60 * DAY {
        format!("{}d ago", age / DAY)
    } else if age < 365 * DAY {
        format!("{}mo ago", age / (30 * DAY))
    } else {
        format!("{}y ago", age / (365 * DAY))
    }
}

/// How recent a stamp is, for colouring only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recency {
    Day,
    Week,
    Month,
    Older,
}

pub fn recency(now: i64, ts: i64) -> Recency {
    let age = now - ts;
    if age < 86_400 {
        Recency::Day
    } else if age < 7 * 86_400 {
        Recency::Week
    } else if age < 30 * 86_400 {
        Recency::Month
    } else {
        Recency::Older
    }
}

/// The recent view's window (SPEC-tui §6): `1h → 24h → 7d → 30d → all`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Window {
    H1,
    H24,
    #[default]
    D7,
    D30,
    All,
}

impl Window {
    pub const ALL: [Window; 5] = [
        Window::H1,
        Window::H24,
        Window::D7,
        Window::D30,
        Window::All,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Window::H1 => "1h",
            Window::H24 => "24h",
            Window::D7 => "7d",
            Window::D30 => "30d",
            Window::All => "all",
        }
    }

    pub fn parse(text: &str) -> Option<Window> {
        Window::ALL.into_iter().find(|w| w.as_str() == text)
    }

    /// Length in seconds, `None` for `all`.
    pub fn seconds(self) -> Option<i64> {
        match self {
            Window::H1 => Some(3600),
            Window::H24 => Some(86_400),
            Window::D7 => Some(7 * 86_400),
            Window::D30 => Some(30 * 86_400),
            Window::All => None,
        }
    }

    pub fn next(self) -> Window {
        let i = Window::ALL.iter().position(|w| *w == self).unwrap_or(0);
        Window::ALL[(i + 1) % Window::ALL.len()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stamps_with_offsets() {
        let cases = [
            ("1970-01-01T00:00:00+00:00", Some(0)),
            ("1970-01-01T02:00:00+02:00", Some(0)),
            ("2026-09-23T15:40:12+02:00", Some(1_790_170_812)),
            ("2026-09-23T13:40:12Z", Some(1_790_170_812)),
            ("2026-09-23T13:40:12.250Z", Some(1_790_170_812)),
            ("2026-09-23T08:40:12-05:00", Some(1_790_170_812)),
            ("2026-09-23T15:40:12+0200", Some(1_790_170_812)),
            ("2024-02-29T00:00:00+00:00", Some(1_709_164_800)),
            ("2026-09-23T15:40:12", None),
            ("2026-13-23T15:40:12+02:00", None),
            ("yesterday", None),
            ("", None),
        ];
        for (text, want) in cases {
            assert_eq!(parse_ts(text), want, "{text:?}");
        }
    }

    #[test]
    fn relative_ages() {
        let now = 1_000_000_000;
        let cases = [
            (0, "now"),
            (59, "now"),
            (60, "1m ago"),
            (3599, "59m ago"),
            (5 * 3600, "5h ago"),
            (47 * 3600, "47h ago"),
            (6 * 86_400, "6d ago"),
            (59 * 86_400, "59d ago"),
            (90 * 86_400, "3mo ago"),
            (2 * 365 * 86_400 + 5, "2y ago"),
            (-500, "now"),
        ];
        for (age, want) in cases {
            assert_eq!(relative(now, now - age), want, "age {age}");
        }
    }

    #[test]
    fn absolute_uses_the_civil_time_as_written() {
        assert_eq!(
            absolute("2026-09-23T10:44:00+02:00").as_deref(),
            Some("23 Sep 2026 10:44")
        );
        assert_eq!(
            absolute_short("2026-09-03T09:04:00+02:00").as_deref(),
            Some(" 3 Sep 09:04")
        );
        assert_eq!(absolute("nope"), None);
    }

    #[test]
    fn windows_cycle_and_round_trip() {
        assert_eq!(Window::H1.next(), Window::H24);
        assert_eq!(Window::All.next(), Window::H1);
        for w in Window::ALL {
            assert_eq!(Window::parse(w.as_str()), Some(w));
        }
        assert_eq!(Window::parse("2w"), None);
        assert_eq!(Window::All.seconds(), None);
    }

    #[test]
    fn recency_bands() {
        assert_eq!(recency(100_000, 99_000), Recency::Day);
        assert_eq!(recency(1_000_000, 1_000_000 - 3 * 86_400), Recency::Week);
        assert_eq!(
            recency(10_000_000, 10_000_000 - 20 * 86_400),
            Recency::Month
        );
        assert_eq!(recency(100_000_000, 0), Recency::Older);
    }
}
