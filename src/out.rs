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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_json() {
        assert_eq!(json_str("a\"b\nc"), "\"a\\\"b\\nc\"");
        assert_eq!(json_list(&["x".into(), "y".into()]), "[\"x\",\"y\"]");
    }
}
