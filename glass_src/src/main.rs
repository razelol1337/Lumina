#![windows_subsystem = "windows"]
mod import;
mod features;
use base64::Engine as _;
use std::sync::{Arc, Mutex, RwLock};
use serde_json::{json, Value};
use std::{collections::{HashMap, HashSet, VecDeque}, fs, path::{Path, PathBuf}, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use tao::{dpi::*, event::*, event_loop::*, platform::windows::{EventLoopBuilderExtWindows, WindowBuilderExtWindows, WindowExtWindows}, window::{Fullscreen, Icon, WindowBuilder}};
use webview2_com::{AcceleratorKeyPressedEventHandler, CallDevToolsProtocolMethodCompletedHandler, ContainsFullScreenElementChangedEventHandler, DownloadStartingEventHandler, Microsoft::Web::WebView2::Win32::*, StateChangedEventHandler, TrySuspendCompletedHandler, WebResourceRequestedEventHandler, take_pwstr};
use windows::core::{w, Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, HINSTANCE, LPARAM, POINT, WPARAM};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{FOLDERID_Downloads, KNOWN_FOLDER_FLAG, SHGetKnownFolderPath, Shell_NotifyIconW, ShellExecuteW, NOTIFYICONDATAW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE};
use windows::Win32::UI::WindowsAndMessaging::{AppendMenuW, BringWindowToTop, CreatePopupMenu, DestroyMenu, GetCursorPos, IsWindowVisible, LoadIconW, MessageBoxW, PostMessageW, RegisterWindowMessageW, SetForegroundWindow, SetWindowPos, ShowWindow, TrackPopupMenu, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDI_APPLICATION, MB_ICONERROR, MB_OK, MF_STRING, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOWNORMAL, SW_RESTORE, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP};
use wry::{*, dpi as wd};
use wry::WebViewBuilderExtWindows;

const HOME: &str = "http://glass.home/";
const SETTINGS_URL: &str = "http://glass.home/settings";
const COOKIES_URL: &str = "http://glass.home/cookies";
const WHATSNEW_URL: &str = "http://glass.home/whatsnew";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const TRAY_CB: u32 = WM_APP + 7;
const TRAY_ID: u32 = 1;
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
const ADS: &[&str] = &["doubleclick.net","googlesyndication.com","googleadservices.com","adservice.google.com","google-analytics.com","adnxs.com","taboola.com","outbrain.com","criteo.com","criteo.net","amazon-adsystem.com","adsrvr.org","rubiconproject.com","pubmatic.com","scorecardresearch.com","an.yandex.ru","mc.yandex.ru","yandexadexchange.net","ad.mail.ru","adfox.ru"];
static BLOCK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
use std::sync::atomic::Ordering::Relaxed;

fn is_ad(url: &str) -> bool {
    let host = url.split("://").nth(1).unwrap_or("").split(['/', '?', '#', ':']).next().unwrap_or("");
    BLOCK.load(Relaxed) && ADS.iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}
enum Ev {
    Key(&'static str), Home(u32, String), Ui(String), Set(String), Cook(String),
    Open(String), CliOpen(String), Title(u32, String), Loaded(u32, String), Down(u32, String, String, String),
    CookList(String), CookExport(String, String),
    Load(u32, bool), Preview(u32, String), Shot(u32, String), SplashDone, Find(String),
    Pw(u32, String), ExtList(String), ExtResult(String), Fullscreen(u32, bool), Update(Value),
    TrayShow, TrayHide, TrayQuit,
}
struct Tab { id: u32, title: String, url: String, view: WebView, incognito: bool, zoom: f64, pinned: bool, sleeping: bool, last_active: Instant }

/// Interface language: "en" or "ru" (anything else falls back to Russian).
fn lang_of(cfg: &Value) -> &'static str { if cfg["lang"].as_str() == Some("en") { "en" } else { "ru" } }
fn tr(lang: &str, ru: &str, en: &str) -> String { if lang == "en" { en.into() } else { ru.into() } }

/* ---------------- WebView2 Runtime, tray, sleeping tabs, What's New ---------------- */

fn webview2_available() -> bool {
    unsafe {
        let mut ver = PWSTR::null();
        if GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut ver).is_ok() {
            !take_pwstr(ver).trim().is_empty()
        } else { false }
    }
}

fn webview2_missing() {
    unsafe {
        let _ = MessageBoxW(None,
            w!("Для работы Lumina требуется компонент Microsoft Edge WebView2 Runtime.\n\nУстановите его и запустите Lumina снова."),
            w!("Lumina"), MB_OK | MB_ICONERROR);
        let _ = ShellExecuteW(None, w!("open"), w!("https://go.microsoft.com/fwlink/p/?LinkId=2124703"), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn tray_tip() -> [u16; 128] {
    let mut tip = [0u16; 128];
    for (i, c) in "Lumina".encode_utf16().take(127).enumerate() { tip[i] = c; }
    tip
}

fn tray_add(hwnd: HWND) -> bool {
    unsafe {
        // Same logo as the tab/taskbar icon: resource ID 1 from the embedded icon.ico (16/20/24/32 px),
        // falling back to the stock application icon if the resource cannot be loaded.
        let icon = GetModuleHandleW(None).ok()
            .and_then(|m| LoadIconW(Some(HINSTANCE(m.0)), PCWSTR(1 as *const u16)).ok())
            .or_else(|| LoadIconW(None, IDI_APPLICATION).ok());
        let Some(icon) = icon else { return false };
        let nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd, uID: TRAY_ID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: TRAY_CB, hIcon: icon, szTip: tray_tip(),
            ..Default::default()
        };
        Shell_NotifyIconW(NIM_ADD, &nid).as_bool()
    }
}

fn tray_remove(hwnd: HWND) {
    unsafe {
        let nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: TRAY_ID, ..Default::default() };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn tray_menu(hwnd: HWND, slot: &Arc<Mutex<Option<EventLoopProxy<Ev>>>>) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let visible = IsWindowVisible(hwnd).as_bool();
        let _ = AppendMenuW(menu, MF_STRING, 1, if visible { w!("Скрыть Lumina") } else { w!("Открыть Lumina") });
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Выход"));
        let _ = SetForegroundWindow(hwnd);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, Some(0), hwnd, None);
        let _ = DestroyMenu(menu);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        if let Ok(g) = slot.lock() {
            if let Some(p) = g.as_ref() {
                if cmd.0 == 1 { let _ = p.send_event(if visible { Ev::TrayHide } else { Ev::TrayShow }); }
                else if cmd.0 == 2 { let _ = p.send_event(Ev::TrayQuit); }
            }
        }
    }
}

fn suspend_view(view: &WebView) -> bool {
    unsafe {
        let Ok(core) = view.controller().CoreWebView2() else { return false };
        let Ok(w3) = core.cast::<ICoreWebView2_3>() else { return false };
        // a visible webview cannot be suspended: hide it first, the view is restored on wake
        let _ = view.set_visible(false);
        if let Ok(w19) = core.cast::<ICoreWebView2_19>() {
            let _ = w19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
        }
        let h = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
        if w3.TrySuspend(&h).is_ok() { true } else { let _ = view.set_visible(true); false }
    }
}

fn resume_view(view: &WebView) {
    unsafe {
        if let Ok(core) = view.controller().CoreWebView2() {
            if let Ok(w3) = core.cast::<ICoreWebView2_3>() { let _ = w3.Resume(); }
            if let Ok(w19) = core.cast::<ICoreWebView2_19>() {
                let _ = w19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
            }
        }
    }
    let _ = view.set_visible(true);
}

fn wake_tab(t: &mut Tab) {
    if t.sleeping { resume_view(&t.view); t.sleeping = false; }
    t.last_active = Instant::now();
}

/// Make tab `id` the active one: the tab we leave starts its idle timer, the new one is woken up.
fn activate_tab(tabs: &mut [Tab], cur: &mut u32, id: u32) -> bool {
    if !tabs.iter().any(|t| t.id == id) { return false; }
    let now = Instant::now();
    if let Some(t) = tabs.iter_mut().find(|t| t.id == *cur) { t.last_active = now; }
    *cur = id;
    if let Some(t) = tabs.iter_mut().find(|t| t.id == id) { wake_tab(t); t.last_active = now; }
    true
}

fn find_chars(c: &[char], needle: &str) -> Option<usize> {
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() || c.len() < n.len() { return None; }
    (0..=c.len() - n.len()).find(|&i| c[i..i + n.len()] == n[..])
}

/// Tiny Markdown renderer for GitHub release notes: escapes HTML, supports headings, lists,
/// quotes, fenced code, bold/italic, inline code and http(s) links. No extra crates.
fn md_inline(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < c.len() {
        if c[i] == '`' {
            if let Some(rel) = find_chars(&c[i + 1..], "`") {
                let inner: String = c[i + 1..i + 1 + rel].iter().collect();
                out.push_str("<code>"); out.push_str(&html_escape(&inner)); out.push_str("</code>");
                i += rel + 2; continue;
            }
        }
        if c[i] == '[' {
            if let Some(rel) = find_chars(&c[i + 1..], "](") {
                let txt_end = i + 1 + rel;
                if let Some(rel2) = find_chars(&c[txt_end + 2..], ")") {
                    let txt: String = c[i + 1..txt_end].iter().collect();
                    let url: String = c[txt_end + 2..txt_end + 2 + rel2].iter().collect();
                    let url = url.trim();
                    if url.starts_with("http://") || url.starts_with("https://") {
                        out.push_str("<a href=\""); out.push_str(&html_escape(url)); out.push_str("\" target=\"_blank\" rel=\"noopener\">");
                        out.push_str(&md_inline(&txt)); out.push_str("</a>");
                        i = txt_end + 2 + rel2 + 1; continue;
                    }
                }
            }
        }
        let mut strong: Option<(&str, usize)> = None;
        if i + 1 < c.len() && c[i] == '*' && c[i + 1] == '*' { strong = Some(("**", 2)); }
        else if i + 1 < c.len() && c[i] == '_' && c[i + 1] == '_' { strong = Some(("__", 2)); }
        if let Some((mk, ml)) = strong {
            if let Some(rel) = find_chars(&c[i + ml..], mk) {
                let inner: String = c[i + ml..i + ml + rel].iter().collect();
                out.push_str("<strong>"); out.push_str(&md_inline(&inner)); out.push_str("</strong>");
                i += ml + rel + ml; continue;
            }
        }
        if c[i] == '*' && i + 1 < c.len() && c[i + 1] != ' ' {
            if let Some(rel) = find_chars(&c[i + 1..], "*") {
                let inner: String = c[i + 1..i + 1 + rel].iter().collect();
                if !inner.contains('\n') {
                    out.push_str("<em>"); out.push_str(&md_inline(&inner)); out.push_str("</em>");
                    i += rel + 2; continue;
                }
            }
        }
        match c[i] {
            '&' => out.push_str("&amp;"), '<' => out.push_str("&lt;"), '>' => out.push_str("&gt;"), '"' => out.push_str("&quot;"),
            _ => out.push(c[i]),
        }
        i += 1;
    }
    out
}

fn md_close_list(out: &mut String, list: &mut Option<&'static str>) {
    if let Some(tag) = list.take() { out.push_str("</"); out.push_str(tag); out.push_str(">\n"); }
}
fn md_flush_para(out: &mut String, para: &mut Vec<String>) {
    if !para.is_empty() {
        out.push_str("<p>"); out.push_str(&md_inline(&para.join(" "))); out.push_str("</p>\n");
        para.clear();
    }
}

fn md_to_html(md: &str) -> String {
    let src = md.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    let mut para: Vec<String> = Vec::new();
    let mut list: Option<&'static str> = None;
    let mut in_code = false;
    for raw in src.lines() {
        let line = raw.trim_end();
        let tr = line.trim_start();
        if tr.starts_with("```") {
            md_flush_para(&mut out, &mut para); md_close_list(&mut out, &mut list);
            if in_code { out.push_str("</code></pre>\n"); } else { out.push_str("<pre><code>"); }
            in_code = !in_code; continue;
        }
        if in_code { out.push_str(&html_escape(raw)); out.push('\n'); continue; }
        let tm = tr.trim();
        if tm.is_empty() { md_flush_para(&mut out, &mut para); md_close_list(&mut out, &mut list); continue; }
        let hashes = tm.chars().take_while(|&ch| ch == '#').count();
        if (1..=4).contains(&hashes) && tm.chars().nth(hashes) == Some(' ') {
            md_flush_para(&mut out, &mut para); md_close_list(&mut out, &mut list);
            let txt = tm[hashes..].trim();
            out.push_str(&format!("<h{0}>{1}</h{0}>\n", hashes, md_inline(txt)));
            continue;
        }
        if (tm.starts_with("---") || tm.starts_with("***")) && tm.chars().all(|ch| ch == '-' || ch == '*') {
            md_flush_para(&mut out, &mut para); md_close_list(&mut out, &mut list);
            out.push_str("<hr>\n"); continue;
        }
        if let Some(rest) = tm.strip_prefix("> ") {
            md_flush_para(&mut out, &mut para); md_close_list(&mut out, &mut list);
            out.push_str("<blockquote>"); out.push_str(&md_inline(rest)); out.push_str("</blockquote>\n");
            continue;
        }
        let bullet = tm.strip_prefix("- ").or_else(|| tm.strip_prefix("* ")).or_else(|| tm.strip_prefix("+ "));
        let ordered = {
            let digits: String = tm.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            if !digits.is_empty() && tm[digits.len()..].starts_with(". ") { Some(tm[digits.len() + 2..].to_string()) } else { None }
        };
        if bullet.is_some() || ordered.is_some() {
            md_flush_para(&mut out, &mut para);
            let want = if bullet.is_some() { "ul" } else { "ol" };
            if list != Some(want) { md_close_list(&mut out, &mut list); out.push('<'); out.push_str(want); out.push_str(">\n"); list = Some(want); }
            let mut body = bullet.unwrap_or_else(|| ordered.as_deref().unwrap_or("")).trim().to_string();
            if let Some(rest) = body.strip_prefix("[x] ").or_else(|| body.strip_prefix("[X] ")) { body = format!("✔ {rest}"); }
            else if let Some(rest) = body.strip_prefix("[ ] ") { body = format!("☐ {rest}"); }
            out.push_str("<li>"); out.push_str(&md_inline(&body)); out.push_str("</li>\n");
            continue;
        }
        md_close_list(&mut out, &mut list);
        para.push(tm.to_string());
    }
    if in_code { out.push_str("</code></pre>\n"); }
    md_flush_para(&mut out, &mut para); md_close_list(&mut out, &mut list);
    out
}

fn whatsnew_page(upd: &Value, lang: &str, theme: &str) -> String {
    let en = lang == "en";
    let ver = upd["ver"].as_str().unwrap_or("").trim();
    let url = upd["url"].as_str().filter(|u| u.starts_with("http")).unwrap_or("https://github.com/razelol1337/Lumina/releases");
    let body = upd["body"].as_str().unwrap_or("");
    let html_body = if body.trim().is_empty() {
        if en { "<p>Release notes for this version are not available yet.</p>".to_string() } else { "<p>Описание изменений этой версии пока недоступно.</p>".to_string() }
    } else { md_to_html(body) };
    let title = if en { "What's new" } else { "Что нового" };
    let sub = if en { "What changed in Lumina" } else { "Что изменилось в Lumina" };
    let cur = if en { "Current version" } else { "Текущая версия" };
    let btn = if en { "View release on GitHub" } else { "Открыть релиз на GitHub" };
    let css = include_str!("glass.css");
    let hdr = if ver.is_empty() { title.to_string() } else { format!("{title} — Lumina {ver}") };
    format!(r#"<!doctype html><html lang="{lang}" data-theme="{theme}"><meta charset="utf-8"><meta name="color-scheme" content="{theme}"><title>{hdr}</title><style>{css}
body{{height:auto;min-height:100vh;overflow:auto;background:#050505}}
.wn-wrap{{position:relative;z-index:1;max-width:860px;margin:0 auto;padding:46px 28px 80px;display:flex;flex-direction:column;gap:18px}}
.wn-top{{display:flex;align-items:flex-end;gap:14px;flex-wrap:wrap}}
.wn-top h1{{font-size:34px;font-weight:650;letter-spacing:-.6px}}
.wn-top .wn-ver{{font-size:12px;padding:5px 11px;border-radius:999px;background:rgba(255,255,255,.09);border:1px solid rgba(255,255,255,.15);opacity:.8;margin-bottom:5px}}
.wn-sub{{font-size:13.5px;opacity:.55;margin-top:-12px}}
.wn-card{{padding:26px 30px;border-radius:24px;background:rgba(255,255,255,.055);border:1px solid rgba(255,255,255,.1);border-top-color:rgba(255,255,255,.2);backdrop-filter:blur(26px);line-height:1.58;font-size:14.5px;user-select:text}}
.wn-card>*+*{{margin-top:12px}}
.wn-card h1{{font-size:25px;font-weight:650;letter-spacing:-.3px}}
.wn-card h2{{font-size:20px;font-weight:620;margin-top:24px;padding-bottom:6px;border-bottom:1px solid rgba(255,255,255,.1)}}
.wn-card h3{{font-size:16.5px;font-weight:620;margin-top:18px}}
.wn-card h4{{font-size:15px;font-weight:620;margin-top:14px}}
.wn-card p{{opacity:.9}}
.wn-card ul,.wn-card ol{{padding-left:23px;display:flex;flex-direction:column;gap:5px}}
.wn-card li{{opacity:.9}}
.wn-card a{{color:#9bbcff;text-decoration:underline;text-underline-offset:2px;cursor:pointer}}
.wn-card code{{font-family:Consolas,"Cascadia Mono",monospace;font-size:12.5px;padding:2px 5px;border-radius:6px;background:rgba(255,255,255,.09)}}
.wn-card pre{{padding:14px 16px;border-radius:14px;background:rgba(0,0,0,.32);border:1px solid rgba(255,255,255,.08);overflow:auto;white-space:pre}}
.wn-card pre code{{padding:0;background:none}}
.wn-card blockquote{{padding:8px 14px;border-left:3px solid rgba(255,255,255,.25);opacity:.8}}
.wn-card hr{{border:0;height:1px;background:rgba(255,255,255,.12);margin:20px 0}}
.wn-foot{{display:flex;align-items:center;gap:12px;flex-wrap:wrap}}
.wn-btn{{display:inline-flex;align-items:center;gap:8px;padding:10px 16px;border-radius:12px;background:rgba(255,255,255,.14);border:1px solid rgba(255,255,255,.2);border-top-color:rgba(255,255,255,.5);color:#fff;text-decoration:none;font-size:13px;font-weight:600}}
.wn-btn:hover{{background:rgba(255,255,255,.22)}}
.wn-cur{{font-size:12px;opacity:.5}}
html[data-theme="light"] body{{background:#f3f4f8}}
html[data-theme="light"] .wn-card{{background:rgba(255,255,255,.75);border-color:rgba(20,22,31,.1);border-top-color:#fff}}
html[data-theme="light"] .wn-card a{{color:#2f6fed}}
html[data-theme="light"] .wn-btn{{background:#14161f;color:#fff;border-color:#14161f}}
</style>
<div class="wn-wrap">
  <div class="wn-top"><h1>{title}</h1>{ver_tag}</div>
  <div class="wn-sub">{sub}</div>
  <div class="wn-card">{html_body}</div>
  <div class="wn-foot"><a class="wn-btn" href="{url}" target="_blank" rel="noopener">{btn}</a><span class="wn-cur">{cur}: {ver}</span></div>
</div></html>"#, ver_tag = if ver.is_empty() { String::new() } else { format!("<span class=\"wn-ver\">v{ver}</span>") })
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmSetWindowAttribute(hwnd: *mut core::ffi::c_void, attr: u32, pv: *const core::ffi::c_void, cb: u32) -> i32;
}
/// Paint the native title bar to match the browser chrome (Win11 caption/border colours + dark mode fallback).
fn paint_title(hwnd: HWND, light: bool) {
    unsafe {
        let dark: i32 = if light { 0 } else { 1 };
        let _ = DwmSetWindowAttribute(hwnd.0, 20, &dark as *const _ as *const _, 4);
        let cap: u32 = if light { 0x00F3F4F8 } else { 0x00050505 };
        let _ = DwmSetWindowAttribute(hwnd.0, 35, &cap as *const _ as *const _, 4);
        let _ = DwmSetWindowAttribute(hwnd.0, 34, &cap as *const _ as *const _, 4);
        let txt: u32 = if light { 0x0014161F } else { 0x00F2F2F2 };
        let _ = DwmSetWindowAttribute(hwnd.0, 36, &txt as *const _ as *const _, 4);
    }
}

/// Percent-encode a URL for use as a query parameter.
fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { out.push(b as char); }
        else { out.push_str(&format!("%{b:02X}")); }
    }
    out
}

fn target(s: &str, engine: &str) -> String {
    let s = s.trim();
    if s.starts_with("http://") || s.starts_with("https://") { s.into() }
    else if s.contains('.') && !s.contains(' ') { format!("https://{s}") }
    else {
        let q: String = s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        match engine {
            "google" => format!("https://www.google.com/search?q={q}"),
            "yandex" => format!("https://yandex.ru/search/?text={q}"),
            _ => format!("https://duckduckgo.com/?q={q}"),
        }
    }
}
/// Forward HTML5 fullscreen requests (e.g. YouTube's fullscreen button / F key) to the host window.
fn watch_fullscreen(view: &WebView, id: u32, px: EventLoopProxy<Ev>) -> windows::core::Result<()> {
    unsafe {
        let core = view.controller().CoreWebView2()?;
        let handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _args| {
            if let Some(core) = sender {
                let mut fs = windows::core::BOOL(0);
                if core.ContainsFullScreenElement(&mut fs).is_ok() {
                    let _ = px.send_event(Ev::Fullscreen(id, fs.as_bool()));
                }
            }
            Ok(())
        }));
        let mut token = 0;
        core.add_ContainsFullScreenElementChanged(&handler, &mut token)?;
    }
    Ok(())
}

/// Hand a URL to the already running Lumina (returns true when it accepted the link).
fn try_hand_off(addr: &str, url: &str) -> bool {
    use std::io::{BufRead, BufReader, Write};
    let Ok(sa) = addr.parse() else { return false; };
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&sa, Duration::from_millis(400)) else { return false; };
    let _ = s.set_read_timeout(Some(Duration::from_millis(1200)));
    let _ = s.set_write_timeout(Some(Duration::from_millis(1200)));
    let Ok(clone) = s.try_clone() else { return false; };
    let mut br = BufReader::new(clone);
    let mut hello = String::new();
    if br.read_line(&mut hello).unwrap_or(0) == 0 || hello.trim() != "LUMINA" { return false; }
    let clean = url.replace(['\r', '\n'], "");
    writeln!(s, "URL {clean}").is_ok()
}
/// Accept links from newer Lumina processes on the loopback single-instance socket.
fn serve_instance(listener: std::net::TcpListener, px: EventLoopProxy<Ev>) {
    use std::io::{BufRead, BufReader, Write};
    for stream in listener.incoming() {
        let Ok(mut s) = stream else { continue };
        let _ = s.set_read_timeout(Some(Duration::from_millis(1500)));
        let _ = s.set_write_timeout(Some(Duration::from_millis(1500)));
        let _ = writeln!(s, "LUMINA");
        let Ok(clone) = s.try_clone() else { continue };
        let mut br = BufReader::new(clone);
        let mut line = String::new();
        if br.read_line(&mut line).unwrap_or(0) == 0 { continue; }
        if let Some(u) = line.trim().strip_prefix("URL ") {
            let u = u.trim();
            if !u.is_empty() { let _ = px.send_event(Ev::CliOpen(u.to_string())); }
        }
    }
}

const UPDATE_API_HOST: &str = "api.github.com";
const UPDATE_API_PATH: &str = "/repos/razelol1337/Lumina/releases/latest";
const UPDATE_CHECK_EVERY: u64 = 24 * 3600;
/// Background tabs that stay idle for this long are suspended by WebView2 to free memory.
const SLEEP_AFTER: Duration = Duration::from_secs(15 * 60);
const SLEEP_SCAN_EVERY: Duration = Duration::from_secs(30);

/// Extract the dotted version from a release tag ("v1.2.0-beta" -> "1.2.0").
fn tag_version(tag: &str) -> String {
    let t = tag.trim();
    let start = t.find(|c: char| c.is_ascii_digit());
    let Some(i) = start else { return String::new(); };
    let s: String = t[i..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    s.trim_matches('.').to_string()
}

/// Minimal HTTPS GET via WinHTTP (no extra crates); returns the parsed JSON body.
fn http_get_json(host: &str, path: &str) -> Option<Value> {
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::*;
    unsafe {
        let agent: Vec<u16> = format!("Lumina/{VERSION}").encode_utf16().chain(std::iter::once(0)).collect();
        let session = WinHttpOpen(PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0);
        if session.is_null() { return None; }
        let _ = WinHttpSetTimeouts(session, 4000, 5000, 5000, 8000);
        let hostw: Vec<u16> = host.encode_utf16().chain(std::iter::once(0)).collect();
        let conn = WinHttpConnect(session, PCWSTR(hostw.as_ptr()), 443, 0);
        if conn.is_null() { let _ = WinHttpCloseHandle(session); return None; }
        let verb: Vec<u16> = "GET".encode_utf16().chain(std::iter::once(0)).collect();
        let pathw: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let req = WinHttpOpenRequest(conn, PCWSTR(verb.as_ptr()), PCWSTR(pathw.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE);
        if req.is_null() { let _ = WinHttpCloseHandle(conn); let _ = WinHttpCloseHandle(session); return None; }
        let headers: Vec<u16> = "Accept: application/vnd.github+json\r\nUser-Agent: Lumina\r\nX-GitHub-Api-Version: 2022-11-28\r\n".encode_utf16().collect();
        let mut ok = WinHttpSendRequest(req, Some(&headers), None, 0, 0, 0).is_ok();
        if ok { ok = WinHttpReceiveResponse(req, std::ptr::null_mut()).is_ok(); }
        let mut status = 0u32;
        if ok {
            let mut len = 4u32;
            let q = WinHttpQueryHeaders(req, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut _ as *mut _), &mut len, std::ptr::null_mut());
            ok = q.is_ok() && status == 200;
        }
        let mut body: Vec<u8> = Vec::new();
        if ok {
            loop {
                let mut avail = 0u32;
                if WinHttpQueryDataAvailable(req, &mut avail).is_err() || avail == 0 { break; }
                let mut chunk = vec![0u8; avail as usize];
                let mut read = 0u32;
                if WinHttpReadData(req, chunk.as_mut_ptr() as *mut _, avail, &mut read).is_err() || read == 0 { break; }
                chunk.truncate(read as usize);
                body.extend_from_slice(&chunk);
                if body.len() > 1024 * 1024 { ok = false; break; }
            }
        }
        let _ = WinHttpCloseHandle(req);
        let _ = WinHttpCloseHandle(conn);
        let _ = WinHttpCloseHandle(session);
        if !ok { return None; }
        serde_json::from_slice::<Value>(&body).ok()
    }
}

/// Background check of the latest GitHub release (at most once per 24h, silent when offline).
/// `last` records the attempt time in update.json (separate from config.json, so saving Settings
/// can never wipe the update cache).
fn spawn_update_check(px: EventLoopProxy<Ev>, cfg: &Value, upd: &mut Value, ufile: &Path) {
    if cfg["update_notify"].as_str() == Some("off") { return; }
    let last = upd["last"].as_u64().unwrap_or(0);
    if now_unix() < last.saturating_add(UPDATE_CHECK_EVERY) { return; }
    upd["last"] = json!(now_unix());
    if let Some(o) = upd.as_object_mut() { if !o.contains_key("seen") { o.insert("seen".into(), json!(VERSION)); } }
    let _ = fs::write(ufile, upd.to_string());
    std::thread::spawn(move || {
        if let Some(j) = http_get_json(UPDATE_API_HOST, UPDATE_API_PATH) {
            let _ = px.send_event(Ev::Update(j));
        }
    });
}

/// Compare dotted version strings ("1.10.0" > "1.2.9").
fn ver_parts(s: &str) -> Vec<u32> {
    s.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<u32>().unwrap_or(0)).collect()
}
fn ver_gt(a: &str, b: &str) -> bool {
    let (x, y) = (ver_parts(a), ver_parts(b));
    for i in 0..x.len().max(y.len()) {
        let (xa, yb) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if xa != yb { return xa > yb; }
    }
    false
}

fn block_ads(view: &WebView) -> windows::core::Result<()> {
    unsafe {
        let core = view.controller().CoreWebView2()?;
        let env = core.cast::<ICoreWebView2_2>()?.Environment()?;
        core.AddWebResourceRequestedFilter(&HSTRING::from("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
        let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            if let Some(args) = args {
                let mut uri = PWSTR::null();
                args.Request()?.Uri(&mut uri)?;
                if is_ad(&take_pwstr(uri)) {
                    let res = env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::new())?;
                    args.SetResponse(&res)?;
                }
            }
            Ok(())
        }));
        let mut token = 0;
        core.add_WebResourceRequested(&handler, &mut token)?;
    }
    Ok(())
}
type DlOps = Arc<Mutex<HashMap<String, ICoreWebView2DownloadOperation>>>;
type DlCanceled = Arc<Mutex<HashSet<String>>>;

/// WebView2 download events: remembers active DownloadOperation handles (for Cancel) and reports
/// progress/completion through `Ev::Down` (path, state, source URL).
fn attach_downloads(view: &WebView, id: u32, px: EventLoopProxy<Ev>, ops: DlOps, canceled: DlCanceled) {
    unsafe {
        let Ok(core) = view.controller().CoreWebView2() else { return };
        let Ok(w4) = core.cast::<ICoreWebView2_4>() else { return };
        let p_init = px.clone();
        let handler = DownloadStartingEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let op = args.DownloadOperation()?;
            let mut pw = PWSTR::null();
            let path = if op.ResultFilePath(&mut pw).is_ok() { take_pwstr(pw) } else { String::new() };
            let mut uw = PWSTR::null();
            let uri = if op.Uri(&mut uw).is_ok() { take_pwstr(uw) } else { String::new() };
            if !path.is_empty() { if let Ok(mut m) = ops.lock() { m.insert(path.clone(), op.clone()); } }
            let p0 = path.clone();
            let p_ev = p_init.clone();
            let ops2 = ops.clone();
            let can = canceled.clone();
            let uri_ev = uri.clone();
            let _ = op.add_StateChanged(&StateChangedEventHandler::create(Box::new(move |sender, _| {
                let Some(s) = sender else { return Ok(()) };
                let mut st = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
                let _ = s.State(&mut st);
                let mut pw = PWSTR::null();
                let cur_path = if s.ResultFilePath(&mut pw).is_ok() {
                    let x = take_pwstr(pw);
                    if x.is_empty() { p0.clone() } else { x }
                } else { p0.clone() };
                let state = if st == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED { "done" }
                    else if st == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
                        let was = can.lock().map(|mut c| c.remove(&p0) || c.remove(&cur_path) || c.remove(&uri_ev)).unwrap_or(false);
                        if was { "canceled" } else { "error" }
                    } else { "progress" };
                if st != COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS {
                    if let Ok(mut m) = ops2.lock() { m.remove(&p0); m.remove(&cur_path); }
                }
                let _ = p_ev.send_event(Ev::Down(id, cur_path, state.to_string(), uri_ev.clone()));
                Ok(())
            })), &mut 0)?;
            let _ = p_init.send_event(Ev::Down(id, path, "progress".into(), uri));
            Ok(())
        }));
        let mut token = 0;
        let _ = w4.add_DownloadStarting(&handler, &mut token);
    }
}

fn hotkeys(view: &WebView, px: EventLoopProxy<Ev>, binds: Arc<RwLock<Vec<features::Bind>>>) -> windows::core::Result<()> {
    unsafe {
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
            args.KeyEventKind(&mut kind)?;
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN { return Ok(()); }
            let mut key = 0u32;
            args.VirtualKey(&mut key)?;
            let down = |k: i32| GetKeyState(k) < 0;
            let (shift, ctrl, alt) = (down(0x10), down(0x11), down(0x12));
            // user-configured shortcuts first (Настройки → Горячие клавиши)
            let mut cmd: Option<&'static str> = None;
            if let Ok(list) = binds.read() {
                for b in list.iter() {
                    if b.ctrl == ctrl && b.alt == alt && b.shift == shift && b.key == key { cmd = Some(b.action); break; }
                }
            }
            // built-in fallbacks (keep working even if the user never touched the bindings)
            if cmd.is_none() {
                cmd = match (ctrl, alt, shift, key) {
                    (true, false, false, 0x54) => Some("new"),
                    (true, false, false, 0x57) => Some("closecur"),
                    (true, false, false, 0x09) => Some("next"),
                    (true, false, true, 0x09) => Some("prev"),
                    (true, false, false, 0x4C) | (false, true, false, 0x44) => Some("addr"),
                    (true, false, false, 0x52) | (false, false, false, 0x74) => Some("reload"),
                    (true, false, false, 0x44) => Some("star"),
                    (true, false, true, 0x42) => Some("book"),
                    (true, false, false, 0x48) => Some("hist"),
                    (true, false, false, 0x4A) => Some("down"),
                    (true, false, true, 0x4B) => Some("cookies"),
                    (true, false, true, 0x46) => Some("focus"),
                    (true, false, false, 0x46) => Some("find"),
                    (true, false, false, 0xBC) => Some("set"),
                    (false, false, false, 0x70) => Some("help"),
                    (false, false, false, 0x1B) => Some("esc"),
                    _ => None,
                };
            }
            let Some(cmd) = cmd else { return Ok(()) };
            if cmd != "esc" { args.SetHandled(true)?; }
            let _ = px.send_event(Ev::Key(cmd));
            Ok(())
        }));
        let mut token = 0;
        view.controller().add_AcceleratorKeyPressed(&handler, &mut token)?;
    }
    Ok(())
}
fn rect(y: f64, w: f64, h: f64) -> Rect {
    Rect { position: wd::LogicalPosition::new(0.0, y).into(), size: wd::LogicalSize::new(w, h.max(0.0)).into() }
}
fn rect4(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect { position: wd::LogicalPosition::new(x, y).into(), size: wd::LogicalSize::new(w.max(0.0), h.max(0.0)).into() }
}
/// HWND of the container window that hosts a WebView (child of the tao window).
fn view_hwnd(view: &WebView) -> Option<HWND> {
    unsafe {
        let mut h = HWND::default();
        view.controller().ParentWindow(&mut h).ok()?;
        if h.0.is_null() { None } else { Some(h) }
    }
}
/// Put the UI overlay webview above all tab webviews in the sibling Z-order.
fn raise(h: Option<HWND>) {
    if let Some(h) = h {
        unsafe { let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE); }
    }
}

/* ---------------- cookies (real WebView2 cookie jar) ---------------- */

fn cookie_manager(view: &WebView) -> Option<ICoreWebView2CookieManager> {
    unsafe { view.controller().CoreWebView2().ok()?.cast::<ICoreWebView2_2>().ok()?.CookieManager().ok() }
}

/// Make an imported cookie acceptable for Chromium's cookie jar: valid name/domain/path, secure
/// prefixes honoured, SameSite=None forced to Secure, control characters stripped, stale cookies dropped.
fn clean_cookie_row(c: &import::CookieRow, now: f64) -> Option<import::CookieRow> {
    let name = c.name.trim().to_string();
    let mut domain = c.domain.trim().trim_end_matches('.').to_string();
    if name.is_empty() || domain.is_empty() { return None; }
    if name.bytes().any(|b| b <= 0x20 || b == 0x7f || matches!(b, b';' | b',' | b'=')) { return None; }
    if domain.starts_with('.') && domain.len() < 2 { return None; }
    let value: String = c.value.chars().filter(|ch| !ch.is_control()).collect();
    let mut path = c.path.trim().to_string();
    if !path.starts_with('/') { path = "/".into(); }
    let mut secure = c.secure;
    let mut samesite = c.samesite;
    if name.starts_with("__Secure-") || name.starts_with("__Host-") { secure = true; }
    if name.starts_with("__Host-") { path = "/".into(); domain = domain.trim_start_matches('.').to_string(); }
    if samesite == 0 && !secure { samesite = 1; } // Chromium rejects SameSite=None without Secure
    if !matches!(samesite, 0 | 1 | 2) { samesite = -1; }
    let mut expires = c.expires;
    if !expires.is_finite() { expires = -1.0; }
    if expires > 0.0 && expires < now { return None; }
    Some(import::CookieRow { name, value, domain, path, secure, httponly: c.httponly, expires, samesite })
}

fn import_cookies(ui: &WebView, rows: &[import::CookieRow]) -> (usize, usize) {
    let mut ok = 0usize;
    let mut fail = 0usize;
    let Some(cm) = cookie_manager(ui) else { return (0, rows.len()) };
    let now = now_unix() as f64;
    unsafe {
        for raw in rows {
            let Some(c) = clean_cookie_row(raw, now) else { continue };
            let r = (|| -> windows::core::Result<()> {
                let cookie = cm.CreateCookie(&HSTRING::from(c.name.as_str()), &HSTRING::from(c.value.as_str()), &HSTRING::from(c.domain.as_str()), &HSTRING::from(c.path.as_str()))?;
                let _ = cookie.SetIsSecure(c.secure);
                let _ = cookie.SetIsHttpOnly(c.httponly);
                let _ = cookie.SetExpires(c.expires);
                if c.samesite >= 0 {
                    let kind = match c.samesite { 0 => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_NONE, 1 => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_LAX, _ => COREWEBVIEW2_COOKIE_SAME_SITE_KIND_STRICT };
                    let _ = cookie.SetSameSite(kind);
                }
                cm.AddOrUpdateCookie(&cookie)
            })();
            if r.is_ok() { ok += 1 } else { fail += 1 }
        }
    }
    (ok, fail)
}

/// Delete exactly one cookie: overwrite it with an already-expired copy (WebView2 has no delete-by-domain API).
fn delete_cookie(ui: &WebView, name: &str, domain: &str, path: &str) -> bool {
    let Some(cm) = cookie_manager(ui) else { return false };
    unsafe {
        let Ok(c) = cm.CreateCookie(&HSTRING::from(name), &HSTRING::from(""), &HSTRING::from(domain), &HSTRING::from(path)) else { return false };
        let _ = c.SetExpires(1.0);
        cm.AddOrUpdateCookie(&c).is_ok()
    }
}

fn row_from_json(v: &Value) -> Option<import::CookieRow> {
    let name = v["name"].as_str()?.trim().to_string();
    let domain = v["domain"].as_str()?.trim().to_string();
    if name.is_empty() || domain.is_empty() { return None; }
    let path = v["path"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or("/").to_string();
    Some(import::CookieRow {
        name,
        value: v["value"].as_str().unwrap_or("").to_string(),
        domain,
        path,
        secure: v["secure"].as_bool().unwrap_or(false),
        httponly: v["httponly"].as_bool().unwrap_or(false),
        expires: v["expires"].as_f64().unwrap_or(-1.0),
        samesite: v["samesite"].as_i64().unwrap_or(-1) as i32,
    })
}

fn rows_from_json(a: &str) -> Vec<import::CookieRow> {
    serde_json::from_str::<Value>(a).ok().and_then(|v| v.as_array().map(|arr| arr.iter().filter_map(row_from_json).collect())).unwrap_or_default()
}

/// Normalize the CDP `Network.getAllCookies` result into the shape used by the cookies page and export.
fn norm_cookies(json_str: &str) -> Option<Vec<Value>> {
    let v: Value = serde_json::from_str(json_str).ok()?;
    let arr = v["cookies"].as_array()?;
    let mut out: Vec<Value> = arr.iter().map(|c| {
        let ss = c["sameSite"].as_str().unwrap_or("").to_ascii_lowercase();
        let samesite = match ss.as_str() { "strict" => 2, "lax" => 1, "none" => 0, _ => -1 };
        let session = c["session"].as_bool().unwrap_or(true);
        let expires = if session { -1.0 } else { c["expires"].as_f64().unwrap_or(-1.0) };
        json!({
            "name": c["name"].as_str().unwrap_or(""),
            "value": c["value"].as_str().unwrap_or(""),
            "domain": c["domain"].as_str().unwrap_or(""),
            "path": c["path"].as_str().filter(|s| !s.is_empty()).unwrap_or("/"),
            "secure": c["secure"].as_bool().unwrap_or(false),
            "httponly": c["httpOnly"].as_bool().unwrap_or(false),
            "expires": expires,
            "samesite": samesite,
            "size": c["size"].as_f64().unwrap_or(0.0),
        })
    }).collect();
    out.sort_by(|a, b| {
        let da = a["domain"].as_str().unwrap_or("").trim_start_matches('.').to_ascii_lowercase();
        let db = b["domain"].as_str().unwrap_or("").trim_start_matches('.').to_ascii_lowercase();
        da.cmp(&db).then(a["name"].as_str().unwrap_or("").cmp(b["name"].as_str().unwrap_or(""))).then(a["path"].as_str().unwrap_or("").cmp(b["path"].as_str().unwrap_or("")))
    });
    Some(out)
}

/// Ask Chromium's DevTools protocol (via WebView2) for every cookie in the profile.
fn cdp_get_all_cookies(view: &WebView, done: impl FnOnce(String) + 'static) {
    unsafe {
        let Ok(core) = view.controller().CoreWebView2() else { done(String::new()); return };
        let noop = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
        let _ = core.CallDevToolsProtocolMethod(&HSTRING::from("Network.enable"), &HSTRING::from("{}"), &noop);
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, json| {
            done(if hr.is_ok() { json } else { String::new() });
            Ok(())
        }));
        let _ = core.CallDevToolsProtocolMethod(&HSTRING::from("Network.getAllCookies"), &HSTRING::from("{}"), &handler);
    }
}

/// Capture a small JPEG screenshot of a tab webview (used for the tab hover previews).
fn cdp_screenshot(view: &WebView, done: impl FnOnce(String) + 'static) {
    unsafe {
        let Ok(core) = view.controller().CoreWebView2() else { done(String::new()); return };
        let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, json| {
            let url = if hr.is_ok() {
                serde_json::from_str::<Value>(&json).ok().and_then(|v| v["data"].as_str().map(|d| format!("data:image/jpeg;base64,{d}"))).unwrap_or_default()
            } else { String::new() };
            done(url);
            Ok(())
        }));
        let _ = core.CallDevToolsProtocolMethod(&HSTRING::from("Page.captureScreenshot"), &HSTRING::from(r#"{"format":"jpeg","quality":55}"#), &handler);
    }
}

/// Ask for a fresh screenshot of a tab (used both for hover previews and as the backdrop of the full-window overlay).
fn ask_shot(tabs: &[Tab], id: u32, px: &EventLoopProxy<Ev>) {
    if let Some(t) = tabs.iter().find(|x| x.id == id && !x.sleeping) {
        let p = px.clone();
        cdp_screenshot(&t.view, move |img| { let _ = p.send_event(Ev::Shot(id, img)); });
    }
}

/* ---------------- find in page ---------------- */

/// Script injected into the active tab: highlights every match with the CSS Custom Highlight API,
/// scrolls the current match into view and returns `{q, n, i}` (count and current index).
const FIND_JS: &str = r#"(() => {
  const Q = __Q__, DIR = __DIR__, STEP = __STEP__;
  const H = window.__lf || (window.__lf = { q: null, ranges: [], idx: -1 });
  const wipe = () => { try { CSS.highlights.delete('lf'); CSS.highlights.delete('lfcur'); } catch (e) {} H.q = null; H.ranges = []; H.idx = -1; };
  if (!Q) { wipe(); return { q: '', n: 0, i: -1 }; }
  try {
    if (!window.CSS || !CSS.highlights || !window.Highlight) return { q: Q, n: -1, i: -1 };
    if (!document.getElementById('__lfstyle')) {
      const st = document.createElement('style'); st.id = '__lfstyle';
      st.textContent = '::highlight(lf){background-color:rgba(255,196,0,.42);color:#000}::highlight(lfcur){background-color:#ffb400;color:#000}';
      (document.head || document.documentElement).appendChild(st);
    }
    if (H.q !== Q) {
      H.q = Q; H.ranges = []; H.idx = -1;
      const ql = Q.toLocaleLowerCase();
      const root = document.body || document.documentElement;
      if (root) {
        const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, { acceptNode(n) {
          if (!n.nodeValue || !n.nodeValue.trim()) return NodeFilter.FILTER_REJECT;
          const p = n.parentElement; if (!p) return NodeFilter.FILTER_REJECT;
          const tag = p.tagName;
          if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT' || tag === 'TEXTAREA' || tag === 'SELECT' || tag === 'OPTION') return NodeFilter.FILTER_REJECT;
          return NodeFilter.FILTER_ACCEPT;
        } });
        let node;
        while ((node = w.nextNode())) {
          const low = node.nodeValue.toLocaleLowerCase();
          let from = 0;
          while (true) {
            const at = low.indexOf(ql, from);
            if (at < 0) break;
            const r = document.createRange(); r.setStart(node, at); r.setEnd(node, at + Q.length);
            H.ranges.push(r); from = at + Math.max(1, Q.length);
            if (H.ranges.length >= 5000) break;
          }
          if (H.ranges.length >= 5000) break;
        }
      }
      H.idx = H.ranges.length ? 0 : -1;
    } else if (STEP && H.ranges.length) {
      H.idx = (H.idx + DIR + H.ranges.length) % H.ranges.length;
    }
    const all = new Highlight(); for (const r of H.ranges) all.add(r);
    CSS.highlights.set('lf', all);
    if (H.idx >= 0 && H.ranges[H.idx]) { const cur = new Highlight(); cur.add(H.ranges[H.idx]); CSS.highlights.set('lfcur', cur); } else { CSS.highlights.delete('lfcur'); }
    if (H.idx >= 0 && H.ranges[H.idx]) {
      const rect = H.ranges[H.idx].getBoundingClientRect();
      const y = rect.top + (window.scrollY || 0) - (window.innerHeight || 800) / 2 + (rect.height || 16) / 2;
      try { window.scrollTo({ top: Math.max(0, y), behavior: 'smooth' }); } catch (e) { window.scrollTo(0, Math.max(0, y)); }
    }
    return { q: Q, n: H.ranges.length, i: H.idx };
  } catch (e) { return { q: Q, n: -1, i: -1 }; }
})()"#;

fn find_script(q: &str, dir: i32, step: bool) -> String {
    let qj = serde_json::to_string(q).unwrap_or_else(|_| "\"\"".into());
    FIND_JS.replace("__DIR__", &dir.to_string()).replace("__STEP__", if step { "true" } else { "false" }).replace("__Q__", &qj)
}

fn run_find(view: &WebView, q: &str, dir: i32, step: bool, px: &EventLoopProxy<Ev>) {
    let p = px.clone();
    let _ = view.evaluate_script_with_callback(&find_script(q, dir, step), move |res| { let _ = p.send_event(Ev::Find(res)); });
}

fn stop_find(find_open: &mut bool, find_q: &mut String, find_state: &mut Value, tab: Option<&Tab>) {
    if !*find_open && find_q.is_empty() { return; }
    *find_open = false;
    find_q.clear();
    *find_state = json!({"q": "", "n": 0, "i": -1});
    if let Some(t) = tab { let _ = t.view.evaluate_script(&find_script("", 0, false)); }
}

/// App icon embedded into internal pages (splash, settings) as a PNG data URI.
fn icon_data_uri() -> String {
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(include_bytes!("../icon.png")))
}

/* ---------------- export ---------------- */

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
fn downloads_dir() -> PathBuf {
    unsafe {
        if let Ok(p) = SHGetKnownFolderPath(&FOLDERID_Downloads, KNOWN_FOLDER_FLAG(0), None) {
            if !p.is_null() {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
                if !s.is_empty() { return PathBuf::from(s); }
            }
        }
    }
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Downloads")
}
fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
fn export_book(data: &Value, out: &Path) -> std::result::Result<usize, String> {
    let b = data["book"].as_array().cloned().unwrap_or_default();
    let mut html = String::from("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n");
    let mut items = Vec::new();
    for v in &b {
        let name = v[0].as_str().unwrap_or("");
        let url = v[1].as_str().unwrap_or("");
        html.push_str(&format!("    <DT><A HREF=\"{}\">{}</A>\n", html_escape(url), html_escape(name)));
        items.push(json!({"title": name, "url": url}));
    }
    html.push_str("</DL><p>\n");
    fs::write(out.join("bookmarks.html"), html).map_err(|e| e.to_string())?;
    fs::write(out.join("bookmarks.json"), json!({"exported": now_unix(), "items": items}).to_string()).map_err(|e| e.to_string())?;
    Ok(b.len())
}
fn export_history(data: &Value, out: &Path) -> std::result::Result<usize, String> {
    let h = data["hist"].as_array().cloned().unwrap_or_default();
    let items: Vec<Value> = h.iter().map(|v| json!({"title": v[0].as_str().unwrap_or(""), "url": v[1].as_str().unwrap_or("")})).collect();
    fs::write(out.join("history.json"), json!({"exported": now_unix(), "items": items}).to_string()).map_err(|e| e.to_string())?;
    Ok(items.len())
}
fn export_cookies(cookies: &[Value], out: &Path) -> std::result::Result<usize, String> {
    fs::write(out.join("cookies.json"), json!({"exported": now_unix(), "cookies": cookies}).to_string()).map_err(|e| e.to_string())?;
    let mut txt = String::from("# Netscape HTTP Cookie File\n# Exported by Lumina\n");
    for c in cookies {
        let domain = c["domain"].as_str().unwrap_or("");
        let flag = if domain.starts_with('.') { "TRUE" } else { "FALSE" };
        let secure = if c["secure"].as_bool().unwrap_or(false) { "TRUE" } else { "FALSE" };
        let exp = c["expires"].as_f64().unwrap_or(-1.0);
        let exp = if exp > 0.0 { exp as i64 } else { 0 };
        let prefix = if c["httponly"].as_bool().unwrap_or(false) { "#HttpOnly_" } else { "" };
        txt.push_str(&format!("{prefix}{domain}\t{flag}\t{}\t{secure}\t{exp}\t{}\t{}\n", c["path"].as_str().unwrap_or("/"), c["name"].as_str().unwrap_or(""), c["value"].as_str().unwrap_or("")));
    }
    fs::write(out.join("cookies.txt"), txt).map_err(|e| e.to_string())?;
    Ok(cookies.len())
}
fn run_export(what: &str, data: &Value, cookies: &[Value], out: &Path, lang: &str) -> String {
    let en = lang == "en";
    if let Err(e) = fs::create_dir_all(out) { return if en { format!("Could not create the export folder: {e}") } else { format!("Не удалось создать папку экспорта: {e}") }; }
    let mut parts: Vec<String> = Vec::new();
    let mut errs: Vec<String> = Vec::new();
    if what == "book" || what == "all" {
        match export_book(data, out) { Ok(n) => parts.push(if en { format!("bookmarks: {n}") } else { format!("закладок: {n}") }), Err(e) => errs.push(if en { format!("bookmarks: {e}") } else { format!("закладки: {e}") }) }
    }
    if what == "hist" || what == "all" {
        match export_history(data, out) { Ok(n) => parts.push(if en { format!("history: {n}") } else { format!("истории: {n}") }), Err(e) => errs.push(if en { format!("history: {e}") } else { format!("история: {e}") }) }
    }
    if what == "cookies" || what == "all" {
        match export_cookies(cookies, out) { Ok(n) => parts.push(if en { format!("cookies: {n}") } else { format!("Cookie: {n}") }), Err(e) => errs.push(if en { format!("cookies: {e}") } else { format!("Cookie: {e}") }) }
    }
    if !errs.is_empty() { if en { format!("Export errors: {}", errs.join("; ")) } else { format!("Ошибки экспорта: {}", errs.join("; ")) } }
    else if parts.is_empty() { if en { "Unknown export type".into() } else { "Неизвестный тип экспорта".into() } }
    else if en { format!("Exported to “Lumina Export”: {}", parts.join(", ")) }
    else { format!("Экспортировано в «Lumina Export»: {}", parts.join(", ")) }
}

/* ---------------- session ---------------- */

/// Read a JSON file, tolerating a UTF-8 BOM (files edited in Notepad / PowerShell often have one).
fn read_json(path: &Path) -> Option<Value> {
    let b = fs::read(path).ok()?;
    let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&b);
    serde_json::from_slice(b).ok()
}

fn is_restorable(u: &str) -> bool {
    (u.starts_with("http://") || u.starts_with("https://")) && !u.starts_with(SETTINGS_URL) && !u.starts_with(WHATSNEW_URL)
}
fn load_session(path: &Path) -> Option<(Vec<(String, bool)>, usize)> {
    let v: Value = read_json(path)?;
    let all: Vec<String> = v["tabs"].as_array()?.iter().filter_map(|x| x.as_str().map(String::from)).collect();
    let pins = v["pinned"].as_array();
    let old_cur = v["cur"].as_u64().unwrap_or(0) as usize;
    let mut urls: Vec<(String, bool)> = Vec::new();
    let mut cur = 0usize;
    for (i, u) in all.iter().enumerate().take(60) {
        if !is_restorable(u) { continue; }
        if i <= old_cur { cur = urls.len(); }
        let pin = pins.and_then(|p| p.get(i)).and_then(|x| x.as_bool()).unwrap_or(false);
        urls.push((u.clone(), pin));
    }
    if urls.is_empty() { return None; }
    // pinned tabs always live at the front of the strip
    let cur_item = urls.get(cur.min(urls.len() - 1)).cloned();
    urls.sort_by_key(|(_, pin)| !*pin);
    let cur = cur_item.and_then(|c| urls.iter().position(|x| *x == c)).unwrap_or(0);
    Some((urls, cur))
}
fn save_session(path: &Path, tabs: &[Tab], cur: u32) {
    // incognito tabs and the internal settings tab are never written to the session
    let list: Vec<&Tab> = tabs.iter().filter(|t| !t.incognito && !t.url.starts_with(SETTINGS_URL)).collect();
    if list.is_empty() { return; }
    let s = json!({
        "tabs": list.iter().map(|t| t.url.clone()).collect::<Vec<_>>(),
        "pinned": list.iter().map(|t| t.pinned).collect::<Vec<_>>(),
        "cur": list.iter().position(|t| t.id == cur).unwrap_or(0),
    });
    let _ = fs::write(path, s.to_string());
}

/// Open an extension folder (.crx / .zip unpacked): validate, copy into `extensions/`, register with WebView2.
fn install_extension(ui: &WebView, ext_dir: &Path, src: &str, is_dir: bool, px: &EventLoopProxy<Ev>, pending: &mut VecDeque<String>, msg: &mut String, lang: &str) {
    let en = lang == "en";
    let srcp = Path::new(src);
    let stem = if is_dir { srcp.file_name() } else { srcp.file_stem() }.and_then(|s| s.to_str()).unwrap_or("ext");
    let _ = fs::create_dir_all(ext_dir);
    let target = features::unique_dir(ext_dir, stem);
    let folder = target.file_name().and_then(|s| s.to_str()).unwrap_or("ext").to_string();
    let res: std::result::Result<(), String> = if is_dir {
        match features::ext_root(srcp) {
            Some(root) => features::copy_dir_all(&root, &target).map_err(|e| e.to_string()),
            None => Err(if en { "manifest.json was not found in the folder".to_string() } else { "В выбранной папке нет manifest.json".to_string() }),
        }
    } else {
        let tmp = features::unique_dir(ext_dir, "__unpack");
        features::extract_extension(srcp, &tmp).and_then(|root| {
            let r = if root == tmp {
                fs::rename(&tmp, &target).map_err(|e| e.to_string())
            } else {
                fs::rename(&root, &target).map_err(|e| e.to_string()).map(|_| { let _ = fs::remove_dir_all(&tmp); })
            };
            r
        })
    };
    match res {
        Ok(()) => {
            pending.push_back(folder);
            let p = px.clone();
            features::ext_add(ui, &target, move |r| { let _ = p.send_event(Ev::ExtResult(r)); });
            msg.clear();
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&target);
            *msg = e;
        }
    }
}

/// Reveal the maximized browser window; with `animate` it first sits 64px lower and glides up.
fn show_main(window: &tao::window::Window, win_hwnd: HWND, scale: f64, anim: &mut Option<(Instant, PhysicalPosition<i32>, PhysicalPosition<i32>)>, animate: bool, light: bool) {
    window.set_visible(true);
    window.set_maximized(true);
    paint_title(win_hwnd, light);
    // the splash was the foreground window, so bring the browser to the front explicitly:
    // a topmost/non-topmost round-trip lifts it above the window that was just active
    unsafe {
        let _ = SetWindowPos(win_hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = SetWindowPos(win_hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    if animate {
        let hp = window.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
        let from = PhysicalPosition::new(hp.x, hp.y + (64.0 * scale).round() as i32);
        unsafe { let _ = SetWindowPos(win_hwnd, None, from.x, from.y, 0, 0, SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE); }
        *anim = Some((Instant::now(), from, hp));
    }
    unsafe { let _ = SetForegroundWindow(win_hwnd); let _ = BringWindowToTop(win_hwnd); }
}

fn main() -> wry::Result<()> {
    if !webview2_available() { webview2_missing(); return Ok(()); }
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    let dir = base.join("Lumina");
    // migrate data from the old "GlassBrowser" folder on first launch
    if !dir.exists() {
        let old = base.join("GlassBrowser");
        if old.exists() { let _ = fs::rename(&old, &dir); }
    }
    let _ = fs::create_dir_all(&dir);
    // A link handed over by Windows (Lumina as the default browser calls `Lumina.exe "<url>"`).
    // `--autostart` and other flags are ignored; the first URL is opened as a tab after startup.
    let mut launch_url: Option<String> = None;
    for arg in std::env::args().skip(1) {
        let a = arg.trim().trim_matches('"').to_string();
        if a.is_empty() || a.starts_with('-') { continue; }
        let low = a.to_ascii_lowercase();
        if low.starts_with("http://") || low.starts_with("https://") { launch_url = Some(a); break; }
        if low.starts_with("www.") { launch_url = Some(format!("https://{a}")); break; }
        if low.ends_with(".html") || low.ends_with(".htm") {
            let p = Path::new(&a);
            if p.is_file() {
                let p = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
                let s = p.display().to_string().replace('\\', "/");
                launch_url = Some(format!("file:///{}", s.trim_start_matches('/')));
                break;
            }
        }
    }
    let file = dir.join("data.json");
    let sess_file = dir.join("session.json");
    let exp_base = downloads_dir().join("Lumina Export");
    let mut data: Value = read_json(&file).unwrap_or(Value::Null);
    for k in ["book", "hist", "down"] { if !data[k].is_array() { data[k] = json!([]); } }

    let cfile = dir.join("config.json");
    let saved: Option<Value> = read_json(&cfile);
    let had_cfg = saved.is_some();
    let mut first = saved.as_ref().and_then(|v| v["name"].as_str()).map_or(true, |n| n.is_empty());
    let mut cfg = saved.unwrap_or(json!({"name": "", "engine": "ddg", "h12": false, "lang": "ru", "autostart": false, "resume_video": true, "restore": true, "start_min": false, "tray": true}));
    if !cfg["lang"].is_string() { cfg["lang"] = json!("ru"); }
    // Update cache lives in its own file: saving Settings replaces the whole cfg object.
    let ufile = dir.join("update.json");
    let upd_existed = ufile.is_file();
    let mut upd: Value = read_json(&ufile).unwrap_or_else(|| json!({}));
    if !upd.is_object() { upd = json!({}); }
    for k in ["ver", "url", "body", "dismissed"] { if !upd[k].is_string() { upd[k] = json!(""); } }
    if !upd["last"].is_u64() { upd["last"] = json!(0); }
    if upd["ver"].as_str().unwrap_or("").is_empty() {
        if let Some(v) = cfg["latest_version"].as_str().filter(|v| !v.is_empty()) {
            upd["ver"] = json!(v);
            upd["url"] = json!(cfg["latest_url"].as_str().unwrap_or(""));
        }
    }
    if upd["last"].as_u64().unwrap_or(0) == 0 {
        if let Some(t) = cfg["last_update_check"].as_u64() { upd["last"] = json!(t); }
    }
    if let Some(o) = cfg.as_object_mut() { o.remove("latest_version"); o.remove("latest_url"); o.remove("last_update_check"); }
    // a fresh install starts "seen"; an existing profile (e.g. upgraded from 1.0) gets the What's New tab once
    if !upd_existed { upd["seen"] = json!(if had_cfg { "" } else { VERSION }); }
    if upd["seen"].as_str().map_or(true, |s| s.is_empty()) && !had_cfg { upd["seen"] = json!(VERSION); }
    let _ = fs::write(&ufile, upd.to_string());
    let _ = fs::write(&cfile, cfg.to_string());
    let start_min = launch_url.is_none() && cfg["start_min"].as_bool() == Some(true) && cfg["tray"].as_bool() != Some(false);
    let launch_anim = cfg["launch"].as_bool() != Some(false) && !start_min;
    let mut light = features::resolve_theme(&cfg) == "light";
    let ext_dir = dir.join("extensions");
    let _ = fs::create_dir_all(&ext_dir);
    let ext_meta_path = dir.join("extensions.json");
    let mut ext_meta: Value = read_json(&ext_meta_path).unwrap_or_else(|| json!({}));
    if !ext_meta.is_object() { ext_meta = json!({}); }
    let pw_path = dir.join("passwords.json");
    let mut pw_items = features::load_passwords(&pw_path);
    let mut auto_on = cfg["autostart"].as_bool() == Some(true);
    if auto_on { std::thread::spawn(|| features::set_autostart(true)); }
    let binds: Arc<RwLock<Vec<features::Bind>>> = Arc::new(RwLock::new(features::binds_from_cfg(&cfg)));
    // Tray icon callback + "TaskbarCreated" (re-add the icon after Explorer restarts) are handled
    // in tao's message hook, before messages are dispatched to the window.
    let proxy_slot: Arc<Mutex<Option<EventLoopProxy<Ev>>>> = Arc::new(Mutex::new(None));
    let taskbar_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    let hook_slot = proxy_slot.clone();
    let el = EventLoopBuilder::<Ev>::with_user_event().with_msg_hook(move |raw| unsafe {
        let msg = &*(raw as *const windows::Win32::UI::WindowsAndMessaging::MSG);
        if msg.message == TRAY_CB {
            let ev = msg.lParam.0 as u32;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                if let Ok(g) = hook_slot.lock() { if let Some(p) = g.as_ref() { let _ = p.send_event(Ev::TrayShow); } }
                return true;
            } else if ev == WM_RBUTTONUP {
                tray_menu(msg.hwnd, &hook_slot);
                return true;
            }
        } else if taskbar_msg != 0 && msg.message == taskbar_msg {
            let _ = tray_add(msg.hwnd);
        }
        false
    }).build();
    let px = el.create_proxy();
    if let Ok(mut g) = proxy_slot.lock() { *g = Some(px.clone()); }
    // Single instance: if Lumina is already running, hand the link over to it and exit;
    // otherwise listen on loopback for links from later launches.
    const INSTANCE_ADDR: &str = "127.0.0.1:47823";
    match std::net::TcpListener::bind(INSTANCE_ADDR) {
        Ok(l) => { let p = px.clone(); std::thread::spawn(move || serve_instance(l, p)); }
        Err(_) => if let Some(u) = launch_url.take() {
            if try_hand_off(INSTANCE_ADDR, &u) { std::process::exit(0); }
            launch_url = Some(u);
        },
    }
    let icon = Icon::from_rgba(include_bytes!("icon_128.rgba").to_vec(), 128, 128).ok();
    let icon_uri = std::sync::Arc::new(icon_data_uri());
    let chrome_bg = if light { (243, 244, 248, 255) } else { (5, 5, 5, 255) };
    let meta_theme = format!("<meta charset=\"utf-8\"><script>document.documentElement.dataset.theme='{}'</script>", if light { "light" } else { "dark" });
    // The browser opens maximized right away; it stays hidden while the splash window is on screen.
    let window = WindowBuilder::new()
        .with_title("Lumina")
        .with_window_icon(icon.clone())
        .with_taskbar_icon(icon.clone())
        .with_inner_size(LogicalSize::new(1200.0, 800.0))
        .with_maximized(true)
        .with_background_color(chrome_bg)
        .with_visible(false)
        .build(&el).expect("window");
    let win_hwnd = HWND(window.hwnd() as *mut core::ffi::c_void);
    let mut tray_on = cfg["tray"].as_bool() != Some(false);
    if tray_on { let _ = tray_add(win_hwnd); }
    paint_title(win_hwnd, light);
    let scale = window.scale_factor();
    // entrance animation: the maximized window glides up from 64px below
    let mut anim: Option<(Instant, PhysicalPosition<i32>, PhysicalPosition<i32>)> = None;
    let mut ctx = WebContext::new(Some(dir.join("profile")));

    // Launch splash: logo, then the name slides up from below, everything fades out and the browser window rises.
    let mut splash: Option<(tao::window::Window, WebView, Instant)> = None;
    let mut splash_done = false;
    if launch_anim {
        if let Ok(sw) = WindowBuilder::new()
            .with_title("Lumina")
            .with_window_icon(icon.clone())
            .with_inner_size(LogicalSize::new(520.0, 400.0))
            .with_decorations(false)
            .with_resizable(false)
            .with_skip_taskbar(true)
            .with_always_on_top(true)
            .with_background_color((5, 5, 5, 255))
            .with_visible(false)
            .build(&el)
        {
            if let Some(m) = sw.primary_monitor() {
                let ms = m.size(); let mp = m.position(); let ss = sw.outer_size();
                let x = mp.x + (ms.width as i32 - ss.width as i32) / 2;
                let y = mp.y + (ms.height as i32 - ss.height as i32) / 2 - (40.0 * scale).round() as i32;
                let _ = sw.set_outer_position(PhysicalPosition::new(x, y));
            }
            let sp = px.clone();
            if let Ok(sv) = WebViewBuilder::new_with_web_context(&mut ctx)
                .with_html(include_str!("splash.html").replace("/*ICON*/", icon_uri.as_str()))
                .with_background_color((5, 5, 5, 255))
                .with_browser_extensions_enabled(true)
                .with_ipc_handler(move |_| { let _ = sp.send_event(Ev::SplashDone); })
                .build_as_child(&sw)
            {
                sw.set_visible(true);
                // the webview starts at its 200x200 default until resized explicitly
                let _ = sv.set_bounds(rect(0.0, 520.0, 400.0));
                splash = Some((sw, sv, Instant::now()));
            }
        }
    }
    if splash.is_none() && !start_min {
        show_main(&window, win_hwnd, scale, &mut anim, false, light);
    }
    let p = px.clone();
    // The UI webview is opaque with a solid background: a transparent WebView2 flashes white when it
    // repaints (e.g. when a new tab is opened). Normally it only covers the 92px toolbar strip; when a
    // menu / panel / preview is open it expands to the whole window, and the current page behind it is
    // shown as a screenshot (see `pagebg` in ui.html) so the overlay never flashes or turns white.
    let ui = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_html(include_str!("ui.html").replace("/*CSS*/", include_str!("glass.css")).replace("/*SNOW*/", include_str!("snow.js")).replace("<meta charset=\"utf-8\">", &meta_theme))
        .with_background_color(chrome_bg)
        .with_browser_extensions_enabled(true)
        .with_ipc_handler(move |r| { let _ = p.send_event(Ev::Ui(r.body().clone())); })
        .build_as_child(&window)?;
    let ui_hwnd = view_hwnd(&ui);
    let _ = hotkeys(&ui, px.clone(), binds.clone());
    let mut browsers = import::detect();
    let (mut imp, mut cimp, mut exp) = (Value::Null, Value::Null, Value::Null);
    let mut ext_msg = String::new();
    let mut exts: Vec<Value> = Vec::new();
    let mut ext_pending: VecDeque<String> = VecDeque::new();
    let mut ext_pending_del: VecDeque<String> = VecDeque::new();
    let mut prof_msg = Value::Null;
    let mut def_msg = String::new();
    let (mut tabs, mut cur, mut next, mut panel, mut menu_open) = (Vec::<Tab>::new(), 0u32, 1u32, String::new(), false);
    let mut pending: VecDeque<(String, bool, bool)> = VecDeque::new();
    let mut pending_cur: Option<usize> = None;
    let mut open_incog = false;
    let mut fullscreen = false;
    let mut fs_owner: Option<u32> = None;
    let mut tsearch_open = false;
    let mut tabctx: Option<Value> = None;
    let mut hidden_tray = start_min;
    let mut sleep_scan = Instant::now();
    let dl_ops: DlOps = Arc::new(Mutex::new(HashMap::new()));
    let dl_canceled: DlCanceled = Arc::new(Mutex::new(HashSet::new()));
    let mut sug = json!([]);
    let mut sug_q = String::new();
    let mut sug_seq = 0u32;
    let mut cookies: Vec<Value> = Vec::new();
    let mut cook_msg = String::new();
    let mut cook_busy = false;
    let mut cook_dirty = false;
    let mut cook_seq = 0u32;
    let mut pv_open = false;
    let mut pv_msg: Option<Value> = None;
    let mut find_open = false;
    let mut find_q = String::new();
    let mut find_state = json!({"q": "", "n": 0, "i": -1});
    let mut find_seq = 0u32;
    let mut cook_lang = String::new();
    let mut loading: Vec<u32> = Vec::new();
    let mut focus = false;
    // Screenshot of the current tab shown behind the full-window overlay (the toolbar webview is opaque).
    let mut cur_shot = String::new();
    let mut shot_for = 0u32;
    let mut shot_time: Option<Instant> = None;
    let mut shot_at: Option<(u32, Instant)> = None;
    let mut shot_seen_cur = 0u32;
    // Cached layout and Z-order: WebView2 is only touched when something actually changes, so it never flickers.
    let mut ui_bounds_last: Option<(f64, f64, f64, f64)> = None;
    let mut ui_vis = true;
    let mut tab_layout: Option<(f64, f64, f64, f64)> = None;
    let mut raised_cur = 0u32;
    let mut raised_ov = false;

    el.run(move |event, _, flow| {
        let mut wake: Option<Instant> = None;
        // safety net: never leave the user on the splash longer than 4 seconds
        if let Some((_, _, t0)) = &splash {
            if splash_done || t0.elapsed() >= Duration::from_millis(4000) {
                if let Some((sw, sv, _)) = splash.take() {
                    sw.set_visible(false);
                    drop(sv);
                    show_main(&window, win_hwnd, scale, &mut anim, launch_anim, light);
                }
            } else {
                wake = Some(*t0 + Duration::from_millis(4000));
            }
        }
        // 60 FPS window slide-up on launch
        if let Some((t0, a, b)) = anim {
            let dur = 0.62f64;
            let t = (t0.elapsed().as_secs_f64() / dur).min(1.0);
            let e = if t >= 1.0 { 1.0 } else { 1.0 - 2f64.powf(-10.0 * t) };
            let x = a.x + ((b.x - a.x) as f64 * e).round() as i32;
            let y = a.y + ((b.y - a.y) as f64 * e).round() as i32;
            unsafe { let _ = SetWindowPos(win_hwnd, None, x, y, 0, 0, SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE); }
            if t >= 1.0 { anim = None; } else {
                let frame = ((t * dur * 60.0).floor() + 1.0) / 60.0;
                let at = t0 + Duration::from_secs_f64(frame.min(dur));
                wake = Some(match wake { Some(w) => w.min(at), None => at });
            }
        }
        // Background work: poll GitHub for a new release (the cache records the attempt time) and
        // suspend background tabs that have been idle for a while.
        if cfg["update_notify"].as_str() != Some("off") {
            let due = upd["last"].as_u64().unwrap_or(0).saturating_add(UPDATE_CHECK_EVERY);
            let un = now_unix();
            if un >= due {
                spawn_update_check(px.clone(), &cfg, &mut upd, &ufile);
            } else {
                let at = Instant::now() + Duration::from_secs(due - un);
                wake = Some(match wake { Some(w) => w.min(at), None => at });
            }
        }
        if splash.is_none() && tabs.iter().any(|t| t.id != cur && !t.sleeping && !t.pinned) {
            if sleep_scan.elapsed() >= SLEEP_SCAN_EVERY {
                sleep_scan = Instant::now();
                for t in tabs.iter_mut() {
                    if t.id != cur && !t.sleeping && !t.pinned && t.last_active.elapsed() >= SLEEP_AFTER {
                        if suspend_view(&t.view) { t.sleeping = true; }
                    }
                }
            }
            if tabs.iter().any(|t| t.id != cur && !t.sleeping && !t.pinned) {
                let next = sleep_scan + SLEEP_SCAN_EVERY;
                wake = Some(match wake { Some(w) => w.min(next), None => next });
            }
        }
        *flow = match wake { Some(w) => ControlFlow::WaitUntil(w), None => ControlFlow::Wait };
        let mut open: Option<String> = None;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                if !first && cfg["restore"].as_bool() != Some(false) && tabs.iter().any(|t| !t.incognito) { save_session(&sess_file, &tabs, cur); }
                // with the tray icon enabled the close button hides the window to the tray
                if tray_on && cfg["tray"].as_bool() != Some(false) {
                    hidden_tray = true;
                    window.set_visible(false);
                    *flow = ControlFlow::Wait;
                    return;
                }
                tray_remove(win_hwnd);
                *flow = ControlFlow::Exit; return;
            }
            Event::UserEvent(Ev::TrayShow) => {
                hidden_tray = false;
                window.set_visible(true);
                window.set_maximized(true);
                unsafe { let _ = ShowWindow(win_hwnd, SW_RESTORE); let _ = SetForegroundWindow(win_hwnd); let _ = BringWindowToTop(win_hwnd); }
            }
            Event::UserEvent(Ev::TrayHide) => {
                if !first && cfg["restore"].as_bool() != Some(false) && tabs.iter().any(|t| !t.incognito) { save_session(&sess_file, &tabs, cur); }
                hidden_tray = true;
                window.set_visible(false);
            }
            Event::UserEvent(Ev::TrayQuit) => {
                if !first && cfg["restore"].as_bool() != Some(false) && tabs.iter().any(|t| !t.incognito) { save_session(&sess_file, &tabs, cur); }
                tray_remove(win_hwnd);
                *flow = ControlFlow::Exit; return;
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {}
            Event::UserEvent(Ev::SplashDone) => {
                splash_done = true;
                if let Some((sw, sv, _)) = splash.take() {
                    sw.set_visible(false);
                    drop(sv);
                    show_main(&window, win_hwnd, scale, &mut anim, launch_anim, light);
                }
            }
            Event::UserEvent(Ev::Load(id, on)) => {
                if on {
                    if !loading.contains(&id) { loading.push(id); }
                } else { loading.retain(|x| *x != id); }
            }
            Event::UserEvent(Ev::Preview(id, img)) => {
                if id == cur && !img.is_empty() { cur_shot = img.clone(); shot_for = id; shot_time = Some(Instant::now()); }
                pv_msg = Some(json!({"id": id, "img": img}));
            }
            Event::UserEvent(Ev::Shot(id, img)) => {
                if id == cur && !img.is_empty() { cur_shot = img; shot_for = id; shot_time = Some(Instant::now()); }
            }
            Event::UserEvent(Ev::Find(res)) => {
                if find_open {
                    if let Ok(v) = serde_json::from_str::<Value>(&res) {
                        find_state = json!({"q": v["q"].as_str().unwrap_or(""), "n": v["n"].as_i64().unwrap_or(-1), "i": v["i"].as_i64().unwrap_or(-1)});
                        find_seq = find_seq.wrapping_add(1);
                    }
                }
            }
            Event::UserEvent(Ev::CliOpen(u)) => {
                // link handed over by Windows / another Lumina launch: always open inside Lumina
                if hidden_tray || !window.is_visible() {
                    hidden_tray = false;
                    window.set_visible(true);
                    window.set_maximized(true);
                    unsafe { let _ = ShowWindow(win_hwnd, SW_RESTORE); let _ = SetForegroundWindow(win_hwnd); let _ = BringWindowToTop(win_hwnd); }
                }
                open = Some(u);
            }
            Event::UserEvent(Ev::Fullscreen(id, on)) => {
                if on {
                    fs_owner = Some(id);
                    if !fullscreen {
                        fullscreen = true;
                        let mon = window.current_monitor().or_else(|| window.primary_monitor());
                        let _ = window.set_fullscreen(Some(Fullscreen::Borderless(mon)));
                    }
                } else if fs_owner == Some(id) {
                    fs_owner = None;
                    if fullscreen {
                        fullscreen = false;
                        let _ = window.set_fullscreen(None);
                        window.set_maximized(true);
                    }
                }
            }
            Event::UserEvent(Ev::Open(u)) => {
                open_incog = tabs.iter().find(|t| t.id == cur).map_or(false, |t| t.incognito);
                open = Some(u);
            }
            Event::UserEvent(Ev::Title(id, t)) => if let Some(x) = tabs.iter_mut().find(|x| x.id == id) { x.title = t },
            Event::UserEvent(Ev::Loaded(id, u)) => {
                loading.retain(|x| *x != id);
                if let Some(x) = tabs.iter_mut().find(|x| x.id == id) {
                    x.url = u.clone();
                    if u.starts_with("http") && !u.starts_with(HOME) && !x.incognito {
                        let h = data["hist"].as_array_mut().unwrap();
                        h.insert(0, json!([x.title, u])); h.truncate(500);
                    }
                }
                // refresh the overlay backdrop once the page has painted
                if id == cur { ask_shot(&tabs, id, &px); }
                if id == cur && find_open && !find_q.is_empty() {
                    if let Some(x) = tabs.iter().find(|x| x.id == id) { run_find(&x.view, &find_q, 0, false, &px); }
                }
            }
            Event::UserEvent(Ev::Down(id, name, state, url)) => {
                let incog = tabs.iter().find(|t| t.id == id).map_or(false, |t| t.incognito);
                if !incog && !name.is_empty() {
                    let d = data["down"].as_array_mut().unwrap();
                    let prev_url = d.iter().find(|v| v[0] == name.as_str()).and_then(|v| v.get(2)).cloned().unwrap_or(json!(""));
                    let u = if url.is_empty() { prev_url } else { json!(url) };
                    d.retain(|v| v[0] != name.as_str());
                    d.insert(0, json!([name, state, u]));
                    d.truncate(200);
                }
            }
            Event::UserEvent(Ev::Pw(id, body)) => {
                let payload = body.strip_prefix("LUMINA_PW|").unwrap_or("");
                if let Ok(v) = serde_json::from_str::<Value>(payload) {
                    let kind = v["type"].as_str().unwrap_or("");
                    let host = v["host"].as_str().unwrap_or("");
                    let incog = tabs.iter().find(|t| t.id == id).map_or(false, |t| t.incognito);
                    match kind {
                        "need" => {
                            if cfg["autofill"].as_bool() != Some(false) && !host.is_empty() && !pw_items.is_empty() {
                                let list: Vec<Value> = pw_items.iter().filter(|p| features::host_matches(&p.site, host))
                                    .map(|p| json!({"username": p.username, "password": p.password})).collect();
                                if !list.is_empty() {
                                    if let Some(t) = tabs.iter().find(|t| t.id == id) {
                                        let js = format!("window.__lumPwOffer&&window.__lumPwOffer({}, true)", json!(list));
                                        let _ = t.view.evaluate_script(&js);
                                    }
                                }
                            }
                        }
                        "save" => {
                            if !incog && cfg["save_pw"].as_bool() != Some(false) {
                                let user = v["username"].as_str().unwrap_or("");
                                let pass = v["password"].as_str().unwrap_or("");
                                if features::pw_upsert(&mut pw_items, host, user, pass, now_unix()) {
                                    features::save_passwords(&pw_path, &pw_items);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::UserEvent(Ev::ExtList(json)) => {
                if let Ok(Value::Array(a)) = serde_json::from_str::<Value>(&json) { exts = a; }
            }
            Event::UserEvent(Ev::ExtResult(res)) => {
                if let Some(rest) = res.strip_prefix("ok|") {
                    if rest == "remove" {
                        if let Some(folder) = ext_pending_del.pop_front() {
                            let _ = fs::remove_dir_all(ext_dir.join(&folder));
                            if let Some(o) = ext_meta.as_object_mut() {
                                o.retain(|_, v| v["dir"].as_str() != Some(folder.as_str()));
                            }
                            let _ = fs::write(&ext_meta_path, ext_meta.to_string());
                        }
                    } else if rest != "toggle" {
                        let mut it = rest.splitn(2, '|');
                        let eid = it.next().unwrap_or("").to_string();
                        let name = it.next().unwrap_or("").to_string();
                        if let Some(folder) = ext_pending.pop_front() {
                            if let Some(o) = ext_meta.as_object_mut() {
                                o.insert(eid, json!({"dir": folder, "name": name}));
                            }
                            let _ = fs::write(&ext_meta_path, ext_meta.to_string());
                        }
                    }
                    ext_msg.clear();
                    let p = px.clone();
                    features::ext_list(&ui, move |json| { let _ = p.send_event(Ev::ExtList(json)); });
                } else {
                    let _ = ext_pending.pop_front();
                    if ext_pending_del.len() > 0 && res == "err:notfound" { let _ = ext_pending_del.pop_front(); }
                    ext_msg = res;
                }
            }
            Event::UserEvent(Ev::Update(j)) => {
                let ver = tag_version(j["tag_name"].as_str().unwrap_or(""));
                if !ver.is_empty() {
                    upd["ver"] = json!(ver);
                    upd["url"] = json!(j["html_url"].as_str().unwrap_or(""));
                    upd["body"] = json!(j["body"].as_str().unwrap_or(""));
                    let _ = fs::write(&ufile, upd.to_string());
                }
            }
            Event::UserEvent(Ev::CookList(json)) => {
                if let Some(list) = norm_cookies(&json) {
                    cookies = list;
                } else {
                    cook_msg = tr(lang_of(&cfg), "Не удалось прочитать Cookie из WebView2", "Could not read cookies from WebView2");
                }
                cook_busy = false;
                cook_dirty = true;
            }
            Event::UserEvent(Ev::CookExport(what, json)) => {
                let lang = lang_of(&cfg);
                if let Some(list) = norm_cookies(&json) {
                    cookies = list;
                    cook_dirty = true;
                    exp = json!(run_export(&what, &data, &cookies, &exp_base, lang));
                } else {
                    exp = json!(tr(lang, "Не удалось получить Cookie из WebView2 для экспорта", "Could not read cookies from WebView2 for export"));
                }
            }
            Event::UserEvent(e @ (Ev::Ui(_) | Ev::Set(..) | Ev::Cook(..) | Ev::Key(_) | Ev::Home(..))) => {
                let parse = |m: String| serde_json::from_str::<(String, String)>(&m).unwrap_or_default();
                let (src, (mut c, mut a)) = match e {
                    Ev::Ui(m) => ("ui", parse(m)),
                    Ev::Set(m) => ("set", parse(m)),
                    Ev::Cook(m) => ("cook", parse(m)),
                    Ev::Key(k) => ("ui", (k.to_string(), String::new())),
                    Ev::Home(id, m) => {
                        let (c, a) = parse(m);
                        if id != cur || !["hready", "go", "help", "engine", "addbook"].contains(&c.as_str()) { return; }
                        ("home", (c, a))
                    }
                    _ => return,
                };
                // while the first-run onboarding is open, only the settings page may save
                if first && (src == "cook" || (src == "ui" && !["ready", "hready"].contains(&c.as_str())) || (src == "set" && !["sready", "save"].contains(&c.as_str()))) { return; }
                if src == "ui" && ["book", "hist", "down", "help"].contains(&c.as_str()) { a = c; c = "panel".into(); }
                if c == "closecur" { c = "close".into(); a = cur.to_string(); }
                let tab = tabs.iter().find(|x| x.id == cur);
                let lang = lang_of(&cfg);
                if !["tabctx", "tabmove", "tabpin", "sleep", "wake"].contains(&c.as_str()) { tabctx = None; }
                match c.as_str() {
                    "ready" => {
                        spawn_update_check(px.clone(), &cfg, &mut upd, &ufile);
                        if tabs.is_empty() {
                            if first { open = Some(SETTINGS_URL.into()); }
                            else {
                                let restored = if cfg["restore"].as_bool() != Some(false) { load_session(&sess_file) } else { None };
                                if let Some(u) = launch_url.take() {
                                    if let Some((urls, _)) = restored {
                                        for (x, pin) in urls { pending.push_back((x, false, pin)); }
                                        // `open` is processed first, so the linked page becomes tab 0 and stays active
                                        pending_cur = Some(0);
                                    }
                                    open = Some(u);
                                } else if let Some((urls, ci)) = restored {
                                    for (u, pin) in urls { pending.push_back((u, false, pin)); }
                                    pending_cur = Some(ci);
                                } else { open = Some(HOME.into()); }
                            }
                            // What's New tab after the browser has been updated to a newer version
                            if upd["seen"].as_str() != Some(VERSION) {
                                upd["seen"] = json!(VERSION);
                                let _ = fs::write(&ufile, upd.to_string());
                                if !first { pending.push_back((WHATSNEW_URL.to_string(), false, false)); }
                            }
                        }
                    },
                    "hready" => {}
                    "sready" => {
                        let p = px.clone();
                        features::ext_list(&ui, move |json| { let _ = p.send_event(Ev::ExtList(json)); });
                    }
                    "new" => { open = Some(HOME.into()); open_incog = false; menu_open = false; panel.clear(); tsearch_open = false; sug = json!([]); sug_q.clear(); stop_find(&mut find_open, &mut find_q, &mut find_state, tab); }
                    "newincog" | "incognito" => {
                        open = Some(HOME.into()); open_incog = true; menu_open = false; panel.clear(); tsearch_open = false; sug = json!([]); sug_q.clear();
                        stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                    }
                    "tabsearch" => {
                        tsearch_open = !tsearch_open; menu_open = false; panel.clear(); sug = json!([]); sug_q.clear();
                        stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                        if tsearch_open { focus = false; let _ = ui.focus(); }
                        else if let Some(t) = tabs.iter().find(|x| x.id == cur) { let _ = t.view.focus(); }
                    }
                    "tsel" => {
                        if let Ok(id) = a.parse::<u32>() {
                            stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                            if activate_tab(&mut tabs, &mut cur, id) {
                                panel.clear(); menu_open = false; tabctx = None;
                                if let Some(t) = tabs.iter().find(|x| x.id == cur) { let _ = t.view.focus(); }
                            }
                        }
                        tsearch_open = false;
                    }
                    "tsclose" => { tsearch_open = false; if let Some(t) = tabs.iter().find(|x| x.id == cur) { let _ = t.view.focus(); } }
                    "zoomin" | "zoomout" | "zoomreset" => {
                        if let Some(t) = tabs.iter_mut().find(|x| x.id == cur) {
                            let z = match c.as_str() { "zoomin" => (t.zoom + 0.1).min(5.0), "zoomout" => (t.zoom - 0.1).max(0.25), _ => 1.0 };
                            let z = (z * 100.0).round() / 100.0;
                            t.zoom = z;
                            let _ = t.view.zoom(z);
                        }
                    }
                    "reader" => if let Some(t) = tab.filter(|t| !t.url.starts_with(HOME)) {
                        let font = cfg["read_font"].as_f64().unwrap_or(19.0).clamp(13.0, 34.0);
                        let _ = t.view.evaluate_script(&features::reader_js(font));
                    },
                    "fontdec" | "fontinc" => {
                        let cur_f = cfg["read_font"].as_f64().unwrap_or(19.0);
                        let nf = (cur_f + if c == "fontinc" { 1.0 } else { -1.0 }).clamp(13.0, 34.0);
                        cfg["read_font"] = json!(nf);
                        let _ = fs::write(&cfile, cfg.to_string());
                        if let Some(t) = tab {
                            let _ = t.view.evaluate_script(&format!("(()=>{{const r=document.getElementById('__lum_reader');if(r)r.style.fontSize='{nf}px';}})()"));
                        }
                    }
                    "vtabs" => {
                        cfg["vtabs"] = json!(cfg["vtabs"].as_bool() != Some(true));
                        let _ = fs::write(&cfile, cfg.to_string());
                        menu_open = false;
                    }
                    "bbar" => {
                        cfg["bbar"] = json!(cfg["bbar"].as_bool() != Some(true));
                        let _ = fs::write(&cfile, cfg.to_string());
                    }
                    "theme" => {
                        let next = match a.as_str() { "dark" | "light" | "system" => a.as_str(), _ => if cfg["theme"].as_str() == Some("dark") { "light" } else { "dark" } };
                        cfg["theme"] = json!(next);
                        let _ = fs::write(&cfile, cfg.to_string());
                        let nl = features::resolve_theme(&cfg) == "light";
                        if nl != light { light = nl; paint_title(win_hwnd, light); }
                    }
                    "openext" => {
                        let url = if a.starts_with("http") { a.clone() } else { tab.map(|t| t.url.clone()).unwrap_or_default() };
                        if url.starts_with("http") {
                            features::open_external(&url, "system", &browsers);
                        }
                    }
                    "regdefault" => { def_msg = features::register_default_browser(); }
                    "go" => { panel.clear(); menu_open = false; tsearch_open = false; sug = json!([]); sug_q.clear(); stop_find(&mut find_open, &mut find_q, &mut find_state, tab); if let Some(t) = tab { let _ = t.view.load_url(&target(&a, cfg["engine"].as_str().unwrap_or(""))); let _ = t.view.focus(); } }
                    "back" => if let Some(t) = tab { let _ = t.view.evaluate_script("history.back()"); },
                    "fwd" => if let Some(t) = tab { let _ = t.view.evaluate_script("history.forward()"); },
                    "reload" => if let Some(t) = tab { let _ = t.view.evaluate_script("location.reload()"); },
                    "sel" => {
                        stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                        let id = a.parse().unwrap_or(cur);
                        panel.clear(); menu_open = false; tsearch_open = false; tabctx = None;
                        if activate_tab(&mut tabs, &mut cur, id) {
                            if let Some(t) = tabs.iter().find(|x| x.id == cur) {
                                let _ = t.view.focus();
                                if t.url.starts_with(COOKIES_URL) {
                                    cook_busy = true; cook_dirty = true;
                                    let p = px.clone();
                                    cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                                }
                            }
                        }
                    }
                    "next" | "prev" => if let Some(i) = tabs.iter().position(|x| x.id == cur) {
                        stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                        let n = tabs.len();
                        let nid = tabs[(i + if c == "next" { 1 } else { n - 1 }) % n].id;
                        panel.clear(); menu_open = false; tsearch_open = false; tabctx = None;
                        if activate_tab(&mut tabs, &mut cur, nid) {
                            if let Some(t) = tabs.iter().find(|x| x.id == cur) {
                                let _ = t.view.focus();
                                if t.url.starts_with(COOKIES_URL) {
                                    cook_busy = true; cook_dirty = true;
                                    let p = px.clone();
                                    cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                                }
                            }
                        }
                    },
                    "preview" => {
                        if let Ok(id) = a.parse::<u32>() {
                            if let Some(t) = tabs.iter().find(|x| x.id == id) {
                                if t.sleeping {
                                    let _ = px.send_event(Ev::Preview(id, String::new()));
                                } else {
                                    let p = px.clone();
                                    cdp_screenshot(&t.view, move |img| { let _ = p.send_event(Ev::Preview(id, img)); });
                                }
                            }
                        }
                    }
                    "pvopen" => { pv_open = a == "1"; }
                    "focus" => {
                        focus = !focus; menu_open = false; panel.clear(); pv_open = false; tsearch_open = false; sug = json!([]); sug_q.clear();
                        stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                        if focus { let _ = ui.evaluate_script("closeMenu()"); }
                        if let Some(t) = tabs.iter().find(|x| x.id == cur) { let _ = t.view.focus(); }
                    }
                    "close" => {
                        let id: u32 = a.parse().unwrap_or(0);
                        menu_open = false; tsearch_open = false; 
                        stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                        loading.retain(|x| *x != id);
                        if let Some(i) = tabs.iter().position(|x| x.id == id) {
                            tabs.remove(i);
                            if fs_owner == Some(id) {
                                fs_owner = None;
                                if fullscreen {
                                    fullscreen = false;
                                    let _ = window.set_fullscreen(None);
                                    window.set_maximized(true);
                                }
                            }
                            if tabs.is_empty() { open = Some(HOME.into()); }
                            else if cur == id { let nid = tabs[i.min(tabs.len() - 1)].id; activate_tab(&mut tabs, &mut cur, nid); }
                            if let Some(t) = tabs.iter().find(|t| t.id == cur) { let _ = t.view.focus(); }
                        }
                    }
                    "star" => if let Some(t) = tab.filter(|t| !t.url.starts_with(HOME)) {
                        let b = data["book"].as_array_mut().unwrap();
                        if !b.iter().any(|v| v[1] == t.url.as_str()) { b.insert(0, json!([t.title, t.url])); }
                    },
                    "addr" => { panel.clear(); menu_open = false; tsearch_open = false; stop_find(&mut find_open, &mut find_q, &mut find_state, tab); let _ = ui.focus(); let _ = ui.evaluate_script("u.focus();u.select()"); }
                    "panel" => { panel = if panel == a { String::new() } else { a }; menu_open = false; tsearch_open = false; imp = Value::Null; stop_find(&mut find_open, &mut find_q, &mut find_state, tab); }
                    "esc" => if find_open {
                        stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                        if let Some(t) = tabs.iter().find(|x| x.id == cur) { let _ = t.view.focus(); }
                    } else if tsearch_open {
                        tsearch_open = false;
                        if let Some(t) = tabs.iter().find(|x| x.id == cur) { let _ = t.view.focus(); }
                    } else if focus {
                        focus = false;
                        if let Some(t) = tabs.iter().find(|x| x.id == cur) { let _ = t.view.focus(); }
                    } else if menu_open { let _ = ui.evaluate_script("closeMenu()"); } else if !first && !panel.is_empty() { let _ = ui.evaluate_script("bye('closepanel')"); },
                    "closepanel" => if !first { panel.clear(); menu_open = false; },
                    /* -------- find in page -------- */
                    "find" => {
                        if a.is_empty() {
                            // Ctrl+F: open the find bar (or refocus it if it is already open)
                            if find_open {
                                let _ = ui.focus();
                                let _ = ui.evaluate_script("focusFind()");
                            } else {
                                find_open = true; menu_open = false; panel.clear(); focus = false;
                                find_q.clear(); find_state = json!({"q": "", "n": 0, "i": -1}); find_seq = 0;
                                let _ = ui.focus();
                            }
                        } else if let Ok(v) = serde_json::from_str::<Value>(&a) {
                            let q = v["q"].as_str().unwrap_or("").to_string();
                            let dir = v["dir"].as_i64().unwrap_or(1) as i32;
                            let step = v["step"].as_bool().unwrap_or(false);
                            find_q = q.clone();
                            if let Some(t) = tab { run_find(&t.view, &q, dir, step, &px); }
                        }
                    }
                    "findclose" => {
                        stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                        if let Some(t) = tabs.iter().find(|x| x.id == cur) { let _ = t.view.focus(); }
                    }
                    "addbook" => if let Ok((n, u)) = serde_json::from_str::<(String, String)>(&a) {
                        if !u.trim().is_empty() {
                            let u = target(&u, cfg["engine"].as_str().unwrap_or(""));
                            let b = data["book"].as_array_mut().unwrap();
                            if !b.iter().any(|v| v[1] == u.as_str()) { b.push(json!([n, u])); }
                        }
                    },
                    "clear" => if a == "book" || a == "hist" || a == "down" { data[a.as_str()] = json!([]); },
                    "engine" => { cfg["engine"] = a.into(); let _ = fs::write(&cfile, cfg.to_string()); }
                    "ad" => { BLOCK.fetch_xor(true, Relaxed); }
                    "menu" => { menu_open = a == "1"; if menu_open { panel.clear(); imp = Value::Null; tsearch_open = false; stop_find(&mut find_open, &mut find_q, &mut find_state, tab); } }
                    /* -------- internal tabs: settings & cookies -------- */
                    "settings" | "set" | "opencookies" | "cookiestab" | "cookies" => {
                        menu_open = false; panel.clear(); tsearch_open = false; sug = json!([]); sug_q.clear(); stop_find(&mut find_open, &mut find_q, &mut find_state, tab);
                        let want = if c == "settings" || c == "set" { SETTINGS_URL } else { COOKIES_URL };
                        if let Some(t) = tabs.iter().find(|t| t.url.starts_with(want)) {
                            cur = t.id; let _ = t.view.focus();
                            if want == COOKIES_URL {
                                cook_busy = true; cook_dirty = true;
                                let p = px.clone();
                                cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                            }
                        } else { pending.push_back((want.to_string(), false, false)); }
                    }
                    "openhist" => { panel = "hist".into(); menu_open = false; }
                    "open" => if a.starts_with("http://") || a.starts_with("https://") {
                        let cur_inc = tabs.iter().find(|x| x.id == cur).map_or(false, |x| x.incognito);
                        open = Some(a.clone()); open_incog = cur_inc; menu_open = false; panel.clear(); tsearch_open = false; sug = json!([]); sug_q.clear();
                    }
                    "openfolder" => {
                        let p = match a.as_str() { "data" => dir.clone(), "downloads" => downloads_dir(), _ => exp_base.clone() };
                        let _ = fs::create_dir_all(&p);
                        let _ = std::process::Command::new("explorer").arg(&p).spawn();
                    }
                    "export" => {
                        let kind = a.as_str();
                        if kind == "cookies" || kind == "all" {
                            exp = json!(tr(lang, "Экспортирую…", "Exporting…"));
                            let (p, k) = (px.clone(), kind.to_string());
                            cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookExport(k, json)); });
                        } else {
                            exp = json!(run_export(kind, &data, &cookies, &exp_base, lang));
                        }
                    }
                    "impcookies" | "imp" => {
                        let rows = rows_from_json(&a);
                        let (ok, fail) = import_cookies(&ui, &rows);
                        let en = lang == "en";
                        let text = if rows.is_empty() {
                            tr(lang, "В файле не найдено Cookie", "No cookies found in the file")
                        } else if en {
                            format!("Cookies imported: {ok}{}", if fail > 0 { format!(", errors: {fail}") } else { String::new() })
                        } else {
                            format!("Импортировано Cookie: {ok}{}", if fail > 0 { format!(", ошибок: {fail}") } else { String::new() })
                        };
                        if src == "cook" { cook_msg = text.clone(); } else { cimp = json!(text); }
                        cook_busy = true; cook_dirty = true;
                        let p = px.clone();
                        cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                    }
                    "cookclear" => {
                        let ok = cookie_manager(&ui).map(|cm| unsafe { cm.DeleteAllCookies().is_ok() }).unwrap_or(false);
                        cimp = json!(if ok { tr(lang, "Все Cookie удалены", "All cookies deleted") } else { tr(lang, "Не удалось удалить Cookie", "Could not delete cookies") });
                        cook_busy = true; cook_dirty = true;
                        let p = px.clone();
                        cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                    }
                    "list" => {
                        cook_msg.clear(); cook_busy = true; cook_dirty = true;
                        let p = px.clone();
                        cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                    }
                    "del" => {
                        if let Ok(v) = serde_json::from_str::<Value>(&a) {
                            let (n, d, pth) = (v["name"].as_str().unwrap_or(""), v["domain"].as_str().unwrap_or(""), v["path"].as_str().unwrap_or("/"));
                            let ok = delete_cookie(&ui, n, d, pth);
                            cook_msg = if ok { tr(lang, &format!("Cookie «{n}» удалён"), &format!("Cookie “{n}” deleted")) } else { tr(lang, "Не удалось удалить Cookie", "Could not delete the cookie") };
                        }
                        cook_busy = true; cook_dirty = true;
                        let p = px.clone();
                        cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                    }
                    "delall" => {
                        let ok = cookie_manager(&ui).map(|cm| unsafe { cm.DeleteAllCookies().is_ok() }).unwrap_or(false);
                        cook_msg = tr(lang, if ok { "Все Cookie удалены" } else { "Не удалось удалить Cookie" }, if ok { "All cookies deleted" } else { "Could not delete cookies" });
                        cook_busy = true; cook_dirty = true;
                        let p = px.clone();
                        cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                    }
                    "add" => {
                        if let Ok(v) = serde_json::from_str::<Value>(&a) {
                            if let Some(r) = row_from_json(&v) {
                                let (ok, _) = import_cookies(&ui, std::slice::from_ref(&r));
                                cook_msg = if ok > 0 { tr(lang, &format!("Cookie «{}» добавлен", r.name), &format!("Cookie “{}” added", r.name)) } else { tr(lang, "Не удалось добавить Cookie — проверьте домен и имя", "Could not add the cookie — check the domain and name") };
                            }
                        }
                        cook_busy = true; cook_dirty = true;
                        let p = px.clone();
                        cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                    }
                    "save" => if let Ok(mut v) = serde_json::from_str::<Value>(&a) {
                        let was_first = first;
                        if !v["lang"].is_string() { v["lang"] = json!(lang_of(&cfg)); }
                        if let Some(o) = v.as_object_mut() { o.remove("update_url"); o.remove("autoupd"); }
                        cfg = v; first = false; panel.clear(); menu_open = false;
                        let _ = fs::write(&cfile, cfg.to_string());
                        spawn_update_check(px.clone(), &cfg, &mut upd, &ufile);
                        // tray icon follows the "minimize to tray" setting
                        let want_tray = cfg["tray"].as_bool() != Some(false);
                        if want_tray != tray_on {
                            tray_on = want_tray;
                            if tray_on { let _ = tray_add(win_hwnd); } else { tray_remove(win_hwnd); }
                        }
                        // apply side effects: theme, hotkeys, autostart, content-script flags
                        let nl = features::resolve_theme(&cfg) == "light";
                        if nl != light { light = nl; paint_title(win_hwnd, light); }
                        if let Ok(mut b) = binds.write() { *b = features::binds_from_cfg(&cfg); }
                        let now_auto = cfg["autostart"].as_bool() == Some(true);
                        if now_auto != auto_on { auto_on = now_auto; std::thread::spawn(move || features::set_autostart(now_auto)); }
                        let js = features::cfg_js(&cfg);
                        for t in &tabs { let _ = t.view.evaluate_script(&js); }
                        if was_first {
                            let next = launch_url.take().unwrap_or_else(|| HOME.to_string());
                            if let Some(t) = tab { let _ = t.view.load_url(&next); } else if tabs.is_empty() { open = Some(next); }
                        }
                    },
                    "import" => {
                        let req: Value = serde_json::from_str(&a).unwrap_or(Value::Null);
                        let id = req["browser"].as_str().unwrap_or("");
                        let (wb, wh, wc) = (req["book"].as_bool().unwrap_or(false), req["hist"].as_bool().unwrap_or(false), req["cookies"].as_bool().unwrap_or(false));
                        let r = import::collect(id);
                        let en = lang == "en";
                        let mut parts: Vec<String> = Vec::new();
                        if wb {
                            let b = data["book"].as_array_mut().unwrap();
                            let mut added = 0;
                            for (name, url) in &r.bookmarks {
                                if !b.iter().any(|v| v[1] == url.as_str()) { b.push(json!([name, url])); added += 1; }
                            }
                            parts.push(if en { format!("bookmarks +{added}") } else { format!("закладок +{added}") });
                        }
                        if wh {
                            let h = data["hist"].as_array_mut().unwrap();
                            let mut added = 0;
                            for (title, url) in r.history.iter().rev() {
                                if !h.iter().any(|v| v[1] == url.as_str()) { h.insert(0, json!([title, url])); added += 1; }
                            }
                            h.truncate(500);
                            parts.push(if en { format!("history +{added}") } else { format!("истории +{added}") });
                        }
                        if wc {
                            let (ok, fail) = import_cookies(&ui, &r.cookies);
                            let mut s = if en { format!("cookies +{ok}") } else { format!("Cookie +{ok}") };
                            if fail > 0 { s.push_str(&if en { format!(", errors: {fail}") } else { format!(", ошибок: {fail}") }); }
                            if r.skipped > 0 { s.push_str(&if en { format!(", encrypted by the browser (v20): {}", r.skipped) } else { format!(", зашифровано браузером (v20): {}", r.skipped) }); }
                            if r.cookies_locked { s.push_str(if en { ", the cookie database is locked by a running browser — close it and retry" } else { ", база Cookie занята запущенным браузером — закройте его и повторите" }); }
                            parts.push(s);
                            cook_busy = true; cook_dirty = true;
                            let p = px.clone();
                            cdp_get_all_cookies(&ui, move |json| { let _ = p.send_event(Ev::CookList(json)); });
                        }
                        let mut text = if parts.is_empty() {
                            if en { "Nothing selected".to_string() } else { "Ничего не выбрано".to_string() }
                        } else if en { format!("Imported: {}", parts.join(", ")) } else { format!("Импортировано: {}", parts.join(", ")) };
                        if r.extensions > 0 {
                            if en { text.push_str(&format!(". Chrome/Edge extensions found: {} — install them in Settings → Extensions (unpacked folder or .crx/.zip)", r.extensions)); }
                            else { text.push_str(&format!(". Найдено расширений Chrome/Edge: {} — установите их в «Настройки → Расширения» (папка или .crx/.zip)", r.extensions)); }
                        }
                        imp = json!(text);
                        browsers = import::detect();
                    }
                    /* -------- passwords (Settings → Пароли) -------- */
                    "pwadd" => if let Ok(v) = serde_json::from_str::<Value>(&a) {
                        let site = v["site"].as_str().unwrap_or("");
                        let user = v["username"].as_str().unwrap_or("");
                        let pass = v["password"].as_str().unwrap_or("");
                        if features::pw_upsert(&mut pw_items, site, user, pass, now_unix()) {
                            features::save_passwords(&pw_path, &pw_items);
                        }
                    },
                    "pwdel" => {
                        let id: u64 = a.parse().unwrap_or(0);
                        let before = pw_items.len();
                        pw_items.retain(|p| p.id != id);
                        if pw_items.len() != before { features::save_passwords(&pw_path, &pw_items); }
                    }
                    "pwclear" => {
                        pw_items.clear();
                        features::save_passwords(&pw_path, &pw_items);
                    }
                    /* -------- extensions (Settings → Расширения) -------- */
                    "extlist" => {
                        let p = px.clone();
                        features::ext_list(&ui, move |json| { let _ = p.send_event(Ev::ExtList(json)); });
                    }
                    "extadddir" | "extaddfile" => {
                        let title = tr(lang, "Выберите расширение", "Choose an extension");
                        let picked = if c == "extadddir" { features::pick_folder(&title) } else { features::pick_file(&title, "Расширения (*.crx;*.zip)|*.crx;*.zip") };
                        if let Some(p) = picked {
                            install_extension(&ui, &ext_dir, &p, c == "extadddir", &px, &mut ext_pending, &mut ext_msg, lang);
                        }
                    }
                    "exttoggle" => if let Ok(v) = serde_json::from_str::<Value>(&a) {
                        let id = v["id"].as_str().unwrap_or("").to_string();
                        let on = v["on"].as_bool().unwrap_or(false);
                        if !id.is_empty() {
                            let p = px.clone();
                            features::ext_enable(&ui, &id, on, move |r| { let _ = p.send_event(Ev::ExtResult(r)); });
                        }
                    },
                    "extremove" => {
                        let id = a.trim().to_string();
                        if !id.is_empty() {
                            let folder = ext_meta.get(&id).and_then(|m| m["dir"].as_str()).map(String::from);
                            ext_pending_del.push_back(folder.unwrap_or_default());
                            let p = px.clone();
                            features::ext_remove(&ui, &id, move |r| { let _ = p.send_event(Ev::ExtResult(r)); });
                        }
                    }
                    "extstore" => {
                        let u = if a.starts_with("http") { a.clone() } else { "https://chromewebstore.google.com/".to_string() };
                        open = Some(u); open_incog = false; menu_open = false; panel.clear();
                    }
                    /* -------- profile archive: export / import / move to another device -------- */
                    "profexport" => {
                        let en = lang == "en";
                        match features::export_profile(&dir, &exp_base) {
                            Ok(path) => prof_msg = json!(if en { format!("Profile archive saved: {path}") } else { format!("Архив профиля сохранён: {path}") }),
                            Err(e) => prof_msg = json!(if en { format!("Could not export the profile: {e}") } else { format!("Не удалось экспортировать профиль: {e}") }),
                        }
                    }
                    "profimport" => {
                        let en = lang == "en";
                        let title = tr(lang, "Выберите архив профиля Lumina", "Choose a Lumina profile archive");
                        if let Some(zip) = features::pick_file(&title, "Архив (*.zip)|*.zip") {
                            match features::import_profile(&zip, &dir) {
                                Ok(n) => {
                                    // reload everything that came from disk
                                    data = read_json(&file).unwrap_or(Value::Null);
                                    for k in ["book", "hist", "down"] { if !data[k].is_array() { data[k] = json!([]); } }
                                    if let Some(v) = read_json(&cfile) { if v.is_object() { cfg = v; } }
                                    if !cfg["lang"].is_string() { cfg["lang"] = json!("ru"); }
                                    first = cfg["name"].as_str().map_or(true, |n| n.is_empty());
                                    pw_items = features::load_passwords(&pw_path);
                                    ext_meta = read_json(&ext_meta_path).unwrap_or_else(|| json!({}));
                                    if !ext_meta.is_object() { ext_meta = json!({}); }
                                    let nl = features::resolve_theme(&cfg) == "light";
                                    if nl != light { light = nl; paint_title(win_hwnd, light); }
                                    if let Ok(mut b) = binds.write() { *b = features::binds_from_cfg(&cfg); }
                                    let js = features::cfg_js(&cfg);
                                    for t in &tabs { let _ = t.view.evaluate_script(&js); }
                                    let p = px.clone();
                                    features::ext_list(&ui, move |json| { let _ = p.send_event(Ev::ExtList(json)); });
                                    prof_msg = json!(if en { format!("Profile restored: {n} file(s). Bookmarks, history, settings and passwords are reloaded; open a new tab to see the restored data.") } else { format!("Профиль восстановлен: файлов — {n}. Закладки, история, настройки и пароли перечитаны; откройте новую вкладку, чтобы увидеть данные.") });
                                }
                                Err(e) => prof_msg = json!(if en { format!("Could not import the profile: {e}") } else { format!("Не удалось импортировать профиль: {e}") }),
                            }
                        }
                    }
                    /* -------- address bar suggestions (history + bookmarks) -------- */
                    "sug" => {
                        let q = a.trim().to_lowercase();
                        let mut out: Vec<Value> = Vec::new();
                        if !q.is_empty() {
                            for v in data["book"].as_array().unwrap() {
                                let (t, u) = (v[0].as_str().unwrap_or(""), v[1].as_str().unwrap_or(""));
                                if t.to_lowercase().contains(&q) || u.to_lowercase().contains(&q) { out.push(json!({"t": t, "u": u, "k": "b"})); }
                                if out.len() >= 3 { break; }
                            }
                            for v in data["hist"].as_array().unwrap() {
                                let (t, u) = (v[0].as_str().unwrap_or(""), v[1].as_str().unwrap_or(""));
                                if out.iter().any(|x| x["u"] == u) { continue; }
                                if t.to_lowercase().contains(&q) || u.to_lowercase().contains(&q) { out.push(json!({"t": t, "u": u, "k": "h"})); }
                                if out.len() >= 8 { break; }
                            }
                        }
                        sug = json!(out); sug_q = a.trim().to_string(); sug_seq = sug_seq.wrapping_add(1);
                    }
                    /* -------- tabs: reorder, pin, sleep -------- */
                    "tabmove" => if let Ok(v) = serde_json::from_str::<Value>(&a) {
                        let id = v["id"].as_u64().unwrap_or(0) as u32;
                        let mut to = v["to"].as_u64().unwrap_or(0) as usize;
                        if let Some(from) = tabs.iter().position(|t| t.id == id) {
                            let pin = tabs[from].pinned;
                            let pins = tabs.iter().filter(|t| t.pinned).count();
                            // pinned tabs always stay at the front of the strip
                            if pin { to = to.min(pins.saturating_sub(1)); } else { to = to.max(pins); }
                            to = to.min(tabs.len().saturating_sub(1));
                            if to != from { let t = tabs.remove(from); tabs.insert(to, t); }
                        }
                    },
                    "tabpin" => if let Ok(id) = a.trim().parse::<u32>() {
                        if let Some(t) = tabs.iter_mut().find(|t| t.id == id) { t.pinned = !t.pinned; }
                        tabs.sort_by_key(|t| !t.pinned);
                        tabctx = None;
                    },
                    "tabctx" => {
                        if a.is_empty() { tabctx = None; }
                        else if let Ok(v) = serde_json::from_str::<Value>(&a) {
                            let id = v["id"].as_u64().unwrap_or(0) as u32;
                            if tabs.iter().any(|t| t.id == id) {
                                menu_open = false; panel.clear(); tsearch_open = false; pv_open = false;
                                tabctx = Some(json!({"id": id, "x": v["x"].as_f64().unwrap_or(0.0), "y": v["y"].as_f64().unwrap_or(0.0)}));
                            }
                        }
                    },
                    "tabctxclose" => { tabctx = None; },
                    "sleep" => if let Ok(id) = a.trim().parse::<u32>() {
                        if id != cur {
                            if let Some(t) = tabs.iter_mut().find(|t| t.id == id) {
                                if !t.sleeping && suspend_view(&t.view) { t.sleeping = true; }
                            }
                        }
                        tabctx = None;
                    },
                    "wake" => if let Ok(id) = a.trim().parse::<u32>() {
                        if let Some(t) = tabs.iter_mut().find(|t| t.id == id) { wake_tab(t); }
                        tabctx = None;
                    },
                    /* -------- downloads -------- */
                    "dlopen" => if !a.is_empty() {
                        let p = HSTRING::from(a.as_str());
                        unsafe { let _ = ShellExecuteW(None, w!("open"), PCWSTR(p.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL); }
                    },
                    "dlfolder" => if !a.is_empty() {
                        let _ = std::process::Command::new("explorer").arg(format!("/select,\"{a}\"")).spawn();
                    },
                    "dlcancel" => {
                        let op = dl_ops.lock().ok().and_then(|m| m.get(&a).cloned());
                        if let Some(op) = op {
                            if let Ok(mut c) = dl_canceled.lock() { c.insert(a.clone()); }
                            unsafe { let _ = op.Cancel(); }
                        }
                    },
                    "dlretry" => {
                        let url = data["down"].as_array()
                            .and_then(|d| d.iter().find(|v| v[0].as_str() == Some(a.as_str())))
                            .and_then(|v| v.get(2)).and_then(|u| u.as_str()).unwrap_or("").to_string();
                        if url.starts_with("http://") || url.starts_with("https://") {
                            data["down"].as_array_mut().unwrap().retain(|v| v[0].as_str() != Some(a.as_str()));
                            let inc = tabs.iter().find(|t| t.id == cur).map_or(false, |t| t.incognito);
                            pending.push_back((url, inc, false));
                        }
                    },
                    /* -------- updates: What's New / dismiss -------- */
                    "whatsnew" => {
                        menu_open = false; panel.clear(); tsearch_open = false;
                        if let Some(tid) = tabs.iter().find(|t| t.url.starts_with(WHATSNEW_URL)).map(|t| t.id) {
                            if activate_tab(&mut tabs, &mut cur, tid) { if let Some(t) = tabs.iter().find(|t| t.id == tid) { let _ = t.view.focus(); } }
                        } else {
                            pending.push_back((WHATSNEW_URL.to_string(), false, false));
                        }
                    },
                    "upddismiss" => {
                        let v = a.trim().to_string();
                        if !v.is_empty() { upd["dismissed"] = json!(v); let _ = fs::write(&ufile, upd.to_string()); }
                        menu_open = false;
                    },
                    _ => {}
                }
            }
            _ => return,
        }
        let mut spawned = false;
        let sz: LogicalSize<f64> = window.inner_size().to_logical(window.scale_factor());
        let chrome_hidden = focus || fullscreen;
        let (ty0, th0) = if chrome_hidden { (0.0, sz.height) } else { (92.0, sz.height - 92.0) };
        loop {
            let (url, incog, pin) = match open.take() {
                Some(u) => { let f = open_incog; open_incog = false; (u, f, false) }
                None => match pending.pop_front() { Some((u, f, p)) => (u, f, p), None => break },
            };
            let id = next; next += 1;
            let (p1, p2, p4) = (px.clone(), px.clone(), px.clone());
            let (p6, p7, p8) = (px.clone(), px.clone(), px.clone());
            let ic = icon_uri.clone();
            let lg = lang_of(&cfg);
            let upd_snap = upd.clone();
            let th_snap: &'static str = if light { "light" } else { "dark" };
            let mut vb = WebViewBuilder::new_with_web_context(&mut ctx)
                .with_bounds(rect(ty0, sz.width, th0))
                .with_background_color(chrome_bg)
                .with_custom_protocol("glass".into(), move |_, req| {
                    let body = match req.uri().path() {
                        "/settings" => include_str!("settings.html").replace("/*CSS*/", include_str!("glass.css")).replace("/*ICON*/", ic.as_str()),
                        "/cookies" => include_str!("cookies.html").replace("/*CSS*/", include_str!("glass.css")).replace("/*LANG*/", lg),
                        "/whatsnew" => whatsnew_page(&upd_snap, lg, th_snap),
                        _ => include_str!("home.html").replace("/*CSS*/", include_str!("glass.css")).replace("/*SNOW*/", include_str!("snow.js")),
                    };
                    wry::http::Response::builder()
                        .header("Content-Type", "text/html; charset=utf-8")
                        .header("Cache-Control", "no-store")
                        .body(std::borrow::Cow::<[u8]>::Owned(body.into_bytes())).unwrap()
                })
                .with_ipc_handler(move |r| {
                    let uri = r.uri().to_string();
                    let body = r.body().clone();
                    if body.starts_with("LUMINA_PW|") { let _ = p6.send_event(Ev::Pw(id, body)); }
                    else if uri.starts_with(SETTINGS_URL) { let _ = p6.send_event(Ev::Set(body)); }
                    else if uri.starts_with(COOKIES_URL) { let _ = p6.send_event(Ev::Cook(body)); }
                    else if uri.starts_with(HOME) { let _ = p6.send_event(Ev::Home(id, body)); }
                })
                .with_navigation_handler(move |u| {
                    let ok = !is_ad(&u);
                    if ok { let _ = p7.send_event(Ev::Load(id, true)); }
                    ok
                })
                .with_new_window_req_handler(move |u, _| { let _ = p1.send_event(Ev::Open(u)); NewWindowResponse::Deny })
                .with_document_title_changed_handler(move |t| { let _ = p2.send_event(Ev::Title(id, t)); })
                .with_on_page_load_handler(move |e, u| match e {
                    PageLoadEvent::Started => { let _ = p8.send_event(Ev::Load(id, true)); }
                    PageLoadEvent::Finished => { let _ = p8.send_event(Ev::Loaded(id, u)); }
                });
            if incog {
                // InPrivate DataStore: cookies, storage and history of this tab vanish when it closes
                vb = vb.with_incognito(true);
            }
            // Chromium extensions (Chrome Web Store / unpacked folders, WebView2 ≥ 1.0.2210.55) are enabled
            // at environment level; incognito tabs still use an InPrivate controller (ephemeral data).
            vb = vb.with_browser_extensions_enabled(true);
            let view = vb.build_as_child(&window);
            if let Ok(view) = view {
                let _ = view.set_visible(true);
                raise(ui_hwnd);
                let _ = block_ads(&view);
                let _ = hotkeys(&view, px.clone(), binds.clone());
                let _ = watch_fullscreen(&view, id, px.clone());
                attach_downloads(&view, id, p4.clone(), dl_ops.clone(), dl_canceled.clone());
                features::install_content_script(&view, &cfg);
                let _ = view.load_url(&url);
                tabs.push(Tab { id, title: String::new(), url, view, incognito: incog, zoom: 1.0, pinned: pin, sleeping: false, last_active: Instant::now() });
                if let Some(prev) = tabs.iter_mut().find(|t| t.id == cur) { prev.last_active = Instant::now(); }
                cur = id; panel.clear(); menu_open = false; tsearch_open = false; tabctx = None; sug = json!([]); sug_q.clear();
                spawned = true;
            }
        }
        if let Some(idx) = pending_cur.take() {
            if let Some(id) = tabs.get(idx).map(|t| t.id) {
                activate_tab(&mut tabs, &mut cur, id);
                if let Some(t) = tabs.iter().find(|t| t.id == cur) { let _ = t.view.focus(); }
            }
        }
        if spawned { stop_find(&mut find_open, &mut find_q, &mut find_state, None); }
        let sug_open = !sug.as_array().map_or(true, |x| x.is_empty());
        let overlay = !panel.is_empty() || menu_open || pv_open || find_open || tsearch_open || sug_open || tabctx.is_some();
        let size: LogicalSize<f64> = window.inner_size().to_logical(window.scale_factor());
        let vtabs = cfg["vtabs"].as_bool() == Some(true);
        let bbar_on = cfg["bbar"].as_bool() == Some(true);
        let top_h = if bbar_on && !vtabs { 126.0 } else { 92.0 };
        let x0 = if vtabs && !chrome_hidden { 232.0_f64.min(size.width) } else { 0.0 };
        // Layout: focus / fullscreen hides the chrome; the overlay stretches the UI webview over the whole window
        // (the page underneath is shown from a screenshot); vertical tabs keep the UI as a full-height left column.
        let (ux, uy, uw, uh) = if chrome_hidden {
            (0.0, 0.0, 0.0, 0.0)
        } else if overlay {
            (0.0, 0.0, size.width, size.height)
        } else if vtabs {
            (0.0, 0.0, 232.0_f64.min(size.width), size.height)
        } else {
            (0.0, 0.0, size.width, top_h)
        };
        if ui_bounds_last != Some((ux, uy, uw, uh)) {
            ui_bounds_last = Some((ux, uy, uw, uh));
            let _ = ui.set_bounds(rect4(ux, uy, uw, uh));
        }
        if ui_vis == chrome_hidden {
            ui_vis = !chrome_hidden;
            let _ = ui.set_visible(ui_vis);
            // hiding the toolbar webview drops keyboard focus to the frame; hand it back to the page
            if chrome_hidden { if let Some(t) = tabs.iter().find(|x| x.id == cur) { let _ = t.view.focus(); } }
        }
        // Every tab stays on screen at the same spot; the current one is raised above the rest.
        // Keeping background tabs rendered lets the DevTools protocol capture their screenshots for hover previews
        // (a hidden WebView2 stops painting and returns no image). Focus / fullscreen hides the toolbar so the page fills the window.
        let (tx, ty, tw, th) = if chrome_hidden { (0.0, 0.0, size.width, size.height) } else { (x0, top_h, size.width - x0, size.height - top_h) };
        let mut relayout = false;
        if tab_layout != Some((tx, ty, tw, th)) {
            tab_layout = Some((tx, ty, tw, th));
            relayout = true;
            for t in &tabs {
                let _ = t.view.set_bounds(rect4(tx, ty, tw, th));
                let _ = t.view.set_visible(!t.sleeping);
            }
        }
        // Touch the sibling Z-order only when the active tab, the overlay state or the layout really changed:
        // re-raising every event loop pass makes WebView2 repaint and flash.
        if spawned || relayout || cur != raised_cur || overlay != raised_ov {
            if let Some(t) = tabs.iter().find(|x| x.id == cur) { raise(view_hwnd(&t.view)); }
            raise(ui_hwnd);
            raised_cur = cur; raised_ov = overlay;
        }
        // Keep a screenshot of the current tab ready: it is the backdrop of the full-window overlay.
        if cur != shot_seen_cur {
            shot_seen_cur = cur;
            if shot_for != cur { cur_shot.clear(); }
            shot_at = None;
        }
        // While the find bar is open the page scrolls to matches behind the overlay, so refresh the backdrop faster.
        let fresh_ms = if find_open { 240 } else { 1200 };
        let gap_ms = if find_open { 180 } else { 350 };
        let want_fresh = overlay && shot_time.map_or(true, |t| t.elapsed() > Duration::from_millis(fresh_ms));
        let need_shot = (shot_for != cur || want_fresh)
            && shot_at.map_or(true, |(id, t)| id != cur || t.elapsed() > Duration::from_millis(gap_ms));
        if need_shot && tabs.iter().any(|t| t.id == cur) {
            shot_at = Some((cur, Instant::now()));
            ask_shot(&tabs, cur, &px);
        }
        let pv = pv_msg.take();
        let theme = if light { "light" } else { "dark" };
        let cur_tab = tabs.iter().find(|t| t.id == cur);
        let upd_ver = upd["ver"].as_str().map(str::trim).unwrap_or("");
        let upd_dis = upd["dismissed"].as_str().unwrap_or("");
        let newver = if !upd_ver.is_empty() && ver_gt(upd_ver, VERSION) && upd_dis != upd_ver { upd_ver } else { "" };
        let newver_url = if newver.is_empty() { "" } else { upd["url"].as_str().unwrap_or("") };
        let state = json!({
            "tabs": tabs.iter().map(|t| json!({"id": t.id, "title": t.title, "url": t.url, "inc": t.incognito, "pin": t.pinned, "sleep": t.sleeping})).collect::<Vec<_>>(),
            "cur": cur, "url": cur_tab.map(|t| t.url.as_str()).filter(|u| !u.starts_with(HOME)).unwrap_or(""),
            "cfg": cfg, "first": first,
            "theme": theme, "zoom": cur_tab.map(|t| t.zoom).unwrap_or(1.0),
            "vtabs": cfg["vtabs"].as_bool() == Some(true),
            "bbar": cfg["bbar"].as_bool() == Some(true),
            "book": data["book"],
            "keys": features::merged_keys(&cfg),
            "ts": tsearch_open, "tabctx": tabctx,
            "sug": {"q": sug_q, "items": sug, "seq": sug_seq},
            "ad": BLOCK.load(Relaxed), "panel": panel, "menu": menu_open, "list": data[panel.as_str()],
            "browsers": &browsers, "imp": &imp,
            "focus": focus, "loading": loading.contains(&cur), "pv": pv,
            "newver": newver, "newver_url": newver_url,
            "ov": overlay, "shot": if overlay { cur_shot.as_str() } else { "" },
            "find": if find_open { json!({"open": true, "q": find_state["q"].clone(), "n": find_state["n"].clone(), "i": find_state["i"].clone(), "seq": find_seq}) } else { json!({"open": false}) },
        });
        let _ = ui.evaluate_script(&format!("S({state})"));
        let home = json!({"cfg": cfg, "book": data["book"], "theme": theme});
        for t in tabs.iter().filter(|t| t.url.starts_with(HOME) && !t.url.starts_with(SETTINGS_URL) && !t.url.starts_with(COOKIES_URL)) {
            let _ = t.view.evaluate_script(&format!("window.H&&H({home})"));
        }
        if tabs.iter().any(|t| t.url.starts_with(SETTINGS_URL)) {
            let st = json!({
                "cfg": cfg, "first": first, "version": VERSION, "theme": theme,
                "dir": dir.to_string_lossy(), "expdir": exp_base.to_string_lossy(),
                "stats": {
                    "book": data["book"].as_array().map_or(0, |a| a.len()),
                    "hist": data["hist"].as_array().map_or(0, |a| a.len()),
                    "down": data["down"].as_array().map_or(0, |a| a.len()),
                    "tabs": tabs.len(),
                },
                "browsers": &browsers, "imp": &imp, "cimp": &cimp, "exp": &exp,
                "exts": &exts, "extmsg": &ext_msg,
                "pw": features::pw_json(&pw_items),
                "prof": &prof_msg, "defmsg": &def_msg,
                                "keys": features::merged_keys(&cfg),
            });
            for t in tabs.iter().filter(|t| t.url.starts_with(SETTINGS_URL)) {
                let _ = t.view.evaluate_script(&format!("window.G&&G({st})"));
            }
        }
        let cur_lang = lang_of(&cfg);
        if (cook_dirty || cook_lang != cur_lang) && tabs.iter().any(|t| t.url.starts_with(COOKIES_URL)) {
            cook_dirty = false;
            cook_lang = cur_lang.to_string();
            cook_seq = cook_seq.wrapping_add(1);
            let st = json!({"cookies": &cookies, "msg": &cook_msg, "busy": cook_busy, "seq": cook_seq, "lang": cur_lang, "theme": theme});
            for t in tabs.iter().filter(|t| t.url.starts_with(COOKIES_URL)) {
                let _ = t.view.evaluate_script(&format!("window.C&&C({st})"));
            }
        }
        // never overwrite the saved session before the startup restore has opened its tabs
        if !first && cfg["restore"].as_bool() != Some(false) && tabs.iter().any(|t| !t.incognito) { save_session(&sess_file, &tabs, cur); }
        let _ = fs::write(&file, data.to_string());
    });
}
