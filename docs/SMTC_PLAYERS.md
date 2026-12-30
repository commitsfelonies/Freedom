# Supported Players & Windows SMTC Rules

Freedom connects to external desktop players strictly through standard Windows OS APIs:
- **SMTC** (`GlobalSystemMediaTransportControls`) for track metadata, album artwork, play/pause, and skip commands.
- **WASAPI process loopback** + `ISimpleAudioVolume` for clean per-app audio capture and gain control.

No proprietary APIs, API keys, UI scraping, or DRM bypasses are used.

## Standalone Gameplay

When using **Melo Desktop**, **Spotify Desktop**, or **Apple Music**, `freedom.asi` runs completely standalone inside the emulator/port. You can close **Freedom Launcher** as soon as setup is done.

For local folders/files in **Your Own Songs**, you can click **Low-RAM Headless Mode** (or run `freedom-launcher.exe --headless-player`) to close the WebView2 UI while keeping playback and Windows SMTC active with minimal CPU and memory overhead.

## Player Notes

| Mode (`freedom.toml`) | Executable | Requirement / Edge Cases |
| --- | --- | --- |
| `player = "melo"` (default) | `melo.exe` / `melo-desktop.exe` | Keep Melo in **shared audio mode** (not WASAPI exclusive/bit-perfect mode, which bypasses loopback and volume control). Publishes full SMTC via `souvlaki`. |
| `player = "spotify"` | `spotify.exe` | Enable **Settings -> Display -> Show desktop overlay when using media keys** in Spotify Desktop so Windows SMTC stays active for play/pause/skip and track info. |
| `player = "applemusic"` | `applemusic.exe` | Microsoft Store app (`AppleInc.AppleMusicWin`). Publishes Windows SMTC automatically; brief thumbnail delays on track change are handled by Freedom's retry + public artwork fallback (`album_art = true`). |
| `player = "freedom"` | `freedom-launcher.exe` | Built-in `rodio` + `souvlaki` player for linked folders and added files. Works with full UI or `--headless-player` (no WebView2). |

## WebView2 Profile Location

Freedom Launcher stores WebView2 profile data in `%APPDATA%\FreedomLauncher\WebView2` rather than next to the executable (avoiding OneDrive sync churn and keeping your `mods` folder clean).
