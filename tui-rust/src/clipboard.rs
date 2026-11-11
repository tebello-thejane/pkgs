//! Clipboard backends (SPEC-tui §8). The backend is chosen once at start; the action
//! keys only ever copy text, nothing is executed.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub const CLIP_EXE: &str = "/mnt/c/Windows/System32/clip.exe";
const WSL_INTEROP: &str = "/proc/sys/fs/binfmt_misc/WSLInterop";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    Clip,
    Wl,
    Xclip,
    Xsel,
    Osc52,
}

impl Backend {
    /// Name shown in the help view.
    pub fn name(self) -> &'static str {
        match self {
            Backend::Clip => "clip.exe",
            Backend::Wl => "wl-copy",
            Backend::Xclip => "xclip",
            Backend::Xsel => "xsel",
            Backend::Osc52 => "OSC 52",
        }
    }
}

/// The facts backend selection depends on, gathered once so the choice is a pure function.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Probe {
    pub wsl: bool,
    pub clip_exe: bool,
    pub wayland: bool,
    pub wl_copy: bool,
    pub display: bool,
    pub xclip: bool,
    pub xsel: bool,
}

fn on_path(bin: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file()))
}

fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

impl Probe {
    pub fn from_system() -> Probe {
        Probe {
            wsl: Path::new(WSL_INTEROP).exists() || env_set("WSL_INTEROP"),
            clip_exe: Path::new(CLIP_EXE).is_file(),
            wayland: env_set("WAYLAND_DISPLAY"),
            wl_copy: on_path("wl-copy"),
            display: env_set("DISPLAY"),
            xclip: on_path("xclip"),
            xsel: on_path("xsel"),
        }
    }
}

/// First usable backend, in the spec's order.
pub fn select(probe: &Probe) -> Backend {
    if probe.wsl && probe.clip_exe {
        Backend::Clip
    } else if probe.wayland && probe.wl_copy {
        Backend::Wl
    } else if probe.display && probe.xclip {
        Backend::Xclip
    } else if probe.display && probe.xsel {
        Backend::Xsel
    } else {
        Backend::Osc52
    }
}

/// `--clipboard clip|wl|x|osc52`. `x` picks xclip, or xsel when only that exists.
pub fn forced(name: &str, probe: &Probe) -> Option<Backend> {
    match name {
        "clip" => Some(Backend::Clip),
        "wl" => Some(Backend::Wl),
        "x" => Some(if !probe.xclip && probe.xsel {
            Backend::Xsel
        } else {
            Backend::Xclip
        }),
        "osc52" => Some(Backend::Osc52),
        _ => None,
    }
}

/// Where copied text goes. Tests inject a recorder; no test touches `clip.exe`.
pub trait Clipboard {
    fn name(&self) -> String;
    fn copy(&mut self, text: &str) -> Result<(), String>;
}

pub struct SystemClipboard {
    pub backend: Backend,
}

fn pipe_to(program: &str, args: &[&str], text: &str) -> Result<(), String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    {
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        stdin
            .write_all(text.as_bytes())
            .map_err(|e| format!("{program}: {e}"))?;
    }
    // xclip and wl-copy fork to serve the selection; waiting on the parent is enough.
    let status = child.wait().map_err(|e| format!("{program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program}: {status}"))
    }
}

pub fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// The OSC 52 sequence that asks the terminal to set its clipboard.
pub fn osc52(text: &str) -> String {
    format!("\x1b]52;c;{}\x07", base64(text.as_bytes()))
}

impl Clipboard for SystemClipboard {
    fn name(&self) -> String {
        self.backend.name().to_string()
    }

    fn copy(&mut self, text: &str) -> Result<(), String> {
        let text = text.strip_suffix('\n').unwrap_or(text);
        match self.backend {
            Backend::Clip => pipe_to(CLIP_EXE, &[], text),
            Backend::Wl => pipe_to("wl-copy", &[], text),
            Backend::Xclip => pipe_to("xclip", &["-selection", "clipboard"], text),
            Backend::Xsel => pipe_to("xsel", &["--clipboard", "--input"], text),
            Backend::Osc52 => {
                let mut out = std::io::stdout().lock();
                out.write_all(osc52(text).as_bytes())
                    .and_then(|_| out.flush())
                    .map_err(|e| format!("OSC 52: {e}"))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_follows_the_spec_order() {
        let all = Probe {
            wsl: true,
            clip_exe: true,
            wayland: true,
            wl_copy: true,
            display: true,
            xclip: true,
            xsel: true,
        };
        let cases = [
            (all.clone(), Backend::Clip),
            (
                Probe {
                    wsl: false,
                    ..all.clone()
                },
                Backend::Wl,
            ),
            (
                Probe {
                    clip_exe: false,
                    wl_copy: false,
                    ..all.clone()
                },
                Backend::Xclip,
            ),
            (
                Probe {
                    wsl: false,
                    wayland: false,
                    xclip: false,
                    ..all.clone()
                },
                Backend::Xsel,
            ),
            (
                Probe {
                    wsl: false,
                    wayland: false,
                    display: false,
                    ..all.clone()
                },
                Backend::Osc52,
            ),
            (Probe::default(), Backend::Osc52),
        ];
        for (probe, want) in cases {
            assert_eq!(select(&probe), want, "{probe:?}");
        }
    }

    #[test]
    fn forcing_a_backend() {
        let p = Probe::default();
        assert_eq!(forced("clip", &p), Some(Backend::Clip));
        assert_eq!(forced("wl", &p), Some(Backend::Wl));
        assert_eq!(forced("x", &p), Some(Backend::Xclip));
        assert_eq!(forced("osc52", &p), Some(Backend::Osc52));
        assert_eq!(forced("pbcopy", &p), None);
        let only_xsel = Probe {
            xsel: true,
            ..Probe::default()
        };
        assert_eq!(forced("x", &only_xsel), Some(Backend::Xsel));
    }

    #[test]
    fn base64_matches_known_vectors() {
        let cases = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("sudo snap remove glow", "c3VkbyBzbmFwIHJlbW92ZSBnbG93"),
        ];
        for (text, want) in cases {
            assert_eq!(base64(text.as_bytes()), want);
        }
    }

    #[test]
    fn osc52_wraps_the_payload() {
        assert_eq!(osc52("foo"), "\x1b]52;c;Zm9v\x07");
    }
}
