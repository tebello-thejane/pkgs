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

    #[test]
    fn path_honours_xdg_state_home() {
        let dir = tempfile::tempdir().unwrap();
        unsafe { std::env::set_var("XDG_STATE_HOME", dir.path()); }
        assert_eq!(State::path(), Some(dir.path().join("pkgs-tui/state.toml")));
        unsafe { std::env::remove_var("XDG_STATE_HOME"); }
    }
}