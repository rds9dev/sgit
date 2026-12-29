use std::path::Path;

#[derive(Debug, Clone)]
pub struct Finding {
    pub file: String,
    pub line: Option<usize>,
    pub kind: &'static str,
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn is_secret_file(path: &str) -> bool {
    let name = base_name(path).to_lowercase();
    if matches!(
        name.as_str(),
        ".env.example" | ".env.sample" | ".env.template" | ".env.dist"
    ) {
        return false;
    }
    if name == ".env" || name.starts_with(".env.") {
        return true;
    }
    if matches!(
        name.as_str(),
        ".netrc"
            | ".npmrc"
            | "credentials"
            | "credentials.json"
            | "id_rsa"
            | "id_dsa"
            | "id_ecdsa"
            | "id_ed25519"
    ) {
        return true;
    }
    if name.starts_with("id_rsa.") || name.starts_with("id_ed25519.") {
        return !name.ends_with(".pub");
    }
    if name.starts_with("service-account") && name.ends_with(".json") {
        return true;
    }
    [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

fn is_token_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')
}

fn has_prefixed_token(line: &str, prefix: &str, min_len: usize) -> bool {
    let bytes = line.as_bytes();
    let mut start = 0;
    while let Some(pos) = line[start..].find(prefix) {
        let at = start + pos + prefix.len();
        let mut len = 0;
        while at + len < bytes.len() && is_token_char(bytes[at + len]) {
            len += 1;
        }
        if len >= min_len {
            return true;
        }
        start = at;
    }
    false
}

fn has_aws_key(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut start = 0;
    while let Some(pos) = line[start..].find("AKIA") {
        let at = start + pos;
        if at + 20 <= bytes.len()
            && bytes[at..at + 20]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return true;
        }
        start = at + 4;
    }
    false
}

fn placeholder(value: &str) -> bool {
    let v = value.to_lowercase();
    v.is_empty()
        || v.contains("example")
        || v.contains("dummy")
        || v.contains("placeholder")
        || v.contains("your-")
        || v.contains("your_")
        || v.contains("xxxx")
        || v.contains("${")
        || v.contains("process.env")
        || v.contains("os.environ")
        || v.contains("getenv")
        || v == "null"
        || v == "none"
        || v == "true"
        || v == "false"
}

fn has_assignment_secret(line: &str) -> bool {
    let lower = line.to_lowercase();
    for key in [
        "password",
        "passwd",
        "api_key",
        "apikey",
        "api-key",
        "secret",
        "access_token",
        "auth_token",
        "private_key",
        "client_secret",
    ] {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(key) {
            let after = start + pos + key.len();
            let rest = line[after..].trim_start();
            let rest = match rest.strip_prefix('=').or_else(|| rest.strip_prefix(':')) {
                Some(r) => r.trim_start(),
                None => {
                    start = after;
                    continue;
                }
            };
            let quote = rest.chars().next();
            if quote == Some('"') || quote == Some('\'') {
                let q = quote.unwrap();
                if let Some(end) = rest[1..].find(q) {
                    let value = &rest[1..1 + end];
                    if value.len() >= 8 && !placeholder(value) {
                        return true;
                    }
                }
            }
            start = after;
        }
    }
    false
}

pub fn scan_line(line: &str) -> bool {
    if line.contains("BEGIN") && line.contains("PRIVATE KEY") {
        return true;
    }
    if has_aws_key(line) {
        return true;
    }
    for (prefix, min) in [
        ("ghp_", 20),
        ("gho_", 20),
        ("github_pat_", 20),
        ("sk-ant-", 20),
        ("sk-proj-", 20),
        ("sk-", 32),
        ("xoxb-", 10),
        ("xoxp-", 10),
        ("AIza", 30),
        ("glpat-", 20),
    ] {
        if has_prefixed_token(line, prefix, min) {
            return true;
        }
    }
    if let Some(pos) = line.find("Bearer ") {
        let rest = &line[pos + 7..];
        let len = rest.bytes().take_while(|b| is_token_char(*b) || *b == b'.').count();
        if len >= 24 {
            return true;
        }
    }
    has_assignment_secret(line)
}

pub fn scan_file_names(files: &[String], kind: &'static str) -> Vec<Finding> {
    files
        .iter()
        .filter(|f| is_secret_file(f))
        .map(|f| Finding { file: f.clone(), line: None, kind })
        .collect()
}

pub fn scan_diff(diff: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut file = String::new();
    let mut line_no = 0usize;
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ b/") {
            file = rest.to_string();
        } else if line.starts_with("@@") {
            if let Some(plus) = line.split('+').nth(1) {
                let num: String = plus.chars().take_while(|c| c.is_ascii_digit()).collect();
                line_no = num.parse().unwrap_or(0);
            }
        } else if let Some(added) = line.strip_prefix('+') {
            if !line.starts_with("+++") && scan_line(added) {
                findings.push(Finding {
                    file: file.clone(),
                    line: Some(line_no),
                    kind: "secret_value",
                });
            }
            line_no += 1;
        } else if !line.starts_with('-') {
            line_no += 1;
        }
    }
    findings
}

pub fn scan_working_files(root: &str, files: &[String]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for file in files {
        if is_secret_file(file) {
            continue;
        }
        let path = Path::new(root).join(file);
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if bytes.iter().take(8192).any(|b| *b == 0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(1_000_000)]);
        for (i, line) in text.lines().enumerate() {
            if scan_line(line) {
                findings.push(Finding {
                    file: file.clone(),
                    line: Some(i + 1),
                    kind: "secret_value",
                });
                break;
            }
        }
    }
    findings
}

pub fn dedupe(findings: Vec<Finding>) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    for f in findings {
        if !out.iter().any(|o| {
            o.file == f.file && o.line == f.line && (o.kind == f.kind || f.line.is_none())
        }) {
            out.push(f);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_file_names() {
        assert!(is_secret_file(".env"));
        assert!(is_secret_file("config/.env.production"));
        assert!(!is_secret_file(".env.example"));
        assert!(is_secret_file("certs/server.pem"));
        assert!(is_secret_file("id_ed25519"));
        assert!(!is_secret_file("id_ed25519.pub"));
        assert!(!is_secret_file("src/main.rs"));
    }

    #[test]
    fn secret_values() {
        assert!(scan_line("token = \"ghp_1234567890abcdefghij1234\""));
        assert!(scan_line("password = \"hunter2hunter2\""));
        assert!(scan_line("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert!(!scan_line("password = \"example-password\""));
        assert!(!scan_line("let token = process.env.TOKEN;"));
        assert!(!scan_line("fn main() {}"));
    }

    #[test]
    fn diff_scan_reports_file_and_line() {
        let diff = "+++ b/src/main.rs\n@@ -0,0 +3 @@\n+let x = 1;\n+let password = \"hunter2hunter2\";\n";
        let findings = scan_diff(diff);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].file, "src/main.rs");
        assert_eq!(findings[0].line, Some(4));
    }
}
