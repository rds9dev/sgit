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

pub fn config_path() -> Option<PathBuf> {
    if let Some(xdg) = absolute_env("XDG_CONFIG_HOME") {
        return Some(xdg.join("sgit").join("config.toml"));
    }
    absolute_env("HOME").map(|home| home.join(".config").join("sgit").join("config.toml"))
}

pub fn parse_lang(content: &str) -> Option<Lang> {
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("lang") {
            let rest = rest.trim_start();
            if let Some(value) = rest.strip_prefix('=') {
                let value = value.trim().trim_matches('"').trim_matches('\'');
                return Lang::parse(value);
            }
        }
    }
    None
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
    match std::env::var("LANG") {
        Ok(v) if v.to_lowercase().starts_with("ja") => Lang::Ja,
        Ok(_) => Lang::En,
        Err(_) => Lang::Ja,
    }
}

/// Replace the lang line, keeping every other line as it was.
pub fn merge_lang(content: &str, lang: Lang) -> String {
    let new_line = format!("lang = \"{}\"", lang.code());
    let mut out: Vec<String> = Vec::new();
    let mut replaced = false;
    for line in content.lines() {
        let trimmed = line.trim_start();
        let is_lang = !trimmed.starts_with('#')
            && trimmed
                .strip_prefix("lang")
                .map(|rest| rest.trim_start().starts_with('='))
                .unwrap_or(false);
        if is_lang && !replaced {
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
    match std::fs::read_to_string(path) {
        Ok(content) => Ok(content),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!(
            "cannot read existing config {}: {e}; not overwriting it",
            path.display()
        )),
    }
}

pub fn save_lang(lang: Lang) -> Result<PathBuf, String> {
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
    let body = merge_lang(&existing, lang);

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
        assert!(read_existing_config(std::path::Path::new("/tmp")).is_err());
    }

    #[test]
    fn merge_keeps_other_lines() {
        let merged = merge_lang("# mine\nlang = \"ja\"\nother = 1\n", Lang::En);
        assert_eq!(merged, "# mine\nlang = \"en\"\nother = 1\n");
        let merged = merge_lang("other = 1\n", Lang::Ja);
        assert_eq!(merged, "other = 1\nlang = \"ja\"\n");
        assert_eq!(merge_lang("", Lang::En), "# sgit config\nlang = \"en\"\n");
    }
}
