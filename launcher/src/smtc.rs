//! Publishes the built-in music player to Windows SMTC (`GlobalSystemMediaTransportControls`)
//! so `freedom.asi` controls play/pause/resume/skip and displays live song title, artist & cover art!

use std::time::Duration;

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};

use crate::audio::{PlayerCmd, PlayerHandle, PlayerSnapshot};

pub struct SmtcBridge {
    controls: Option<MediaControls>,
    last_key: String,
    last_status: String,
}

impl SmtcBridge {
    pub fn new(hwnd: *mut core::ffi::c_void, player: PlayerHandle) -> Self {
        let config = PlatformConfig {
            display_name: "Freedom Launcher",
            dbus_name: "in.freedom.launcher",
            hwnd: Some(hwnd),
        };
        let mut controls = MediaControls::new(config).ok();
        if let Some(ref mut c) = controls {
            let p = player.clone();
            let _ = c.attach(move |event| match event {
                MediaControlEvent::Play => p.send(PlayerCmd::Play),
                MediaControlEvent::Pause => p.send(PlayerCmd::Pause),
                MediaControlEvent::Toggle => p.send(PlayerCmd::Toggle),
                MediaControlEvent::Next => p.send(PlayerCmd::Next),
                MediaControlEvent::Previous => p.send(PlayerCmd::Prev),
                MediaControlEvent::Stop => p.send(PlayerCmd::Pause),
                MediaControlEvent::Seek(dir) => {
                    let cur = p.snapshot().position_ms;
                    let target = match dir {
                        SeekDirection::Forward => cur.saturating_add(10_000),
                        SeekDirection::Backward => cur.saturating_sub(10_000),
                    };
                    p.send(PlayerCmd::SeekMs(target));
                }
                MediaControlEvent::SeekBy(dir, by) => {
                    let cur = p.snapshot().position_ms;
                    let delta = by.as_millis() as u64;
                    let target = match dir {
                        SeekDirection::Forward => cur.saturating_add(delta),
                        SeekDirection::Backward => cur.saturating_sub(delta),
                    };
                    p.send(PlayerCmd::SeekMs(target));
                }
                MediaControlEvent::SetPosition(MediaPosition(at)) => {
                    p.send(PlayerCmd::SeekMs(at.as_millis() as u64));
                }
                MediaControlEvent::SetVolume(v) => p.send(PlayerCmd::SetVolume(v as f32)),
                MediaControlEvent::SetShuffle(on) => p.send(PlayerCmd::SetShuffle(on)),
                _ => {}
            });
        }
        Self {
            controls,
            last_key: String::new(),
            last_status: String::new(),
        }
    }

    pub fn update(&mut self, snap: &PlayerSnapshot) {
        let Some(ref mut c) = self.controls else {
            return;
        };
        let key = format!(
            "{}|{}|{}|{:?}",
            snap.title, snap.artist, snap.album, snap.cover_file_path
        );
        if key != self.last_key {
            self.last_key = key;
            // On Windows, souvlaki strips `file://` directly, so avoid `file:///` triple-slash.
            let cover = snap.cover_file_path.as_ref().map(|p| format!("file://{p}"));
            let meta = if !snap.title.is_empty() {
                MediaMetadata {
                    title: Some(&snap.title),
                    artist: Some(&snap.artist),
                    album: if snap.album.is_empty() {
                        None
                    } else {
                        Some(&snap.album)
                    },
                    cover_url: cover.as_deref(),
                    duration: if snap.duration_ms > 0 {
                        Some(Duration::from_millis(snap.duration_ms))
                    } else {
                        None
                    },
                }
            } else {
                MediaMetadata::default()
            };
            let _ = c.set_metadata(meta);
        }

        let pb_key = format!("{}|{}", snap.status, snap.position_ms / 1000);
        if pb_key != self.last_status {
            self.last_status = pb_key;
            let progress = Some(MediaPosition(Duration::from_millis(snap.position_ms)));
            let pb = match snap.status.as_str() {
                "playing" => MediaPlayback::Playing { progress },
                "paused" => MediaPlayback::Paused { progress },
                _ => MediaPlayback::Stopped,
            };
            let _ = c.set_playback(pb);
        }
    }
}
