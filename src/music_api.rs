use crate::discord_rpc::{DiscordListenState, NowPlayingInfo};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub const MUSIC_SERVER_PORT: u16 = 47825;

static YOUTUBE_HTML: &str = include_str!("../assets/player_youtube.html");
static YTMUSIC_HTML: &str = include_str!("../assets/player_ytmusic.html");
static SPOTIFY_HTML: &str = include_str!("../assets/player_spotify.html");
static STREAM_CACHE: OnceLock<Mutex<HashMap<String, (String, Instant)>>> = OnceLock::new();
static STREAM_INFO_CACHE: OnceLock<Mutex<HashMap<String, (Value, Instant)>>> = OnceLock::new();
static YT_SESSION_CACHE: OnceLock<Mutex<Option<(String, String, Instant)>>> = OnceLock::new();
static ACCOUNT_SYNC_STORE: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();

fn stream_info_cache() -> &'static Mutex<HashMap<String, (Value, Instant)>> {
    STREAM_INFO_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn yt_session_cache() -> &'static Mutex<Option<(String, String, Instant)>> {
    YT_SESSION_CACHE.get_or_init(|| Mutex::new(None))
}

fn proxy_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .build()
}

fn account_store() -> &'static Mutex<HashMap<String, Value>> {
    ACCOUNT_SYNC_STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MusicTrack {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: String,
    pub duration_secs: f64,
    pub views_text: String,
    pub views_num: u64,
    pub thumbnail: String,
    pub is_official: bool,
    pub has_video: bool,
    pub source: String, // "ytmusic" | "youtube" | "spotify"
    pub share_url: String,
    pub score: i32,
}

fn parse_views_count(s: &str) -> u64 {
    let low = s.to_lowercase().replace(',', ".");
    let mut num_str = String::new();
    for ch in low.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            num_str.push(ch);
        } else if !num_str.is_empty() {
            break;
        }
    }
    let base: f64 = num_str.parse().unwrap_or(0.0);
    if base <= 0.0 {
        return 0;
    }
    if low.contains("b ") || low.contains("mil millones") || low.contains("b views") {
        (base * 1_000_000_000.0) as u64
    } else if low.contains(" m") || low.contains("m ") || low.contains("mill") || low.contains("m views") {
        (base * 1_000_000.0) as u64
    } else if low.contains(" k") || low.contains("k ") || low.contains("mil ") || low.contains("k views") {
        (base * 1_000.0) as u64
    } else {
        base as u64
    }
}

pub fn seed_account(service: &str, name: &str) {
    if name.trim().is_empty() {
        return;
    }
    account_store().lock().unwrap().insert(
        service.to_lowercase(),
        json!({ "connected": true, "service": service, "name": name.trim() }),
    );
}

fn cache_map() -> &'static Mutex<HashMap<String, (String, Instant)>> {
    STREAM_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn find_tool(name: &str) -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for rel in [
                dir.join(name),
                dir.join("tools").join(name),
                dir.join("..").join("..").join("assets").join("bin").join(name),
                dir.join("..").join("..").join("tools").join(name),
            ] {
                if rel.exists() {
                    return Some(rel);
                }
            }
        }
    }
    for rel in [
        PathBuf::from("tools").join(name),
        PathBuf::from("assets").join("bin").join(name),
    ] {
        if rel.exists() {
            return Some(rel);
        }
    }
    Some(PathBuf::from(name))
}

fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn parse_query(qs: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in qs.split('&') {
        if pair.is_empty() {
            continue;
        }
        let mut kv = pair.splitn(2, '=');
        let k = url_decode(kv.next().unwrap_or(""));
        let v = url_decode(kv.next().unwrap_or(""));
        if !k.is_empty() {
            map.insert(k, v);
        }
    }
    map
}

fn parse_duration_secs(dur: &str) -> f64 {
    let parts: Vec<f64> = dur
        .split(':')
        .filter_map(|p| p.trim().parse::<f64>().ok())
        .collect();
    match parts.len() {
        2 => parts[0] * 60.0 + parts[1],
        3 => parts[0] * 3600.0 + parts[1] * 60.0 + parts[2],
        _ => 0.0,
    }
}

/// Official-track anti-cover scoring algorithm (strictly YouTube / YouTube Music / Spotify)
fn score_track(query: &str, title: &str, artist: &str, dur_secs: f64) -> (i32, bool) {
    let q = query.to_lowercase();
    let t = title.to_lowercase();
    let a = artist.to_lowercase();
    let mut score: i32 = 20;
    let mut official = false;

    if a.ends_with(" - topic") || a.contains(" - topic") {
        score += 48;
        official = true;
    }
    if a.contains("vevo") || t.contains("official audio") || t.contains("audio oficial") {
        score += 40;
        official = true;
    }
    if t.contains("official video") || t.contains("official music video") || t.contains("video oficial") {
        score += 34;
        official = true;
    }
    if t.contains("lyrics") || t.contains("letra") {
        score += 12;
    }

    // Penalize covers, karaoke, slowed/reverb, remixes unless explicitly requested by the user
    let noisy_terms = [
        "cover", "karaoke", "instrumental", "8d audio", "8d ", "slowed", "reverb",
        "nightcore", "sped up", "parody", "parodia", "tribute", "piano version",
        "guitar lesson", "tutorial", "reaction", "reacción", "live cover", "chipmunk",
    ];
    for bad in noisy_terms {
        if (t.contains(bad) || a.contains(bad)) && !q.contains(bad) {
            score -= 65;
        }
    }
    if (t.contains("remix") || t.contains("mashup")) && !q.contains("remix") && !q.contains("mashup") {
        score -= 22;
    }

    // Query token match bonus
    for tok in q.split_whitespace().filter(|w| w.len() >= 2) {
        if t.contains(tok) {
            score += 10;
        }
        if a.contains(tok) {
            score += 8;
        }
    }

    // Typical song duration sanity (1m15s to 12m)
    if dur_secs >= 75.0 && dur_secs <= 720.0 {
        score += 10;
    } else if dur_secs > 0.0 && dur_secs < 45.0 {
        score -= 25;
    }

    (score, official)
}

/// Resolves a Spotify URL to "Title Artist" using Spotify's official oEmbed endpoint
fn resolve_spotify_oembed(url: &str) -> Option<String> {
    let enc = crate::sari_ai::url_encode_component(url);
    let api = format!("https://open.spotify.com/oembed?url={enc}");
    let resp = ureq::get(&api)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .timeout(Duration::from_secs(5))
        .call()
        .ok()?;
    let val: Value = resp.into_json().ok()?;
    let title = val["title"].as_str().unwrap_or("").trim();
    if title.is_empty() {
        None
    } else {
        Some(title.to_string())
    }
}

/// Recursively collects videoRenderer objects from YouTube InnerTube JSON
fn collect_video_renderers(v: &Value, out: &mut Vec<Value>) {
    match v {
        Value::Object(map) => {
            if let Some(vr) = map.get("videoRenderer") {
                out.push(vr.clone());
            }
            for (_, child) in map {
                collect_video_renderers(child, out);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_video_renderers(item, out);
            }
        }
        _ => {}
    }
}

/// Recursively collects musicResponsiveListItemRenderer from YouTube Music InnerTube JSON
fn collect_ytm_items(v: &Value, out: &mut Vec<Value>) {
    match v {
        Value::Object(map) => {
            if let Some(item) = map.get("musicResponsiveListItemRenderer") {
                out.push(item.clone());
            }
            for (_, child) in map {
                collect_ytm_items(child, out);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_ytm_items(item, out);
            }
        }
        _ => {}
    }
}

fn search_ytm_innertube(query: &str, mode: &str) -> Vec<MusicTrack> {
    let mut results: Vec<MusicTrack> = Vec::new();
    let payload = json!({
        "context": {
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": "1.20250101.01.00",
                "hl": "es",
                "gl": "US"
            }
        },
        "query": query
    });

    if let Ok(resp) = ureq::post("https://music.youtube.com/youtubei/v1/search?prettyPrint=false")
        .set("Content-Type", "application/json")
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/134.0.0.0 Safari/537.36")
        .set("Origin", "https://music.youtube.com")
        .set("Referer", "https://music.youtube.com/")
        .timeout(Duration::from_secs(7))
        .send_json(payload)
    {
        if let Ok(root) = resp.into_json::<Value>() {
            let mut items = Vec::new();
            collect_ytm_items(&root, &mut items);
            for item in items {
                let vid = item["playlistItemData"]["videoId"]
                    .as_str()
                    .or_else(|| item["overlay"]["musicItemThumbnailOverlayRenderer"]["content"]["musicPlayButtonRenderer"]["playNavigationEndpoint"]["watchEndpoint"]["videoId"].as_str())
                    .unwrap_or("")
                    .to_string();
                if vid.len() != 11 {
                    continue;
                }
                let cols = item["flexColumns"].as_array();
                let title = cols
                    .and_then(|c| c.first())
                    .and_then(|c0| c0["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"].as_array())
                    .and_then(|r| r.first())
                    .and_then(|r0| r0["text"].as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if title.is_empty() {
                    continue;
                }
                let mut artist = String::new();
                let mut album = String::new();
                let mut dur = String::new();
                if let Some(runs) = cols
                    .and_then(|c| c.get(1))
                    .and_then(|c1| c1["musicResponsiveListItemFlexColumnRenderer"]["text"]["runs"].as_array())
                {
                    let texts: Vec<String> = runs
                        .iter()
                        .filter_map(|r| r["text"].as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty() && s != "•" && s != "·" && s != "Canción" && s != "Song" && s != "Video")
                        .collect();
                    if let Some(a) = texts.first() {
                        artist = a.clone();
                    }
                    if let Some(last) = texts.last() {
                        if last.contains(':') && last.chars().all(|c| c.is_ascii_digit() || c == ':') {
                            dur = last.clone();
                        }
                    }
                    if texts.len() >= 3 {
                        album = texts[1].clone();
                    }
                }
                let thumb = item["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"]
                    .as_array()
                    .and_then(|a| a.last())
                    .and_then(|t| t["url"].as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg"));
                let dur_secs = parse_duration_secs(&dur);
                let (mut sc, _) = score_track(query, &title, &artist, dur_secs);
                sc += 28; // YouTube Music catalog official boost
                let share = if mode == "spotify" {
                    format!("https://open.spotify.com/search/{}", crate::sari_ai::url_encode_component(&format!("{title} {artist}")))
                } else {
                    format!("https://music.youtube.com/watch?v={vid}")
                };
                results.push(MusicTrack {
                    id: vid,
                    title,
                    artist: if artist.is_empty() { "Artista oficial".into() } else { artist },
                    album,
                    duration: if dur.is_empty() { "3:30".into() } else { dur },
                    duration_secs: dur_secs,
                    views_text: String::new(),
                    views_num: 500_000,
                    thumbnail: thumb,
                    is_official: true,
                    has_video: true,
                    source: mode.to_string(),
                    share_url: share,
                    score: sc,
                });
            }
        }
    }
    results
}

fn search_youtube_innertube(query: &str, mode: &str) -> Vec<MusicTrack> {
    let mut results: Vec<MusicTrack> = Vec::new();
    let boosted_q = if mode == "youtube" || query.to_lowercase().contains("official") || query.to_lowercase().contains("oficial") {
        query.to_string()
    } else {
        format!("{query} official audio")
    };
    let payload = json!({
        "context": {
            "client": {
                "clientName": "WEB",
                "clientVersion": "2.20250101.00.00",
                "hl": "es",
                "gl": "US"
            }
        },
        "query": boosted_q
    });

    if let Ok(resp) = ureq::post("https://www.youtube.com/youtubei/v1/search?prettyPrint=false")
        .set("Content-Type", "application/json")
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/134.0.0.0 Safari/537.36")
        .timeout(Duration::from_secs(7))
        .send_json(payload)
    {
        if let Ok(root) = resp.into_json::<Value>() {
            let mut renderers = Vec::new();
            collect_video_renderers(&root, &mut renderers);
            for vr in renderers.into_iter().take(24) {
                let vid = vr["videoId"].as_str().unwrap_or("").to_string();
                if vid.len() != 11 {
                    continue;
                }
                let title = vr["title"]["runs"]
                    .as_array()
                    .and_then(|r| r.first())
                    .and_then(|x| x["text"].as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if title.is_empty() {
                    continue;
                }
                let artist = vr["ownerText"]["runs"]
                    .as_array()
                    .and_then(|r| r.first())
                    .and_then(|x| x["text"].as_str())
                    .unwrap_or("YouTube")
                    .trim()
                    .to_string();
                let dur = vr["lengthText"]["simpleText"].as_str().unwrap_or("").trim().to_string();
                let dur_secs = parse_duration_secs(&dur);
                let views_text = vr["shortViewCountText"]["simpleText"]
                    .as_str()
                    .or_else(|| vr["viewCountText"]["simpleText"].as_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let views_num = parse_views_count(&views_text);
                let thumb = format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg");
                let (mut sc, off) = if mode == "youtube" {
                    let mut s = 20i32;
                    if views_num >= 10_000_000 { s += 95; }
                    else if views_num >= 1_000_000 { s += 80; }
                    else if views_num >= 200_000 { s += 62; }
                    else if views_num >= 50_000 { s += 44; }
                    else if views_num >= 10_000 { s += 24; }
                    else if views_num > 0 && views_num < 2_000 { s -= 40; }
                    for tok in query.to_lowercase().split_whitespace().filter(|w| w.len() >= 2) {
                        if title.to_lowercase().contains(tok) { s += 16; }
                        if artist.to_lowercase().contains(tok) { s += 12; }
                    }
                    (s, views_num >= 200_000)
                } else {
                    score_track(query, &title, &artist, dur_secs)
                };
                if mode != "youtube" && views_num >= 1_000_000 {
                    sc += 18;
                }
                let clean_artist = artist.trim_end_matches(" - Topic").to_string();
                let share = if mode == "spotify" {
                    format!("https://open.spotify.com/search/{}", crate::sari_ai::url_encode_component(&format!("{title} {clean_artist}")))
                } else if mode == "youtube" {
                    format!("https://www.youtube.com/watch?v={vid}")
                } else {
                    format!("https://music.youtube.com/watch?v={vid}")
                };
                results.push(MusicTrack {
                    id: vid,
                    title,
                    artist: clean_artist,
                    album: String::new(),
                    duration: if dur.is_empty() { "3:30".into() } else { dur },
                    duration_secs: dur_secs,
                    views_text,
                    views_num,
                    thumbnail: thumb,
                    is_official: off,
                    has_video: true,
                    source: mode.to_string(),
                    share_url: share,
                    score: sc,
                });
            }
        }
    }
    results
}

pub fn search_official_tracks(raw_query: &str, mode: &str) -> Vec<MusicTrack> {
    let mut query = raw_query.trim().to_string();
    if query.is_empty() {
        return Vec::new();
    }
    if query.contains("open.spotify.com/") {
        if let Some(resolved) = resolve_spotify_oembed(&query) {
            query = resolved;
        }
    }
    let mut all = if mode == "youtube" {
        search_youtube_innertube(&query, mode)
    } else {
        let mut ytm = search_ytm_innertube(&query, mode);
        ytm.extend(search_youtube_innertube(&query, mode));
        ytm
    };

    let mut best: HashMap<String, MusicTrack> = HashMap::new();
    for tr in all.drain(..) {
        match best.get(&tr.id) {
            Some(ex) if ex.score >= tr.score => {}
            _ => {
                best.insert(tr.id.clone(), tr);
            }
        }
    }
    let mut out: Vec<MusicTrack> = best.into_values().collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| b.views_num.cmp(&a.views_num)));
    out.truncate(22);
    out
}

fn fetch_yt_session(video_id: &str, force_refresh: bool) -> (String, String) {
    if !force_refresh {
        if let Ok(guard) = yt_session_cache().lock() {
            if let Some((ref ck, ref vd, ts)) = *guard {
                if ts.elapsed() < Duration::from_secs(1200) && !vd.is_empty() {
                    return (ck.clone(), vd.clone());
                }
            }
        }
    }
    let watch_url = format!(
        "https://www.youtube.com/watch?v={}&bpctr=9999999999&has_verified=1",
        if video_id.len() == 11 { video_id } else { "dQw4w9WgXcQ" }
    );
    let mut cookies = vec!["PREF=hl=en&tz=UTC".to_string(), "SOCS=CAI".to_string()];
    let mut visitor_data = String::new();
    if let Ok(resp) = proxy_agent()
        .get(&watch_url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36")
        .set("Accept-Language", "en-US,en;q=0.9")
        .set("Cookie", "PREF=hl=en&tz=UTC; SOCS=CAI")
        .call()
    {
        for raw_ck in resp.all("set-cookie") {
            if let Some(pair) = raw_ck.split(';').next() {
                let p = pair.trim();
                if !p.is_empty() && p.contains('=') {
                    cookies.push(p.to_string());
                }
            }
        }
        if let Ok(html) = resp.into_string() {
            if let Some(pos) = html.find("\"VISITOR_DATA\":\"") {
                let rest = &html[pos + 16..];
                if let Some(end) = rest.find('"') {
                    visitor_data = rest[..end].to_string();
                }
            }
        }
    }
    let cookie_hdr = cookies.join("; ");
    if !visitor_data.is_empty() {
        if let Ok(mut guard) = yt_session_cache().lock() {
            *guard = Some((cookie_hdr.clone(), visitor_data.clone(), Instant::now()));
        }
    }
    (cookie_hdr, visitor_data)
}

fn call_visionos_player(video_id: &str, cookie_hdr: &str, visitor_data: &str) -> Option<Value> {
    let ua = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
    let payload = json!({
        "context": {
            "client": {
                "clientName": "VISIONOS",
                "clientVersion": "1.02",
                "deviceMake": "Apple",
                "deviceModel": "RealityDevice17,1",
                "userAgent": ua,
                "osName": "visionOS",
                "osVersion": "26.5.23O471",
                "hl": "en",
                "timeZone": "UTC",
                "utcOffsetMinutes": 0
            }
        },
        "videoId": video_id,
        "playbackContext": {
            "contentPlaybackContext": {
                "html5Preference": "HTML5_PREF_WANTS"
            }
        },
        "contentCheckOk": true,
        "racyCheckOk": true
    });
    let mut req = proxy_agent()
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .set("Content-Type", "application/json")
        .set("User-Agent", ua)
        .set("X-Youtube-Client-Name", "101")
        .set("X-Youtube-Client-Version", "1.02")
        .set("Origin", "https://www.youtube.com");
    if !visitor_data.is_empty() {
        req = req.set("X-Goog-Visitor-Id", visitor_data);
    }
    if !cookie_hdr.is_empty() {
        req = req.set("Cookie", cookie_hdr);
    }
    let resp = req.send_json(payload).ok()?;
    let root: Value = resp.into_json().ok()?;
    if root["playabilityStatus"]["status"].as_str() == Some("OK") {
        Some(root)
    } else {
        None
    }
}

fn call_android_vr_player(video_id: &str, cookie_hdr: &str, visitor_data: &str) -> Option<Value> {
    let payload = json!({
        "videoId": video_id,
        "context": {
            "client": {
                "clientName": "ANDROID_VR",
                "clientVersion": "1.60.19",
                "deviceMake": "Oculus",
                "deviceModel": "Quest 3",
                "osName": "Android",
                "osVersion": "12L",
                "androidSdkVersion": 32,
                "hl": "es",
                "gl": "US"
            }
        },
        "contentCheckOk": true,
        "racyCheckOk": true
    });
    let mut req = proxy_agent()
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .set("Content-Type", "application/json")
        .set("User-Agent", "com.google.android.apps.youtube.vr.oculus/1.60.19 (Linux; U; Android 12L; en_US; Quest 3; Build/SQ3A.220605.009.A1) gzip");
    if !visitor_data.is_empty() {
        req = req.set("X-Goog-Visitor-Id", visitor_data);
    }
    if !cookie_hdr.is_empty() {
        req = req.set("Cookie", cookie_hdr);
    }
    let resp = req.send_json(payload).ok()?;
    let root: Value = resp.into_json().ok()?;
    if root["playabilityStatus"]["status"].as_str() == Some("OK") {
        Some(root)
    } else {
        None
    }
}

fn parse_streaming_data(video_id: &str, root: &Value) -> Option<Value> {
    let sd = &root["streamingData"];
    let mut muxed_qualities: Vec<(u64, String, String)> = Vec::new();
    if let Some(arr) = sd["formats"].as_array() {
        for f in arr {
            if let Some(u) = f["url"].as_str() {
                let h = f["height"].as_u64().unwrap_or(360);
                let lbl = f["qualityLabel"].as_str().map(|s| s.to_string()).unwrap_or_else(|| format!("{h}p"));
                muxed_qualities.push((h, lbl, u.to_string()));
            }
        }
    }

    let mut adaptive_mp4_by_h: HashMap<u64, (String, String, u64)> = HashMap::new();
    let mut best_audio_mp4: Option<(u64, String)> = None;
    let mut best_audio_any: Option<(u64, String)> = None;

    if let Some(arr) = sd["adaptiveFormats"].as_array() {
        for f in arr {
            let Some(u) = f["url"].as_str() else { continue };
            let mime = f["mimeType"].as_str().unwrap_or("");
            let br = f["bitrate"].as_u64().unwrap_or(0);
            if mime.starts_with("audio/mp4") {
                if best_audio_mp4.as_ref().map(|(b, _)| br > *b).unwrap_or(true) {
                    best_audio_mp4 = Some((br, u.to_string()));
                }
            } else if mime.starts_with("audio/") {
                if best_audio_any.as_ref().map(|(b, _)| br > *b).unwrap_or(true) {
                    best_audio_any = Some((br, u.to_string()));
                }
            } else if mime.starts_with("video/mp4") {
                let h = f["height"].as_u64().unwrap_or(0);
                if h == 0 || h > 1080 {
                    continue;
                }
                // Strongly prefer H.264 (avc1) over AV1 (av01) for 100% WebView2 hardware compatibility
                let is_avc = mime.contains("avc1");
                let lbl = f["qualityLabel"].as_str().map(|s| s.to_string()).unwrap_or_else(|| format!("{h}p"));
                let score = br + if is_avc { 1_000_000_000 } else { 0 };
                let replace = match adaptive_mp4_by_h.get(&h) {
                    Some((_, _, prev_sc)) => score > *prev_sc,
                    None => true,
                };
                if replace {
                    adaptive_mp4_by_h.insert(h, (lbl, u.to_string(), score));
                }
            }
        }
    }

    let best_audio = best_audio_mp4
        .or(best_audio_any)
        .map(|(_, u)| u)
        .unwrap_or_default();

    let mut qualities: Vec<Value> = Vec::new();
    let mut seen_h: std::collections::HashSet<u64> = std::collections::HashSet::new();

    // Add adaptive H.264 HD qualities (1080p, 720p, 480p, 360p, 240p)
    let mut adaptive_list: Vec<(u64, String, String)> = adaptive_mp4_by_h
        .into_iter()
        .map(|(h, (lbl, u, _))| (h, lbl, u))
        .collect();
    adaptive_list.sort_by(|a, b| b.0.cmp(&a.0));

    // Add muxed formats first for their heights (e.g. 360p progressive)
    muxed_qualities.sort_by(|a, b| b.0.cmp(&a.0));
    for (h, lbl, u) in &muxed_qualities {
        seen_h.insert(*h);
        qualities.push(json!({ "label": lbl, "height": h, "url": u, "is_adaptive": false }));
    }
    if !best_audio.is_empty() {
        for (h, lbl, u) in &adaptive_list {
            if !seen_h.contains(h) {
                seen_h.insert(*h);
                qualities.push(json!({ "label": lbl, "height": h, "url": u, "is_adaptive": true }));
            }
        }
    }
    qualities.sort_by(|a, b| b["height"].as_u64().unwrap_or(0).cmp(&a["height"].as_u64().unwrap_or(0)));

    // Choose default playback stream: prefer 720p/480p/360p adaptive H.264 if no muxed, or muxed 360p if present
    let (best_video, is_adaptive) = if let Some((_, _, u)) = muxed_qualities.first() {
        (u.clone(), false)
    } else if !best_audio.is_empty() {
        let pick = adaptive_list
            .iter()
            .find(|(h, _, _)| *h <= 720 && *h >= 360)
            .or_else(|| adaptive_list.first());
        if let Some((_, _, u)) = pick {
            (u.clone(), true)
        } else {
            (String::new(), false)
        }
    } else {
        (String::new(), false)
    };

    if best_video.is_empty() && best_audio.is_empty() {
        return None;
    }

    // Populate STREAM_CACHE so /api/proxy is an instant 0ms hit
    if let Ok(mut map) = cache_map().lock() {
        if !best_video.is_empty() {
            map.insert(format!("{video_id}:video"), (best_video.clone(), Instant::now()));
        }
        if !best_audio.is_empty() {
            map.insert(format!("{video_id}:audio"), (best_audio.clone(), Instant::now()));
        } else if !best_video.is_empty() {
            map.insert(format!("{video_id}:audio"), (best_video.clone(), Instant::now()));
        }
    }

    Some(json!({
        "ok": true,
        "video_url": best_video,
        "audio_url": best_audio,
        "is_adaptive": is_adaptive,
        "qualities": qualities
    }))
}

fn resolve_stream_info(video_id: &str) -> Value {
    if video_id.len() != 11 {
        return json!({ "ok": false });
    }
    if let Ok(guard) = stream_info_cache().lock() {
        if let Some((val, ts)) = guard.get(video_id) {
            if ts.elapsed() < Duration::from_secs(900) {
                return val.clone();
            }
        }
    }

    // 1. Try VISIONOS with cached session cookies + visitorData (~250ms, works without LOGIN_REQUIRED)
    let (ck, vd) = fetch_yt_session(video_id, false);
    if let Some(root) = call_visionos_player(video_id, &ck, &vd) {
        if let Some(info) = parse_streaming_data(video_id, &root) {
            if let Ok(mut guard) = stream_info_cache().lock() {
                guard.insert(video_id.to_string(), (info.clone(), Instant::now()));
            }
            return info;
        }
    }

    // 2. Refresh session once and retry VISIONOS + ANDROID_VR
    let (ck2, vd2) = fetch_yt_session(video_id, true);
    for root_opt in [
        call_visionos_player(video_id, &ck2, &vd2),
        call_android_vr_player(video_id, &ck2, &vd2),
    ] {
        if let Some(root) = root_opt {
            if let Some(info) = parse_streaming_data(video_id, &root) {
                if let Ok(mut guard) = stream_info_cache().lock() {
                    guard.insert(video_id.to_string(), (info.clone(), Instant::now()));
                }
                return info;
            }
        }
    }

    // 3. Fallback to bundled yt-dlp.exe (requesting both adaptive H.264 video + m4a audio)
    if let Some(ytdlp) = find_tool("yt-dlp.exe") {
        let watch_url = format!("https://www.youtube.com/watch?v={video_id}");
        let mut cmd = Command::new(&ytdlp);
        cmd.args([
            "-g",
            "--no-warnings",
            "--no-playlist",
            "-f",
            "bestvideo[ext=mp4][vcodec^=avc1][height<=720]+bestaudio[ext=m4a]/best[ext=mp4]/bestaudio[ext=m4a]/bestaudio",
            &watch_url,
        ]);
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let urls: Vec<String> = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| l.starts_with("http://") || l.starts_with("https://"))
                    .collect();
                if urls.len() >= 2 {
                    if let Ok(mut map) = cache_map().lock() {
                        map.insert(format!("{video_id}:video"), (urls[0].clone(), Instant::now()));
                        map.insert(format!("{video_id}:audio"), (urls[1].clone(), Instant::now()));
                    }
                    let info = json!({
                        "ok": true,
                        "video_url": urls[0],
                        "audio_url": urls[1],
                        "is_adaptive": true,
                        "qualities": [{ "label": "720p HD", "height": 720, "url": urls[0], "is_adaptive": true }]
                    });
                    if let Ok(mut guard) = stream_info_cache().lock() {
                        guard.insert(video_id.to_string(), (info.clone(), Instant::now()));
                    }
                    return info;
                } else if urls.len() == 1 {
                    if let Ok(mut map) = cache_map().lock() {
                        map.insert(format!("{video_id}:video"), (urls[0].clone(), Instant::now()));
                        map.insert(format!("{video_id}:audio"), (urls[0].clone(), Instant::now()));
                    }
                    let info = json!({
                        "ok": true,
                        "video_url": urls[0],
                        "audio_url": urls[0],
                        "is_adaptive": false,
                        "qualities": [{ "label": "Auto", "height": 360, "url": urls[0], "is_adaptive": false }]
                    });
                    if let Ok(mut guard) = stream_info_cache().lock() {
                        guard.insert(video_id.to_string(), (info.clone(), Instant::now()));
                    }
                    return info;
                }
            }
        }
    }

    json!({
        "ok": false,
        "video_url": format!("/api/proxy?id={video_id}&kind=video"),
        "audio_url": format!("/api/proxy?id={video_id}&kind=audio"),
        "is_adaptive": false,
        "qualities": []
    })
}

fn resolve_stream_url(video_id: &str, kind: &str) -> Option<String> {
    if video_id.len() != 11 {
        return None;
    }
    let key = format!("{video_id}:{kind}");
    {
        let map = cache_map().lock().unwrap();
        if let Some((u, ts)) = map.get(&key) {
            if ts.elapsed() < Duration::from_secs(900) {
                return Some(u.clone());
            }
        }
    }

    // Use unified VISIONOS + ANDROID_VR + yt-dlp resolver (populates STREAM_CACHE for both video & audio)
    let info = resolve_stream_info(video_id);
    if kind == "video" {
        if let Some(u) = info["video_url"].as_str() {
            if u.starts_with("http") {
                return Some(u.to_string());
            }
        }
    } else if let Some(u) = info["audio_url"].as_str() {
        if u.starts_with("http") {
            return Some(u.to_string());
        }
    }
    if let Some(u) = info["video_url"].as_str() {
        if u.starts_with("http") {
            return Some(u.to_string());
        }
    }
    None
}

fn fetch_lyrics(title: &str, artist: &str) -> Value {
    let q = crate::sari_ai::url_encode_component(&format!("{title} {artist}"));
    let api = format!("https://lrclib.net/api/search?q={q}");
    if let Ok(resp) = ureq::get(&api)
        .set("User-Agent", "ParrotBrowser/2.17")
        .timeout(Duration::from_secs(5))
        .call()
    {
        if let Ok(Value::Array(arr)) = resp.into_json::<Value>() {
            if let Some(first) = arr.first() {
                let synced = first["syncedLyrics"].as_str().unwrap_or("");
                let plain = first["plainLyrics"].as_str().unwrap_or("");
                if !synced.is_empty() || !plain.is_empty() {
                    return json!({
                        "ok": true,
                        "synced": synced,
                        "plain": plain
                    });
                }
            }
        }
    }
    json!({ "ok": false, "synced": "", "plain": "No se encontraron letras sincronizadas para esta pista." })
}

fn download_track_quality(video_id: &str, title: &str, format: &str) -> Result<String, String> {
    if video_id.len() != 11 {
        return Err("ID de pista inválido".into());
    }
    let ytdlp = find_tool("yt-dlp.exe").ok_or("No se encontró yt-dlp.exe")?;
    let ffmpeg = find_tool("ffmpeg.exe");
    let dl_dir = directories::UserDirs::new()
        .and_then(|u| u.download_dir().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("AdDock");
    let _ = std::fs::create_dir_all(&dl_dir);

    let safe_title: String = title
        .chars()
        .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .take(80)
        .collect();
    let base_name = if safe_title.trim().is_empty() { video_id.to_string() } else { safe_title.trim().to_string() };
    let out_tmpl = dl_dir.join(format!("{base_name}.%(ext)s")).to_string_lossy().to_string();
    let url = format!("https://www.youtube.com/watch?v={video_id}");

    let mut cmd = Command::new(ytdlp);
    cmd.args(["--no-warnings", "--no-playlist", "-o", &out_tmpl]);
    if let Some(ref ff) = ffmpeg {
        if let Some(parent) = ff.parent() {
            if !parent.as_os_str().is_empty() {
                cmd.args(["--ffmpeg-location", &parent.to_string_lossy()]);
            }
        }
    }

    match format.to_lowercase().as_str() {
        "flac" => {
            cmd.args(["-x", "--audio-format", "flac", "--audio-quality", "0", "--embed-thumbnail", "--add-metadata"]);
        }
        "wav" => {
            cmd.args(["-x", "--audio-format", "wav", "--audio-quality", "0"]);
        }
        "m4a" => {
            cmd.args(["-x", "--audio-format", "m4a", "--audio-quality", "0", "--embed-thumbnail", "--add-metadata"]);
        }
        "mp4" => {
            cmd.args(["-f", "bestvideo[ext=mp4]+bestaudio[ext=m4a]/best[ext=mp4]/best", "--merge-output-format", "mp4"]);
        }
        _ => {
            cmd.args(["-x", "--audio-format", "mp3", "--audio-quality", "0", "--embed-thumbnail", "--add-metadata"]);
        }
    }
    cmd.arg(&url);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(dl_dir.to_string_lossy().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("Error al descargar").to_string())
    }
}

fn send_http(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let hdr = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn handle_proxy(stream: &mut TcpStream, video_id: &str, kind: &str, range_hdr: Option<&str>, is_head: bool) {
    let mut upstream = match resolve_stream_url(video_id, kind) {
        Some(u) => u,
        None => {
            send_http(stream, "502 Bad Gateway", "text/plain", b"Could not resolve stream");
            return;
        }
    };
    let agent = proxy_agent();
    let call_upstream = |url: &str| {
        let mut req = agent
            .get(url)
            .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36");
        if let Some(r) = range_hdr {
            req = req.set("Range", r);
        }
        req.call()
    };
    let resp = match call_upstream(&upstream) {
        Ok(r) => r,
        Err(_) => {
            // Invalidate expired stream cache and retry once
            if let Ok(mut map) = cache_map().lock() {
                map.remove(&format!("{video_id}:{kind}"));
            }
            if let Ok(mut smap) = stream_info_cache().lock() {
                smap.remove(video_id);
            }
            if let Some(u2) = resolve_stream_url(video_id, kind) {
                upstream = u2;
                match call_upstream(&upstream) {
                    Ok(r) => r,
                    Err(_) => {
                        send_http(stream, "502 Bad Gateway", "text/plain", b"Upstream stream error");
                        return;
                    }
                }
            } else {
                send_http(stream, "502 Bad Gateway", "text/plain", b"Upstream stream error");
                return;
            }
        }
    };
    let status_code = resp.status();
    let status_line = if status_code == 206 { "206 Partial Content" } else { "200 OK" };
    let ct = resp.header("content-type").unwrap_or(if kind == "video" { "video/mp4" } else { "audio/mp4" }).to_string();
    let mut hdr = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: {ct}\r\nAccess-Control-Allow-Origin: *\r\nAccept-Ranges: bytes\r\nConnection: close\r\n"
    );
    if let Some(cl) = resp.header("content-length") {
        hdr.push_str(&format!("Content-Length: {cl}\r\n"));
    }
    if let Some(cr) = resp.header("content-range") {
        hdr.push_str(&format!("Content-Range: {cr}\r\n"));
    }
    hdr.push_str("\r\n");
    if stream.write_all(hdr.as_bytes()).is_err() {
        return;
    }
    if is_head {
        let _ = stream.flush();
        return;
    }
    let mut reader = resp.into_reader();
    let mut buf = [0u8; 32768];
    while let Ok(n) = reader.read(&mut buf) {
        if n == 0 {
            break;
        }
        if stream.write_all(&buf[..n]).is_err() {
            break;
        }
    }
    let _ = stream.flush();
}

fn handle_client(mut stream: TcpStream, discord_state: Arc<Mutex<DiscordListenState>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(_) => return,
    });
    let mut req_line = String::new();
    if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = req_line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0];
    let raw_path = parts[1];

    let mut content_len: usize = 0;
    let mut range_hdr: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        let low = line.to_lowercase();
        if let Some(v) = low.strip_prefix("content-length:") {
            content_len = v.trim().parse().unwrap_or(0);
        } else if low.starts_with("range:") {
            if let Some((_, val)) = line.split_once(':') {
                range_hdr = Some(val.trim().to_string());
            }
        }
    }

    if method == "OPTIONS" {
        send_http(&mut stream, "204 No Content", "text/plain", b"");
        return;
    }

    let mut body_bytes = vec![0u8; content_len.min(1_000_000)];
    if content_len > 0 {
        let _ = reader.read_exact(&mut body_bytes);
    }

    let (path, qs) = raw_path.split_once('?').unwrap_or((raw_path, ""));
    let params = parse_query(qs);

    match path {
        "/" | "/player" => {
            let mode = params.get("mode").map(|s| s.as_str()).unwrap_or("ytmusic");
            let html = match mode {
                "youtube" => YOUTUBE_HTML,
                "spotify" => SPOTIFY_HTML,
                _ => YTMUSIC_HTML,
            };
            send_http(&mut stream, "200 OK", "text/html; charset=utf-8", html.as_bytes());
        }
        "/api/account_sync" => {
            if let Ok(v) = serde_json::from_slice::<Value>(&body_bytes) {
                let svc = v["service"].as_str().unwrap_or("youtube").to_lowercase();
                account_store().lock().unwrap().insert(svc, v);
            }
            send_http(&mut stream, "200 OK", "application/json", b"{\"ok\":true}");
        }
        "/api/account" => {
            let svc = params.get("service").cloned().unwrap_or_else(|| "youtube".into()).to_lowercase();
            let store = account_store().lock().unwrap();
            let val = store.get(&svc).cloned().or_else(|| {
                if svc == "ytmusic" { store.get("youtube").cloned() } else if svc == "youtube" { store.get("ytmusic").cloned() } else { None }
            }).unwrap_or_else(|| json!({ "connected": false }));
            let out = serde_json::to_vec(&val).unwrap_or_default();
            send_http(&mut stream, "200 OK", "application/json; charset=utf-8", &out);
        }
        "/api/search" => {
            let q = params.get("q").cloned().unwrap_or_default();
            let mode = params.get("mode").map(|s| s.as_str()).unwrap_or("ytmusic");
            let tracks = search_official_tracks(&q, mode);
            let out = serde_json::to_vec(&json!({ "tracks": tracks })).unwrap_or_default();
            send_http(&mut stream, "200 OK", "application/json; charset=utf-8", &out);
        }
        "/api/home" => {
            let mode = params.get("mode").map(|s| s.as_str()).unwrap_or("ytmusic");
            let quick = search_official_tracks("top hits 2025 official audio", mode);
            let latino = search_official_tracks("exitos latinos reggaeton pop official audio", mode);
            let chill = search_official_tracks("chill synthwave focus official audio", mode);
            let out = serde_json::to_vec(&json!({
                "quick": quick.into_iter().take(8).collect::<Vec<_>>(),
                "latino": latino.into_iter().take(8).collect::<Vec<_>>(),
                "chill": chill.into_iter().take(8).collect::<Vec<_>>()
            }))
            .unwrap_or_default();
            send_http(&mut stream, "200 OK", "application/json; charset=utf-8", &out);
        }
        "/api/stream_info" => {
            let id = params.get("id").cloned().unwrap_or_default();
            let info = resolve_stream_info(&id);
            let out = serde_json::to_vec(&info).unwrap_or_default();
            send_http(&mut stream, "200 OK", "application/json; charset=utf-8", &out);
        }
        "/api/proxy" => {
            let id = params.get("id").cloned().unwrap_or_default();
            let kind = params.get("kind").map(|s| s.as_str()).unwrap_or("audio");
            handle_proxy(&mut stream, &id, kind, range_hdr.as_deref(), method == "HEAD");
        }
        "/api/lyrics" => {
            let t = params.get("title").cloned().unwrap_or_default();
            let a = params.get("artist").cloned().unwrap_or_default();
            let val = fetch_lyrics(&t, &a);
            let out = serde_json::to_vec(&val).unwrap_or_default();
            send_http(&mut stream, "200 OK", "application/json; charset=utf-8", &out);
        }
        "/api/download" => {
            let v: Value = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
            let id = v["id"].as_str().unwrap_or("");
            let title = v["title"].as_str().unwrap_or("Parrot_Track");
            let fmt = v["format"].as_str().unwrap_or("mp3");
            let res = match download_track_quality(id, title, fmt) {
                Ok(dir) => json!({ "ok": true, "folder": dir }),
                Err(e) => json!({ "ok": false, "error": e }),
            };
            let out = serde_json::to_vec(&res).unwrap_or_default();
            send_http(&mut stream, "200 OK", "application/json; charset=utf-8", &out);
        }
        "/api/now_playing" => {
            if let Ok(v) = serde_json::from_slice::<Value>(&body_bytes) {
                let mut ds = discord_state.lock().unwrap();
                ds.now_playing = NowPlayingInfo {
                    url: v["url"].as_str().unwrap_or("").to_string(),
                    title: v["title"].as_str().unwrap_or("").to_string(),
                    artist: v["artist"].as_str().unwrap_or("").to_string(),
                    platform: v["platform"].as_str().unwrap_or("YouTube Music").to_string(),
                    thumbnail: v["thumbnail"].as_str().unwrap_or("").to_string(),
                    current_time: v["current_time"].as_f64().unwrap_or(0.0),
                    duration: v["duration"].as_f64().unwrap_or(0.0),
                    is_playing: v["is_playing"].as_bool().unwrap_or(false),
                };
            }
            send_http(&mut stream, "200 OK", "application/json", b"{\"ok\":true}");
        }
        _ => {
            send_http(&mut stream, "404 Not Found", "text/plain", b"Not found");
        }
    }
}

pub fn start_music_server(discord_state: Arc<Mutex<DiscordListenState>>) {
    std::thread::spawn(move || {
        let addr = format!("127.0.0.1:{MUSIC_SERVER_PORT}");
        let Ok(listener) = TcpListener::bind(&addr) else {
            return;
        };
        for conn in listener.incoming().flatten() {
            let ds = discord_state.clone();
            std::thread::spawn(move || handle_client(conn, ds));
        }
    });
}
