//! Sort keys and comparators (SPEC-tui §7): `name → installed → source → version`.

use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Name,
    Installed,
    Source,
    Version,
}

impl SortKey {
    pub const ALL: [SortKey; 4] = [
        SortKey::Name,
        SortKey::Installed,
        SortKey::Source,
        SortKey::Version,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Installed => "installed",
            SortKey::Source => "source",
            SortKey::Version => "version",
        }
    }

    pub fn parse(text: &str) -> Option<SortKey> {
        SortKey::ALL.into_iter().find(|k| k.as_str() == text)
    }

    pub fn next(self) -> SortKey {
        let i = SortKey::ALL.iter().position(|k| *k == self).unwrap_or(0);
        SortKey::ALL[(i + 1) % SortKey::ALL.len()]
    }
}

/// The fields a comparator needs, borrowed from a row.
#[derive(Debug, Clone, Copy)]
pub struct Sortable<'a> {
    pub name: &'a str,
    pub source: &'a str,
    pub version: Option<&'a str>,
    pub installed: Option<i64>,
}

fn name_cmp(a: &str, b: &str) -> Ordering {
    let lower = |s: &str| s.to_lowercase();
    lower(a).cmp(&lower(b)).then_with(|| a.cmp(b))
}

/// Compare version strings piece by piece: digit runs as numbers, the rest as text, so
/// `1.10` sorts after `1.9`. No package manager's own rules are applied.
pub fn version_cmp(a: &str, b: &str) -> Ordering {
    fn pieces(s: &str) -> Vec<(bool, &str)> {
        let mut out = Vec::new();
        let mut start = 0;
        let mut prev: Option<bool> = None;
        for (i, ch) in s.char_indices() {
            let digit = ch.is_ascii_digit();
            if prev.is_some_and(|p| p != digit) {
                out.push((prev.unwrap(), &s[start..i]));
                start = i;
            }
            prev = Some(digit);
        }
        if let Some(p) = prev {
            out.push((p, &s[start..]));
        }
        out
    }
    let (pa, pb) = (pieces(a), pieces(b));
    for (x, y) in pa.iter().zip(pb.iter()) {
        let ord = match (x.0, y.0) {
            (true, true) => {
                let (nx, ny) = (x.1.trim_start_matches('0'), y.1.trim_start_matches('0'));
                nx.len().cmp(&ny.len()).then_with(|| nx.cmp(ny))
            }
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => x.1.cmp(y.1),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    pa.len().cmp(&pb.len())
}

/// Missing values sort last whichever way the key runs.
fn nulls_last<T>(a: Option<T>, b: Option<T>, f: impl Fn(T, T) -> Ordering) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => f(x, y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Order two rows by `key`. `reverse` flips the key itself but keeps missing values last
/// and keeps the name tie-break ascending.
pub fn compare(a: &Sortable, b: &Sortable, key: SortKey, reverse: bool) -> Ordering {
    let flip = |o: Ordering| if reverse { o.reverse() } else { o };
    let by_name = || name_cmp(a.name, b.name).then_with(|| a.source.cmp(b.source));
    match key {
        SortKey::Name => flip(by_name()),
        SortKey::Installed => {
            nulls_last(a.installed, b.installed, |x, y| flip(y.cmp(&x))).then_with(by_name)
        }
        SortKey::Source => flip(a.source.cmp(b.source)).then_with(by_name),
        SortKey::Version => {
            nulls_last(a.version, b.version, |x, y| flip(version_cmp(x, y))).then_with(by_name)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row<'a>(
        name: &'a str,
        source: &'a str,
        version: Option<&'a str>,
        installed: Option<i64>,
    ) -> Sortable<'a> {
        Sortable {
            name,
            source,
            version,
            installed,
        }
    }

    fn order(rows: &[Sortable], key: SortKey, reverse: bool) -> Vec<String> {
        let mut v: Vec<&Sortable> = rows.iter().collect();
        v.sort_by(|a, b| compare(a, b, key, reverse));
        v.iter().map(|r| r.name.to_string()).collect()
    }

    fn rows() -> Vec<Sortable<'static>> {
        vec![
            row("zoxide", "cargo", Some("0.9.9"), Some(300)),
            row("Ack", "apt", Some("3.7.0-1"), Some(100)),
            row("bat", "brew", None, None),
            row("fzf", "brew", Some("0.74.4"), Some(200)),
        ]
    }

    #[test]
    fn by_name_ignores_case() {
        assert_eq!(
            order(&rows(), SortKey::Name, false),
            ["Ack", "bat", "fzf", "zoxide"]
        );
        assert_eq!(
            order(&rows(), SortKey::Name, true),
            ["zoxide", "fzf", "bat", "Ack"]
        );
    }

    #[test]
    fn by_installed_is_newest_first_with_nulls_last() {
        assert_eq!(
            order(&rows(), SortKey::Installed, false),
            ["zoxide", "fzf", "Ack", "bat"]
        );
        assert_eq!(
            order(&rows(), SortKey::Installed, true),
            ["Ack", "fzf", "zoxide", "bat"],
            "reversed keeps nulls last"
        );
    }

    #[test]
    fn by_source_then_name() {
        assert_eq!(
            order(&rows(), SortKey::Source, false),
            ["Ack", "bat", "fzf", "zoxide"]
        );
    }

    #[test]
    fn by_version_is_numeric_aware_with_nulls_last() {
        assert_eq!(
            order(&rows(), SortKey::Version, false),
            ["zoxide", "fzf", "Ack", "bat"],
            "0.9.9 sorts before 0.74.4: 9 < 74"
        );
    }

    #[test]
    fn version_pieces_compare_as_numbers() {
        let cases = [
            ("1.9", "1.10", Ordering::Less),
            ("1.10", "1.9", Ordering::Greater),
            ("2.0", "2.0", Ordering::Equal),
            ("1.0", "1.0.1", Ordering::Less),
            ("1.2.3-1", "1.2.3-2", Ordering::Less),
            ("007", "7", Ordering::Equal),
            ("1.0a", "1.0b", Ordering::Less),
            ("v2", "10", Ordering::Less),
        ];
        for (a, b, want) in cases {
            assert_eq!(version_cmp(a, b), want, "{a} vs {b}");
        }
    }

    #[test]
    fn keys_cycle_and_round_trip() {
        assert_eq!(SortKey::Name.next(), SortKey::Installed);
        assert_eq!(SortKey::Version.next(), SortKey::Name);
        for k in SortKey::ALL {
            assert_eq!(SortKey::parse(k.as_str()), Some(k));
        }
    }
}
