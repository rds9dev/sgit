use std::io::IsTerminal;

pub fn color_enabled(json: bool) -> bool {
    if json || std::env::var_os("NO_COLOR").is_some() {
        return false;
    }
    match crate::config::load_color() {
        crate::config::ColorMode::Always => true,
        crate::config::ColorMode::Never => false,
        crate::config::ColorMode::Auto => {
            std::io::stdout().is_terminal()
                && std::env::var("TERM").map(|t| t != "dumb").unwrap_or(true)
        }
    }
}

pub fn paint(enabled: bool, code: &str, s: &str) -> String {
    if enabled {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn green(enabled: bool, s: &str) -> String {
    paint(enabled, "32", s)
}
pub fn red(enabled: bool, s: &str) -> String {
    paint(enabled, "31", s)
}
pub fn yellow(enabled: bool, s: &str) -> String {
    paint(enabled, "33", s)
}
pub fn cyan(enabled: bool, s: &str) -> String {
    paint(enabled, "36", s)
}
pub fn bold(enabled: bool, s: &str) -> String {
    paint(enabled, "1", s)
}

pub fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub fn json_str(s: &str) -> String {
    format!("\"{}\"", json_escape(s))
}

pub fn json_list(items: &[String]) -> String {
    let inner: Vec<String> = items.iter().map(|s| json_str(s)).collect();
    format!("[{}]", inner.join(","))
}

/// Remove terminal escape sequences (CSI, OSC hyperlinks/titles,
/// other ESC sequences) and control characters, keeping newline
/// and tab, so file names or remote text cannot spoof the terminal.
pub fn sanitize(s: &str) -> String {
    sanitize_inner(s, false)
}

/// Like sanitize, but keeps SGR color sequences (ESC[...m) that git
/// itself emitted for --color=always diff output. OSC and every
/// other escape sequence from file content is still removed.
pub fn sanitize_keep_color(s: &str) -> String {
    sanitize_inner(s, true)
}

fn sanitize_inner(s: &str, keep_color: bool) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\x1b' {
            if i + 1 >= chars.len() {
                break;
            }
            match chars[i + 1] {
                '[' => {
                    // CSI: parameters/intermediates until final byte.
                    let mut j = i + 2;
                    while j < chars.len() && !('\x40'..='\x7e').contains(&chars[j]) {
                        j += 1;
                    }
                    if j < chars.len() {
                        if keep_color && chars[j] == 'm' {
                            out.extend(&chars[i..=j]);
                        }
                        i = j + 1;
                    } else {
                        break;
                    }
                }
                ']' => {
                    // OSC: until BEL or ESC \.
                    let mut j = i + 2;
                    while j < chars.len() {
                        if chars[j] == '\x07' {
                            j += 1;
                            break;
                        }
                        if chars[j] == '\x1b' && j + 1 < chars.len() && chars[j + 1] == '\\' {
                            j += 2;
                            break;
                        }
                        j += 1;
                    }
                    i = j;
                }
                _ => {
                    // Other ESC sequences: ESC + intermediates + final.
                    let mut j = i + 1;
                    while j < chars.len() && ('\x20'..='\x2f').contains(&chars[j]) {
                        j += 1;
                    }
                    if j < chars.len() {
                        j += 1;
                    }
                    i = j;
                }
            }
            continue;
        }
        if c == '\n' || c == '\t' || !c.is_control() {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// Mask credentials in URLs and known token shapes. The pattern set
/// lives in scan.rs so masking and detection cannot drift apart.
pub fn mask_secrets(s: &str) -> String {
    crate::scan::mask_secrets(s)
}

pub fn clean_error(s: &str) -> String {
    // Sanitize first, then mask: removing control/escape bytes
    // can re-join a split token, and the masker must see the
    // re-joined form.
    mask_secrets(&sanitize(s))
}

/// Sanitize + mask for success output (commit messages, log
/// subjects, branch names, ...), not just errors.
pub fn clean(s: &str) -> String {
    mask_secrets(&sanitize(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_json() {
        assert_eq!(json_str("a\"b\nc"), "\"a\\\"b\\nc\"");
        assert_eq!(json_list(&["x".into(), "y".into()]), "[\"x\",\"y\"]");
    }

    #[test]
    fn sanitizes_and_masks() {
        assert_eq!(sanitize("a\x1b[31mb\x07c"), "abc");
        assert_eq!(
            mask_secrets("fatal: https://user:s3cretpass@github.com/x.git"),
            "fatal: https://***@github.com/x.git"
        );
        let masked = mask_secrets(&format!("token ghp_{} end", "a".repeat(36)));
        assert_eq!(masked, "token ghp_*** end");
        assert_eq!(mask_secrets("https://github.com/x"), "https://github.com/x");
    }

    #[test]
    fn clean_masks_rejoined_token() {
        // Control byte removal re-joins the value; masking runs
        // after sanitizing so it still gets masked.
        let cleaned = clean("password = \"hunter2\x07hunter2\"");
        assert!(!cleaned.contains("hunter2"), "{cleaned}");
    }

    #[test]
    fn strips_osc_and_csi() {
        assert_eq!(
            sanitize("a\x1b]8;;https://example.com\x07link\x1b]8;;\x07b"),
            "alinkb"
        );
        assert_eq!(sanitize("a\x1b[2Kb"), "ab");
        assert_eq!(sanitize_keep_color("a\x1b[31mb\x1b[0mc"), "a\x1b[31mb\x1b[0mc");
        assert_eq!(sanitize_keep_color("a\x1b]0;title\x07b"), "ab");
    }
}
