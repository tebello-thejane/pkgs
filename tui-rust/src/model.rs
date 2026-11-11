//! The pkgs JSON contract (SPEC-pkgs §6, schema 1), as this TUI reads it.
//!
//! Every field pkgs may add later is optional here: `instance_id`, `run_id` and
//! `duplicates` are in the spec but not in every pkgs build, and absence must never
//! fail a parse.

use serde::Deserialize;
use serde_json::{Map, Value};

/// The only schema this TUI speaks.
pub const SCHEMA: u64 = 1;

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Commands {
    #[serde(default)]
    pub remove: Option<String>,
    #[serde(default)]
    pub upgrade: Option<String>,
    #[serde(default)]
    pub info: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Package {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    pub source: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub bins: Vec<String>,
    #[serde(default)]
    pub installed_at: Option<String>,
    #[serde(default)]
    pub installed_at_basis: Option<String>,
    #[serde(default = "yes")]
    pub requested: bool,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub commands: Commands,
    #[serde(default)]
    pub extra: Map<String, Value>,
    #[serde(default)]
    pub instance_id: Option<String>,
}

/// Identity of one installed instance: `(source, instance_id)` (SPEC-pkgs §6.2).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowKey {
    pub source: String,
    pub id: String,
}

impl Package {
    /// The row's identity. pkgs supplies `instance_id`; the TUI never derives it. A pkgs
    /// build that predates the field gets an opaque key instead: the name, the path and
    /// the whole `extra` object as text. It encodes no adapter rule, it is used only to
    /// keep the selection across a refresh, and `extra` is in it because two Flatpak
    /// refs can share a name and a path and differ only there.
    pub fn key(&self) -> RowKey {
        let id = match &self.instance_id {
            Some(id) => id.clone(),
            None => format!(
                "{}\u{1f}{}\u{1f}{}",
                self.name,
                self.path.as_deref().unwrap_or(""),
                serde_json::to_string(&self.extra).unwrap_or_default()
            ),
        };
        RowKey {
            source: self.source.clone(),
            id,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Source {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default = "yes")]
    pub available: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub count: Option<u64>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct DupCopy {
    pub path: String,
    #[serde(default)]
    pub also_via: Vec<String>,
    pub state: String,
    #[serde(default)]
    pub path_index: Option<u64>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
}

impl DupCopy {
    /// `runs` is the only state that is not hidden (`shadowed`, `off-path`).
    pub fn runs(&self) -> bool {
        self.state == "runs"
    }

    /// The owning package's identity, when an adapter owns this copy.
    pub fn owner(&self) -> Option<RowKey> {
        Some(RowKey {
            source: self.source.clone()?,
            id: self.instance_id.clone()?,
        })
    }
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct DupGroup {
    pub command: String,
    #[serde(default)]
    pub runs: Option<String>,
    #[serde(default)]
    pub copies: Vec<DupCopy>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Duplicates {
    #[serde(default)]
    pub path: Vec<String>,
    #[serde(default = "yes")]
    pub complete: bool,
    #[serde(default)]
    pub groups: Vec<DupGroup>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Envelope {
    pub schema: u64,
    #[serde(default)]
    pub generated_at: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub pkgs_version: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub packages: Vec<Package>,
    #[serde(default)]
    pub duplicates: Option<Duplicates>,
}

/// One line of `pkgs list --jsonl` (SPEC-pkgs §6.5).
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum StreamEvent {
    Start {
        schema: u64,
        #[serde(default)]
        generated_at: Option<String>,
        #[serde(default)]
        run_id: Option<String>,
        #[serde(default)]
        sources: Vec<Source>,
    },
    Source {
        source: Source,
        #[serde(default)]
        packages: Vec<Package>,
    },
    End {
        #[serde(default)]
        exit: i32,
        #[serde(default)]
        duplicates: Option<Duplicates>,
    },
    /// An event kind added after this TUI was written. Ignored, as the contract allows.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Changed {
    pub before: Package,
    pub after: Package,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Unobserved {
    pub source: String,
    #[serde(default)]
    pub baseline: Option<String>,
    #[serde(default)]
    pub current: Option<String>,
}

/// `pkgs diff --json` (SPEC-pkgs §5.5).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct Diff {
    pub schema: u64,
    #[serde(default)]
    pub baseline: Option<String>,
    #[serde(default)]
    pub added: Vec<Package>,
    #[serde(default)]
    pub removed: Vec<Package>,
    #[serde(default)]
    pub changed: Vec<Changed>,
    #[serde(default)]
    pub unobserved: Vec<Unobserved>,
    #[serde(default)]
    pub scope_changed: Map<String, Value>,
}

/// `pkgs snapshot --json` (SPEC-pkgs §5.5).
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct SnapshotResult {
    #[serde(default)]
    pub schema: Option<u64>,
    pub id: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub packages: Option<u64>,
    #[serde(default = "yes")]
    pub complete: bool,
    #[serde(default)]
    pub errors: Map<String, Value>,
}

/// Why a document from pkgs could not be used.
#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    /// The document names a schema other than [`SCHEMA`].
    Schema(u64),
    /// Not JSON, or not the documented shape.
    Malformed(String),
}

fn schema_of(value: &Value) -> Option<u64> {
    value.get("schema").and_then(Value::as_u64)
}

fn check_schema(value: &Value) -> Result<(), ParseError> {
    match schema_of(value) {
        Some(SCHEMA) => Ok(()),
        Some(other) => Err(ParseError::Schema(other)),
        None => Err(ParseError::Malformed("no schema field".into())),
    }
}

fn hex4(bytes: &[u8]) -> Option<u16> {
    u16::from_str_radix(std::str::from_utf8(bytes).ok()?, 16).ok()
}

/// Replace every unpaired surrogate escape with the escape for U+FFFD.
///
/// pkgs is Python, and Python writes a file-name byte that is not UTF-8 as a lone
/// surrogate (`caf\udce9`). That is what pkgs really saw, but no JSON parser can put it
/// in a string, and one such file would otherwise fail the whole run. The record is kept
/// and the byte shows as U+FFFD; [`crate::app`] refuses to copy text that holds one.
pub fn repair_surrogates(text: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    if !text.contains("\\ud") && !text.contains("\\uD") {
        return Cow::Borrowed(text);
    }
    let low = |unit: u16| (0xDC00..0xE000).contains(&unit);
    let b = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' {
            i += 1;
            continue;
        }
        // An escape. Anything but `\uXXXX` is two bytes, an escaped backslash included.
        let unit = match (b.get(i + 1), b.get(i + 2..i + 6).and_then(hex4)) {
            (Some(b'u'), Some(unit)) => unit,
            _ => {
                i += 2;
                continue;
            }
        };
        let high = (0xD800..0xDC00).contains(&unit);
        if high
            && b.get(i + 6) == Some(&b'\\')
            && b.get(i + 7) == Some(&b'u')
            && b.get(i + 8..i + 12).and_then(hex4).is_some_and(low)
        {
            i += 12;
            continue;
        }
        if high || low(unit) {
            out.push_str(&text[copied..i]);
            out.push_str("\\ufffd");
            copied = i + 6;
        }
        i += 6;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    out.push_str(&text[copied..]);
    Cow::Owned(out)
}

fn to_value(text: &str) -> Result<Value, ParseError> {
    serde_json::from_str(&repair_surrogates(text)).map_err(|e| ParseError::Malformed(e.to_string()))
}

fn from_checked<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, ParseError> {
    let value = to_value(text)?;
    check_schema(&value)?;
    serde_json::from_value(value).map_err(|e| ParseError::Malformed(e.to_string()))
}

/// Parse a `--json` envelope. The schema is checked before the shape, so a newer
/// schema is reported as such and not as a malformed document.
pub fn parse_envelope(text: &str) -> Result<Envelope, ParseError> {
    from_checked(text)
}

pub fn parse_diff(text: &str) -> Result<Diff, ParseError> {
    from_checked(text)
}

pub fn parse_snapshot(text: &str) -> Result<SnapshotResult, ParseError> {
    serde_json::from_value(to_value(text)?).map_err(|e| ParseError::Malformed(e.to_string()))
}

/// Parse one `--jsonl` line. Only `start` carries a schema.
pub fn parse_event(line: &str) -> Result<StreamEvent, ParseError> {
    let value = to_value(line)?;
    if value.get("event").and_then(Value::as_str) == Some("start") {
        check_schema(&value)?;
    }
    serde_json::from_value(value).map_err(|e| ParseError::Malformed(e.to_string()))
}

/// Flatten an `extra` value for the details pane: scalars as they are, lists joined.
pub fn flat_value(value: &Value, none: &str) -> String {
    match value {
        Value::Null => none.into(),
        Value::String(s) if s.is_empty() => none.into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Array(items) if items.is_empty() => none.into(),
        Value::Array(items) => items
            .iter()
            .map(|v| flat_value(v, none))
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(map) => map
            .iter()
            .map(|(k, v)| format!("{k}={}", flat_value(v, none)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_without_instance_id_gets_an_opaque_key() {
        let p: Package =
            serde_json::from_str(r#"{"name":"fzf","source":"brew","path":"/x/fzf"}"#).unwrap();
        assert_eq!(p.key().source, "brew");
        assert_eq!(p.key().id, "fzf\u{1f}/x/fzf\u{1f}{}");
        assert!(p.requested, "requested defaults to true");
    }

    #[test]
    fn package_with_instance_id_uses_it_verbatim() {
        let p: Package = serde_json::from_str(
            r#"{"name":"ack","source":"apt","instance_id":"ack:all","path":"/usr/bin/ack"}"#,
        )
        .unwrap();
        assert_eq!(p.key().id, "ack:all");
    }

    #[test]
    fn schema_is_checked_before_shape() {
        let err = parse_envelope(r#"{"schema":2,"packages":"not a list"}"#).unwrap_err();
        assert_eq!(err, ParseError::Schema(2));
        let err = parse_event(r#"{"event":"start","schema":2,"sources":[]}"#).unwrap_err();
        assert_eq!(err, ParseError::Schema(2));
    }

    #[test]
    fn events_parse_and_unknown_kinds_are_ignored() {
        let start =
            parse_event(r#"{"event":"start","schema":1,"run_id":"r1","sources":[{"id":"apt"}]}"#)
                .unwrap();
        match start {
            StreamEvent::Start {
                run_id, sources, ..
            } => {
                assert_eq!(run_id.as_deref(), Some("r1"));
                assert!(sources[0].available && sources[0].enabled);
                assert_eq!(sources[0].count, None);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            parse_event(r#"{"event":"end","exit":2}"#).unwrap(),
            StreamEvent::End {
                exit: 2,
                duplicates: None
            }
        );
        assert_eq!(
            parse_event(r#"{"event":"progress","n":3}"#).unwrap(),
            StreamEvent::Unknown
        );
        assert!(matches!(
            parse_event("this is not json"),
            Err(ParseError::Malformed(_))
        ));
    }

    #[test]
    fn rows_that_differ_only_in_extra_get_different_fallback_keys() {
        let twin = |r: &str| -> Package {
            serde_json::from_str(&format!(
                r#"{{"name":"org.freedesktop.Platform.GL.default","source":"flatpak","path":"/var/lib/flatpak/runtime/x/current","extra":{{"ref":"{r}"}}}}"#
            ))
            .unwrap()
        };
        assert_ne!(twin("x86_64/24.08").key(), twin("x86_64/24.08extra").key());
        assert_eq!(twin("x86_64/24.08").key(), twin("x86_64/24.08").key());
    }

    #[test]
    fn a_lone_surrogate_from_python_does_not_fail_the_parse() {
        // What `json.dumps(os.fsdecode(b"caf\xe9"))` writes.
        let line = r#"{"event":"source","source":{"id":"loose"},"packages":[{"name":"caf\udce9","source":"loose","path":"/x/caf\udce9"}]}"#;
        match parse_event(line).unwrap() {
            StreamEvent::Source { packages, .. } => {
                assert_eq!(packages[0].name, "caf\u{fffd}");
                assert_eq!(packages[0].path.as_deref(), Some("/x/caf\u{fffd}"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn surrogate_repair_touches_only_unpaired_escapes() {
        let cases = [
            (r#"plain text"#, r#"plain text"#),
            (r#""\ud83d\ude00""#, r#""\ud83d\ude00""#),
            (r#""\udce9""#, r#""\ufffd""#),
            (r#""\ud83d""#, r#""\ufffd""#),
            (r#""\ud83dx""#, r#""\ufffdx""#),
            (r#""\ud83d\u0041""#, r#""\ufffd\u0041""#),
            (r#""\ud83d\ud83d\ude00""#, r#""\ufffd\ud83d\ude00""#),
            (r#""a\\udce9""#, r#""a\\udce9""#),
            (r#""a\\\udce9""#, r#""a\\\ufffd""#),
            (r#""\uDCE9 and \udce9""#, r#""\ufffd and \ufffd""#),
            (r#""ends \ud"#, r#""ends \ud"#),
            (r#""ends \"#, r#""ends \"#),
        ];
        for (input, want) in cases {
            assert_eq!(repair_surrogates(input), want, "{input}");
        }
        let fixed = repair_surrogates(r#"{"a":"caf\udce9","b":"\ud83d\ude00"}"#);
        let v: Value = serde_json::from_str(&fixed).unwrap();
        assert_eq!(v["a"], "caf\u{fffd}");
        assert_eq!(v["b"], "\u{1f600}");
    }

    #[test]
    fn duplicates_default_to_complete() {
        let d: Duplicates = serde_json::from_str(r#"{"groups":[]}"#).unwrap();
        assert!(d.complete);
    }

    #[test]
    fn extra_values_flatten() {
        let v: Value = serde_json::from_str(r#"["a","b"]"#).unwrap();
        assert_eq!(flat_value(&v, "-"), "a, b");
        assert_eq!(flat_value(&Value::Null, "-"), "-");
    }
}
