#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod config;
mod smtc;
mod update;

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Icon, WindowBuilder};
use wry::WebViewBuilder;

#[cfg(target_os = "windows")]
use tao::platform::windows::WindowExtWindows;

use audio::{PlayerCmd, PlayerHandle, TrackInfo};
use config::{FreedomToml, LauncherState};
use smtc::SmtcBridge;

const LOGO_PNG: &[u8] = include_bytes!("../../assets/icon.png");
const INDEX_HTML: &str = include_str!("ui/index.html");

enum UserEvent {
    Ipc(String),
    Event { name: String, payload: Value },
    Tick,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum IpcCmd {
    Init,
    WinMinimize,
    WinMaximize,
    WinClose,
    WinDrag,
    PickModsDir,
    PickMusicDir,
    PickMusicFiles,
    PickIconImage,
    ResetIconImage,
    PickEmulatorExe,
    SaveConfig { config: FreedomToml },
    SetPlayerMode { mode: String, exe: Option<String> },
    LaunchEmulator,
    LaunchMelo,
    OpenModsDir,
    OpenMusicDir,
    RefreshLog,
    ClearLog,
    RescanMusic,
    PlayerPlayIndex { index: usize },
    PlayerToggle,
    PlayerPlay,
    PlayerPause,
    PlayerNext,
    PlayerPrev,
    PlayerSeek { ms: u64 },
    PlayerVolume { volume: f32 },
    PlayerShuffle { on: bool },
    PlayerRepeat { mode: u8 },
    InstallLocalAsi,
    InstallAsiUpdate { include_prerelease: bool },
    SwitchToHeadlessPlayer,
    CompleteOnboarding,
    ResetOnboarding,
    CheckUpdates { include_prerelease: bool },
    InstallUpdate { include_prerelease: bool },
    RestartLauncher,
    OpenUrl { url: String },
}

struct AppCtx {
    state: LauncherState,
    toml: FreedomToml,
    tracks: Vec<TrackInfo>,
    player: PlayerHandle,
}

fn load_window_icon() -> Option<Icon> {
    let decoder = png::Decoder::new(std::io::Cursor::new(LOGO_PNG));
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    buf.truncate(info.buffer_size());
    Icon::from_rgba(buf, info.width, info.height).ok()
}

fn default_logo_data_url() -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(LOGO_PNG);
    format!("data:image/png;base64,{b64}")
}

fn emit_js(webview: &wry::WebView, event: &str, payload: Value) {
    let ev = serde_json::to_string(event).unwrap_or_else(|_| "\"\"".into());
    let json = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
    let script = format!("window.__freedomEvent && window.__freedomEvent({ev}, {json});");
    let _ = webview.evaluate_script(&script);
}

fn push_init_state(webview: &wry::WebView, ctx: &AppCtx) {
    let status = config::asi_status(&ctx.state.mods_dir);
    let log_text = config::read_log(&ctx.state.mods_dir);
    let snap = ctx.player.snapshot();
    emit_js(
        webview,
        "init",
        json!({
            "state": ctx.state,
            "config": ctx.toml,
            "status": status,
            "tracks": ctx.tracks,
            "player": snap,
            "log": log_text,
            "version": env!("CARGO_PKG_VERSION"),
        }),
    );
}

fn same_path(a: &std::path::Path, b: &std::path::Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy()),
    }
}

fn find_source_asi() -> Option<std::path::PathBuf> {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|p| p.join("freedom.asi")));
    if let Some(s) = sibling.filter(|p| p.is_file()) {
        return Some(s);
    }
    rfd::FileDialog::new()
        .set_title("Select freedom.asi to install")
        .add_filter("ASI Plugin", &["asi", "dll"])
        .pick_file()
}

fn install_local_asi(mods_dir: &str) -> Result<String, String> {
    let src = find_source_asi().ok_or_else(|| "Install cancelled.".to_string())?;
    let emulators = config::detect_emulators();

    // Collect all detected emulator mods folders, plus any custom manually selected folder.
    let mut targets: Vec<(String, std::path::PathBuf)> = emulators
        .iter()
        .map(|e| (e.name.clone(), std::path::PathBuf::from(&e.mods_dir)))
        .collect();
    if !mods_dir.trim().is_empty() {
        let custom = std::path::PathBuf::from(mods_dir);
        if !targets.iter().any(|(_, p)| same_path(p, &custom)) {
            targets.push(("Selected folder".into(), custom));
        }
    }
    if targets.is_empty() {
        return Err("No supported emulator detected. Choose a mods folder in Setup & Logs.".into());
    }

    let mut installed_names = Vec::new();
    let mut skipped_names = Vec::new();
    let mut errors = Vec::new();

    for (name, dir) in targets {
        if !dir.is_dir() {
            if let Err(e) = std::fs::create_dir_all(&dir) {
                errors.push(format!("{name}: {e}"));
                continue;
            }
        }
        // Ensure a default freedom.toml exists alongside freedom.asi on fresh setups.
        if !dir.join("freedom.toml").is_file() {
            let _ = config::save_toml(&dir.to_string_lossy(), &FreedomToml::default());
        }
        let dst = dir.join("freedom.asi");
        if same_path(&src, &dst) {
            skipped_names.push(name);
            continue;
        }
        match std::fs::copy(&src, &dst) {
            Ok(_) => installed_names.push(name),
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }

    if !installed_names.is_empty() {
        let mut msg = format!("Installed freedom.asi to {}", installed_names.join(", "));
        if !errors.is_empty() {
            msg.push_str(&format!(" ({} failed)", errors.len()));
        }
        Ok(msg)
    } else if !skipped_names.is_empty() && errors.is_empty() {
        Ok("freedom.asi is already installed at the target location.".into())
    } else {
        Err(format!("Install failed: {}", errors.join(" | ")))
    }
}

fn run_headless_player(state: LauncherState, tracks: Vec<TrackInfo>) {
    let player = PlayerHandle::start(state.volume, state.shuffle, state.repeat);
    player.send(PlayerCmd::SetTracks(tracks.clone()));
    if !tracks.is_empty() {
        player.send(PlayerCmd::PlayIndex(0));
    }
    let mut smtc = SmtcBridge::new(std::ptr::null_mut(), player.clone());
    loop {
        std::thread::sleep(Duration::from_millis(400));
        let snap = player.snapshot();
        smtc.update(&snap);
    }
}

fn main() {
    update::cleanup_old_files();
    let state = config::load_state();
    let tracks = audio::build_library(&state.music_dir, &state.music_files);

    // Low-RAM standalone local audio mode (no window, no WebView2).
    if std::env::args().any(|a| a == "--headless-player") {
        run_headless_player(state, tracks);
        return;
    }

    // Store WebView2 cache/profile under %APPDATA%\FreedomLauncher\WebView2 (out of OneDrive / mods folder).
    let webview_dir = config::app_data_dir().join("WebView2");
    let _ = std::fs::create_dir_all(&webview_dir);
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &webview_dir);
    }

    let toml = if !state.mods_dir.is_empty() {
        config::load_toml(&state.mods_dir)
    } else {
        FreedomToml::default()
    };

    let player = PlayerHandle::start(state.volume, state.shuffle, state.repeat);
    player.send(PlayerCmd::SetTracks(tracks.clone()));

    let ctx = Arc::new(Mutex::new(AppCtx {
        state,
        toml,
        tracks,
        player: player.clone(),
    }));

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let mut win_builder = WindowBuilder::new()
        .with_title("Freedom Launcher")
        .with_decorations(false)
        .with_inner_size(LogicalSize::new(1180.0, 760.0))
        .with_min_inner_size(LogicalSize::new(960.0, 640.0))
        .with_resizable(true);
    if let Some(icon) = load_window_icon() {
        win_builder = win_builder.with_window_icon(Some(icon));
    }
    let window = win_builder.build(&event_loop).expect("Failed to create window");

    #[cfg(target_os = "windows")]
    let mut smtc = SmtcBridge::new(window.hwnd() as *mut core::ffi::c_void, player.clone());
    #[cfg(not(target_os = "windows"))]
    let mut smtc = SmtcBridge::new(std::ptr::null_mut(), player.clone());

    let logo_url = default_logo_data_url();
    let html = INDEX_HTML.replace("__FREEDOM_LOGO__", &logo_url);

    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new()
        .with_html(html)
        .with_devtools(cfg!(debug_assertions))
        .with_ipc_handler(move |req| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(req.body().to_string()));
        })
        .build(&window)
        .expect("Failed to initialize WebView2");

    // 4 Hz heartbeat for smooth progress bar & SMTC updates
    let tick_proxy = proxy.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(250));
        if tick_proxy.send_event(UserEvent::Tick).is_err() {
            break;
        }
    });

    let mut init_sent = false;
    let mut startup_update_checked = false;
    let mut last_snap_key = String::new();
    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UserEvent::Event { name, payload }) => {
                emit_js(&webview, &name, payload);
            }
            Event::UserEvent(UserEvent::Tick) => {
                if !init_sent {
                    if let Ok(g) = ctx.lock() {
                        push_init_state(&webview, &g);
                        init_sent = true;
                    }
                }
                let snap = player.snapshot();
                let key = format!(
                    "{}|{:?}|{}|{}|{:.2}|{}|{}",
                    snap.status,
                    snap.current_index,
                    snap.position_ms / 500,
                    snap.track_count,
                    snap.volume,
                    snap.shuffle,
                    snap.repeat
                );
                if snap.status == "playing" || key != last_snap_key {
                    last_snap_key = key;
                    smtc.update(&snap);
                    emit_js(&webview, "player", json!(snap));
                }
            }
            Event::UserEvent(UserEvent::Ipc(raw)) => {
                let Ok(cmd) = serde_json::from_str::<IpcCmd>(&raw) else {
                    return;
                };
                match cmd {
                    IpcCmd::Init => {
                        let (sha, include_pre) = if let Ok(g) = ctx.lock() {
                            push_init_state(&webview, &g);
                            init_sent = true;
                            let st = config::asi_status(&g.state.mods_dir);
                            (st.sha256, g.toml.auto_update_rc != "off")
                        } else {
                            (String::new(), false)
                        };
                        if !startup_update_checked {
                            startup_update_checked = true;
                            let p = proxy.clone();
                            std::thread::spawn(move || {
                                let res = update::check_updates(include_pre);
                                let _ = p.send_event(UserEvent::Event {
                                    name: "update".into(),
                                    payload: json!(res),
                                });
                                let asi_res = update::check_asi_update(&sha, include_pre);
                                let _ = p.send_event(UserEvent::Event {
                                    name: "asi_update".into(),
                                    payload: json!(asi_res),
                                });
                            });
                        }
                    }
                    IpcCmd::WinMinimize => window.set_minimized(true),
                    IpcCmd::WinMaximize => window.set_maximized(!window.is_maximized()),
                    IpcCmd::WinClose => {
                        player.send(PlayerCmd::Stop);
                        *control_flow = ControlFlow::Exit;
                    }
                    IpcCmd::WinDrag => {
                        let _ = window.drag_window();
                    }
                    IpcCmd::PickModsDir => {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_title("Select your emulator's mods folder")
                            .pick_folder()
                        {
                            let path = dir.to_string_lossy().to_string();
                            if let Ok(mut g) = ctx.lock() {
                                g.state.mods_dir = path.clone();
                                g.toml = config::load_toml(&path);
                                let _ = config::save_state(&g.state);
                                push_init_state(&webview, &g);
                                emit_js(&webview, "toast", json!({ "kind": "ok", "msg": "Mods folder updated" }));
                            }
                        }
                    }
                    IpcCmd::PickMusicDir => {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_title("Select your songs folder")
                            .pick_folder()
                        {
                            let path = dir.to_string_lossy().to_string();
                            if let Ok(mut g) = ctx.lock() {
                                g.state.music_dir = path;
                                let scanned = audio::build_library(&g.state.music_dir, &g.state.music_files);
                                let count = scanned.len();
                                g.tracks = scanned.clone();
                                g.player.send(PlayerCmd::SetTracks(scanned));
                                let _ = config::save_state(&g.state);
                                push_init_state(&webview, &g);
                                emit_js(&webview, "toast", json!({ "kind": "ok", "msg": format!("Loaded {count} track(s)") }));
                            }
                        }
                    }
                    IpcCmd::PickMusicFiles => {
                        if let Some(files) = rfd::FileDialog::new()
                            .set_title("Select audio file(s) to add")
                            .add_filter("Audio Files", &["mp3", "flac", "wav", "m4a", "aac", "ogg"])
                            .pick_files()
                        {
                            if let Ok(mut g) = ctx.lock() {
                                let mut added = 0usize;
                                for f in files {
                                    let path = f.to_string_lossy().to_string();
                                    let already = g.state.music_files.iter().any(|p| p.eq_ignore_ascii_case(&path));
                                    if !already && audio::is_supported_audio(&f) {
                                        g.state.music_files.push(path);
                                        added += 1;
                                    }
                                }
                                let scanned = audio::build_library(&g.state.music_dir, &g.state.music_files);
                                g.tracks = scanned.clone();
                                g.player.send(PlayerCmd::SetTracks(scanned));
                                let _ = config::save_state(&g.state);
                                push_init_state(&webview, &g);
                                let msg = if added > 0 {
                                    format!("Added {added} audio file(s)")
                                } else {
                                    "Selected file(s) already in library".to_string()
                                };
                                emit_js(&webview, "toast", json!({ "kind": "ok", "msg": msg }));
                            }
                        }
                    }
                    IpcCmd::RescanMusic => {
                        if let Ok(mut g) = ctx.lock() {
                            let scanned = audio::build_library(&g.state.music_dir, &g.state.music_files);
                            let count = scanned.len();
                            g.tracks = scanned.clone();
                            g.player.send(PlayerCmd::SetTracks(scanned));
                            emit_js(&webview, "tracks", json!(g.tracks));
                            emit_js(&webview, "toast", json!({ "kind": "ok", "msg": format!("Rescanned: {count} track(s)") }));
                        }
                    }
                    IpcCmd::PickIconImage => {
                        let mods_dir = ctx.lock().map(|g| g.state.mods_dir.clone()).unwrap_or_default();
                        if let Some(file) = rfd::FileDialog::new()
                            .set_title("Choose custom station icon")
                            .add_filter("Images", &["png", "jpg", "jpeg", "bmp"])
                            .pick_file()
                        {
                            match config::set_custom_icon(&mods_dir, &file.to_string_lossy()) {
                                Ok(name) => {
                                    if let Ok(g) = ctx.lock() {
                                        emit_js(&webview, "status", json!(config::asi_status(&g.state.mods_dir)));
                                    }
                                    emit_js(&webview, "toast", json!({ "kind": "ok", "msg": format!("Custom icon saved as {name}") }));
                                }
                                Err(e) => emit_js(&webview, "toast", json!({ "kind": "err", "msg": e })),
                            }
                        }
                    }
                    IpcCmd::ResetIconImage => {
                        if let Ok(g) = ctx.lock() {
                            config::clear_custom_icons(&g.state.mods_dir);
                            emit_js(&webview, "status", json!(config::asi_status(&g.state.mods_dir)));
                            emit_js(&webview, "toast", json!({ "kind": "ok", "msg": "Reset to Freedom eagle emblem" }));
                        }
                    }
                    IpcCmd::PickEmulatorExe => {
                        if let Some(file) = rfd::FileDialog::new()
                            .set_title("Select emulator / launcher executable")
                            .add_filter("Executable", &["exe"])
                            .pick_file()
                        {
                            if let Ok(mut g) = ctx.lock() {
                                g.state.emulator_exe = file.to_string_lossy().to_string();
                                let _ = config::save_state(&g.state);
                                emit_js(&webview, "state", json!(g.state));
                                emit_js(&webview, "toast", json!({ "kind": "ok", "msg": "Emulator path saved" }));
                            }
                        }
                    }
                    IpcCmd::SaveConfig { config: new_cfg } => {
                        if let Ok(mut g) = ctx.lock() {
                            match config::save_toml(&g.state.mods_dir, &new_cfg) {
                                Ok(()) => {
                                    g.toml = new_cfg.clone();
                                    emit_js(&webview, "config", json!(g.toml));
                                    emit_js(&webview, "toast", json!({ "kind": "ok", "msg": "Saved freedom.toml (restart emulator to apply)" }));
                                }
                                Err(e) => emit_js(&webview, "toast", json!({ "kind": "err", "msg": e })),
                            }
                        }
                    }
                    IpcCmd::SetPlayerMode { mode, exe } => {
                        if let Ok(mut g) = ctx.lock() {
                            g.toml.player = mode.clone();
                            g.toml.player_exe = exe.unwrap_or_default();
                            match config::save_toml(&g.state.mods_dir, &g.toml) {
                                Ok(()) => {
                                    let label = match mode.as_str() {
                                        "freedom" => "Your Own Songs (Built-in Player)",
                                        "melo" => "Melo Desktop",
                                        "spotify" => "Spotify Desktop",
                                        "applemusic" | "apple" | "apple music" => "Apple Music",
                                        "any" => "Background Player (Legacy)",
                                        other => other,
                                    };
                                    emit_js(&webview, "config", json!(g.toml));
                                    emit_js(&webview, "toast", json!({ "kind": "ok", "msg": format!("Radio source set to {label}") }));
                                }
                                Err(e) => emit_js(&webview, "toast", json!({ "kind": "err", "msg": e })),
                            }
                        }
                    }
                    IpcCmd::InstallLocalAsi => {
                        let mut mods_dir = ctx.lock().map(|g| g.state.mods_dir.clone()).unwrap_or_default();
                        match install_local_asi(&mods_dir) {
                            Ok(msg) => {
                                // If state pointed at the launcher folder or was empty, switch to the first detected emulator.
                                let emus = config::detect_emulators();
                                if let Some(first) = emus.first() {
                                    if mods_dir.is_empty() || !emus.iter().any(|e| e.mods_dir.eq_ignore_ascii_case(&mods_dir)) {
                                        mods_dir = first.mods_dir.clone();
                                        if let Ok(mut g) = ctx.lock() {
                                            g.state.mods_dir = mods_dir.clone();
                                            let _ = config::save_state(&g.state);
                                        }
                                    }
                                }
                                emit_js(&webview, "status", json!(config::asi_status(&mods_dir)));
                                emit_js(&webview, "toast", json!({ "kind": "ok", "msg": msg }));
                            }
                            Err(e) => emit_js(&webview, "toast", json!({ "kind": "err", "msg": e })),
                        }
                    }
                    IpcCmd::LaunchEmulator => {
                        let exe = ctx.lock().map(|g| g.state.emulator_exe.clone()).unwrap_or_default();
                        if exe.is_empty() || !std::path::Path::new(&exe).is_file() {
                            emit_js(&webview, "toast", json!({ "kind": "err", "msg": "Pick your emulator launcher in Setup & Logs first" }));
                        } else {
                            let parent = std::path::Path::new(&exe).parent().unwrap_or_else(|| std::path::Path::new("."));
                            match Command::new(&exe).current_dir(parent).spawn() {
                                Ok(_) => emit_js(&webview, "toast", json!({ "kind": "ok", "msg": "Launching emulator..." })),
                                Err(e) => emit_js(&webview, "toast", json!({ "kind": "err", "msg": format!("Launch failed: {e}") })),
                            }
                        }
                    }
                    IpcCmd::LaunchMelo => {
                        match config::detect_melo_exe() {
                            Some(p) => {
                                let _ = Command::new(p).spawn();
                                emit_js(&webview, "toast", json!({ "kind": "ok", "msg": "Starting Melo Desktop..." }));
                            }
                            None => emit_js(&webview, "toast", json!({ "kind": "err", "msg": "Melo Desktop not found. Download from aarush-io/melo-desktop." })),
                        }
                    }
                    IpcCmd::OpenModsDir => {
                        let d = ctx.lock().map(|g| g.state.mods_dir.clone()).unwrap_or_default();
                        if !d.is_empty() {
                            let _ = Command::new("explorer").arg(d).spawn();
                        }
                    }
                    IpcCmd::OpenMusicDir => {
                        let d = ctx.lock().map(|g| g.state.music_dir.clone()).unwrap_or_default();
                        if !d.is_empty() {
                            let _ = Command::new("explorer").arg(d).spawn();
                        }
                    }
                    IpcCmd::RefreshLog => {
                        let d = ctx.lock().map(|g| g.state.mods_dir.clone()).unwrap_or_default();
                        emit_js(&webview, "log", json!(config::read_log(&d)));
                    }
                    IpcCmd::ClearLog => {
                        let d = ctx.lock().map(|g| g.state.mods_dir.clone()).unwrap_or_default();
                        let _ = config::clear_log(&d);
                        emit_js(&webview, "log", json!(config::read_log(&d)));
                        emit_js(&webview, "toast", json!({ "kind": "ok", "msg": "Log cleared" }));
                    }
                    IpcCmd::PlayerPlayIndex { index } => player.send(PlayerCmd::PlayIndex(index)),
                    IpcCmd::PlayerToggle => player.send(PlayerCmd::Toggle),
                    IpcCmd::PlayerPlay => player.send(PlayerCmd::Play),
                    IpcCmd::PlayerPause => player.send(PlayerCmd::Pause),
                    IpcCmd::PlayerNext => player.send(PlayerCmd::Next),
                    IpcCmd::PlayerPrev => player.send(PlayerCmd::Prev),
                    IpcCmd::PlayerSeek { ms } => player.send(PlayerCmd::SeekMs(ms)),
                    IpcCmd::PlayerVolume { volume } => {
                        player.send(PlayerCmd::SetVolume(volume));
                        if let Ok(mut g) = ctx.lock() {
                            g.state.volume = volume;
                            let _ = config::save_state(&g.state);
                        }
                    }
                    IpcCmd::PlayerShuffle { on } => {
                        player.send(PlayerCmd::SetShuffle(on));
                        if let Ok(mut g) = ctx.lock() {
                            g.state.shuffle = on;
                            let _ = config::save_state(&g.state);
                        }
                    }
                    IpcCmd::PlayerRepeat { mode } => {
                        player.send(PlayerCmd::SetRepeat(mode));
                        if let Ok(mut g) = ctx.lock() {
                            g.state.repeat = mode;
                            let _ = config::save_state(&g.state);
                        }
                    }
                    IpcCmd::InstallAsiUpdate { include_prerelease } => {
                        let (mods_dir, targets) = if let Ok(g) = ctx.lock() {
                            let emus = config::detect_emulators();
                            let mut dirs: Vec<std::path::PathBuf> = emus
                                .iter()
                                .map(|e| std::path::PathBuf::from(&e.mods_dir))
                                .collect();
                            if dirs.is_empty() && !g.state.mods_dir.trim().is_empty() {
                                dirs.push(std::path::PathBuf::from(&g.state.mods_dir));
                            }
                            (g.state.mods_dir.clone(), dirs)
                        } else {
                            (String::new(), Vec::new())
                        };
                        emit_js(
                            &webview,
                            "asi_update",
                            json!({
                                "state": "downloading",
                                "message": "Downloading and verifying freedom.asi..."
                            }),
                        );
                        let p = proxy.clone();
                        std::thread::spawn(move || {
                            let res = update::install_asi_update(&targets, include_prerelease);
                            let _ = p.send_event(UserEvent::Event {
                                name: "asi_update".into(),
                                payload: json!(res),
                            });
                            let st = config::asi_status(&mods_dir);
                            let _ = p.send_event(UserEvent::Event {
                                name: "status".into(),
                                payload: json!(st),
                            });
                        });
                    }
                    IpcCmd::CheckUpdates { include_prerelease } => {
                        let installed_sha = ctx
                            .lock()
                            .map(|g| config::asi_status(&g.state.mods_dir).sha256)
                            .unwrap_or_default();
                        emit_js(
                            &webview,
                            "update",
                            json!({
                                "state": "checking",
                                "current_version": update::VERSION,
                                "include_prerelease": include_prerelease,
                                "message": "Checking GitHub Releases..."
                            }),
                        );
                        let p = proxy.clone();
                        std::thread::spawn(move || {
                            let res = update::check_updates(include_prerelease);
                            let _ = p.send_event(UserEvent::Event {
                                name: "update".into(),
                                payload: json!(res),
                            });
                            let asi_res = update::check_asi_update(&installed_sha, include_prerelease);
                            let _ = p.send_event(UserEvent::Event {
                                name: "asi_update".into(),
                                payload: json!(asi_res),
                            });
                        });
                    }
                    IpcCmd::InstallUpdate { include_prerelease } => {
                        emit_js(
                            &webview,
                            "update",
                            json!({
                                "state": "downloading",
                                "current_version": update::VERSION,
                                "include_prerelease": include_prerelease,
                                "message": "Downloading and verifying SHA-256..."
                            }),
                        );
                        let p = proxy.clone();
                        std::thread::spawn(move || {
                            let res = update::install_update(include_prerelease);
                            let _ = p.send_event(UserEvent::Event {
                                name: "update".into(),
                                payload: json!(res),
                            });
                        });
                    }
                    IpcCmd::SwitchToHeadlessPlayer => {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = Command::new(exe).arg("--headless-player").spawn();
                        }
                        player.send(PlayerCmd::Stop);
                        *control_flow = ControlFlow::Exit;
                    }
                    IpcCmd::CompleteOnboarding => {
                        if let Ok(mut g) = ctx.lock() {
                            g.state.onboarding_done = true;
                            let _ = config::save_state(&g.state);
                            emit_js(&webview, "state", json!(g.state));
                        }
                    }
                    IpcCmd::ResetOnboarding => {
                        if let Ok(mut g) = ctx.lock() {
                            g.state.onboarding_done = false;
                            let _ = config::save_state(&g.state);
                            emit_js(&webview, "state", json!(g.state));
                        }
                    }
                    IpcCmd::RestartLauncher => {
                        if let Ok(exe) = std::env::current_exe() {
                            let _ = Command::new(exe).spawn();
                        }
                        player.send(PlayerCmd::Stop);
                        *control_flow = ControlFlow::Exit;
                    }
                    IpcCmd::OpenUrl { url } => {
                        if url.starts_with("https://") {
                            let _ = Command::new("cmd").args(["/C", "start", "", &url]).spawn();
                        }
                    }
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                player.send(PlayerCmd::Stop);
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}
