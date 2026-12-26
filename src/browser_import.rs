use crate::models::{BookmarkItem, BrowserSubProfile, HistoryItem, PersistedState, SavedCredential, UserProfile};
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
            source_browser: browser.to_string(),
            sub_profiles: Vec::new(),
            active_sub_profile_id: "all".to_string(),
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

    if imported_bm > 0 {
        persisted.show_bookmarks_bar = true;
    }
    format!(
        "Importado desde {browser}: {} marcadores{}",
        imported_bm,
        if imported_prof { " y perfil añadido" } else { " (perfil ya existente)" }
    )
}

/// Imports ALL detected profiles of a given browser into ONE single unified Parrot profile,
/// storing each original profile as a switchable `BrowserSubProfile` (A, B, C... or "all").
pub fn import_entire_browser(
    browser: &str,
    detected: &[DetectedBrowserProfile],
    persisted: &mut PersistedState,
) -> String {
    let matching: Vec<&DetectedBrowserProfile> = detected
        .iter()
        .filter(|d| d.browser.eq_ignore_ascii_case(browser))
        .collect();
    if matching.is_empty() {
        return format!("No se encontraron perfiles de {browser}.");
    }

    let mut sub_profiles: Vec<BrowserSubProfile> = Vec::new();
    let mut total_bm = 0usize;
    let mut total_hist = 0usize;
    let mut primary_email = String::new();

    for (idx, d) in matching.iter().enumerate() {
        let pdir = Path::new(&d.profile_dir);
        let mut sub_bms = Vec::new();
        let mut cnt = 0usize;
        let bm_file = pdir.join("Bookmarks");
        if bm_file.exists() {
            if let Ok(raw) = fs::read_to_string(&bm_file) {
                if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                    if let Some(roots) = v["roots"].as_object() {
                        for (_rk, rv) in roots {
                            collect_chromium_bookmarks(rv, "", &mut sub_bms, &mut cnt);
                        }
                    }
                }
            }
        }
        // Extract preferences (search engine, custom links / pinned sites, startup preference)
        let (pref_engine, pref_pinned, pref_startup) = extract_chromium_preferences(pdir);
        for pb in pref_pinned {
            if !sub_bms.iter().any(|x| x.url.eq_ignore_ascii_case(&pb.url)) {
                sub_bms.push(pb);
                cnt += 1;
            }
        }
        if idx == 0 && !pref_startup.is_empty() {
            persisted.startup_mode = pref_startup;
        }
        // Extract unencrypted visited URLs from History / Top Sites / places.sqlite for omnibox suggestions
        let sub_hist = extract_unencrypted_history_urls(pdir);
        total_hist += sub_hist.len();
        total_bm += cnt;
        if primary_email.is_empty() && !d.email.is_empty() {
            primary_email = d.email.clone();
        }
        sub_profiles.push(BrowserSubProfile {
            id: format!("sub-{}", idx + 1),
            name: if d.profile_name.trim().is_empty() {
                format!("Perfil {}", idx + 1)
            } else {
                d.profile_name.clone()
            },
            email: d.email.clone(),
            bookmarks: sub_bms,
            credentials: Vec::new(),
            history: sub_hist,
            search_engine: pref_engine,
            cookies_json: String::new(),
        });
    }

    let prof_id = format!("browser-{}", browser.to_lowercase().replace(' ', "_"));
    let provider = if browser.contains("Edge") {
        "microsoft"
    } else if browser.contains("Chrome") {
        "google"
    } else if browser.contains("Firefox") {
        "firefox"
    } else if browser.contains("Opera") {
        "opera"
    } else {
        "imported"
    };

    if let Some(existing) = persisted.profiles.iter_mut().find(|p| p.id == prof_id || p.source_browser.eq_ignore_ascii_case(browser)) {
        // Preserve already-imported credentials/cookies per sub-profile if matching by name/email
        for sp in &mut sub_profiles {
            if let Some(old) = existing.sub_profiles.iter().find(|o| o.name.eq_ignore_ascii_case(&sp.name) || (!sp.email.is_empty() && o.email.eq_ignore_ascii_case(&sp.email))) {
                sp.credentials = old.credentials.clone();
                sp.cookies_json = old.cookies_json.clone();
            }
        }
        existing.sub_profiles = sub_profiles;
        existing.active_sub_profile_id = "all".to_string();
        if existing.email.is_empty() {
            existing.email = primary_email;
        }
        persisted.active_profile_id = existing.id.clone();
    } else {
        persisted.profiles.push(UserProfile {
            id: prof_id.clone(),
            name: browser.to_string(),
            email: primary_email,
            provider: provider.to_string(),
            avatar_color: "#2563EB".to_string(),
            sync_enabled: true,
            last_synced: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
            source_browser: browser.to_string(),
            sub_profiles,
            active_sub_profile_id: "all".to_string(),
        });
        persisted.active_profile_id = prof_id;
    }

    let _ = apply_active_profile_view(persisted);
    if total_bm > 0 {
        persisted.show_bookmarks_bar = true;
    }
    format!(
        "Perfil único '{browser}' creado con {} sub-perfil(es), {total_bm} marcadores y {total_hist} sitios visitados.",
        matching.len()
    )
}

fn extract_chromium_preferences(profile_dir: &Path) -> (String, Vec<BookmarkItem>, String) {
    let mut engine = String::new();
    let mut pinned = Vec::new();
    let mut startup = String::new();
    if let Ok(raw) = fs::read_to_string(profile_dir.join("Preferences")) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(se_url) = v["default_search_provider_data"]["template_url_data"]["url"].as_str() {
                let low = se_url.to_lowercase();
                if low.contains("bing.com") {
                    engine = "bing".into();
                } else if low.contains("duckduckgo.com") {
                    engine = "duckduckgo".into();
                } else if low.contains("google.com") {
                    engine = "google".into();
                } else if low.contains("yahoo.com") {
                    engine = "yahoo".into();
                }
            }
            if let Some(r) = v["session"]["restore_on_startup"].as_u64() {
                startup = if r == 1 { "continue".into() } else { "new_tab".into() };
            }
            if let Some(links) = v["custom_links"]["list"].as_array() {
                for l in links {
                    if let Some(u) = l["url"].as_str() {
                        if u.starts_with("http://") || u.starts_with("https://") {
                            let title = l["title"].as_str().unwrap_or(u).to_string();
                            let host = u.split("://").nth(1).unwrap_or("").split('/').next().unwrap_or("");
                            pinned.push(BookmarkItem {
                                title,
                                url: u.to_string(),
                                favicon: format!("https://www.google.com/s2/favicons?domain={host}&sz=64"),
                                folder: String::new(),
                            });
                        }
                    }
                }
            }
        }
    }
    (engine, pinned, startup)
}

/// Safely extracts unencrypted visited https:// URLs from browser History / Top Sites / places.sqlite
/// (standard unencrypted browsing history used for URL bar suggestions).
fn extract_unencrypted_history_urls(profile_dir: &Path) -> Vec<HistoryItem> {
    let mut out = Vec::new();
    let candidates = [
        profile_dir.join("Top Sites"),
        profile_dir.join("History"),
        profile_dir.join("places.sqlite"),
    ];
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    for src in candidates {
        if !src.exists() {
            continue;
        }
        let tmp = std::env::temp_dir().join(format!("parrot_hist_scan_{}_{}.tmp", ts, out.len()));
        if fs::copy(&src, &tmp).is_err() {
            continue;
        }
        if let Ok(bytes) = fs::read(&tmp) {
            // Limit scan to first 4 MB for fast, low-RAM import
            let slice = &bytes[..bytes.len().min(4 * 1024 * 1024)];
            let mut i = 0usize;
            while i + 8 < slice.len() && out.len() < 160 {
                if &slice[i..i + 8] == b"https://" {
                    let mut j = i + 8;
                    while j < slice.len() && (j - i) < 180 {
                        let b = slice[j];
                        if b.is_ascii_graphic() && b != b'"' && b != b'\'' && b != b'<' && b != b'>' && b != b'\\' {
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    if let Ok(u) = std::str::from_utf8(&slice[i..j]) {
                        let clean = u.trim_end_matches(['.', ',', ';', ')']);
                        if clean.len() > 11 && !clean.contains("googleusercontent") && !clean.contains("gstatic") && !clean.contains("favicon") {
                            if let Some(host) = clean.split("://").nth(1).and_then(|s| s.split('/').next()) {
                                if host.contains('.') && !out.iter().any(|h: &HistoryItem| h.url.eq_ignore_ascii_case(clean)) {
                                    out.push(HistoryItem {
                                        title: host.to_string(),
                                        url: clean.to_string(),
                                        timestamp: ts,
                                    });
                                }
                            }
                        }
                    }
                    i = j;
                } else {
                    i += 1;
                }
            }
        }
        let _ = fs::remove_file(&tmp);
    }
    out
}

/// Applies the active profile + active sub-profile ("all" or specific sub-profile A/B/C)
/// to `persisted.bookmarks` and `persisted.credentials`, returning any stored cookies to inject.
pub fn apply_active_profile_view(persisted: &mut PersistedState) -> Vec<PortableCookie> {
    let active_prof = persisted
        .profiles
        .iter()
        .find(|p| p.id == persisted.active_profile_id)
        .cloned();
    let Some(prof) = active_prof else {
        return Vec::new();
    };
    if prof.sub_profiles.is_empty() {
        return Vec::new();
    }
    let sub_id = if prof.active_sub_profile_id.is_empty() {
        "all"
    } else {
        prof.active_sub_profile_id.as_str()
    };

    let selected: Vec<&BrowserSubProfile> = if sub_id == "all" {
        prof.sub_profiles.iter().collect()
    } else {
        prof.sub_profiles
            .iter()
            .filter(|s| s.id == sub_id)
            .collect()
    };

    let mut merged_bms: Vec<BookmarkItem> = Vec::new();
    let mut merged_creds: Vec<SavedCredential> = Vec::new();
    let mut merged_hist: Vec<HistoryItem> = Vec::new();
    let mut merged_cookies: Vec<PortableCookie> = Vec::new();
    let mut chosen_engine = String::new();

    for sp in selected {
        if chosen_engine.is_empty() && !sp.search_engine.is_empty() {
            chosen_engine = sp.search_engine.clone();
        }
        for bm in &sp.bookmarks {
            if !merged_bms.iter().any(|x| x.url.eq_ignore_ascii_case(&bm.url)) {
                merged_bms.push(bm.clone());
            }
        }
        for cr in &sp.credentials {
            if !merged_creds.iter().any(|x| x.site.eq_ignore_ascii_case(&cr.site) && x.username.eq_ignore_ascii_case(&cr.username)) {
                merged_creds.push(cr.clone());
            }
        }
        for hi in &sp.history {
            if !merged_hist.iter().any(|x| x.url.eq_ignore_ascii_case(&hi.url)) {
                merged_hist.push(hi.clone());
            }
        }
        if !sp.cookies_json.trim().is_empty() {
            if let Ok(ck) = serde_json::from_str::<Vec<PortableCookie>>(&sp.cookies_json) {
                merged_cookies.extend(ck);
            }
        }
    }

    if !chosen_engine.is_empty() {
        persisted.search_engine = chosen_engine;
    }
    if !merged_bms.is_empty() {
        persisted.bookmarks = merged_bms;
        persisted.show_bookmarks_bar = true;
    }
    for hi in merged_hist {
        if !persisted.history.iter().any(|x| x.url.eq_ignore_ascii_case(&hi.url)) {
            persisted.history.push(hi);
        }
    }
    for cr in merged_creds {
        if !persisted.credentials.iter().any(|x| x.site.eq_ignore_ascii_case(&cr.site) && x.username.eq_ignore_ascii_case(&cr.username)) {
            persisted.credentials.push(cr);
        }
    }
    merged_cookies
}

/// Parses official password CSV exports from Edge, Chrome, Brave, Opera, Opera GX, and Firefox.
pub fn parse_passwords_csv(path: &Path) -> Result<Vec<SavedCredential>, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("No se pudo leer el archivo CSV: {e}"))?;
    let mut lines = raw.lines();
    let header_line = lines.next().ok_or("El archivo CSV está vacío.")?;
    let headers: Vec<String> = split_csv_line(header_line)
        .into_iter()
        .map(|h| h.trim().trim_start_matches('\u{feff}').to_lowercase())
        .collect();

    let url_idx = headers.iter().position(|h| h == "url" || h == "origin" || h == "site");
    let user_idx = headers.iter().position(|h| h == "username" || h == "user" || h == "email" || h == "login");
    let pass_idx = headers.iter().position(|h| h == "password" || h == "pass");
    let name_idx = headers.iter().position(|h| h == "name" || h == "title" || h == "note");

    let (ui, pi) = match (user_idx, pass_idx) {
        (Some(u), Some(p)) => (u, p),
        _ => return Err("El CSV no tiene columnas 'username' y 'password' (usa la exportación oficial de Edge/Chrome/Firefox/Opera).".into()),
    };

    let mut out = Vec::new();
    let base_ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(1);

    for (i, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let cols = split_csv_line(line);
        let username = cols.get(ui).cloned().unwrap_or_default().trim().to_string();
        let password = cols.get(pi).cloned().unwrap_or_default();
        if username.is_empty() || password.is_empty() {
            continue;
        }
        let raw_url = url_idx.and_then(|idx| cols.get(idx)).cloned().unwrap_or_default();
        let site = raw_url
            .split("://")
            .nth(1)
            .unwrap_or(&raw_url)
            .split('/')
            .next()
            .unwrap_or(&raw_url)
            .trim()
            .to_lowercase();
        let note = name_idx.and_then(|idx| cols.get(idx)).cloned().unwrap_or_default();
        if site.is_empty() {
            continue;
        }
        out.push(SavedCredential {
            id: format!("csv-{base_ts}-{i}"),
            site,
            username,
            password,
            note,
        });
    }
    if out.is_empty() {
        return Err("No se encontraron contraseñas válidas en el archivo CSV.".into());
    }
    Ok(out)
}

fn split_csv_line(line: &str) -> Vec<String> {
    let mut res = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == ',' && !in_quotes {
            res.push(cur);
            cur = String::new();
        } else {
            cur.push(c);
        }
    }
    res.push(cur);
    res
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
