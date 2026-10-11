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
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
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
        assert_eq!(choose(&env(true, true, true, &[CLIP_EXE, "wl-copy", "xclip"])), Backend::Clip);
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
        assert_eq!(r.copied, vec!["sudo snap remove glow".to_string()]);
    }

    #[test]
    fn osc52_encodes_base64() {
        let mut sink = Vec::new();
        Osc52 { out: &mut sink }.copy("hi").unwrap();
        assert_eq!(String::from_utf8(sink).unwrap(), "\x1b]52;c;aGk=\x07");
    }
}