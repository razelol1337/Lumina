// Import of bookmarks, history and cookies from other browsers.
// Supported: Chromium-family browsers (Chrome, Edge, Yandex, Opera, Brave, Vivaldi, Chromium) and Firefox.
use aes::cipher::{generic_array::GenericArray as AesBlock, BlockDecrypt};
use aes_gcm::{aead::{generic_array::GenericArray, Aead}, Aes256Gcm, KeyInit};
use base64::Engine;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptUnprotectData};

pub struct CookieRow {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub path: String,
    pub secure: bool,
    pub httponly: bool,
    pub expires: f64,
    pub samesite: i32, // -1 = unspecified, 0 = None, 1 = Lax, 2 = Strict
}

#[derive(Default)]
pub struct Collected {
    pub bookmarks: Vec<(String, String)>,
    pub history: Vec<(String, String)>,
    pub cookies: Vec<CookieRow>,
    pub skipped: usize,
    pub extensions: usize,
    pub cookies_locked: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Chromium,
    Firefox,
}

struct Profile {
    dir: PathBuf,
    kind: Kind,
    local_state: Option<PathBuf>,
}

const BROWSERS: &[(&str, &str)] = &[
    ("chrome", "Google Chrome"),
    ("edge", "Microsoft Edge"),
    ("yandex", "Яндекс Браузер"),
    ("opera", "Opera"),
    ("brave", "Brave"),
    ("vivaldi", "Vivaldi"),
    ("chromium", "Chromium"),
    ("firefox", "Mozilla Firefox"),
];

fn is_profile(d: &Path) -> bool {
    d.join("Bookmarks").is_file()
        || d.join("History").is_file()
        || d.join("Cookies").is_file()
        || d.join("Network").join("Cookies").is_file()
}

fn count_subdirs(dir: &Path) -> usize {
    fs::read_dir(dir).map(|rd| rd.flatten().filter(|e| e.path().is_dir()).count()).unwrap_or(0)
}

fn profiles_for(id: &str) -> Vec<Profile> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    let roaming = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default());
    if id == "firefox" {
        let mut out = Vec::new();
        if let Ok(rd) = fs::read_dir(roaming.join("Mozilla").join("Firefox").join("Profiles")) {
            let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|d| d.is_dir()).collect();
            dirs.sort();
            for d in dirs {
                if d.join("places.sqlite").is_file() || d.join("cookies.sqlite").is_file() {
                    out.push(Profile { dir: d, kind: Kind::Firefox, local_state: None });
                }
            }
        }
        return out;
    }
    let roots: Vec<PathBuf> = match id {
        "chrome" => vec![
            local.join("Google").join("Chrome").join("User Data"),
            local.join("Google").join("Chrome Beta").join("User Data"),
            local.join("Google").join("Chrome SxS").join("User Data"),
        ],
        "edge" => vec![local.join("Microsoft").join("Edge").join("User Data")],
        "yandex" => vec![local.join("Yandex").join("YandexBrowser").join("User Data")],
        "brave" => vec![local.join("BraveSoftware").join("Brave-Browser").join("User Data")],
        "vivaldi" => vec![local.join("Vivaldi").join("User Data")],
        "chromium" => vec![local.join("Chromium").join("User Data")],
        "opera" => vec![
            roaming.join("Opera Software").join("Opera Stable"),
            roaming.join("Opera Software").join("Opera GX Stable"),
        ],
        _ => vec![],
    };
    let mut out = Vec::new();
    for root in roots {
        if !root.is_dir() {
            continue;
        }
        let ls = root.join("Local State");
        let ls = if ls.is_file() { Some(ls) } else { None };
        let mut found: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = fs::read_dir(&root) {
            let mut dirs: Vec<(String, PathBuf)> = rd.flatten().filter(|e| e.path().is_dir()).map(|e| (e.file_name().to_string_lossy().to_string(), e.path())).collect();
            dirs.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, d) in dirs {
                if (name == "Default" || name.starts_with("Profile ")) && is_profile(&d) {
                    found.push(d);
                }
            }
        }
        if found.is_empty() && is_profile(&root) {
            found.push(root.clone());
        }
        for d in found {
            out.push(Profile { dir: d, kind: Kind::Chromium, local_state: ls.clone() });
        }
    }
    out
}

/// List of browsers installed on this machine (for the import UI).
pub fn detect() -> Vec<Value> {
    let mut out = Vec::new();
    for (id, name) in BROWSERS {
        let ps = profiles_for(id);
        if ps.is_empty() {
            continue;
        }
        let ext: usize = ps.iter().map(|p| count_subdirs(&p.dir.join("Extensions"))).sum();
        out.push(json!({"id": id, "name": name, "ext": ext}));
    }
    out
}

pub fn collect(id: &str) -> Collected {
    let mut c = Collected::default();
    let tmp = std::env::temp_dir().join(format!("lumina_import_{}", std::process::id()));
    let _ = fs::create_dir_all(&tmp);
    let mut n = 0u32;
    for p in profiles_for(id) {
        match p.kind {
            Kind::Chromium => {
                c.extensions += count_subdirs(&p.dir.join("Extensions"));
                chromium_bookmarks(&p.dir.join("Bookmarks"), &mut c.bookmarks);
                chromium_history(&p.dir.join("History"), &tmp, &mut n, &mut c.history);
                let candidates = [p.dir.join("Network").join("Cookies"), p.dir.join("Cookies")];
                if let Some(path) = candidates.iter().find(|x| x.is_file()) {
                    chromium_cookies(path, p.local_state.as_deref(), &tmp, &mut n, &mut c.cookies, &mut c.skipped, &mut c.cookies_locked);
                }
            }
            Kind::Firefox => {
                firefox_places(&p.dir.join("places.sqlite"), &tmp, &mut n, &mut c.bookmarks, &mut c.history);
                let ck = p.dir.join("cookies.sqlite");
                if ck.is_file() {
                    firefox_cookies(&ck, &tmp, &mut n, &mut c.cookies);
                }
            }
        }
    }
    let _ = fs::remove_dir_all(&tmp);
    c
}

fn now_secs() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Copy a (possibly locked / WAL-mode) SQLite database to a temp file and open it.
/// Err(()) means the database exists but cannot be read right now (e.g. exclusively locked by a running browser).
fn open_copy(src: &Path, tmp: &Path, n: &mut u32) -> Result<Connection, ()> {
    if !src.is_file() {
        return Err(());
    }
    *n += 1;
    let dst = tmp.join(format!("db{}.sqlite", *n));
    if fs::copy(src, &dst).is_ok() {
        for ext in ["-wal", "-shm"] {
            let s = PathBuf::from(format!("{}{}", src.display(), ext));
            if s.is_file() {
                let _ = fs::copy(&s, PathBuf::from(format!("{}{}", dst.display(), ext)));
            }
        }
        if let Ok(c) = Connection::open(&dst) {
            return Ok(c);
        }
    }
    Connection::open_with_flags(src, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| ())
}

fn chromium_bookmarks(path: &Path, out: &mut Vec<(String, String)>) {
    let Ok(bytes) = fs::read(path) else { return };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else { return };
    fn walk(n: &Value, out: &mut Vec<(String, String)>) {
        if n["type"].as_str() == Some("url") {
            if let Some(u) = n["url"].as_str() {
                if u.starts_with("http://") || u.starts_with("https://") {
                    let name = n["name"].as_str().filter(|s| !s.is_empty()).unwrap_or(u);
                    out.push((name.to_string(), u.to_string()));
                }
            }
            return;
        }
        if let Some(ch) = n["children"].as_array() {
            for c in ch {
                walk(c, out);
            }
        }
    }
    if let Some(roots) = v["roots"].as_object() {
        for (_, r) in roots {
            walk(r, out);
        }
    }
}

fn chromium_history(db: &Path, tmp: &Path, n: &mut u32, out: &mut Vec<(String, String)>) {
    let Ok(conn) = open_copy(db, tmp, n) else { return };
    let Ok(mut stmt) = conn.prepare("SELECT url, COALESCE(title,'') FROM urls ORDER BY last_visit_time DESC LIMIT 500") else { return };
    let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) else { return };
    for (url, title) in rows.flatten() {
        if url.starts_with("http://") || url.starts_with("https://") {
            out.push((title, url));
        }
    }
}

fn firefox_places(db: &Path, tmp: &Path, n: &mut u32, bookmarks: &mut Vec<(String, String)>, history: &mut Vec<(String, String)>) {
    let Ok(conn) = open_copy(db, tmp, n) else { return };
    if let Ok(mut stmt) = conn.prepare("SELECT COALESCE(b.title, p.url), p.url FROM moz_bookmarks b JOIN moz_places p ON p.id = b.fk WHERE b.type = 1 AND p.url LIKE 'http%' ORDER BY b.dateAdded DESC LIMIT 2000") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
            for (name, url) in rows.flatten() {
                bookmarks.push((name, url));
            }
        }
    }
    if let Ok(mut stmt) = conn.prepare("SELECT COALESCE(title, ''), url FROM moz_places WHERE url LIKE 'http%' ORDER BY COALESCE(last_visit_date, 0) DESC LIMIT 500") {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
            for (title, url) in rows.flatten() {
                history.push((title, url));
            }
        }
    }
}

fn firefox_cookies(db: &Path, tmp: &Path, n: &mut u32, out: &mut Vec<CookieRow>) {
    let Ok(conn) = open_copy(db, tmp, n) else { return };
    let now = now_secs();
    let Ok(mut stmt) = conn.prepare("SELECT name, value, host, path, expiry, isSecure, isHttpOnly, sameSite FROM moz_cookies") else { return };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1).unwrap_or_default(),
            r.get::<_, String>(2)?,
            r.get::<_, String>(3).unwrap_or_else(|_| "/".into()),
            r.get::<_, i64>(4).unwrap_or(0),
            r.get::<_, i64>(5).unwrap_or(0),
            r.get::<_, i64>(6).unwrap_or(0),
            r.get::<_, i64>(7).unwrap_or(-1),
        ))
    }) else { return };
    for (name, value, host, path, expiry, secure, httponly, samesite) in rows.flatten() {
        let expires = if expiry <= 0 { -1.0 } else { expiry as f64 };
        if expires > 0.0 && expires < now {
            continue;
        }
        if name.is_empty() || host.is_empty() {
            continue;
        }
        out.push(CookieRow {
            name,
            value,
            domain: host,
            path: if path.is_empty() { "/".into() } else { path },
            secure: secure != 0,
            httponly: httponly != 0,
            expires,
            samesite: match samesite { 0 => 0, 1 => 1, 2 => 2, _ => -1 },
        });
    }
}

fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&input, None, None, None, None, 0, &mut out).ok()?;
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
        Some(v)
    }
}

/// AES-256 key from "<Browser>\Local State" → os_crypt.encrypted_key (DPAPI-protected).
fn local_state_key(path: &Path) -> Option<[u8; 32]> {
    let v: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    let b64 = v["os_crypt"]["encrypted_key"].as_str()?;
    let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let data = raw.strip_prefix(b"DPAPI")?;
    let key = dpapi_unprotect(data)?;
    if key.len() == 32 {
        let mut k = [0u8; 32];
        k.copy_from_slice(&key);
        Some(k)
    } else {
        None
    }
}

/// Very old Chromium (and some forks): AES-128-CBC with the hard-coded "peanuts" key, IV = 16 spaces.
fn legacy_cbc(ct: &[u8]) -> Option<Vec<u8>> {
    if ct.is_empty() || ct.len() % 16 != 0 {
        return None;
    }
    let mut m = <Hmac<Sha1> as Mac>::new_from_slice(b"peanuts").ok()?;
    m.update(b"saltysalt");
    let dk = m.finalize().into_bytes();
    let cipher = aes::Aes128::new_from_slice(&dk[..16]).ok()?;
    let mut prev = [0x20u8; 16];
    let mut out = Vec::with_capacity(ct.len());
    for chunk in ct.chunks(16) {
        let mut block = AesBlock::clone_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        for i in 0..16 {
            out.push(block[i] ^ prev[i]);
        }
        prev.copy_from_slice(chunk);
    }
    // PKCS#7 unpad
    let pad = *out.last()? as usize;
    if pad == 0 || pad > 16 || pad > out.len() || !out[out.len() - pad..].iter().all(|&b| b == pad as u8) {
        return None;
    }
    out.truncate(out.len() - pad);
    Some(out)
}

fn decrypt_cookie_value(enc: &[u8], host: &str, key: Option<&[u8; 32]>) -> Option<String> {
    let plain: Vec<u8> = if enc.starts_with(b"v10") || enc.starts_with(b"v11") {
        let ct = &enc[3..];
        let mut res: Option<Vec<u8>> = None;
        if let Some(k) = key {
            let cipher = Aes256Gcm::new_from_slice(k).ok()?;
            // Yandex Browser: random 12-byte nonce stored right after the "v10" prefix.
            if ct.len() > 28 {
                if let Ok(p) = cipher.decrypt(GenericArray::from_slice(&ct[..12]), &ct[12..]) {
                    res = Some(p);
                }
            }
            // Chromium: fixed 12-byte nonce (spaces in recent builds, zeroes in older ones).
            if res.is_none() {
                for nonce in [[0x20u8; 12], [0x00u8; 12]] {
                    if let Ok(p) = cipher.decrypt(GenericArray::from_slice(&nonce), ct) {
                        res = Some(p);
                        break;
                    }
                }
            }
        }
        if res.is_none() {
            res = legacy_cbc(ct);
        }
        res?
    } else if enc.starts_with(b"v20") || enc.starts_with(b"v21") {
        // App-Bound Encryption (Chrome 127+, Edge): can only be decrypted by the browser's elevation service.
        return None;
    } else {
        // Very old Chromium: raw DPAPI blob.
        dpapi_unprotect(enc)?
    };
    // Chromium DB v24+ prefixes the plaintext with SHA-256(host_key).
    let hash = Sha256::digest(host.as_bytes());
    let plain = if plain.len() >= 32 && plain[..32] == hash[..] { plain[32..].to_vec() } else { plain };
    Some(String::from_utf8_lossy(&plain).into_owned())
}

fn chromium_cookies(db: &Path, local_state: Option<&Path>, tmp: &Path, n: &mut u32, out: &mut Vec<CookieRow>, skipped: &mut usize, locked: &mut bool) {
    let conn = match open_copy(db, tmp, n) {
        Ok(c) => c,
        Err(()) => {
            *locked = true;
            return;
        }
    };
    let key = local_state.and_then(local_state_key);
    let now = now_secs();
    let Ok(mut stmt) = conn.prepare("SELECT host_key, name, value, encrypted_value, path, expires_utc, is_secure, is_httponly, samesite FROM cookies") else { return };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2).unwrap_or_default(),
            r.get::<_, Vec<u8>>(3).unwrap_or_default(),
            r.get::<_, String>(4).unwrap_or_else(|_| "/".into()),
            r.get::<_, i64>(5).unwrap_or(0),
            r.get::<_, i64>(6).unwrap_or(0),
            r.get::<_, i64>(7).unwrap_or(0),
            r.get::<_, i64>(8).unwrap_or(-1),
        ))
    }) else { return };
    for (host, name, value, enc, path, expires_utc, secure, httponly, samesite) in rows.flatten() {
        let expires = if expires_utc <= 0 { -1.0 } else { expires_utc as f64 / 1_000_000.0 - 11_644_473_600.0 };
        if expires > 0.0 && expires < now {
            continue;
        }
        let val = if !value.is_empty() {
            Some(value)
        } else if enc.is_empty() {
            Some(String::new())
        } else {
            decrypt_cookie_value(&enc, &host, key.as_ref())
        };
        let Some(val) = val else { *skipped += 1; continue };
        if name.is_empty() || host.is_empty() {
            continue;
        }
        out.push(CookieRow {
            name,
            value: val,
            domain: host,
            path: if path.is_empty() { "/".into() } else { path },
            secure: secure != 0,
            httponly: httponly != 0,
            expires,
            samesite: match samesite { 0 => 0, 1 => 1, 2 => 2, _ => -1 },
        });
    }
}
