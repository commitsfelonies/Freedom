//! The song's album cover as the wheel icon (`album_art = true` in freedom.toml; off by default). The media session
//! gives the active player's cover as a thumbnail stream; it is decoded, cropped to the middle square, scaled to
//! 256x256 RGBA and handed to icon.rs. When a player's thumbnail is missing or low-resolution (< 256 px), Freedom
//! falls back on a background thread to public non-proprietary album artwork lookup (iTunes Search API -> 600x600
//! cover) so covers stay crisp across Melo Desktop, Spotify Desktop, Apple Music, and local files.
//!
//! When `album_art = false`, the station always displays the Freedom logo (or the user's custom `icon.png`).
//!
//! Players can update the thumbnail a moment after the title, so each song's cover is read at once and then several
//! times in its first seconds (FETCH_AT). A read only decodes when the thumbnail's bytes differ from the last decoded
//! (a few ms otherwise); a read that gives the cover already shown changes nothing.
use crate::log;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapBounds, BitmapDecoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform,
    ColorManagementMode, ExifOrientationMode,
};
use windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties as Props;
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream, IRandomAccessStream};
use windows_core::Interface;

/// When a song's cover is read, after the song is seen. The last read decides "no cover".
const FETCH_AT: [Duration; 9] = [Duration::ZERO, Duration::from_millis(400), Duration::from_millis(800),
    Duration::from_millis(1200), Duration::from_millis(1600), Duration::from_millis(2000), Duration::from_millis(3000),
    Duration::from_millis(4500), Duration::from_secs(6)];
/// Thumbnails bigger than this are not decoded.
const MAX_STREAM: u64 = 16 << 20;
const MAX_REMOTE_JSON: usize = 256 << 10;
const MAX_REMOTE_IMG: usize = 4 << 20;
const MAX_SIDE: u32 = 8192;
const SIDE: u32 = crate::icon::W as u32;

pub struct Art {
    on: bool,
    key: String,
    started: Option<Instant>,
    next: usize,           // the next FETCH_AT entry for this song
    last_err: String,
    decoded: Option<(u64, u64)>, // the last decoded thumbnail: hash of its bytes, hash of its pixels
    hd_started: bool,      // whether a background high-res lookup has been launched for this song
    hd_shown: bool,        // whether crisp artwork (>= 256 px or remote HD) is already shown for this song
    hd_ready: Arc<AtomicBool>,
    hd_result: Arc<Mutex<Option<(String, Option<Vec<u8>>)>>>,
}

impl Art {
    pub fn new(on: bool) -> Self {
        if on { log("art: album_art = true: the wheel icon shows crisp album cover art"); }
        Art {
            on,
            key: String::new(),
            started: None,
            next: 0,
            last_err: String::new(),
            decoded: None,
            hd_started: false,
            hd_shown: false,
            hd_ready: Arc::new(AtomicBool::new(false)),
            hd_result: Arc::new(Mutex::new(None)),
        }
    }

    /// A read is due now (the link loop wakes up for it). Only in the song's read window or when a
    /// background high-res artwork lookup just completed.
    pub fn due(&self) -> bool {
        if !self.on { return false; }
        if self.hd_ready.load(Ordering::Acquire) { return true; }
        self.started.is_some_and(|s| self.next < FETCH_AT.len() && s.elapsed() >= FETCH_AT[self.next]
            && s.elapsed() < FETCH_AT[FETCH_AT.len() - 1] + Duration::from_secs(1))
    }

    /// Each link tick with the song's media properties (`key`: loud::key of the song).
    pub fn tick(&mut self, props: &Props, key: &str) {
        if !self.on { return; }
        if key != self.key {
            self.key = key.to_string();
            self.started = Some(Instant::now());
            self.next = 0;
            self.hd_started = false;
            self.hd_shown = false;
            self.decoded = None;
            if let Ok(mut g) = self.hd_result.lock() { *g = None; }
            self.hd_ready.store(false, Ordering::Release);
        }

        // Apply any finished background high-res artwork result immediately.
        if self.hd_ready.swap(false, Ordering::AcqRel) {
            let pending = self.hd_result.lock().ok().and_then(|mut g| g.take());
            if let Some((for_key, Some(px))) = pending {
                if for_key == self.key && px.len() == crate::icon::PIXELS {
                    let h = hash(&px);
                    self.hd_shown = true;
                    if crate::icon::art_target() != Some(h) {
                        crate::icon::show_art(Some((h, px)));
                        log("art: upgraded wheel cover to high-res lookup artwork");
                    }
                }
            }
        }

        let Some(start) = self.started else { return };
        if self.next >= FETCH_AT.len() || start.elapsed() < FETCH_AT[self.next] { return; }
        // skip reads that are already late (a stalled tick): one read now stands for them
        while self.next + 1 < FETCH_AT.len() && start.elapsed() >= FETCH_AT[self.next + 1] { self.next += 1; }
        let step = self.next;
        let last = step + 1 == FETCH_AT.len();
        self.next += 1;

        let none = |last: bool, hd_shown: bool| {
            if last && !hd_shown && crate::icon::art_target().is_some() {
                crate::icon::show_art(None);
            }
        };

        let mut need_hd = false;
        let r = thumbnail(props).and_then(|t| match t {
            None => Ok(None),
            Some((raw, stream)) => {
                // If we already upgraded to HD art for this song, do not overwrite with a blurry thumbnail.
                if self.hd_shown && self.decoded.is_some_and(|(r, _)| r == raw) {
                    return Ok(Some(None));
                }
                if self.decoded.is_some_and(|(r, p)| r == raw && crate::icon::art_target() == Some(p)) {
                    return Ok(Some(None));
                }
                Ok(decode_with_dims(&stream, true)?.map(|(px, w, h)| Some((raw, px, w, h))))
            }
        });
        match r {
            Ok(Some(Some((raw, px, w, h)))) => {
                let sharp = w.min(h) >= SIDE;
                let h_px = hash(&px);
                self.decoded = Some((raw, h_px));
                if sharp {
                    self.hd_shown = true;
                    if crate::icon::art_target() != Some(h_px) {
                        crate::icon::show_art(Some((h_px, px)));
                    }
                } else {
                    // Low-res thumbnail: show right away if nothing better is up, then fetch crisp HD art.
                    if !self.hd_shown && crate::icon::art_target() != Some(h_px) {
                        crate::icon::show_art(Some((h_px, px)));
                    }
                    need_hd = true;
                }
            }
            Ok(Some(None)) => {}
            Ok(None) => {
                // Give the player one brief tick to publish its thumbnail before doing a network lookup.
                if step >= 1 && !self.hd_shown { need_hd = true; }
                none(last, self.hd_shown);
            }
            Err(e) => {
                let s = format!("{e}");
                if s != self.last_err { log(&format!("art: cover not read: {s}")); self.last_err = s; }
                if step >= 1 && !self.hd_shown { need_hd = true; }
                none(last, self.hd_shown);
            }
        }

        if need_hd && !self.hd_started && !self.hd_shown {
            let title = props.Title().map(|s| s.to_string()).unwrap_or_default();
            let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
            if !title.trim().is_empty() {
                self.spawn_hd_lookup(self.key.clone(), title, artist);
            }
        }
    }

    fn spawn_hd_lookup(&mut self, for_key: String, title: String, artist: String) {
        self.hd_started = true;
        let ready = self.hd_ready.clone();
        let slot = self.hd_result.clone();
        let _ = std::thread::Builder::new().name("freedom hd art".into()).spawn(move || {
            let px = fetch_hd_cover(&title, &artist);
            if let Ok(mut g) = slot.lock() {
                *g = Some((for_key, px));
            }
            ready.store(true, Ordering::Release);
        });
    }
}

/// The session's thumbnail: a hash of its bytes and the stream (None: the song has no cover).
fn thumbnail(props: &Props) -> windows::core::Result<Option<(u64, IRandomAccessStream)>> {
    let Ok(thumb) = props.Thumbnail() else { return Ok(None) }; // no thumbnail: the call fails or gives null
    let stream = thumb.OpenReadAsync()?.join()?;
    let size = stream.Size()?;
    if size == 0 { return Ok(None); }
    if size > MAX_STREAM { return Err(windows::core::Error::new(windows::core::HRESULT(0x8007000Eu32 as i32), "thumbnail too big")); }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let n = reader.LoadAsync(size as u32)?.join()?;
    let mut bytes = vec![0u8; n as usize];
    reader.ReadBytes(&mut bytes)?;
    let _ = reader.DetachStream(); // the reader must not close the stream when it goes
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in &bytes { h = (h ^ b as u64).wrapping_mul(0x100000001b3); }
    Ok(Some((h, stream.cast()?)))
}

/// Decode the built-in station PNG on the calling thread, preserving its transparency.
/// The startup thread does not otherwise use COM; balance our initialization after all WinRT objects drop.
pub(crate) fn decode_icon(bytes: &[u8]) -> windows::core::Result<Option<Vec<u8>>> {
    decode_bytes(bytes, false)
}

/// Decode encoded image bytes (JPEG/PNG) into opaque 256x256 RGBA8 pixels on an MTA apartment.
fn decode_bytes(bytes: &[u8], opaque: bool) -> windows::core::Result<Option<Vec<u8>>> {
    use windows::Win32::System::Com::{CoIncrementMTAUsage, CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    // The process's MTA kept for good (the cookie is never given back). Where this thread's CoUninitialize below is the
    // MTA's last, COM tears it down while the decoder's own thread-pool work may still run: the unit test crashed so on
    // a PC without another COM user (#30). In the game other threads keep the MTA anyway.
    static KEEP_MTA: std::sync::Once = std::sync::Once::new();
    KEEP_MTA.call_once(|| unsafe { let _ = CoIncrementMTAUsage(); });
    let initialized = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if initialized == windows::Win32::Foundation::RPC_E_CHANGED_MODE {
        // A development caller may already be STA. Keep its apartment and decode on a fresh MTA worker instead.
        let failed = |message: String| windows::core::Error::new(windows::core::HRESULT(0x80004005u32 as i32), message);
        return std::thread::scope(|scope| {
            let worker = std::thread::Builder::new().name("icon decode".to_string())
                .spawn_scoped(scope, || decode_bytes(bytes, opaque)).map_err(|e| failed(format!("icon worker: {e}")))?;
            worker.join().map_err(|_| failed("icon worker panicked".to_string()))?
        });
    }
    initialized.ok()?;
    struct Apartment;
    impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }
    let _apartment = Apartment;
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.join()?;
    writer.DetachStream()?;
    decode(&stream.cast()?, opaque)
}

/// A picture as 256x256 RGBA8, row-major (None: no usable picture).
fn decode(stream: &IRandomAccessStream, opaque: bool) -> windows::core::Result<Option<Vec<u8>>> {
    Ok(decode_with_dims(stream, opaque)?.map(|(px, _, _)| px))
}

/// Decode a picture as 256x256 RGBA8 while returning the source image dimensions `(w, h)`.
fn decode_with_dims(stream: &IRandomAccessStream, opaque: bool) -> windows::core::Result<Option<(Vec<u8>, u32, u32)>> {
    stream.Seek(0)?;
    let dec = BitmapDecoder::CreateAsync(stream)?.join()?;
    let (w, h) = (dec.PixelWidth()?, dec.PixelHeight()?);
    // a strip (wider than 4:1) is no cover; its scaled size would also be huge
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w.max(h) > 4 * w.min(h) { return Ok(None); }
    let (sw, sh, x, y) = crop(w, h);
    let t = BitmapTransform::new()?;
    t.SetScaledWidth(sw)?;
    t.SetScaledHeight(sh)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    t.SetBounds(BitmapBounds { X: x, Y: y, Width: SIDE, Height: SIDE })?;
    let data = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Straight, &t,
                                                ExifOrientationMode::IgnoreExifOrientation, ColorManagementMode::DoNotColorManage)?
        .join()?.DetachPixelData()?;
    if data.len() != crate::icon::PIXELS { return Ok(None); }
    let mut px = data.to_vec();
    if opaque { for a in px.iter_mut().skip(3).step_by(4) { *a = 255; } } // album covers stay opaque
    Ok(Some((px, w, h)))
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
        }
    }
    out
}

fn parse_itunes_artwork_host_path(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let host_low = host.to_ascii_lowercase();
    if !host_low.ends_with(".mzstatic.com") {
        return None;
    }
    let upgraded = path.replace("100x100bb", "600x600bb");
    Some((host.to_string(), format!("/{upgraded}")))
}

/// Public non-proprietary album artwork lookup via iTunes Search API (no key or auth required).
fn fetch_hd_cover(title: &str, artist: &str) -> Option<Vec<u8>> {
    let term = if artist.trim().is_empty() {
        title.trim().to_string()
    } else {
        format!("{} {}", artist.trim(), title.trim())
    };
    let path = format!("/search?term={}&media=music&entity=song&limit=1", url_encode(&term));
    let json = unsafe { http_get_bytes("itunes.apple.com", &path, "application/json", MAX_REMOTE_JSON) }.ok()?;
    let v: serde_json::Value = serde_json::from_slice(&json).ok()?;
    let art_url = v["results"].as_array()?.first()?["artworkUrl100"].as_str()?;
    let (host, img_path) = parse_itunes_artwork_host_path(art_url)?;
    let img_bytes = unsafe { http_get_bytes(&host, &img_path, "image/*", MAX_REMOTE_IMG) }.ok()?;
    decode_bytes(&img_bytes, true).ok().flatten()
}

unsafe fn http_get_bytes(host: &str, path: &str, accept: &str, max: usize) -> Result<Vec<u8>, String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;
    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } }
    }
    let s = H(WinHttpOpen(&HSTRING::from("freedom-art/1.0"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                          PCWSTR::null(), PCWSTR::null(), 0));
    if s.0.is_null() { return Err("WinHttpOpen failed".into()); }
    let _ = WinHttpSetTimeouts(s.0, 4_000, 4_000, 5_000, 8_000);
    let c = H(WinHttpConnect(s.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0));
    if c.0.is_null() { return Err("WinHttpConnect failed".into()); }
    let r = H(WinHttpOpenRequest(c.0, &HSTRING::from("GET"), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(),
                                 std::ptr::null(), WINHTTP_FLAG_SECURE));
    if r.0.is_null() { return Err("WinHttpOpenRequest failed".into()); }
    let headers: Vec<u16> = format!("Accept: {accept}\r\n").encode_utf16().collect();
    WinHttpSendRequest(r.0, Some(&headers), None, 0, 0, 0).map_err(|e| e.to_string())?;
    WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(|e| e.to_string())?;
    let mut status: u32 = 0;
    let mut len = 4u32;
    WinHttpQueryHeaders(r.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
                        Some(&mut status as *mut u32 as *mut core::ffi::c_void), &mut len, std::ptr::null_mut())
        .map_err(|e| e.to_string())?;
    if status != 200 { return Err(format!("HTTP {status}")); }
    let mut out = Vec::new();
    let mut buf = vec![0u8; 32 << 10];
    loop {
        let mut n = 0u32;
        WinHttpReadData(r.0, buf.as_mut_ptr() as *mut core::ffi::c_void, buf.len() as u32, &mut n)
            .map_err(|e| e.to_string())?;
        if n == 0 { break; }
        out.extend_from_slice(&buf[..n as usize]);
        if out.len() > max { return Err("response too large".into()); }
    }
    Ok(out)
}

/// Scale (w, h) so the short side is SIDE, and the middle SIDE x SIDE square of that: (scaled w, scaled h, x, y).
fn crop(w: u32, h: u32) -> (u32, u32, u32, u32) {
    let short = w.min(h) as u64;
    let sw = ((w as u64 * SIDE as u64 + short / 2) / short).max(SIDE as u64) as u32;
    let sh = ((h as u64 * SIDE as u64 + short / 2) / short).max(SIDE as u64) as u32;
    (sw, sh, (sw - SIDE) / 2, (sh - SIDE) / 2)
}

fn hash(px: &[u8]) -> u64 {
    // FNV-1a over every 4th pixel: enough to tell covers apart
    let mut h: u64 = 0xcbf29ce484222325;
    for c in px.chunks_exact(16) { for &b in &c[..3] { h = (h ^ b as u64).wrapping_mul(0x100000001b3); } }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_icon_from_sta() {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap(); }
        struct Apartment;
        impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }
        let _apartment = Apartment;
        let pixels = decode_icon(include_bytes!("../../assets/icon.png")).unwrap().unwrap();
        assert_eq!(pixels.len(), crate::icon::PIXELS);
        // The helper must leave the caller's STA initialized, without changing its apartment.
        assert_eq!(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }, windows::core::HRESULT(1));
        unsafe { CoUninitialize(); }
    }

    #[test]
    fn crops_to_the_middle_square() {
        assert_eq!(crop(300, 300), (256, 256, 0, 0));
        assert_eq!(crop(640, 640), (256, 256, 0, 0));
        assert_eq!(crop(600, 300), (512, 256, 128, 0));
        assert_eq!(crop(300, 400), (256, 341, 0, 42));
        assert_eq!(crop(1, 1), (256, 256, 0, 0));
        assert_eq!(crop(8192, 2048), (1024, 256, 384, 0));
    }

    #[test]
    fn hash_tells_covers_apart() {
        let a = vec![0u8; crate::icon::PIXELS];
        let mut b = a.clone(); b[0] = 1;
        assert_ne!(hash(&a), hash(&b));
        assert_eq!(hash(&a), hash(&a.clone()));
    }

    #[test]
    fn encodes_and_upgrades_itunes_artwork_urls() {
        assert_eq!(url_encode("The Weeknd Blinding Lights"), "The+Weeknd+Blinding+Lights");
        assert_eq!(url_encode("AC/DC"), "AC%2FDC");
        assert_eq!(
            parse_itunes_artwork_host_path("https://is1-ssl.mzstatic.com/image/thumb/Music/100x100bb.jpg"),
            Some(("is1-ssl.mzstatic.com".into(), "/image/thumb/Music/600x600bb.jpg".into()))
        );
        assert_eq!(parse_itunes_artwork_host_path("https://evil.example.com/100x100bb.jpg"), None);
        assert_eq!(parse_itunes_artwork_host_path("http://is1-ssl.mzstatic.com/100x100bb.jpg"), None);
    }
}

/// Live check (not in the game): VI_ART_OUT=<file> cargo test --lib art::live -- --ignored --nocapture
/// writes the current Melo song's cover as 256x256 RGBA.
#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn current_cover() {
        use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;
        let mgr = Manager::RequestAsync().unwrap().join().unwrap();
        let sessions = mgr.GetSessions().unwrap();
        for i in 0..sessions.Size().unwrap() {
            let s = sessions.GetAt(i).unwrap();
            if !s.SourceAppUserModelId().unwrap().to_string().to_lowercase().contains("Melo") { continue; }
            let p = s.TryGetMediaPropertiesAsync().unwrap().join().unwrap();
            let t0 = std::time::Instant::now();
            let (raw, stream) = super::thumbnail(&p).unwrap().expect("a thumbnail");
            let t1 = t0.elapsed();
            let px = super::decode(&stream, true).unwrap();
            println!("{} / {}: bytes hash {raw:#x} read in {t1:?}; {:?} decoded in {:?}", p.Title().unwrap(), p.Artist().unwrap(),
                     px.as_ref().map(|v| v.len()), t0.elapsed() - t1);
            let (raw2, _) = super::thumbnail(&p).unwrap().unwrap();
            assert_eq!(raw, raw2, "the same thumbnail reads the same");
            if let (Some(px), Ok(out)) = (px, std::env::var("VI_ART_OUT")) { std::fs::write(out, px).unwrap(); }
            return;
        }
        println!("Melo not running");
    }
}
