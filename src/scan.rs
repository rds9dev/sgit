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
    let lower_path = path.to_lowercase();
    if name.ends_with(".example")
        || name.ends_with(".sample")
        || name.ends_with(".template")
        || name.ends_with(".dist")
    {
        return false;
    }
    if name == ".env" || name.starts_with(".env.") || name.ends_with(".env") {
        return true;
    }
    if matches!(
        name.as_str(),
        ".envrc"
            | ".netrc"
            | ".npmrc"
            | ".git-credentials"
            | ".pgpass"
            | ".htpasswd"
            | ".pypirc"
            | ".terraformrc"
            | ".dockercfg"
            | "credentials"
            | "credentials.json"
            | "credentials.yml"
            | "credentials.yaml"
            | "credentials.toml"
            | "secrets.json"
            | "secrets.yml"
            | "secrets.yaml"
            | "secrets.toml"
            | "service_account.json"
            | "kubeconfig"
            | "kubeconfig.yml"
            | "kubeconfig.yaml"
            | "terraform.tfstate"
    ) {
        return true;
    }
    if lower_path.ends_with(".kube/config") {
        return true;
    }
    if name.starts_with("id_") {
        return !name.ends_with(".pub");
    }
    if name.starts_with("service-account") && name.ends_with(".json") {
        return true;
    }
    if name.starts_with("firebase-adminsdk-") && name.ends_with(".json") {
        return true;
    }
    [
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".keystore",
        ".jks",
        ".ppk",
        ".kdbx",
        ".ovpn",
        ".keytab",
        ".tfstate",
        ".tfstate.backup",
        ".tfvars",
        ".tfvars.json",
        ".kubeconfig",
    ]
    .iter()
    .any(|ext| name.ends_with(ext))
}

fn is_token_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')
}

fn boundary_before(bytes: &[u8], at: usize) -> bool {
    at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_')
}

/// Whole-value placeholder judgment. A real secret that merely contains
/// "example" somewhere does not pass; only values that are placeholders
/// as a whole do.
pub fn placeholder(value: &str) -> bool {
    let v = value
        .trim()
        .trim_matches(|c| {
            matches!(
                c,
                '"' | '\'' | '`' | '<' | '>' | '[' | ']' | '{' | '}' | ';' | ','
            )
        })
        .to_lowercase();
    if v.is_empty() {
        return true;
    }
    if matches!(
        v.as_str(),
        "null"
            | "none"
            | "true"
            | "false"
            | "undefined"
            | "nil"
            | "n/a"
            | "na"
            | "todo"
            | "changeme"
            | "change-me"
            | "change_me"
            | "example"
            | "dummy"
            | "fake"
            | "test"
            | "sample"
            | "placeholder"
            | "password"
            | "secret"
            | "token"
            | "redacted"
            | "your-token"
            | "your_token"
            | "your-key"
            | "your_key"
            | "your-password"
            | "your_password"
            | "insert-here"
            | "replace-me"
            | "replace_me"
    ) {
        return true;
    }
    for head in [
        "example",
        "dummy",
        "fake",
        "sample",
        "placeholder",
        "changeme",
        "change-me",
        "your",
        "insert",
        "replace",
        "test",
    ] {
        if let Some(rest) = v.strip_prefix(head) {
            if rest.starts_with('-') || rest.starts_with('_') {
                return true;
            }
        }
    }
    if v.starts_with("${")
        || v.starts_with("{{")
        || v.starts_with('$')
        || v.starts_with("process.env")
        || v.starts_with("os.environ")
        || v.starts_with("getenv")
        || v.starts_with("env(")
        || v.starts_with("env.")
        || v.starts_with("config.")
        || v.starts_with("settings.")
        || v.starts_with("vault:")
    {
        return true;
    }
    let core: String = v
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | '.'))
        .collect();
    if core.len() >= 4 && core.chars().all(|c| matches!(c, 'x' | '*' | '.' | '0')) {
        return true;
    }
    if core.len() >= 8 && core.chars().all(|c| c == core.chars().next().unwrap()) {
        return true;
    }
    false
}

fn placeholder_token(token: &str, prefix: &str) -> bool {
    let rest = token[prefix.len()..].to_lowercase();
    if placeholder(&rest) {
        return true;
    }
    if (prefix == "AKIA" || prefix == "ASIA") && token.ends_with("EXAMPLE") {
        return true;
    }
    let core: String = rest
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | '.'))
        .collect();
    !core.is_empty() && core.chars().all(|c| matches!(c, 'x' | '*'))
}

fn has_prefixed_token(line: &str, prefix: &str, min_len: usize) -> bool {
    let bytes = line.as_bytes();
    let mut start = 0;
    while let Some(pos) = line[start..].find(prefix) {
        let at = start + pos;
        let body = at + prefix.len();
        let mut len = 0;
        while body + len < bytes.len() && is_token_char(bytes[body + len]) {
            len += 1;
        }
        if boundary_before(bytes, at)
            && len >= min_len
            && !placeholder_token(&line[at..body + len], prefix)
        {
            return true;
        }
        start = body;
    }
    false
}

fn has_aws_key(line: &str) -> bool {
    let bytes = line.as_bytes();
    for prefix in ["AKIA", "ASIA"] {
        let mut start = 0;
        while let Some(pos) = line[start..].find(prefix) {
            let at = start + pos;
            if boundary_before(bytes, at)
                && at + 20 <= bytes.len()
                && bytes[at..at + 20]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && !placeholder_token(&line[at..at + 20], prefix)
            {
                return true;
            }
            start = at + 4;
        }
    }
    false
}

fn has_sendgrid(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut start = 0;
    while let Some(pos) = line[start..].find("SG.") {
        let at = start + pos;
        let rest = &line[at + 3..];
        let mut parts = rest.splitn(2, '.');
        let a = parts.next().unwrap_or("");
        let b = parts.next().unwrap_or("");
        let take = |s: &str| s.bytes().take_while(|c| is_token_char(*c)).count();
        if boundary_before(bytes, at) && take(a) >= 16 && take(b) >= 32 {
            return true;
        }
        start = at + 3;
    }
    false
}

fn has_discord_webhook(line: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = line[start..].find("/api/webhooks/") {
        let at = start + pos;
        let before = &line[..at];
        if before.contains("discord.com") || before.contains("discordapp.com") {
            let rest = &line[at + 14..];
            let mut parts = rest.splitn(2, '/');
            let id = parts.next().unwrap_or("");
            let token = parts.next().unwrap_or("");
            let id_len = id.bytes().take_while(|c| c.is_ascii_digit()).count();
            let tok_len = token.bytes().take_while(|c| is_token_char(*c)).count();
            if id_len >= 10 && tok_len >= 20 && !placeholder(&token[..tok_len]) {
                return true;
            }
        }
        start = at + 14;
    }
    false
}

fn has_telegram_token(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && boundary_before(bytes, i) {
            let mut j = i;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            let digits = j - i;
            if (8..=10).contains(&digits) && j < bytes.len() && bytes[j] == b':' {
                let body = &line[j + 1..];
                let len = body.bytes().take_while(|c| is_token_char(*c)).count();
                if len >= 30 && body.starts_with("AA") {
                    return true;
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    false
}

/// Three dot-separated base64-ish segments: Discord bot tokens and JWTs.
fn has_dotted_token(line: &str) -> bool {
    for word in line.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
    {
        let parts: Vec<&str> = word.split('.').collect();
        if parts.len() != 3 || parts.iter().any(|p| p.is_empty()) {
            continue;
        }
        if placeholder(word) {
            continue;
        }
        let (a, b, c) = (parts[0], parts[1], parts[2]);
        if a.starts_with("eyJ") && a.len() >= 10 && b.len() >= 10 && c.len() >= 10 {
            return true;
        }
        if a.len() >= 24 && b.len() == 6 && c.len() >= 27 {
            return true;
        }
    }
    false
}

fn has_url_credentials(line: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = line[start..].find("://") {
        let at = start + pos + 3;
        let rest = &line[at..];
        let end = rest
            .find(|c: char| {
                matches!(
                    c,
                    '/' | '?' | '#' | ' ' | '\t' | '"' | '\'' | '`' | ')' | ']' | '}'
                )
            })
            .unwrap_or(rest.len());
        let authority = &rest[..end];
        if let Some((userinfo, host)) = authority.rsplit_once('@') {
            if let Some((user, pass)) = userinfo.split_once(':') {
                if !user.is_empty()
                    && pass.len() >= 4
                    && !placeholder(pass)
                    && !host.is_empty()
                    && !host.starts_with("example.")
                    && host != "localhost"
                {
                    return true;
                }
            }
        }
        start = at;
    }
    false
}

fn key_segments(key: &str) -> Vec<String> {
    let mut segments = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in key.chars() {
        if c == '_' || c == '-' || c == '.' {
            if !cur.is_empty() {
                segments.push(cur.to_lowercase());
                cur = String::new();
            }
            prev_lower = false;
        } else if c.is_ascii_uppercase() && prev_lower {
            segments.push(cur.to_lowercase());
            cur = String::new();
            cur.push(c);
            prev_lower = false;
        } else {
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        segments.push(cur.to_lowercase());
    }
    segments
}

fn sensitive_key(key: &str) -> bool {
    let segments = key_segments(key);
    if segments.is_empty() {
        return false;
    }
    let last = segments.last().unwrap().as_str();
    if matches!(
        last,
        "url"
            | "uri"
            | "endpoint"
            | "id"
            | "name"
            | "path"
            | "file"
            | "dir"
            | "host"
            | "port"
            | "user"
            | "username"
            | "type"
            | "enabled"
            | "header"
            | "prefix"
    ) {
        return false;
    }
    let joined = segments.join("");
    if matches!(
        joined.as_str(),
        "token"
            | "password"
            | "passwd"
            | "secret"
            | "apikey"
            | "auth"
            | "credential"
            | "credentials"
            | "privatekey"
            | "clientsecret"
            | "accesstoken"
            | "authtoken"
            | "refreshtoken"
            | "sessionkey"
            | "encryptionkey"
            | "signingkey"
    ) {
        return true;
    }
    if matches!(
        last,
        "token"
            | "key"
            | "secret"
            | "password"
            | "passwd"
            | "credential"
            | "credentials"
            | "auth"
    ) {
        return true;
    }
    segments
        .iter()
        .any(|s| matches!(s.as_str(), "password" | "passwd" | "secret" | "token" | "apikey"))
}

fn value_is_secret(value: &str, key: &str) -> bool {
    let v = value.trim().trim_end_matches(|c| matches!(c, ';' | ','));
    if v.len() < 8 || placeholder(v) {
        return false;
    }
    if key.eq_ignore_ascii_case("key") && v.len() < 16 {
        return false;
    }
    true
}

fn has_assignment_secret(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        let quoted_key = c == '"' || c == '\'';
        if !(c.is_ascii_alphabetic() || c == '_' || quoted_key) {
            i += 1;
            continue;
        }
        let (key, after_key) = if quoted_key {
            let q = bytes[i];
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] != q {
                j += 1;
            }
            if j >= bytes.len() {
                break;
            }
            (&line[i + 1..j], j + 1)
        } else {
            let mut j = i;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b'-' | b'.'))
            {
                j += 1;
            }
            (&line[i..j], j)
        };
        i = after_key;
        if !sensitive_key(key) && !key.eq_ignore_ascii_case("key") {
            continue;
        }
        let mut j = after_key;
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        if line[j..].starts_with("==") {
            continue;
        }
        let sep_len = if line[j..].starts_with(":=") {
            2
        } else if j < bytes.len() && (bytes[j] == b'=' || bytes[j] == b':') {
            if bytes[j] == b':' && line[j..].starts_with("://") {
                continue;
            }
            1
        } else {
            continue;
        };
        j += sep_len;
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        if j >= bytes.len() {
            continue;
        }
        let value = if matches!(bytes[j], b'"' | b'\'' | b'`') {
            let q = bytes[j];
            let mut k = j + 1;
            while k < bytes.len() && bytes[k] != q {
                if bytes[k] == b'\\' {
                    k += 1;
                }
                k += 1;
            }
            &line[j + 1..k.min(bytes.len())]
        } else {
            let mut k = j;
            while k < bytes.len()
                && !matches!(
                    bytes[k],
                    b' ' | b'\t' | b',' | b';' | b'}' | b']' | b')' | b'#'
                )
            {
                k += 1;
            }
            &line[j..k]
        };
        if value_is_secret(value, key) {
            return true;
        }
    }
    false
}

pub fn scan_line(line: &str) -> bool {
    if line.contains("BEGIN") && line.contains("PRIVATE KEY") {
        return true;
    }
    if has_aws_key(line)
        || has_sendgrid(line)
        || has_discord_webhook(line)
        || has_telegram_token(line)
        || has_dotted_token(line)
        || has_url_credentials(line)
    {
        return true;
    }
    for (prefix, min) in [
        ("ghp_", 20),
        ("gho_", 20),
        ("ghu_", 20),
        ("ghs_", 20),
        ("ghr_", 20),
        ("github_pat_", 20),
        ("glpat-", 20),
        ("sk-ant-", 20),
        ("sk-proj-", 20),
        ("sk_live_", 16),
        ("rk_live_", 16),
        ("whsec_", 16),
        ("sk-", 32),
        ("xoxb-", 10),
        ("xoxp-", 10),
        ("xoxa-", 10),
        ("xoxr-", 10),
        ("xoxs-", 10),
        ("xapp-", 10),
        ("npm_", 30),
        ("AIza", 30),
        ("mfa.", 60),
    ] {
        if has_prefixed_token(line, prefix, min) {
            return true;
        }
    }
    if let Some(pos) = line.find("Bearer ") {
        let rest = &line[pos + 7..];
        let len = rest
            .bytes()
            .take_while(|b| is_token_char(*b) || *b == b'.')
            .count();
        if len >= 24 && !placeholder(&rest[..len]) {
            return true;
        }
    }
    has_assignment_secret(line)
}

pub fn scan_file_names(files: &[String], kind: &'static str) -> Vec<Finding> {
    files
        .iter()
        .filter(|f| is_secret_file(f))
        .map(|f| Finding {
            file: f.clone(),
            line: None,
            kind,
        })
        .collect()
}

pub fn scan_text(text: &str, label: &str) -> Vec<Finding> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| scan_line(line))
        .map(|(i, _)| Finding {
            file: label.to_string(),
            line: Some(i + 1),
            kind: "secret_value",
        })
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

pub const MAX_FILE_BYTES: u64 = 5_000_000;

pub fn scan_working_files(root: &str, files: &[String]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for file in files {
        if is_secret_file(file) {
            continue;
        }
        let path = Path::new(root).join(file);
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if meta.len() > MAX_FILE_BYTES {
            findings.push(Finding {
                file: file.clone(),
                line: None,
                kind: "scan_too_large",
            });
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            findings.push(Finding {
                file: file.clone(),
                line: None,
                kind: "scan_failed",
            });
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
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

    fn tok(prefix: &str, n: usize) -> String {
        format!("{prefix}{}", &"aB3dE6gH".repeat(n / 8 + 1)[..n])
    }

    #[test]
    fn secret_file_names() {
        for f in [
            ".env",
            "config/.env.production",
            "prod.env",
            ".envrc",
            "secrets.yaml",
            "secrets.json",
            "credentials.yml",
            "service_account.json",
            "firebase-adminsdk-abc123.json",
            ".git-credentials",
            ".pgpass",
            ".htpasswd",
            ".pypirc",
            "kubeconfig",
            "terraform.tfstate",
            "main.tfvars",
            "key.ppk",
            "vault.kdbx",
            "client.ovpn",
            "id_rsa",
            "id_ecdsa_sk",
            "certs/server.pem",
        ] {
            assert!(is_secret_file(f), "{f}");
        }
        for f in [
            ".env.example",
            "prod.env.example",
            "id_ed25519.pub",
            "src/main.rs",
            "secrets.example.yaml",
        ] {
            assert!(!is_secret_file(f), "{f}");
        }
    }

    #[test]
    fn secret_values() {
        assert!(scan_line(&format!("token = \"{}\"", tok("ghp_", 36))));
        assert!(scan_line("password = \"hunter2hunter2\""));
        assert!(scan_line("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert!(!scan_line("password = \"example-password\""));
        assert!(!scan_line("let token = process.env.TOKEN;"));
        assert!(!scan_line("fn main() {}"));
        assert!(!scan_line(
            "let task = \"task-1234567890abcdefghijklmnopqrst\";"
        ));
    }

    #[test]
    fn more_token_patterns() {
        assert!(scan_line(&tok("sk_live_", 24)));
        assert!(scan_line(&tok("rk_live_", 24)));
        assert!(scan_line(&tok("whsec_", 32)));
        assert!(scan_line(&tok("ghu_", 36)));
        assert!(scan_line(&tok("ghs_", 36)));
        assert!(scan_line(&tok("ghr_", 36)));
        assert!(scan_line(&tok("npm_", 36)));
        assert!(scan_line(&tok("xapp-", 20)));
        assert!(scan_line("ASIA1234567890ABCDEF"));
        assert!(!scan_line("AKIAIOSFODNN7EXAMPLE"));
        let sg = format!("SG.{}.{}", "aB3dE6gH".repeat(3), "aB3dE6gH".repeat(6));
        assert!(scan_line(&sg));
        let jwt = format!(
            "eyJ{}.{}.{}",
            "aB3dE6gH".repeat(2),
            "aB3dE6gH".repeat(3),
            "aB3dE6gH".repeat(4)
        );
        assert!(scan_line(&jwt));
        let discord = format!("{}.{}.{}", "M".repeat(24), "aB3dE6", "aB3dE6gH".repeat(5));
        assert!(scan_line(&discord));
        let webhook = format!(
            "https://discord.com/api/webhooks/123456789012345678/{}",
            "aB3dE6gH".repeat(8)
        );
        assert!(scan_line(&webhook));
        let telegram = format!("123456789:AA{}", "aB3dE6gH".repeat(4));
        assert!(scan_line(&telegram));
        assert!(scan_line("postgres://user:s3cretpass@db.internal:5432/app"));
        assert!(!scan_line("https://example.com/path"));
        assert!(!scan_line("https://user:examplepass@example.com/"));
    }

    #[test]
    fn assignment_forms() {
        assert!(scan_line("token: hunter2hunter2"));
        assert!(scan_line("DB_PASSWORD=hunter2hunter2"));
        assert!(scan_line("\"api_key\": \"hunter2hunter2\""));
        assert!(scan_line("{\"secret\": \"hunter2hunter2\"}"));
        assert!(scan_line("apiKey := \"hunter2hunter2\""));
        assert!(scan_line("auth_token = `hunter2hunter2`"));
        assert!(scan_line("export MY_TOKEN=hunter2hunter2"));
        assert!(scan_line("client_secret: hunter2hunter2 # comment"));
        assert!(!scan_line("token_url = \"https://example.com/token\""));
        assert!(!scan_line("monkey = \"hunter2hunter2\""));
        assert!(!scan_line("password = \"changeme\""));
        assert!(!scan_line("password = \"test\""));
        assert!(!scan_line("api_key = \"${API_KEY}\""));
        assert!(scan_line("password = \"realpass-example-inside\""));
        assert!(scan_line("password = \"test12345678\""));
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
