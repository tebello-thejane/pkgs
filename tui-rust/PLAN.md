# pkgs-tui (Rust / ratatui) Implementation Plan

> **Status, 7 October 2026:** implemented in this crate. The plan text below was
> written against the pre-duplicates SPEC-tui (identity `(source, name)`, cache
> read from `last.json` directly, no dups view); the code follows the current
> spec instead, so these parts differ from the steps as written:
>
> - Row identity is `(source, instance_id)` read from the record's field, with a
>   transitional derivation fallback in `model::derive_instance_id` until pkgs
>   emits the field everywhere (SPEC-pkgs §6.2; review F03) and fixtures are
>   recaptured.
> - The cache comes from a `pkgs list --cached --json` child (`pkgs::run_cached`),
>   never a direct file read; the badge ages from the envelope's `generated_at`.
> - The dups view (`D`, `--view dups`) and the `duplicates` object ride on the
>   envelope and `end` event (SPEC-pkgs §6.6, §5.8).
> - `diff`/`snapshot` pass `--cached | --run ID` when the stream supplied a
>   `run_id`, and nothing for pkgs that predates it (`pkgs::Observation::Legacy`).
> - Unknown JSONL event kinds are ignored (SPEC-pkgs §6.5; review F02), and the
>   stderr pipe is drained concurrently into a bounded tail (review R07).
> - Usage errors exit 1 (clap's default 2 overridden; SPEC-tui §9).
> - The fake `pkgs` has gained no new knobs: fixtures are selected via child env
>   from the tests (SPEC-tui §11's owner is the tui-python plan).
>
> Deviations in tests: the plan's `glow` examples do not exist in the recaptured
> `envelope-full.json`; tests use `btop`/`fzf` and compute expectations from the
> record itself. The ASCII truncate_left expectation in Task 2 was miscounted in
> the plan and corrected to `.../ekphos` (10 cols: 3 ellipsis + 7 tail).


> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A ratatui terminal browser over the `pkgs` inventory that implements every requirement of `SPEC-tui.md` §4–§10: cache-first load, live `pkgs --jsonl` streaming, fuzzy filter, source checkboxes, four views, clipboard-only actions, persisted sort state.

**Architecture:** One binary crate. `pkgs.rs` owns the child process and turns its JSONL into `Event`s over an `mpsc` channel from a reader thread; `app.rs` is a pure state machine (`apply_event`, `handle_key`, `tick`) with no terminal I/O so it is unit-tested without rendering; `ui.rs` is a pure `render(&App, &mut Frame)` tested against golden buffers on `TestBackend`; `main.rs` wires clap, `ratatui::init()`, a 50 ms crossterm poll loop, and the two together.

**Tech Stack:** Rust edition 2024 (rustc 1.98 nightly on the box), ratatui 0.30 (crossterm backend), crossterm 0.29, clap 4 (derive), serde + serde_json 1, toml 0.8, dirs 6, thiserror 2, chrono 0.4, tempfile 3 (dev). Optional feature `nucleo` pulls `nucleo-matcher` 0.3 for within-tier ordering; the default build uses the hand-written subsequence scorer in Task 3, so the plan works offline.

**Spec:** `~/dev/personal/pkgs/SPEC-tui.md` (behaviour) and `~/dev/personal/pkgs/SPEC-pkgs.md` §6 (JSON contract). Executors read both.

## Global Constraints

- Crate root `~/dev/personal/pkgs/tui-rust/`, package and binary name `pkgs-tui` (SPEC-tui §3). Installed only as `~/.local/bin/pkgs-tui-rs`; never create `~/.local/bin/pkgs-tui`.
- JSON contract is SPEC-pkgs §6 schema `1`; any other `schema` value is refused (SPEC-tui §4.6).
- The TUI never executes a `commands.*` string, never runs a package manager, never edits `config.toml` (SPEC-tui §2, §8).
- Key map is exactly SPEC-tui §7–§8: `/ Esc Enter j k ↑ ↓ g G PgUp PgDn s S 1–9 Space a n N d w x u i y Y r ? q`.
- Clipboard backend order: `clip.exe` (WSL interop) → `wl-copy` → `xclip`/`xsel` → OSC 52 (SPEC-tui §8). `--clipboard clip|wl|x|osc52` forces one.
- Exit codes: 0 quit, 1 usage, 4 pkgs not found (SPEC-tui §9).
- Minimum terminal 80×24; below that sidebar and details collapse (SPEC-tui §5). `--ascii` replaces `…` and box glyphs.
- Fixtures are read from `~/dev/personal/pkgs/tui-fixtures/` (SPEC-tui §11). This plan never writes into that directory; another plan owns it.
- Tests: `cargo test` from the crate root; goldens under `tests/golden/`, regenerated only with `UPDATE_GOLDEN=1`.
- Commits: gitmoji format — `<emoji> <scope>: <Sentence-case subject>` — plus optional body. **Each commit step executes only on the developer's explicit go-ahead for that commit.** No tool-attribution trailers of any kind (`Co-Authored-By`, `Claude-Session`, generated-with lines) in any commit message.
- British spelling in all prose, help text and comments. Heredoc delimiters are never `EOF`.

## Review Focus

1. A `Package` from a newer pkgs carrying an unknown field (additive change, SPEC-pkgs §6): must deserialise, not fail. Pinned in Task 1 (`deserialises_with_unknown_fields`).
2. A `--jsonl` stream that ends without an `end` event (pkgs killed): the UI must leave pending sources marked as error, not spin forever. Pinned in Task 7 (`eof_without_end_marks_pending_sources_failed`).
3. Two packages with the same `name` in different sources (`httpx` as uv entrypoint and loose file): selection and copy must act on the highlighted one only. Pinned in Task 8 (`selection_identity_is_source_and_name`).
4. `installed_at` with a non-UTC offset (`+02:00`, this box) and a null value in the same list: `recent` must sort correctly and put nulls last, never panic. Pinned in Task 4 (`installed_sort_puts_nulls_last_across_offsets`).
5. A terminal narrower than 80 columns while the details pane is open: render must not panic on zero-width `Rect`s. Pinned in Task 10 (`renders_at_40x10_without_panic`).

---

### Task 1: Cargo scaffold, model types, fixture contract

**Files:**
- Create: `tui-rust/Cargo.toml`
- Create: `tui-rust/src/main.rs` (stub)
- Create: `tui-rust/src/model.rs`
- Create: `tui-rust/tests/common/mod.rs`
- Test: `tui-rust/src/model.rs` (inline `#[cfg(test)]`)

**Interfaces:**
- Consumes: `~/dev/personal/pkgs/tui-fixtures/envelope-full.json`, `jsonl-full.txt`, `jsonl-adapter-error.txt`, `start-schema-2.txt`, `diff-full.json`, `envelope-empty.json`, `bin/pkgs` (fake replayer, honours `PKGS_FAKE_FIXTURE`). Shapes per SPEC-pkgs §6.1–§6.5.
- Produces: `model::{Package, Commands, Source, Envelope, JsonlEvent, DiffEnvelope, DiffChanged, SnapshotResult, Key}`, `Package::key() -> Key`, `common::fixture(name) -> PathBuf`, `common::fixture_text(name) -> String`.

- [x] **Step 1: Confirm the fixtures exist (read-only)**

Run: `ls ~/dev/personal/pkgs/tui-fixtures/ ~/dev/personal/pkgs/tui-fixtures/bin/`
Expected: the six fixture files and `bin/pkgs`. If absent, stop: the Python TUI plan's Task 1 creates them; do not create them here.

- [x] **Step 2: Write `Cargo.toml`**

```toml
[package]
name = "pkgs-tui"
version = "0.1.0"
edition = "2024"
description = "Terminal browser over the pkgs inventory (SPEC-tui.md)"

[[bin]]
name = "pkgs-tui"
path = "src/main.rs"

[features]
default = []
nucleo = ["dep:nucleo-matcher"]

[dependencies]
ratatui = "0.30"
crossterm = "0.29"
clap = { version = "4", features = ["derive"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
toml = "0.8"
dirs = "6"
thiserror = "2"
chrono = "0.4"
nucleo-matcher = { version = "0.3", optional = true }

[dev-dependencies]
tempfile = "3"
```

- [x] **Step 3: Write the stub `main.rs` so the crate compiles**

```rust
mod model;

fn main() {
    println!("pkgs-tui 0.1.0");
}
```

- [x] **Step 4: Write the failing deserialisation tests in `src/model.rs`**

```rust
//! Serde types for the pkgs JSON contract (SPEC-pkgs.md §6, schema 1).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const SCHEMA: u32 = 1;

/// Identity of a row everywhere: `(source, name)` (SPEC-tui §7, §13).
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
}

fn default_scope() -> String { "user".to_string() }
fn default_basis() -> String { "unknown".to_string() }
fn default_true() -> bool { true }

impl Package {
    pub fn key(&self) -> Key { (self.source.clone(), self.name.clone()) }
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
    pub sources: Vec<Source>,
    pub packages: Vec<Package>,
}

/// One line of `pkgs --jsonl` (SPEC-pkgs §6.5).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum JsonlEvent {
    Start { schema: u32, generated_at: String, sources: Vec<Source> },
    Source { source: Source, packages: Vec<Package> },
    End { exit: i32 },
}

/// `pkgs diff --json`. Shape agreed with the pkgs plan: added/removed are full
/// packages, changed carries before and after.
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

/// `pkgs snapshot --json`.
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
        assert!(matches!(lines.last(), Some(JsonlEvent::End { exit: 0 })));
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
}
```

- [x] **Step 5: Run the tests to verify they fail to compile or fail**

Run: `cd ~/dev/personal/pkgs/tui-rust && cargo test model 2>&1 | tail -20`
Expected: compile succeeds (types are defined in the same step) and all five tests PASS. If `deserialises_full_envelope` fails on a missing field, the fixture shape and SPEC-pkgs §6.2 disagree: fix the fixture owner's plan, not this type.

- [x] **Step 6: Write the shared integration-test helper**

```rust
// tests/common/mod.rs
use std::path::PathBuf;

pub fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tui-fixtures")
}

pub fn fixture(name: &str) -> PathBuf {
    fixtures_dir().join(name)
}

pub fn fixture_text(name: &str) -> String {
    std::fs::read_to_string(fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// Path of the fake `pkgs` replayer (SPEC-tui §11).
pub fn fake_pkgs() -> PathBuf {
    fixture("bin/pkgs")
}
```

- [x] **Step 7: Run everything**

Run: `cargo test 2>&1 | tail -5`
Expected: `test result: ok. 5 passed`.

- [x] **Step 8: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/Cargo.toml tui-rust/src tui-rust/tests
git commit -m "feat(tui-rust): scaffold crate and pkgs schema 1 model types"
```

---

### Task 2: `timefmt` — relative time, `~` abbreviation, left truncation

**Files:**
- Create: `tui-rust/src/timefmt.rs`
- Modify: `tui-rust/src/main.rs` (add `mod timefmt;`)

**Interfaces:**
- Produces: `timefmt::parse_iso(&str) -> Option<DateTime<Utc>>`, `timefmt::relative(Option<&str>, now: DateTime<Utc>) -> String` (`5h ago`, `6d ago`, `2y ago`, `–`), `timefmt::absolute_local(&str) -> String` (`23 Sep 2026 10:44`), `timefmt::abbreviate_home(&str, home: &Path) -> String`, `timefmt::truncate_left(&str, width: usize, ascii: bool) -> String`.

- [x] **Step 1: Write the failing table-driven tests**

```rust
// src/timefmt.rs
use chrono::{DateTime, Local, Utc};
use std::path::Path;

pub fn parse_iso(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|d| d.with_timezone(&Utc))
}

pub fn relative(iso: Option<&str>, now: DateTime<Utc>) -> String {
    todo!()
}

pub fn absolute_local(iso: &str) -> String {
    todo!()
}

pub fn abbreviate_home(path: &str, home: &Path) -> String {
    todo!()
}

pub fn truncate_left(s: &str, width: usize, ascii: bool) -> String {
    todo!()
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
    fn absolute_local_renders_day_month_year_time() {
        // Rendered in the local zone; the test only pins the shape.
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
        assert_eq!(truncate_left("~/.cargo/bin/ekphos", 10, true), "...ekphos");
        assert_eq!(truncate_left("abc", 0, false), "");
        assert_eq!(truncate_left("abcdef", 1, false), "…");
    }
}
```

- [x] **Step 2: Run to verify failure**

Run: `cargo test timefmt 2>&1 | grep -E "panicked|test result"`
Expected: panics with `not yet implemented`, `test result: FAILED`.

- [x] **Step 3: Implement**

```rust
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
```

- [x] **Step 4: Run to verify pass**

Run: `cargo test timefmt 2>&1 | grep "test result"`
Expected: `test result: ok. 4 passed`.

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/timefmt.rs tui-rust/src/main.rs
git commit -m "feat(tui-rust): relative time, home abbreviation and left truncation"
```

---

### Task 3: `filter` — fuzzy ranking and source checkboxes

**Files:**
- Create: `tui-rust/src/filter.rs`
- Modify: `tui-rust/src/main.rs` (add `mod filter;`)

**Interfaces:**
- Consumes: `model::Package`.
- Produces: `filter::Tier` (`Exact < Prefix < Substring < Subsequence`, lower is better), `filter::match_tier(query: &str, candidate: &str) -> Option<Tier>`, `filter::rank(query: &str, pkg: &Package) -> Option<Tier>` (best over `name` and each `bins[]`), `filter::subsequence_score(query, candidate) -> Option<u32>` (hand-written; nucleo behind feature).

- [x] **Step 1: Write the failing tests**

```rust
// src/filter.rs
//! Fuzzy filter per SPEC-tui §7: case-insensitive subsequence, ranked
//! exact > prefix > substring > subsequence, over `name` and `bins[]`.

use crate::model::Package;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Exact = 0,
    Prefix = 1,
    Substring = 2,
    Subsequence = 3,
}

pub fn match_tier(query: &str, candidate: &str) -> Option<Tier> {
    todo!()
}

pub fn rank(query: &str, pkg: &Package) -> Option<Tier> {
    todo!()
}

/// Hand-written subsequence scorer: Some(gaps) when every query char appears
/// in order in the candidate; fewer gaps is better. Always compiled so the
/// build works offline; the `nucleo` feature only refines within-tier order.
pub fn subsequence_score(query: &str, candidate: &str) -> Option<u32> {
    todo!()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str, bins: &[&str]) -> Package {
        serde_json::from_value(serde_json::json!({
            "name": name, "source": "t", "bins": bins,
        })).unwrap()
    }

    #[test]
    fn tier_table() {
        let cases = [
            ("ekphos", "ekphos", Some(Tier::Exact)),
            ("EKPHOS", "ekphos", Some(Tier::Exact)),
            ("ekp", "ekphos", Some(Tier::Prefix)),
            ("pho", "ekphos", Some(Tier::Substring)),
            ("eps", "ekphos", Some(Tier::Subsequence)),
            ("cmn", "claude-monitor", Some(Tier::Subsequence)),
            ("xyz", "ekphos", None),
            ("", "ekphos", Some(Tier::Prefix)),
            ("ekphosx", "ekphos", None),
        ];
        for (q, c, want) in cases {
            assert_eq!(match_tier(q, c), want, "{q} vs {c}");
        }
    }

    #[test]
    fn rank_uses_best_of_name_and_bins() {
        let p = pkg("claude-monitor", &["ccm", "ccmonitor", "claude-code-monitor"]);
        assert_eq!(rank("ccm", &p), Some(Tier::Exact));
        assert_eq!(rank("claude", &p), Some(Tier::Prefix));
        assert_eq!(rank("zzz", &p), None);
        assert_eq!(rank("", &p), Some(Tier::Prefix));
    }

    #[test]
    fn subsequence_score_prefers_fewer_gaps() {
        assert_eq!(subsequence_score("abc", "abc"), Some(0));
        assert!(subsequence_score("abc", "aXbXc") > subsequence_score("abc", "abc"));
        assert_eq!(subsequence_score("abd", "abc"), None);
    }
}
```

- [x] **Step 2: Run to verify failure**

Run: `cargo test filter 2>&1 | grep -E "panicked|test result"`
Expected: `not yet implemented`, FAILED.

- [x] **Step 3: Implement**

```rust
pub fn match_tier(query: &str, candidate: &str) -> Option<Tier> {
    let q = query.to_lowercase();
    let c = candidate.to_lowercase();
    if q.is_empty() {
        return Some(Tier::Prefix);
    }
    if c == q {
        return Some(Tier::Exact);
    }
    if c.starts_with(&q) {
        return Some(Tier::Prefix);
    }
    if c.contains(&q) {
        return Some(Tier::Substring);
    }
    subsequence_score(&q, &c).map(|_| Tier::Subsequence)
}

pub fn rank(query: &str, pkg: &Package) -> Option<Tier> {
    std::iter::once(pkg.name.as_str())
        .chain(pkg.bins.iter().map(String::as_str))
        .filter_map(|c| match_tier(query, c))
        .min()
}

pub fn subsequence_score(query: &str, candidate: &str) -> Option<u32> {
    let mut gaps = 0u32;
    let mut cand = candidate.chars().flat_map(char::to_lowercase).peekable();
    for qc in query.chars().flat_map(char::to_lowercase) {
        let mut found = false;
        while let Some(cc) = cand.next() {
            if cc == qc {
                found = true;
                break;
            }
            gaps += 1;
        }
        if !found {
            return None;
        }
    }
    Some(gaps)
}

#[cfg(feature = "nucleo")]
pub fn nucleo_score(query: &str, candidate: &str) -> Option<u32> {
    use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
    use nucleo_matcher::{Config, Matcher, Utf32Str};
    let mut matcher = Matcher::new(Config::DEFAULT);
    let pat = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
    let mut buf = Vec::new();
    pat.score(Utf32Str::new(candidate, &mut buf), &mut matcher)
}
```

- [x] **Step 4: Run to verify pass**

Run: `cargo test filter 2>&1 | grep "test result"`
Expected: `ok. 3 passed`.

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/filter.rs tui-rust/src/main.rs
git commit -m "feat(tui-rust): tiered fuzzy matcher over name and bins"
```

---

### Task 4: `sort` — sort keys and comparators

**Files:**
- Create: `tui-rust/src/sort.rs`
- Modify: `tui-rust/src/main.rs` (add `mod sort;`)

**Interfaces:**
- Consumes: `model::Package`, `timefmt::parse_iso`.
- Produces: `sort::SortKey { Name, Installed, Source, Version }` with `SortKey::next(self) -> SortKey`, `SortKey::label(self) -> &'static str`, `SortKey::from_str`, `sort::compare(key, &Package, &Package) -> Ordering`.

- [x] **Step 1: Write the failing tests**

```rust
// src/sort.rs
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
        todo!()
    }
    pub fn label(self) -> &'static str {
        todo!()
    }
}

impl std::str::FromStr for SortKey {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        todo!()
    }
}

pub fn compare(key: SortKey, a: &Package, b: &Package) -> Ordering {
    todo!()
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
        let mut v = vec![a.clone(), b.clone(), c.clone()];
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
        let mut v = vec![none.clone(), older_utc.clone(), bad.clone(), newest.clone()];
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
        let mut v = vec![a.clone(), b.clone(), c.clone()];
        v.sort_by(|x, y| compare(SortKey::Source, x, y));
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["z", "a", "b"]);
        v.sort_by(|x, y| compare(SortKey::Version, x, y));
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), vec!["z", "b", "a"]);
    }
}
```

- [x] **Step 2: Run to verify failure**

Run: `cargo test sort:: 2>&1 | grep -E "panicked|test result"`
Expected: FAILED on `not yet implemented`.

- [x] **Step 3: Implement**

```rust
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
```

- [x] **Step 4: Run to verify pass**

Run: `cargo test sort:: 2>&1 | grep "test result"`
Expected: `ok. 4 passed`.

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/sort.rs tui-rust/src/main.rs
git commit -m "feat(tui-rust): sort key cycle and comparators with nulls last"
```

---

### Task 5: `clipboard` — backend selection and a recording double

**Files:**
- Create: `tui-rust/src/clipboard.rs`
- Modify: `tui-rust/src/main.rs` (add `mod clipboard;`)

**Interfaces:**
- Produces: `trait Clipboard { fn copy(&mut self, text: &str) -> Result<(), String>; fn name(&self) -> &'static str; }`, `clipboard::Backend { Clip, Wl, X, Osc52 }` with `FromStr` (`clip|wl|x|osc52`), `clipboard::Env { wsl_interop: bool, wayland_display: bool, display: bool, has: fn(&str)->bool }`, `clipboard::choose(&Env) -> Backend` (order SPEC-tui §8), `clipboard::open(Backend) -> Box<dyn Clipboard>`, `clipboard::Recording` (test double with `pub copied: Vec<String>`).

- [x] **Step 1: Write the failing tests**

```rust
// src/clipboard.rs
//! Clipboard backends in SPEC-tui §8 order. Text is copied, never executed.

use std::io::Write;
use std::process::{Command, Stdio};

pub trait Clipboard {
    fn copy(&mut self, text: &str) -> Result<(), String>;
    fn name(&self) -> &'static str;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Clip,
    Wl,
    X,
    Osc52,
}

impl std::str::FromStr for Backend {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "clip" => Ok(Backend::Clip),
            "wl" => Ok(Backend::Wl),
            "x" => Ok(Backend::X),
            "osc52" => Ok(Backend::Osc52),
            o => Err(format!("unknown clipboard backend {o:?} (clip|wl|x|osc52)")),
        }
    }
}

/// Everything `choose` looks at, injectable for tests.
pub struct Env {
    pub wsl_interop: bool,
    pub wayland_display: bool,
    pub display: bool,
    pub has: Box<dyn Fn(&str) -> bool>,
}

impl Env {
    pub fn detect() -> Env {
        todo!()
    }
}

pub fn choose(env: &Env) -> Backend {
    todo!()
}

pub fn open(backend: Backend) -> Box<dyn Clipboard> {
    todo!()
}

#[derive(Default)]
pub struct Recording {
    pub copied: Vec<String>,
}

impl Clipboard for Recording {
    fn copy(&mut self, text: &str) -> Result<(), String> {
        self.copied.push(text.to_string());
        Ok(())
    }
    fn name(&self) -> &'static str { "recording" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(wsl: bool, wl: bool, x: bool, present: &'static [&'static str]) -> Env {
        Env {
            wsl_interop: wsl,
            wayland_display: wl,
            display: x,
            has: Box::new(move |b| present.contains(&b)),
        }
    }

    #[test]
    fn choose_follows_spec_order() {
        assert_eq!(choose(&env(true, true, true, &["/mnt/c/Windows/System32/clip.exe", "wl-copy", "xclip"])), Backend::Clip);
        assert_eq!(choose(&env(false, true, true, &["wl-copy", "xclip"])), Backend::Wl);
        assert_eq!(choose(&env(false, true, true, &["xclip"])), Backend::X);
        assert_eq!(choose(&env(false, false, true, &["xsel"])), Backend::X);
        assert_eq!(choose(&env(false, false, false, &["xclip"])), Backend::Osc52);
        assert_eq!(choose(&env(true, false, false, &[])), Backend::Osc52);
    }

    #[test]
    fn backend_parses() {
        assert_eq!("clip".parse::<Backend>(), Ok(Backend::Clip));
        assert!("pbcopy".parse::<Backend>().is_err());
    }

    #[test]
    fn recording_double_records() {
        let mut r = Recording::default();
        r.copy("sudo snap remove glow").unwrap();
        assert_eq!(r.copied, vec!["sudo snap remove glow"]);
    }

    #[test]
    fn osc52_encodes_base64() {
        let mut sink = Vec::new();
        Osc52 { out: &mut sink }.copy("hi").unwrap();
        assert_eq!(String::from_utf8(sink).unwrap(), "\x1b]52;c;aGk=\x07");
    }
}
```

- [x] **Step 2: Run to verify failure**

Run: `cargo test clipboard 2>&1 | grep -E "error|panicked|test result" | head`
Expected: compile error, `Osc52` not defined.

- [x] **Step 3: Implement**

```rust
const CLIP_EXE: &str = "/mnt/c/Windows/System32/clip.exe";

fn on_path(bin: &str) -> bool {
    if bin.starts_with('/') {
        return std::path::Path::new(bin).is_file();
    }
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
}

impl Env {
    pub fn detect() -> Env {
        Env {
            wsl_interop: std::path::Path::new("/proc/sys/fs/binfmt_misc/WSLInterop").exists()
                || std::env::var_os("WSL_INTEROP").is_some(),
            wayland_display: std::env::var_os("WAYLAND_DISPLAY").is_some(),
            display: std::env::var_os("DISPLAY").is_some(),
            has: Box::new(on_path),
        }
    }
}

pub fn choose(env: &Env) -> Backend {
    if env.wsl_interop && (env.has)(CLIP_EXE) {
        Backend::Clip
    } else if env.wayland_display && (env.has)("wl-copy") {
        Backend::Wl
    } else if env.display && ((env.has)("xclip") || (env.has)("xsel")) {
        Backend::X
    } else {
        Backend::Osc52
    }
}

struct Piped {
    argv: &'static [&'static str],
    name: &'static str,
}

impl Clipboard for Piped {
    fn copy(&mut self, text: &str) -> Result<(), String> {
        let mut child = Command::new(self.argv[0])
            .args(&self.argv[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("{}: {e}", self.argv[0]))?;
        child.stdin.take().ok_or("no stdin")?
            .write_all(text.trim_end_matches('\n').as_bytes())
            .map_err(|e| e.to_string())?;
        let status = child.wait().map_err(|e| e.to_string())?;
        if status.success() { Ok(()) } else { Err(format!("{} exited {status}", self.argv[0])) }
    }
    fn name(&self) -> &'static str { self.name }
}

pub struct Osc52<W: Write> {
    pub out: W,
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        s.push(T[(n >> 18 & 63) as usize] as char);
        s.push(T[(n >> 12 & 63) as usize] as char);
        s.push(if chunk.len() > 1 { T[(n >> 6 & 63) as usize] as char } else { '=' });
        s.push(if chunk.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
    }
    s
}

impl<W: Write> Clipboard for Osc52<W> {
    fn copy(&mut self, text: &str) -> Result<(), String> {
        write!(self.out, "\x1b]52;c;{}\x07", base64(text.as_bytes())).map_err(|e| e.to_string())?;
        self.out.flush().map_err(|e| e.to_string())
    }
    fn name(&self) -> &'static str { "osc52" }
}

pub fn open(backend: Backend) -> Box<dyn Clipboard> {
    match backend {
        Backend::Clip => Box::new(Piped { argv: &[CLIP_EXE], name: "clip.exe" }),
        Backend::Wl => Box::new(Piped { argv: &["wl-copy"], name: "wl-copy" }),
        Backend::X => {
            if on_path("xclip") {
                Box::new(Piped { argv: &["xclip", "-selection", "clipboard"], name: "xclip" })
            } else {
                Box::new(Piped { argv: &["xsel", "--clipboard", "--input"], name: "xsel" })
            }
        }
        Backend::Osc52 => Box::new(Osc52 { out: std::io::stdout() }),
    }
}
```

- [x] **Step 4: Run to verify pass**

Run: `cargo test clipboard 2>&1 | grep "test result"`
Expected: `ok. 4 passed`.

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/clipboard.rs tui-rust/src/main.rs
git commit -m "feat(tui-rust): clipboard backends in spec order with recording double"
```

---

### Task 6: `state` — `state.toml` round-trip

**Files:**
- Create: `tui-rust/src/state.rs`
- Modify: `tui-rust/src/main.rs` (add `mod state;`)

**Interfaces:**
- Consumes: `sort::SortKey`.
- Produces: `state::RecentWindow { H1, H24, D7, D30, All }` with `next()`, `label()`, `seconds() -> Option<i64>`, `FromStr` (`1h|24h|7d|30d|all`); `state::State { sort_all, sort_recent, sort_diff: SortKey, sidebar_visible: bool, recent_window: RecentWindow }` with `Default`, `State::path() -> Option<PathBuf>` (`$XDG_STATE_HOME/pkgs-tui/state.toml`, default `~/.local/state/…`), `State::load(&Path) -> State` (corrupt or missing → default), `State::save(&self, &Path) -> std::io::Result<()>`.

- [x] **Step 1: Write the failing tests**

```rust
// src/state.rs
//! Persisted UI state (SPEC-tui §7): sort per view, sidebar visibility,
//! recent window. Optional; missing or corrupt files are ignored.

use crate::sort::SortKey;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecentWindow {
    #[serde(rename = "1h")]
    H1,
    #[serde(rename = "24h")]
    H24,
    #[serde(rename = "7d")]
    D7,
    #[serde(rename = "30d")]
    D30,
    All,
}

impl RecentWindow {
    pub fn next(self) -> Self {
        todo!()
    }
    pub fn label(self) -> &'static str {
        todo!()
    }
    pub fn seconds(self) -> Option<i64> {
        todo!()
    }
}

impl std::str::FromStr for RecentWindow {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        todo!()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub sort_all: SortKey,
    pub sort_recent: SortKey,
    pub sort_diff: SortKey,
    pub sidebar_visible: bool,
    pub recent_window: RecentWindow,
}

impl Default for State {
    fn default() -> Self {
        State {
            sort_all: SortKey::Name,
            sort_recent: SortKey::Installed,
            sort_diff: SortKey::Source,
            sidebar_visible: true,
            recent_window: RecentWindow::D7,
        }
    }
}

impl State {
    pub fn path() -> Option<PathBuf> {
        todo!()
    }
    pub fn load(path: &Path) -> State {
        todo!()
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        todo!()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_cycle_and_seconds() {
        assert_eq!(RecentWindow::H1.next(), RecentWindow::H24);
        assert_eq!(RecentWindow::All.next(), RecentWindow::H1);
        assert_eq!(RecentWindow::D7.seconds(), Some(7 * 86_400));
        assert_eq!(RecentWindow::All.seconds(), None);
        assert_eq!("24h".parse::<RecentWindow>(), Ok(RecentWindow::H24));
        assert!("2w".parse::<RecentWindow>().is_err());
    }

    #[test]
    fn round_trips_through_toml() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("nested/state.toml");
        let s = State { sort_all: SortKey::Installed, sidebar_visible: false, recent_window: RecentWindow::H1, ..State::default() };
        s.save(&p).unwrap();
        assert_eq!(State::load(&p), s);
    }

    #[test]
    fn missing_or_corrupt_is_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(State::load(&dir.path().join("nope.toml")), State::default());
        let bad = dir.path().join("bad.toml");
        std::fs::write(&bad, "sort_all = 17\n[[[").unwrap();
        assert_eq!(State::load(&bad), State::default());
    }

    #[test]
    fn partial_file_fills_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.toml");
        std::fs::write(&p, "sidebar_visible = false\n").unwrap();
        let s = State::load(&p);
        assert!(!s.sidebar_visible);
        assert_eq!(s.sort_all, SortKey::Name);
    }
}
```

- [x] **Step 2: Run to verify failure**

Run: `cargo test state 2>&1 | grep -E "panicked|test result"`
Expected: FAILED on `not yet implemented`.

- [x] **Step 3: Implement**

```rust
impl RecentWindow {
    pub fn next(self) -> Self {
        match self {
            RecentWindow::H1 => RecentWindow::H24,
            RecentWindow::H24 => RecentWindow::D7,
            RecentWindow::D7 => RecentWindow::D30,
            RecentWindow::D30 => RecentWindow::All,
            RecentWindow::All => RecentWindow::H1,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            RecentWindow::H1 => "1h",
            RecentWindow::H24 => "24h",
            RecentWindow::D7 => "7d",
            RecentWindow::D30 => "30d",
            RecentWindow::All => "all",
        }
    }
    pub fn seconds(self) -> Option<i64> {
        match self {
            RecentWindow::H1 => Some(3_600),
            RecentWindow::H24 => Some(86_400),
            RecentWindow::D7 => Some(7 * 86_400),
            RecentWindow::D30 => Some(30 * 86_400),
            RecentWindow::All => None,
        }
    }
}

impl std::str::FromStr for RecentWindow {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "1h" => Ok(RecentWindow::H1),
            "24h" => Ok(RecentWindow::H24),
            "7d" => Ok(RecentWindow::D7),
            "30d" => Ok(RecentWindow::D30),
            "all" => Ok(RecentWindow::All),
            o => Err(format!("unknown window {o:?} (1h|24h|7d|30d|all)")),
        }
    }
}

impl State {
    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|h| h.join(".local/state")))?;
        Some(base.join("pkgs-tui").join("state.toml"))
    }

    pub fn load(path: &Path) -> State {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let body = toml::to_string(self).map_err(std::io::Error::other)?;
        std::fs::write(path, body)
    }
}
```

- [x] **Step 4: Run to verify pass**

Run: `cargo test state 2>&1 | grep "test result"`
Expected: `ok. 4 passed`.

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/state.rs tui-rust/src/main.rs
git commit -m "feat(tui-rust): persisted sort, sidebar and recent-window state"
```

---

### Task 7: `pkgs` — locate, cache, streaming reader, diff and snapshot

**Files:**
- Create: `tui-rust/src/pkgs.rs`
- Modify: `tui-rust/src/main.rs` (add `mod pkgs;`)
- Test: `tui-rust/tests/pkgs_process.rs`

**Interfaces:**
- Consumes: `model::*`, `tests/common`, fake `tui-fixtures/bin/pkgs` (env `PKGS_FAKE_FIXTURE=<fixture file name>`; exits with the code the fixture's `end` event or a `# exit N` first-line comment names; `--cached --json` prints `envelope-*.json`; `diff --json` prints `diff-full.json` or exits 3 when `PKGS_FAKE_NO_SNAPSHOT=1`; `snapshot --json` prints `{"schema":1,"id":"20260923T154012","path":"…"}`).
- Produces:
  ```rust
  pub enum PkgsError { NotFound(String), Spawn(String), Schema(u32), Failed { code: i32, stderr: String }, NoSnapshot, Parse(String) }
  pub fn locate(explicit: Option<&Path>) -> Result<PathBuf, PkgsError>   // --pkgs-bin > $PKGS_BIN > PATH
  pub fn cache_path() -> Option<PathBuf>                                   // $XDG_CACHE_HOME/pkgs/last.json
  pub fn load_cache(path: &Path) -> Result<Option<(Envelope, SystemTime)>, PkgsError>   // Ok(None) when absent
  pub enum Event { Start { sources: Vec<Source> }, Source { source: Source, packages: Vec<Package> }, End { exit: i32 }, Malformed(String), Schema(u32), Eof, Failed { code: i32, stderr: String } }
  pub fn spawn_jsonl(bin: &Path, tx: Sender<Event>) -> Result<JoinHandle<()>, PkgsError>
  pub fn run_diff(bin: &Path) -> Result<DiffEnvelope, PkgsError>          // exit 3 -> NoSnapshot
  pub fn run_snapshot(bin: &Path) -> Result<SnapshotResult, PkgsError>
  ```

- [x] **Step 1: Write the failing integration tests**

```rust
// tests/pkgs_process.rs
mod common;

use pkgs_tui::model::SCHEMA;
use pkgs_tui::pkgs::{self, Event, PkgsError};
use std::sync::mpsc;
use std::time::Duration;

fn drain(fixture: &str) -> Vec<Event> {
    unsafe { std::env::set_var("PKGS_FAKE_FIXTURE", fixture) };
    let (tx, rx) = mpsc::channel();
    let handle = pkgs::spawn_jsonl(&common::fake_pkgs(), tx).expect("spawn fake pkgs");
    let mut got = Vec::new();
    while let Ok(ev) = rx.recv_timeout(Duration::from_secs(5)) {
        let last = matches!(ev, Event::Eof | Event::Failed { .. });
        got.push(ev);
        if last { break; }
    }
    handle.join().unwrap();
    got
}

#[test]
fn full_stream_yields_start_sources_end_eof() {
    let evs = drain("jsonl-full.txt");
    assert!(matches!(evs.first(), Some(Event::Start { .. })));
    assert!(evs.iter().any(|e| matches!(e, Event::Source { .. })));
    assert!(evs.iter().any(|e| matches!(e, Event::End { exit: 0 })));
    assert!(matches!(evs.last(), Some(Event::Eof)));
}

#[test]
fn adapter_error_stream_is_exit_2_not_failure() {
    let evs = drain("jsonl-adapter-error.txt");
    assert!(evs.iter().any(|e| matches!(e, Event::Source { source, .. } if source.error.is_some())));
    assert!(evs.iter().any(|e| matches!(e, Event::End { exit: 2 })));
    assert!(!evs.iter().any(|e| matches!(e, Event::Failed { .. })));
}

#[test]
fn schema_2_start_is_reported_and_stream_stops() {
    let evs = drain("start-schema-2.txt");
    assert!(matches!(evs.first(), Some(Event::Schema(2))));
    assert!(!evs.iter().any(|e| matches!(e, Event::Source { .. })));
}

#[test]
fn malformed_line_is_reported_and_stream_continues() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("bad.txt");
    let full = common::fixture_text("jsonl-full.txt");
    let mut lines: Vec<&str> = full.lines().collect();
    lines.insert(1, "{this is not json");
    std::fs::write(&f, lines.join("\n")).unwrap();
    let evs = drain(f.to_str().unwrap());
    assert!(evs.iter().any(|e| matches!(e, Event::Malformed(_))));
    assert!(evs.iter().any(|e| matches!(e, Event::End { .. })));
}

#[test]
fn eof_without_end_marks_pending_sources_failed() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("cut.txt");
    let full = common::fixture_text("jsonl-full.txt");
    let cut: Vec<&str> = full.lines().take(2).collect();
    std::fs::write(&f, cut.join("\n")).unwrap();
    let evs = drain(f.to_str().unwrap());
    assert!(!evs.iter().any(|e| matches!(e, Event::End { .. })));
    assert!(matches!(evs.last(), Some(Event::Eof)));
}

#[test]
fn locate_prefers_explicit_then_env_then_path() {
    let fake = common::fake_pkgs();
    assert_eq!(pkgs::locate(Some(&fake)).unwrap(), fake);
    unsafe { std::env::set_var("PKGS_BIN", &fake) };
    assert_eq!(pkgs::locate(None).unwrap(), fake);
    unsafe { std::env::remove_var("PKGS_BIN") };
    let missing = std::path::Path::new("/nonexistent/pkgs");
    assert!(matches!(pkgs::locate(Some(missing)), Err(PkgsError::NotFound(_))));
}

#[test]
fn cache_load_absent_ok_schema_mismatch_err() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(pkgs::load_cache(&dir.path().join("last.json")), Ok(None)));
    let good = dir.path().join("good.json");
    std::fs::copy(common::fixture("envelope-full.json"), &good).unwrap();
    let (env, _mtime) = pkgs::load_cache(&good).unwrap().unwrap();
    assert_eq!(env.schema, SCHEMA);
    let bad = dir.path().join("bad.json");
    std::fs::write(&bad, r#"{"schema":2,"generated_at":"x","sources":[],"packages":[]}"#).unwrap();
    assert!(matches!(pkgs::load_cache(&bad), Err(PkgsError::Schema(2))));
}

#[test]
fn diff_and_snapshot_round_trip_and_exit_3() {
    unsafe { std::env::remove_var("PKGS_FAKE_NO_SNAPSHOT") };
    let d = pkgs::run_diff(&common::fake_pkgs()).unwrap();
    assert_eq!(d.schema, SCHEMA);
    let s = pkgs::run_snapshot(&common::fake_pkgs()).unwrap();
    assert!(!s.id.is_empty());
    unsafe { std::env::set_var("PKGS_FAKE_NO_SNAPSHOT", "1") };
    assert!(matches!(pkgs::run_diff(&common::fake_pkgs()), Err(PkgsError::NoSnapshot)));
    unsafe { std::env::remove_var("PKGS_FAKE_NO_SNAPSHOT") };
}
```

Integration tests need a library target. Add to `Cargo.toml`:

```toml
[lib]
name = "pkgs_tui"
path = "src/lib.rs"
```

and create `src/lib.rs`:

```rust
pub mod clipboard;
pub mod filter;
pub mod model;
pub mod pkgs;
pub mod sort;
pub mod state;
pub mod timefmt;
```

Then `src/main.rs` drops its `mod` lines and uses `pkgs_tui::…` paths. (Tasks 8–10 add `app` and `ui` to `lib.rs`.)

- [x] **Step 2: Run to verify failure**

Run: `cargo test --test pkgs_process 2>&1 | grep -E "^error|test result" | head`
Expected: compile error, `pkgs` module missing.

- [x] **Step 3: Implement `src/pkgs.rs`**

```rust
//! The only place that talks to the `pkgs` executable (SPEC-tui §4).

use crate::model::{DiffEnvelope, Envelope, JsonlEvent, Package, SnapshotResult, Source, SCHEMA};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::SystemTime;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PkgsError {
    #[error("pkgs not found: {0}")]
    NotFound(String),
    #[error("could not start pkgs: {0}")]
    Spawn(String),
    #[error("pkgs schema {0}, this TUI speaks {SCHEMA}")]
    Schema(u32),
    #[error("pkgs failed: {stderr}")]
    Failed { code: i32, stderr: String },
    #[error("No snapshot yet. Press w to write one.")]
    NoSnapshot,
    #[error("could not parse pkgs output: {0}")]
    Parse(String),
}

#[derive(Debug)]
pub enum Event {
    Start { sources: Vec<Source> },
    Source { source: Source, packages: Vec<Package> },
    End { exit: i32 },
    Malformed(String),
    Schema(u32),
    Eof,
    Failed { code: i32, stderr: String },
}

pub fn locate(explicit: Option<&Path>) -> Result<PathBuf, PkgsError> {
    if let Some(p) = explicit {
        return if p.is_file() { Ok(p.to_path_buf()) } else { Err(PkgsError::NotFound(p.display().to_string())) };
    }
    if let Some(p) = std::env::var_os("PKGS_BIN") {
        let p = PathBuf::from(p);
        return if p.is_file() { Ok(p) } else { Err(PkgsError::NotFound(p.display().to_string())) };
    }
    std::env::var_os("PATH")
        .and_then(|paths| std::env::split_paths(&paths).map(|d| d.join("pkgs")).find(|c| c.is_file()))
        .ok_or_else(|| PkgsError::NotFound("pkgs not on PATH".to_string()))
}

pub fn cache_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".cache")))?;
    Some(base.join("pkgs").join("last.json"))
}

pub fn load_cache(path: &Path) -> Result<Option<(Envelope, SystemTime)>, PkgsError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(PkgsError::Parse(e.to_string())),
    };
    let env: Envelope = serde_json::from_str(&text).map_err(|e| PkgsError::Parse(e.to_string()))?;
    if env.schema != SCHEMA {
        return Err(PkgsError::Schema(env.schema));
    }
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
    Ok(Some((env, mtime)))
}

pub fn spawn_jsonl(bin: &Path, tx: Sender<Event>) -> Result<JoinHandle<()>, PkgsError> {
    let mut child = Command::new(bin)
        .arg("--jsonl")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| PkgsError::Spawn(format!("{}: {e}", bin.display())))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let mut stderr = child.stderr.take().expect("piped stderr");
    Ok(std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        let mut saw_end = false;
        for line in reader.lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<JsonlEvent>(&line) {
                Ok(JsonlEvent::Start { schema, sources, .. }) => {
                    if schema != SCHEMA {
                        let _ = tx.send(Event::Schema(schema));
                        let _ = child.kill();
                        break;
                    }
                    let _ = tx.send(Event::Start { sources });
                }
                Ok(JsonlEvent::Source { source, packages }) => {
                    let _ = tx.send(Event::Source { source, packages });
                }
                Ok(JsonlEvent::End { exit }) => {
                    saw_end = true;
                    let _ = tx.send(Event::End { exit });
                }
                Err(e) => {
                    let _ = tx.send(Event::Malformed(format!("{e}: {}", line.chars().take(80).collect::<String>())));
                }
            }
        }
        let status = child.wait().ok();
        let code = status.and_then(|s| s.code()).unwrap_or(-1);
        if !saw_end && code != 0 && code != 2 {
            let mut err = String::new();
            let _ = stderr.read_to_string(&mut err);
            let first = err.lines().next().unwrap_or("").to_string();
            let _ = tx.send(Event::Failed { code, stderr: first });
        } else {
            let _ = tx.send(Event::Eof);
        }
    }))
}

fn run_json<T: serde::de::DeserializeOwned>(bin: &Path, args: &[&str]) -> Result<(i32, Result<T, String>, String), PkgsError> {
    let out = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| PkgsError::Spawn(format!("{}: {e}", bin.display())))?;
    let code = out.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("").to_string();
    let parsed = serde_json::from_slice::<T>(&out.stdout).map_err(|e| e.to_string());
    Ok((code, parsed, stderr))
}

pub fn run_diff(bin: &Path) -> Result<DiffEnvelope, PkgsError> {
    let (code, parsed, stderr) = run_json::<DiffEnvelope>(bin, &["diff", "--json"])?;
    match code {
        3 => Err(PkgsError::NoSnapshot),
        0 | 2 => {
            let d = parsed.map_err(PkgsError::Parse)?;
            if d.schema != SCHEMA { Err(PkgsError::Schema(d.schema)) } else { Ok(d) }
        }
        _ => Err(PkgsError::Failed { code, stderr }),
    }
}

pub fn run_snapshot(bin: &Path) -> Result<SnapshotResult, PkgsError> {
    let (code, parsed, stderr) = run_json::<SnapshotResult>(bin, &["snapshot", "--json"])?;
    match code {
        0 | 2 => parsed.map_err(PkgsError::Parse),
        _ => Err(PkgsError::Failed { code, stderr }),
    }
}
```

- [x] **Step 4: Run to verify pass**

Run: `cargo test --test pkgs_process 2>&1 | grep "test result"`
Expected: `ok. 8 passed`. If `schema_2_start_is_reported_and_stream_stops` hangs, the fake replayer ignores SIGKILL while sleeping: the fixture has one line, so it should not; check `PKGS_FAKE_FIXTURE` is exported to the child (it is inherited).

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/Cargo.toml tui-rust/src/lib.rs tui-rust/src/main.rs tui-rust/src/pkgs.rs tui-rust/tests
git commit -m "feat(tui-rust): pkgs process layer with streaming events, cache, diff and snapshot"
```

---

### Task 8: `app` — state machine, load events, filter, sort, selection, sidebar

**Files:**
- Create: `tui-rust/src/app.rs`
- Modify: `tui-rust/src/lib.rs` (add `pub mod app;`)

**Interfaces:**
- Consumes: everything from Tasks 1–7.
- Produces:
  ```rust
  pub enum View { All, Recent, Diff, Help }
  pub enum Focus { Table, Filter, Sidebar }
  pub enum SourceState { Pending, Done, Error(String), Unavailable }
  pub struct SourceRow { pub id: String, pub label: String, pub checked: bool, pub count: Option<u64>, pub state: SourceState }
  pub enum Freshness { Live, Cached(SystemTime), None }
  pub struct Row<'a> { pub pkg: &'a Package, pub tier: Tier, pub change: Option<String>, pub confirmed: bool }
  pub struct Confirm { pub prompt: String, pub action: ConfirmAction }   pub enum ConfirmAction { Snapshot }
  pub struct App { pub packages: Vec<Package>, pub confirmed: HashSet<Key>, pub sources: Vec<SourceRow>, pub filter: String, pub focus: Focus, pub view: View, pub state: State, pub selected: Option<Key>, pub sidebar_cursor: usize, pub details_visible: bool, pub diff: Option<DiffEnvelope>, pub diff_error: Option<String>, pub removed: Vec<Package>, pub toast: Option<(String, Instant)>, pub freshness: Freshness, pub status_error: Option<String>, pub confirm: Option<Confirm>, pub clipboard: Box<dyn Clipboard>, pub should_quit: bool, pub ascii: bool, pub now: DateTime<Utc>, pub pkgs_bin: PathBuf, pub state_path: Option<PathBuf>, pub live_done: bool, pub reload_requested: bool, pub write_snapshot_requested: bool, pub diff_requested: bool }
  impl App {
      pub fn new(clipboard: Box<dyn Clipboard>, state: State, pkgs_bin: PathBuf, state_path: Option<PathBuf>) -> App
      pub fn load_cache(&mut self, env: Envelope, mtime: SystemTime)
      pub fn apply_event(&mut self, ev: Event)
      pub fn handle_key(&mut self, key: KeyEvent)
      pub fn tick(&mut self, now: Instant)                   // expires toast after 3 s
      pub fn rows(&self) -> Vec<Row<'_>>                     // filtered, ranked, sorted for the current view
      pub fn selected_index(&self, rows: &[Row]) -> Option<usize>
      pub fn selected_package(&self) -> Option<&Package>
      pub fn sort_key(&self) -> SortKey
      pub fn toast(&mut self, msg: impl Into<String>)
  }
  ```

- [x] **Step 1: Write the failing unit tests (no rendering)**

```rust
// src/app.rs — tests module appended at the bottom; the struct is in Step 3.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::Recording;
    use crate::model::Envelope;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use std::path::PathBuf;

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tui-fixtures").join(name)).unwrap()
    }

    fn app_with_full_cache() -> App {
        let mut app = App::new(Box::new(Recording::default()), State::default(), PathBuf::from("/bin/true"), None);
        let env: Envelope = serde_json::from_str(&fixture("envelope-full.json")).unwrap();
        app.load_cache(env, SystemTime::UNIX_EPOCH);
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
    fn end_event_clears_cached_badge_and_eof_fails_pending() {
        let mut app = app_with_full_cache();
        app.apply_event(Event::End { exit: 0 });
        assert!(matches!(app.freshness, Freshness::Live));
        let mut app2 = app_with_full_cache();
        app2.apply_event(Event::Eof);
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
    fn selection_identity_is_source_and_name() {
        let mut app = app_with_full_cache();
        let mut dup = app.packages[0].clone();
        dup.source = "loose".to_string();
        dup.commands.remove = Some("rm -- '/x'".to_string());
        app.packages.push(dup.clone());
        app.selected = Some(dup.key());
        assert_eq!(app.selected_package().unwrap().source, "loose");
        app.handle_key(key('s'));
        assert_eq!(app.selected, Some(dup.key()));
        app.handle_key(key('x'));
        let rec = app.clipboard_text();
        assert_eq!(rec, vec!["rm -- '/x'".to_string()]);
    }

    #[test]
    fn movement_keys_and_first_last() {
        let mut app = app_with_full_cache();
        let rows = app.rows();
        assert!(rows.len() >= 3);
        assert_eq!(app.selected_index(&rows), Some(0));
        app.handle_key(key('j'));
        assert_eq!(app.selected_index(&app.rows()), Some(1));
        app.handle_key(key('G'));
        assert_eq!(app.selected_index(&app.rows()), Some(rows.len() - 1));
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
}
```

Add to the app a test-only accessor so the recording clipboard can be read through the trait object:

```rust
#[cfg(test)]
impl App {
    pub fn clipboard_text(&self) -> Vec<String> {
        self.copied_log.clone()
    }
}
```

(`copied_log: Vec<String>` is a real field appended on every successful copy; it also feeds the help view's "last copied" line, so it is not test-only.)

- [x] **Step 2: Run to verify failure**

Run: `cargo test app:: 2>&1 | grep -E "^error" | head -3`
Expected: compile error, `App` not defined.

- [x] **Step 3: Implement the core of `src/app.rs`**

```rust
//! Pure state machine for the TUI (SPEC-tui §4, §6–§8). No terminal I/O.

use crate::clipboard::Clipboard;
use crate::filter::{rank, Tier};
use crate::model::{DiffEnvelope, Envelope, Key, Package, Source};
use crate::pkgs::Event;
use crate::sort::{compare, SortKey};
use crate::state::{RecentWindow, State};
use crate::timefmt::parse_iso;
use chrono::{DateTime, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashSet;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

pub const TOAST_TTL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View { All, Recent, Diff, Help }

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Freshness { Live, Cached(SystemTime), None }

#[derive(Debug, Clone)]
pub struct Row<'a> {
    pub pkg: &'a Package,
    pub tier: Tier,
    pub change: Option<String>,
    pub confirmed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ConfirmAction { Snapshot }

#[derive(Debug, Clone, PartialEq)]
pub struct Confirm {
    pub prompt: String,
    pub action: ConfirmAction,
}

pub struct App {
    pub packages: Vec<Package>,
    pub confirmed: HashSet<Key>,
    pub sources: Vec<SourceRow>,
    pub filter: String,
    pub focus: Focus,
    pub view: View,
    pub prev_view: View,
    pub state: State,
    pub selected: Option<Key>,
    pub sidebar_cursor: usize,
    pub details_visible: bool,
    pub diff: Option<DiffEnvelope>,
    pub diff_error: Option<String>,
    pub removed: Vec<Package>,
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
            sidebar_cursor: 0,
            details_visible: true,
            diff: None,
            diff_error: None,
            removed: Vec::new(),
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

    pub fn load_cache(&mut self, env: Envelope, mtime: SystemTime) {
        self.merge_sources(&env.sources);
        for r in &mut self.sources {
            if let Some(s) = env.sources.iter().find(|s| s.id == r.id) {
                r.count = if s.available { Some(s.count) } else { None };
            }
        }
        self.packages = env.packages;
        self.confirmed.clear();
        self.freshness = Freshness::Cached(mtime);
        self.ensure_selection();
    }

    pub fn apply_event(&mut self, ev: Event) {
        match ev {
            Event::Start { sources } => {
                self.live_done = false;
                self.merge_sources(&sources);
                for r in &mut self.sources {
                    if r.count.is_some() { r.state = SourceState::Pending; }
                }
            }
            Event::Source { source, packages } => {
                self.packages.retain(|p| p.source != source.id);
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
            Event::End { exit: _ } => {
                self.live_done = true;
                self.freshness = Freshness::Live;
                self.status_error = None;
                for r in &mut self.sources {
                    if matches!(r.state, SourceState::Pending) {
                        r.state = SourceState::Error("no report from pkgs".to_string());
                    }
                }
            }
            Event::Eof => {
                for r in &mut self.sources {
                    if matches!(r.state, SourceState::Pending) {
                        r.state = SourceState::Error("pkgs ended before reporting".to_string());
                    }
                }
                self.live_done = true;
            }
            Event::Malformed(line) => self.toast(format!("pkgs: unreadable line: {line}")),
            Event::Schema(n) => {
                self.status_error = Some(format!("pkgs schema {n}, this TUI speaks {}", crate::model::SCHEMA));
                self.live_done = true;
            }
            Event::Failed { code: _, stderr } => {
                self.status_error = Some(format!("pkgs failed: {stderr}"));
                self.live_done = true;
            }
        }
    }

    pub fn tick(&mut self, now: Instant) {
        if let Some((_, at)) = self.toast {
            if now.duration_since(at) >= TOAST_TTL { self.toast = None; }
        }
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    // ----- rows -----------------------------------------------------------

    pub fn sort_key(&self) -> SortKey {
        match self.view {
            View::Recent => self.state.sort_recent,
            View::Diff => self.state.sort_diff,
            View::All | View::Help => self.state.sort_all,
        }
    }

    fn set_sort_key(&mut self, k: SortKey) {
        match self.view {
            View::Recent => self.state.sort_recent = k,
            View::Diff => self.state.sort_diff = k,
            View::All | View::Help => self.state.sort_all = k,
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
                .map(|p| Row { pkg: p, tier: Tier::Prefix, change: None, confirmed: self.confirmed.contains(&p.key()) })
                .collect(),
        };
        rows.retain(|r| self.source_checked(&r.pkg.source));
        rows = rows
            .into_iter()
            .filter_map(|mut r| { r.tier = rank(&self.filter, r.pkg)?; Some(r) })
            .collect();
        let key = self.sort_key();
        rows.sort_by(|a, b| a.tier.cmp(&b.tier).then_with(|| compare(key, a.pkg, b.pkg)));
        rows
    }

    fn diff_rows(&self) -> Vec<Row<'_>> {
        let Some(d) = &self.diff else { return Vec::new() };
        let mut v: Vec<Row<'_>> = Vec::new();
        for p in &d.added { v.push(Row { pkg: p, tier: Tier::Prefix, change: Some("added".to_string()), confirmed: true }); }
        for p in &d.removed { v.push(Row { pkg: p, tier: Tier::Prefix, change: Some("removed".to_string()), confirmed: true }); }
        for c in &d.changed {
            let label = format!("changed {}→{}", c.before.version.as_deref().unwrap_or("?"), c.after.version.as_deref().unwrap_or("?"));
            v.push(Row { pkg: &c.after, tier: Tier::Prefix, change: Some(if self.ascii { label.replace('→', "->") } else { label }), confirmed: true });
        }
        v
    }

    pub fn selected_index(&self, rows: &[Row]) -> Option<usize> {
        let key = self.selected.as_ref()?;
        rows.iter().position(|r| &r.pkg.key() == key)
    }

    pub fn selected_package(&self) -> Option<&Package> {
        let key = self.selected.as_ref()?;
        if self.view == View::Diff {
            if let Some(d) = &self.diff {
                return d.added.iter().chain(d.removed.iter()).chain(d.changed.iter().map(|c| &c.after)).find(|p| &p.key() == key);
            }
        }
        self.packages.iter().find(|p| &p.key() == key)
    }

    fn ensure_selection(&mut self) {
        let rows = self.rows();
        if self.selected_index(&rows).is_none() {
            self.selected = rows.first().map(|r| r.pkg.key());
        }
    }

    fn move_selection(&mut self, delta: isize) {
        let rows = self.rows();
        if rows.is_empty() { self.selected = None; return; }
        let cur = self.selected_index(&rows).unwrap_or(0) as isize;
        let next = (cur + delta).clamp(0, rows.len() as isize - 1) as usize;
        self.selected = Some(rows[next].pkg.key());
    }

    fn select_edge(&mut self, last: bool) {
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
            KeyCode::Esc => { if self.view != View::All { self.view = View::All; self.ensure_selection(); } }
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
            KeyCode::Char('d') => { self.view = View::Diff; self.diff_requested = true; self.ensure_selection(); }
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

    // copy_command is implemented in Task 11; a stub keeps this task compiling.
    fn copy_command(&mut self, _what: &str, _pick: impl Fn(&Package) -> Option<String>) {
        todo!("Task 11")
    }
}
```

- [x] **Step 4: Run the tests other than the copy test**

Run: `cargo test app:: -- --skip selection_identity 2>&1 | grep "test result"`
Expected: `ok. 9 passed; 0 failed; 1 filtered out`. (`selection_identity_is_source_and_name` passes in Task 11 when `copy_command` is real.)

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/app.rs tui-rust/src/lib.rs
git commit -m "feat(tui-rust): app state machine with streaming merge, filter, sort and selection"
```

---

### Task 9: `app` — views: recent window, diff loading, help, snapshot confirm

**Files:**
- Modify: `tui-rust/src/app.rs`

**Interfaces:**
- Consumes: `pkgs::run_diff`, `pkgs::run_snapshot` (called from `main` on request flags; the app only exposes results).
- Produces: `App::set_diff(Result<DiffEnvelope, PkgsError>)`, `App::set_snapshot_result(Result<SnapshotResult, PkgsError>)`, `App::view_label(&self) -> String` (`all`, `recent · 24h`, `diff`, `help`), `App::help_lines(&self) -> Vec<String>`.

- [x] **Step 1: Write the failing tests (append to the tests module)**

```rust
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
        let d: DiffEnvelope = serde_json::from_str(&fixture("diff-full.json")).unwrap();
        app.set_diff(Ok(d));
        let rows = app.rows();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|r| r.change.is_some()));
        assert!(rows.iter().any(|r| r.change.as_deref() == Some("added") || r.change.as_deref().is_some_and(|c| c.starts_with("changed"))));
        app.set_diff(Err(crate::pkgs::PkgsError::NoSnapshot));
        assert!(app.rows().is_empty());
        assert_eq!(app.diff_error.as_deref(), Some("No snapshot yet. Press w to write one."));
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
        assert!(app.diff_requested || app.view != View::Diff);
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
```

- [x] **Step 2: Run to verify failure**

Run: `cargo test app::tests::recent app::tests::diff_view app::tests::w_prompts app::tests::help 2>&1 | grep -E "^error" | head -3`
Expected: compile errors for `view_label`, `set_diff`, `set_snapshot_result`, `help_lines`.

- [x] **Step 3: Implement (add to `impl App`)**

```rust
    pub fn view_label(&self) -> String {
        match self.view {
            View::All => "all".to_string(),
            View::Recent => format!("recent · {}", self.state.recent_window.label()),
            View::Diff => "diff".to_string(),
            View::Help => "help".to_string(),
        }
    }

    pub fn set_diff(&mut self, result: Result<DiffEnvelope, crate::pkgs::PkgsError>) {
        self.diff_requested = false;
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
                if self.view == View::Diff { self.diff_requested = true; }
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
            "d        diff view           w    write snapshot (asks y/N)",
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
        if self.ascii { v = v.into_iter().map(|l| l.replace('↑', "Up").replace('↓', "Dn")).collect(); }
        v
    }
```

- [x] **Step 4: Run to verify pass**

Run: `cargo test app:: -- --skip selection_identity 2>&1 | grep "test result"`
Expected: `ok. 13 passed; 0 failed; 1 filtered out`.

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/app.rs
git commit -m "feat(tui-rust): recent window, diff loading, snapshot confirm and help view"
```

---

### Task 10: `ui` — rendering with golden buffers

**Files:**
- Create: `tui-rust/src/ui.rs`
- Modify: `tui-rust/src/lib.rs` (add `pub mod ui;`)
- Test: `tui-rust/tests/render.rs`, `tui-rust/tests/golden/all_view.txt`, `tui-rust/tests/golden/recent_view.txt`, `tui-rust/tests/golden/help_view.txt`, `tui-rust/tests/golden/no_pkgs.txt`

**Interfaces:**
- Consumes: `App`, `timefmt`, `Row`.
- Produces: `ui::render(app: &App, frame: &mut Frame)`, `ui::render_no_pkgs(frame: &mut Frame, hint: &str)`, `ui::Glyphs::for_ascii(bool)` (`…`/`...`, `✓ ✗ ○ –` vs `ok x . -`), `ui::buffer_to_string(&Buffer) -> String` (test helper, `pub`).

- [x] **Step 1: Write the failing render tests**

```rust
// tests/render.rs
mod common;

use pkgs_tui::app::{App, View};
use pkgs_tui::clipboard::Recording;
use pkgs_tui::model::Envelope;
use pkgs_tui::state::State;
use pkgs_tui::ui;
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use std::path::PathBuf;
use std::time::SystemTime;

fn app() -> App {
    let mut app = App::new(Box::new(Recording::default()), State::default(), PathBuf::from("/bin/true"), None);
    let env: Envelope = serde_json::from_str(&common::fixture_text("envelope-full.json")).unwrap();
    app.load_cache(env, SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_790_000_000));
    app.now = chrono::DateTime::parse_from_rfc3339("2026-09-23T15:40:00+02:00").unwrap().with_timezone(&chrono::Utc);
    app
}

fn render(app: &App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::render(app, f)).unwrap();
    ui::buffer_to_string(term.backend().buffer())
}

fn assert_golden(name: &str, actual: &str) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(name);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden {}; run with UPDATE_GOLDEN=1", path.display()));
    if want != actual {
        eprintln!("--- want\n{want}\n--- got\n{actual}");
        panic!("golden mismatch: {name}");
    }
}

#[test]
fn all_view_matches_golden() {
    let mut a = app();
    a.ascii = true;
    assert_golden("all_view.txt", &render(&a, 100, 30));
}

#[test]
fn recent_view_matches_golden() {
    let mut a = app();
    a.ascii = true;
    a.view = View::Recent;
    assert_golden("recent_view.txt", &render(&a, 100, 30));
}

#[test]
fn help_view_matches_golden() {
    let mut a = app();
    a.ascii = true;
    a.view = View::Help;
    assert_golden("help_view.txt", &render(&a, 100, 30));
}

#[test]
fn header_shows_cached_badge_and_count() {
    let a = app();
    let s = render(&a, 100, 30);
    assert!(s.contains("cached"), "{s}");
    assert!(s.contains(&format!("{} pkgs", a.rows().len())), "{s}");
}

#[test]
fn narrow_terminal_collapses_sidebar_and_details() {
    let a = app();
    let s = render(&a, 70, 20);
    assert!(!s.contains("SOURCES"), "sidebar should collapse below 80 cols:\n{s}");
    assert!(!s.contains("DETAILS"), "details should collapse below 80 cols:\n{s}");
}

#[test]
fn renders_at_40x10_without_panic() {
    let mut a = app();
    a.details_visible = true;
    let _ = render(&a, 40, 10);
    let _ = render(&a, 1, 1);
}

#[test]
fn no_pkgs_screen_matches_golden() {
    let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
    term.draw(|f| ui::render_no_pkgs(f, "ln -s ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs")).unwrap();
    assert_golden("no_pkgs.txt", &ui::buffer_to_string(term.backend().buffer()));
}
```

- [x] **Step 2: Run to verify failure**

Run: `cargo test --test render 2>&1 | grep -E "^error" | head -3`
Expected: compile error, `ui` module missing.

- [x] **Step 3: Implement `src/ui.rs`**

```rust
//! Rendering only (SPEC-tui §5). Every function takes `&App` and draws.

use crate::app::{App, Focus, Freshness, SourceState, View};
use crate::timefmt::{abbreviate_home, absolute_local, relative, truncate_left};
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row as TRow, Table, TableState, Wrap};
use ratatui::Frame;
use std::time::SystemTime;

pub struct Glyphs {
    pub ellipsis: &'static str,
    pub done: &'static str,
    pub error: &'static str,
    pub pending: &'static str,
    pub unavailable: &'static str,
    pub checked: &'static str,
    pub unchecked: &'static str,
}

impl Glyphs {
    pub fn for_ascii(ascii: bool) -> Glyphs {
        if ascii {
            Glyphs { ellipsis: "...", done: "ok", error: "x", pending: ".", unavailable: "-", checked: "[x]", unchecked: "[ ]" }
        } else {
            Glyphs { ellipsis: "…", done: "✓", error: "✗", pending: "○", unavailable: "–", checked: "[x]", unchecked: "[ ]" }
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
            let age = SystemTime::now().duration_since(t).map(|d| d.as_secs()).unwrap_or(0);
            let label = if age < 60 { "just now".to_string() } else if age < 3600 { format!("{}m ago", age / 60) } else if age < 86_400 { format!("{}h ago", age / 3600) } else { format!("{}d ago", age / 86_400) };
            format!("cached {label}")
        }
    }
}

fn render_header(app: &App, frame: &mut Frame, area: Rect, _g: &Glyphs) {
    let n = app.rows().len();
    let mut right = Vec::new();
    let fresh = freshness_text(app);
    if !fresh.is_empty() { right.push(fresh); }
    right.push(format!("{n} pkgs"));
    let right = right.join(" · ");
    let left = format!(" pkgs-tui · {}", app.view_label());
    let pad = (area.width as usize).saturating_sub(left.chars().count() + right.chars().count() + 1);
    let line = Line::from(vec![
        Span::styled(left, Style::default().add_modifier(Modifier::BOLD)),
        Span::raw(" ".repeat(pad)),
        Span::styled(right, Style::default().fg(Color::DarkGray)),
    ]);
    frame.render_widget(Paragraph::new(line).style(Style::default().bg(Color::Black)), area);
}

fn render_filter(app: &App, frame: &mut Frame, area: Rect) {
    let cursor = if app.focus == Focus::Filter { "▌" } else { "" };
    let text = format!(" / {}{}", app.filter, if app.ascii && !cursor.is_empty() { "_" } else { cursor });
    let style = if app.focus == Focus::Filter { Style::default().fg(Color::Yellow) } else { Style::default() };
    frame.render_widget(Paragraph::new(text).style(style), area);
}

fn render_sidebar(app: &App, frame: &mut Frame, area: Rect, g: &Glyphs) {
    let block = Block::default().borders(Borders::RIGHT | Borders::TOP).title(" SOURCES ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let lines: Vec<Line> = app.sources.iter().enumerate().map(|(i, s)| {
        let (glyph, colour) = match &s.state {
            SourceState::Done => (g.done, Color::Green),
            SourceState::Error(_) => (g.error, Color::Red),
            SourceState::Pending => (g.pending, Color::Yellow),
            SourceState::Unavailable => (g.unavailable, Color::DarkGray),
        };
        let count = match s.count { Some(c) => c.to_string(), None => g.unavailable.to_string() };
        let box_ = if s.checked { g.checked } else { g.unchecked };
        let text = format!("{box_} {:<7} {:>4} {glyph}", truncate_left(&s.id, 7, app.ascii), count);
        let mut style = Style::default().fg(colour);
        if app.focus == Focus::Sidebar && i == app.sidebar_cursor { style = style.add_modifier(Modifier::REVERSED); }
        if !s.checked { style = style.add_modifier(Modifier::DIM); }
        Line::styled(text, style)
    }).collect();
    frame.render_widget(Paragraph::new(lines), inner);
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
        let mut style = Style::default();
        if !r.pkg.requested { style = style.add_modifier(Modifier::DIM); }
        if !r.confirmed { style = style.add_modifier(Modifier::DIM | Modifier::ITALIC); }
        TRow::new([
            Cell::from(truncate_left(&r.pkg.name, 22, app.ascii)),
            Cell::from(r.pkg.version.clone().unwrap_or_default()),
            Cell::from(r.pkg.source.clone()),
            Cell::from(installed),
            Cell::from(path),
        ]).style(style)
    }).collect();
    let mut block = Block::default().borders(Borders::TOP);
    if diff {
        if let Some(e) = &app.diff_error { block = block.title(format!(" {e} ")); }
    }
    let table = Table::new(trows, [
        Constraint::Length(22), Constraint::Length(12), Constraint::Length(9), Constraint::Length(if diff { 22 } else { 14 }), Constraint::Min(8),
    ])
    .header(header)
    .block(block)
    .row_highlight_style(Style::default().add_modifier(Modifier::REVERSED))
    .column_spacing(1);
    let mut st = TableState::default().with_selected(app.selected_index(&rows));
    frame.render_stateful_widget(table, area, &mut st);
}

fn render_details(app: &App, frame: &mut Frame, area: Rect, g: &Glyphs) {
    let block = Block::default().borders(Borders::TOP).title(" DETAILS ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let Some(p) = app.selected_package() else {
        frame.render_widget(Paragraph::new("nothing selected"), inner);
        return;
    };
    let home = home();
    let requested = if p.requested { "requested" } else { "dependency" };
    let mut lines = vec![
        Line::from(vec![
            Span::styled(p.name.clone(), Style::default().add_modifier(Modifier::BOLD)),
            Span::raw(format!(" {} · {} · {} · {requested}", p.version.as_deref().unwrap_or(g.unavailable), p.source, p.scope)),
        ]),
        Line::raw(format!("installed {} ({})", p.installed_at.as_deref().map(absolute_local).unwrap_or_else(|| g.unavailable.to_string()), p.installed_at_basis)),
        Line::raw(format!("path   {}    bins  {}", p.path.as_deref().map(|x| abbreviate_home(x, &home)).unwrap_or_else(|| g.unavailable.to_string()), if p.bins.is_empty() { g.unavailable.to_string() } else { p.bins.join(" ") })),
        Line::raw(format!("origin {}", p.origin.as_deref().unwrap_or(g.unavailable))),
    ];
    for (label, cmd, key) in [("remove", &p.commands.remove, "x"), ("upgrade", &p.commands.upgrade, "u"), ("info", &p.commands.info, "i")] {
        if let Some(c) = cmd {
            lines.push(Line::from(vec![Span::raw(format!("{label:<8}{c}")), Span::styled(format!("  [{key}]"), Style::default().fg(Color::DarkGray))]));
        }
    }
    if app.view == View::Diff {
        if let Some(d) = &app.diff {
            if let Some(c) = d.changed.iter().find(|c| c.after.key() == p.key()) {
                lines.push(Line::raw(format!("baseline {}", c.before.version.as_deref().unwrap_or("?"))));
            }
        }
    }
    for (k, v) in &p.extra {
        lines.push(Line::styled(format!("{k}: {v}"), Style::default().fg(Color::DarkGray)));
    }
    if let Some(src) = app.sources.iter().find(|s| s.id == p.source) {
        if let SourceState::Error(e) = &src.state {
            lines.push(Line::styled(format!("source error: {e}"), Style::default().fg(Color::Red)));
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
    let rows = app.rows();
    let pos = app.selected_index(&rows).map(|i| i + 1).unwrap_or(0);
    let text = if let Some((msg, _)) = &app.toast {
        msg.clone()
    } else if let Some(e) = &app.status_error {
        e.clone()
    } else if !big {
        format!(" {pos} of {} · {}", rows.len(), app.view_label())
    } else {
        format!(" {pos} of {} · sort {} · {} · ?:help  x:copy remove  u:copy upgrade  n:recent  d:diff  q:quit",
            rows.len(), app.sort_key().label(), app.view_label())
    };
    let style = if app.status_error.is_some() && app.toast.is_none() { Style::default().fg(Color::Red) } else { Style::default().fg(Color::DarkGray) };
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
        Line::styled("pkgs not found on PATH.", Style::default().fg(Color::Red).bold()),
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
```

- [x] **Step 4: Generate goldens once, inspect, then run for real**

Run: `UPDATE_GOLDEN=1 cargo test --test render 2>&1 | grep "test result"; cat tests/golden/all_view.txt`
Expected: `ok. 7 passed`; the printed golden shows the header with `cached`, a `SOURCES` column with `[x]` rows, the five-column table with `ekphos`, and a `DETAILS` block. Read it; if a column is misaligned fix `render_table` widths, delete the golden, regenerate.

Run: `cargo test --test render 2>&1 | grep "test result"`
Expected: `ok. 7 passed` without `UPDATE_GOLDEN`.

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/ui.rs tui-rust/src/lib.rs tui-rust/tests/render.rs tui-rust/tests/golden
git commit -m "feat(tui-rust): render header, filter, sidebar, table, details, status and goldens"
```

---

### Task 11: Copy actions and toasts

**Files:**
- Modify: `tui-rust/src/app.rs` (replace the `copy_command` stub)
- Test: append to `src/app.rs` tests

**Interfaces:**
- Produces: `App::copy_command(&mut self, what: &str, pick: impl Fn(&Package) -> Option<String>)`: copies through `self.clipboard`, appends to `copied_log`, toasts `copied: <text>` or `no <what> command for <name> (<source>)`; on clipboard error toasts `clipboard <name> failed: <err>`.

- [x] **Step 1: Write the failing tests (append)**

```rust
    #[test]
    fn copy_keys_copy_exact_command_and_toast() {
        let mut app = app_with_full_cache();
        let glow = app.packages.iter().find(|p| p.name == "glow").unwrap().key();
        app.selected = Some(glow);
        app.handle_key(key('x'));
        assert_eq!(app.clipboard_text(), vec!["sudo snap remove glow".to_string()]);
        assert_eq!(app.toast.as_ref().map(|t| t.0.as_str()), Some("copied: sudo snap remove glow"));
        app.handle_key(key('u'));
        assert_eq!(app.clipboard_text().last().map(String::as_str), Some("sudo snap refresh glow"));
        app.handle_key(key('y'));
        assert_eq!(app.clipboard_text().last().map(String::as_str), Some("/snap/bin/glow"));
        app.handle_key(key('Y'));
        assert_eq!(app.clipboard_text().last().map(String::as_str), Some("glow"));
    }

    #[test]
    fn missing_command_toasts_and_copies_nothing() {
        let mut app = app_with_full_cache();
        let loose = app.packages.iter().find(|p| p.source == "loose").unwrap().key();
        app.selected = Some(loose.clone());
        app.handle_key(key('u'));
        assert!(app.clipboard_text().is_empty());
        assert_eq!(app.toast.as_ref().map(|t| t.0.clone()), Some(format!("no upgrade command for {} (loose)", loose.1)));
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
        app.load_cache(env, SystemTime::UNIX_EPOCH);
        app.handle_key(key('Y'));
        assert!(app.toast.as_ref().unwrap().0.starts_with("clipboard failing failed: no display"));
        assert!(app.clipboard_text().is_empty());
    }
```

- [x] **Step 2: Run to verify failure**

Run: `cargo test app::tests::copy_keys 2>&1 | grep -E "panicked|test result"`
Expected: panics `not yet implemented: Task 11`.

- [x] **Step 3: Implement (replace the stub)**

```rust
    fn copy_command(&mut self, what: &str, pick: impl Fn(&Package) -> Option<String>) {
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
```

- [x] **Step 4: Run every app test including the one skipped since Task 8**

Run: `cargo test app:: 2>&1 | grep "test result"`
Expected: `ok. 18 passed`.

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/app.rs
git commit -m "feat(tui-rust): clipboard copy actions with toasts"
```

---

### Task 12: `main` — CLI, event loop, exit codes

**Files:**
- Modify: `tui-rust/src/main.rs` (full rewrite)
- Test: `tui-rust/tests/cli.rs`

**Interfaces:**
- Consumes: everything.
- Produces: the `pkgs-tui` binary with flags per SPEC-tui §9: `--pkgs-bin PATH`, `--clipboard clip|wl|x|osc52`, `--no-cache`, `--source S[,S…]`, `--view all|recent|diff`, `--since 1h|24h|7d|30d`, `--ascii`, `[QUERY]`, `--version`. Exit 0 quit, 1 usage (clap), 4 pkgs not found.

- [x] **Step 1: Write the failing CLI tests**

```rust
// tests/cli.rs
mod common;

use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pkgs-tui"))
}

#[test]
fn version_prints_and_exits_zero() {
    let out = bin().arg("--version").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("pkgs-tui 0.1.0"));
}

#[test]
fn bad_flag_exits_one() {
    let out = bin().arg("--bogus").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn bad_since_value_exits_one() {
    let out = bin().args(["--since", "2w"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("1h|24h|7d|30d"));
}

#[test]
fn missing_pkgs_exits_four_when_not_a_tty() {
    let out = bin()
        .env("PATH", "/nonexistent")
        .env_remove("PKGS_BIN")
        .args(["--pkgs-bin", "/nonexistent/pkgs"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stderr).contains("pkgs not found"));
}
```

- [x] **Step 2: Run to verify failure**

Run: `cargo test --test cli 2>&1 | grep -E "test result|panicked" | head`
Expected: FAILED (`--version` prints nothing useful from the stub; `--bogus` exits 0).

- [x] **Step 3: Implement `src/main.rs`**

```rust
use clap::Parser;
use crossterm::event::{self, Event as CEvent, KeyEventKind};
use pkgs_tui::app::App;
use pkgs_tui::clipboard::{self, Backend};
use pkgs_tui::pkgs::{self, Event, PkgsError};
use pkgs_tui::sort::SortKey;
use pkgs_tui::state::{RecentWindow, State};
use pkgs_tui::ui;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

const INSTALL_HINT: &str = "ln -s ~/dev/personal/pkgs/pkgs/pkgs.py ~/.local/bin/pkgs";

#[derive(Parser, Debug)]
#[command(name = "pkgs-tui", version, about = "Terminal browser over the pkgs inventory. Copies commands; never runs them.")]
struct Cli {
    /// Path to the pkgs executable (default: $PKGS_BIN, then PATH)
    #[arg(long, value_name = "PATH")]
    pkgs_bin: Option<PathBuf>,
    /// Force a clipboard backend
    #[arg(long, value_name = "clip|wl|x|osc52", value_parser = parse_backend)]
    clipboard: Option<Backend>,
    /// Skip ~/.cache/pkgs/last.json
    #[arg(long)]
    no_cache: bool,
    /// Show only these sources (comma separated)
    #[arg(long, value_name = "S[,S...]", value_delimiter = ',')]
    source: Vec<String>,
    /// Initial view
    #[arg(long, value_name = "all|recent|diff", default_value = "all", value_parser = ["all", "recent", "diff"])]
    view: String,
    /// Recent window
    #[arg(long, value_name = "1h|24h|7d|30d", value_parser = parse_window)]
    since: Option<RecentWindow>,
    /// ASCII glyphs only
    #[arg(long)]
    ascii: bool,
    /// Pre-fill the filter
    query: Option<String>,
}

fn parse_backend(s: &str) -> Result<Backend, String> { s.parse() }
fn parse_window(s: &str) -> Result<RecentWindow, String> {
    match s.parse::<RecentWindow>() {
        Ok(RecentWindow::All) => Err("unknown window \"all\" (1h|24h|7d|30d)".to_string()),
        other => other,
    }
}

fn main() {
    let cli = Cli::parse();
    std::process::exit(run(cli));
}

fn run(cli: Cli) -> i32 {
    let pkgs_bin = match pkgs::locate(cli.pkgs_bin.as_deref()) {
        Ok(p) => p,
        Err(PkgsError::NotFound(what)) => {
            eprintln!("pkgs not found ({what}). Install: {INSTALL_HINT}  or pass --pkgs-bin.");
            if std::io::IsTerminal::is_terminal(&std::io::stdout()) {
                show_no_pkgs_screen();
            }
            return 4;
        }
        Err(e) => { eprintln!("{e}"); return 4; }
    };

    let backend = cli.clipboard.unwrap_or_else(|| clipboard::choose(&clipboard::Env::detect()));
    let state_path = State::path();
    let mut state = state_path.as_deref().map(State::load).unwrap_or_default();
    if let Some(w) = cli.since { state.recent_window = w; }
    let mut app = App::new(clipboard::open(backend), state, pkgs_bin.clone(), state_path);
    app.ascii = cli.ascii;
    if let Some(q) = cli.query { app.filter = q; }
    app.view = match cli.view.as_str() { "recent" => pkgs_tui::app::View::Recent, "diff" => pkgs_tui::app::View::Diff, _ => pkgs_tui::app::View::All };
    if app.view == pkgs_tui::app::View::Diff { app.diff_requested = true; }

    if !cli.no_cache {
        if let Some(p) = pkgs::cache_path() {
            match pkgs::load_cache(&p) {
                Ok(Some((env, mtime))) => app.load_cache(env, mtime),
                Ok(None) => {}
                Err(e) => app.status_error = Some(e.to_string()),
            }
        }
    }
    if !cli.source.is_empty() {
        for s in &mut app.sources { s.checked = cli.source.contains(&s.id); }
    }

    let mut terminal = ratatui::init();
    let code = event_loop(&mut app, &mut terminal, &cli.source);
    ratatui::restore();
    code
}

fn start_stream(app: &App) -> Option<Receiver<Event>> {
    let (tx, rx) = mpsc::channel();
    match pkgs::spawn_jsonl(&app.pkgs_bin, tx) {
        Ok(_handle) => Some(rx),
        Err(_) => None,
    }
}

fn event_loop(app: &mut App, terminal: &mut ratatui::DefaultTerminal, only_sources: &[String]) -> i32 {
    let mut rx = start_stream(app);
    if rx.is_none() { app.status_error = Some("pkgs failed: could not start".to_string()); }
    let mut sort_all_default_applied = false;
    loop {
        if let Some(r) = &rx {
            while let Ok(ev) = r.try_recv() {
                let is_start = matches!(ev, Event::Start { .. });
                app.apply_event(ev);
                if is_start && !only_sources.is_empty() {
                    for s in &mut app.sources { s.checked = only_sources.contains(&s.id); }
                }
                if !sort_all_default_applied { sort_all_default_applied = true; let _ = SortKey::Name; }
            }
            if app.live_done { rx = None; }
        }
        if app.diff_requested {
            let result = pkgs::run_diff(&app.pkgs_bin);
            app.set_diff(result);
        }
        if app.write_snapshot_requested {
            let result = pkgs::run_snapshot(&app.pkgs_bin);
            app.set_snapshot_result(result);
        }
        if app.reload_requested {
            app.reload_requested = false;
            app.live_done = false;
            rx = start_stream(app);
        }
        app.now = chrono::Utc::now();
        app.tick(Instant::now());
        if terminal.draw(|f| ui::render(app, f)).is_err() { return 1; }
        if event::poll(Duration::from_millis(50)).unwrap_or(false) {
            match event::read() {
                Ok(CEvent::Key(k)) if k.kind == KeyEventKind::Press => app.handle_key(k),
                Ok(CEvent::Resize(_, _)) => {}
                Ok(_) => {}
                Err(_) => return 1,
            }
        }
        if app.should_quit { return 0; }
    }
}

fn show_no_pkgs_screen() {
    let mut terminal = ratatui::init();
    loop {
        if terminal.draw(|f| ui::render_no_pkgs(f, INSTALL_HINT)).is_err() { break; }
        if event::poll(Duration::from_millis(100)).unwrap_or(false) {
            if let Ok(CEvent::Key(k)) = event::read() {
                if k.kind == KeyEventKind::Press && matches!(k.code, event::KeyCode::Char('q') | event::KeyCode::Esc) { break; }
            }
        }
    }
    ratatui::restore();
}
```

Remove the unused `sort_all_default_applied` lines if clippy objects; they exist only to keep `SortKey` imported for the `--sort` flag a later version may add. Delete them and the `SortKey` import now rather than ship dead lines:

```rust
// delete: let mut sort_all_default_applied = false;  and the `if !sort_all_default_applied {…}` line, and `use pkgs_tui::sort::SortKey;`
```

- [x] **Step 4: Run to verify pass, then clippy**

Run: `cargo test --test cli 2>&1 | grep "test result"; cargo clippy --all-targets 2>&1 | grep -E "^(warning|error)" | head`
Expected: `ok. 4 passed`; clippy prints nothing.

- [x] **Step 5: Smoke-run against the fake pkgs in a real terminal**

Run: `PKGS_FAKE_FIXTURE=jsonl-full.txt cargo run -- --pkgs-bin ../tui-fixtures/bin/pkgs --no-cache`
Expected: the table fills as sources arrive; `/ekp` narrows to ekphos; `x` shows `copied: cargo uninstall ekphos` and the text is on the Windows clipboard (paste into any Windows app to confirm); `q` exits 0 (`echo $?`).

- [x] **Step 6: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/src/main.rs tui-rust/tests/cli.rs
git commit -m "feat(tui-rust): clap CLI, event loop and exit codes"
```

---

### Task 13: End-to-end integration test with the fake pkgs

**Files:**
- Test: `tui-rust/tests/e2e.rs`

**Interfaces:**
- Consumes: `App`, `pkgs::spawn_jsonl`, `ui::render`, fake pkgs.

- [x] **Step 1: Write the failing test**

```rust
// tests/e2e.rs
mod common;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use pkgs_tui::app::{App, SourceState};
use pkgs_tui::clipboard::Recording;
use pkgs_tui::pkgs::{self, Event};
use pkgs_tui::state::State;
use pkgs_tui::ui;
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use std::sync::mpsc;
use std::time::Duration;

fn key(c: char) -> KeyEvent { KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE) }

fn stream_all(app: &mut App, fixture: &str) {
    unsafe { std::env::set_var("PKGS_FAKE_FIXTURE", fixture) };
    let (tx, rx) = mpsc::channel();
    let h = pkgs::spawn_jsonl(&common::fake_pkgs(), tx).unwrap();
    while let Ok(ev) = rx.recv_timeout(Duration::from_secs(5)) {
        let last = matches!(ev, Event::Eof | Event::Failed { .. });
        app.apply_event(ev);
        if last { break; }
    }
    h.join().unwrap();
}

#[test]
fn live_stream_confirms_rows_and_copy_works_on_live_data() {
    let mut app = App::new(Box::new(Recording::default()), State::default(), common::fake_pkgs(), None);
    stream_all(&mut app, "jsonl-full.txt");
    assert!(app.live_done);
    assert!(app.rows().iter().all(|r| r.confirmed));
    assert!(app.sources.iter().filter(|s| s.count.is_some()).all(|s| matches!(s.state, SourceState::Done)));
    app.handle_key(key('/'));
    for c in "glow".chars() { app.handle_key(key(c)); }
    app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    app.handle_key(key('x'));
    assert_eq!(app.copied_log, vec!["sudo snap remove glow".to_string()]);
    let mut term = Terminal::new(TestBackend::new(100, 30)).unwrap();
    term.draw(|f| ui::render(&app, f)).unwrap();
    let s = ui::buffer_to_string(term.backend().buffer());
    assert!(s.contains("copied: sudo snap remove glow"), "{s}");
}

#[test]
fn adapter_error_shows_red_badge_and_error_in_details() {
    let mut app = App::new(Box::new(Recording::default()), State::default(), common::fake_pkgs(), None);
    stream_all(&mut app, "jsonl-adapter-error.txt");
    let failed = app.sources.iter().find(|s| matches!(s.state, SourceState::Error(_))).expect("one failed source");
    let msg = match &failed.state { SourceState::Error(e) => e.clone(), _ => unreachable!() };
    assert!(!msg.is_empty());
    assert!(!app.rows().is_empty(), "other sources still live");
}

#[test]
fn schema_mismatch_keeps_cache_and_reports() {
    let mut app = App::new(Box::new(Recording::default()), State::default(), common::fake_pkgs(), None);
    let env = serde_json::from_str(&common::fixture_text("envelope-full.json")).unwrap();
    app.load_cache(env, std::time::SystemTime::UNIX_EPOCH);
    let n = app.rows().len();
    stream_all(&mut app, "start-schema-2.txt");
    assert_eq!(app.rows().len(), n);
    assert_eq!(app.status_error.as_deref(), Some("pkgs schema 2, this TUI speaks 1"));
}
```

- [x] **Step 2: Run**

Run: `cargo test --test e2e 2>&1 | grep -E "test result|panicked"`
Expected: `ok. 3 passed`. A failure here is a real integration bug; fix it in the module the assertion names, not in the test.

- [x] **Step 3: Whole suite and clippy**

Run: `cargo test 2>&1 | grep "test result"; cargo clippy --all-targets -- -D warnings 2>&1 | tail -2`
Expected: every `test result: ok`; clippy `Finished` with no warnings.

- [x] **Step 4: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/tests/e2e.rs
git commit -m "test(tui-rust): end-to-end stream, adapter error and schema mismatch"
```

---

### Task 14: Release build and install as `pkgs-tui-rs`

**Files:**
- Create: `tui-rust/README.md`
- Create: `tui-rust/.gitignore`

- [x] **Step 1: Build release**

Run: `cd ~/dev/personal/pkgs/tui-rust && cargo build --release 2>&1 | tail -1 && ls -la target/release/pkgs-tui`
Expected: `Finished release`, binary present.

- [x] **Step 2: Install symlink (not `pkgs-tui`)**

Run: `ln -sfn ~/dev/personal/pkgs/tui-rust/target/release/pkgs-tui ~/.local/bin/pkgs-tui-rs && ls -la ~/.local/bin/pkgs-tui-rs && pkgs-tui-rs --version`
Expected: symlink to `target/release/pkgs-tui`; prints `pkgs-tui 0.1.0`. Do not create `~/.local/bin/pkgs-tui`.

- [x] **Step 3: Run against the real pkgs**

Run: `pkgs-tui-rs`
Expected (with `pkgs` installed from the pkgs plan): cached inventory paints instantly if `~/.cache/pkgs/last.json` exists, sources go from pending to done within about two seconds, `n` shows today's installs (ekphos near the top on this box), `x` puts the manager's remove command on the Windows clipboard. Also `pkgs --json` then `pkgs-tui-rs` should show `pkgs-tui-rs` itself in `loose` with origin pointing at `target/release`.

- [x] **Step 4: Write `.gitignore` and README**

```
# tui-rust/.gitignore
/target
```

```markdown
# pkgs-tui (Rust)

ratatui implementation of `../SPEC-tui.md` over `../SPEC-pkgs.md`.

    cargo build --release
    ln -sfn $PWD/target/release/pkgs-tui ~/.local/bin/pkgs-tui-rs
    pkgs-tui-rs [--pkgs-bin PATH] [--clipboard clip|wl|x|osc52] [--no-cache] [--source S,S] [--view all|recent|diff] [--since 1h|24h|7d|30d] [--ascii] [QUERY]

Tests: `cargo test`. Goldens under `tests/golden/`; regenerate deliberately with `UPDATE_GOLDEN=1 cargo test --test render`.
Fake pkgs for tests: `../tui-fixtures/bin/pkgs`, driven by `PKGS_FAKE_FIXTURE`.

The TUI copies manager commands to the clipboard. It never runs them.
```

- [x] **Step 5: Commit (on go-ahead)**

```bash
cd ~/dev/personal/pkgs && git add tui-rust/README.md tui-rust/.gitignore
git commit -m "docs(tui-rust): build, install and test instructions"
```

---

## Self-review

**Spec coverage (SPEC-tui.md):**
- §3 naming/install → Task 1 (`Cargo.toml`), Task 14 (`pkgs-tui-rs` symlink, no `pkgs-tui`).
- §4.1–4.3 cache-first, streaming, refresh keeps selection → Tasks 7, 8 (`load_cache`, `apply_event`, `ensure_selection`, `r`), 12 (`start_stream`).
- §4.4 pkgs missing → Task 12 (`run`, exit 4, `render_no_pkgs`), Task 10 golden.
- §4.5 exit 2 badge and details error text → Task 8 (`SourceState::Error`), Task 10 (`render_sidebar`, `render_details`), Task 13.
- §4.5 other failure → Task 7 (`Event::Failed`), Task 8 (`status_error`), keeps cache: Task 8 test.
- §4.6 schema mismatch → Tasks 7, 8, 13.
- §5 regions, dimming, collapse below 80×24, `--ascii` → Task 10.
- §6 views all/recent/diff/help, `N` cycle, no-snapshot line → Tasks 8, 9, 10.
- §7 filter ranking, `Esc`/`Enter` semantics, `1–9`/`Space`/`a`, sort cycle persisted per view in `state.toml`, selection identity, `g`/`G`/`PgUp`/`PgDn`, `Enter` details → Tasks 3, 4, 6, 8.
- §8 copy keys, toasts, missing command message, `w` confirm, clipboard order and `--clipboard` → Tasks 5, 9, 11, 12.
- §9 CLI flags and exit codes → Task 12.
- §10 first frame ≤100 ms: cache load is one `read_to_string` + serde parse before the first `draw` (Task 12); filter ≤16 ms at 2 000 rows: `rows()` is O(n log n) with string lowercasing, acceptable; not pinned by a test (noted, no benchmark task added).
- §11 fixtures, fake pkgs, unit tests, goldens, key-driven tests, injected clipboard → Tasks 1, 5, 7, 10, 13.
- Gap found and fixed: `--source` needed re-application after the `start` event repopulates sources → handled in `event_loop` (Task 12).

**Placeholder scan:** `todo!()` appears only in Step 1 code that Step 3 of the same task replaces, and in Task 8's `copy_command` stub that Task 11 replaces and whose test is explicitly skipped until then. No "TBD", no "similar to Task N".

**Type consistency:** `Key = (String, String)` everywhere; `Row` has `pkg, tier, change, confirmed` in Tasks 8, 10; `SourceRow` fields match between Tasks 8 and 10; `Event` variants match between Tasks 7, 8, 12, 13; `PkgsError::NoSnapshot` `Display` text equals the string Task 9's test asserts; `App::new` signature is identical in Tasks 8, 10, 11, 12, 13; `buffer_to_string` is `pub` in `ui` and used by Tasks 10 and 13.

**Review Focus:** all five pinned: unknown fields (Task 1), EOF without `end` (Tasks 7, 8), same-name different-source (Tasks 8, 11), offset/null sorting (Task 4), tiny terminal (Task 10).
