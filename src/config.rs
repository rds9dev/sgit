use crate::text::Lang;
use std::io::Write;
use std::path::PathBuf;

fn absolute_env(name: &str) -> Option<PathBuf> {
    let value = std::env::var(name).ok()?;
    let path = PathBuf::from(&value);
    if value.is_empty() || !path.is_absolute() {
        return None;
    }
    Some(path)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

impl ColorMode {
    pub fn parse(s: &str) -> Option<ColorMode> {
        match s.to_ascii_lowercase().as_str() {
            "auto" => Some(ColorMode::Auto),
            "always" | "on" | "yes" | "true" => Some(ColorMode::Always),
            "never" | "off" | "no" | "false" => Some(ColorMode::Never),
            _ => None,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            ColorMode::Auto => "auto",
            ColorMode::Always => "always",
            ColorMode::Never => "never",
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    if let Some(xdg) = absolute_env("XDG_CONFIG_HOME") {
        return Some(xdg.join("sgit").join("config.toml"));
    }
    // Windows: %APPDATA%\sgit\config.toml (HOME is not standard there).
    #[cfg(windows)]
    {
        if let Some(appdata) = absolute_env("APPDATA") {
            return Some(appdata.join("sgit").join("config.toml"));
        }
        if let Some(profile) = absolute_env("USERPROFILE") {
            return Some(profile.join(".config").join("sgit").join("config.toml"));
        }
    }
    absolute_env("HOME").map(|home| home.join(".config").join("sgit").join("config.toml"))
}

/// True once the first-run setup has run (or a config from an older
/// version exists, so existing users are not re-prompted).
pub fn setup_done() -> bool {
    let Some(path) = config_path() else {
        return true;
    };
    match std::fs::read_to_string(&path) {
        Ok(content) => {
            parse_value(&content, "setup_done").is_some()
                || parse_lang(&content).is_some()
                || parse_auto_update(&content).is_some()
                || parse_color(&content).is_some()
        }
        // Missing config = first run. Unreadable config: do not
        // prompt (saving would fail anyway).
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

fn parse_value<'a>(content: &'a str, key: &str) -> Option<&'a str> {
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix(key) {
            // The key must end here, not continue into a longer name.
            if rest.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            if let Some(value) = rest.trim_start().strip_prefix('=') {
                return Some(value.trim().trim_matches('"').trim_matches('\''));
            }
        }
    }
    None
}

pub fn parse_lang(content: &str) -> Option<Lang> {
    parse_value(content, "lang").and_then(Lang::parse)
}

pub fn parse_auto_update(content: &str) -> Option<bool> {
    match parse_value(content, "auto_update")?.to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    }
}

pub fn parse_color(content: &str) -> Option<ColorMode> {
    parse_value(content, "color").and_then(ColorMode::parse)
}

pub fn load_color() -> ColorMode {
    if let Ok(v) = std::env::var("SGIT_COLOR") {
        if let Some(mode) = ColorMode::parse(&v) {
            return mode;
        }
    }
    if let Some(path) = config_path() {
        if let Ok(content) = std::fs::read_to_string(path) {
            if let Some(mode) = parse_color(&content) {
                return mode;
            }
        }
    }
    ColorMode::Auto
}

pub fn load_auto_update() -> bool {
    if let Some(path) = config_path() {
        if let Ok(content) = std::fs::read_to_string(path) {
            if let Some(v) = parse_auto_update(&content) {
                return v;
            }
        }
    }
    false
}

pub fn state_path(name: &str) -> Option<PathBuf> {
    config_path()?.parent().map(|d| d.join(name))
}

pub fn load_lang() -> Lang {
    if let Ok(v) = std::env::var("SGIT_LANG") {
        if let Some(lang) = Lang::parse(&v) {
            return lang;
        }
    }
    if let Some(path) = config_path() {
        if let Ok(content) = std::fs::read_to_string(path) {
            if let Some(lang) = parse_lang(&content) {
                return lang;
            }
        }
    }
    if locale_is_ja() {
        Lang::Ja
    } else {
        Lang::En
    }
}

/// Locale language from LC_ALL / LC_MESSAGES / LANG, in that
/// order. Unset or non-Japanese means English: sgit starts in
/// English unless the environment says Japanese.
pub fn locale_is_ja() -> bool {
    for name in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(name) {
            if !v.trim().is_empty() {
                return v.to_ascii_lowercase().starts_with("ja");
            }
        }
    }
    false
}

/// Existing setup choices, if a config file has them. Used so
/// `setup --yes` and the dialog defaults keep what the user
/// already chose instead of resetting to defaults.
pub fn existing_setup() -> (Option<Lang>, Option<ColorMode>, Option<bool>) {
    let Some(path) = config_path() else {
        return (None, None, None);
    };
    match std::fs::read_to_string(path) {
        Ok(content) => (
            parse_lang(&content),
            parse_color(&content),
            parse_auto_update(&content),
        ),
        Err(_) => (None, None, None),
    }
}

pub fn merge_key(content: &str, key: &str, value: &str) -> String {
    let new_line = format!("{key} = {value}");
    let mut out: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in content.lines() {
        let trimmed = line.trim_start();
        let is_key = !trimmed.starts_with('#')
            && trimmed
                .strip_prefix(key)
                .map(|rest| {
                    !rest.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                        && rest.trim_start().starts_with('=')
                })
                .unwrap_or(false);
        if is_key && !replaced {
            out.push(new_line.clone());
            replaced = true;
        } else {
            out.push(line.to_string());
        }
    }
    if !replaced {
        if out.is_empty() {
            out.push("# sgit config".to_string());
        }
        out.push(new_line);
    }
    let mut body = out.join("\n");
    body.push('\n');
    body
}

/// Only a missing file means "start empty". Any other read
/// failure (permission, invalid UTF-8, ...) aborts the save
/// instead of overwriting the existing config with a blank one.
fn read_existing_config(path: &std::path::Path) -> Result<String, String> {
    // Check the type first: on Windows, reading a directory fails
    // with a NotFound-flavoured error, which must not be mistaken
    // for "no config yet".
    match std::fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => {
            return Err(format!(
                "existing config {} is not a regular file; not overwriting it",
                path.display()
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(String::new()),
        Err(e) => {
            return Err(format!(
                "cannot stat existing config {}: {e}; not overwriting it",
                path.display()
            ));
        }
    }
    std::fs::read_to_string(path).map_err(|e| {
        format!(
            "cannot read existing config {}: {e}; not overwriting it",
            path.display()
        )
    })
}

pub fn save_lang(lang: Lang) -> Result<PathBuf, String> {
    save_keys(&[("lang", format!("\"{}\"", lang.code()))])
}

pub fn save_auto_update(on: bool) -> Result<PathBuf, String> {
    save_keys(&[("auto_update", if on { "true" } else { "false" }.to_string())])
}

pub fn save_color(mode: ColorMode) -> Result<PathBuf, String> {
    save_keys(&[("color", format!("\"{}\"", mode.code()))])
}

/// First-run setup: all choices land in one write, so a failure
/// cannot leave a half-configured file behind.
pub fn save_setup(lang: Lang, color: ColorMode, auto_update: bool) -> Result<PathBuf, String> {
    save_keys(&[
        ("lang", format!("\"{}\"", lang.code())),
        ("color", format!("\"{}\"", color.code())),
        (
            "auto_update",
            if auto_update { "true" } else { "false" }.to_string(),
        ),
        ("setup_done", "true".to_string()),
    ])
}

fn save_keys(pairs: &[(&str, String)]) -> Result<PathBuf, String> {
    let path = config_path()
        .ok_or_else(|| "HOME / XDG_CONFIG_HOME is not an absolute path".to_string())?;
    let dir = path
        .parent()
        .ok_or_else(|| "invalid config path".to_string())?
        .to_path_buf();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    match std::fs::symlink_metadata(&path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "refusing to write through symlink: {}",
                    path.display()
                ));
            }
            if !meta.is_file() {
                return Err(format!("not a regular file: {}", path.display()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("cannot stat {}: {e}", path.display())),
    }
    let existing = read_existing_config(&path)?;
    let mut body = existing;
    for (key, value) in pairs {
        body = merge_key(&body, key, value);
    }

    // Unpredictable temp name, created with O_EXCL: a pre-planted
    // symlink at a guessed name is never followed.
    let mut tmp = dir.join(".config.toml.tmp");
    let mut file = None;
    for attempt in 0..16 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        tmp = dir.join(format!(
            ".config.toml.tmp.{}.{}.{}",
            std::process::id(),
            nanos,
            attempt
        ));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&tmp) {
            Ok(f) => {
                file = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        }
    }
    let mut file = file.ok_or_else(|| "cannot create temp config file".to_string())?;
    let write_result = file
        .write_all(body.as_bytes())
        .and_then(|_| file.sync_all());
    drop(file);
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    // Windows rename cannot replace an existing file. The target
    // was already checked above (regular file, not a symlink).
    #[cfg(windows)]
    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lang() {
        assert_eq!(parse_lang("lang = \"en\"\n"), Some(Lang::En));
        assert_eq!(
            parse_lang("# lang = \"en\"\nlang = \"ja\"\n"),
            Some(Lang::Ja)
        );
        assert_eq!(parse_lang(""), None);
    }

    #[test]
    fn read_existing_distinguishes_missing_from_error() {
        let missing = std::path::Path::new("/nonexistent-sgit-dir-xyz/config.toml");
        assert_eq!(read_existing_config(missing).unwrap(), "");
        // A directory is not "missing": reading it must error so the
        // save aborts instead of blanking an existing config.
        assert!(read_existing_config(&std::env::temp_dir()).is_err());
    }

    #[test]
    fn parses_auto_update() {
        assert_eq!(parse_auto_update("auto_update = true\n"), Some(true));
        assert_eq!(parse_auto_update("auto_update = off\n"), Some(false));
        assert_eq!(parse_auto_update("auto_update_extra = true\n"), None);
        assert_eq!(parse_auto_update(""), None);
        assert_eq!(
            merge_key("lang = \"ja\"\n", "auto_update", "true"),
            "lang = \"ja\"\nauto_update = true\n"
        );
    }

    #[test]
    fn parses_color() {
        assert_eq!(parse_color("color = \"always\"\n"), Some(ColorMode::Always));
        assert_eq!(parse_color("color = never\n"), Some(ColorMode::Never));
        assert_eq!(parse_color("color = bogus\n"), None);
        assert_eq!(ColorMode::parse("AUTO"), Some(ColorMode::Auto));
    }

    #[test]
    fn merge_keeps_other_lines() {
        let merged = merge_key("# mine\nlang = \"ja\"\nother = 1\n", "lang", "\"en\"");
        assert_eq!(merged, "# mine\nlang = \"en\"\nother = 1\n");
        let merged = merge_key("other = 1\n", "lang", "\"ja\"");
        assert_eq!(merged, "other = 1\nlang = \"ja\"\n");
        assert_eq!(merge_key("", "lang", "\"en\""), "# sgit config\nlang = \"en\"\n");
    }
}
