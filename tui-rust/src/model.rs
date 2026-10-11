//! Serde types for the pkgs JSON contract (SPEC-pkgs.md §6, schema 1).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const SCHEMA: u32 = 1;

/// Identity of a row everywhere: `(source, instance_id)` (SPEC-tui §12,
/// SPEC-pkgs §6.2). The second part is read from the record's `instance_id`
/// field; pkgs (newer than `f504b75`+Task 4) emits it in every record. Until
/// today's pkgs and fixtures are recaptured, a record without the field falls
/// back to derivation here — the same transitional state the Python TUI is in
/// (follow-up review F03). That fallback is one function so removal is one edit.
pub type Key = (String, String);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Commands {
    pub remove: Option<String>,
    pub upgrade: Option<String>,
    pub info: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    pub source: String,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub bins: Vec<String>,
    #[serde(default)]
    pub installed_at: Option<String>,
    #[serde(default = "default_basis")]
    pub installed_at_basis: String,
    #[serde(default = "default_true")]
    pub requested: bool,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub commands: Commands,
    #[serde(default)]
    pub extra: Map<String, Value>,
    /// Additive field, SPEC-pkgs §6.2. `None` in pre-Task-4 envelopes.
    #[serde(default)]
    pub instance_id: Option<String>,
}

fn default_scope() -> String { "user".to_string() }
fn default_basis() -> String { "unknown".to_string() }
fn default_true() -> bool { true }

/// Transitional derivation, to be dropped once every source of data carries
/// the emitted `instance_id` (SPEC-pkgs §6.2; review F03).
fn derive_instance_id(p: &Package) -> String {
    let get = |k: &str| p.extra.get(k).and_then(Value::as_str).map(str::to_string);
    if p.source == "flatpak" {
        return format!("{}/{}", get("installation").unwrap_or_else(|| "?".to_string()),
            get("ref").unwrap_or_else(|| p.name.clone()));
    }
    if p.source == "loose" {
        return p.path.clone().unwrap_or_else(|| p.name.clone());
    }
    if p.source == "apt" {
        return get("arch").map(|a| format!("{}:{a}", p.name)).unwrap_or_else(|| p.name.clone());
    }
    p.name.clone()
}

impl Package {
    pub fn key(&self) -> Key {
        (self.source.clone(),
         self.instance_id.clone().unwrap_or_else(|| derive_instance_id(self)))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub label: String,
    pub available: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub count: u64,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    pub schema: u32,
    pub generated_at: String,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub pkgs_version: Option<String>,
    /// Additive field, SPEC-pkgs §6.1. `None` in pre-run-store envelopes.
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub options: Map<String, Value>,
    pub sources: Vec<Source>,
    pub packages: Vec<Package>,
    /// Additive field, SPEC-pkgs §6.6. `None` means "not computed", never
    /// "no duplicates" (SPEC-tui §4 item 7).
    #[serde(default)]
    pub duplicates: Option<Duplicates>,
}

/// One line of `pkgs list --jsonl` (SPEC-pkgs §6.5). Unknown event kinds are
/// ignored by the reader (SPEC-pkgs §6.5; review F02), which is why `pkgs.rs`
/// parses into a [`Value`] first and only known kinds are deserialised here.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum JsonlEvent {
    Start { schema: u32, generated_at: String, sources: Vec<Source> },
    Source { source: Source, packages: Vec<Package> },
    End { exit: i32, #[serde(default)] duplicates: Option<Duplicates> },
}

/// `Duplicates` object, SPEC-pkgs §6.6.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Duplicates {
    #[serde(default)]
    pub path: Vec<String>,
    #[serde(default = "default_true")]
    pub complete: bool,
    #[serde(default)]
    pub groups: Vec<DuplicateGroup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub command: String,
    #[serde(default)]
    pub runs: Option<String>,
    #[serde(default)]
    pub copies: Vec<DupCopy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DupCopy {
    pub path: String,
    #[serde(default)]
    pub also_via: Vec<String>,
    pub state: String,
    #[serde(default)]
    pub path_index: Option<usize>,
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
    pub fn key(&self) -> Option<Key> {
        Some((self.source.clone()?, self.instance_id.clone()?))
    }
}

/// `pkgs diff --json` (SPEC-pkgs §5.5).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DiffChanged {
    pub before: Package,
    pub after: Package,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct DiffEnvelope {
    pub schema: u32,
    #[serde(default)]
    pub baseline: Option<String>,
    #[serde(default)]
    pub added: Vec<Package>,
    #[serde(default)]
    pub removed: Vec<Package>,
    #[serde(default)]
    pub changed: Vec<DiffChanged>,
}

/// `pkgs snapshot --json` (SPEC-pkgs §5.5).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SnapshotResult {
    pub schema: u32,
    pub id: String,
    #[serde(default)]
    pub path: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture(name: &str) -> String {
        let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tui-fixtures").join(name);
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    #[test]
    fn deserialises_full_envelope() {
        let env: Envelope = serde_json::from_str(&fixture("envelope-full.json")).unwrap();
        assert_eq!(env.schema, SCHEMA);
        assert!(!env.sources.is_empty());
        let ekphos = env.packages.iter().find(|p| p.name == "ekphos").expect("ekphos in fixture");
        assert_eq!(ekphos.source, "cargo");
        assert_eq!(ekphos.key(), ("cargo".to_string(), "ekphos".to_string()));
        assert_eq!(ekphos.commands.remove.as_deref(), Some("cargo uninstall ekphos"));
    }

    #[test]
    fn deserialises_with_unknown_fields() {
        let txt = r#"{"name":"x","source":"snap","future_field":42,"commands":{"remove":"a","extra_cmd":"b"}}"#;
        let p: Package = serde_json::from_str(txt).unwrap();
        assert_eq!(p.scope, "user");
        assert_eq!(p.installed_at_basis, "unknown");
        assert!(p.requested);
        assert!(p.bins.is_empty());
    }

    #[test]
    fn deserialises_jsonl_events() {
        let lines: Vec<JsonlEvent> = fixture("jsonl-full.txt")
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l}: {e}")))
            .collect();
        assert!(matches!(lines.first(), Some(JsonlEvent::Start { schema: 1, .. })));
        assert!(matches!(lines.last(), Some(JsonlEvent::End { exit: 0, duplicates: None })));
        assert!(lines.iter().any(|e| matches!(e, JsonlEvent::Source { .. })));
    }

    #[test]
    fn deserialises_schema_2_start() {
        let first = fixture("start-schema-2.txt").lines().next().unwrap().to_string();
        let ev: JsonlEvent = serde_json::from_str(&first).unwrap();
        assert!(matches!(ev, JsonlEvent::Start { schema: 2, .. }));
    }

    #[test]
    fn deserialises_diff_and_empty_envelope() {
        let d: DiffEnvelope = serde_json::from_str(&fixture("diff-full.json")).unwrap();
        assert_eq!(d.schema, SCHEMA);
        let e: Envelope = serde_json::from_str(&fixture("envelope-empty.json")).unwrap();
        assert!(e.packages.is_empty());
    }

    #[test]
    fn instance_id_field_wins_over_derivation() {
        // A flatpak record carrying an emitted instance_id must keep it.
        let txt = r#"{"name":"app","source":"flatpak","instance_id":"system/app/x86_64/stable","extra":{"installation":"user","ref":"app/x86_64/stable"}}"#;
        let p: Package = serde_json::from_str(txt).unwrap();
        assert_eq!(p.key().1, "system/app/x86_64/stable");
        // The same record without the field falls back to derivation.
        let p2: Package = serde_json::from_str(r#"{"name":"app","source":"flatpak","extra":{"installation":"user","ref":"app/x86_64/stable"}}"#).unwrap();
        assert_eq!(p2.key().1, "user/app/x86_64/stable");
    }

    #[test]
    fn duplicates_object_round_trips() {
        let txt = r#"{"path":["/a"],"complete":false,"groups":[{"command":"zoxide","runs":"/a/zoxide","copies":[
            {"path":"/a/zoxide","also_via":[],"state":"runs","path_index":0,"source":"loose","instance_id":"/a/zoxide","name":"zoxide","version":null},
            {"path":"/c/zoxide","also_via":["/b/zoxide"],"state":"off-path","path_index":null,"source":null,"instance_id":null,"name":"zoxide","version":"0.9.9"}]}]}"#;
        let d: Duplicates = serde_json::from_str(txt).unwrap();
        assert_eq!(d.groups[0].copies[0].key(), Some(("loose".into(), "/a/zoxide".into())));
        assert_eq!(d.groups[0].copies[1].key(), None);
        serde_json::to_string(&d).unwrap();
    }
}