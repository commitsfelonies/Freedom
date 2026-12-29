//! Centralized settings read from `freedom.toml` next to `freedom.asi`.
//! Supports quoted string values (preserving spaces & casing for `station_name`)
//! as well as booleans and numbers.

use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone)]
pub struct Config {
    pub station_name: String,
    pub player: String,
    pub player_exe: String,
    pub tuning_static: bool,
    pub tuning_static_db: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            station_name: "Freedom".into(),
            player: "melo".into(),
            player_exe: String::new(),
            tuning_static: true,
            tuning_static_db: -18.0,
        }
    }
}

static CONFIG: OnceLock<Mutex<Config>> = OnceLock::new();

fn store() -> &'static Mutex<Config> {
    CONFIG.get_or_init(|| Mutex::new(Config::default()))
}

/// Load `freedom.toml` from `our_dir()`, store it globally, and return a copy.
pub fn load() -> Config {
    let text = std::fs::read_to_string(crate::our_dir().join("freedom.toml")).unwrap_or_default();
    let cfg = parse(&text);
    if let Ok(mut g) = store().lock() {
        *g = cfg.clone();
    }
    cfg
}

pub fn get() -> Config {
    store().lock().map(|g| g.clone()).unwrap_or_default()
}

pub fn station_name() -> String {
    get().station_name
}

/// Parse `freedom.toml` keys handled by this module (last occurrence wins).
pub fn parse(toml: &str) -> Config {
    let mut cfg = Config::default();
    if let Some(name) = raw_value(toml, "station_name") {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            // Keep under NAME_MAX and safe on UTF-8 char boundaries.
            cfg.station_name = truncate_utf8(trimmed, 63);
        }
    }
    if let Some(p) = raw_value(toml, "player") {
        let low = p.trim().to_ascii_lowercase();
        if !low.is_empty() {
            cfg.player = low;
        }
    }
    if let Some(exe) = raw_value(toml, "player_exe") {
        cfg.player_exe = exe.trim().to_string();
    }
    if let Some(s) = raw_value(toml, "tuning_static") {
        match s.trim().to_ascii_lowercase().as_str() {
            "true" => cfg.tuning_static = true,
            "false" => cfg.tuning_static = false,
            _ => {}
        }
    }
    if let Some(db) = raw_value(toml, "tuning_static_db") {
        if let Ok(v) = db.trim().parse::<f32>() {
            if v.is_finite() {
                cfg.tuning_static_db = v.clamp(-40.0, -3.0);
            }
        }
    }
    cfg
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].trim_end().to_string()
}

/// Read the raw value of `key = value`, preserving spaces & casing inside quotes
/// and stripping trailing `# comments` outside quotes. Last occurrence wins.
pub fn raw_value(toml: &str, key: &str) -> Option<String> {
    let want = key.to_ascii_lowercase();
    toml.lines().rev().find_map(|line| {
        let cleaned = strip_comment(line);
        let (k, v) = cleaned.split_once('=')?;
        if k.trim().to_ascii_lowercase() != want {
            return None;
        }
        let v = v.trim();
        if v.len() >= 2 && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\''))) {
            Some(v[1..v.len() - 1].to_string())
        } else {
            Some(v.to_string())
        }
    })
}

fn strip_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (i, ch) in line.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '#' => return &line[..i],
            None => {}
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_custom_station_and_player() {
        let toml = r#"
            # custom comment
            station_name = "NIGHT DRIVE FM" # inline comment
            player = "any"
            player_exe = "vlc.exe, mpv.exe"
            tuning_static = false
            tuning_static_db = -12.5
        "#;
        let c = parse(toml);
        assert_eq!(c.station_name, "NIGHT DRIVE FM");
        assert_eq!(c.player, "any");
        assert_eq!(c.player_exe, "vlc.exe, mpv.exe");
        assert!(!c.tuning_static);
        assert!((c.tuning_static_db - -12.5).abs() < 0.001);
    }

    #[test]
    fn defaults_and_bounds() {
        let c = parse("station_name = \"   \"\ntuning_static_db = 99");
        assert_eq!(c.station_name, "Freedom");
        assert_eq!(c.player, "melo");
        assert!(c.tuning_static);
        assert_eq!(c.tuning_static_db, -3.0);
    }

    #[test]
    fn keeps_hash_inside_quoted_name() {
        let c = parse("station_name = \"Club #1 FM\" # trailing");
        assert_eq!(c.station_name, "Club #1 FM");
    }

    #[test]
    fn truncates_utf8_safely() {
        let long = "Radio ".repeat(20);
        let c = parse(&format!("station_name = \"{long}\""));
        assert!(c.station_name.len() <= 63);
    }
}
