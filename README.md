<h1 align="center">
  <br>
  <a href="https://github.com/commitsfelonies/Freedom"><img src="logo.png" alt="Freedom — Custom Radio Station Mod" width="240"></a>
  <br>
  Freedom
  <br>
</h1>

<h4 align="center">Build your own custom in-game radio station for compatible emulators and ports — <b>any player, your own name &amp; icon, analog FM tune-in FX</b>, played through the game's own audio</h4>

<p align="center">
  <a href="#why-freedom">Why Freedom?</a> •
  <a href="#features">Features</a> •
  <a href="#requirements">Requirements</a> •
  <a href="#getting-melo">Getting Melo</a> •
  <a href="#install">Install</a> •
  <a href="#configuration">Configuration</a> •
  <a href="#how-it-works">How It Works</a> •
  <a href="#credits">Credits</a> •
  <a href="#license">License</a>
</p>

## Why Freedom?

Other radio mods lock you to **one** streaming app with **one** fixed name and **one** hardcoded logo. **Freedom** turns the radio slot into **your own station**:

| Feature | Single-app radio mods | **Freedom** |
| --- | --- | --- |
| Default music player | Locked to one proprietary app | **[Melo Desktop](https://github.com/aarush-io/melo-desktop)** (local FLAC/MP3, YouTube Music &amp; playlists, ad-free) |
| **Any Player mode** | No | **Yes** — `player = "any"` follows *any* Windows media app (VLC, foobar2000, Apple Music, YouTube Music, browser, etc.) |
| **Custom station name** | Hardcoded | Edit `station_name = "NIGHT DRIVE FM"` in `freedom.toml` (zero recompile) |
| **Custom logo** | Requires binary RGBA export | Just drop **`icon.png`** next to `freedom.asi` |
| **Analog FM tune-in FX** | Silent jump-in | Built-in procedural dial click + soft static swoosh when tuning onto the station |
| Proprietary music APIs | Sometimes / UI scraping | **None** — pure Windows SMTC + WASAPI loopback |

## Features

* **Your station, your brand** — Rename it via `station_name` and drop any `icon.png` / `icon.jpg` / `icon.bmp` next to `freedom.asi` (defaults to the **Freedom** eagle emblem).
* **Melo + Any Player support** — Defaults to **Melo Desktop** (`melo.exe` / `melo-desktop.exe`), or switch to `player = "any"` (or any custom player name like `"vlc"` / `"foobar2000"`) with optional `player_exe` override.
* **Analog FM tune-in FX** — Synthesizes a subtle dial click and soft band-limited FM static swoosh (~220 ms) right into the audio stream when you tune onto the station (zero external sound files; adjustable with `tuning_static` / `tuning_static_db`).
* **Real in-game audio** — Captures your player's audio via Windows WASAPI process loopback and injects it into the wave player with full in-game acoustics, distance attenuation, and radio volume.
* **Loudness matched** — Compensates for carrier track headroom and runs live ITU-R BS.1770 loudness metering.
* **Follows the radio** — Tune in and playback starts; turn the radio off or switch stations and playback pauses immediately, resuming from the exact spot (keeps grace bridging only for brief wave-player hiccups while the radio stays on; override with `continuous_playback = true`).
* **Live song info &amp; cover art** — Shows live title/artist from Windows SMTC, and optionally swaps the icon for the current track's album cover (`album_art = true`).
* **Beat-synced animations** — Measures real tempo via FFT onset detection to drive the in-game beat clock.
* **Controller skip** — Hold d-pad left (radio wheel) and press B / X (Circle / Square on PlayStation controllers) to skip tracks.
* **Single file + self-updating** — One `freedom.asi` file with SHA-256-verified GitHub Release updates.

## Freedom Launcher (Unstable Preview)

An optional Windows companion app (`freedom-launcher.exe`) built with Rust + WebView2 (`tao` / `wry`) is included in the repository under `launcher/` (currently an **unstable preview** while open issues are worked through):

* **Built-in local music player (*Your Own Songs*)** — Link any folder of `.mp3`, `.flac`, `.wav`, `.m4a`, `.aac`, or `.ogg` files and play them directly via `rodio`, `lofty` metadata/art extraction, and `souvlaki` Windows SMTC integration (`player = "freedom"`, `player_exe = "freedom-launcher.exe"`).
* **Multi-runtime auto-detection & install** — Detects `mods\` folders for **Suspect** (including `home.txt` & legacy `VIctorySuspect`), **Larp More Better**, **VODKA Continued**, **Darner**, and **VIctory**, installing `freedom.asi` to all detected runtimes in one click (with self-copy protection).
* **Station Brand & Settings UI** — Edit `freedom.toml`, pick a custom `icon.png` / `icon.jpg` / `icon.bmp`, preview the procedural FM tune-in FX via Web Audio, and inspect live `freedom.log` output.

## Requirements

* A compatible **emulator or port** running target build **1.0.2.1** on PC that loads `.asi` mods (from its own `mods` folder or via an `.asi` loader). On any other build, the DLL detects the mismatch, logs it, and leaves the process untouched.
* **Windows 11** (Windows 10 is untested; per-process WASAPI loopback requires Windows 10 build 20348+ / Windows 11).
* **[Melo for Desktop](https://github.com/aarush-io/melo-desktop)** (default) or any Windows media player that publishes Windows SMTC media controls — running in **shared audio mode** (disable exclusive / bit-perfect mode so Windows loopback and volume control work).

## Getting Melo

**Freedom does not bundle or redistribute Melo.** Download or build **Melo for Desktop** directly from the original developer's official repository:

* **Official Melo Desktop repo:** [github.com/aarush-io/melo-desktop](https://github.com/aarush-io/melo-desktop) (by **Aarush** — GPL-3.0)

## Install

1. Download `freedom.zip` from [Releases](../../releases) (or the `freedom-windows-x64` artifact from [Actions](../../actions)) and verify its SHA-256 against `SHA256SUMS.txt`.
2. Close your emulator or port.
3. Place `freedom.asi` into your emulator's `mods` folder (or your `.asi` loader's `plugins\` / `scripts\` folder).
4. Start **Melo** (or another player with `player = "any"`) in the background using **shared audio mode**.
5. Launch the emulator or port, get into a vehicle, open the radio wheel, and tune to **Freedom**.

> **Closing cleanly:** Close the window normally (X button or Alt+F4) so Freedom restores your player's desktop volume immediately. After a crash or forced kill, raise the player's slider in Windows' Volume Mixer (or restart the game).

## Configuration

Create an optional `freedom.toml` next to `freedom.asi`:

```toml
# Custom name displayed on the radio wheel (no recompile needed!)
station_name = "Freedom"

# Which player to link:
#   "melo" (default) — Melo Desktop (melo.exe / melo-desktop.exe)
#   "any"            — automatically follows the active Windows media session
#   "<name>"         — matches any app whose SMTC id / exe contains <name> (e.g. "vlc", "foobar2000")
player = "melo"

# Optional explicit executable override for audio capture & ducking (e.g. "vlc.exe, mpv.exe")
# player_exe = ""

# Procedural analog FM dial click + soft static swoosh when tuning onto the station
tuning_static = true
tuning_static_db = -18.0

# Show the playing track's album cover instead of the station icon
album_art = false

# Pause player automatically if already playing when the world loads
pause_on_start = true

# Keep playing silently when tuned away (like a live station)
continuous_playback = false

# Also play when a nearby world radio is tuned to Freedom
world_radios = false

# Enable D-pad Left + B/X (Circle/Square) track skipping
controller_skip = true

# Output gain adjustment in dB (-20 to +10)
volume_db = 0.0

# Live loudness normalization
normalize_local_files = true
local_files_lufs = -14.0

# Self-update modes: on | ask | off
auto_update = on
auto_update_rc = off
```

**Custom station logo:** Drop any square **`icon.png`** (or `icon.jpg` / `icon.bmp`) next to `freedom.asi` and restart — Freedom decodes and resizes it automatically to 256×256 RGBA on the radio wheel.

## How It Works

* **Station registration** — Clones an existing wheel station into a dedicated page with its own unique hash (`freedom_station`), name key (`freedom_station_name`), and icon key so it never conflicts with other custom radio mods.
* **Audio routing** — Hooks the wave player and replaces the carrier song's freshly decoded 256-sample mixer blocks with audio captured from the target player via WASAPI process loopback, mixing in the optional procedural FM tune-in FX and lowering the player's own desktop volume to -80 dB.
* **Metadata &amp; controls** — Communicates strictly through Windows' `GlobalSystemMediaTransportControls` (SMTC) session API to read title, artist, album, and cover art, and to send play/pause/skip commands.
* **Beat clock** — Runs an FFT-based onset detector and autocorrelation tempo tracker over the captured audio so in-game animations follow the real BPM.
* **Clean exit** — Watches window-close and console-close events to pause playback and restore desktop volume before the process exits.

## Building From Source

Requires Rust (MSVC toolchain) on Windows. `asi/rust-toolchain.toml` pins the compiler used in CI (`1.100.1`).

```powershell
cd asi
cargo build --release --locked
cargo test --release --locked
```

To build the companion launcher:

```powershell
cd launcher
cargo build --release
```

## Credits

* **[Melo for Desktop](https://github.com/aarush-io/melo-desktop)** by **Aarush** (`aarush-io`) — The original open-source desktop music player (GPL-3.0) that Freedom integrates with by default via Windows media controls. Huge thanks to the creator and contributors of Melo!
* **c4k3ss** — Author of the original MIT-licensed custom radio station mod architecture, wave-player hook, beat detector, and icon renderer that Freedom is adapted from.

## License

[MIT](LICENSE). Independent community project, not affiliated with any game publisher, emulator author, or the Melo project. Contains no proprietary game files, copyrighted music, or streaming API bypasses.
