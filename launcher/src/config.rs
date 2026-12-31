//! Reads and writes `freedom.toml` (preserving comments and unknown keys)
//! and persists launcher state (`mods_dir`, `music_dir`, `emulator_exe`, playback prefs).

use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FreedomToml {
    pub station_name: String,
    pub player: String,
    pub player_exe: String,
    pub tuning_static: bool,
    pub tuning_static_db: f32,
    pub album_art: bool,
    pub pause_on_start: bool,
    pub continuous_playback: bool,
    pub world_radios: bool,
    pub controller_skip: bool,
    pub volume_db: f32,
    pub normalize_local_files: bool,
    pub local_files_lufs: f32,
    pub auto_update: String,
    pub auto_update_rc: String,
}

impl Default for FreedomToml {
    fn default() -> Self {
        Self {
            station_name: "Freedom".into(),
            player: "melo".into(),
            player_exe: String::new(),
            tuning_static: true,
            tuning_static_db: -18.0,
            album_art: false,
            pause_on_start: true,
            continuous_playback: false,
            world_radios: false,
            controller_skip: true,
            volume_db: 0.0,
            normalize_local_files: true,
            local_files_lufs: -14.0,
            auto_update: "on".into(),
            auto_update_rc: "off".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherState {
    pub mods_dir: String,
    pub music_dir: String,
    #[serde(default)]
    pub music_files: Vec<String>,
    pub emulator_exe: String,
    pub volume: f32,
    pub shuffle: bool,
    /// 0 = off, 1 = repeat all, 2 = repeat one
    pub repeat: u8,
    #[serde(default)]
    pub onboarding_done: bool,
}

impl Default for LauncherState {
    fn default() -> Self {
        Self {
            mods_dir: detect_mods_dir(),
            music_dir: String::new(),
            music_files: Vec::new(),
            emulator_exe: detect_emulator_exe(),
            volume: 0.85,
            shuffle: false,
            repeat: 1,
            onboarding_done: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedEmulator {
    pub id: String,
    pub name: String,
    pub mods_dir: String,
    pub asi_installed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsiStatus {
    pub installed: bool,
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub custom_icon_name: Option<String>,
    pub custom_icon_data_url: Option<String>,
    pub melo_installed: bool,
    pub melo_path: String,
    pub emulators: Vec<DetectedEmulator>,
}

pub fn app_data_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir());
    let dir = base.join("FreedomLauncher");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn state_path() -> PathBuf {
    app_data_dir().join("state.json")
}

pub fn load_state() -> LauncherState {
    let mut s = std::fs::read_to_string(state_path())
        .ok()
        .and_then(|t| serde_json::from_str::<LauncherState>(&t).ok())
        .unwrap_or_default();
    if s.mods_dir.is_empty() || !Path::new(&s.mods_dir).is_dir() {
        let detected = detect_mods_dir();
        if !detected.is_empty() {
            s.mods_dir = detected;
        }
    }
    if s.emulator_exe.is_empty() || !Path::new(&s.emulator_exe).is_file() {
        let detected = detect_emulator_exe();
        if !detected.is_empty() {
            s.emulator_exe = detected;
        }
    }
    s
}

pub fn save_state(s: &LauncherState) -> Result<(), String> {
    let json = serde_json::to_string_pretty(s).map_err(|e| e.to_string())?;
    std::fs::write(state_path(), json).map_err(|e| e.to_string())
}

pub fn detect_emulators() -> Vec<DetectedEmulator> {
    let mut found: Vec<DetectedEmulator> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();

    let mut push = |id: &str, name: &str, mods_dir: PathBuf| {
        let key = mods_dir
            .canonicalize()
            .unwrap_or_else(|_| mods_dir.clone())
            .to_string_lossy()
            .to_ascii_lowercase();
        if !seen.insert(key) {
            return;
        }
        let asi_installed = mods_dir.join("freedom.asi").is_file();
        found.push(DetectedEmulator {
            id: id.to_string(),
            name: name.to_string(),
            mods_dir: mods_dir.to_string_lossy().to_string(),
            asi_installed,
        });
    };

    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let l = PathBuf::from(local);

        // 1. Suspect (respects custom home.txt and legacy VIctorySuspect folder)
        let suspect_dir = l.join("Suspect");
        if suspect_dir.is_dir() {
            let home_txt = suspect_dir.join("home.txt");
            let base = std::fs::read_to_string(&home_txt)
                .ok()
                .map(|s| PathBuf::from(s.trim()))
                .filter(|p| p.is_dir())
                .unwrap_or(suspect_dir);
            push("suspect", "Suspect", base.join("mods"));
        }
        let legacy_suspect = l.join("VIctorySuspect");
        if legacy_suspect.is_dir() {
            push("suspect", "Suspect (Legacy)", legacy_suspect.join("mods"));
        }

        // 2. Larp More Better (AppData path)
        let larp_dir = l.join("larp");
        if larp_dir.is_dir() {
            push("larp", "Larp More Better", larp_dir.join("mods"));
        }

        // 3. Darner ("Da")
        let darner_dir = l.join("darner");
        if darner_dir.is_dir() {
            push("darner", "Darner", darner_dir.join("mods"));
        }

        // 4. VIctory (victory-bogdy)
        let victory_dir = l.join("victory");
        if victory_dir.is_dir() {
            push("victory", "VIctory", victory_dir.join("mods"));
        }

        // 5. Coroq
        let coroq_dir = l.join("coroq");
        if coroq_dir.is_dir() {
            push("coroq", "Coroq", coroq_dir.join("mods"));
        }

        // 6. Mandy (AppData path if present)
        let mandy_dir = l.join("Mandy");
        if mandy_dir.is_dir() {
            push("mandy", "Mandy", mandy_dir.join("mods"));
        }

        // 7. Clancy (clancy-larp: %LOCALAPPDATA%\clancy\mods)
        let clancy_dir = l.join("clancy");
        if clancy_dir.is_dir() {
            push("clancy", "Clancy (clancy-larp)", clancy_dir.join("mods"));
        }
    }

    // 8. PengVIn (Linux-native runtime: ~/.local/share/PengVIn/mods)
    #[cfg(unix)]
    if let Some(home) = std::env::var_os("HOME") {
        let pv = PathBuf::from(home).join(".local").join("share").join("PengVIn");
        if pv.is_dir() {
            push("pengvin", "PengVIn (Linux)", pv.join("mods"));
        }
    }

    // Portable installs across fixed drives (depth 2) — never hardcode game folder names
    for letter in b'C'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", letter as char));
        if !root.is_dir() {
            continue;
        }
        let mut dirs_to_check = vec![root.clone()];
        if let Ok(entries) = std::fs::read_dir(&root) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs_to_check.push(p);
                }
            }
        }
        for dir in dirs_to_check {
            if let Ok(subs) = std::fs::read_dir(&dir) {
                for s in subs.flatten() {
                    let sp = s.path();
                    if !sp.is_dir() {
                        continue;
                    }
                    let low_name = sp
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.to_ascii_lowercase())
                        .unwrap_or_default();
                    if low_name.contains("vodka")
                        || sp.join("vodka-continued-launcher.exe").is_file()
                        || sp.join("vodka-continued.exe").is_file()
                    {
                        if sp.join("mods").is_dir()
                            || sp.join("vodka-continued-launcher.exe").is_file()
                            || sp.join("vodka-continued.exe").is_file()
                        {
                            push("vodka", "VODKA Continued", sp.join("mods"));
                        }
                    } else if sp.join("larp.exe").is_file() {
                        push("larp", "Larp More Better", sp.join("mods"));
                    } else if low_name == "darner" && sp.join("mods").is_dir() {
                        push("darner", "Darner", sp.join("mods"));
                    } else if low_name == "victory" && sp.join("mods").is_dir() {
                        push("victory", "VIctory", sp.join("mods"));
                    } else if low_name == "coroq"
                        || sp.join("coroq.exe").is_file()
                    {
                        push("coroq", "Coroq", sp.join("mods"));
                    } else if sp.join("mandy-launcher.exe").is_file()
                        || sp.join("leonida.exe").is_file()
                        || (low_name == "mandy" && sp.join("mods").is_dir())
                    {
                        push("mandy", "Mandy", sp.join("mods"));
                    } else if sp.join("clancy.exe").is_file()
                        || sp.join("Clancy Launcher.exe").is_file()
                        || (low_name.starts_with("clancy") && sp.join("mods").is_dir())
                    {
                        // Clancy loads <clancy-root>\mods, <exe-dir>\mods, and %LOCALAPPDATA%\clancy\mods
                        push("clancy", "Clancy (clancy-larp)", sp.join("mods"));
                    }
                }
            }
        }
    }

    found
}

pub fn detect_mods_dir() -> String {
    // Prefer a real detected emulator mods folder over the launcher's own directory.
    if let Some(first) = detect_emulators().into_iter().next() {
        return first.mods_dir;
    }
    String::new()
}

pub fn detect_emulator_exe() -> String {
    let mods = detect_mods_dir();
    if !mods.is_empty() {
        if let Some(parent) = Path::new(&mods).parent() {
            for exe in ["vodka-continued-launcher.exe", "vodka-continued.exe", "larp.exe"] {
                let p = parent.join(exe);
                if p.is_file() {
                    return p.to_string_lossy().to_string();
                }
            }
        }
    }
    String::new()
}

pub fn detect_melo_exe() -> Option<String> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let p = PathBuf::from(local).join("Melo").join("melo.exe");
        if p.is_file() {
            return Some(p.to_string_lossy().to_string());
        }
    }
    None
}

pub fn asi_status(mods_dir: &str) -> AsiStatus {
    let melo = detect_melo_exe();
    let dir = Path::new(mods_dir);
    let asi = dir.join("freedom.asi");
    let (installed, size_bytes, sha256) = if asi.is_file() {
        match std::fs::read(&asi) {
            Ok(bytes) => {
                let mut h = Sha256::new();
                h.update(&bytes);
                (true, bytes.len() as u64, format!("{:x}", h.finalize()))
            }
            Err(_) => (true, 0, String::new()),
        }
    } else {
        (false, 0, String::new())
    };

    let (custom_icon_name, custom_icon_data_url) = find_custom_icon(dir);
    let emulators = detect_emulators();

    AsiStatus {
        installed,
        path: asi.to_string_lossy().to_string(),
        size_bytes,
        sha256,
        custom_icon_name,
        custom_icon_data_url,
        melo_installed: melo.is_some(),
        melo_path: melo.unwrap_or_default(),
        emulators,
    }
}

fn find_custom_icon(dir: &Path) -> (Option<String>, Option<String>) {
    for (name, mime) in [
        ("icon.png", "image/png"),
        ("icon.jpg", "image/jpeg"),
        ("icon.jpeg", "image/jpeg"),
        ("icon.bmp", "image/bmp"),
    ] {
        let p = dir.join(name);
        if p.is_file() {
            if let Ok(bytes) = std::fs::read(&p) {
                if bytes.len() <= 8 * 1024 * 1024 {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    return (
                        Some(name.to_string()),
                        Some(format!("data:{mime};base64,{b64}")),
                    );
                }
            }
        }
    }
    (None, None)
}

pub fn load_toml(mods_dir: &str) -> FreedomToml {
    let path = Path::new(mods_dir).join("freedom.toml");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    parse_toml(&text)
}

pub fn parse_toml(text: &str) -> FreedomToml {
    let mut c = FreedomToml::default();
    if let Some(v) = get_raw(text, "station_name") {
        let v = v.trim();
        if !v.is_empty() {
            c.station_name = v.to_string();
        }
    }
    if let Some(v) = get_raw(text, "player") {
        let v = v.trim().to_ascii_lowercase();
        if !v.is_empty() {
            c.player = v;
        }
    }
    if let Some(v) = get_raw(text, "player_exe") {
        c.player_exe = v.trim().to_string();
    }
    if let Some(v) = get_bool(text, "tuning_static") {
        c.tuning_static = v;
    }
    if let Some(v) = get_num(text, "tuning_static_db") {
        c.tuning_static_db = v.clamp(-40.0, -3.0);
    }
    if let Some(v) = get_bool(text, "album_art") {
        c.album_art = v;
    }
    if let Some(v) = get_bool(text, "pause_on_start") {
        c.pause_on_start = v;
    }
    if let Some(v) = get_bool(text, "continuous_playback") {
        c.continuous_playback = v;
    }
    if let Some(v) = get_bool(text, "world_radios") {
        c.world_radios = v;
    }
    if let Some(v) = get_bool(text, "controller_skip") {
        c.controller_skip = v;
    }
    if let Some(v) = get_num(text, "volume_db") {
        c.volume_db = v.clamp(-20.0, 10.0);
    }
    if let Some(v) = get_bool(text, "normalize_local_files") {
        c.normalize_local_files = v;
    }
    if let Some(v) = get_num(text, "local_files_lufs") {
        c.local_files_lufs = v.clamp(-30.0, -5.0);
    }
    if let Some(v) = get_raw(text, "auto_update") {
        let v = v.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "on" | "ask" | "off") {
            c.auto_update = v;
        }
    }
    if let Some(v) = get_raw(text, "auto_update_rc") {
        let v = v.trim().to_ascii_lowercase();
        if matches!(v.as_str(), "on" | "ask" | "off") {
            c.auto_update_rc = v;
        }
    }
    c
}

pub fn save_toml(mods_dir: &str, c: &FreedomToml) -> Result<(), String> {
    let dir = Path::new(mods_dir);
    if !dir.is_dir() {
        return Err("Select a valid mods folder first.".into());
    }
    let clean_name = c.station_name.replace('"', "'").trim().to_string();
    let clean_name = if clean_name.is_empty() {
        "Freedom".to_string()
    } else {
        clean_name
    };
    let clean_player = c.player.replace('"', "").trim().to_ascii_lowercase();
    let clean_player = if clean_player.is_empty() {
        "melo".to_string()
    } else {
        clean_player
    };
    let clean_exe = c.player_exe.replace('"', "").trim().to_string();

    let out = format!(
        "# Generated by Freedom Launcher — safe to edit manually\n\
         \n\
         # Station branding on the radio wheel\n\
         station_name = \"{clean_name}\"\n\
         \n\
         # Target audio source: \"melo\" | \"spotify\" | \"applemusic\" | \"freedom\" (built-in folder player) | custom name\n\
         player = \"{clean_player}\"\n\
         player_exe = \"{clean_exe}\"\n\
         \n\
         # Procedural analog FM dial click + soft static swoosh on tune-in\n\
         tuning_static = {}\n\
         tuning_static_db = {:.1}\n\
         \n\
         # Radio & playback behavior\n\
         album_art = {}\n\
         pause_on_start = {}\n\
         continuous_playback = {}\n\
         world_radios = {}\n\
         controller_skip = {}\n\
         volume_db = {:.1}\n\
         \n\
         # Live loudness normalization\n\
         normalize_local_files = {}\n\
         local_files_lufs = {:.1}\n\
         \n\
         # Self-updates: on | ask | off\n\
         auto_update = {}\n\
         auto_update_rc = {}\n",
        c.tuning_static,
        c.tuning_static_db.clamp(-40.0, -3.0),
        c.album_art,
        c.pause_on_start,
        c.continuous_playback,
        c.world_radios,
        c.controller_skip,
        c.volume_db.clamp(-20.0, 10.0),
        c.normalize_local_files,
        c.local_files_lufs.clamp(-30.0, -5.0),
        c.auto_update,
        c.auto_update_rc,
    );
    std::fs::write(dir.join("freedom.toml"), out).map_err(|e| e.to_string())
}

pub fn read_log(mods_dir: &str) -> String {
    let p = Path::new(mods_dir).join("freedom.log");
    match std::fs::read_to_string(p) {
        Ok(text) => {
            let lines: Vec<&str> = text.lines().collect();
            let start = lines.len().saturating_sub(220);
            lines[start..].join("\n")
        }
        Err(_) => "No freedom.log found yet. Launch your emulator/port with freedom.asi installed to generate logs.".into(),
    }
}

pub fn clear_log(mods_dir: &str) -> Result<(), String> {
    let p = Path::new(mods_dir).join("freedom.log");
    if p.is_file() {
        std::fs::write(p, "").map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn set_custom_icon(mods_dir: &str, src_path: &str) -> Result<String, String> {
    let dir = Path::new(mods_dir);
    if !dir.is_dir() {
        return Err("Select a valid mods folder first.".into());
    }
    let src = Path::new(src_path);
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let target_name = match ext.as_str() {
        "png" => "icon.png",
        "jpg" | "jpeg" => "icon.jpg",
        "bmp" => "icon.bmp",
        _ => return Err("Please choose a PNG, JPG, or BMP image.".into()),
    };
    clear_custom_icons(mods_dir);
    let dst = dir.join(target_name);
    std::fs::copy(src, &dst).map_err(|e| e.to_string())?;
    Ok(target_name.to_string())
}

pub fn clear_custom_icons(mods_dir: &str) {
    let dir = Path::new(mods_dir);
    for name in ["icon.png", "icon.jpg", "icon.jpeg", "icon.bmp"] {
        let p = dir.join(name);
        if p.is_file() {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn get_bool(text: &str, key: &str) -> Option<bool> {
    match get_raw(text, key)?.trim().to_ascii_lowercase().as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn get_num(text: &str, key: &str) -> Option<f32> {
    get_raw(text, key)?
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

fn get_raw(text: &str, key: &str) -> Option<String> {
    let want = key.to_ascii_lowercase();
    text.lines().rev().find_map(|line| {
        let cleaned = strip_comment(line);
        let (k, v) = cleaned.split_once('=')?;
        if k.trim().to_ascii_lowercase() != want {
            return None;
        }
        let v = v.trim();
        if v.len() >= 2
            && ((v.starts_with('"') && v.ends_with('"'))
                || (v.starts_with('\'') && v.ends_with('\'')))
        {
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
