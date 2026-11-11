//! Command line (SPEC-tui §9). Usage errors exit 1.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::timefmt::Window;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const USAGE: &str = "\
usage: pkgs-tui [--pkgs-bin PATH] [--clipboard clip|wl|x|osc52] [--no-cache]
                [--source S[,S…]] [--view all|recent|diff|dups]
                [--since 1h|24h|7d|30d] [--ascii] [--color auto|rgb|ansi|none]
                [--no-mouse] [QUERY]
       pkgs-tui --version | --help";

pub const HELP: &str = "\
Full-screen browser over the pkgs inventory. Everything shown comes from running
pkgs; the action keys copy a command to the clipboard and never run it.

arguments:
  QUERY                 pre-fill the filter

options:
  --pkgs-bin PATH       the pkgs executable (default: PKGS_BIN, then pkgs on PATH)
  --clipboard BACKEND   force a clipboard backend: clip, wl, x or osc52
  --no-cache            skip the cached inventory and wait for the live run
  --source S[,S…]       start with only these sources checked
  --view VIEW           start in all, recent, diff or dups
  --since WINDOW        recent view window: 1h, 24h, 7d or 30d
  --ascii               ASCII glyphs instead of box drawing and symbols
  --color MODE          auto (default), rgb, ansi or none; NO_COLOR also disables
  --no-mouse            do not capture the mouse
  --version             print the version and exit
  -h, --help            print this help and exit

Press ? inside the TUI for the key map.

exit codes:
  0  quit    1  usage error    4  pkgs was not found";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StartView {
    #[default]
    All,
    Recent,
    Diff,
    Dups,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorMode {
    #[default]
    Auto,
    Rgb,
    Ansi,
    None,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Args {
    pub pkgs_bin: Option<PathBuf>,
    pub clipboard: Option<String>,
    pub no_cache: bool,
    pub sources: Option<Vec<String>>,
    pub view: StartView,
    pub since: Option<Window>,
    pub ascii: bool,
    pub color: ColorMode,
    pub no_mouse: bool,
    pub query: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    Run(Args),
    Version,
    Help,
}

fn text(value: OsString, flag: &str) -> Result<String, String> {
    value
        .into_string()
        .map_err(|_| format!("{flag}: value is not valid UTF-8"))
}

/// Parse arguments, the program name already removed.
pub fn parse<I, S>(argv: I) -> Result<Parsed, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    use lexopt::prelude::*;
    let mut parser = lexopt::Parser::from_args(argv);
    let mut args = Args::default();
    let mut query: Option<String> = None;
    while let Some(arg) = parser.next().map_err(|e| e.to_string())? {
        match arg {
            Long("version") => return Ok(Parsed::Version),
            Short('h') | Long("help") => return Ok(Parsed::Help),
            Long("pkgs-bin") => {
                let v = parser.value().map_err(|e| e.to_string())?;
                args.pkgs_bin = Some(PathBuf::from(v));
            }
            Long("clipboard") => {
                let v = text(parser.value().map_err(|e| e.to_string())?, "--clipboard")?;
                if !["clip", "wl", "x", "osc52"].contains(&v.as_str()) {
                    return Err(format!(
                        "--clipboard: {v:?} is not one of clip, wl, x, osc52"
                    ));
                }
                args.clipboard = Some(v);
            }
            Long("no-cache") => args.no_cache = true,
            Long("source") => {
                let v = text(parser.value().map_err(|e| e.to_string())?, "--source")?;
                let ids: Vec<String> = v
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect();
                if ids.is_empty() {
                    return Err("--source: no source id given".into());
                }
                args.sources.get_or_insert_with(Vec::new).extend(ids);
            }
            Long("view") => {
                let v = text(parser.value().map_err(|e| e.to_string())?, "--view")?;
                args.view = match v.as_str() {
                    "all" => StartView::All,
                    "recent" => StartView::Recent,
                    "diff" => StartView::Diff,
                    "dups" => StartView::Dups,
                    _ => {
                        return Err(format!(
                            "--view: {v:?} is not one of all, recent, diff, dups"
                        ));
                    }
                };
            }
            Long("since") => {
                let v = text(parser.value().map_err(|e| e.to_string())?, "--since")?;
                args.since = match Window::parse(&v) {
                    Some(w) if w != Window::All => Some(w),
                    _ => {
                        return Err(format!("--since: {v:?} is not one of 1h, 24h, 7d, 30d"));
                    }
                };
            }
            Long("ascii") => args.ascii = true,
            Long("no-mouse") => args.no_mouse = true,
            Long("color") | Long("colour") => {
                let v = text(parser.value().map_err(|e| e.to_string())?, "--color")?;
                args.color = match v.as_str() {
                    "auto" => ColorMode::Auto,
                    "rgb" => ColorMode::Rgb,
                    "ansi" => ColorMode::Ansi,
                    "none" => ColorMode::None,
                    _ => {
                        return Err(format!(
                            "--color: {v:?} is not one of auto, rgb, ansi, none"
                        ));
                    }
                };
            }
            Value(v) => {
                if query.is_some() {
                    return Err("only one QUERY is accepted; quote it if it has spaces".into());
                }
                query = Some(text(v, "QUERY")?);
            }
            other => return Err(other.unexpected().to_string()),
        }
    }
    args.query = query.unwrap_or_default();
    Ok(Parsed::Run(args))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(argv: &[&str]) -> Args {
        match parse(argv.iter().copied()).unwrap() {
            Parsed::Run(a) => a,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn defaults() {
        assert_eq!(run(&[]), Args::default());
    }

    #[test]
    fn every_option() {
        let a = run(&[
            "--pkgs-bin",
            "/x/pkgs",
            "--clipboard",
            "osc52",
            "--no-cache",
            "--source",
            "cargo,apt",
            "--source=uv",
            "--view",
            "recent",
            "--since",
            "24h",
            "--ascii",
            "--color",
            "ansi",
            "--no-mouse",
            "ekp",
        ]);
        assert_eq!(a.pkgs_bin, Some(PathBuf::from("/x/pkgs")));
        assert_eq!(a.clipboard.as_deref(), Some("osc52"));
        assert!(a.no_cache && a.ascii && a.no_mouse);
        assert_eq!(
            a.sources,
            Some(vec!["cargo".to_string(), "apt".into(), "uv".into()])
        );
        assert_eq!(a.view, StartView::Recent);
        assert_eq!(a.since, Some(Window::H24));
        assert_eq!(a.color, ColorMode::Ansi);
        assert_eq!(a.query, "ekp");
    }

    #[test]
    fn version_and_help() {
        assert_eq!(parse(["--version"]).unwrap(), Parsed::Version);
        assert_eq!(parse(["-h"]).unwrap(), Parsed::Help);
        assert_eq!(parse(["--help"]).unwrap(), Parsed::Help);
    }

    #[test]
    fn usage_errors() {
        let bad: [&[&str]; 9] = [
            &["--since", "all"],
            &["--since", "2w"],
            &["--view", "tree"],
            &["--clipboard", "pbcopy"],
            &["--color", "pink"],
            &["--nope"],
            &["one", "two"],
            &["--pkgs-bin"],
            &["--source", ","],
        ];
        for argv in bad {
            assert!(parse(argv.iter().copied()).is_err(), "{argv:?}");
        }
    }
}
