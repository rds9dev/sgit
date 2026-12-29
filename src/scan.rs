use std::path::Path;

#[derive(Debug, Clone)]
pub struct Finding {
    pub file: String,
    pub line: Option<usize>,
    pub kind: &'static str,
    /// True when `file` is a real repository path. Labels such as
    /// "(commit message)" are not paths and path: rules must
    /// never match them.
    pub is_path: bool,
}

/// .sgitignore: explicit, committed false-positive suppression.
/// Rules are read from the snapshot being scanned (the index for
/// staged/commit checks, the tip commit for push/history checks),
/// never from an untracked working-tree file. One rule per line:
///   path:<glob>          suppress findings in matching files
///   kind:<kind>:<glob>   suppress only that finding kind
///   label:<glob>         suppress label findings (commit
///                        message, branch name, ...) matching glob
///   <glob>               same as path:<glob>
/// Globs: `*` within a path segment, `**` across segments, `?`
/// one non-separator character. A pattern without `/` also matches
/// the base name. Suppression is never silent: the count is kept
/// and reported in scan/blocked output and JSON.
#[derive(Debug, Clone)]
pub struct IgnoreRule {
    pub kind: Option<String>,
    pub label_only: bool,
    pub glob: String,
}

pub fn parse_sgitignore(content: &str) -> (Vec<IgnoreRule>, usize) {
    let mut rules = Vec::new();
    let mut invalid = 0usize;
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if rules.len() >= 500 {
            invalid += 1;
            continue;
        }
        let rule = if let Some(glob) = line.strip_prefix("path:") {
            Some(IgnoreRule { kind: None, label_only: false, glob: glob.trim().to_string() })
        } else if let Some(glob) = line.strip_prefix("label:") {
            Some(IgnoreRule { kind: None, label_only: true, glob: glob.trim().to_string() })
        } else if let Some(rest) = line.strip_prefix("kind:") {
            rest.split_once(':').map(|(kind, glob)| IgnoreRule {
                kind: Some(kind.trim().to_string()),
                label_only: false,
                glob: glob.trim().to_string(),
            })
        } else if line.contains(':') && !line.contains('/') {
            // Unknown directive (allow:, regex:, ...): fail closed,
            // the rule does nothing.
            None
        } else {
            Some(IgnoreRule { kind: None, label_only: false, glob: line.to_string() })
        };
        match rule {
            Some(r) if !r.glob.is_empty() && r.glob.len() <= 512 => rules.push(r),
            _ => invalid += 1,
        }
    }
    (rules, invalid)
}

fn glob_match(pattern: &str, path: &str) -> bool {
    // Iterative DP over (pattern, path) positions: O(p * s), no
    // exponential backtracking on patterns like *a*a*a*b and no
    // recursion-depth limit. Semantics: `**/` matches zero or
    // more leading segments, a trailing `**` matches everything,
    // `*` stays inside one segment, `?` is one non-separator.
    fn inner(p: &[u8], s: &[u8]) -> bool {
        let (np, ns) = (p.len(), s.len());
        // dp[pi * (ns + 1) + si]: pattern[pi..] matches path[si..].
        let mut dp = vec![false; (np + 1) * (ns + 1)];
        let at = |dp: &[bool], pi: usize, si: usize| dp[pi * (ns + 1) + si];
        for pi in (0..=np).rev() {
            for si in (0..=ns).rev() {
                let v = if pi == np {
                    si == ns
                } else if p[pi..].starts_with(b"**/") {
                    // Zero segments, or consume through the next '/'.
                    at(&dp, pi + 3, si)
                        || match s[si..].iter().position(|b| *b == b'/') {
                            Some(i) => at(&dp, pi, si + i + 1),
                            None => false,
                        }
                } else if &p[pi..] == b"**" {
                    true
                } else if p[pi] == b'*' {
                    at(&dp, pi + 1, si)
                        || (si < ns && s[si] != b'/' && at(&dp, pi, si + 1))
                } else if si == ns {
                    false
                } else if p[pi] == b'?' {
                    s[si] != b'/' && at(&dp, pi + 1, si + 1)
                } else {
                    p[pi] == s[si] && at(&dp, pi + 1, si + 1)
                };
                dp[pi * (ns + 1) + si] = v;
            }
        }
        at(&dp, 0, 0)
    }
    let path = path.replace('\\', "/");
    if inner(pattern.as_bytes(), path.as_bytes()) {
        return true;
    }
    if !pattern.contains('/') {
        let base = path.rsplit('/').next().unwrap_or(&path);
        return inner(pattern.as_bytes(), base.as_bytes());
    }
    false
}

impl IgnoreRule {
    pub fn matches(&self, finding: &Finding) -> bool {
        if let Some(kind) = &self.kind {
            if kind != finding.kind {
                return false;
            }
        }
        if self.label_only {
            // label: rules target "(commit message)" style labels.
            return !finding.is_path && glob_match(&self.glob, &finding.file);
        }
        if self.kind.is_none() && !finding.is_path {
            // path:/bare rules match real paths only. A broad
            // path:* must not silence commit-message findings;
            // that takes an explicit kind: or label: rule.
            return false;
        }
        glob_match(&self.glob, &finding.file)
    }
}

static IGNORE_RULES: std::sync::OnceLock<
    std::sync::Mutex<std::sync::Arc<Vec<IgnoreRule>>>,
> = std::sync::OnceLock::new();

fn ignore_rules_slot(
) -> &'static std::sync::Mutex<std::sync::Arc<Vec<IgnoreRule>>> {
    IGNORE_RULES.get_or_init(|| std::sync::Mutex::new(std::sync::Arc::new(Vec::new())))
}
/// Distinct suppressed findings (file, line, kind), so scanning
/// the same secret twice in one command counts it once.
static SUPPRESSED: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashSet<(String, Option<usize>, &'static str)>>,
> = std::sync::OnceLock::new();

fn suppressed_slot() -> &'static std::sync::Mutex<
    std::collections::HashSet<(String, Option<usize>, &'static str)>,
> {
    SUPPRESSED.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

/// Install the .sgitignore rules of the snapshot being scanned.
/// `None` = no .sgitignore in that snapshot (no rules). The
/// caller (git.rs) reads the content from the index or a commit;
/// an untracked working-tree file is never consulted.
/// Returns (rule count, invalid line count).
pub fn set_sgitignore(content: Option<&str>) -> (usize, usize) {
    let (rules, invalid) = match content {
        Some(content) if content.len() <= 65_536 => parse_sgitignore(content),
        Some(_) => (Vec::new(), 1),
        None => (Vec::new(), 0),
    };
    let count = rules.len();
    if let Ok(mut slot) = ignore_rules_slot().lock() {
        *slot = std::sync::Arc::new(rules);
    }
    (count, invalid)
}

pub fn suppressed_count() -> usize {
    suppressed_slot().lock().map(|set| set.len()).unwrap_or(0)
}

/// Reset the suppressed-finding ledger. Called once per command
/// so counts accumulate across the command's scans.
pub fn reset_suppressed() {
    if let Ok(mut set) = suppressed_slot().lock() {
        set.clear();
    }
}

/// Drop findings matched by .sgitignore, counting every distinct
/// drop so the caller can report it. scan_failed /
/// scan_too_large are never suppressed: an unscanned file is not
/// a false positive.
pub fn filter_ignored(findings: Vec<Finding>) -> Vec<Finding> {
    let rules = match ignore_rules_slot().lock() {
        Ok(slot) => std::sync::Arc::clone(&slot),
        Err(_) => return findings,
    };
    if rules.is_empty() {
        return findings;
    }
    let mut kept = Vec::new();
    for f in findings {
        if matches!(f.kind, "scan_failed" | "scan_too_large")
            || !rules.iter().any(|r| r.matches(&f))
        {
            kept.push(f);
        } else if let Ok(mut set) = suppressed_slot().lock() {
            set.insert((f.file.clone(), f.line, f.kind));
        }
    }
    kept
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub fn is_secret_file(path: &str) -> bool {
    // Peel backup/temp suffixes (.env.bak, secrets.yaml.old, id_rsa~)
    // and judge the name underneath, repeatedly.
    let mut name = base_name(path).to_ascii_lowercase();
    loop {
        let stripped = [".bak", ".backup", ".old", ".orig", ".save", ".swp", ".swo", ".tmp", ".temp", ".copy", "~"]
            .iter()
            .find_map(|suffix| name.strip_suffix(suffix).map(|s| s.to_string()));
        match stripped {
            Some(s) if !s.is_empty() => name = s,
            _ => break,
        }
    }
    let lower_path = path.to_ascii_lowercase();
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
    // Concatenated forms: examplepass, testpassword, yoursecret.
    for head in ["example", "test", "dummy", "fake", "sample", "your", "change"] {
        if let Some(rest) = v.strip_prefix(head) {
            if WORDS.contains(&rest) || rest == "me" {
                return true;
            }
        }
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
            let has_upper = part.chars().any(|c| c.is_ascii_uppercase());
            let has_lower = part.chars().any(|c| c.is_ascii_lowercase());
            let has_digit = part.chars().any(|c| c.is_ascii_digit());
            !part.is_empty()
                && part.len() <= 32
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                && !part.chars().next().unwrap().is_ascii_digit()
                // Secret-shaped segments are not names, even when
                // they are single-case: config.deadbeef1234567890
                && !(has_digit && part.len() >= 12)
                && !(has_upper && !has_lower && part.len() >= 16)
                && !(has_lower && !has_upper && !has_digit && part.len() >= 20)
                && !(has_upper && has_lower && has_digit && part.len() >= 13)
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

/// Is this reference tail clearly a *name* (api_key, TOKEN,
/// database.password), as opposed to a secret value parked behind
fn ref_tail_is_name(tail: &str) -> bool {
    !tail.is_empty()
        && tail.len() <= 48
        && tail.split('.').all(|part| {
            if part.is_empty() || part.len() > 32 {
                return false;
            }
            // UPPER_SNAKE or snake_case with an underscore, or a
            // plain generic word (token, secret, password, ...).
            let snake = env_name(part) && part.contains('_');
            let upper = part.len() <= 16
                && part
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c == '_');
            snake || upper || generic_placeholder_words(&part.to_ascii_lowercase())
        })
}

/// Whole-value placeholder judgment. Only values that are placeholders
/// as a whole pass: a real secret glued behind test-/your-/$/config.
/// is still a secret.
pub fn placeholder(value: &str) -> bool {
    placeholder_inner(value, false)
}

/// Placeholder judgment for a quoted string literal. A quoted
/// "config.<secret>" / "$<secret>" is not a code reference -- the
pub fn placeholder_quoted(value: &str) -> bool {
    placeholder_inner(value, true)
}

fn placeholder_inner(value: &str, quoted: bool) -> bool {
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
    let v = raw.to_ascii_lowercase();
    if v.is_empty() {
        return true;
    }
    if generic_placeholder_words(&v) {
        return true;
    }
    // Environment / config references, whole value only.
    if let Some(inner) = raw.strip_prefix("${").and_then(|s| s.strip_suffix('}')) {
        // ${VAR} interpolation is a reference even inside quotes.
        let name = inner.split([':', '-', '?', '+']).next().unwrap_or("");
        return env_name(name) && inner.len() <= 96;
    }
    if let Some(inner) = raw.strip_prefix("{{").and_then(|s| s.strip_suffix("}}")) {
        return identifier_chain(inner.trim(), 64);
    }
    if let Some(rest) = raw.strip_prefix('$') {
        // $TOKEN, $env:TOKEN -- not $<secret>. Quoted, the tail
        // must clearly be a name: "$deadbeef1234567890" is a value.
        let rest = rest.strip_prefix("env:").unwrap_or(rest);
        return if quoted {
            ref_tail_is_name(rest)
        } else {
            env_name(rest)
        };
    }
    for head in ["process.env.", "os.environ.", "config.", "settings.", "env."] {
        if v.starts_with(head) {
            let tail = &raw[head.len()..];
            return if quoted {
                ref_tail_is_name(tail)
            } else {
                identifier_chain(tail, 48)
            };
        }
    }
    if v.starts_with("vault:") {
        let rest = &raw["vault:".len()..];
        return rest.len() <= 64
            && rest.split('/').all(|part| identifier_chain(part, 32));
    }
    for head in ["getenv(", "env(", "os.environ.get(", "os.getenv("] {
        if v.starts_with(head) {
            if quoted {
                return false;
            }
            let rest = &raw[head.len()..];
            let inner = rest.trim_end_matches(')').trim_matches(|c| c == '"' || c == '\'');
            return identifier_chain(inner, 64);
        }
    }
    if v.starts_with("os.environ[") {
        if quoted {
            return false;
        }
        let rest = &raw["os.environ[".len()..];
        let inner = rest.trim_end_matches(']').trim_matches(|c| c == '"' || c == '\'');
        return identifier_chain(inner, 64);
    }
    let core: String = v
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | '.'))
        .collect();
    // xxxx / **** / 0000 are placeholders. A repeated real letter
    // (aaaaaaaa, AAAAAAAA) is a weak secret, not a placeholder.
    if core.len() >= 4 && core.chars().all(|c| matches!(c, 'x' | '*' | '0')) {
        return true;
    }
    false
}

fn placeholder_token(token: &str, prefix: &str) -> bool {
    let rest = token[prefix.len()..].to_ascii_lowercase();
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
    ("glrt-", 20),
    ("gldt-", 20),
    ("glptt-", 20),
    ("glsoat-", 20),
    ("ntn_", 20),
    ("dckr_pat_", 20),
    ("lin_api_", 20),
    ("shpat_", 20),
    ("sq0atp-", 20),
    ("sq0csp-", 20),
    ("tskey-api-", 20),
    ("tskey-auth-", 20),
    ("dp.st.", 20),
    ("dp.pt.", 20),
    ("pul-", 30),
    ("bkua_", 20),
    ("glsa_", 20),
    ("PMAK-", 20),
    ("hvs.", 20),
];

fn has_prefixed_token(line: &str, prefix: &str, min_len: usize) -> bool {
    // Distinctive prefixes (ghp_, sk_live_, glpat-, ...) count even
    // when glued to a preceding word: xghp_... or myghp_... must not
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
    let lower = line.to_ascii_lowercase();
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

/// Authorization: Bearer/Basic/Digest/... <credentials>, any case.
/// ASCII lowercasing keeps byte offsets aligned with the original
const AUTH_SCHEMES: [&str; 5] = ["digest", "negotiate", "token", "apikey", "api-key"];

fn has_auth_header(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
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
    // Authorization / Proxy-Authorization with other schemes
    // (Digest, Negotiate, Token, ...): the parameter blob after
    // the scheme carries response hashes / credentials.
    let mut start = 0;
    while let Some(pos) = lower[start..].find("authorization") {
        let at = start + pos + "authorization".len();
        let rest = line[at..].trim_start_matches([' ', '\t', '"', '\'']);
        if let Some(rest) = rest.strip_prefix(':') {
            let rest = rest.trim_start();
            let scheme_len = rest
                .bytes()
                .take_while(|b| b.is_ascii_alphabetic() || *b == b'-')
                .count();
            let scheme = rest[..scheme_len].to_ascii_lowercase();
            if AUTH_SCHEMES.contains(&scheme.as_str()) {
                let value = rest[scheme_len..].trim();
                let value = value.trim_matches(|c| matches!(c, '"' | '\'' | ',' | ';'));
                if value.len() >= 16 && !placeholder(value) {
                    return true;
                }
            }
        }
        start = at;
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
            if host.is_empty() {
                start = at;
                continue;
            }
            if let Some((user, pass)) = userinfo.split_once(':') {
                // No example./localhost exemption: a real password
                // on an example host is still a real password.
                if !user.is_empty() && pass.len() >= 4 && !placeholder_quoted(pass) {
                    return true;
                }
            } else if userinfo.len() >= 20
                && userinfo
                    .bytes()
                    .all(|b| is_token_char(b) || matches!(b, b'.' | b'%' | b'+' | b'='))
                && userinfo.bytes().any(|b| b.is_ascii_digit())
                && userinfo.bytes().any(|b| b.is_ascii_alphabetic())
                && !placeholder_quoted(userinfo)
            {
                // Token as the whole userinfo, no password part:
                // https://<token>@host/...
                return true;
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
                segments.push(cur.to_ascii_lowercase());
                cur = String::new();
            }
            prev_lower = false;
        } else if c.is_ascii_uppercase() && prev_lower {
            segments.push(cur.to_ascii_lowercase());
            cur = String::new();
            cur.push(c);
            prev_lower = false;
        } else {
            prev_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        segments.push(cur.to_ascii_lowercase());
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
            | "connectionstring"
            | "connstring"
            | "proxyauthorization"
            | "sharedaccesskey"
            | "accountkey"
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
    if joined.ends_with("connectionstring") || joined.ends_with("connstring") {
        return true;
    }
    segments.iter().any(|s| {
        matches!(
            s.as_str(),
            "password" | "passwd" | "passphrase" | "secret" | "token" | "apikey"
        )
    })
}

fn value_is_secret_quoted(value: &str, key: &str, quoted: bool) -> bool {
    let v = value.trim().trim_end_matches(|c| matches!(c, ';' | ','));
    if v.len() < 8
        || if quoted {
            placeholder_quoted(v)
        } else {
            placeholder(v)
        }
    {
        return false;
    }
    if key.eq_ignore_ascii_case("key") && v.len() < 16 {
        return false;
    }
    let lower_key = key.to_ascii_lowercase();
    // pwd is often the working directory, not a password.
    if (lower_key == "pwd" || lower_key.ends_with("_pwd") || lower_key.ends_with(".pwd"))
        && (v.starts_with('/') || v.starts_with("~/") || v.starts_with("./") || v.starts_with("../"))
    {
        return false;
    }
    // A webhook/signed URL pointing at an example or localhost host
    // carries no real secret.
    if lower_key.contains("webhook") || lower_key.contains("signed") {
        let lower_v = v.to_ascii_lowercase();
        if lower_v.contains("example.") || lower_v.contains("localhost") {
            return false;
        }
    }
    true
}

/// Span of an assignment value starting at byte `j` (after the
/// separator and whitespace): (start, end, quoted). Handles
fn assignment_value_span(line: &str, mut j: usize) -> Option<(usize, usize, bool)> {
    let bytes = line.as_bytes();
    if j >= bytes.len() {
        return None;
    }
    // Rust raw string: r"..." / r#"..."# / r##"..."##
    if matches!(bytes[j], b'r' | b'R') {
        let mut k = j + 1;
        let mut hashes = 0usize;
        while k < bytes.len() && bytes[k] == b'#' {
            hashes += 1;
            k += 1;
        }
        if k < bytes.len() && bytes[k] == b'"' && (hashes > 0 || k == j + 1) {
            let start = k + 1;
            let closer = format!("\"{}", "#".repeat(hashes));
            return match line[start..].find(&closer) {
                Some(end) => Some((start, start + end, true)),
                None => Some((start, line.len(), true)),
            };
        }
    }
    // String prefixes: f"..." rb'...' fr"..." $"..." u"..."
    {
        let mut k = j;
        let mut prefix_len = 0;
        while k < bytes.len()
            && prefix_len < 2
            && matches!(bytes[k], b'f' | b'F' | b'b' | b'B' | b'r' | b'R' | b'u' | b'U' | b'$')
        {
            k += 1;
            prefix_len += 1;
        }
        if prefix_len > 0 && k < bytes.len() && matches!(bytes[k], b'"' | b'\'' | b'`') {
            j = k;
        }
    }
    if j >= bytes.len() {
        return None;
    }
    if matches!(bytes[j], b'"' | b'\'' | b'`') {
        let q = bytes[j];
        let triple = format!("{0}{0}{0}", q as char);
        if line[j..].starts_with(&triple) {
            let start = j + 3;
            return match line[start..].find(&triple) {
                Some(end) => Some((start, start + end, true)),
                None => Some((start, line.len(), true)),
            };
        }
        let start = j + 1;
        let mut k = start;
        while k < bytes.len() && bytes[k] != q {
            if bytes[k] == b'\\' {
                k += 1;
            }
            k += 1;
        }
        return Some((start, k.min(bytes.len()), true));
    }
    let start = j;
    let mut k = j;
    while k < bytes.len()
        && !matches!(
            bytes[k],
            b' ' | b'\t' | b',' | b';' | b'}' | b']' | b')' | b'#'
        )
    {
        k += 1;
    }
    if k == start {
        return None;
    }
    Some((start, k, false))
}

/// Given the byte index just after a sensitive key (and optional
/// ']' / whitespace), return where the value starts, or None when
fn assignment_value_start(line: &str, mut j: usize) -> Option<usize> {
    let bytes = line.as_bytes();
    if j < bytes.len() && bytes[j] == b']' {
        j += 1;
    }
    while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
        j += 1;
    }
    if j >= bytes.len() {
        return None;
    }
    if line[j..].starts_with("==") || line[j..].starts_with("!=") {
        return None;
    }
    // Type annotation: password: str = "..."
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
                    return None;
                }
                1
            } else {
                return None;
            };
            j + sep_len
        }
    };
    while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t' || bytes[j] == b'(') {
        j += 1;
    }
    if j >= bytes.len() {
        return None;
    }
    Some(j)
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
                // Unclosed quote (don't, a stray apostrophe): skip
                // it and keep scanning the rest of the line.
                i += 1;
                continue;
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
        if quoted_key
            && !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        {
            // A quoted string, not a quoted key: scan inside it
            // (connection strings hide AccountKey=... in there).
            i += 1;
            continue;
        }
        i = after_key;
        if !sensitive_key(key) && !key.eq_ignore_ascii_case("key") {
            continue;
        }
        // XML element form: <password>value</password>
        {
            let mut j = after_key;
            if j < bytes.len() && bytes[j] == b']' {
                j += 1;
            }
            while j < bytes.len() && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'>' {
                let rest = &line[j + 1..];
                let value = rest.split('<').next().unwrap_or("");
                if value_is_secret_quoted(value.trim(), key, true) {
                    return true;
                }
                continue;
            }
        }
        let Some(j) = assignment_value_start(line, after_key) else {
            continue;
        };
        let Some((vstart, vend, quoted)) = assignment_value_span(line, j) else {
            continue;
        };
        let value = &line[vstart..vend];
        if value_is_secret_quoted(value, key, quoted) {
            return true;
        }
        // Connection strings and similar: scan inside the quoted
        // value for embedded key=value credentials
        // (AccountKey=..., Password=...;).
        if quoted && value.contains(';') && value.contains('=') && scan_line(value) {
            return true;
        }
    }
    false
}

fn shannon_entropy(s: &str) -> f64 {
    let mut counts = [0usize; 128];
    let mut n = 0usize;
    for b in s.bytes() {
        if b < 128 {
            counts[b as usize] += 1;
            n += 1;
        }
    }
    if n == 0 {
        return 0.0;
    }
    counts
        .iter()
        .filter(|c| **c > 0)
        .map(|c| {
            let p = *c as f64 / n as f64;
            -p * p.log2()
        })
        .sum()
}

/// Spans of high-entropy strings: unknown-format secrets that no
/// prefix pattern knows. Deliberately conservative to avoid flagging
/// ordinary code: length >= 20, upper+lower+digit, entropy >= 4.5
/// bits/char (hex digests cap at 4.0, so SHAs/UUIDs pass), and a
/// vowel ratio unlike English identifiers. Lockfile integrity
/// hashes and data: URIs are excluded (encoded content is a
/// documented non-goal). Shared by detection and masking.
pub fn high_entropy_spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let content = line.trim_end_matches(['\n', '\r']);
        let lower = content.to_ascii_lowercase();
        let bytes = content.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let is_candidate = |b: u8| {
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+' | b'/' | b'=')
            };
            if !is_candidate(bytes[i]) {
                i += 1;
                continue;
            }
            let start = i;
            while i < bytes.len() && is_candidate(bytes[i]) {
                i += 1;
            }
            // Trim separators/padding glued to either end.
            let mut s = start;
            let mut e = i;
            while s < e && matches!(bytes[s], b'_' | b'-' | b'+' | b'/' | b'=') {
                s += 1;
            }
            while e > s && matches!(bytes[e - 1], b'_' | b'-' | b'+' | b'/') {
                e -= 1;
            }
            if e - s < 20 {
                continue;
            }
            let cand = &content[s..e];
            // Span-level exclusions only: an unrelated secret on
            // the same line as an integrity hash / data URI is
            // still flagged. Exempt are SRI values themselves
            // (sha512-<base64> as one token, or the value of an
            // integrity key) and data-URI base64 payloads.
            let cand_lower = &lower[s..e];
            if ["sha512-", "sha384-", "sha256-", "sha1-", "md5-"]
                .iter()
                .any(|p| cand_lower.starts_with(p))
            {
                continue;
            }
            let before = &lower[..s];
            if before.ends_with(";base64,") || before.ends_with("base64,") {
                continue;
            }
            if let Some(pos) = before.rfind("integrity") {
                let between = &before[pos + "integrity".len()..];
                if between.len() <= 6
                    && between
                        .chars()
                        .all(|c| matches!(c, '"' | '\'' | ':' | '=' | ' ' | '\t'))
                {
                    continue;
                }
            }
            let upper = cand.bytes().filter(|b| b.is_ascii_uppercase()).count();
            let lower_n = cand.bytes().filter(|b| b.is_ascii_lowercase()).count();
            let digit = cand.bytes().filter(|b| b.is_ascii_digit()).count();
            if upper < 2 || lower_n < 2 || digit < 2 {
                continue;
            }
            // A path-like run (a/b/c) without base64 symbols is
            // code, not a secret, unless it is very long.
            if cand.contains('/')
                && !cand.contains('+')
                && !cand.contains('=')
                && cand.len() < 32
            {
                continue;
            }
            let letters = upper + lower_n;
            let vowels = cand
                .bytes()
                .filter(|b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u' | b'A' | b'E' | b'I' | b'O' | b'U'))
                .count();
            if letters > 0 && vowels * 100 > letters * 35 {
                continue;
            }
            if placeholder_quoted(cand) || placeholder(cand) {
                continue;
            }
            if shannon_entropy(cand) >= 4.5 {
                spans.push((offset + s, offset + e));
            }
        }
        offset += line.len();
    }
    spans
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
    has_assignment_secret(line) || !high_entropy_spans(line).is_empty()
}

/// Stateful line scanner for multi-line value forms that a single
/// line cannot judge: YAML block scalars (password: | followed by
pub struct LineScanner {
    block_indent: Option<usize>,
    triple_quote: Option<&'static str>,
}

impl Default for LineScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl LineScanner {
    pub fn new() -> Self {
        LineScanner {
            block_indent: None,
            triple_quote: None,
        }
    }

    pub fn reset(&mut self) {
        self.block_indent = None;
        self.triple_quote = None;
    }

    pub fn feed(&mut self, line: &str) -> bool {
        if let Some(quote) = self.triple_quote {
            let content = match line.find(quote) {
                Some(end) => {
                    self.triple_quote = None;
                    &line[..end]
                }
                None => line,
            };
            let value = content.trim();
            return (value.len() >= 8 && !placeholder_quoted(value)) || scan_line(line);
        }
        if let Some(header_indent) = self.block_indent {
            if line.trim().is_empty() {
                return false;
            }
            let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
            if indent > header_indent {
                let value = line.trim();
                return (value.len() >= 8 && !placeholder_quoted(value)) || scan_line(line);
            }
            self.block_indent = None;
        }
        let flagged = scan_line(line);
        if let Some(indent) = block_scalar_header(line) {
            self.block_indent = Some(indent);
        } else if let Some(quote) = triple_quote_opener(line) {
            self.triple_quote = Some(quote);
        }
        flagged
    }
}

/// `password: |` / `api_key: >-` style header: sensitive key, ':',
/// then only block-scalar indicators. Returns the header indent.
fn block_scalar_header(line: &str) -> Option<usize> {
    let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
    let rest = line.trim_start().trim_start_matches("- ").trim_start();
    let (key, value) = rest.split_once(':')?;
    let key = key.trim().trim_matches(|c| c == '"' || c == '\'');
    if !sensitive_key(key) && !key.eq_ignore_ascii_case("key") {
        return None;
    }
    let value = value.trim();
    let value = value.split('#').next().unwrap_or("").trim();
    if (value.starts_with('|') || value.starts_with('>'))
        && value[1..]
            .chars()
            .all(|c| matches!(c, '+' | '-' | '0'..='9' | ' ' | '\t'))
    {
        Some(indent)
    } else {
        None
    }
}

/// Sensitive assignment opening a triple quote that does not close
/// on the same line: password = """ ...
fn triple_quote_opener(line: &str) -> Option<&'static str> {
    // Reuse the assignment parser so type annotations
    // (password: str = triple-quote), Go/Java declarations and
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
                // Unclosed quote (don't, a stray apostrophe): skip
                // it and keep scanning the rest of the line.
                i += 1;
                continue;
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
        if quoted_key
            && !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
        {
            continue;
        }
        if !sensitive_key(key) && !key.eq_ignore_ascii_case("key") {
            continue;
        }
        let Some(mut j) = assignment_value_start(line, after_key) else {
            continue;
        };
        // Skip string prefixes (f, rb, ... before the quote).
        let mut prefix_len = 0;
        while j < bytes.len()
            && prefix_len < 2
            && matches!(bytes[j], b'f' | b'F' | b'b' | b'B' | b'r' | b'R' | b'u' | b'U' | b'$')
        {
            j += 1;
            prefix_len += 1;
        }
        for quote in ["\"\"\"", "'''"] {
            if line[j..].starts_with(quote) && !line[j + 3..].contains(quote) {
                return Some(quote);
            }
        }
    }
    None
}

pub fn scan_file_names(files: &[String], kind: &'static str) -> Vec<Finding> {
    // Both the file-name pattern (.env, id_rsa, ...) and a secret
    // value inside the path itself (a file or directory named
    // after a token) are published by a push.
    let findings: Vec<Finding> = files
        .iter()
        .filter_map(|f| {
            if is_secret_file(f) {
                Some(Finding {
                    file: f.clone(),
                    line: None,
                    kind,
                    is_path: true,
                })
            } else if scan_line(f) {
                Some(Finding {
                    file: f.clone(),
                    line: None,
                    kind: "secret_in_path",
                    is_path: true,
                })
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    filter_ignored(findings)
}

pub fn scan_text(text: &str, label: &str) -> Vec<Finding> {
    let mut scanner = LineScanner::new();
    let findings: Vec<Finding> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| scanner.feed(line))
        .map(|(i, _)| Finding {
            file: label.to_string(),
            line: Some(i + 1),
            kind: "secret_value",
            is_path: false,
        })
        .collect();
    // Same filtering as every other scan path: kind:/label:
    // rules may suppress label findings, path: rules may not.
    filter_ignored(findings)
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
    let mut scanner = LineScanner::new();
    for line in diff.lines() {
        if line.starts_with("diff --git ") || line.starts_with("diff --cc ") {
            in_hunk = false;
            file = String::new();
            scanner.reset();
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
                scanner.reset();
                continue;
            }
            continue;
        }
        // Inside a hunk.
        if line.starts_with("@@") {
            // New hunk: block/triple-quote state from a previous
            // hunk must not carry over.
            scanner.reset();
            if let Some(plus) = line.split(" +").nth(1) {
                let num: String = plus.chars().take_while(|c| c.is_ascii_digit()).collect();
                line_no = num.parse().unwrap_or(0);
            }
        } else if let Some(added) = line.strip_prefix('+') {
            if scanner.feed(added) {
                findings.push(Finding {
                    is_path: !file.is_empty(),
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
            // Context line (leading space, or empty). Feed it so
            // a block-scalar / triple-quote header already in the
            let content = line.strip_prefix(' ').unwrap_or(line);
            let _ = scanner.feed(content);
            line_no += 1;
        }
    }
    filter_ignored(findings)
}

/// Decode UTF-16/32 content when it clearly is that encoding.
/// Ok(Some(text)): decoded. Ok(None): not UTF-16/32, caller treats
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

fn scan_one_working_file(root: &str, file: &str) -> Vec<Finding> {
    let mut findings = Vec::new();
    if is_secret_file(file) {
        return findings;
    }
    let fail = |kind: &'static str| Finding {
        file: file.to_string(),
        line: None,
        kind,
        is_path: true,
    };
    let path = Path::new(root).join(file);
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return findings,
        Err(_) => {
            findings.push(fail("scan_failed"));
            return findings;
        }
    };
    // A symlink commits its target path as text, not the target
    // content. Scan the path, never follow it outside the repo.
    if meta.file_type().is_symlink() {
        match std::fs::read_link(&path) {
            Ok(target) => {
                if scan_line(&target.to_string_lossy()) {
                    findings.push(Finding {
                        file: file.to_string(),
                        line: Some(1),
                        kind: "secret_value",
                        is_path: true,
                    });
                }
            }
            // Unreadable symlink target: fail closed, like
            // every other read failure.
            Err(_) => findings.push(fail("scan_failed")),
        }
        return findings;
    }
    if !meta.is_file() {
        return findings;
    }
    if meta.len() > MAX_FILE_BYTES {
        findings.push(fail("scan_too_large"));
        return findings;
    }
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(_) => {
            findings.push(fail("scan_failed"));
            return findings;
        }
    };
    let text = match decode_wide_text(&bytes) {
        Ok(Some(text)) => text,
        Ok(None) => String::from_utf8_lossy(&bytes).to_string(),
        Err(()) => {
            // Claimed UTF-16/32 but undecodable: block.
            findings.push(fail("scan_failed"));
            return findings;
        }
    };
    let mut scanner = LineScanner::new();
    for (i, line) in text.lines().enumerate() {
        if scanner.feed(line) {
            findings.push(Finding {
                file: file.to_string(),
                line: Some(i + 1),
                kind: "secret_value",
                is_path: true,
            });
            break;
        }
    }
    findings
}

pub fn scan_working_files(root: &str, files: &[String]) -> Vec<Finding> {
    // Files are independent: scan chunks in parallel, keeping
    // the original order in the result.
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8);
    let findings = if threads <= 1 || files.len() < 16 {
        files
            .iter()
            .flat_map(|f| scan_one_working_file(root, f))
            .collect()
    } else {
        let chunk = files.len().div_ceil(threads);
        let parts: Vec<Vec<Finding>> = std::thread::scope(|scope| {
            let handles: Vec<_> = files
                .chunks(chunk)
                .map(|part| {
                    scope.spawn(move || {
                        part.iter()
                            .flat_map(|f| scan_one_working_file(root, f))
                            .collect::<Vec<Finding>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| {
                    vec![Finding {
                        file: "(worktree)".to_string(),
                        line: None,
                        kind: "scan_failed",
                        is_path: false,
                    }]
                }))
                .collect()
        });
        parts.into_iter().flatten().collect()
    };
    filter_ignored(findings)
}

/// Mask secret-shaped values in text that is about to be printed
/// (errors, success output, JSON). Uses the same patterns as the
/// scanner so masking cannot lag behind detection.
pub fn mask_secrets(s: &str) -> String {
    let bytes = s.as_bytes();
    // High-entropy values are masked by the same spans the
    // detector flags, so detection never outruns masking.
    let mut ranges: Vec<(usize, usize)> = high_entropy_spans(s);
    let lower = s.to_ascii_lowercase();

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

    // Authorization with Digest/Negotiate/Token schemes: mask the
    // whole parameter blob to end of line.
    for word in AUTH_SCHEMES {
        let mut start = 0;
        while let Some(pos) = lower[start..].find(word) {
            let at = start + pos;
            let after = at + word.len();
            let before_ok = at == 0
                || !(lower.as_bytes()[at - 1].is_ascii_alphanumeric()
                    || lower.as_bytes()[at - 1] == b'_');
            if before_ok
                && lower[..at].contains("authorization")
                && after < s.len()
                && matches!(bytes[after], b' ' | b'\t')
            {
                let mut v = after;
                while v < s.len() && matches!(bytes[v], b' ' | b'\t') {
                    v += 1;
                }
                let mut end = v;
                while end < s.len() && bytes[end] != b'\n' {
                    end += 1;
                }
                if end - v >= 4 {
                    ranges.push((v, end));
                }
            }
            start = after;
        }
    }

    // YAML block scalars: mask indented value lines under a
    // sensitive `key: |` / `key: >` header.
    {
        let mut offset = 0usize;
        let mut block_indent: Option<usize> = None;
        for line in s.split_inclusive('\n') {
            let content = line.trim_end_matches(['\n', '\r']);
            if let Some(header_indent) = block_indent {
                if content.trim().is_empty() {
                    offset += line.len();
                    continue;
                }
                let indent = content.len() - content.trim_start_matches([' ', '\t']).len();
                if indent > header_indent {
                    let v = offset + indent;
                    let end = offset + content.len();
                    if end - v >= 4 {
                        ranges.push((v, end));
                    }
                    offset += line.len();
                    continue;
                }
                block_indent = None;
            }
            if let Some(indent) = block_scalar_header(content) {
                block_indent = Some(indent);
            }
            offset += line.len();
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
                    // Unclosed quote: skip it, do not abandon
                    // masking for the rest of the text.
                    i += 1;
                    continue;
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
            if quoted
                && !key
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '))
            {
                i += 1;
                continue;
            }
            i = after_key;
            if !sensitive_key(key) && !key.eq_ignore_ascii_case("key") {
                continue;
            }
            // XML element content.
            {
                let mut j = after_key;
                if j < bytes.len() && bytes[j] == b']' {
                    j += 1;
                }
                while j < bytes.len() && matches!(bytes[j], b' ' | b'\t') {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'>' {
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
            }
            let Some(j) = assignment_value_start(s, after_key) else {
                continue;
            };
            if let Some((vstart, mut vend, quoted)) = assignment_value_span(s, j) {
                if !quoted {
                    // Bare values end at query/line delimiters too.
                    if let Some(cut) = s[vstart..vend].find(['&', '\n', '"', '\'']) {
                        vend = vstart + cut;
                    }
                } else if s[vstart..vend].contains('\n')
                    && !s[j..vend].contains("\"\"\"")
                    && !s[j..vend].contains("'''")
                {
                    // Plain quoted value must not run across lines
                    // (triple-quoted values legitimately do). The
                    if let Some(cut) = s[vstart..vend].find('\n') {
                        vend = vstart + cut;
                    }
                }
                if vend > vstart && vend - vstart >= 4 {
                    ranges.push((vstart, vend));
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
    fn unicode_lowercase_does_not_hide_auth_header() {
        // U+0130 lowercases to 3 bytes in Unicode; ASCII
        // lowercasing keeps offsets aligned.
        let secret = "aB3dE6gH9jK2mN5pQ7rS9tUv";
        assert!(scan_line(&format!(
            "\u{130} Authorization: Bearer {secret}"
        )));
        let masked = mask_secrets(&format!("\u{130} Authorization: Bearer {secret}"));
        assert!(!masked.contains(secret), "{masked}");
        // Discord webhook after a multi-byte char must not panic.
        let hook = format!(
            "\u{130} https://discord.com/api/webhooks/123456789012345678/{}",
            "aB3dE6gH".repeat(8)
        );
        assert!(scan_line(&hook));
        assert!(!mask_secrets(&hook).contains(&"aB3dE6gH".repeat(8)));
    }

    #[test]
    fn masking_matches_scanner_forms() {
        let secret = "hunter2hunter2";
        for text in [
            format!("password: str = \"{secret}\""),
            format!("let password: String = \"{secret}\";"),
            format!("var password string = \"{secret}\""),
            format!("password = f\"{secret}\""),
            format!("password = rb\"{secret}\""),
            format!("password = r#\"{secret}\"#"),
            format!("password = \"\"\"{secret}\"\"\""),
            format!("password .= \"{secret}\""),
            format!("password: |\n  {secret}\nnext: 1"),
            format!("password = \"\"\"\n{secret}\n\"\"\""),
        ] {
            assert!(scan_text(&text, "t").len() >= 1, "scan: {text}");
            let masked = mask_secrets(&text);
            assert!(!masked.contains(secret), "mask: {text} -> {masked}");
        }
    }

    #[test]
    fn secret_in_path_detected() {
        let name = tok("ghp_", 36);
        let findings = scan_file_names(&[name.clone()], "secret_file");
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, "secret_in_path");
        let findings = scan_file_names(
            &[format!("{}/file.txt", tok("ghp_", 36))],
            "secret_file",
        );
        assert_eq!(findings.len(), 1);
        assert!(scan_file_names(&["src/main.rs".to_string()], "secret_file").is_empty());
    }

    #[test]
    fn quoted_config_reference_is_not_placeholder() {
        assert!(scan_line("password = \"config.deadbeef1234567890\""));
        assert!(scan_line("password = \"config.AAAAAAAAAAAAAAAAAAAAAAAA\""));
        assert!(scan_line("password = \"config.aB3dE6gH9jK2mN5p\""));
        assert!(scan_line("password = \"$deadbeef1234567890\""));
        assert!(scan_line("password = \"aaaaaaaaaaaaaaaa\""));
        // Name-like references and interpolation still pass.
        assert!(!scan_line("api_key = \"config.api_key\""));
        assert!(!scan_line("api_key = config.api_key"));
        assert!(!scan_line("api_key = \"${API_KEY}\""));
        assert!(!scan_line("api_key = \"$API_KEY\""));
    }

    #[test]
    fn pattern_coverage_round3() {
        // YAML block scalar via scan_text / scan_diff.
        assert_eq!(scan_text("password: |\n  hunter2hunter2\n", "t").len(), 1);
        assert_eq!(scan_text("password: >-\n  hunter2hunter2\n", "t").len(), 1);
        assert!(scan_text("password: |\n  your-password\n", "t").is_empty());
        let diff = "+++ b/a.yaml\n@@ -0,0 +1,2 @@\n+password: |\n+  hunter2hunter2\n";
        assert_eq!(scan_diff(diff).len(), 1);
        // Triple-quoted multi-line.
        assert_eq!(
            scan_text("password = \"\"\"\nhunter2hunter2\n\"\"\"\n", "t").len(),
            1
        );
        // Connection strings.
        assert!(scan_line(
            "AZURE_STORAGE_CONNECTION_STRING=\"DefaultEndpointsProtocol=https;AccountName=x;AccountKey=aB3dE6gH9jK2mN5pQ7rS9tUv==\""
        ));
        assert!(scan_line(
            "connection_string = \"Server=db;User Id=app;Password=hunter2hunter2;\""
        ));
        // URL userinfo without password part.
        assert!(scan_line(
            "https://aB3dE6gH9jK2mN5pQ7rS9tUv@internal.example/repo"
        ));
        assert!(!scan_line("https://user@example.com/repo"));
        // Example host with a real password is still flagged;
        // placeholder password is not.
        assert!(scan_line("postgres://admin:realpassword123@example.com/db"));
        assert!(!scan_line("https://user:examplepass@example.com/"));
        // Digest / Proxy-Authorization.
        assert!(scan_line(
            "Authorization: Digest username=\"app\", response=\"aB3dE6gH9jK2mN5pQ7rS9tUv\""
        ));
        assert!(scan_line(
            "Proxy-Authorization: Basic dXNlcjpoaW50ZXIyaHVudGVyMg=="
        ));
        let masked = mask_secrets(
            "Authorization: Digest username=\"app\", response=\"aB3dE6gH9jK2mN5pQ7rS9tUv\"",
        );
        assert!(!masked.contains("aB3dE6gH9jK2mN5pQ7rS9tUv"), "{masked}");
        // New token prefixes.
        for prefix in ["glrt-", "gldt-", "glptt-", "ntn_", "dckr_pat_", "lin_api_"] {
            assert!(scan_line(&tok(prefix, 30)), "{prefix}");
            assert!(!mask_secrets(&tok(prefix, 30)).contains("aB3dE6gH"), "{prefix}");
        }
    }

    #[test]
    fn diff_scan_reports_file_and_line() {
        let diff = "+++ b/src/main.rs\n@@ -0,0 +3 @@\n+let x = 1;\n+let password = \"hunter2hunter2\";\n";
        let findings = scan_diff(diff);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].file, "src/main.rs");
        assert_eq!(findings[0].line, Some(4));
    }

    #[test]
    fn auth_schemes_masked_and_annotated_triple_quote() {
        // Every scheme the scanner flags must also be masked.
        let secret = "aB3dE6gH9jK2mN5pQ7rS9tUv";
        for scheme in ["Digest", "Negotiate", "Token", "ApiKey", "api-key"] {
            let line = format!("Authorization: {scheme} {secret}");
            assert!(scan_line(&line), "scan {scheme}");
            assert!(!mask_secrets(&line).contains(secret), "mask {scheme}");
        }
        // Type-annotated / declared triple-quoted multi-line values.
        for text in [
            "password: str = \"\"\"\nhunter2hunter2\n\"\"\"\n",
            "let password: String = \"\"\"\nhunter2hunter2\n\"\"\";\n",
            "var password string = \"\"\"\nhunter2hunter2\n\"\"\"\n",
            "password = f\"\"\"\nhunter2hunter2\n\"\"\"\n",
        ] {
            assert_eq!(scan_text(text, "t").len(), 1, "{text}");
            assert!(!mask_secrets(text).contains("hunter2hunter2"), "{text}");
        }
        // Hunk boundary resets block/triple-quote state: an
        // unclosed opener in hunk 1 must not flag hunk 2 lines.
        let diff = "+++ b/a.py\n@@ -0,0 +1,1 @@\n+password = \"\"\"\n@@ -10,0 +20,1 @@\n+ordinary_value_here\n";
        assert!(scan_diff(diff).is_empty(), "{:?}", scan_diff(diff));
    }

    #[test]
    fn high_entropy_detection_and_masking() {
        let secret = "xK9mP2qR7vN4wL8zB3cF6hJ1";
        assert!(scan_line(&format!("let x = \"{secret}\";")));
        assert!(scan_line(&format!("value: {secret}")));
        assert!(!mask_secrets(&format!("let x = \"{secret}\";")).contains(secret));
        // Ordinary code, digests and ids must pass.
        for clean in [
            "let task = \"task-1234567890abcdefghijklmnopqrst\";",
            "fn getUserProfileById123456() {}",
            "let name = \"myVeryLongVariableName123\";",
            "commit 0123456789abcdef0123456789abcdef01234567",
            "id = \"550e8400-e29b-41d4-a716-446655440000\"",
            "checksum = \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\"",
            "let s = \"SGVsbG8gV29ybGQhSGVsbG8=\";",
            "path = \"src/components/UserProfileCard\"",
        ] {
            assert!(!scan_line(clean), "{clean}");
        }
        // Lockfile integrity hashes are not secrets.
        let integrity = format!(
            "\"integrity\": \"sha512-{}{}==\"",
            "xK9mP2qR7vN4wL8zB3cF6hJ1",
            "aB3dE6gH9jK2mN5pQ7rS9tUv"
        );
        assert!(!scan_line(&integrity));
    }

    #[test]
    fn sgitignore_rules() {
        let (rules, invalid) = parse_sgitignore(
            "# comment\npath:tests/fixtures/**\n*.snap\nkind:secret_value:docs/*.md\nallow:whatever\npath:\n",
        );
        assert_eq!(rules.len(), 3);
        assert_eq!(invalid, 2);
        let f = |file: &str, kind: &'static str| Finding {
            file: file.to_string(),
            line: Some(1),
            kind,
            is_path: true,
        };
        assert!(rules[0].matches(&f("tests/fixtures/a/b.txt", "secret_value")));
        assert!(!rules[0].matches(&f("tests/other.txt", "secret_value")));
        assert!(rules[1].matches(&f("src/x.snap", "secret_value")));
        assert!(rules[2].matches(&f("docs/a.md", "secret_value")));
        assert!(!rules[2].matches(&f("docs/a.md", "secret_file")));
        assert!(!rules[2].matches(&f("docs/sub/a.md", "secret_value")));
        assert!(glob_match("**/*.lock", "a/b/c.lock"));
        assert!(glob_match("**/*.lock", "c.lock"));
        assert!(!glob_match("src/*.rs", "src/sub/a.rs"));
        // Adversarial glob: DP matching must finish instantly
        // where naive backtracking would hang.
        assert!(!glob_match(
            "*a*a*a*a*a*a*a*a*a*a*a*a*b",
            &"a".repeat(200)
        ));
        assert!(glob_match("*a*a*b", "aaab"));
    }

    #[test]
    fn path_rules_never_match_labels() {
        let (rules, invalid) = parse_sgitignore("path:*\nlabel:(commit message)\nkind:secret_value:*\n");
        assert_eq!(invalid, 0);
        let label = Finding {
            file: "(commit message)".to_string(),
            line: Some(1),
            kind: "secret_value",
            is_path: false,
        };
        let path = Finding {
            file: "src/main.rs".to_string(),
            line: Some(1),
            kind: "secret_value",
            is_path: true,
        };
        // path:* matches paths only, never the label.
        assert!(!rules[0].matches(&label));
        assert!(rules[0].matches(&path));
        // label: matches labels only.
        assert!(rules[1].matches(&label));
        assert!(!rules[1].matches(&path));
        // Explicit kind: may suppress either, by design.
        assert!(rules[2].matches(&label));
        assert!(rules[2].matches(&path));
    }

    #[test]
    fn unclosed_quote_does_not_stop_masking_or_detection() {
        let secret = "hunter2hunter2";
        let text = format!("don't panic\npassword = \"{secret}\"\n");
        let masked = mask_secrets(&text);
        assert!(!masked.contains(secret), "{masked}");
        assert!(scan_line(&format!("don't password = \"{secret}\"")));
        assert!(scan_line(&format!("note 'x password = \"{secret}\"")));
    }

    #[test]
    fn entropy_exclusion_is_span_level() {
        let secret = "7jDy1zQs5fTd2kXb0kFg9vMh6x";
        // Same line as integrity / data URI: still detected
        // and masked.
        for line in [
            format!("const k = \"{secret}\"; // integrity"),
            format!("const k = \"{secret}\"; const d = \"data:image/png;base64,iVBORw0KGgo=\";"),
            format!("x = \"{secret}\"; y = \";base64,AAAA\";"),
        ] {
            assert!(scan_line(&line), "{line}");
            assert!(!mask_secrets(&line).contains(secret), "{line}");
        }
        // The SRI value / data payload itself stays clean.
        let sri = format!(
            "\"integrity\": \"sha512-{}{}==\"",
            "xK9mP2qR7vN4wL8zB3cF6hJ1", "aB3dE6gH9jK2mN5pQ7rS9tUv"
        );
        assert!(!scan_line(&sri), "{sri}");
        let bare = "\"integrity\": \"xK9mP2qR7vN4wL8zB3cF6hJ1aB3dE6gH9jK2mN5pQ7rS9tUv==\"";
        assert!(!scan_line(bare), "{bare}");
    }
}
