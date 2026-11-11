//! The optional state file, `$XDG_STATE_HOME/pkgs-tui/state.toml` (SPEC-tui §7).
//!
//! It keeps the sort per view, the sidebar and details visibility and the recent window.
//! A missing or corrupt file is ignored. The keys `sidebar`, `recent_window` and `[sort]`
//! are shared with the Python TUI; `details` and `[reverse]` are this TUI's own, and the
//! Python reader skips them.

use std::path::{Path, PathBuf};

use crate::sort::SortKey;
use crate::timefmt::Window;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewSort {
    pub key: SortKey,
    pub reverse: bool,
}

impl ViewSort {
    const fn new(key: SortKey) -> ViewSort {
        ViewSort {
            key,
            reverse: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct UiState {
    pub sidebar: bool,
    pub details: bool,
    pub recent_window: Window,
    pub sort_all: ViewSort,
    pub sort_recent: ViewSort,
    pub sort_diff: ViewSort,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            sidebar: true,
            details: true,
            recent_window: Window::D7,
            sort_all: ViewSort::new(SortKey::Name),
            sort_recent: ViewSort::new(SortKey::Installed),
            sort_diff: ViewSort::new(SortKey::Source),
        }
    }
}

/// Where the state file lives, from `XDG_STATE_HOME` or `HOME`.
pub fn state_path(xdg_state_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    let base = match xdg_state_home.filter(|s| !s.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => PathBuf::from(home.filter(|s| !s.is_empty())?)
            .join(".local")
            .join("state"),
    };
    Some(base.join("pkgs-tui").join("state.toml"))
}

/// Read state from TOML text. Anything unreadable falls back to the default, field by field.
pub fn parse(text: &str) -> UiState {
    let mut state = UiState::default();
    let Ok(table) = text.parse::<toml::Table>() else {
        return state;
    };
    if let Some(b) = table.get("sidebar").and_then(|v| v.as_bool()) {
        state.sidebar = b;
    }
    if let Some(b) = table.get("details").and_then(|v| v.as_bool()) {
        state.details = b;
    }
    if let Some(w) = table
        .get("recent_window")
        .and_then(|v| v.as_str())
        .and_then(Window::parse)
    {
        state.recent_window = w;
    }
    let sort = table.get("sort").and_then(|v| v.as_table());
    let reverse = table.get("reverse").and_then(|v| v.as_table());
    for (name, slot) in [
        ("all", &mut state.sort_all),
        ("recent", &mut state.sort_recent),
        ("diff", &mut state.sort_diff),
    ] {
        if let Some(key) = sort
            .and_then(|t| t.get(name))
            .and_then(|v| v.as_str())
            .and_then(SortKey::parse)
        {
            slot.key = key;
        }
        if let Some(r) = reverse.and_then(|t| t.get(name)).and_then(|v| v.as_bool()) {
            slot.reverse = r;
        }
    }
    state
}

pub fn render(state: &UiState) -> String {
    format!(
        "sidebar = {}\ndetails = {}\nrecent_window = \"{}\"\n\n[sort]\nall = \"{}\"\nrecent = \"{}\"\ndiff = \"{}\"\n\n[reverse]\nall = {}\nrecent = {}\ndiff = {}\n",
        state.sidebar,
        state.details,
        state.recent_window.as_str(),
        state.sort_all.key.as_str(),
        state.sort_recent.key.as_str(),
        state.sort_diff.key.as_str(),
        state.sort_all.reverse,
        state.sort_recent.reverse,
        state.sort_diff.reverse,
    )
}

pub fn load(path: &Path) -> UiState {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(_) => UiState::default(),
    }
}

/// Write the file through a sibling temporary and a rename, so a crash never leaves half
/// a file for the next start to ignore.
pub fn save(path: &Path, state: &UiState) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, render(state))?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let state = UiState {
            sidebar: false,
            details: false,
            recent_window: Window::D30,
            sort_all: ViewSort {
                key: SortKey::Version,
                reverse: true,
            },
            sort_recent: ViewSort::new(SortKey::Name),
            sort_diff: ViewSort::new(SortKey::Installed),
        };
        assert_eq!(parse(&render(&state)), state);
    }

    #[test]
    fn reads_the_python_tui_file() {
        let text = "sidebar = true\nrecent_window = \"all\"\n\n[sort]\nall = \"name\"\nrecent = \"installed\"\ndiff = \"source\"\n";
        let state = parse(text);
        assert_eq!(state.recent_window, Window::All);
        assert_eq!(state.sort_diff.key, SortKey::Source);
        assert!(state.details, "absent key keeps its default");
    }

    #[test]
    fn corrupt_or_wrongly_typed_input_falls_back() {
        assert_eq!(parse("this is [not toml"), UiState::default());
        let state = parse("sidebar = \"yes\"\nrecent_window = \"2w\"\n[sort]\nall = \"size\"\n");
        assert_eq!(state, UiState::default());
    }

    #[test]
    fn path_prefers_xdg_state_home() {
        assert_eq!(
            state_path(Some("/x/state"), Some("/home/u")),
            Some(PathBuf::from("/x/state/pkgs-tui/state.toml"))
        );
        assert_eq!(
            state_path(None, Some("/home/u")),
            Some(PathBuf::from("/home/u/.local/state/pkgs-tui/state.toml"))
        );
        assert_eq!(
            state_path(Some(""), Some("/home/u")),
            Some(PathBuf::from("/home/u/.local/state/pkgs-tui/state.toml"))
        );
        assert_eq!(state_path(None, None), None);
    }

    #[test]
    fn save_then_load() {
        let dir = std::env::temp_dir().join(format!("pkgs-tui-state-{}", std::process::id()));
        let path = dir.join("nested").join("state.toml");
        let state = UiState {
            sidebar: false,
            ..UiState::default()
        };
        save(&path, &state).unwrap();
        assert_eq!(load(&path), state);
        assert_eq!(load(&dir.join("absent.toml")), UiState::default());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
