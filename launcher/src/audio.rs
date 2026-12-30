//! Built-in local music player powered by `rodio` + `lofty` tag extraction.
//! Plays audio directly from `freedom-launcher.exe`, so `freedom.asi` can capture ONLY
//! the user's chosen music folder cleanly (with exact pause/resume and skip via SMTC).

use base64::Engine;
use lofty::prelude::{Accessor, AudioFile, TaggedFileExt};
use lofty::probe::Probe;
use rodio::{Decoder, OutputStream, Sink};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackInfo {
    pub index: usize,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub has_art: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerSnapshot {
    pub status: String, // "playing" | "paused" | "stopped"
    pub current_index: Option<usize>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: u8, // 0 off, 1 all, 2 one
    pub track_count: usize,
    pub cover_data_url: Option<String>,
    pub cover_file_path: Option<String>,
    pub error: Option<String>,
}

impl Default for PlayerSnapshot {
    fn default() -> Self {
        Self {
            status: "stopped".into(),
            current_index: None,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            position_ms: 0,
            duration_ms: 0,
            volume: 0.85,
            shuffle: false,
            repeat: 1,
            track_count: 0,
            cover_data_url: None,
            cover_file_path: None,
            error: None,
        }
    }
}

pub enum PlayerCmd {
    SetTracks(Vec<TrackInfo>),
    PlayIndex(usize),
    Play,
    Pause,
    Toggle,
    Next,
    Prev,
    SeekMs(u64),
    SetVolume(f32),
    SetShuffle(bool),
    SetRepeat(u8),
    Stop,
}

#[derive(Clone)]
pub struct PlayerHandle {
    tx: Sender<PlayerCmd>,
    snap: Arc<Mutex<PlayerSnapshot>>,
}

impl PlayerHandle {
    pub fn start(initial_vol: f32, initial_shuffle: bool, initial_repeat: u8) -> Self {
        let (tx, rx) = mpsc::channel();
        let snap = Arc::new(Mutex::new(PlayerSnapshot {
            volume: initial_vol.clamp(0.0, 1.0),
            shuffle: initial_shuffle,
            repeat: initial_repeat.min(2),
            ..Default::default()
        }));
        let snap_bg = Arc::clone(&snap);
        let _ = std::thread::Builder::new()
            .name("freedom-player".into())
            .spawn(move || audio_loop(rx, snap_bg, initial_vol, initial_shuffle, initial_repeat));
        Self { tx, snap }
    }

    pub fn send(&self, cmd: PlayerCmd) {
        let _ = self.tx.send(cmd);
    }

    pub fn snapshot(&self) -> PlayerSnapshot {
        self.snap.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

/// Scan a user-selected music folder (recursively up to depth 3) for supported audio files.
#[allow(dead_code)]
pub fn scan_folder(folder: &str) -> Vec<TrackInfo> {
    build_library(folder, &[])
}

/// Build a deduplicated track library from an optional linked folder plus individually added audio files.
pub fn build_library(folder: &str, extra_files: &[String]) -> Vec<TrackInfo> {
    let mut paths = Vec::new();
    let mut seen = std::collections::HashSet::new();

    let root = Path::new(folder);
    if !folder.trim().is_empty() && root.is_dir() {
        let mut folder_paths = Vec::new();
        collect_audio_files(root, 0, 3, &mut folder_paths);
        folder_paths.sort_by(|a, b| a.to_string_lossy().to_lowercase().cmp(&b.to_string_lossy().to_lowercase()));
        for p in folder_paths {
            let key = p.to_string_lossy().to_ascii_lowercase();
            if seen.insert(key) {
                paths.push(p);
            }
        }
    }

    for f in extra_files {
        let p = PathBuf::from(f);
        if !p.is_file() || !is_supported_audio(&p) {
            continue;
        }
        let key = p.to_string_lossy().to_ascii_lowercase();
        if seen.insert(key) {
            paths.push(p);
        }
    }

    paths
        .into_iter()
        .enumerate()
        .map(|(index, p)| read_track_meta(index, p))
        .collect()
}

pub fn is_supported_audio(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "mp3" | "flac" | "wav" | "m4a" | "aac" | "ogg")
}

fn collect_audio_files(dir: &Path, depth: usize, max_depth: usize, out: &mut Vec<PathBuf>) {
    if depth > max_depth {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_audio_files(&path, depth + 1, max_depth, out);
        } else if path.is_file() && is_supported_audio(&path) {
            out.push(path);
        }
    }
}

fn read_track_meta(index: usize, path: PathBuf) -> TrackInfo {
    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track")
        .to_string();

    let (mut title, mut artist, mut album, mut duration_ms, mut has_art) =
        (fallback_title.clone(), "Local Track".to_string(), String::new(), 0u64, false);

    if let Ok(tagged) = Probe::open(&path).and_then(|p| p.read()) {
        duration_ms = tagged.properties().duration().as_millis() as u64;
        if let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) {
            if let Some(t) = tag.title() {
                if !t.trim().is_empty() {
                    title = t.trim().to_string();
                }
            }
            if let Some(a) = tag.artist() {
                if !a.trim().is_empty() {
                    artist = a.trim().to_string();
                }
            }
            if let Some(al) = tag.album() {
                album = al.trim().to_string();
            }
            has_art = !tag.pictures().is_empty();
        }
    }

    TrackInfo {
        index,
        path: path.to_string_lossy().to_string(),
        title,
        artist,
        album,
        duration_ms,
        has_art,
    }
}

fn extract_cover(path: &str) -> (Option<String>, Option<String>) {
    let Ok(tagged) = Probe::open(path).and_then(|p| p.read()) else {
        return (None, None);
    };
    let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) else {
        return (None, None);
    };
    let Some(pic) = tag.pictures().first() else {
        return (None, None);
    };
    let data = pic.data();
    if data.is_empty() || data.len() > 6 * 1024 * 1024 {
        return (None, None);
    }
    let (mime, ext) = match pic.mime_type() {
        Some(m) if m.as_str().contains("png") => ("image/png", "png"),
        _ => ("image/jpeg", "jpg"),
    };
    let out_file = crate::config::app_data_dir().join(format!("current_cover.{ext}"));
    let file_path = if std::fs::write(&out_file, data).is_ok() {
        Some(out_file.to_string_lossy().to_string())
    } else {
        None
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(data);
    (Some(format!("data:{mime};base64,{b64}")), file_path)
}

fn simple_rand_index(len: usize, avoid: Option<usize>) -> usize {
    if len <= 1 {
        return 0;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(17);
    let mut idx = nanos % len;
    if Some(idx) == avoid {
        idx = (idx + 1) % len;
    }
    idx
}

fn audio_loop(
    rx: Receiver<PlayerCmd>,
    snap: Arc<Mutex<PlayerSnapshot>>,
    initial_vol: f32,
    initial_shuffle: bool,
    initial_repeat: u8,
) {
    let output = OutputStream::try_default();
    let (_stream, handle) = match output {
        Ok(pair) => pair,
        Err(e) => {
            if let Ok(mut g) = snap.lock() {
                g.error = Some(format!("Audio device unavailable: {e}"));
            }
            return;
        }
    };

    let mut sink: Option<Sink> = None;
    let mut tracks: Vec<TrackInfo> = Vec::new();
    let mut current: Option<usize> = None;
    let mut status = "stopped".to_string();
    let mut volume = initial_vol.clamp(0.0, 1.0);
    let mut shuffle = initial_shuffle;
    let mut repeat = initial_repeat.min(2);
    let mut cover_data_url: Option<String> = None;
    let mut cover_file_path: Option<String> = None;
    let mut last_error: Option<String> = None;
    let mut user_stopped = true;

    let start_track = |idx: usize,
                       tracks: &[TrackInfo],
                       volume: f32,
                       sink: &mut Option<Sink>,
                       current: &mut Option<usize>,
                       status: &mut String,
                       cover_data_url: &mut Option<String>,
                       cover_file_path: &mut Option<String>,
                       last_error: &mut Option<String>,
                       user_stopped: &mut bool| {
        if idx >= tracks.len() {
            return;
        }
        if let Some(old) = sink.take() {
            old.stop();
        }
        let tr = &tracks[idx];
        match File::open(&tr.path)
            .map_err(|e| e.to_string())
            .and_then(|f| Decoder::new(BufReader::new(f)).map_err(|e| e.to_string()))
            .and_then(|dec| {
                let s = Sink::try_new(&handle).map_err(|e| e.to_string())?;
                s.set_volume(volume);
                s.append(dec);
                s.play();
                Ok(s)
            }) {
            Ok(s) => {
                *sink = Some(s);
                *current = Some(idx);
                *status = "playing".into();
                *user_stopped = false;
                *last_error = None;
                let (du, fp) = if tr.has_art {
                    extract_cover(&tr.path)
                } else {
                    (None, None)
                };
                *cover_data_url = du;
                *cover_file_path = fp;
            }
            Err(e) => {
                *last_error = Some(format!("Cannot play '{}': {e}", tr.title));
                *status = "stopped".into();
                *user_stopped = true;
            }
        }
    };

    loop {
        match rx.recv_timeout(Duration::from_millis(120)) {
            Ok(cmd) => match cmd {
                PlayerCmd::SetTracks(new_tracks) => {
                    tracks = new_tracks;
                    if let Some(idx) = current {
                        if idx >= tracks.len() {
                            if let Some(s) = sink.take() {
                                s.stop();
                            }
                            current = None;
                            status = "stopped".into();
                            user_stopped = true;
                        }
                    }
                }
                PlayerCmd::PlayIndex(idx) => {
                    start_track(
                        idx,
                        &tracks,
                        volume,
                        &mut sink,
                        &mut current,
                        &mut status,
                        &mut cover_data_url,
                        &mut cover_file_path,
                        &mut last_error,
                        &mut user_stopped,
                    );
                }
                PlayerCmd::Play => {
                    if let Some(ref s) = sink {
                        s.play();
                        status = "playing".into();
                        user_stopped = false;
                    } else if !tracks.is_empty() {
                        let idx = current.unwrap_or(0);
                        start_track(
                            idx,
                            &tracks,
                            volume,
                            &mut sink,
                            &mut current,
                            &mut status,
                            &mut cover_data_url,
                            &mut cover_file_path,
                            &mut last_error,
                            &mut user_stopped,
                        );
                    }
                }
                PlayerCmd::Pause => {
                    if let Some(ref s) = sink {
                        s.pause();
                        status = "paused".into();
                    }
                }
                PlayerCmd::Toggle => {
                    if let Some(ref s) = sink {
                        if status == "playing" {
                            s.pause();
                            status = "paused".into();
                        } else {
                            s.play();
                            status = "playing".into();
                            user_stopped = false;
                        }
                    } else if !tracks.is_empty() {
                        let idx = current.unwrap_or(0);
                        start_track(
                            idx,
                            &tracks,
                            volume,
                            &mut sink,
                            &mut current,
                            &mut status,
                            &mut cover_data_url,
                            &mut cover_file_path,
                            &mut last_error,
                            &mut user_stopped,
                        );
                    }
                }
                PlayerCmd::Next => {
                    if !tracks.is_empty() {
                        let next_idx = if shuffle {
                            simple_rand_index(tracks.len(), current)
                        } else {
                            current.map(|i| (i + 1) % tracks.len()).unwrap_or(0)
                        };
                        start_track(
                            next_idx,
                            &tracks,
                            volume,
                            &mut sink,
                            &mut current,
                            &mut status,
                            &mut cover_data_url,
                            &mut cover_file_path,
                            &mut last_error,
                            &mut user_stopped,
                        );
                    }
                }
                PlayerCmd::Prev => {
                    if !tracks.is_empty() {
                        // Restart current track if past 3 seconds
                        let pos_ms = sink.as_ref().map(|s| s.get_pos().as_millis() as u64).unwrap_or(0);
                        let target = if pos_ms > 3000 {
                            current.unwrap_or(0)
                        } else {
                            match current {
                                Some(0) | None => tracks.len() - 1,
                                Some(i) => i - 1,
                            }
                        };
                        start_track(
                            target,
                            &tracks,
                            volume,
                            &mut sink,
                            &mut current,
                            &mut status,
                            &mut cover_data_url,
                            &mut cover_file_path,
                            &mut last_error,
                            &mut user_stopped,
                        );
                    }
                }
                PlayerCmd::SeekMs(ms) => {
                    if let Some(ref s) = sink {
                        let _ = s.try_seek(Duration::from_millis(ms));
                    }
                }
                PlayerCmd::SetVolume(v) => {
                    volume = v.clamp(0.0, 1.0);
                    if let Some(ref s) = sink {
                        s.set_volume(volume);
                    }
                }
                PlayerCmd::SetShuffle(on) => shuffle = on,
                PlayerCmd::SetRepeat(r) => repeat = r.min(2),
                PlayerCmd::Stop => {
                    if let Some(s) = sink.take() {
                        s.stop();
                    }
                    status = "stopped".into();
                    user_stopped = true;
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }

        // Auto-advance when current track finishes cleanly
        if !user_stopped && status == "playing" {
            let ended = sink.as_ref().map(|s| s.empty()).unwrap_or(false);
            if ended && !tracks.is_empty() {
                let next = if repeat == 2 {
                    current
                } else if shuffle {
                    Some(simple_rand_index(tracks.len(), current))
                } else if let Some(i) = current {
                    if i + 1 < tracks.len() {
                        Some(i + 1)
                    } else if repeat == 1 {
                        Some(0)
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(idx) = next {
                    start_track(
                        idx,
                        &tracks,
                        volume,
                        &mut sink,
                        &mut current,
                        &mut status,
                        &mut cover_data_url,
                        &mut cover_file_path,
                        &mut last_error,
                        &mut user_stopped,
                    );
                } else {
                    sink = None;
                    status = "stopped".into();
                    user_stopped = true;
                }
            }
        }

        if let Ok(mut g) = snap.lock() {
            let tr = current.and_then(|i| tracks.get(i));
            g.status = status.clone();
            g.current_index = current;
            g.title = tr.map(|t| t.title.clone()).unwrap_or_default();
            g.artist = tr.map(|t| t.artist.clone()).unwrap_or_default();
            g.album = tr.map(|t| t.album.clone()).unwrap_or_default();
            g.duration_ms = tr.map(|t| t.duration_ms).unwrap_or(0);
            g.position_ms = sink.as_ref().map(|s| s.get_pos().as_millis() as u64).unwrap_or(0);
            g.volume = volume;
            g.shuffle = shuffle;
            g.repeat = repeat;
            g.track_count = tracks.len();
            g.cover_data_url = cover_data_url.clone();
            g.cover_file_path = cover_file_path.clone();
            g.error = last_error.clone();
        }
    }
}
