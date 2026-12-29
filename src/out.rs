use std::io::IsTerminal;

pub fn color_enabled(json: bool) -> bool {
    !json && std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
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

/// Remove terminal control characters (keeping newline and tab) so file
/// names or remote error text cannot spoof the terminal.
pub fn sanitize(s: &str) -> String {
    s.chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect()
}

const MASK_PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "sk-ant-",
    "sk-proj-",
    "sk_live_",
    "rk_live_",
    "whsec_",
    "sk-",
    "xoxb-",
    "xoxp-",
    "xapp-",
    "npm_",
    "AIza",
];

/// Mask credentials in URLs and known token shapes in error text.
pub fn mask_secrets(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find("://") {
        let after = &rest[pos + 3..];
        let end = after
            .find(|c: char| matches!(c, '/' | '?' | '#' | ' ' | '\t' | '\n' | '"' | '\''))
            .unwrap_or(after.len());
        let authority = &after[..end];
        if let Some(at) = authority.rfind('@') {
            out.push_str(&rest[..pos + 3]);
            out.push_str("***");
            out.push_str(&after[at..end]);
            rest = &after[end..];
            continue;
        }
        out.push_str(&rest[..pos + 3]);
        rest = after;
    }
    out.push_str(rest);

    let mut masked = out;
    for prefix in MASK_PREFIXES {
        let mut result = String::with_capacity(masked.len());
        let mut rest = masked.as_str();
        while let Some(pos) = rest.find(prefix) {
            let body = pos + prefix.len();
            let len = rest[body..]
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                .count();
            if len >= 8 {
                result.push_str(&rest[..body]);
                result.push_str("***");
                rest = &rest[body + len..];
            } else {
                result.push_str(&rest[..body]);
                rest = &rest[body..];
            }
        }
        result.push_str(rest);
        masked = result;
    }
    masked
}

pub fn clean_error(s: &str) -> String {
    sanitize(&mask_secrets(s))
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
        assert_eq!(sanitize("a\x1b[31mb\x07c"), "a[31mbc");
        assert_eq!(
            mask_secrets("fatal: https://user:s3cretpass@github.com/x.git"),
            "fatal: https://***@github.com/x.git"
        );
        let masked = mask_secrets(&format!("token ghp_{} end", "a".repeat(36)));
        assert_eq!(masked, "token ghp_*** end");
        assert_eq!(mask_secrets("https://github.com/x"), "https://github.com/x");
    }
}
