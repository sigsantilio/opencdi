// Automatic startup update checker and atomic Windows self-updater using GitHub Releases.
// Zero extra crate dependencies: uses existing `flate2` for ZIP Deflate and native WinHTTP FFI on Windows.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use flate2::read::DeflateDecoder;
use log::{debug, info, warn};

pub const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/sigsantilio/opencdi/releases/latest";
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/sigsantilio/opencdi/releases";

const MAX_RELEASE_JSON_BYTES: usize = 2 * 1024 * 1024;
const MAX_DOWNLOAD_ZIP_BYTES: usize = 64 * 1024 * 1024;
const MAX_EXTRACTED_EXE_BYTES: usize = 64 * 1024 * 1024;
const MIN_PE_EXECUTABLE_BYTES: usize = 64 * 1024;

static UPDATE_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

struct UpdateBusyGuard;
impl Drop for UpdateBusyGuard {
    fn drop(&mut self) {
        UPDATE_IN_PROGRESS.store(false, Ordering::SeqCst);
    }
}

fn try_begin_update() -> Option<UpdateBusyGuard> {
    if UPDATE_IN_PROGRESS
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
    {
        Some(UpdateBusyGuard)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Parses `v0.4.3`, `0.4.3`, or `v1.2.3-rc1` into `Version`.
pub fn parse_version(s: &str) -> Option<Version> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Version {
        major,
        minor,
        patch,
    })
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_version(current), parse_version(latest)) {
        (Some(cur), Some(lat)) => lat > cur,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: Version,
    pub html_url: String,
    pub windows_zip_url: Option<String>,
    pub asset_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateCheck {
    UpToDate { current: String, latest: String },
    Available(ReleaseInfo),
}

fn unescape_json_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some('/') => out.push('/'),
            Some('b') => out.push('\u{0008}'),
            Some('f') => out.push('\u{000C}'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('u') => {
                let mut hex = String::with_capacity(4);
                for _ in 0..4 {
                    if let Some(&h) = chars.peek() {
                        if h.is_ascii_hexdigit() {
                            hex.push(h);
                            chars.next();
                            continue;
                        }
                    }
                    break;
                }
                if hex.len() == 4 {
                    if let Ok(code) = u32::from_str_radix(&hex, 16) {
                        if let Some(ch) = char::from_u32(code) {
                            out.push(ch);
                        }
                    }
                }
            }
            Some(other) => out.push(other),
            None => break,
        }
    }
    out
}

#[derive(Debug)]
enum JsonToken<'a> {
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Colon,
    Comma,
    Str(&'a str),
    Atom,
}

fn tokenize_json(input: &str) -> Result<Vec<JsonToken<'_>>, String> {
    let mut tokens = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'{' => {
                tokens.push(JsonToken::LBrace);
                i += 1;
            }
            b'}' => {
                tokens.push(JsonToken::RBrace);
                i += 1;
            }
            b'[' => {
                tokens.push(JsonToken::LBracket);
                i += 1;
            }
            b']' => {
                tokens.push(JsonToken::RBracket);
                i += 1;
            }
            b':' => {
                tokens.push(JsonToken::Colon);
                i += 1;
            }
            b',' => {
                tokens.push(JsonToken::Comma);
                i += 1;
            }
            b'"' => {
                let start = i + 1;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                    } else if bytes[i] == b'"' {
                        break;
                    } else {
                        i += 1;
                    }
                }
                if i >= bytes.len() {
                    return Err("Unterminated JSON string".to_string());
                }
                tokens.push(JsonToken::Str(&input[start..i]));
                i += 1;
            }
            _ => {
                while i < bytes.len()
                    && !matches!(
                        bytes[i],
                        b' ' | b'\t' | b'\r' | b'\n' | b',' | b'}' | b']' | b':' | b'"'
                    )
                {
                    i += 1;
                }
                tokens.push(JsonToken::Atom);
            }
        }
    }
    Ok(tokens)
}

fn score_windows_asset(name: &str) -> Option<u8> {
    let lower = name.to_ascii_lowercase();
    if !lower.ends_with(".zip") || lower.contains("libretro") {
        return None;
    }
    if lower.contains("windows-x64") || lower.contains("win64") {
        Some(3)
    } else if lower.contains("windows") || lower.contains("win32") {
        Some(2)
    } else if lower.starts_with("opencdi") && !lower.contains("macos") && !lower.contains("linux") {
        Some(1)
    } else {
        None
    }
}

/// Parses a GitHub `/releases/latest` JSON payload without pulling in a JSON crate.
pub fn parse_latest_release_json(json: &str) -> Result<ReleaseInfo, String> {
    let tokens = tokenize_json(json)?;
    let mut brace_depth = 0usize;
    let mut in_assets = false;
    let mut assets_bracket_depth = 0usize;
    let mut bracket_depth = 0usize;

    let mut tag_name: Option<String> = None;
    let mut html_url: Option<String> = None;

    let mut cur_asset_name: Option<String> = None;
    let mut cur_asset_url: Option<String> = None;
    let mut best_score = 0u8;
    let mut best_asset: Option<(String, String)> = None;

    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            JsonToken::LBrace => {
                brace_depth += 1;
                if in_assets && brace_depth == 2 {
                    cur_asset_name = None;
                    cur_asset_url = None;
                }
            }
            JsonToken::RBrace => {
                if in_assets && brace_depth == 2 {
                    if let (Some(name), Some(url)) = (cur_asset_name.take(), cur_asset_url.take()) {
                        if let Some(score) = score_windows_asset(&name) {
                            if score > best_score {
                                best_score = score;
                                best_asset = Some((name, url));
                            }
                        }
                    }
                }
                brace_depth = brace_depth.saturating_sub(1);
            }
            JsonToken::LBracket => {
                bracket_depth += 1;
            }
            JsonToken::RBracket => {
                if in_assets && bracket_depth == assets_bracket_depth {
                    in_assets = false;
                }
                bracket_depth = bracket_depth.saturating_sub(1);
            }
            JsonToken::Str(raw_key)
                if matches!(tokens.get(i + 1), Some(JsonToken::Colon)) =>
            {
                let key = unescape_json_str(raw_key);
                if brace_depth == 1 && !in_assets {
                    if key == "assets" && matches!(tokens.get(i + 2), Some(JsonToken::LBracket)) {
                        in_assets = true;
                        assets_bracket_depth = bracket_depth + 1;
                    } else if let Some(JsonToken::Str(raw_val)) = tokens.get(i + 2) {
                        let val = unescape_json_str(raw_val);
                        match key.as_str() {
                            "tag_name" => tag_name = Some(val),
                            "html_url" => html_url = Some(val),
                            _ => {}
                        }
                    }
                } else if in_assets && brace_depth == 2 {
                    if let Some(JsonToken::Str(raw_val)) = tokens.get(i + 2) {
                        let val = unescape_json_str(raw_val);
                        match key.as_str() {
                            "name" => cur_asset_name = Some(val),
                            "browser_download_url" => cur_asset_url = Some(val),
                            _ => {}
                        }
                    }
                }
                i += 1; // skip Colon too
            }
            _ => {}
        }
        i += 1;
    }

    let tag_name = tag_name.ok_or_else(|| "GitHub release JSON missing tag_name".to_string())?;
    let version = parse_version(&tag_name)
        .ok_or_else(|| format!("Unrecognized release tag version '{}'", tag_name))?;
    let html_url = html_url.unwrap_or_else(|| GITHUB_RELEASES_PAGE.to_string());
    let (asset_name, windows_zip_url) = match best_asset {
        Some((n, u)) => (Some(n), Some(u)),
        None => (None, None),
    };

    Ok(ReleaseInfo {
        tag_name,
        version,
        html_url,
        windows_zip_url,
        asset_name,
    })
}

pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn read_le_u16(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_le_u32(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Extracts `target_filename` (matched case-insensitively by entry basename) from a ZIP archive,
/// supporting Store (0) and Deflate (8) and verifying both size and IEEE CRC-32.
pub fn extract_file_from_zip(zip_bytes: &[u8], target_filename: &str) -> Result<Vec<u8>, String> {
    if zip_bytes.len() < 22 {
        return Err("Archive is too small to be a valid ZIP".to_string());
    }

    let min_eocd = zip_bytes.len().saturating_sub(22 + 65535);
    let mut eocd_off = None;
    let mut pos = zip_bytes.len() - 22;
    loop {
        if read_le_u32(zip_bytes, pos) == Some(0x0605_4B50) {
            let comment_len = read_le_u16(zip_bytes, pos + 20).unwrap_or(0) as usize;
            if pos + 22 + comment_len == zip_bytes.len() {
                eocd_off = Some(pos);
                break;
            }
        }
        if pos == min_eocd {
            break;
        }
        pos -= 1;
    }

    let eocd = eocd_off.ok_or_else(|| "ZIP End-of-Central-Directory not found".to_string())?;
    let total_entries = read_le_u16(zip_bytes, eocd + 10)
        .ok_or_else(|| "Invalid ZIP entry count".to_string())? as usize;
    let cd_size = read_le_u32(zip_bytes, eocd + 12)
        .ok_or_else(|| "Invalid ZIP central directory size".to_string())? as usize;
    let cd_offset = read_le_u32(zip_bytes, eocd + 16)
        .ok_or_else(|| "Invalid ZIP central directory offset".to_string())? as usize;

    let cd_end = cd_offset
        .checked_add(cd_size)
        .filter(|&end| end <= eocd)
        .ok_or_else(|| "ZIP central directory out of bounds".to_string())?;

    let mut cur = cd_offset;
    for _ in 0..total_entries {
        if cur + 46 > cd_end || read_le_u32(zip_bytes, cur) != Some(0x0201_4B50) {
            return Err("Corrupt ZIP central directory header".to_string());
        }
        let method = read_le_u16(zip_bytes, cur + 10).ok_or("ZIP truncated")?;
        let crc32 = read_le_u32(zip_bytes, cur + 16).ok_or("ZIP truncated")?;
        let comp_size = read_le_u32(zip_bytes, cur + 20).ok_or("ZIP truncated")? as usize;
        let uncomp_size = read_le_u32(zip_bytes, cur + 24).ok_or("ZIP truncated")? as usize;
        let name_len = read_le_u16(zip_bytes, cur + 28).ok_or("ZIP truncated")? as usize;
        let extra_len = read_le_u16(zip_bytes, cur + 30).ok_or("ZIP truncated")? as usize;
        let comment_len = read_le_u16(zip_bytes, cur + 32).ok_or("ZIP truncated")? as usize;
        let local_off = read_le_u32(zip_bytes, cur + 42).ok_or("ZIP truncated")? as usize;

        let name_bytes = zip_bytes
            .get(cur + 46..cur + 46 + name_len)
            .ok_or_else(|| "ZIP entry name out of bounds".to_string())?;
        let entry_name = std::str::from_utf8(name_bytes).unwrap_or("");
        let basename = entry_name.rsplit(['/', '\\']).next().unwrap_or(entry_name);

        if basename.eq_ignore_ascii_case(target_filename) {
            if uncomp_size > MAX_EXTRACTED_EXE_BYTES {
                return Err(format!(
                    "Refusing oversized '{}' ({} bytes)",
                    entry_name, uncomp_size
                ));
            }
            if local_off + 30 > cd_offset || read_le_u32(zip_bytes, local_off) != Some(0x0403_4B50)
            {
                return Err("Corrupt ZIP local file header".to_string());
            }
            let l_name_len = read_le_u16(zip_bytes, local_off + 26).ok_or("ZIP truncated")? as usize;
            let l_extra_len = read_le_u16(zip_bytes, local_off + 28).ok_or("ZIP truncated")? as usize;
            let data_start = local_off + 30 + l_name_len + l_extra_len;
            let data_end = data_start
                .checked_add(comp_size)
                .filter(|&e| e <= cd_offset)
                .ok_or_else(|| "ZIP compressed data out of bounds".to_string())?;
            let compressed = &zip_bytes[data_start..data_end];

            let mut out = match method {
                0 => compressed.to_vec(),
                8 => {
                    let mut dec = DeflateDecoder::new(compressed).take((MAX_EXTRACTED_EXE_BYTES + 1) as u64);
                    let mut buf = Vec::with_capacity(uncomp_size);
                    dec.read_to_end(&mut buf)
                        .map_err(|e| format!("Deflate decompression failed: {}", e))?;
                    buf
                }
                other => {
                    return Err(format!("Unsupported ZIP compression method {}", other));
                }
            };

            if out.len() != uncomp_size {
                out.clear();
                return Err(format!(
                    "Decompressed size mismatch for '{}'",
                    entry_name
                ));
            }
            let actual_crc = crc32_ieee(&out);
            if actual_crc != crc32 {
                return Err(format!(
                    "CRC-32 mismatch for '{}' (expected 0x{:08X}, got 0x{:08X})",
                    entry_name, crc32, actual_crc
                ));
            }
            return Ok(out);
        }

        cur += 46 + name_len + extra_len + comment_len;
    }

    Err(format!("'{}' not found in ZIP archive", target_filename))
}

/// Returns true when the executable lives inside a Cargo `target/debug` or `target/release` directory,
/// so development builds and test harnesses never overwrite themselves on startup.
pub fn is_dev_build_path(exe_path: &Path) -> bool {
    let norm = exe_path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    norm.contains("/target/debug/") || norm.contains("/target/release/")
}

pub fn old_executable_path(exe_path: &Path) -> PathBuf {
    let mut os = exe_path.as_os_str().to_os_string();
    os.push(".old");
    PathBuf::from(os)
}

fn new_executable_path(exe_path: &Path) -> PathBuf {
    let mut os = exe_path.as_os_str().to_os_string();
    os.push(".new");
    PathBuf::from(os)
}

/// Removes leftover `.old` and `.new` files left behind by an earlier self-update.
pub fn cleanup_old_executable(exe_path: &Path) {
    let old_path = old_executable_path(exe_path);
    if old_path.exists() {
        let _ = std::fs::remove_file(&old_path);
    }
    let new_path = new_executable_path(exe_path);
    if new_path.exists() {
        let _ = std::fs::remove_file(&new_path);
    }
}

pub fn cleanup_old_executable_self() {
    if let Ok(exe) = std::env::current_exe() {
        cleanup_old_executable(&exe);
    }
}

pub fn apply_executable_update(current_exe: &Path, new_exe_bytes: &[u8]) -> Result<(), String> {
    apply_executable_update_with_min_size(current_exe, new_exe_bytes, MIN_PE_EXECUTABLE_BYTES)
}

pub fn apply_executable_update_with_min_size(
    current_exe: &Path,
    new_exe_bytes: &[u8],
    min_size: usize,
) -> Result<(), String> {
    if new_exe_bytes.len() < min_size || new_exe_bytes.get(0..2) != Some(b"MZ") {
        return Err("Downloaded binary is not a valid Windows PE executable".to_string());
    }

    let new_path = new_executable_path(current_exe);
    let old_path = old_executable_path(current_exe);

    std::fs::write(&new_path, new_exe_bytes)
        .map_err(|e| format!("Failed writing staged binary {:?}: {}", new_path, e))?;

    if old_path.exists() {
        let _ = std::fs::remove_file(&old_path);
    }

    if current_exe.exists() {
        if let Err(e) = std::fs::rename(current_exe, &old_path) {
            let _ = std::fs::remove_file(&new_path);
            return Err(format!("Failed moving current executable aside: {}", e));
        }
    }

    if let Err(e) = std::fs::rename(&new_path, current_exe) {
        if old_path.exists() {
            let _ = std::fs::rename(&old_path, current_exe);
        }
        let _ = std::fs::remove_file(&new_path);
        return Err(format!("Failed activating updated executable: {}", e));
    }

    Ok(())
}

pub fn build_relaunch_args(original_args: &[String]) -> Vec<String> {
    let mut out = original_args.to_vec();
    if !out.iter().any(|a| a == "--no-auto-update") {
        out.push("--no-auto-update".to_string());
    }
    out
}

pub fn compare_with_release(current: &str, release: ReleaseInfo) -> UpdateCheck {
    if release.version > parse_version(current).unwrap_or(Version { major: 0, minor: 0, patch: 0 }) {
        UpdateCheck::Available(release)
    } else {
        UpdateCheck::UpToDate {
            current: current.to_string(),
            latest: release.tag_name,
        }
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    type Hinternet = *mut c_void;

    const WINHTTP_ACCESS_TYPE_DEFAULT_PROXY: u32 = 0;
    const WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY: u32 = 4;
    const WINHTTP_FLAG_SECURE: u32 = 0x0080_0000;
    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
    const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;
    const WINHTTP_QUERY_STATUS_CODE: u32 = 19;
    const WINHTTP_QUERY_FLAG_NUMBER: u32 = 0x2000_0000;
    const WINHTTP_OPTION_REDIRECT_POLICY: u32 = 88;
    const WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS: u32 = 2;

    const MB_OK: u32 = 0x0000_0000;
    const MB_YESNO: u32 = 0x0000_0004;
    const MB_ICONINFORMATION: u32 = 0x0000_0040;
    const MB_ICONQUESTION: u32 = 0x0000_0020;
    const MB_ICONWARNING: u32 = 0x0000_0030;
    const IDYES: i32 = 6;

    #[link(name = "winhttp")]
    unsafe extern "system" {
        fn WinHttpOpen(
            agent: *const u16,
            access_type: u32,
            proxy: *const u16,
            proxy_bypass: *const u16,
            flags: u32,
        ) -> Hinternet;
        fn WinHttpConnect(
            session: Hinternet,
            server_name: *const u16,
            server_port: u16,
            reserved: u32,
        ) -> Hinternet;
        fn WinHttpOpenRequest(
            connect: Hinternet,
            verb: *const u16,
            object_name: *const u16,
            version: *const u16,
            referrer: *const u16,
            accept_types: *const *const u16,
            flags: u32,
        ) -> Hinternet;
        fn WinHttpSetTimeouts(
            handle: Hinternet,
            resolve_timeout: i32,
            connect_timeout: i32,
            send_timeout: i32,
            receive_timeout: i32,
        ) -> i32;
        fn WinHttpSetOption(
            handle: Hinternet,
            option: u32,
            buffer: *const c_void,
            buffer_length: u32,
        ) -> i32;
        fn WinHttpAddRequestHeaders(
            request: Hinternet,
            headers: *const u16,
            headers_length: u32,
            modifiers: u32,
        ) -> i32;
        fn WinHttpSendRequest(
            request: Hinternet,
            headers: *const u16,
            headers_length: u32,
            optional: *const c_void,
            optional_length: u32,
            total_length: u32,
            context: usize,
        ) -> i32;
        fn WinHttpReceiveResponse(request: Hinternet, reserved: *mut c_void) -> i32;
        fn WinHttpQueryHeaders(
            request: Hinternet,
            info_level: u32,
            name: *const u16,
            buffer: *mut c_void,
            buffer_length: *mut u32,
            index: *mut u32,
        ) -> i32;
        fn WinHttpQueryDataAvailable(request: Hinternet, bytes_available: *mut u32) -> i32;
        fn WinHttpReadData(
            request: Hinternet,
            buffer: *mut c_void,
            bytes_to_read: u32,
            bytes_read: *mut u32,
        ) -> i32;
        fn WinHttpCloseHandle(handle: Hinternet) -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            hwnd: *mut c_void,
            text: *const u16,
            caption: *const u16,
            utype: u32,
        ) -> i32;
        fn IsWindow(hwnd: *mut c_void) -> i32;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    struct HttpHandle(Hinternet);
    impl Drop for HttpHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn parse_https_url(url: &str) -> Result<(bool, String, u16, String), String> {
        let (secure, rest, default_port) = if let Some(r) = url.strip_prefix("https://") {
            (true, r, 443u16)
        } else if let Some(r) = url.strip_prefix("http://") {
            (false, r, 80u16)
        } else {
            return Err(format!("Unsupported URL scheme: {}", url));
        };
        let (host_port, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        let (host, port) = match host_port.rsplit_once(':') {
            Some((h, p)) if !h.is_empty() => (
                h.to_string(),
                p.parse::<u16>()
                    .map_err(|_| format!("Invalid URL port '{}'", p))?,
            ),
            _ => (host_port.to_string(), default_port),
        };
        if host.is_empty() {
            return Err("Empty URL host".to_string());
        }
        Ok((secure, host, port, path.to_string()))
    }

    fn http_get_bytes(url: &str, accept_github_json: bool, max_bytes: usize) -> Result<Vec<u8>, String> {
        let (secure, host, port, path) = parse_https_url(url)?;
        let ua = to_wide(&format!("OpenCDi/{}", env!("CARGO_PKG_VERSION")));

        let session = unsafe {
            let h = WinHttpOpen(
                ua.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            );
            if h.is_null() {
                WinHttpOpen(
                    ua.as_ptr(),
                    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                    ptr::null(),
                    ptr::null(),
                    0,
                )
            } else {
                h
            }
        };
        if session.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let _session = HttpHandle(session);
        unsafe {
            WinHttpSetTimeouts(session, 5_000, 5_000, 10_000, 30_000);
        }

        let host_w = to_wide(&host);
        let connect = unsafe { WinHttpConnect(session, host_w.as_ptr(), port, 0) };
        if connect.is_null() {
            return Err(format!("Failed to connect to {}", host));
        }
        let _connect = HttpHandle(connect);

        let verb_w = to_wide("GET");
        let path_w = to_wide(&path);
        let flags = if secure { WINHTTP_FLAG_SECURE } else { 0 };
        let request = unsafe {
            WinHttpOpenRequest(
                connect,
                verb_w.as_ptr(),
                path_w.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                flags,
            )
        };
        if request.is_null() {
            return Err(format!("WinHttpOpenRequest failed for {}", path));
        }
        let _request = HttpHandle(request);

        unsafe {
            let policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
            WinHttpSetOption(
                request,
                WINHTTP_OPTION_REDIRECT_POLICY,
                &policy as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
            if accept_github_json {
                let hdr = to_wide("Accept: application/vnd.github+json\r\n");
                WinHttpAddRequestHeaders(
                    request,
                    hdr.as_ptr(),
                    u32::MAX,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                );
            }
        }

        let ok = unsafe {
            WinHttpSendRequest(request, ptr::null(), 0, ptr::null(), 0, 0, 0) != 0
                && WinHttpReceiveResponse(request, ptr::null_mut()) != 0
        };
        if !ok {
            return Err(format!("HTTP request failed for {}", host));
        }

        let mut status: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        let got_status = unsafe {
            WinHttpQueryHeaders(
                request,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                ptr::null(),
                &mut status as *mut u32 as *mut c_void,
                &mut status_len,
                ptr::null_mut(),
            ) != 0
        };
        if !got_status || status != 200 {
            return Err(format!("HTTP status {} from {}", status, host));
        }

        let mut body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if unsafe { WinHttpQueryDataAvailable(request, &mut avail) } == 0 {
                return Err("WinHttpQueryDataAvailable failed".to_string());
            }
            if avail == 0 {
                break;
            }
            if body.len().saturating_add(avail as usize) > max_bytes {
                return Err(format!("Response exceeded {} byte safety limit", max_bytes));
            }
            let chunk_start = body.len();
            body.resize(chunk_start + avail as usize, 0);
            let mut read: u32 = 0;
            if unsafe {
                WinHttpReadData(
                    request,
                    body[chunk_start..].as_mut_ptr() as *mut c_void,
                    avail,
                    &mut read,
                )
            } == 0
            {
                return Err("WinHttpReadData failed".to_string());
            }
            body.truncate(chunk_start + read as usize);
        }

        Ok(body)
    }

    fn fetch_latest_release() -> Result<ReleaseInfo, String> {
        let json_bytes = http_get_bytes(GITHUB_LATEST_RELEASE_API, true, MAX_RELEASE_JSON_BYTES)?;
        let json = String::from_utf8(json_bytes)
            .map_err(|_| "GitHub release response is not valid UTF-8".to_string())?;
        parse_latest_release_json(&json)
    }

    fn download_and_apply_update(
        exe_path: &Path,
        release: &ReleaseInfo,
        original_args: &[String],
    ) -> Result<(), String> {
        let zip_url = release.windows_zip_url.as_deref().ok_or_else(|| {
            format!(
                "Release {} has no Windows .zip asset attached ({})",
                release.tag_name, release.html_url
            )
        })?;
        info!(
            "Updater: downloading {} from {}",
            release.asset_name.as_deref().unwrap_or("update package"),
            zip_url
        );
        let zip_bytes = http_get_bytes(zip_url, false, MAX_DOWNLOAD_ZIP_BYTES)?;
        let exe_bytes = extract_file_from_zip(&zip_bytes, "opencdi.exe")?;
        apply_executable_update(exe_path, &exe_bytes)?;

        let relaunch_args = build_relaunch_args(original_args);
        info!("Updater: launching updated executable {:?}", exe_path);
        std::process::Command::new(exe_path)
            .args(&relaunch_args)
            .spawn()
            .map_err(|e| format!("Updated binary saved, but relaunch failed: {}", e))?;

        crate::frontend::push_action(crate::frontend::GuiAction::Exit);
        Ok(())
    }

    fn show_message_box(owner_hwnd: usize, title: &str, text: &str, flags: u32) -> i32 {
        unsafe {
            let mut hwnd = owner_hwnd as *mut c_void;
            if !hwnd.is_null() && IsWindow(hwnd) == 0 {
                hwnd = ptr::null_mut();
            }
            MessageBoxW(hwnd, to_wide(text).as_ptr(), to_wide(title).as_ptr(), flags)
        }
    }

    pub fn spawn_startup_auto_update(current_version: &'static str, original_args: Vec<String>) {
        let Ok(exe_path) = std::env::current_exe() else {
            return;
        };
        if is_dev_build_path(&exe_path) {
            info!(
                "Updater: development build path {:?}; skipping startup auto-update check",
                exe_path
            );
            return;
        }
        let Some(guard) = try_begin_update() else {
            return;
        };
        let _ = std::thread::Builder::new()
            .name("opencdi-updater".to_string())
            .spawn(move || {
                let _guard = guard;
                let release = match fetch_latest_release() {
                    Ok(r) => r,
                    Err(e) => {
                        debug!("Updater: startup check skipped/failed ({})", e);
                        return;
                    }
                };
                match compare_with_release(current_version, release) {
                    UpdateCheck::UpToDate { current, latest } => {
                        info!("Updater: OpenCDi v{} is up to date (latest: {})", current, latest);
                    }
                    UpdateCheck::Available(rel) => {
                        info!(
                            "Updater: new version {} available (current v{}); installing automatically",
                            rel.tag_name, current_version
                        );
                        if let Err(e) = download_and_apply_update(&exe_path, &rel, &original_args) {
                            warn!("Updater: automatic update failed: {}", e);
                        }
                    }
                }
            });
    }

    pub fn spawn_manual_update_check(
        current_version: &'static str,
        original_args: Vec<String>,
        owner_hwnd: usize,
    ) {
        let Ok(exe_path) = std::env::current_exe() else {
            show_message_box(
                owner_hwnd,
                "OpenCDi - Update Check",
                "Unable to determine the running OpenCDi executable path.",
                MB_OK | MB_ICONWARNING,
            );
            return;
        };
        let Some(guard) = try_begin_update() else {
            show_message_box(
                owner_hwnd,
                "OpenCDi - Update Check",
                "An update check is already in progress. Please wait a moment.",
                MB_OK | MB_ICONINFORMATION,
            );
            return;
        };
        let _ = std::thread::Builder::new()
            .name("opencdi-manual-updater".to_string())
            .spawn(move || {
                let _guard = guard;
                let release = match fetch_latest_release() {
                    Ok(r) => r,
                    Err(e) => {
                        show_message_box(
                            owner_hwnd,
                            "OpenCDi - Update Check",
                            &format!(
                                "Could not check GitHub for updates:\n\n{}\n\nYou can also check manually at:\n{}",
                                e, GITHUB_RELEASES_PAGE
                            ),
                            MB_OK | MB_ICONWARNING,
                        );
                        return;
                    }
                };
                match compare_with_release(current_version, release) {
                    UpdateCheck::UpToDate { current, latest } => {
                        show_message_box(
                            owner_hwnd,
                            "OpenCDi - Update Check",
                            &format!(
                                "You are running the latest version of OpenCDi (v{}, GitHub tag {}).",
                                current, latest
                            ),
                            MB_OK | MB_ICONINFORMATION,
                        );
                    }
                    UpdateCheck::Available(rel) => {
                        let choice = show_message_box(
                            owner_hwnd,
                            "OpenCDi - Update Available",
                            &format!(
                                "OpenCDi {} is available (you are running v{}).\n\nDownload, install, and restart OpenCDi now?",
                                rel.tag_name, current_version
                            ),
                            MB_YESNO | MB_ICONQUESTION,
                        );
                        if choice == IDYES {
                            if let Err(e) = download_and_apply_update(&exe_path, &rel, &original_args) {
                                show_message_box(
                                    owner_hwnd,
                                    "OpenCDi - Update Failed",
                                    &format!(
                                        "Failed to install OpenCDi {}:\n\n{}\n\nManual download:\n{}",
                                        rel.tag_name, e, rel.html_url
                                    ),
                                    MB_OK | MB_ICONWARNING,
                                );
                            }
                        }
                    }
                }
            });
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    pub fn spawn_startup_auto_update(_current_version: &'static str, _original_args: Vec<String>) {}
    pub fn spawn_manual_update_check(
        _current_version: &'static str,
        _original_args: Vec<String>,
        _owner_hwnd: usize,
    ) {
    }
}

pub use platform::{spawn_manual_update_check, spawn_startup_auto_update};

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn build_test_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut zip = Vec::new();
        let mut central = Vec::new();

        for (name, data, deflate) in entries {
            let crc = crc32_ieee(data);
            let (method, payload): (u16, Vec<u8>) = if *deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(data).unwrap();
                (8, enc.finish().unwrap())
            } else {
                (0, data.to_vec())
            };

            let local_off = zip.len() as u32;
            let name_bytes = name.as_bytes();
            // Local file header (30 bytes)
            zip.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
            zip.extend_from_slice(&20u16.to_le_bytes()); // version needed
            zip.extend_from_slice(&0u16.to_le_bytes()); // flags
            zip.extend_from_slice(&method.to_le_bytes());
            zip.extend_from_slice(&0u32.to_le_bytes()); // mtime/mdate
            zip.extend_from_slice(&crc.to_le_bytes());
            zip.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(data.len() as u32).to_le_bytes());
            zip.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            zip.extend_from_slice(&0u16.to_le_bytes()); // extra len
            zip.extend_from_slice(name_bytes);
            zip.extend_from_slice(&payload);

            // Central directory header (46 bytes)
            central.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&method.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&crc.to_le_bytes());
            central.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&local_off.to_le_bytes());
            central.extend_from_slice(name_bytes);
        }

        let cd_offset = zip.len() as u32;
        let cd_size = central.len() as u32;
        zip.extend_from_slice(&central);

        // End of central directory (22 bytes)
        zip.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        zip.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        zip.extend_from_slice(&cd_size.to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes());
        zip
    }

    #[test]
    fn semver_parsing_and_comparison() {
        assert_eq!(
            parse_version("v0.4.3"),
            Some(Version {
                major: 0,
                minor: 4,
                patch: 3
            })
        );
        assert_eq!(
            parse_version("V1.2.10-rc1+meta"),
            Some(Version {
                major: 1,
                minor: 2,
                patch: 10
            })
        );
        assert_eq!(parse_version("0.4"), None);
        assert_eq!(parse_version("invalid"), None);

        assert!(is_newer_version("0.4.3", "v0.4.4"));
        assert!(is_newer_version("0.4.9", "v0.4.10"));
        assert!(is_newer_version("0.4.9", "v0.5.0"));
        assert!(!is_newer_version("0.4.4", "v0.4.4"));
        assert!(!is_newer_version("0.4.5", "v0.4.4"));
    }

    #[test]
    fn parse_github_latest_release_json_extracts_windows_x64_zip() {
        let json = r#"{
            "url": "https:\/\/api.github.com\/repos\/sigsantilio\/opencdi\/releases\/1",
            "html_url": "https:\/\/github.com\/sigsantilio\/opencdi\/releases\/tag\/v0.4.4",
            "tag_name": "v0.4.4",
            "author": { "login": "sigsantilio", "html_url": "https://github.com/sigsantilio" },
            "assets": [
                {
                    "name": "opencdi-v0.4.4-macos-universal.zip",
                    "browser_download_url": "https://github.com/sigsantilio/opencdi/releases/download/v0.4.4/opencdi-v0.4.4-macos-universal.zip"
                },
                {
                    "name": "opencdi-v0.4.4-libretro-windows-x64.zip",
                    "browser_download_url": "https://github.com/sigsantilio/opencdi/releases/download/v0.4.4/opencdi-v0.4.4-libretro-windows-x64.zip"
                },
                {
                    "name": "opencdi-v0.4.4-windows-x64.zip",
                    "browser_download_url": "https:\/\/github.com\/sigsantilio\/opencdi\/releases\/download\/v0.4.4\/opencdi-v0.4.4-windows-x64.zip"
                }
            ]
        }"#;

        let rel = parse_latest_release_json(json).expect("valid release json");
        assert_eq!(rel.tag_name, "v0.4.4");
        assert_eq!(
            rel.version,
            Version {
                major: 0,
                minor: 4,
                patch: 4
            }
        );
        assert_eq!(
            rel.html_url,
            "https://github.com/sigsantilio/opencdi/releases/tag/v0.4.4"
        );
        assert_eq!(
            rel.asset_name.as_deref(),
            Some("opencdi-v0.4.4-windows-x64.zip")
        );
        assert_eq!(
            rel.windows_zip_url.as_deref(),
            Some("https://github.com/sigsantilio/opencdi/releases/download/v0.4.4/opencdi-v0.4.4-windows-x64.zip")
        );
    }

    #[test]
    fn extract_file_from_zip_supports_store_and_deflate_and_verifies_crc() {
        let exe_payload = b"MZ\x90\x00fake-pe-payload-for-opencdi-updater-unit-test".repeat(32);
        let readme_payload = b"OpenCDi README";

        let zip_deflate = build_test_zip(&[
            ("README.txt", readme_payload, false),
            ("opencdi-v0.4.4/OpenCDi.exe", &exe_payload, true),
        ]);
        let extracted = extract_file_from_zip(&zip_deflate, "opencdi.exe").unwrap();
        assert_eq!(extracted, exe_payload);

        let zip_store = build_test_zip(&[("opencdi.exe", &exe_payload, false)]);
        let extracted_store = extract_file_from_zip(&zip_store, "opencdi.exe").unwrap();
        assert_eq!(extracted_store, exe_payload);

        assert!(extract_file_from_zip(&zip_store, "missing.exe").is_err());

        // Corrupt a payload byte inside the stored ZIP to verify CRC-32 rejection
        let mut corrupt = zip_store.clone();
        let idx = corrupt.windows(4).position(|w| w == b"fake").unwrap();
        corrupt[idx] ^= 0xFF;
        let err = extract_file_from_zip(&corrupt, "opencdi.exe").unwrap_err();
        assert!(err.contains("CRC-32"), "unexpected error: {}", err);
    }

    #[test]
    fn dev_build_path_detection() {
        assert!(is_dev_build_path(Path::new(
            r"C:\repo\opencdi\target\release\opencdi.exe"
        )));
        assert!(is_dev_build_path(Path::new(
            r"C:\repo\opencdi\target\debug\opencdi.exe"
        )));
        assert!(!is_dev_build_path(Path::new(
            r"C:\Games\OpenCDi\opencdi.exe"
        )));
        assert!(!is_dev_build_path(Path::new(
            r"C:\repo\release_package\opencdi.exe"
        )));
    }

    #[test]
    fn atomic_executable_swap_and_cleanup() {
        let dir = std::env::temp_dir().join(format!("opencdi-updater-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let exe_path = dir.join("opencdi.exe");
        std::fs::write(&exe_path, b"MZold-version-binary").unwrap();

        // Reject invalid (non-PE) bytes without touching existing exe
        assert!(apply_executable_update_with_min_size(&exe_path, b"not-a-pe", 8).is_err());
        assert_eq!(std::fs::read(&exe_path).unwrap(), b"MZold-version-binary");

        // Valid swap moves old -> .old and installs new -> opencdi.exe
        let new_bytes = b"MZnew-version-binary-0.4.4";
        apply_executable_update_with_min_size(&exe_path, new_bytes, 8).unwrap();
        assert_eq!(std::fs::read(&exe_path).unwrap(), new_bytes);
        assert_eq!(
            std::fs::read(old_executable_path(&exe_path)).unwrap(),
            b"MZold-version-binary"
        );

        // Next startup cleans up .old
        cleanup_old_executable(&exe_path);
        assert!(!old_executable_path(&exe_path).exists());

        let args = vec!["--console".to_string(), "game.cue".to_string()];
        let relaunch = build_relaunch_args(&args);
        assert_eq!(
            relaunch,
            vec![
                "--console".to_string(),
                "game.cue".to_string(),
                "--no-auto-update".to_string()
            ]
        );
        // Must not duplicate --no-auto-update
        assert_eq!(build_relaunch_args(&relaunch), relaunch);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
