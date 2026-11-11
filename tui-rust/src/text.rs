//! Width-aware string helpers: `~` abbreviation and truncation on either side.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Display width in terminal cells.
pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Replace a leading `$HOME` with `~`. Only a whole path component is replaced.
pub fn tilde(path: &str, home: &str) -> String {
    if home.is_empty() || home == "/" {
        return path.to_string();
    }
    match path.strip_prefix(home) {
        Some("") => "~".to_string(),
        Some(rest) if rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}

/// Keep the end of `s`, with `ellipsis` in front when something was cut.
pub fn truncate_left(s: &str, max: usize, ellipsis: &str) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let room = max.saturating_sub(width(ellipsis));
    if room == 0 {
        return ellipsis.chars().take(max).collect();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut used = 0;
    for ch in s.chars().rev() {
        let w = ch.width().unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        kept.push(ch);
    }
    kept.reverse();
    format!("{ellipsis}{}", kept.into_iter().collect::<String>())
}

/// Keep the start of `s`, with `ellipsis` behind when something was cut.
pub fn truncate_right(s: &str, max: usize, ellipsis: &str) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let room = max.saturating_sub(width(ellipsis));
    if room == 0 {
        return ellipsis.chars().take(max).collect();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in s.chars() {
        let w = ch.width().unwrap_or(0);
        if used + w > room {
            break;
        }
        used += w;
        out.push(ch);
    }
    out.push_str(ellipsis);
    out
}

/// The first line of a block of text, trimmed; used for stderr in status messages.
pub fn first_line(s: &str) -> &str {
    s.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

/// `1 package`, `3 packages`.
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_abbreviates_whole_components_only() {
        let cases = [
            ("/home/wsl/.cargo/bin/rg", "/home/wsl", "~/.cargo/bin/rg"),
            ("/home/wsl", "/home/wsl", "~"),
            ("/home/wslx/bin", "/home/wsl", "/home/wslx/bin"),
            ("/usr/bin/ack", "/home/wsl", "/usr/bin/ack"),
            ("/usr/bin/ack", "", "/usr/bin/ack"),
            ("/usr/bin/ack", "/", "/usr/bin/ack"),
        ];
        for (path, home, want) in cases {
            assert_eq!(tilde(path, home), want);
        }
    }

    #[test]
    fn truncation_keeps_the_informative_end() {
        assert_eq!(
            truncate_left("~/.cargo/bin/ekphos", 12, "…"),
            "…/bin/ekphos"
        );
        assert_eq!(truncate_left("short", 12, "…"), "short");
        assert_eq!(truncate_left("abcdef", 1, "…"), "…");
        assert_eq!(truncate_left("abcdef", 0, "…"), "");
        assert_eq!(truncate_left("abcdefgh", 6, "..."), "...fgh");
        assert_eq!(truncate_right("0.50.20-beta.4", 8, "…"), "0.50.20…");
        assert_eq!(truncate_right("abc", 3, "…"), "abc");
    }

    #[test]
    fn truncation_respects_wide_characters() {
        let out = truncate_right("日本語のパッケージ", 7, "…");
        assert!(width(&out) <= 7, "{out}");
        let out = truncate_left("日本語のパッケージ", 7, "…");
        assert!(width(&out) <= 7, "{out}");
    }

    #[test]
    fn first_line_skips_blank_lines() {
        assert_eq!(first_line("\n  boom: it broke\nmore"), "boom: it broke");
        assert_eq!(first_line(""), "");
    }

    #[test]
    fn plurals() {
        assert_eq!(plural(1, "package", "packages"), "1 package");
        assert_eq!(plural(0, "package", "packages"), "0 packages");
    }
}
