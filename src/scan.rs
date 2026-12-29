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
    // Peel backup/temp suffixes (.env.bak, secrets.yaml.old, id_rsa~)
    // and judge the name underneath, repeatedly.
    let mut name = base_name(path).to_lowercase();
    loop {
        let stripped = [".bak", ".backup", ".old", ".orig", ".save", ".swp", ".swo", ".tmp", ".temp", ".copy", "~"]
            .iter()
            .find_map(|suffix| name.strip_suffix(suffix).map(|s| s.to_string()));
        match stripped {
            Some(s) if !s.is_empty() => name = s,
            _ => break,
        }
    }
    let lower_path = path.to_lowercase();
    if name.ends_with(".example")
        || name.ends_with(".sample")
        || name.ends_with(".template")
        || name.ends_with(".dist")
        || name.contains(".example.")
        || name.contains(".sample.")
        || name.contains(".template.")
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
            | "application_default_credentials.json"
            | "auth.json"
            | ".auth.json"
            | "oauth_token.json"
            | "access_token.json"
            | "refresh_token.json"
            | "client_secret.json"
            | "client-secret.json"
            | "google-credentials.json"
            | "kubeconfig"
            | "kubeconfig.yml"
            | "kubeconfig.yaml"
            | "terraform.tfstate"
    ) {
        return true;
    }
    if lower_path.ends_with(".kube/config")
        || lower_path.ends_with(".aws/credentials")
        || lower_path.ends_with(".docker/config.json")
        || lower_path.contains(".config/gcloud/")
    {
        return true;
    }
    // SSH private keys: known names only, so id_card.png / id_list.txt
    // are not flagged.
    if matches!(
        name.as_str(),
        "id_rsa"
            | "id_dsa"
            | "id_ecdsa"
            | "id_ed25519"
            | "id_ecdsa_sk"
            | "id_ed25519_sk"
            | "id_xmss"
            | "identity"
    ) {
        return true;
    }
    if name.starts_with("service-account") && name.ends_with(".json") {
        return true;
    }
    if name.starts_with("firebase-adminsdk-") && name.ends_with(".json") {
        return true;
    }
    if (name.starts_with("client_secret") || name.starts_with("client-secret"))
        && name.ends_with(".json")
    {
        return true;
    }
    if (name.starts_with("private_key") || name.starts_with("privatekey"))
        && !name.ends_with(".pub")
        && !name.ends_with(".md")
    {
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
        ".p8",
        ".asc",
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

/// Boundary, but a single alphanumeric character glued to the front
/// (xghp_...) does not hide the token. Two or more glued characters
/// still count as part of a longer word (task-... is not sk-...).
fn boundary_relaxed(bytes: &[u8], at: usize) -> bool {
    if boundary_before(bytes, at) {
        return true;
    }
    at >= 1 && (at == 1 || boundary_before(bytes, at - 1))
}

/// Words that may appear in a placeholder value. A value made only of
/// these words (your-api-token, test-key, example-password) is a
/// placeholder; test-<real secret> is not, because the secret part is
/// not one of these words.
fn generic_placeholder_words(v: &str) -> bool {
    const WORDS: &[&str] = &[
        "your", "my", "the", "a", "an", "api", "key", "keys", "token", "tokens",
        "password", "passwd", "pass", "secret", "secrets", "auth", "credential",
        "credentials", "here", "example", "dummy", "fake", "sample", "test",
        "placeholder", "change", "me", "changeme", "insert", "replace", "with", "value", "string", "goes", "this", "is", "not", "no", "none",
        "null", "redacted", "removed", "hidden", "masked", "xxxx", "xxx", "xx",
        "todo", "tbd", "n", "a", "na", "undefined", "nil", "true", "false",
        "private", "public", "access", "refresh", "session", "cookie", "bearer",
        "basic", "user", "username", "name", "id", "code", "pin", "otp",
        "webhook", "url", "endpoint", "host", "domain", "site", "app", "client",
        "server", "localhost", "some", "any", "one",
        "two", "first", "second", "new", "old", "set", "put", "enter", "fill",
        "in", "of", "to", "for", "from", "by", "on", "at", "and", "or",
        "please", "must", "should", "will", "can", "do", "does", "did",
    ];
    if v.len() > 64 {
        return false;
    }
    let parts: Vec<&str> = v
        .split(|c| matches!(c, '-' | '_' | '.' | '/' | ' ' | ':'))
        .filter(|part| !part.is_empty())
        .collect();
    !parts.is_empty()
        && parts.iter().all(|part| {
            WORDS.contains(part)
                || part.chars().all(|c| matches!(c, 'x' | '*' | '0'))
                || (part.len() <= 3 && part.chars().all(|c| c.is_ascii_digit()))
        })
}

/// An identifier chain like TOKEN, config.api_key or process.env.TOKEN.
/// Length-capped so config.<long secret> does not pass.
fn identifier_chain(v: &str, max_total: usize) -> bool {
    !v.is_empty()
        && v.len() <= max_total
        && v.split('.').all(|part| {
            // A config/env name segment is snake_case, UPPER_CASE or
            // camelCase. A segment mixing upper+lower+digits looks
            // like a secret value, not a name: config.<secret> must
            // not pass just because it is identifier-shaped.
            let has_upper = part.chars().any(|c| c.is_ascii_uppercase());
            let has_lower = part.chars().any(|c| c.is_ascii_lowercase());
            let has_digit = part.chars().any(|c| c.is_ascii_digit());
            !part.is_empty()
                && part.len() <= 32
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                && !part.chars().next().unwrap().is_ascii_digit()
                && !(has_upper && has_lower && has_digit)
        })
}

/// Shell-style environment variable name: UPPER_SNAKE or lower_snake,
/// never mixed-case-with-digits like a secret value.
fn env_name(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 64
        && (v.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            || v.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        && !v.chars().next().unwrap().is_ascii_digit()
}

/// Whole-value placeholder judgment. Only values that are placeholders
/// as a whole pass: a real secret glued behind test-/your-/$/config.
/// is still a secret.
pub fn placeholder(value: &str) -> bool {
    // Keep the original case: $API_KEY is an env reference,
    // $<mixed-case secret> is not, and lowercasing first would
    // make them indistinguishable.
    let raw = value
        .trim()
        .trim_matches(|c| matches!(c, '"' | '\'' | '`' | ';' | ','))
        .to_string();
    let raw = raw
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .or_else(|| raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')))
        .map(|s| s.to_string())
        .unwrap_or(raw);
    let v = raw.to_lowercase();
    if v.is_empty() {
        return true;
    }
    if generic_placeholder_words(&v) {
        return true;
    }
    // Environment / config references, whole value only.
    if let Some(inner) = raw.strip_prefix("${").and_then(|s| s.strip_suffix('}')) {
        let name = inner.split([':', '-', '?', '+']).next().unwrap_or("");
        return env_name(name) && inner.len() <= 96;
    }
    if let Some(inner) = raw.strip_prefix("{{").and_then(|s| s.strip_suffix("}}")) {
        return identifier_chain(inner.trim(), 64);
    }
    if let Some(rest) = raw.strip_prefix('$') {
        // $TOKEN, $env:TOKEN -- not $<secret>
        let rest = rest.strip_prefix("env:").unwrap_or(rest);
        return env_name(rest);
    }
    for head in ["process.env.", "os.environ.", "config.", "settings.", "env."] {
        if v.starts_with(head) {
            return identifier_chain(&raw[head.len()..], 48);
        }
    }
    if v.starts_with("vault:") {
        let rest = &raw["vault:".len()..];
        return rest.len() <= 64
            && rest.split('/').all(|part| identifier_chain(part, 32));
    }
    for head in ["getenv(", "env(", "os.environ.get(", "os.getenv("] {
        if v.starts_with(head) {
            let rest = &raw[head.len()..];
            let inner = rest.trim_end_matches(')').trim_matches(|c| c == '"' || c == '\'');
            return identifier_chain(inner, 64);
        }
    }
    if v.starts_with("os.environ[") {
        let rest = &raw["os.environ[".len()..];
        let inner = rest.trim_end_matches(']').trim_matches(|c| c == '"' || c == '\'');
        return identifier_chain(inner, 64);
    }
    let core: String = v
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | '.'))
        .collect();
    if core.len() >= 4 && core.chars().all(|c| matches!(c, 'x' | '*' | '0')) {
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

/// Known token prefixes and the minimum body length after the prefix.
/// Shared by scanning and masking so the two cannot drift apart.
pub const TOKEN_PREFIXES: &[(&str, usize)] = &[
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
    ("sk_test_", 16),
    ("rk_live_", 16),
    ("rk_test_", 16),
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
    ("hf_", 20),
    ("ya29.", 20),
    ("gsk_", 20),
    ("xai-", 20),
    ("dop_v1_", 32),
    ("pplx-", 20),
    ("r8_", 30),
    ("sntryu_", 20),
    ("pypi-", 20),
];

fn has_prefixed_token(line: &str, prefix: &str, min_len: usize) -> bool {
    // Distinctive prefixes (ghp_, sk_live_, glpat-, ...) count even
    // when glued to a preceding word: xghp_... or myghp_... must not
    // slip through. Short generic ones (sk-, AIza, r8_) keep a
    // boundary check, relaxed by one glued character.
    let strong = prefix.len() >= 4 && prefix != "AIza" && prefix != "mfa.";
    let bytes = line.as_bytes();
    let mut start = 0;
    while let Some(pos) = line[start..].find(prefix) {
        let at = start + pos;
        let body = at + prefix.len();
        let mut len = 0;
        while body + len < bytes.len() && is_token_char(bytes[body + len]) {
            len += 1;
        }
        let boundary_ok = strong || boundary_relaxed(bytes, at);
        if boundary_ok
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
            if boundary_relaxed(bytes, at)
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
        if boundary_relaxed(bytes, at) && take(a) >= 16 && take(b) >= 32 {
            return true;
        }
        start = at + 3;
    }
    false
}

fn has_discord_webhook(line: &str) -> bool {
    let lower = line.to_lowercase();
    for marker in ["/api/webhooks/", "/webhooks/"] {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(marker) {
            let at = start + pos;
            // Only the versioned form may use the short marker:
            // discord.com/api/v10/webhooks/<id>/<token>
            let versioned = marker == "/webhooks/"
                && {
                    let before = &lower[..at];
                    before.ends_with("/api/v9")
                        || before.ends_with("/api/v10")
                        || before.ends_with("/api/v11")
                        || before.ends_with("/api/v12")
                };
            if marker == "/webhooks/" && !versioned {
                start = at + marker.len();
                continue;
            }
            let before = &lower[..at];
            if before.contains("discord.com") || before.contains("discordapp.com") {
                let rest = &line[at + marker.len()..];
                let mut parts = rest.splitn(2, '/');
                let id = parts.next().unwrap_or("");
                let token = parts.next().unwrap_or("");
                let id_len = id.bytes().take_while(|c| c.is_ascii_digit()).count();
                let tok_len = token.bytes().take_while(|c| is_token_char(*c)).count();
                if id_len >= 10 && tok_len >= 20 && !placeholder(&token[..tok_len]) {
                    return true;
                }
            }
            start = at + marker.len();
        }
    }
    // Slack incoming webhook: hooks.slack.com/services/T../B../<token>
    if let Some(pos) = lower.find("hooks.slack.com/services/") {
        let rest = &line[pos + 25..];
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() >= 3 {
            let tok_len = parts[2].bytes().take_while(|c| is_token_char(*c)).count();
            if tok_len >= 16 && !placeholder(&parts[2][..tok_len]) {
                return true;
            }
        }
    }
    false
}

fn has_telegram_token(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() && boundary_relaxed(bytes, i) {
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
    // JWT glued to a preceding character: xeyJ....
    let mut start = 0;
    while let Some(pos) = line[start..].find("eyJ") {
        let at = start + pos;
        let word: String = line[at..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            .collect();
        let parts: Vec<&str> = word.split('.').collect();
        if parts.len() == 3
            && parts[0].len() >= 10
            && parts[1].len() >= 10
            && parts[2].len() >= 10
            && !placeholder(&word)
        {
            return true;
        }
        start = at + 3;
    }
    false
}

/// Authorization: Bearer/Basic <token>, any case.
fn has_auth_header(line: &str) -> bool {
    let lower = line.to_lowercase();
    for (word, min) in [("bearer", 16usize), ("basic", 8usize)] {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(word) {
            let at = start + pos;
            let after = at + word.len();
            // Must be a standalone word followed by whitespace.
            let before_ok = at == 0
                || !(lower.as_bytes()[at - 1].is_ascii_alphanumeric()
                    || lower.as_bytes()[at - 1] == b'_');
            if before_ok && after < line.len() && matches!(line.as_bytes()[after], b' ' | b'\t') {
                let rest = line[after..].trim_start();
                let len = rest
                    .bytes()
                    .take_while(|b| is_token_char(*b) || matches!(b, b'.' | b'+' | b'/' | b'='))
                    .count();
                if len >= min && !placeholder(&rest[..len]) {
                    return true;
                }
            }
            start = after;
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
        if c == '_' || c == '-' || c == '.' || c == ' ' {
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
    let joined = segments.join("");
    // Known non-secret key shapes first: public_key, sort_key,
    // cache_key, password_hash and friends must not block.
    if segments.first().map(|s| s.as_str()) == Some("public")
        || matches!(
            joined.as_str(),
            "publickey"
                | "sortkey"
                | "cachekey"
                | "partitionkey"
                | "primarykey"
                | "foreignkey"
                | "uniquekey"
                | "indexkey"
                | "mapkey"
                | "objectkey"
                | "rowkey"
                | "hotkey"
                | "keyboard"
                | "keycode"
                | "keystore"
        )
        || matches!(last, "hash" | "digest" | "fingerprint" | "checksum")
    {
        return false;
    }
    // webhook_url / signed_url carry the secret in the URL itself,
    // unlike token_url (an endpoint that issues tokens).
    if matches!(last, "url" | "uri" | "endpoint") {
        return segments
            .iter()
            .any(|s| matches!(s.as_str(), "webhook" | "signed" | "secret" | "password"));
    }
    if matches!(
        last,
        "id"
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
            | "length"
            | "size"
            | "count"
            | "policy"
            | "required"
            | "field"
            | "label"
            | "hint"
            | "placeholder"
    ) {
        return false;
    }
    if matches!(
        joined.as_str(),
        "token"
            | "tokens"
            | "password"
            | "passwords"
            | "passwd"
            | "passphrase"
            | "secret"
            | "secrets"
            | "apikey"
            | "apikeys"
            | "auth"
            | "authorization"
            | "credential"
            | "credentials"
            | "privatekey"
            | "clientsecret"
            | "accesstoken"
            | "authtoken"
            | "refreshtoken"
            | "sessionkey"
            | "sessioncookie"
            | "encryptionkey"
            | "signingkey"
            | "cookie"
            | "pwd"
    ) {
        return true;
    }
    if matches!(
        last,
        "token"
            | "tokens"
            | "key"
            | "keys"
            | "secret"
            | "secrets"
            | "password"
            | "passwords"
            | "passwd"
            | "passphrase"
            | "credential"
            | "credentials"
            | "auth"
            | "cookie"
            | "pwd"
    ) {
        return true;
    }
    // db_pass / user_pass style, but not a bare "pass" (pass/fail).
    if last == "pass"
        && segments.iter().any(|s| {
            matches!(
                s.as_str(),
                "db" | "database" | "user" | "login" | "admin" | "root" | "mysql"
                    | "postgres" | "redis" | "mongo" | "smtp" | "ftp" | "ssh"
            )
        })
    {
        return true;
    }
    segments.iter().any(|s| {
        matches!(
            s.as_str(),
            "password" | "passwd" | "passphrase" | "secret" | "token" | "apikey"
        )
    })
}

fn value_is_secret(value: &str, key: &str) -> bool {
    let v = value.trim().trim_end_matches(|c| matches!(c, ';' | ','));
    if v.len() < 8 || placeholder(v) {
        return false;
    }
    if key.eq_ignore_ascii_case("key") && v.len() < 16 {
        return false;
    }
    let lower_key = key.to_lowercase();
    // pwd is often the working directory, not a password.
    if (lower_key == "pwd" || lower_key.ends_with("_pwd") || lower_key.ends_with(".pwd"))
        && (v.starts_with('/') || v.starts_with("~/") || v.starts_with("./") || v.starts_with("../"))
    {
        return false;
    }
    // A webhook/signed URL pointing at an example or localhost host
    // carries no real secret.
    if lower_key.contains("webhook") || lower_key.contains("signed") {
        let lower_v = v.to_lowercase();
        if lower_v.contains("example.") || lower_v.contains("localhost") {
            return false;
        }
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
        // Subscript form: config["password"] = ..., data['token'] = ...
        if j < bytes.len() && bytes[j] == b']' {
            j += 1;
        }
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
            j += 1;
        }
        if j >= bytes.len() {
            continue;
        }
        // XML element form: <password>value</password>
        if bytes[j] == b'>' {
            let rest = &line[j + 1..];
            let value = rest.split('<').next().unwrap_or("");
            if value_is_secret(value.trim(), key) {
                return true;
            }
            continue;
        }
        if line[j..].starts_with("==") || line[j..].starts_with("!=") {
            continue;
        }
        // Type annotation: password: str = "...", password string = "..."
        // Only when an '=' follows the type; otherwise ':' is the
        // YAML-style separator and what follows is the value.
        let mut value_at: Option<usize> = None;
        if bytes[j] == b':' && !line[j..].starts_with(":=") && !line[j..].starts_with("://") {
            let mut k = j + 1;
            while k < bytes.len() && (bytes[k] == b' ' || bytes[k] == b'\t') {
                k += 1;
            }
            let type_start = k;
            while k < bytes.len()
                && (bytes[k].is_ascii_alphanumeric()
                    || matches!(bytes[k], b'_' | b'<' | b'>' | b'[' | b']' | b',' | b'|' | b'.' | b' '))
            {
                k += 1;
            }
            if k > type_start && k < bytes.len() && bytes[k] == b'=' && !line[k..].starts_with("==") {
                value_at = Some(k + 1);
            }
        } else if bytes[j].is_ascii_alphabetic() || bytes[j] == b'_' {
            // Go/Java style: var password string = "..."
            let mut k = j;
            while k < bytes.len()
                && (bytes[k].is_ascii_alphanumeric() || matches!(bytes[k], b'_' | b'[' | b']' | b'*'))
            {
                k += 1;
            }
            let mut m = k;
            while m < bytes.len() && (bytes[m] == b' ' || bytes[m] == b'\t') {
                m += 1;
            }
            if m < bytes.len() && bytes[m] == b'=' && !line[m..].starts_with("==") {
                value_at = Some(m + 1);
            }
        }
        let mut j = match value_at {
            Some(at) => at,
            None => {
                let sep_len = if line[j..].starts_with(":=")
                    || line[j..].starts_with("=>")
                    || line[j..].starts_with(".=")
                {
                    2
                } else if bytes[j] == b'=' || bytes[j] == b':' {
                    if bytes[j] == b':' && line[j..].starts_with("://") {
                        continue;
                    }
                    1
                } else {
                    continue;
                };
                j + sep_len
            }
        };
        while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t' || bytes[j] == b'(') {
            j += 1;
        }
        if j >= bytes.len() {
            continue;
        }
        // f-string / byte-string prefix: password = f"..."
        if matches!(bytes[j], b'f' | b'F' | b'b' | b'B' | b'r' | b'R')
            && j + 1 < bytes.len()
            && matches!(bytes[j + 1], b'"' | b'\'')
        {
            j += 1;
        }
        let value = if matches!(bytes[j], b'"' | b'\'' | b'`') {
            let q = bytes[j];
            // Triple-quoted value on one line.
            if line[j..].len() >= 6 && line[j..].starts_with(&format!("{0}{0}{0}", q as char)) {
                let rest = &line[j + 3..];
                match rest.find(&format!("{0}{0}{0}", q as char)) {
                    Some(end) => &rest[..end],
                    None => rest,
                }
            } else {
                let mut k = j + 1;
                while k < bytes.len() && bytes[k] != q {
                    if bytes[k] == b'\\' {
                        k += 1;
                    }
                    k += 1;
                }
                &line[j + 1..k.min(bytes.len())]
            }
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
    // NULs from UTF-16 content that reached here undecoded must not
    // break token shapes apart.
    let cleaned;
    let line = if line.contains('\0') {
        cleaned = line.replace('\0', "");
        &cleaned
    } else {
        line
    };
    if line.contains("BEGIN") && line.contains("PRIVATE KEY") {
        return true;
    }
    if has_aws_key(line)
        || has_sendgrid(line)
        || has_discord_webhook(line)
        || has_telegram_token(line)
        || has_dotted_token(line)
        || has_url_credentials(line)
        || has_auth_header(line)
    {
        return true;
    }
    for (prefix, min) in TOKEN_PREFIXES {
        if has_prefixed_token(line, prefix, *min) {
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

/// Decode a C-quoted diff path ("b/path\tname") as git emits for
/// names with special characters.
fn unquote_diff_path(rest: &str) -> String {
    let rest = rest.trim_end();
    if let Some(inner) = rest.strip_prefix('"') {
        let mut out: Vec<u8> = Vec::new();
        let bytes = inner.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'"' => break,
                b'\\' if i + 1 < bytes.len() => {
                    let c = bytes[i + 1];
                    match c {
                        b'n' => { out.push(b'\n'); i += 2; }
                        b't' => { out.push(b'\t'); i += 2; }
                        b'r' => { out.push(b'\r'); i += 2; }
                        b'\\' => { out.push(b'\\'); i += 2; }
                        b'"' => { out.push(b'"'); i += 2; }
                        b'0'..=b'7' => {
                            let mut val: u32 = 0;
                            let mut n = 0;
                            while n < 3 && i + 1 + n < bytes.len()
                                && (b'0'..=b'7').contains(&bytes[i + 1 + n])
                            {
                                val = val * 8 + (bytes[i + 1 + n] - b'0') as u32;
                                n += 1;
                            }
                            out.push(val as u8);
                            i += 1 + n;
                        }
                        _ => { out.push(c); i += 2; }
                    }
                }
                b => { out.push(b); i += 1; }
            }
        }
        String::from_utf8_lossy(&out).to_string()
    } else {
        rest.to_string()
    }
}

pub fn scan_diff(diff: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    let mut file = String::new();
    let mut line_no = 0usize;
    let mut in_hunk = false;
    for line in diff.lines() {
        if line.starts_with("diff --git ") || line.starts_with("diff --cc ") {
            in_hunk = false;
            file = String::new();
            continue;
        }
        if !in_hunk {
            // Header area only: an added line whose content starts
            // with ++ (diff line +++password=...) is inside a hunk
            // and must be scanned, not mistaken for a header.
            if let Some(rest) = line.strip_prefix("+++ ") {
                let path = unquote_diff_path(rest);
                file = if path == "/dev/null" {
                    String::new()
                } else {
                    path.strip_prefix("b/").unwrap_or(&path).to_string()
                };
                continue;
            }
            if line.starts_with("@@") {
                if let Some(plus) = line.split(" +").nth(1) {
                    let num: String =
                        plus.chars().take_while(|c| c.is_ascii_digit()).collect();
                    line_no = num.parse().unwrap_or(0);
                }
                in_hunk = true;
                continue;
            }
            continue;
        }
        // Inside a hunk.
        if line.starts_with("@@") {
            if let Some(plus) = line.split(" +").nth(1) {
                let num: String = plus.chars().take_while(|c| c.is_ascii_digit()).collect();
                line_no = num.parse().unwrap_or(0);
            }
        } else if let Some(added) = line.strip_prefix('+') {
            if scan_line(added) {
                findings.push(Finding {
                    file: file.clone(),
                    line: Some(line_no),
                    kind: "secret_value",
                });
            }
            line_no += 1;
        } else if line.starts_with('-') {
            // Removed line: new-file line number does not advance.
        } else if line.starts_with('\\') {
            // "\ No newline at end of file": not a content line.
        } else {
            // Context line (leading space, or empty).
            line_no += 1;
        }
    }
    findings
}

/// Decode UTF-16/32 content when it clearly is that encoding.
/// Ok(Some(text)): decoded. Ok(None): not UTF-16/32, caller treats
/// the bytes as UTF-8/binary. Err: it claimed to be UTF-16/32 (BOM
/// or strong NUL pattern) but could not be decoded -- the caller
/// must block rather than guess.
pub fn decode_wide_text(bytes: &[u8]) -> Result<Option<String>, ()> {
    fn decode_utf16(units: &[u16]) -> Result<String, ()> {
        char::decode_utf16(units.iter().copied())
            .collect::<Result<String, _>>()
            .map_err(|_| ())
    }
    // UTF-32 BOMs first (FF FE 00 00 would look like UTF-16LE).
    if bytes.len() >= 4 && (bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00])
        || bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF]))
    {
        let le = bytes[0] == 0xFF;
        if bytes.len() % 4 != 0 {
            return Err(());
        }
        let mut out = String::new();
        for chunk in bytes[4..].chunks_exact(4) {
            let v = if le {
                u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
            } else {
                u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
            };
            out.push(char::from_u32(v).ok_or(())?);
        }
        return Ok(Some(out));
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let le = bytes[0] == 0xFF;
        let body = &bytes[2..];
        if body.len() % 2 != 0 {
            return Err(());
        }
        let units: Vec<u16> = body
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        return decode_utf16(&units).map(Some);
    }
    // No BOM: judge by NUL distribution. ASCII-heavy UTF-16LE has
    // NULs almost only at odd offsets, UTF-16BE at even offsets.
    if bytes.len() >= 8 && bytes.len() % 2 == 0 {
        let pairs = bytes.len() / 2;
        let nul_even = bytes.iter().step_by(2).filter(|b| **b == 0).count();
        let nul_odd = bytes.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
        let le_like = nul_odd * 2 >= pairs && nul_even * 20 <= pairs;
        let be_like = nul_even * 2 >= pairs && nul_odd * 20 <= pairs;
        if le_like || be_like {
            let units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|c| {
                    if le_like {
                        u16::from_le_bytes([c[0], c[1]])
                    } else {
                        u16::from_be_bytes([c[0], c[1]])
                    }
                })
                .collect();
            let text = decode_utf16(&units)?;
            // Mostly-printable check so random binary with a NUL
            // pattern is not mistaken for text.
            let total = text.chars().count();
            let printable = text
                .chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
                .count();
            if total > 0 && printable * 10 >= total * 9 {
                return Ok(Some(text));
            }
            return Ok(None);
        }
    }
    Ok(None)
}

pub const MAX_FILE_BYTES: u64 = 5_000_000;

pub fn scan_working_files(root: &str, files: &[String]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for file in files {
        if is_secret_file(file) {
            continue;
        }
        let path = Path::new(root).join(file);
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                findings.push(Finding {
                    file: file.clone(),
                    line: None,
                    kind: "scan_failed",
                });
                continue;
            }
        };
        // A symlink commits its target path as text, not the target
        // content. Scan the path, never follow it outside the repo.
        if meta.file_type().is_symlink() {
            if let Ok(target) = std::fs::read_link(&path) {
                if scan_line(&target.to_string_lossy()) {
                    findings.push(Finding {
                        file: file.clone(),
                        line: Some(1),
                        kind: "secret_value",
                    });
                }
            }
            continue;
        }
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
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(_) => {
                findings.push(Finding {
                    file: file.clone(),
                    line: None,
                    kind: "scan_failed",
                });
                continue;
            }
        };
        let text = match decode_wide_text(&bytes) {
            Ok(Some(text)) => text,
            Ok(None) => String::from_utf8_lossy(&bytes).to_string(),
            Err(()) => {
                // Claimed UTF-16/32 but undecodable: block.
                findings.push(Finding {
                    file: file.clone(),
                    line: None,
                    kind: "scan_failed",
                });
                continue;
            }
        };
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


/// Mask secret-shaped values in text that is about to be printed
/// (errors, success output, JSON). Uses the same patterns as the
/// scanner so masking cannot lag behind detection.
pub fn mask_secrets(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let lower = s.to_lowercase();

    // Authorization: Bearer/Basic <token>
    for word in ["bearer", "basic"] {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(word) {
            let at = start + pos;
            let after = at + word.len();
            if after < s.len() && matches!(bytes[after], b' ' | b'\t') {
                let mut v = after;
                while v < s.len() && matches!(bytes[v], b' ' | b'\t') {
                    v += 1;
                }
                let mut end = v;
                while end < s.len()
                    && (is_token_char(bytes[end]) || matches!(bytes[end], b'.' | b'+' | b'/' | b'='))
                {
                    end += 1;
                }
                if end - v >= 4 {
                    ranges.push((v, end));
                }
            }
            start = after;
        }
    }

    // Webhook URLs: mask the token segment after the id segment.
    for marker in ["/webhooks/", "hooks.slack.com/services/"] {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(marker) {
            let at = start + pos + marker.len();
            // Skip id (and for Slack, the second segment), mask next.
            let segments_to_skip = if marker.starts_with("hooks") { 2 } else { 1 };
            let mut v = at;
            let mut skipped = 0;
            while v < s.len() && skipped < segments_to_skip {
                if bytes[v] == b'/' {
                    skipped += 1;
                }
                v += 1;
            }
            if skipped == segments_to_skip {
                let mut end = v;
                while end < s.len() && is_token_char(bytes[end]) {
                    end += 1;
                }
                if end - v >= 8 {
                    ranges.push((v, end));
                }
            }
            start = at;
        }
    }

    // URL userinfo: scheme://user:pass@host
    {
        let mut start = 0;
        while let Some(pos) = s[start..].find("://") {
            let at = start + pos + 3;
            let rest = &s[at..];
            let end = rest
                .find(|c: char| matches!(c, '/' | '?' | '#' | ' ' | '\t' | '\n' | '"' | '\''))
                .unwrap_or(rest.len());
            if let Some(at_sign) = rest[..end].rfind('@') {
                if at_sign > 0 {
                    ranges.push((at, at + at_sign));
                }
            }
            start = at;
        }
    }

    // Assignments and query parameters with a sensitive key:
    // password=..., "api_key": "...", ?access_token=..., <secret>...
    {
        let mut i = 0;
        while i < bytes.len() {
            let c = bytes[i] as char;
            let quoted = c == '"' || c == '\'';
            if !(c.is_ascii_alphabetic() || c == '_' || quoted) {
                i += 1;
                continue;
            }
            let (key, after_key) = if quoted {
                let q = bytes[i];
                let mut j = i + 1;
                while j < bytes.len() && bytes[j] != q && bytes[j] != b'\n' {
                    j += 1;
                }
                if j >= bytes.len() || bytes[j] != q {
                    break;
                }
                (&s[i + 1..j], j + 1)
            } else {
                let mut j = i;
                while j < bytes.len()
                    && (bytes[j].is_ascii_alphanumeric() || matches!(bytes[j], b'_' | b'-' | b'.'))
                {
                    j += 1;
                }
                (&s[i..j], j)
            };
            i = after_key;
            if !sensitive_key(key) && !key.eq_ignore_ascii_case("key") {
                continue;
            }
            let mut j = after_key;
            if j < bytes.len() && bytes[j] == b']' {
                j += 1;
            }
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if j >= bytes.len() {
                continue;
            }
            if bytes[j] == b'>' {
                // XML element content.
                let v = j + 1;
                let mut end = v;
                while end < bytes.len() && bytes[end] != b'<' && bytes[end] != b'\n' {
                    end += 1;
                }
                if end - v >= 4 {
                    ranges.push((v, end));
                }
                continue;
            }
            let sep_len = if s[j..].starts_with(":=") || s[j..].starts_with("=>") {
                2
            } else if bytes[j] == b'=' || bytes[j] == b':' {
                if bytes[j] == b':' && s[j..].starts_with("://") {
                    continue;
                }
                1
            } else {
                continue;
            };
            j += sep_len;
            while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                j += 1;
            }
            if j >= bytes.len() {
                continue;
            }
            if matches!(bytes[j], b'"' | b'\'' | b'`') {
                let q = bytes[j];
                let v = j + 1;
                let mut end = v;
                while end < bytes.len() && bytes[end] != q && bytes[end] != b'\n' {
                    if bytes[end] == b'\\' {
                        end += 1;
                    }
                    end += 1;
                }
                if end - v >= 4 {
                    ranges.push((v, end.min(bytes.len())));
                }
            } else {
                let v = j;
                let mut end = v;
                while end < bytes.len()
                    && !matches!(
                        bytes[end],
                        b' ' | b'\t' | b'\n' | b'&' | b'#' | b';' | b',' | b'}' | b']'
                            | b')' | b'"' | b'\''
                    )
                {
                    end += 1;
                }
                if end - v >= 4 {
                    ranges.push((v, end));
                }
            }
        }
    }

    // Known token prefixes (same list as the scanner).
    for (prefix, _) in TOKEN_PREFIXES {
        let strong = prefix.len() >= 4 && *prefix != "AIza" && *prefix != "mfa.";
        let mut start = 0;
        while let Some(pos) = s[start..].find(prefix) {
            let at = start + pos;
            let body = at + prefix.len();
            let mut end = body;
            while end < bytes.len() && is_token_char(bytes[end]) {
                end += 1;
            }
            if end - body >= 8 && (strong || boundary_relaxed(bytes, at)) {
                ranges.push((body, end));
            }
            start = body;
        }
    }

    // AWS access key ids.
    for prefix in ["AKIA", "ASIA"] {
        let mut start = 0;
        while let Some(pos) = s[start..].find(prefix) {
            let at = start + pos;
            if at + 20 <= bytes.len()
                && bytes[at..at + 20]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && boundary_relaxed(bytes, at)
            {
                ranges.push((at + 4, at + 20));
            }
            start = at + 4;
        }
    }

    // SendGrid SG.<a>.<b>
    {
        let mut start = 0;
        while let Some(pos) = s[start..].find("SG.") {
            let at = start + pos;
            let mut end = at + 3;
            while end < bytes.len() && (is_token_char(bytes[end]) || bytes[end] == b'.') {
                end += 1;
            }
            if end - at >= 24 && boundary_relaxed(bytes, at) {
                ranges.push((at + 3, end));
            }
            start = at + 3;
        }
    }

    // JWT / Discord dotted tokens, and Telegram bot tokens.
    {
        let mut i = 0;
        while i < bytes.len() {
            if !(bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'.')) {
                i += 1;
                continue;
            }
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'-' | b'.'))
            {
                i += 1;
            }
            let word = &s[start..i];
            let parts: Vec<&str> = word.split('.').collect();
            if parts.len() == 3
                && ((parts[0].starts_with("eyJ")
                    && parts[0].len() >= 10
                    && parts[1].len() >= 10
                    && parts[2].len() >= 10)
                    || (parts[0].len() >= 24 && parts[1].len() == 6 && parts[2].len() >= 27))
            {
                ranges.push((start, i));
            }
        }
        let mut start = 0;
        while start < bytes.len() {
            if bytes[start].is_ascii_digit() && boundary_relaxed(bytes, start) {
                let mut j = start;
                while j < bytes.len() && bytes[j].is_ascii_digit() {
                    j += 1;
                }
                if (8..=10).contains(&(j - start))
                    && j < bytes.len()
                    && bytes[j] == b':'
                    && s[j + 1..].starts_with("AA")
                {
                    let mut end = j + 1;
                    while end < bytes.len() && is_token_char(bytes[end]) {
                        end += 1;
                    }
                    if end - (j + 1) >= 30 {
                        ranges.push((j + 1, end));
                    }
                }
                start = j;
            } else {
                start += 1;
            }
        }
    }

    if ranges.is_empty() {
        return s.to_string();
    }
    ranges.sort();
    let mut out = String::with_capacity(s.len());
    let mut cursor = 0;
    for (start, end) in ranges {
        if end <= cursor {
            continue;
        }
        if start > cursor {
            out.push_str(&s[cursor..start]);
        }
        out.push_str("***");
        cursor = end;
    }
    if cursor < s.len() {
        out.push_str(&s[cursor..]);
    }
    out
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
    fn placeholder_prefix_bypass_blocked() {
        // A real secret glued behind a placeholder-looking prefix
        // must not pass.
        assert!(scan_line("password = \"test-aB3dE6gH9jK2mN5p\""));
        assert!(scan_line("password = \"your-aB3dE6gH9jK2mN5p\""));
        assert!(scan_line("password = \"example-aB3dE6gH9jK2mN5p\""));
        assert!(scan_line("password = \"$aB3dE6gH9jK2mN5pQ7\""));
        assert!(scan_line("password = \"config.aB3dE6gH9jK2mN5pQ7rS\""));
        assert!(scan_line(&format!("x{}", tok("ghp_", 36))));
        assert!(scan_line(&format!("token = \"test-{}\"", "aB3dE6gH".repeat(4))));
        // Genuine placeholders still pass.
        assert!(!scan_line("password = \"your-password\""));
        assert!(!scan_line("api_key = \"test-key\""));
        assert!(!scan_line("password = \"example-password\""));
        assert!(!scan_line("api_key = \"${API_KEY}\""));
        assert!(!scan_line("api_key = \"$API_KEY\""));
        assert!(!scan_line("api_key = config.api_key"));
        assert!(!scan_line("let token = process.env.TOKEN;"));
        assert!(!scan_line("password = \"<your-token>\""));
        assert!(!scan_line("password = \"changeme\""));
    }

    #[test]
    fn glued_prefix_and_new_patterns() {
        assert!(scan_line(&format!("x{}", tok("ghp_", 36))));
        assert!(scan_line(&format!("my{}", tok("ghp_", 36))));
        assert!(scan_line(&format!("x{}", tok("sk-", 40))));
        assert!(!scan_line("let task = \"task-1234567890abcdefghijklmnopqrst\";"));
        assert!(scan_line("xAKIA1234567890ABCDEF"));
        assert!(scan_line(&tok("hf_", 34)));
        assert!(scan_line(&tok("gsk_", 40)));
        assert!(scan_line(&tok("xai-", 40)));
        assert!(scan_line(&tok("sk_test_", 24)));
        assert!(scan_line(&format!("ya29.{}", "aB3dE6gH".repeat(4))));
        let webhook = format!(
            "https://discord.com/api/v10/webhooks/123456789012345678/{}",
            "aB3dE6gH".repeat(8)
        );
        assert!(scan_line(&webhook));
        let slack = format!(
            "https://hooks.slack.com/services/T00000000/B00000000/{}",
            "aB3dE6gH".repeat(3)
        );
        assert!(scan_line(&slack));
        assert!(scan_line(&format!("authorization: bearer {}", "aB3dE6gH".repeat(4))));
        assert!(scan_line("Authorization: Basic dXNlcjpoaW50ZXIyaHVudGVyMg=="));
        assert!(!scan_line("Authorization: Bearer your-token-here"));
    }

    #[test]
    fn assignment_key_coverage() {
        for line in [
            "passwords = \"hunter2hunter2\"",
            "tokens: hunter2hunter2",
            "passphrase = \"hunter2hunter2\"",
            "pwd = \"hunter2hunter2\"",
            "db_pass = \"hunter2hunter2\"",
            "session_cookie = \"hunter2hunter2\"",
            "webhook_url = \"https://hooks.myservice.io/services/aB3dE6gH9jK2\"",
            "password: str = \"hunter2hunter2\"",
            "let password: String = \"hunter2hunter2\";",
            "var password string = \"hunter2hunter2\"",
            "config[\"password\"] = \"hunter2hunter2\"",
            "data['api_token'] = 'hunter2hunter2'",
            "<password>hunter2hunter2</password>",
            "<apiKey>hunter2hunter2</apiKey>",
            "Authorization: hunter2hunter2hunter2",
            "x-api-key: hunter2hunter2",
            "'password' => 'hunter2hunter2'",
        ] {
            assert!(scan_line(line), "{line}");
        }
        for line in [
            "public_key = \"hunter2hunter2hunter2\"",
            "sort_key = \"hunter2hunter2\"",
            "cache_key = \"hunter2hunter2\"",
            "password_hash = \"hunter2hunter2hunter2\"",
            "token_url = \"https://example.com/token\"",
            "pwd = \"/home/user/project\"",
            "webhook_url = \"https://example.com/hook\"",
            "password_length = 12",
            "token_type = \"bearer\"",
        ] {
            assert!(!scan_line(line), "{line}");
        }
    }

    #[test]
    fn secret_file_names_more() {
        for f in [
            ".env.bak",
            "secrets.yaml.old",
            "id_rsa.bak",
            "client_secret_123456.json",
            "auth.json",
            "key.p8",
            "private.asc",
            "application_default_credentials.json",
            ".aws/credentials",
            "config/.env.production.bak",
        ] {
            assert!(is_secret_file(f), "{f}");
        }
        for f in [
            "id_card.png",
            "id_list.txt",
            "id_photo.jpg",
            ".env.example.bak",
            "secrets.example.yaml",
            "public_key.pem.txt",
        ] {
            assert!(!is_secret_file(f), "{f}");
        }
    }

    #[test]
    fn diff_scan_strict_headers() {
        // Added content starting with ++ is not a +++ header.
        let diff = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -0,0 +1 @@\n+++password = \"hunter2hunter2\"\n";
        let findings = scan_diff(diff);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].file, "a.txt");
        assert_eq!(findings[0].line, Some(1));
        // Quoted path and \ No newline line numbering.
        let diff = "diff --git \"a/my file.txt\" \"b/my file.txt\"\n--- \"a/my file.txt\"\n+++ \"b/my file.txt\"\n@@ -1,2 +1,3 @@\n context\n-old\n+let password = \"hunter2hunter2\";\n\\ No newline at end of file\n+let x = 1;\n";
        let findings = scan_diff(diff);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].file, "my file.txt");
        assert_eq!(findings[0].line, Some(2));
    }

    #[test]
    fn wide_text_decoding() {
        let text = "password = \"hunter2hunter2\"\n";
        let mut le_bom = vec![0xFF, 0xFE];
        le_bom.extend(text.encode_utf16().flat_map(|u| u.to_le_bytes()));
        assert_eq!(decode_wide_text(&le_bom).unwrap().unwrap(), text);
        let le: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(decode_wide_text(&le).unwrap().unwrap(), text);
        let be: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        assert_eq!(decode_wide_text(&be).unwrap().unwrap(), text);
        // BOM but truncated: undecodable, caller must block.
        assert!(decode_wide_text(&[0xFF, 0xFE, 0x61]).is_err());
        // Plain UTF-8 is not wide text.
        assert_eq!(decode_wide_text(b"hello world, plain text\n").unwrap(), None);
        // The decoded text is scannable.
        assert!(scan_line(decode_wide_text(&le).unwrap().unwrap().trim()));
    }

    #[test]
    fn masking_covers_scanner_patterns() {
        let secret = "aB3dE6gH9jK2mN5pQ7rS";
        for text in [
            format!("https://discord.com/api/v10/webhooks/123456789012345678/{secret}{secret}"),
            format!("https://example.com/cb?access_token={secret}&next=/home"),
            format!("Authorization: Bearer {secret}{secret}"),
            "Authorization: Basic dXNlcjpoaW50ZXIyaHVudGVyMg==".to_string(),
            format!("password = \"{secret}\""),
            format!("api_key={secret}"),
            format!("token {}", tok("ghp_", 36)),
            "key AKIA1234567890ABCDEF end".to_string(),
            format!(
                "jwt eyJ{}.{}.{}",
                "aB3dE6gH".repeat(2),
                "aB3dE6gH".repeat(3),
                "aB3dE6gH".repeat(4)
            ),
            format!("https://user:{secret}@example.com/x"),
            format!("https://hooks.slack.com/services/T00000000/B00000000/{secret}"),
        ] {
            let masked = mask_secrets(&text);
            assert!(!masked.contains(secret), "{text} -> {masked}");
            assert!(masked.contains("***"), "{text} -> {masked}");
        }
        assert_eq!(mask_secrets("nothing to hide"), "nothing to hide");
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
