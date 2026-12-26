use crate::models::{BookmarkItem, PersistedState, UserProfile};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_2;
use windows::core::{Interface, HSTRING, PCWSTR};
use wry::{WebView, WebViewExtWindows};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedBrowserProfile {
    pub id: String,
    pub browser: String,
    pub engine: String, // "chromium" | "firefox"
    pub profile_name: String,
    pub email: String,
    pub profile_dir: String,
    pub has_bookmarks: bool,
    pub has_cookies: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableCookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    #[serde(default = "default_path")]
    pub path: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default, alias = "httpOnly", alias = "http_only")]
    pub http_only: bool,
    #[serde(default, alias = "expirationDate", alias = "expires")]
    pub expiration_date: Option<f64>,
}

fn default_path() -> String {
    "/".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableSessionBundle {
    pub format: String,
    pub exported_from: String,
    pub exported_at: u64,
    #[serde(default)]
    pub profiles: Vec<UserProfile>,
    #[serde(default)]
    pub bookmarks: Vec<BookmarkItem>,
    #[serde(default)]
    pub cookies: Vec<PortableCookie>,
}

/// Scans installed Windows browsers: Chrome, Edge, Brave, Vivaldi, Chromium,
/// Opera, Opera GX, Opera Mini (custom), and Mozilla Firefox.
pub fn scan_installed_browsers() -> Vec<DetectedBrowserProfile> {
    let mut out = Vec::new();
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let roaming = std::env::var("APPDATA").unwrap_or_default();

    let chromium_roots: Vec<(&str, PathBuf)> = vec![
        ("Google Chrome", PathBuf::from(&local).join("Google\\Chrome\\User Data")),
        ("Microsoft Edge", PathBuf::from(&local).join("Microsoft\\Edge\\User Data")),
        ("Brave", PathBuf::from(&local).join("BraveSoftware\\Brave-Browser\\User Data")),
        ("Vivaldi", PathBuf::from(&local).join("Vivaldi\\User Data")),
        ("Chromium", PathBuf::from(&local).join("Chromium\\User Data")),
        ("Yandex", PathBuf::from(&local).join("Yandex\\YandexBrowser\\User Data")),
        ("Arc", PathBuf::from(&local).join("Packages\\TheBrowserCompany.Arc_ttt1ap7aakyb4\\LocalCache\\Local\\Arc\\User Data")),
    ];

    for (browser, root) in chromium_roots {
        if !root.exists() {
            continue;
        }
        scan_chromium_user_data(browser, &root, &mut out);
    }

    // Opera, Opera GX, Opera Crypto (single-profile roaming roots)
    let opera_roots: Vec<(&str, PathBuf)> = vec![
        ("Opera", PathBuf::from(&roaming).join("Opera Software\\Opera Stable")),
        ("Opera GX", PathBuf::from(&roaming).join("Opera Software\\Opera GX Stable")),
        ("Opera Air / Mini", PathBuf::from(&roaming).join("Opera Software\\Opera Mini")),
    ];
    for (browser, dir) in opera_roots {
        if dir.exists() {
            let (name, email) = read_chromium_profile_meta(&dir, "Default");
            let has_bm = dir.join("Bookmarks").exists();
            let has_ck = dir.join("Network\\Cookies").exists() || dir.join("Cookies").exists();
            out.push(DetectedBrowserProfile {
                id: format!("{}:Default", browser.to_lowercase().replace(' ', "_")),
                browser: browser.to_string(),
                engine: "chromium".to_string(),
                profile_name: if name.is_empty() { "Principal".into() } else { name },
                email,
                profile_dir: dir.to_string_lossy().to_string(),
                has_bookmarks: has_bm,
                has_cookies: has_ck,
            });
        }
    }

    // Mozilla Firefox & Firefox-based
    let ff_roots: Vec<(&str, PathBuf)> = vec![
        ("Mozilla Firefox", PathBuf::from(&roaming).join("Mozilla\\Firefox\\Profiles")),
        ("LibreWolf", PathBuf::from(&roaming).join("librewolf\\Profiles")),
        ("Zen Browser", PathBuf::from(&roaming).join("zen\\Profiles")),
    ];
    for (browser, profiles_dir) in ff_roots {
        if let Ok(entries) = fs::read_dir(&profiles_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let has_places = p.join("places.sqlite").exists();
                let has_cookies = p.join("cookies.sqlite").exists();
                if !has_places && !has_cookies {
                    continue;
                }
                let dir_name = entry.file_name().to_string_lossy().to_string();
                let email = read_firefox_account_email(&p);
                out.push(DetectedBrowserProfile {
                    id: format!("ff:{dir_name}"),
                    browser: browser.to_string(),
                    engine: "firefox".to_string(),
                    profile_name: dir_name.clone(),
                    email,
                    profile_dir: p.to_string_lossy().to_string(),
                    has_bookmarks: has_places,
                    has_cookies,
                });
            }
        }
    }

    out
}

fn scan_chromium_user_data(browser: &str, root: &Path, out: &mut Vec<DetectedBrowserProfile>) {
    let mut found_any = false;
    // Try Local State -> profile.info_cache
    if let Ok(raw) = fs::read_to_string(root.join("Local State")) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(cache) = v["profile"]["info_cache"].as_object() {
                for (folder, meta) in cache {
                    let pdir = root.join(folder);
                    if !pdir.exists() {
                        continue;
                    }
                    found_any = true;
                    let name = meta["gaia_name"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| meta["name"].as_str())
                        .unwrap_or(folder)
                        .to_string();
                    let email = meta["user_name"].as_str().unwrap_or("").to_string();
                    let has_bm = pdir.join("Bookmarks").exists();
                    let has_ck = pdir.join("Network\\Cookies").exists() || pdir.join("Cookies").exists();
                    out.push(DetectedBrowserProfile {
                        id: format!("{}:{folder}", browser.to_lowercase().replace(' ', "_")),
                        browser: browser.to_string(),
                        engine: "chromium".to_string(),
                        profile_name: name,
                        email,
                        profile_dir: pdir.to_string_lossy().to_string(),
                        has_bookmarks: has_bm,
                        has_cookies: has_ck,
                    });
                }
            }
        }
    }

    if !found_any {
        let def = root.join("Default");
        if def.exists() {
            let (name, email) = read_chromium_profile_meta(&def, "Default");
            out.push(DetectedBrowserProfile {
                id: format!("{}:Default", browser.to_lowercase().replace(' ', "_")),
                browser: browser.to_string(),
                engine: "chromium".to_string(),
                profile_name: if name.is_empty() { "Default".into() } else { name },
                email,
                profile_dir: def.to_string_lossy().to_string(),
                has_bookmarks: def.join("Bookmarks").exists(),
                has_cookies: def.join("Network\\Cookies").exists() || def.join("Cookies").exists(),
            });
        }
    }
}

fn read_chromium_profile_meta(profile_dir: &Path, fallback: &str) -> (String, String) {
    if let Ok(raw) = fs::read_to_string(profile_dir.join("Preferences")) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            let name = v["profile"]["name"].as_str().unwrap_or(fallback).to_string();
            let email = v["account_info"]
                .as_array()
                .and_then(|a| a.first())
                .and_then(|o| o["email"].as_str())
                .unwrap_or("")
                .to_string();
            return (name, email);
        }
    }
    (fallback.to_string(), String::new())
}

fn read_firefox_account_email(profile_dir: &Path) -> String {
    if let Ok(raw) = fs::read_to_string(profile_dir.join("signedInUser.json")) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(em) = v["accountData"]["email"].as_str() {
                return em.to_string();
            }
        }
    }
    String::new()
}

/// Imports profile/account + bookmarks (with folders) from a Chromium, Opera, Edge, Chrome, or custom profile directory.
pub fn import_browser_profile_data(
    browser: &str,
    profile_name: &str,
    email: &str,
    profile_dir: &Path,
    persisted: &mut PersistedState,
) -> String {
    let mut imported_bm = 0usize;
    let mut imported_prof = false;

    // 1. Import / update Profile & Account metadata
    let clean_name = if profile_name.trim().is_empty() {
        browser.to_string()
    } else {
        format!("{profile_name} ({browser})")
    };
    let provider = if email.contains("@gmail.") || browser.contains("Chrome") {
        "google"
    } else if email.contains("@outlook.") || email.contains("@hotmail.") || browser.contains("Edge") {
        "microsoft"
    } else if browser.contains("Firefox") {
        "firefox"
    } else if browser.contains("Opera") {
        "opera"
    } else {
        "imported"
    };

    let already = persisted.profiles.iter().any(|p| {
        (!email.is_empty() && p.email.eq_ignore_ascii_case(email))
            || p.name.eq_ignore_ascii_case(&clean_name)
    });
    if !already {
        let new_id = format!(
            "imp-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(1)
        );
        persisted.profiles.push(UserProfile {
            id: new_id,
            name: clean_name,
            email: email.to_string(),
            provider: provider.to_string(),
            avatar_color: "#2563EB".to_string(),
            sync_enabled: !email.is_empty(),
            last_synced: 0,
        });
        imported_prof = true;
    }

    // 2. Import Bookmarks JSON (Chromium / Chrome / Edge / Brave / Vivaldi / Opera / Opera GX)
    let bm_file = profile_dir.join("Bookmarks");
    if bm_file.exists() {
        if let Ok(raw) = fs::read_to_string(&bm_file) {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if let Some(roots) = v["roots"].as_object() {
                    for (_rk, rv) in roots {
                        collect_chromium_bookmarks(rv, "", &mut persisted.bookmarks, &mut imported_bm);
                    }
                }
            }
        }
    }

    format!(
        "Importado desde {browser}: {} marcadores{}",
        imported_bm,
        if imported_prof { " y perfil añadido" } else { " (perfil ya existente)" }
    )
}

fn collect_chromium_bookmarks(
    node: &Value,
    folder: &str,
    dest: &mut Vec<BookmarkItem>,
    count: &mut usize,
) {
    let kind = node["type"].as_str().unwrap_or("");
    let name = node["name"].as_str().unwrap_or("").trim();
    if kind == "url" {
        if let Some(url) = node["url"].as_str() {
            if (url.starts_with("http://") || url.starts_with("https://"))
                && !dest.iter().any(|b| b.url.eq_ignore_ascii_case(url))
            {
                let host = url
                    .split("://")
                    .nth(1)
                    .unwrap_or("")
                    .split('/')
                    .next()
                    .unwrap_or("");
                dest.push(BookmarkItem {
                    title: if name.is_empty() { host.to_string() } else { name.to_string() },
                    url: url.to_string(),
                    favicon: format!("https://www.google.com/s2/favicons?domain={host}&sz=64"),
                    folder: folder.to_string(),
                });
                *count += 1;
            }
        }
    } else if let Some(children) = node["children"].as_array() {
        let next_folder = if !name.is_empty()
            && name != "Bookmarks bar"
            && name != "Barra de marcadores"
            && name != "Other bookmarks"
            && name != "Otros marcadores"
            && name != "Synced bookmarks"
        {
            name
        } else {
            folder
        };
        for ch in children {
            collect_chromium_bookmarks(ch, next_folder, dest, count);
        }
    }
}

/// Exports ALL Parrot cookies (via WebView2 CookieManager) + profiles + bookmarks to a portable JSON file.
pub fn export_parrot_session_file(
    webview: &WebView,
    persisted: &PersistedState,
    dest: &Path,
) -> Result<usize, String> {
    let raw_cookies = webview
        .cookies()
        .map_err(|e| format!("No se pudieron leer las cookies de Parrot: {e}"))?;

    let cookies: Vec<PortableCookie> = raw_cookies
        .into_iter()
        .map(|c| {
            let exp = c.expires_datetime().map(|dt| dt.unix_timestamp() as f64);
            PortableCookie {
                name: c.name().to_string(),
                value: c.value().to_string(),
                domain: c.domain().unwrap_or("").to_string(),
                path: c.path().unwrap_or("/").to_string(),
                secure: c.secure().unwrap_or(false),
                http_only: c.http_only().unwrap_or(false),
                expiration_date: exp,
            }
        })
        .collect();

    let count = cookies.len();
    let bundle = PortableSessionBundle {
        format: "parrot-session-v1".to_string(),
        exported_from: "Parrot Desktop".to_string(),
        exported_at: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
        profiles: persisted.profiles.clone(),
        bookmarks: persisted.bookmarks.clone(),
        cookies,
    };

    let json = serde_json::to_string_pretty(&bundle)
        .map_err(|e| format!("Error serializando sesión: {e}"))?;
    fs::write(dest, json).map_err(|e| format!("No se pudo escribir el archivo: {e}"))?;
    Ok(count)
}

/// Parses cookies from:
/// 1) Parrot Session Bundle JSON (`{ "cookies": [...] }`)
/// 2) Standard Cookie-Editor / EditThisCookie JSON array (`[{ "domain": ..., "name": ..., "value": ... }]`)
/// 3) Netscape `cookies.txt` format (Chrome/Edge/Firefox/Opera/Opera GX/Opera Mini extensions)
pub fn parse_cookies_file(path: &Path) -> Result<(Vec<PortableCookie>, Option<PortableSessionBundle>), String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("No se pudo leer el archivo: {e}"))?;
    let trimmed = raw.trim();

    if trimmed.starts_with('{') {
        if let Ok(bundle) = serde_json::from_str::<PortableSessionBundle>(trimmed) {
            return Ok((bundle.cookies.clone(), Some(bundle)));
        }
    }
    if trimmed.starts_with('[') {
        if let Ok(list) = serde_json::from_str::<Vec<PortableCookie>>(trimmed) {
            return Ok((list, None));
        }
    }

    // Fallback: Netscape cookies.txt (tab-separated 7 columns)
    let mut list = Vec::new();
    for line in trimmed.lines() {
        let l = line.trim();
        if l.is_empty() || (l.starts_with('#') && !l.starts_with("#HttpOnly_")) {
            continue;
        }
        let (http_only, clean) = if let Some(rest) = l.strip_prefix("#HttpOnly_") {
            (true, rest)
        } else {
            (false, l)
        };
        let cols: Vec<&str> = clean.split('\t').collect();
        if cols.len() >= 7 {
            let domain = cols[0].trim().to_string();
            let path = cols[2].trim().to_string();
            let secure = cols[3].trim().eq_ignore_ascii_case("TRUE");
            let exp = cols[4].trim().parse::<f64>().ok().filter(|&x| x > 0.0);
            let name = cols[5].trim().to_string();
            let value = cols[6].to_string();
            if !domain.is_empty() && !name.is_empty() {
                list.push(PortableCookie {
                    name,
                    value,
                    domain,
                    path: if path.is_empty() { "/".into() } else { path },
                    secure,
                    http_only,
                    expiration_date: exp,
                });
            }
        }
    }

    if list.is_empty() {
        return Err("No se encontraron cookies válidas (usa formato JSON o Netscape cookies.txt).".into());
    }
    Ok((list, None))
}

/// Injects cookies natively into Parrot's WebView2 CookieManager (supports HttpOnly & Secure session cookies!).
pub fn inject_cookies_into_webview(webview: &WebView, cookies: &[PortableCookie]) -> Result<usize, String> {
    let controller = webview.controller();
    let core = unsafe { controller.CoreWebView2() }
        .map_err(|e| format!("CoreWebView2 no disponible: {e}"))?;
    let wv2: ICoreWebView2_2 = core
        .cast()
        .map_err(|e| format!("ICoreWebView2_2 no disponible: {e}"))?;
    let mgr = unsafe { wv2.CookieManager() }
        .map_err(|e| format!("CookieManager no disponible: {e}"))?;

    let mut added = 0usize;
    for c in cookies {
        if c.name.trim().is_empty() || c.domain.trim().is_empty() {
            continue;
        }
        let name = HSTRING::from(c.name.trim());
        let value = HSTRING::from(c.value.as_str());
        let domain = HSTRING::from(c.domain.trim());
        let path = HSTRING::from(if c.path.trim().is_empty() { "/" } else { c.path.trim() });

        unsafe {
            if let Ok(ck) = mgr.CreateCookie(
                PCWSTR::from_raw(name.as_ptr()),
                PCWSTR::from_raw(value.as_ptr()),
                PCWSTR::from_raw(domain.as_ptr()),
                PCWSTR::from_raw(path.as_ptr()),
            ) {
                let _ = ck.SetIsHttpOnly(c.http_only);
                let _ = ck.SetIsSecure(c.secure);
                if let Some(exp) = c.expiration_date {
                    if exp > 0.0 {
                        let _ = ck.SetExpires(exp);
                    }
                }
                if mgr.AddOrUpdateCookie(&ck).is_ok() {
                    added += 1;
                }
            }
        }
    }
    Ok(added)
}
