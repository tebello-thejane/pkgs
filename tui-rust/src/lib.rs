//! pkgs-tui: a full-screen browser over the `pkgs` inventory.
//!
//! Everything shown comes from running `pkgs` (SPEC-tui §4). The crate is split so that
//! the logic (`app`) never touches a terminal or a process, and can be driven by tests.

pub mod app;
pub mod cli;
pub mod clipboard;
pub mod fuzzy;
pub mod model;
pub mod pkgs;
pub mod sort;
pub mod state;
pub mod text;
pub mod theme;
pub mod timefmt;
pub mod ui;
