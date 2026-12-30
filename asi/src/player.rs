//! Multi-player targeting for Freedom.
//! Uses strictly standard Windows OS APIs (SMTC, WASAPI process loopback, and
//! `ISimpleAudioVolume`) -- no proprietary APIs, keys, UI scraping, or DRM bypasses.
//!
//! Supported background desktop modes:
//! - `player = "melo"` (default): matches Melo Desktop SMTC + `melo.exe` / `melo-desktop.exe`.
//! - `player = "spotify"`: matches Spotify Desktop SMTC + `spotify.exe`.
//! - `player = "applemusic"` (aliases: `"apple"`, `"apple music"`): matches Apple Music Desktop
//!   SMTC + `applemusic.exe`.
//! - `player = "any"` (legacy fallback): follows whichever Windows SMTC session is active,
//!   deriving the target exe from its AUMID.
//! - `player = "<name>"`: matches any SMTC session whose AUMID contains `<name>`, and executables
//!   matching `player_exe` (if specified) or containing `<name>`.

use std::sync::{Mutex, OnceLock};

#[derive(Debug, Clone)]
struct State {
    mode: String,          // lowercase: "melo", "any", or custom substring
    exe_overrides: Vec<String>, // lowercase exact exe names (e.g. ["vlc.exe"])
    active_aumid: String,  // lowercase AUMID of the currently matched session (used in "any" mode)
}

impl Default for State {
    fn default() -> Self {
        Self {
            mode: "melo".into(),
            exe_overrides: Vec::new(),
            active_aumid: String::new(),
        }
    }
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

pub fn init(mode: &str, exe_override: &str) {
    let m = mode.trim().to_ascii_lowercase();
    let mode = match m.as_str() {
        "" => "melo".to_string(),
        "apple" | "apple music" | "apple-music" | "apple_music" => "applemusic".to_string(),
        _ => m,
    };
    let exe_overrides = exe_override
        .split([',', ';'])
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .map(|s| if s.ends_with(".exe") { s } else { format!("{s}.exe") })
        .collect();
    if let Ok(mut g) = state().lock() {
        g.mode = mode;
        g.exe_overrides = exe_overrides;
        g.active_aumid.clear();
    }
}

pub fn mode() -> String {
    state().lock().map(|g| g.mode.clone()).unwrap_or_else(|_| "melo".into())
}

pub fn is_any() -> bool {
    state().lock().map(|g| g.mode == "any").unwrap_or(false)
}

pub fn set_active_aumid(aumid: &str) {
    if let Ok(mut g) = state().lock() {
        g.active_aumid = aumid.to_ascii_lowercase();
    }
}

pub fn matches_aumid(aumid: &str) -> bool {
    let low = aumid.to_ascii_lowercase();
    let Ok(g) = state().lock() else { return low.contains("melo"); };
    match g.mode.as_str() {
        "any" => !low.is_empty(),
        "applemusic" => low.contains("applemusic") || low.contains("appleinc.applemusic"),
        "spotify" => low.contains("spotify"),
        "melo" => low.contains("melo"),
        custom => low.contains(custom),
    }
}

pub fn matches_exe(exe_name: &str) -> bool {
    let low = exe_name.to_ascii_lowercase();
    let Ok(g) = state().lock() else {
        return low == "melo.exe" || low == "melo-desktop.exe";
    };
    matches_exe_state(&g, &low)
}

fn matches_exe_state(g: &State, low: &str) -> bool {
    if !g.exe_overrides.is_empty() {
        return g.exe_overrides.iter().any(|e| e == low);
    }
    match g.mode.as_str() {
        "melo" => low == "melo.exe" || low == "melo-desktop.exe",
        "spotify" => low == "spotify.exe",
        "applemusic" => low == "applemusic.exe",
        "any" => match_from_aumid(&g.active_aumid, low),
        custom => {
            let stem = low.strip_suffix(".exe").unwrap_or(low);
            !stem.is_empty() && stem.contains(custom)
        }
    }
}

/// Best-effort executable match derived from a Windows SMTC `SourceAppUserModelId`.
fn match_from_aumid(aumid: &str, exe_low: &str) -> bool {
    if aumid.is_empty() {
        return false;
    }
    let stem = exe_low.strip_suffix(".exe").unwrap_or(exe_low);
    if stem.len() < 3 {
        return false;
    }
    // Common Windows desktop / Store AUMIDs mapped cleanly to their process names.
    if aumid.contains("melo") {
        return exe_low == "melo.exe" || exe_low == "melo-desktop.exe";
    }
    if aumid.contains("spotify") {
        return exe_low == "spotify.exe";
    }
    if aumid.contains("applemusic") || aumid.contains("appleinc.applemusic") {
        return exe_low == "applemusic.exe";
    }
    if aumid.contains("vlc") {
        return exe_low == "vlc.exe";
    }
    if aumid.contains("foobar") {
        return exe_low == "foobar2000.exe";
    }
    if aumid.contains("musicbee") {
        return exe_low == "musicbee.exe";
    }
    if aumid.contains("youtube") && aumid.contains("music") {
        return stem.contains("youtube") || exe_low == "chrome.exe" || exe_low == "msedge.exe" || exe_low == "brave.exe";
    }
    if aumid.contains("chrome") {
        return exe_low == "chrome.exe";
    }
    if aumid.contains("msedge") || aumid.contains("edge") {
        return exe_low == "msedge.exe";
    }
    if aumid.contains("firefox") {
        return exe_low == "firefox.exe";
    }
    if aumid.contains("brave") {
        return exe_low == "brave.exe";
    }
    // Generic fallback: if the AUMID itself ends with ".exe" or contains the exe stem.
    let base = aumid.rsplit(['\\', '/']).next().unwrap_or(aumid);
    let base = base.split('!').next().unwrap_or(base);
    let base_stem = base.strip_suffix(".exe").unwrap_or(base);
    base == exe_low || (base_stem.len() >= 3 && (stem == base_stem || aumid.contains(stem)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn melo_default_matching() {
        let s = State::default();
        assert!(matches_exe_state(&s, "melo.exe"));
        assert!(matches_exe_state(&s, "melo-desktop.exe"));
        assert!(!matches_exe_state(&s, "spotify.exe"));
    }

    #[test]
    fn spotify_and_apple_music_explicit_matching() {
        let sp = State { mode: "spotify".into(), ..State::default() };
        assert!(matches_exe_state(&sp, "spotify.exe"));
        assert!(!matches_exe_state(&sp, "applemusic.exe"));
        assert!(!matches_exe_state(&sp, "melo.exe"));

        let am = State { mode: "applemusic".into(), ..State::default() };
        assert!(matches_exe_state(&am, "applemusic.exe"));
        assert!(!matches_exe_state(&am, "spotify.exe"));
        assert!(!matches_exe_state(&am, "melo.exe"));
    }

    #[test]
    fn any_mode_derives_exe_from_aumid() {
        let mut s = State { mode: "any".into(), ..State::default() };
        s.active_aumid = "videolan.vlc".into();
        assert!(matches_exe_state(&s, "vlc.exe"));
        assert!(!matches_exe_state(&s, "chrome.exe"));

        s.active_aumid = "in.melo".into();
        assert!(matches_exe_state(&s, "melo.exe"));
        assert!(matches_exe_state(&s, "melo-desktop.exe"));

        s.active_aumid = "appleinc.applemusicwin_nzyj5cx40ttqa!app".into();
        assert!(matches_exe_state(&s, "applemusic.exe"));
    }

    #[test]
    fn override_wins_over_mode() {
        let s = State {
            mode: "any".into(),
            exe_overrides: vec!["mpv.exe".into(), "foobar2000.exe".into()],
            active_aumid: "chrome".into(),
        };
        assert!(matches_exe_state(&s, "mpv.exe"));
        assert!(matches_exe_state(&s, "foobar2000.exe"));
        assert!(!matches_exe_state(&s, "chrome.exe"));
    }
}
