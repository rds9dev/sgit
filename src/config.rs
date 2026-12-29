use crate::text::Lang;
use std::path::PathBuf;

pub fn config_path() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("sgit").join("config.toml");
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".config").join("sgit").join("config.toml")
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
    if let Ok(content) = std::fs::read_to_string(config_path()) {
        if let Some(lang) = parse_lang(&content) {
            return lang;
        }
    }
    match std::env::var("LANG") {
        Ok(v) if v.to_lowercase().starts_with("ja") => Lang::Ja,
        Ok(_) => Lang::En,
        Err(_) => Lang::Ja,
    }
}

pub fn save_lang(lang: Lang) -> Result<PathBuf, String> {
    let path = config_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let body = format!("# sgit config\nlang = \"{}\"\n", lang.code());
    std::fs::write(&path, body).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lang() {
        assert_eq!(parse_lang("lang = \"en\"\n"), Some(Lang::En));
        assert_eq!(parse_lang("# lang = \"en\"\nlang = \"ja\"\n"), Some(Lang::Ja));
        assert_eq!(parse_lang(""), None);
    }
}
