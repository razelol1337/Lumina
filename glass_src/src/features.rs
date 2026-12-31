// Extra browser features: hotkeys, passwords, content scripts, extensions, external browsers,
// startup registration, default-browser registration, themes and profile archive helpers.
use base64::Engine as _;
use serde_json::{json, Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
};
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, BrowserExtensionEnableCompletedHandler,
    BrowserExtensionRemoveCompletedHandler, Microsoft::Web::WebView2::Win32::{ICoreWebView2Profile6, ICoreWebView2Profile7, ICoreWebView2_13},
    ProfileAddBrowserExtensionCompletedHandler,
    ProfileGetBrowserExtensionsCompletedHandler, take_pwstr,
};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{CRYPT_INTEGER_BLOB, CryptProtectData, CryptUnprotectData};
use windows::core::{HSTRING, Interface, PWSTR};
use wry::{WebView, WebViewExtWindows};

pub static CAPTURING: AtomicBool = AtomicBool::new(false);

/* ---------------- customizable hotkeys ---------------- */

pub const HK_DEFAULTS: &[(&str, &str)] = &[
    ("new", "Ctrl+T"),
    ("closecur", "Ctrl+W"),
    ("next", "Ctrl+Tab"),
    ("prev", "Ctrl+Shift+Tab"),
    ("addr", "Ctrl+L"),
    ("reload", "Ctrl+R"),
    ("star", "Ctrl+D"),
    ("book", "Ctrl+Shift+B"),
    ("hist", "Ctrl+H"),
    ("down", "Ctrl+J"),
    ("cookies", "Ctrl+Shift+K"),
    ("find", "Ctrl+F"),
    ("focus", "Ctrl+Shift+F"),
    ("set", "Ctrl+,"),
    ("help", "F1"),
    ("incognito", "Ctrl+Shift+N"),
    ("tabsearch", "Ctrl+Shift+A"),
    ("vtabs", "Ctrl+Shift+E"),
    ("reader", "Ctrl+Shift+R"),
    ("zoomin", "Ctrl+="),
    ("zoomout", "Ctrl+-"),
    ("zoomreset", "Ctrl+0"),
];

#[derive(Clone)]
pub struct Bind {
    pub action: &'static str,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: u32,
}

fn key_code(tok: &str) -> Option<u32> {
    let t = tok.trim();
    if t.is_empty() { return None; }
    if t.chars().count() == 1 {
        let c = t.chars().next()?.to_ascii_uppercase();
        if c.is_ascii_alphanumeric() { return Some(c as u32); }
        return match c {
            ',' => Some(0xBC), '-' => Some(0xBD), '=' => Some(0xBB), '.' => Some(0xBE),
            '/' => Some(0xBF), ';' => Some(0xBA), '\'' => Some(0xDE), '[' => Some(0xDB),
            ']' => Some(0xDD), '`' => Some(0xC0), '\\' => Some(0xDC), ' ' => Some(0x20),
            _ => None,
        };
    }
    let l = t.to_ascii_lowercase();
    if let Some(n) = l.strip_prefix('f').and_then(|x| x.parse::<u32>().ok()) {
        if (1..=12).contains(&n) { return Some(0x6F + n); }
    }
    Some(match l.as_str() {
        "tab" => 0x09, "enter" => 0x0D, "space" | "spacebar" => 0x20, "esc" | "escape" => 0x1B,
        "backspace" => 0x08, "insert" | "ins" => 0x2D, "delete" | "del" => 0x2E,
        "home" => 0x24, "end" => 0x23, "pageup" | "pgup" => 0x21, "pagedown" | "pgdn" => 0x22,
        "left" | "arrowleft" => 0x25, "up" | "arrowup" => 0x26, "right" | "arrowright" => 0x27, "down" | "arrowdown" => 0x28,
        "plus" => 0xBB, "minus" => 0xBD, "comma" => 0xBC,
        _ => return None,
    })
}

pub fn parse_combo(s: &str) -> Option<(bool, bool, bool, u32)> {
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut key: Option<u32> = None;
    for part in s.split('+') {
        let p = part.trim();
        if p.is_empty() { continue; }
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "alt" => alt = true,
            "shift" => shift = true,
            _ => key = key_code(p),
        }
    }
    key.map(|k| (ctrl, alt, shift, k))
}

/// Merge the user's saved key map over the defaults (missing/invalid entries fall back to the default).
pub fn merged_keys(cfg: &Value) -> Value {
    let mut m = Map::new();
    for (act, def) in HK_DEFAULTS {
        let v = cfg["keys"][act].as_str().filter(|s| parse_combo(s).is_some()).unwrap_or(def);
        m.insert((*act).to_string(), json!(v));
    }
    Value::Object(m)
}

pub fn binds_from_cfg(cfg: &Value) -> Vec<Bind> {
    let mut out = Vec::new();
    for (act, def) in HK_DEFAULTS {
        let combo = cfg["keys"][act].as_str().filter(|s| parse_combo(s).is_some()).unwrap_or(def);
        if let Some((ctrl, alt, shift, key)) = parse_combo(combo) {
            out.push(Bind { action: act, ctrl, alt, shift, key });
        }
    }
    out
}

/* ---------------- theme / system helpers ---------------- */

pub fn ps_run(script: &str) -> Option<String> {
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
        .output()
        .ok()?;
    if !out.status.success() { return None; }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn system_light() -> bool {
    let script = "try { (Get-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize' -Name AppsUseLightTheme -ErrorAction Stop).AppsUseLightTheme } catch { 0 }";
    ps_run(script).map(|s| s.trim() == "1").unwrap_or(false)
}

pub fn resolve_theme(cfg: &Value) -> &'static str {
    match cfg["theme"].as_str() {
        Some("light") => "light",
        Some("dark") => "dark",
        _ => if system_light() { "light" } else { "dark" },
    }
}

fn sq(s: &str) -> String { s.replace('\'', "''") }

/* ---------------- startup / default browser / external browsers ---------------- */

/// Run a PowerShell script from a temp `.ps1` file. `-Command` mangles embedded double quotes,
/// so anything containing quotes has to go through a file.
pub fn ps_file_res(script: &str) -> std::result::Result<String, String> {
    let path = std::env::temp_dir().join(format!("lumina-{}-{}.ps1", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    // UTF-8 with BOM: Windows PowerShell 5.1 reads BOM-less .ps1 files in the ANSI code page, which
    // would corrupt non-ASCII paths (e.g. a Cyrillic user name in the exe path).
    let mut bytes = vec![0xEFu8, 0xBB, 0xBF];
    bytes.extend_from_slice(script.as_bytes());
    fs::write(&path, bytes).map_err(|e| e.to_string())?;
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&path)
        .output()
        .map_err(|e| e.to_string());
    let _ = fs::remove_file(&path);
    let out = out?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let msg = err.lines().find(|l| !l.trim().is_empty()).unwrap_or("powershell error").trim().to_string();
        return Err(msg.chars().take(180).collect());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn ps_file(script: &str) -> Option<String> { ps_file_res(script).ok() }

pub fn set_autostart(on: bool) {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let script = if on {
        format!(
            "$ErrorActionPreference='Stop'\n$k='HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run'\nNew-Item -Path $k -Force | Out-Null\n$exe='{exe}'\nSet-ItemProperty -Path $k -Name 'Lumina' -Value ('\"' + $exe + '\" --autostart')\n",
            exe = sq(&exe)
        )
    } else {
        "$k='HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run'\nRemove-ItemProperty -Path $k -Name 'Lumina' -ErrorAction SilentlyContinue\n".to_string()
    };
    let _ = ps_file(&script);
}

/// Register Lumina as a StartMenuInternet client + http/https handler for the current user and open
/// the Windows "Default apps" page (Windows 10/11 do not let apps silently take over the default).
pub fn register_default_browser() -> String {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
    let tmpl = r#"$ErrorActionPreference='Stop'
$exe='__EXE__'
if (-not (Test-Path -LiteralPath $exe)) { throw ('exe not found: ' + $exe) }
$cmd = '"' + $exe + '" "%1"'
$icon = '"' + $exe + '",0'
$prog = 'HKCU:\Software\Classes\LuminaHTML'
New-Item -Path ($prog + '\shell\open\command') -Force | Out-Null
New-Item -Path ($prog + '\DefaultIcon') -Force | Out-Null
Set-Item -Path $prog -Value 'Lumina Document'
Set-ItemProperty -Path $prog -Name 'ApplicationName' -Value 'Lumina'
Set-ItemProperty -Path $prog -Name 'ApplicationDescription' -Value 'Lumina browser'
Set-ItemProperty -Path $prog -Name 'ApplicationIcon' -Value $icon
Set-Item -Path ($prog + '\DefaultIcon') -Value $icon
Set-Item -Path ($prog + '\shell\open\command') -Value $cmd
$app = 'HKCU:\Software\Clients\StartMenuInternet\Lumina'
$cap = $app + '\Capabilities'
New-Item -Path ($cap + '\URLAssociations') -Force | Out-Null
New-Item -Path ($cap + '\FileAssociations') -Force | Out-Null
New-Item -Path ($app + '\shell\open\command') -Force | Out-Null
New-Item -Path ($app + '\DefaultIcon') -Force | Out-Null
Set-Item -Path $app -Value 'Lumina'
Set-ItemProperty -Path $app -Name 'DefaultIcon' -Value $icon
Set-Item -Path ($app + '\shell\open\command') -Value $cmd
Set-ItemProperty -Path $cap -Name 'ApplicationName' -Value 'Lumina'
Set-ItemProperty -Path $cap -Name 'ApplicationDescription' -Value 'Lumina browser'
Set-ItemProperty -Path $cap -Name 'ApplicationIcon' -Value $icon
Set-ItemProperty -Path ($cap + '\URLAssociations') -Name 'http' -Value 'LuminaHTML'
Set-ItemProperty -Path ($cap + '\URLAssociations') -Name 'https' -Value 'LuminaHTML'
Set-ItemProperty -Path ($cap + '\FileAssociations') -Name '.html' -Value 'LuminaHTML'
Set-ItemProperty -Path ($cap + '\FileAssociations') -Name '.htm' -Value 'LuminaHTML'
New-Item -Path 'HKCU:\Software\RegisteredApplications' -Force | Out-Null
Set-ItemProperty -Path 'HKCU:\Software\RegisteredApplications' -Name 'Lumina' -Value 'Software\Clients\StartMenuInternet\Lumina\Capabilities'
try { Start-Process 'ms-settings:defaultapps?registeredAppUser=Lumina' } catch { try { Start-Process 'ms-settings:defaultapps' } catch {} }
Write-Output 'ok'
"#;
    let script = tmpl.replace("__EXE__", &sq(&exe));
    match ps_file_res(&script) {
        Ok(_) => "Lumina зарегистрирована как браузер. В открывшемся окне «Приложения по умолчанию» найдите Lumina (или «Выбрать приложение по умолчанию» → Lumina) и нажмите «Сделать по умолчанию».".to_string(),
        Err(e) => format!("Не удалось зарегистрировать Lumina: {}", e),
    }
}

pub fn open_external(url: &str, choice: &str, browsers: &[Value]) {
    if choice.is_empty() || choice == "lumina" { return; }
    if choice == "system" {
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &format!("Start-Process '{}'", sq(url))])
            .spawn();
        return;
    }
    if let Some(b) = browsers.iter().find(|b| b["id"].as_str() == Some(choice)) {
        if let Some(p) = b["path"].as_str() {
            let _ = Command::new(p).arg(url).spawn();
        }
    }
}

/* ---------------- dialogs ---------------- */

pub fn pick_folder(title: &str) -> Option<String> {
    let script = format!(
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description='{}'; if($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK){{ Write-Output $d.SelectedPath }}",
        sq(title)
    );
    let out = Command::new("powershell").args(["-NoProfile", "-STA", "-Command", &script]).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

pub fn pick_file(title: &str, filter: &str) -> Option<String> {
    let script = format!(
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; $d=New-Object System.Windows.Forms.OpenFileDialog; $d.Title='{}'; $d.Filter='{}'; if($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK){{ Write-Output $d.FileName }}",
        sq(title), sq(filter)
    );
    let out = Command::new("powershell").args(["-NoProfile", "-STA", "-Command", &script]).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

/* ---------------- passwords (DPAPI-encrypted at rest) ---------------- */

#[derive(Clone)]
pub struct PwItem {
    pub id: u64,
    pub site: String,
    pub username: String,
    pub password: String,
    pub updated: u64,
}

pub fn dpapi_protect(data: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(&input, None, None, None, None, 0, &mut out).ok()?;
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
        Some(v)
    }
}

pub fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&input, None, None, None, None, 0, &mut out).ok()?;
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData as *mut core::ffi::c_void)));
        Some(v)
    }
}

pub fn normalize_site(s: &str) -> String {
    let s = s.trim().to_ascii_lowercase();
    let s = s.split("://").nth(1).unwrap_or(&s);
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let s = s.split(':').next().unwrap_or("");
    s.trim_start_matches("www.").to_string()
}

pub fn host_matches(site: &str, host: &str) -> bool {
    let a = normalize_site(site);
    let b = normalize_site(host);
    if a.is_empty() || b.is_empty() { return false; }
    a == b || b.ends_with(&format!(".{a}")) || a.ends_with(&format!(".{b}"))
}

pub fn load_passwords(path: &Path) -> Vec<PwItem> {
    let Ok(bytes) = fs::read(path) else { return Vec::new() };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else { return Vec::new() };
    let mut out = Vec::new();
    for it in v["items"].as_array().cloned().unwrap_or_default() {
        let site = it["site"].as_str().unwrap_or("").to_string();
        let username = it["username"].as_str().unwrap_or("").to_string();
        let enc = it["password_enc"].as_str().unwrap_or("");
        let raw = base64::engine::general_purpose::STANDARD.decode(enc).ok();
        let password = raw.and_then(|b| dpapi_unprotect(&b)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        if site.is_empty() || password.is_empty() { continue; }
        out.push(PwItem {
            id: it["id"].as_u64().unwrap_or(0),
            site,
            username,
            password,
            updated: it["updated"].as_u64().unwrap_or(0),
        });
    }
    out
}

pub fn save_passwords(path: &Path, items: &[PwItem]) {
    let mut arr = Vec::new();
    for p in items {
        let Some(enc) = dpapi_protect(p.password.as_bytes()) else { continue };
        arr.push(json!({
            "id": p.id,
            "site": p.site,
            "username": p.username,
            "password_enc": base64::engine::general_purpose::STANDARD.encode(enc),
            "updated": p.updated,
        }));
    }
    let _ = fs::write(path, json!({"items": arr}).to_string());
}

pub fn pw_json(items: &[PwItem]) -> Value {
    json!(items.iter().map(|p| json!({
        "id": p.id, "site": p.site, "username": p.username, "password": p.password, "updated": p.updated
    })).collect::<Vec<_>>())
}

pub fn pw_upsert(items: &mut Vec<PwItem>, site: &str, username: &str, password: &str, updated: u64) -> bool {
    let site = normalize_site(site);
    if site.is_empty() || password.is_empty() { return false; }
    if let Some(p) = items.iter_mut().find(|p| p.site == site && p.username == username) {
        if p.password == password { return false; }
        p.password = password.to_string();
        p.updated = updated;
        return true;
    }
    let id = items.iter().map(|p| p.id).max().unwrap_or(0) + 1;
    items.push(PwItem { id, site, username: username.to_string(), password: password.to_string(), updated });
    true
}

/* ---------------- content script: password autofill/save + video resume ---------------- */

pub const CONTENT_JS: &str = r#"(() => {
  if (window.top !== window) return;
  if (!/^https?:$/.test(location.protocol)) return;
  const CFG = () => (window.__lumCfg || {});
  let host = null, root = null, pop = null, toastEl = null, creds = [], targetPw = null, targetUser = null, hideT = 0, toastT = 0;

  function ui() {
    if (root && host && host.isConnected) return root;
    host = document.createElement('div');
    host.id = '__lum_ui_root';
    host.style.cssText = 'position:fixed;inset:0;z-index:2147483647;pointer-events:none;';
    root = host.attachShadow({ mode: 'open' });
    root.innerHTML = '<style>'
      + '.pop{position:fixed;min-width:230px;max-width:340px;padding:6px;border-radius:14px;background:rgba(20,20,25,.96);border:1px solid rgba(255,255,255,.18);border-top-color:rgba(255,255,255,.45);box-shadow:0 18px 48px rgba(0,0,0,.6);font:13px "Segoe UI",system-ui,sans-serif;color:#fff;pointer-events:auto;display:none;backdrop-filter:blur(20px)}'
      + '.pop.show{display:block;animation:lpop .22s cubic-bezier(.16,1,.3,1)}@keyframes lpop{from{opacity:0;transform:translateY(-6px) scale(.97)}to{opacity:1;transform:none}}'
      + '.ttl{font-size:11px;opacity:.55;padding:4px 8px 5px;display:flex;align-items:center;gap:6px}'
      + '.it{display:flex;align-items:center;gap:9px;width:100%;padding:8px 9px;border:0;border-radius:9px;background:transparent;color:#fff;cursor:pointer;text-align:left;font:inherit}'
      + '.it:hover{background:rgba(255,255,255,.12)}.av{width:24px;height:24px;border-radius:50%;display:grid;place-items:center;background:rgba(255,255,255,.14);font-size:11px;flex:none}'
      + '.it b{display:block;font-weight:600;font-size:12.5px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}.it span{display:block;font-size:11px;opacity:.5}'
      + '.toast{position:fixed;right:18px;bottom:18px;max-width:340px;display:none;align-items:center;gap:10px;padding:10px 12px;border-radius:13px;background:rgba(20,20,25,.96);border:1px solid rgba(255,255,255,.18);border-top-color:rgba(255,255,255,.45);box-shadow:0 18px 48px rgba(0,0,0,.6);color:#fff;font:13px "Segoe UI",system-ui,sans-serif;pointer-events:auto}'
      + '.toast.show{display:flex;animation:lpop .25s cubic-bezier(.16,1,.3,1)}.toast button{border:0;border-radius:8px;padding:5px 9px;background:rgba(255,255,255,.14);color:#fff;cursor:pointer;font:inherit;font-size:12px}'
      + '</style><div class="pop" id="pop"></div><div class="toast" id="toast"></div>';
    (document.documentElement || document.body).appendChild(host);
    pop = root.getElementById('pop');
    toastEl = root.getElementById('toast');
    return root;
  }
  function post(o) { try { window.ipc.postMessage('LUMINA_PW|' + JSON.stringify(o)); } catch (e) {} }
  function nativeSet(el, v) {
    try { Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, v); } catch (e) { el.value = v; }
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }

  /* ---------- password manager ---------- */
  function visible(el) { return !!(el && (el.offsetWidth || el.offsetHeight || el.getClientRects().length)); }
  function pwInputs() { return [...document.querySelectorAll('input[type=password]')].filter(visible); }
  function userFor(pw) {
    const f = pw.form || pw.closest('form');
    const sel = 'input[type=text],input[type=email],input[type=tel],input[type=number],input:not([type])';
    let list = [...(f || document).querySelectorAll(sel)].filter(visible);
    if (!f) {
      const pr = pw.getBoundingClientRect();
      list = list.filter(i => { const r = i.getBoundingClientRect(); return r.top <= pr.top + 90 && r.bottom >= pr.top - 280; });
    }
    let best = null;
    for (const i of list) { if (i.compareDocumentPosition(pw) & Node.DOCUMENT_POSITION_FOLLOWING) best = i; }
    return best || list[list.length - 1] || null;
  }
  function hidePop() { if (pop) pop.classList.remove('show'); }
  function placePop(el) {
    const r = (el || targetPw || targetUser).getBoundingClientRect();
    pop.style.left = Math.max(8, Math.min(r.left, innerWidth - 300)) + 'px';
    pop.style.top = Math.min(innerHeight - 120, r.bottom + 6) + 'px';
  }
  function fill(c, pw, user) {
    if (!pw) return;
    if (user && c.username) nativeSet(user, c.username);
    nativeSet(pw, c.password);
    hidePop();
  }
  window.__lumPwOffer = (list, autofill) => {
    creds = Array.isArray(list) ? list : [];
    if (!creds.length) return;
    const pw = targetPw && targetPw.isConnected ? targetPw : pwInputs()[0];
    if (!pw) return;
    const user = targetUser && targetUser.isConnected ? targetUser : userFor(pw);
    if (autofill && creds.length === 1 && !pw.value && (!user || !user.value)) { fill(creds[0], pw, user); return; }
    ui();
    pop.innerHTML = '<div class="ttl">Lumina · сохранённые пароли</div>';
    creds.forEach(c => {
      const b = document.createElement('button');
      b.type = 'button'; b.className = 'it';
      const av = document.createElement('span'); av.className = 'av'; av.textContent = (c.username || '?')[0].toUpperCase();
      const box = document.createElement('div');
      const nm = document.createElement('b'); nm.textContent = c.username || '(без имени)';
      const dots = document.createElement('span'); dots.textContent = '••••••••';
      box.append(nm, dots); b.append(av, box);
      b.addEventListener('mousedown', e => e.preventDefault());
      b.addEventListener('click', e => { e.preventDefault(); e.stopPropagation(); fill(c, pw, user); });
      pop.append(b);
    });
    const ae = document.activeElement;
    placePop(ae && ae.matches && ae.matches('input') ? ae : (targetPw || pw));
    pop.classList.add('show');
  };
  document.addEventListener('focusin', e => {
    const t = e.target;
    if (!(t instanceof HTMLInputElement)) return;
    clearTimeout(hideT);
    if (t.type === 'password') { targetPw = t; targetUser = userFor(t); }
    else if (t.matches('input[type=text],input[type=email],input[type=tel],input:not([type])')) {
      const pw = pwInputs().find(p => userFor(p) === t);
      if (!pw) return;
      targetPw = pw; targetUser = t;
    } else return;
    post({ type: 'need', host: location.hostname });
  }, true);
  document.addEventListener('focusout', () => { clearTimeout(hideT); hideT = setTimeout(hidePop, 180); }, true);
  document.addEventListener('mousedown', e => { if (pop && !(e.composedPath && e.composedPath().includes(pop))) hidePop(); }, true);
  document.addEventListener('keydown', e => { if (e.key === 'Escape') hidePop(); }, true);
  window.addEventListener('scroll', hidePop, true);
  window.addEventListener('resize', hidePop);

  let lastCap = 0, lastKey = '';
  function capture() {
    if (!CFG().save_pw) return;
    const pw = pwInputs().find(p => p.value);
    if (!pw) return;
    const user = userFor(pw);
    const u = user ? user.value.trim() : '';
    const p = pw.value;
    if (!p) return;
    const k = u + '\u0001' + p, now = Date.now();
    if (k === lastKey && now - lastCap < 5000) return;
    lastCap = now; lastKey = k;
    post({ type: 'save', host: location.hostname, username: u, password: p });
  }
  document.addEventListener('submit', () => { setTimeout(capture, 20); }, true);
  document.addEventListener('click', e => {
    const t = e.target;
    if (t && t.closest && t.closest('button,input[type=submit]')) setTimeout(capture, 40);
  }, true);
  document.addEventListener('keydown', e => {
    if (e.key === 'Enter' && e.target && e.target.type === 'password') setTimeout(capture, 40);
  }, true);

  /* ---------- resume video where you left off ---------- */
  const seen = new WeakSet();
  function fmtT(s) { s = Math.floor(s); const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), x = s % 60; return (h ? h + ':' + String(m).padStart(2, '0') : m) + ':' + String(x).padStart(2, '0'); }
  function keyFor() { return 'lumina:pos:' + location.origin + location.pathname + location.search; }
  function showToast(text, actionLabel, action) {
    ui();
    toastEl.innerHTML = '';
    const sp = document.createElement('span'); sp.textContent = text;
    const b = document.createElement('button'); b.type = 'button'; b.textContent = actionLabel;
    b.addEventListener('click', () => { try { action(); } catch (e) {} toastEl.classList.remove('show'); });
    toastEl.append(sp, b);
    toastEl.classList.add('show');
    clearTimeout(toastT); toastT = setTimeout(() => toastEl.classList.remove('show'), 7000);
  }
  function attach(v) {
    if (seen.has(v)) return;
    seen.add(v);
    v.addEventListener('loadedmetadata', () => {
      if (!CFG().resume_video) return;
      try {
        const raw = localStorage.getItem(keyFor());
        const pos = raw ? parseFloat(raw) : NaN;
        if (!(pos > 5) || !isFinite(v.duration) || pos >= v.duration - 8) return;
        if (v.currentTime < 1) {
          v.currentTime = pos;
          showToast('Продолжено с ' + fmtT(pos), 'С начала', () => { v.currentTime = 0; try { localStorage.removeItem(keyFor()); } catch (e) {} });
        }
      } catch (e) {}
    });
    let last = 0;
    const save = () => {
      if (!CFG().resume_video) return;
      try { if (v.currentTime > 3 && isFinite(v.currentTime)) localStorage.setItem(keyFor(), String(v.currentTime)); } catch (e) {}
    };
    v.addEventListener('timeupdate', () => { const n = Date.now(); if (n - last > 2000) { last = n; save(); } });
    v.addEventListener('pause', save);
    v.addEventListener('ended', () => { try { localStorage.removeItem(keyFor()); } catch (e) {} });
  }
  function scan() { try { document.querySelectorAll('video,audio').forEach(attach); } catch (e) {} }
  try { new MutationObserver(scan).observe(document.documentElement, { childList: true, subtree: true }); } catch (e) {}
  document.addEventListener('yt-navigate-finish', () => setTimeout(scan, 250));
  window.addEventListener('popstate', () => setTimeout(scan, 250));
  setTimeout(scan, 200);

  /* ---------- offer saved logins as soon as a login form appears ---------- */
  let offerT = 0;
  function offerLater() {
    clearTimeout(offerT);
    offerT = setTimeout(() => {
      try { if (CFG().autofill && pwInputs().length) post({ type: 'need', host: location.hostname }); } catch (e) {}
    }, 500);
  }
  document.addEventListener('yt-navigate-finish', offerLater);
  window.addEventListener('popstate', offerLater);
  setTimeout(offerLater, 600);
})()"#;

/// Just the flags object assignment, used to refresh the config of already-open pages.
pub fn cfg_js(cfg: &Value) -> String {
    let flags = json!({
        "resume_video": cfg["resume_video"].as_bool() != Some(false),
        "save_pw": cfg["save_pw"].as_bool() != Some(false),
        "autofill": cfg["autofill"].as_bool() != Some(false),
    });
    format!("window.__lumCfg={};", flags)
}

pub fn content_script(cfg: &Value) -> String {
    format!("{}\n{}", cfg_js(cfg), CONTENT_JS)
}

pub fn install_content_script(view: &WebView, cfg: &Value) {
    unsafe {
        if let Ok(core) = view.controller().CoreWebView2() {
            let handler = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(|_, _| Ok(())));
            let _ = core.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(content_script(cfg)), &handler);
            if let Ok(profile) = core.cast::<ICoreWebView2_13>().and_then(|c| c.Profile()) {
                if let Ok(p6) = profile.cast::<ICoreWebView2Profile6>() {
                    let _ = p6.SetIsPasswordAutosaveEnabled(false);
                }
            }
        }
    }
}

/* ---------------- reader mode ---------------- */

pub fn reader_js(font: f64) -> String {
    let size = format!("{font}px");
    READER_JS.replace("__FS__", &size)
}

const READER_JS: &str = r#"(() => {
  const old = document.getElementById('__lum_reader');
  if (old) { old.remove(); document.documentElement.style.overflow = window.__lumReaderOverflow || ''; return 'off'; }
  const pick = () => {
    const cands = [document.querySelector('article'), document.querySelector('main'), document.querySelector('[role=main]'), document.body].filter(Boolean);
    let best = document.body, score = -1;
    for (const c of cands) {
      const ps = [...c.querySelectorAll('p')];
      const s = ps.reduce((a, p) => a + (p.textContent || '').trim().length, 0);
      if (s > score) { score = s; best = c; }
    }
    return best;
  };
  const src = pick();
  const title = (document.querySelector('h1') && document.querySelector('h1').textContent.trim()) || document.title || '';
  const clone = src.cloneNode(true);
  clone.querySelectorAll('script,style,noscript,nav,aside,header,footer,form,button,iframe,svg,video,audio,canvas,input,select,textarea,[role=navigation],[aria-hidden=true],.ad,.ads,.advert,.share,.comments').forEach(n => n.remove());
  const root = document.createElement('div');
  root.id = '__lum_reader';
  root.style.cssText = 'position:fixed;inset:0;z-index:2147483646;background:#f7f5ef;color:#1b1b1f;overflow:auto;padding:48px 20px 90px;font-family:Georgia,"Times New Roman",serif;line-height:1.72;font-size:__FS__;';
  const box = document.createElement('div');
  box.style.cssText = 'max-width:740px;margin:0 auto;';
  const h = document.createElement('h1');
  h.textContent = title;
  h.style.cssText = 'font:600 1.65em/1.25 "Segoe UI",system-ui,sans-serif;margin:0 0 22px;color:#111;letter-spacing:-.4px;';
  const st = document.createElement('style');
  st.textContent = '#__lum_reader p{margin:0 0 1.05em}#__lum_reader img{max-width:100%;height:auto;border-radius:10px}#__lum_reader h2,#__lum_reader h3{font-family:"Segoe UI",system-ui,sans-serif;line-height:1.3;margin:1.4em 0 .5em;color:#111}#__lum_reader a{color:#2856c9}#__lum_reader pre{overflow:auto;background:#ecebe5;padding:12px;border-radius:8px;font-size:.8em}#__lum_reader blockquote{border-left:3px solid #c9c4b5;margin:1em 0;padding:.2em 1em;color:#555}';
  const close = document.createElement('button');
  close.textContent = '✕ Закрыть режим чтения';
  close.style.cssText = 'position:fixed;top:16px;right:18px;z-index:2;padding:9px 14px;border-radius:12px;border:1px solid rgba(0,0,0,.16);background:rgba(255,255,255,.9);color:#222;font:13px "Segoe UI",system-ui,sans-serif;cursor:pointer;box-shadow:0 8px 24px rgba(0,0,0,.16);';
  close.onclick = () => { root.remove(); document.documentElement.style.overflow = window.__lumReaderOverflow || ''; };
  box.append(h, clone);
  root.append(st, close, box);
  window.__lumReaderOverflow = document.documentElement.style.overflow;
  document.documentElement.style.overflow = 'hidden';
  document.documentElement.appendChild(root);
  root.addEventListener('keydown', e => { if (e.key === 'Escape') close.onclick(); });
  return 'on';
})()"#;

/* ---------------- extensions (WebView2 browser extensions) ---------------- */

pub fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            if entry.file_name().to_string_lossy().eq_ignore_ascii_case("_metadata") { continue; }
            copy_dir_all(&entry.path(), &to)?;
        } else if ty.is_file() {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

pub fn unique_dir(base: &Path, stem: &str) -> PathBuf {
    let clean: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let clean = if clean.is_empty() { "ext".to_string() } else { clean };
    let mut p = base.join(&clean);
    let mut n = 1;
    while p.exists() {
        p = base.join(format!("{clean}_{n}"));
        n += 1;
    }
    p
}

/// Find the folder that actually holds manifest.json (archive may wrap it in one subfolder).
pub fn ext_root(dir: &Path) -> Option<PathBuf> {
    if dir.join("manifest.json").is_file() { return Some(dir.to_path_buf()); }
    let dirs: Vec<PathBuf> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    if dirs.len() == 1 && dirs[0].join("manifest.json").is_file() { return Some(dirs[0].clone()); }
    dirs.into_iter().find(|d| d.join("manifest.json").is_file())
}

/// Extract a .crx / .zip extension archive into `target` and return the unpacked root.
pub fn extract_extension(src: &Path, target: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(target).map_err(|e| e.to_string())?;
    let bytes = fs::read(src).map_err(|e| e.to_string())?;
    let tmp_zip;
    let zip_path: &Path = if bytes.starts_with(b"Cr24") && bytes.len() > 16 {
        let ver = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        let off = if ver == 3 {
            let hs = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
            12usize.saturating_add(hs)
        } else if ver == 2 {
            let pk = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
            let sg = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
            16usize.saturating_add(pk).saturating_add(sg)
        } else { return Err("unsupported CRX version".into()); };
        if off >= bytes.len() { return Err("broken CRX file".into()); }
        tmp_zip = target.with_extension("zip");
        fs::write(&tmp_zip, &bytes[off..]).map_err(|e| e.to_string())?;
        &tmp_zip
    } else { src };
    let script = format!(
        "$ErrorActionPreference='Stop'; Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
        sq(&zip_path.display().to_string()), sq(&target.display().to_string())
    );
    let res = ps_run(&script);
    if zip_path != src { let _ = fs::remove_file(zip_path); }
    if res.is_none() { return Err("could not unpack the archive".into()); }
    ext_root(target).ok_or_else(|| "manifest.json not found in the extension".to_string())
}

pub fn profile7(view: &WebView) -> Option<ICoreWebView2Profile7> {
    unsafe {
        view.controller().CoreWebView2().ok()?
            .cast::<ICoreWebView2_13>().ok()?.Profile().ok()?
            .cast::<ICoreWebView2Profile7>().ok()
    }
}

pub fn ext_list(view: &WebView, done: impl Fn(String) + Send + 'static) {
    let Some(p) = profile7(view) else { done("[]".into()); return; };
    let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |hr, list| {
        let mut out: Vec<Value> = Vec::new();
        if hr.is_ok() {
            if let Some(list) = list {
                unsafe {
                    let mut n = 0u32;
                    let _ = list.Count(&mut n);
                    for i in 0..n {
                        if let Ok(e) = list.GetValueAtIndex(i) {
                            let mut id = PWSTR::null();
                            let mut name = PWSTR::null();
                            let mut en = Default::default();
                            let _ = e.Id(&mut id);
                            let _ = e.Name(&mut name);
                            let _ = e.IsEnabled(&mut en);
                            out.push(json!({"id": take_pwstr(id), "name": take_pwstr(name), "enabled": en.as_bool()}));
                        }
                    }
                }
            }
        }
        done(json!(out).to_string());
        Ok(())
    }));
    unsafe { let _ = p.GetBrowserExtensions(&handler); }
}

pub fn ext_add(view: &WebView, path: &Path, done: impl Fn(String) + Send + 'static) {
    let Some(p) = profile7(view) else { done("err:unsupported".into()); return; };
    let handler = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |hr, ext| {
        if hr.is_ok() {
            let mut id = PWSTR::null();
            let mut name = PWSTR::null();
            if let Some(e) = ext { unsafe { let _ = e.Id(&mut id); let _ = e.Name(&mut name); } }
            done(format!("ok|{}|{}", take_pwstr(id), take_pwstr(name)));
        } else {
            done(format!("err:{hr:?}"));
        }
        Ok(())
    }));
    let _ = unsafe { p.AddBrowserExtension(&HSTRING::from(path), &handler) };
}

pub fn ext_enable(view: &WebView, id: &str, enable: bool, done: impl Fn(String) + Send + 'static) {
    let Some(p) = profile7(view) else { done("err:unsupported".into()); return; };
    let done = std::sync::Arc::new(done);
    let want = id.to_string();
    let d0 = done.clone();
    let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |hr, list| {
        let mut found = false;
        if hr.is_ok() {
            if let Some(list) = list {
                unsafe {
                    let mut n = 0u32;
                    let _ = list.Count(&mut n);
                    for i in 0..n {
                        if let Ok(e) = list.GetValueAtIndex(i) {
                            let mut eid = PWSTR::null();
                            let _ = e.Id(&mut eid);
                            if take_pwstr(eid) == want {
                                found = true;
                                let d = d0.clone();
                                let h = BrowserExtensionEnableCompletedHandler::create(Box::new(move |r| {
                                    d(if r.is_ok() { "ok|toggle".into() } else { format!("err:{r:?}") });
                                    Ok(())
                                }));
                                let _ = e.Enable(enable, &h);
                            }
                        }
                    }
                }
            }
        }
        if !found { d0("err:notfound".into()); }
        Ok(())
    }));
    if let Err(e) = unsafe { p.GetBrowserExtensions(&handler) } { done(format!("err:{e:?}")); }
}

pub fn ext_remove(view: &WebView, id: &str, done: impl Fn(String) + Send + 'static) {
    let Some(p) = profile7(view) else { done("err:unsupported".into()); return; };
    let done = std::sync::Arc::new(done);
    let want = id.to_string();
    let d0 = done.clone();
    let handler = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |hr, list| {
        let mut found = false;
        if hr.is_ok() {
            if let Some(list) = list {
                unsafe {
                    let mut n = 0u32;
                    let _ = list.Count(&mut n);
                    for i in 0..n {
                        if let Ok(e) = list.GetValueAtIndex(i) {
                            let mut eid = PWSTR::null();
                            let _ = e.Id(&mut eid);
                            if take_pwstr(eid) == want {
                                found = true;
                                let d = d0.clone();
                                let h = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |r| {
                                    d(if r.is_ok() { "ok|remove".into() } else { format!("err:{r:?}") });
                                    Ok(())
                                }));
                                let _ = e.Remove(&h);
                            }
                        }
                    }
                }
            }
        }
        if !found { d0("err:notfound".into()); }
        Ok(())
    }));
    if let Err(e) = unsafe { p.GetBrowserExtensions(&handler) } { done(format!("err:{e:?}")); }
}

/* ---------------- profile archive (export / import / move to another device) ---------------- */

pub fn export_profile(dir: &Path, out_dir: &Path) -> Result<String, String> {
    let _ = fs::create_dir_all(out_dir);
    let stamp = ps_run("Get-Date -Format 'yyyyMMdd-HHmm'").filter(|s| !s.is_empty()).unwrap_or_else(|| {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        format!("{secs}")
    });
    let zip = out_dir.join(format!("Lumina-profile-{stamp}.zip"));
    let stage = dir.join("_export_stage");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    let mut n = 0usize;
    for name in ["data.json", "config.json", "passwords.json", "session.json", "extensions.json"] {
        let src = dir.join(name);
        if src.is_file() {
            if fs::copy(&src, stage.join(name)).is_ok() { n += 1; }
        }
    }
    if n == 0 { let _ = fs::remove_dir_all(&stage); return Err("no profile files found".into()); }
    let script = format!(
        "$ErrorActionPreference='Stop'; Compress-Archive -Path '{}' -DestinationPath '{}' -Force",
        sq(&format!("{}\\*", stage.display())), sq(&zip.display().to_string())
    );
    let ok = ps_run(&script).is_some();
    let _ = fs::remove_dir_all(&stage);
    if ok && zip.is_file() { Ok(zip.display().to_string()) } else { let _ = fs::remove_file(&zip); Err("could not create the archive".into()) }
}

pub fn import_profile(zip: &str, dir: &Path) -> Result<usize, String> {
    if !Path::new(zip).is_file() { return Err("archive not found".into()); }
    let stage = dir.join("_import_stage");
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    let script = format!(
        "$ErrorActionPreference='Stop'; Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
        sq(zip), sq(&stage.display().to_string())
    );
    if ps_run(&script).is_none() { let _ = fs::remove_dir_all(&stage); return Err("could not unpack the archive".into()); }
    let mut n = 0usize;
    for name in ["data.json", "config.json", "passwords.json", "session.json", "extensions.json"] {
        let src = stage.join(name);
        if !src.is_file() { continue; }
        if name.ends_with(".json") {
            let Ok(b) = fs::read(&src) else { continue };
            let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
            if serde_json::from_slice::<Value>(b).is_err() { continue; }
        }
        if fs::copy(&src, dir.join(name)).is_ok() { n += 1; }
    }
    let _ = fs::remove_dir_all(&stage);
    if n == 0 { Err("no recognizable profile files in the archive".into()) } else { Ok(n) }
}
