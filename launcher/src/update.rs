//! Checks `commitsfelonies/Freedom` GitHub Releases for a newer `freedom-launcher.exe`,
//! verifies size, SHA-256 digest, and x64 PE32+ executable header, and swaps the binary
//! safely on Windows (`<exe>.old` backup cleaned up on next startup).

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const API_HOST: &str = "api.github.com";
const API_LATEST_PATH: &str = "/repos/commitsfelonies/Freedom/releases/latest";
const API_LIST_PATH: &str = "/repos/commitsfelonies/Freedom/releases?per_page=15";
const DL_HOST: &str = "github.com";
const DL_OWNER: &str = "/commitsfelonies/";
const ASSET_NAME: &str = "freedom-launcher.exe";
const ASI_ASSET_NAME: &str = "freedom.asi";
const CHECKSUMS_NAME: &str = "SHA256SUMS.txt";
const MAX_JSON: usize = 1 << 20;
const MAX_EXE: usize = 64 << 20;
const MAX_ASI: usize = 16 << 20;
const MAX_SUMS: usize = 64 << 10;

#[derive(Debug, Clone, Serialize)]
pub struct AsiUpdateStatus {
    /// missing | checking | up_to_date | outdated | downloading | updated | no_stable | error
    pub state: String,
    pub latest_version: Option<String>,
    pub tag: Option<String>,
    pub prerelease: bool,
    pub sha256: Option<String>,
    pub asset_size: Option<u64>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateStatus {
    /// idle | checking | up_to_date | available | downloading | installed | no_stable | error
    pub state: String,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub tag: Option<String>,
    pub prerelease: bool,
    pub notes: Option<String>,
    pub html_url: Option<String>,
    pub asset_size: Option<u64>,
    pub sha256: Option<String>,
    pub message: String,
    pub include_prerelease: bool,
}

impl UpdateStatus {
    fn base(state: &str, message: impl Into<String>, include_prerelease: bool) -> Self {
        Self {
            state: state.to_string(),
            current_version: VERSION.to_string(),
            latest_version: None,
            tag: None,
            prerelease: false,
            notes: None,
            html_url: None,
            asset_size: None,
            sha256: None,
            message: message.into(),
            include_prerelease,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Pre,
    Rc(u64),
    Stable,
}

#[derive(Debug, Clone)]
struct ReleaseInfo {
    tag: String,
    prerelease: bool,
    notes: String,
    html_url: String,
    asset_path: String,
    asset_size: u64,
    sha256: Option<String>,
    sums_path: Option<String>,
}

enum HttpErr {
    Status(u32, String),
    Other(String),
}

/// Remove leftover `<exe>.old` and `<exe>.new` files from a prior self-update.
pub fn cleanup_old_files() {
    if let Ok(me) = std::env::current_exe() {
        let _ = std::fs::remove_file(aside(&me, "old"));
        let _ = std::fs::remove_file(aside(&me, "new"));
    }
}

fn aside(me: &Path, ext: &str) -> PathBuf {
    let mut s = me.as_os_str().to_owned();
    s.push(".");
    s.push(ext);
    PathBuf::from(s)
}

fn parse_version(raw: &str) -> Option<(u64, u64, u64, Stage)> {
    let s = raw.trim().trim_start_matches('v').trim_start_matches('V');
    let (base, stage) = if let Some((b, rest)) = s.split_once('-') {
        if let Some(rc) = rest.strip_prefix("rc.") {
            if !rc.is_empty() && rc.bytes().all(|c| c.is_ascii_digit()) {
                (b, Stage::Rc(rc.parse().ok()?))
            } else {
                (b, Stage::Pre)
            }
        } else {
            (b, Stage::Pre)
        }
    } else {
        (s, Stage::Stable)
    };
    let mut it = base.split('.').map(|p| p.parse::<u64>().ok());
    let v = (it.next()??, it.next()??, it.next()??, stage);
    if it.next().is_some() {
        return None;
    }
    Some(v)
}

fn is_newer(candidate: &str, current: &str) -> bool {
    matches!((parse_version(candidate), parse_version(current)), (Some(c), Some(cur)) if c > cur)
}

fn shown_version(tag: &str) -> String {
    let t = tag.trim().trim_start_matches('v').trim_start_matches('V');
    format!("v{t}")
}

fn asset_path_of(url: &str, tag: &str, asset: &str) -> Option<String> {
    let path = url.strip_prefix("https://")?.strip_prefix(DL_HOST)?;
    let (repo, rest) = path.strip_prefix(DL_OWNER)?.split_once('/')?;
    let valid_repo = !repo.is_empty()
        && repo.len() <= 100
        && repo != "."
        && repo != ".."
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    let expected = format!("releases/download/{tag}/{asset}");
    (valid_repo && rest == expected).then(|| path.to_string())
}

fn parse_release_obj(v: &serde_json::Value) -> Option<ReleaseInfo> {
    parse_release_obj_for(v, ASSET_NAME)
}

fn parse_release_obj_for(v: &serde_json::Value, asset_name: &str) -> Option<ReleaseInfo> {
    if v["draft"].as_bool() == Some(true) {
        return None;
    }
    let tag = v["tag_name"].as_str()?.to_string();
    let parsed = parse_version(&tag)?;
    let prerelease = v["prerelease"].as_bool() == Some(true) || parsed.3 != Stage::Stable;
    let assets = v["assets"].as_array()?;
    let a = assets
        .iter()
        .find(|x| x["name"].as_str() == Some(asset_name))?;
    let url = a["browser_download_url"].as_str()?;
    let asset_path = asset_path_of(url, &tag, asset_name)?;
    let asset_size = a["size"].as_u64()?;
    let sha256 = a["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|h| h.to_ascii_lowercase());
    let sums_path = assets
        .iter()
        .find(|x| x["name"].as_str() == Some(CHECKSUMS_NAME))
        .and_then(|x| x["browser_download_url"].as_str())
        .and_then(|u| asset_path_of(u, &tag, CHECKSUMS_NAME));
    let notes = v["body"]
        .as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .take(500)
        .collect::<String>();
    let html_url = v["html_url"].as_str().unwrap_or("").to_string();
    Some(ReleaseInfo {
        tag,
        prerelease,
        notes,
        html_url,
        asset_path,
        asset_size,
        sha256,
        sums_path,
    })
}

fn fetch_best_release(include_prerelease: bool) -> Result<Option<ReleaseInfo>, HttpErr> {
    fetch_best_release_for(include_prerelease, ASSET_NAME)
}

fn fetch_best_release_for(include_prerelease: bool, asset_name: &str) -> Result<Option<ReleaseInfo>, HttpErr> {
    if !include_prerelease {
        match http_get(API_HOST, API_LATEST_PATH, "application/vnd.github+json", MAX_JSON) {
            Ok(bytes) => {
                let v: serde_json::Value =
                    serde_json::from_slice(&bytes).map_err(|e| HttpErr::Other(format!("Invalid release data: {e}")))?;
                return Ok(parse_release_obj_for(&v, asset_name).filter(|r| !r.prerelease));
            }
            Err(HttpErr::Status(404, _)) => return Ok(None),
            Err(e) => return Err(e),
        }
    }

    let bytes = http_get(API_HOST, API_LIST_PATH, "application/vnd.github+json", MAX_JSON)?;
    let list: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| HttpErr::Other(format!("Invalid release list: {e}")))?;
    let arr = list
        .as_array()
        .ok_or_else(|| HttpErr::Other("Unexpected GitHub response format.".into()))?;
    let mut best: Option<ReleaseInfo> = None;
    for item in arr {
        if let Some(rel) = parse_release_obj_for(item, asset_name) {
            if best.as_ref().is_none_or(|b| is_newer(&rel.tag, &b.tag)) {
                best = Some(rel);
            }
        }
    }
    Ok(best)
}

fn format_http_err(err: HttpErr, include_prerelease: bool) -> UpdateStatus {
    match err {
        HttpErr::Status(404, _) => UpdateStatus::base(
            "error",
            "Could not reach releases (HTTP 404). Repository may be private or have no matching releases yet.",
            include_prerelease,
        ),
        HttpErr::Status(403, _) => UpdateStatus::base(
            "error",
            "GitHub API rate limit reached (HTTP 403). Please try again in a few minutes.",
            include_prerelease,
        ),
        HttpErr::Status(code, _) => UpdateStatus::base(
            "error",
            format!("GitHub returned HTTP {code} while checking updates."),
            include_prerelease,
        ),
        HttpErr::Other(msg) => UpdateStatus::base(
            "error",
            format!("Offline or network error: {msg}"),
            include_prerelease,
        ),
    }
}

pub fn check_updates(include_prerelease: bool) -> UpdateStatus {
    match fetch_best_release(include_prerelease) {
        Err(e) => format_http_err(e, include_prerelease),
        Ok(None) => {
            if !include_prerelease {
                UpdateStatus::base(
                    "no_stable",
                    "No stable release with freedom-launcher.exe yet. Enable 'Include pre-releases' to check unstable builds.",
                    include_prerelease,
                )
            } else {
                UpdateStatus::base(
                    "up_to_date",
                    format!("No launcher releases found newer than v{VERSION}."),
                    include_prerelease,
                )
            }
        }
        Ok(Some(rel)) => {
            if is_newer(&rel.tag, VERSION) {
                let mut st = UpdateStatus::base(
                    "available",
                    format!("Update available: {} (current: v{VERSION})", shown_version(&rel.tag)),
                    include_prerelease,
                );
                st.latest_version = Some(shown_version(&rel.tag));
                st.tag = Some(rel.tag);
                st.prerelease = rel.prerelease;
                st.notes = if rel.notes.is_empty() { None } else { Some(rel.notes) };
                st.html_url = if rel.html_url.is_empty() { None } else { Some(rel.html_url) };
                st.asset_size = Some(rel.asset_size);
                st.sha256 = rel.sha256;
                st
            } else {
                let mut st = UpdateStatus::base(
                    "up_to_date",
                    format!("You are up to date (v{VERSION}). Latest release: {}.", shown_version(&rel.tag)),
                    include_prerelease,
                );
                st.latest_version = Some(shown_version(&rel.tag));
                st.tag = Some(rel.tag);
                st.prerelease = rel.prerelease;
                st.html_url = if rel.html_url.is_empty() { None } else { Some(rel.html_url) };
                st
            }
        }
    }
}

fn fetch_expected_sha256_for(rel: &ReleaseInfo, asset_name: &str) -> Result<String, String> {
    if let Some(digest) = &rel.sha256 {
        return Ok(digest.clone());
    }
    let sums_path = rel
        .sums_path
        .as_deref()
        .ok_or_else(|| "Release is missing a SHA-256 digest and SHA256SUMS.txt.".to_string())?;
    let bytes = http_get(DL_HOST, sums_path, "text/plain", MAX_SUMS).map_err(|e| match e {
        HttpErr::Status(c, _) => format!("Failed to fetch SHA256SUMS.txt (HTTP {c})."),
        HttpErr::Other(m) => format!("Failed to fetch SHA256SUMS.txt: {m}"),
    })?;
    let text = String::from_utf8_lossy(&bytes);
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        let clean_name = name.trim_start_matches('*');
        if clean_name.eq_ignore_ascii_case(asset_name)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Ok(hash.to_ascii_lowercase());
        }
    }
    Err(format!("No SHA-256 entry for {asset_name} found in SHA256SUMS.txt."))
}

fn fetch_expected_sha256(rel: &ReleaseInfo) -> Result<String, String> {
    fetch_expected_sha256_for(rel, ASSET_NAME)
}

fn verify_pe_x64(data: &[u8], expected_size: u64, expected_sha256: &str, want_dll: bool) -> Result<String, String> {
    if data.len() as u64 != expected_size {
        return Err(format!(
            "Downloaded size ({}) does not match release size ({}).",
            data.len(),
            expected_size
        ));
    }
    let actual_sha = format!("{:x}", Sha256::digest(data));
    if actual_sha != expected_sha256 {
        return Err("SHA-256 verification failed. Update aborted.".into());
    }
    let rd16 = |o: usize| data.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let pe = data
        .get(0x3c..0x40)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let valid_pe = data.starts_with(b"MZ")
        && pe.is_some_and(|p| {
            data.get(p..p + 4) == Some(b"PE\0\0".as_slice())
                && rd16(p + 4) == Some(0x8664)
                && rd16(p + 22).is_some_and(|c| {
                    if want_dll { c & 0x2000 != 0 } else { c & 0x2000 == 0 }
                })
                && rd16(p + 24) == Some(0x20b)
        });
    if !valid_pe {
        let kind = if want_dll { "DLL" } else { "executable" };
        return Err(format!("Downloaded file is not a valid Windows x64 {kind}."));
    }
    Ok(actual_sha)
}

fn verify_exe(data: &[u8], expected_size: u64, expected_sha256: &str) -> Result<String, String> {
    verify_pe_x64(data, expected_size, expected_sha256, false)
}

/// Check whether the installed `freedom.asi` matches the latest GitHub Release `freedom.asi` SHA-256.
pub fn check_asi_update(installed_sha256: &str, include_prerelease: bool) -> AsiUpdateStatus {
    if installed_sha256.trim().is_empty() {
        return AsiUpdateStatus {
            state: "missing".into(),
            latest_version: None,
            tag: None,
            prerelease: false,
            sha256: None,
            asset_size: None,
            message: "freedom.asi is not installed yet.".into(),
        };
    }

    let rel = match fetch_best_release_for(include_prerelease, ASI_ASSET_NAME) {
        Err(e) => {
            let msg = format_http_err(e, include_prerelease).message;
            return AsiUpdateStatus {
                state: "error".into(),
                latest_version: None,
                tag: None,
                prerelease: false,
                sha256: None,
                asset_size: None,
                message: msg,
            };
        }
        Ok(None) => {
            return AsiUpdateStatus {
                state: "no_stable".into(),
                latest_version: None,
                tag: None,
                prerelease: false,
                sha256: None,
                asset_size: None,
                message: "Installed (no newer stable release published yet).".into(),
            };
        }
        Ok(Some(r)) => r,
    };

    let release_sha = fetch_expected_sha256_for(&rel, ASI_ASSET_NAME).ok();
    let ver = shown_version(&rel.tag);
    if let Some(ref rsha) = release_sha {
        if installed_sha256.trim().eq_ignore_ascii_case(rsha) {
            return AsiUpdateStatus {
                state: "up_to_date".into(),
                latest_version: Some(ver.clone()),
                tag: Some(rel.tag),
                prerelease: rel.prerelease,
                sha256: Some(rsha.clone()),
                asset_size: Some(rel.asset_size),
                message: format!("Up to date ({ver})"),
            };
        }
        return AsiUpdateStatus {
            state: "outdated".into(),
            latest_version: Some(ver.clone()),
            tag: Some(rel.tag),
            prerelease: rel.prerelease,
            sha256: Some(rsha.clone()),
            asset_size: Some(rel.asset_size),
            message: format!("Outdated - {ver} is available"),
        };
    }

    AsiUpdateStatus {
        state: "up_to_date".into(),
        latest_version: Some(ver),
        tag: Some(rel.tag),
        prerelease: rel.prerelease,
        sha256: None,
        asset_size: Some(rel.asset_size),
        message: "Installed (release digest unavailable)".into(),
    }
}

/// Download, verify (size, SHA-256, x64 DLL header), and install `freedom.asi` to all target mods folders.
pub fn install_asi_update(target_dirs: &[PathBuf], include_prerelease: bool) -> AsiUpdateStatus {
    if target_dirs.is_empty() {
        return AsiUpdateStatus {
            state: "error".into(),
            latest_version: None,
            tag: None,
            prerelease: false,
            sha256: None,
            asset_size: None,
            message: "No target mods folder configured.".into(),
        };
    }
    let rel = match fetch_best_release_for(include_prerelease, ASI_ASSET_NAME) {
        Err(e) => {
            return AsiUpdateStatus {
                state: "error".into(),
                latest_version: None,
                tag: None,
                prerelease: false,
                sha256: None,
                asset_size: None,
                message: format_http_err(e, include_prerelease).message,
            };
        }
        Ok(Some(r)) => r,
        Ok(None) => {
            return AsiUpdateStatus {
                state: "no_stable".into(),
                latest_version: None,
                tag: None,
                prerelease: false,
                sha256: None,
                asset_size: None,
                message: "No stable freedom.asi release available yet.".into(),
            };
        }
    };
    if rel.asset_size as usize > MAX_ASI {
        return AsiUpdateStatus {
            state: "error".into(),
            latest_version: None,
            tag: Some(rel.tag),
            prerelease: rel.prerelease,
            sha256: None,
            asset_size: Some(rel.asset_size),
            message: "Release freedom.asi asset is unexpectedly large.".into(),
        };
    }
    let expected_sha = match fetch_expected_sha256_for(&rel, ASI_ASSET_NAME) {
        Ok(h) => h,
        Err(msg) => {
            return AsiUpdateStatus {
                state: "error".into(),
                latest_version: None,
                tag: Some(rel.tag),
                prerelease: rel.prerelease,
                sha256: None,
                asset_size: Some(rel.asset_size),
                message: msg,
            };
        }
    };
    let data = match http_get(DL_HOST, &rel.asset_path, "application/octet-stream", MAX_ASI) {
        Ok(d) => d,
        Err(e) => {
            return AsiUpdateStatus {
                state: "error".into(),
                latest_version: None,
                tag: Some(rel.tag),
                prerelease: rel.prerelease,
                sha256: Some(expected_sha),
                asset_size: Some(rel.asset_size),
                message: format_http_err(e, include_prerelease).message,
            };
        }
    };
    let verified_sha = match verify_pe_x64(&data, rel.asset_size, &expected_sha, true) {
        Ok(h) => h,
        Err(msg) => {
            return AsiUpdateStatus {
                state: "error".into(),
                latest_version: None,
                tag: Some(rel.tag),
                prerelease: rel.prerelease,
                sha256: Some(expected_sha),
                asset_size: Some(rel.asset_size),
                message: msg,
            };
        }
    };

    let mut installed = 0usize;
    let mut errors = Vec::new();
    for dir in target_dirs {
        if !dir.is_dir() {
            if let Err(e) = std::fs::create_dir_all(dir) {
                errors.push(e.to_string());
                continue;
            }
        }
        let dst = dir.join(ASI_ASSET_NAME);
        let tmp = dir.join("freedom.asi.new");
        let old = dir.join("freedom.asi.old");
        if let Err(e) = std::fs::write(&tmp, &data) {
            errors.push(e.to_string());
            continue;
        }
        let _ = std::fs::remove_file(&old);
        if dst.is_file() {
            let _ = std::fs::rename(&dst, &old);
        }
        match std::fs::rename(&tmp, &dst) {
            Ok(()) => {
                let _ = std::fs::remove_file(&old);
                installed += 1;
            }
            Err(e) => {
                if old.is_file() {
                    let _ = std::fs::rename(&old, &dst);
                }
                let _ = std::fs::remove_file(&tmp);
                errors.push(e.to_string());
            }
        }
    }

    let ver = shown_version(&rel.tag);
    if installed > 0 {
        AsiUpdateStatus {
            state: "updated".into(),
            latest_version: Some(ver.clone()),
            tag: Some(rel.tag),
            prerelease: rel.prerelease,
            sha256: Some(verified_sha),
            asset_size: Some(rel.asset_size),
            message: format!("Updated freedom.asi to {ver} (SHA-256 verified)."),
        }
    } else {
        AsiUpdateStatus {
            state: "error".into(),
            latest_version: Some(ver),
            tag: Some(rel.tag),
            prerelease: rel.prerelease,
            sha256: Some(verified_sha),
            asset_size: Some(rel.asset_size),
            message: format!("Install failed: {}", errors.join(" | ")),
        }
    }
}

pub fn install_update(include_prerelease: bool) -> UpdateStatus {
    let rel = match fetch_best_release(include_prerelease) {
        Err(e) => return format_http_err(e, include_prerelease),
        Ok(Some(r)) if is_newer(&r.tag, VERSION) => r,
        Ok(Some(_)) => {
            return UpdateStatus::base(
                "up_to_date",
                format!("Already up to date (v{VERSION})."),
                include_prerelease,
            );
        }
        Ok(None) => {
            return UpdateStatus::base(
                "no_stable",
                "No compatible release found to install.",
                include_prerelease,
            );
        }
    };

    if rel.asset_size as usize > MAX_EXE {
        return UpdateStatus::base(
            "error",
            format!("Release asset is too large ({} bytes).", rel.asset_size),
            include_prerelease,
        );
    }

    let expected_sha = match fetch_expected_sha256(&rel) {
        Ok(h) => h,
        Err(msg) => return UpdateStatus::base("error", msg, include_prerelease),
    };

    let data = match http_get(DL_HOST, &rel.asset_path, "application/octet-stream", MAX_EXE) {
        Ok(d) => d,
        Err(e) => return format_http_err(e, include_prerelease),
    };

    let verified_sha = match verify_exe(&data, rel.asset_size, &expected_sha) {
        Ok(h) => h,
        Err(msg) => return UpdateStatus::base("error", msg, include_prerelease),
    };

    let me = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            return UpdateStatus::base(
                "error",
                format!("Could not locate current executable: {e}"),
                include_prerelease,
            )
        }
    };
    let fresh = aside(&me, "new");
    let old = aside(&me, "old");

    if let Err(e) = std::fs::write(&fresh, &data) {
        return UpdateStatus::base(
            "error",
            format!("Could not write temporary update file: {e}"),
            include_prerelease,
        );
    }
    let _ = std::fs::remove_file(&old);
    if let Err(e) = std::fs::rename(&me, &old) {
        let _ = std::fs::remove_file(&fresh);
        return UpdateStatus::base(
            "error",
            format!("Could not move current launcher aside: {e}"),
            include_prerelease,
        );
    }
    if let Err(e) = std::fs::rename(&fresh, &me) {
        let _ = std::fs::rename(&old, &me);
        let _ = std::fs::remove_file(&fresh);
        return UpdateStatus::base(
            "error",
            format!("Could not replace launcher executable: {e}"),
            include_prerelease,
        );
    }

    let mut st = UpdateStatus::base(
        "installed",
        format!(
            "Installed {} (SHA-256 verified). Restart Freedom Launcher to apply.",
            shown_version(&rel.tag)
        ),
        include_prerelease,
    );
    st.latest_version = Some(shown_version(&rel.tag));
    st.tag = Some(rel.tag);
    st.prerelease = rel.prerelease;
    st.asset_size = Some(rel.asset_size);
    st.sha256 = Some(verified_sha);
    st.html_url = if rel.html_url.is_empty() { None } else { Some(rel.html_url) };
    st
}

#[cfg(target_os = "windows")]
fn http_get(host: &str, path: &str, accept: &str, max: usize) -> Result<Vec<u8>, HttpErr> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;

    struct H(*mut core::ffi::c_void);
    impl Drop for H {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    unsafe {
        let err = |what: &str| HttpErr::Other(format!("{what} failed ({})", windows::core::Error::from_thread()));
        let s = H(WinHttpOpen(
            &HSTRING::from(format!("freedom-launcher/{VERSION}")),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if s.0.is_null() {
            return Err(err("WinHttpOpen"));
        }
        let _ = WinHttpSetTimeouts(s.0, 12_000, 12_000, 15_000, 45_000);
        let c = H(WinHttpConnect(s.0, &HSTRING::from(host), INTERNET_DEFAULT_HTTPS_PORT, 0));
        if c.0.is_null() {
            return Err(err("WinHttpConnect"));
        }
        let r = H(WinHttpOpenRequest(
            c.0,
            &HSTRING::from("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if r.0.is_null() {
            return Err(err("WinHttpOpenRequest"));
        }
        let headers: Vec<u16> = format!("Accept: {accept}\r\nUser-Agent: freedom-launcher/{VERSION}\r\n")
            .encode_utf16()
            .collect();
        WinHttpSendRequest(r.0, Some(&headers), None, 0, 0, 0)
            .map_err(|e| HttpErr::Other(format!("request to {host} failed: {e}")))?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())
            .map_err(|e| HttpErr::Other(format!("response from {host} failed: {e}")))?;

        let mut status: u32 = 0;
        let mut len = 4u32;
        WinHttpQueryHeaders(
            r.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status as *mut u32 as *mut core::ffi::c_void),
            &mut len,
            std::ptr::null_mut(),
        )
        .map_err(|e| HttpErr::Other(format!("status from {host} failed: {e}")))?;

        if status != 200 {
            return Err(HttpErr::Status(status, format!("{host} answered HTTP {status}")));
        }

        let mut out = Vec::new();
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let mut n = 0u32;
            WinHttpReadData(
                r.0,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                buf.len() as u32,
                &mut n,
            )
            .map_err(|e| HttpErr::Other(format!("reading from {host} failed: {e}")))?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
            if out.len() > max {
                return Err(HttpErr::Other(format!("{host} sent more than {max} bytes")));
            }
        }
        Ok(out)
    }
}

#[cfg(not(target_os = "windows"))]
fn http_get(_host: &str, _path: &str, _accept: &str, _max: usize) -> Result<Vec<u8>, HttpErr> {
    Err(HttpErr::Other("Self-update is only supported on Windows.".into()))
}
