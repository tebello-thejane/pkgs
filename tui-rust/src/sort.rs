//! Sort cycle per SPEC-tui §7: name → installed (newest first, nulls last) →
//! source (then name) → version → name.

use crate::model::Package;
use crate::timefmt::parse_iso;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortKey {
    Name,
    Installed,
    Source,
    Version,
}

impl SortKey {
    pub fn next(self) -> SortKey {
        match self {
            SortKey::Name => SortKey::Installed,
            SortKey::Installed => SortKey::Source,
            SortKey::Source => SortKey::Version,
            SortKey::Version => SortKey::Name,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Installed => "installed",
            SortKey::Source => "source",
            SortKey::Version => "version",
        }
    }
}

impl std::str::FromStr for SortKey {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "name" => Ok(SortKey::Name),
            "installed" => Ok(SortKey::Installed),
            "source" => Ok(SortKey::Source),
            "version" => Ok(SortKey::Version),
            other => Err(format!("unknown sort key {other:?}")),
        }
    }
}

fn by_name(a: &Package, b: &Package) -> Ordering {
    a.name.to_lowercase().cmp(&b.name.to_lowercase())
        .then_with(|| a.source.cmp(&b.source))
        .then_with(|| a.name.cmp(&b.name))
}

pub fn compare(key: SortKey, a: &Package, b: &Package) -> Ordering {
    match key {
        SortKey::Name => by_name(a, b),
        SortKey::Installed => {
            let ta = a.installed_at.as_deref().and_then(parse_iso);
            let tb = b.installed_at.as_deref().and_then(parse_iso);
            match (ta, tb) {
                (Some(x), Some(y)) => y.cmp(&x).then_with(|| by_name(a, b)),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => by_name(a, b),
            }
        }
        SortKey::Source => a.source.cmp(&b.source).then_with(|| by_name(a, b)),
        SortKey::Version => match (&a.version, &b.version) {
            (Some(x), Some(y)) => x.cmp(y).then_with(|| by_name(a, b)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => by_name(a, b),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str, source: &str, installed: Option<&str>, version: Option<&str>) -> Package {
        serde_json::from_value(serde_json::json!({
            "name": name, "source": source, "installed_at": installed, "version": version,
        })).unwrap()
    }

    #[test]
    fn cycle_is_closed() {
        assert_eq!(SortKey::Name.next(), SortKey::Installed);
        assert_eq!(SortKey::Installed.next(), SortKey::Source);
        assert_eq!(SortKey::Source.next(), SortKey::Version);
        assert_eq!(SortKey::Version.next(), SortKey::Name);
        assert_eq!("installed".parse::<SortKey>(), Ok(SortKey::Installed));
        assert!("bogus".parse::<SortKey>().is_err());
    }

    #[test]
    fn name_sort_is_case_insensitive_then_source() {
        let a = p("Glow", "snap", None, None);
        let b = p("ekphos", "cargo", None, None);
        let c = p("glow", "apt", None, None);
        let mut v = [a.clone(), b.clone(), c.clone()];
        v.sort_by(|x, y| compare(SortKey::Name, x, y));
        assert_eq!(v.iter().map(|x| (&x.name[..], &x.source[..])).collect::<Vec<_>>(),
                   vec![("ekphos", "cargo"), ("glow", "apt"), ("Glow", "snap")]);
    }

    #[test]
    fn installed_sort_puts_nulls_last_across_offsets() {
        let newest = p("n", "s", Some("2026-09-23T10:44:42+02:00"), None);
        let older_utc = p("o", "s", Some("2026-09-23T08:00:00Z"), None); // 10:00 +02:00, older
        let none = p("z", "s", None, None);
        let bad = p("b", "s", Some("garbage"), None);
        let mut v = [none.clone(), older_utc.clone(), bad.clone(), newest.clone()];
        v.sort_by(|x, y| compare(SortKey::Installed, x, y));
        let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(&names[..2], &["n", "o"]);
        assert!(names[2..].contains(&"z") && names[2..].contains(&"b"));
    }

    #[test]
    fn source_sort_then_name_and_version_sort_nulls_last() {
        let a = p("b", "snap", None, Some("1.0"));
        let b = p("a", "snap", None, None);
        let c = p("z", "apt", None, Some("0.9"));
        let mut v = [a.clone(), b.clone(), c.clone()];
        v.sort_by(|x, y| compare(SortKey::Source, x, y));
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["z", "a", "b"]);
        v.sort_by(|x, y| compare(SortKey::Version, x, y));
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["z", "b", "a"]);
    }
}