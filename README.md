<h1 align="center">
  <br>
  <a href="https://github.com/commitsfelonies/Freedom"><img src="logo.png" alt="Freedom — ML Radio Station" width="240"></a>
  <br>
  Freedom
  <br>
</h1>

<h4 align="center">Your <a href="https://github.com/aarush-io/melo-desktop">Melo</a> desktop player as a real station on GTA VI's radio wheel, played through the game's own audio</h4>

<p align="center">
  <a href="#features">Features</a> •
  <a href="#requirements">Requirements</a> •
  <a href="#getting-melo">Getting Melo</a> •
  <a href="#install">Install</a> •
  <a href="#configuration">Configuration</a> •
  <a href="#how-it-works">How It Works</a> •
  <a href="#building-from-source">Building From Source</a> •
  <a href="#credits">Credits</a> •
  <a href="#license">License</a>
</p>

## Features

* **A custom station on the wheel** — **Freedom**, with its own eagle emblem icon, sitting right alongside the game's radio stations.
* **Played through the game's own audio engine** — Captures Melo's audio via Windows WASAPI process loopback and feeds it directly into the game's wave player, complete with car acoustics, distance attenuation, and the game's radio volume.
* **Loudness matched** — Compensates for each carrier track's headroom and uses live ITU-R BS.1770 loudness metering so tracks stay balanced with in-game stations.
* **Follows the radio** — Tune to **Freedom** in a car (or a world radio with `world_radios = true`) and Melo starts playing; tune away or switch the radio off and it pauses (or continues unheard with `continuous_playback = true`).
* **Live song info on the wheel** — Reads track title and artist directly from Windows media controls (SMTC) published by Melo.
* **Album art (optional)** — Set `album_art = true` in `freedom.toml` to swap the station icon with the current track's cover art.
* **Beat-synced in-car dancing** — Measures the real tempo of Melo's audio and drives the game's beat clock.
* **Controller skip** — Hold d-pad left (radio wheel) and press B / X (Circle / Square on PlayStation controllers) to skip tracks while tuned to **Freedom**.
* **Single file** — `freedom.asi`, loaded from your runtime's `mods` folder or an `.asi` loader.
* **Self-updating** — Checks GitHub Releases for newer versions and verifies SHA-256 digests before swapping in the update on next launch.
* **No proprietary music APIs** — Communicates strictly through standard Windows SMTC and WASAPI APIs; contains no game files, copyrighted music, or DRM bypasses.

## Requirements

* **GTA VI**, Xbox Series build **1.0.2.1**, running on PC under a runtime that loads `.asi` mods (from its own `mods` folder or via an `.asi` loader such as VISE or ViceASI). On any other build, the DLL detects the mismatch, logs it, and leaves the game untouched.
* **[Melo for Desktop](https://github.com/aarush-io/melo-desktop)** running in the background on Windows (**shared audio mode** — disable bit-perfect / WASAPI exclusive mode while using Freedom, since exclusive mode bypasses Windows process loopback and volume control).
* **Windows 11** (Windows 10 is untested; per-process WASAPI loopback requires Windows 10 build 20348+ / Windows 11).

## Getting Melo

**Freedom does not bundle or redistribute Melo.** Download or build **Melo for Desktop** directly from the original developer's official repository:

* **Official Melo Desktop repo:** [github.com/aarush-io/melo-desktop](https://github.com/aarush-io/melo-desktop) (by **Aarush** — GPL-3.0)

Make sure Melo is running with OS media controls active (enabled by default in Melo via `souvlaki`).

## Install

1. Download `freedom.zip` from [Releases](../../releases) (or the `freedom-windows-x64` artifact from [Actions](../../actions)) and verify its SHA-256 against `SHA256SUMS.txt`.
2. Close GTA VI.
3. Place `freedom.asi` into your runtime's `mods` folder (or your `.asi` loader's `plugins\` / `scripts\` folder).
4. Open **Melo** in the background (with shared audio mode enabled).
5. Launch GTA VI, get into a vehicle, open the radio wheel, and tune to **Freedom**.

> **Closing the game:** Close the game window normally (X button or Alt+F4) so Freedom restores Melo's desktop volume immediately. After a crash or forced kill, Melo may stay turned down until the next game start — simply raise it back up in Windows' Volume Mixer.

## Configuration

Optional settings live in `freedom.toml` next to `freedom.asi`:

```toml
# Show the playing track's album cover in place of the Freedom eagle icon
album_art = false

# Pause Melo automatically if it was already playing when the game world loads
pause_on_start = true

# Keep Melo playing silently when tuned away (like a live radio station)
continuous_playback = false

# Also play Melo when a nearby world radio (e.g., apartment radio) is tuned to Freedom
world_radios = false

# Enable D-pad Left + B/X (Circle/Square) track skipping
controller_skip = true

# Output gain adjustment in dB
volume_db = 0.0

# Live loudness normalization
normalize_local_files = true
local_files_lufs = -14.0

# Self-update modes: on | ask | off
auto_update = on
auto_update_rc = off
```

Next to `freedom.asi`, Freedom writes runtime files including `freedom.log`, `freedom_state.json`, `freedom_melo_volume.txt`, `freedom_devices.txt`, `freedom_loudness.txt`, and `freedom_update.txt`.

## How It Works

* **Station registration** — Clones an existing wheel station into a dedicated page with its own unique hash (`freedom_station`), name key (`freedom_station_name`), and icon key so it never conflicts with other custom radio mods.
* **Audio routing** — Hooks the game's wave player and replaces the carrier song's freshly decoded 256-sample mixer blocks with audio captured from `melo.exe` / `melo-desktop.exe` via WASAPI process loopback, while lowering Melo's own desktop output volume to -80 dB.
* **Metadata & controls** — Talks to Melo exclusively through Windows' `GlobalSystemMediaTransportControls` (SMTC) session API to read song title, artist, album, and cover art, and to send play/pause/skip commands.
* **Beat clock** — Runs an FFT-based onset detector and autocorrelation tempo tracker over Melo's captured audio so in-car animations match the track's real BPM.
* **Clean exit** — Watches window-close and console-close events to pause Melo and restore its original desktop volume before the runtime terminates the process.

## Building From Source

Requires Rust (MSVC toolchain) on Windows. `asi/rust-toolchain.toml` pins the compiler used in CI (`1.100.1`).

```powershell
cd asi
cargo build --release --locked
cargo test --release --locked
```

The built DLL lands at `asi/target/release/freedom.dll`. Rename it to `freedom.asi` for your loader. CI automatically builds, tests, smoke-tests DLL loading (`LoadLibraryW`), and packages artifacts on every push to `main` and every `v*` release tag.

## Credits

* **[Melo for Desktop](https://github.com/aarush-io/melo-desktop)** by **Aarush** (`aarush-io`) — The original open-source desktop music player (GPL-3.0) that Freedom integrates with via Windows media controls. Huge thanks to the creator and contributors of Melo!
* **[GTA-VI-Spotify-Radio](https://github.com/c4k3ss/GTA-VI-Spotify-Radio)** by **c4k3ss** — The original MIT-licensed GTA VI custom radio mod architecture, wave-player hook, beat detector, and icon renderer that Freedom is adapted from.
* **[VI-Patch](https://github.com/ZiZc3/VI-Patch)** — Original PS5 custom radio wave-player research credited by the upstream base mod.

## License

[MIT](LICENSE). Not affiliated with Rockstar Games, Take-Two Interactive, or the Melo project. Contains no game files, game code, copyrighted music, or proprietary streaming APIs.
