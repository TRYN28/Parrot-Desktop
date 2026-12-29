use serde::Serialize;
use serde_json::{json, Value};
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

fn find_tool(name: &str) -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for cand in [
                dir.join(name),
                dir.join("assets").join("bin").join(name),
                dir.join("tools").join(name),
                dir.join("..").join("..").join("assets").join("bin").join(name),
            ] {
                if cand.exists() {
                    return Some(cand);
                }
            }
        }
    }
    let cwd_p = PathBuf::from("assets").join("bin").join(name);
    if cwd_p.exists() {
        return Some(cwd_p);
    }
    // Check if available in system PATH
    let mut cmd = Command::new("where.exe");
    cmd.arg(name);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    if let Ok(out) = cmd.output() {
        if out.status.success() {
            if let Some(first) = String::from_utf8_lossy(&out.stdout).lines().next() {
                let p = PathBuf::from(first.trim());
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn has_yt_dlp() -> Option<PathBuf> {
    let p = find_tool("yt-dlp.exe")?;
    let mut cmd = Command::new(&p);
    cmd.arg("--version");
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    if cmd.output().map(|o| o.status.success()).unwrap_or(false) {
        Some(p)
    } else {
        None
    }
}

pub fn is_supported_media_url(url: &str) -> bool {
    if extract_video_id(url).is_some() {
        return true;
    }
    let l = url.to_lowercase();
    (l.contains("tiktok.com/") && (l.contains("/video/") || l.contains("/photo/") || l.contains("vm.tiktok.com")))
        || (l.contains("instagram.com/") && (l.contains("/reel/") || l.contains("/p/") || l.contains("/tv/")))
        || (l.contains("soundcloud.com/") && l.matches('/').count() >= 4)
        || (l.contains("twitch.tv/") && (l.contains("/videos/") || l.contains("/clip/")))
        || ((l.contains("x.com/") || l.contains("twitter.com/")) && l.contains("/status/"))
        || (l.contains("facebook.com/") && (l.contains("/videos/") || l.contains("/reel/") || l.contains("/watch")))
}

fn query_yt_dlp_json(url: &str) -> Option<Value> {
    let ytdlp = has_yt_dlp()?;
    let mut cmd = Command::new(ytdlp);
    cmd.args(["-J", "--no-warnings", "--no-playlist", url]);
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice::<Value>(&out.stdout).ok()
}

fn download_with_yt_dlp<F: Fn(DownloadProgressInfo)>(
    url: &str,
    option_id: &str,
    downloads_dir: &PathBuf,
    on_progress: &F,
) -> Result<(String, PathBuf, String), String> {
    let ytdlp = has_yt_dlp().ok_or_else(|| "yt-dlp.exe no encontrado".to_string())?;
    let ffmpeg = find_tool("ffmpeg.exe");
    let _ = std::fs::create_dir_all(downloads_dir);
    let out_tmpl = downloads_dir
        .join("%(title).90s.%(ext)s")
        .to_string_lossy()
        .to_string();

    let mut args: Vec<String> = vec![
        "--no-warnings".into(),
        "--no-playlist".into(),
        "--no-quiet".into(),
        "--progress".into(),
        "--newline".into(),
        "--progress-template".into(),
        "download:__PARROT_PROG__:%(progress._percent_str)s|%(progress._speed_str)s|%(progress._total_bytes_str)s|%(progress._eta_str)s".into(),
        "--windows-filenames".into(),
        "--no-overwrites".into(),
        "--add-metadata".into(),
        "-o".into(),
        out_tmpl,
        "--print".into(),
        "after_move:__PARROT_OUT__:%(filepath)s".into(),
    ];
    let has_ffmpeg = ffmpeg.as_ref().map(|p| p.exists()).unwrap_or(false);
    if let Some(ref ff) = ffmpeg {
        if ff.exists() {
            if let Some(dir) = ff.parent() {
                args.push("--ffmpeg-location".into());
                args.push(dir.to_string_lossy().to_string());
            }
        }
    }

    if option_id.starts_with("audio_") {
        if has_ffmpeg {
            args.push("-x".into());
            if option_id != "audio_wav" {
                args.push("--embed-thumbnail".into());
            }
            match option_id {
                "audio_min" => {
                    args.extend(["--audio-format".into(), "mp3".into(), "--audio-quality".into(), "64K".into()]);
                }
                "audio_128" => {
                    args.extend(["--audio-format".into(), "m4a".into(), "--audio-quality".into(), "128K".into()]);
                }
                "audio_320" => {
                    args.extend(["--audio-format".into(), "mp3".into(), "--audio-quality".into(), "320K".into()]);
                }
                "audio_opus" => {
                    args.extend(["--audio-format".into(), "opus".into(), "--audio-quality".into(), "0".into()]);
                }
                "audio_flac" => {
                    args.extend(["--audio-format".into(), "flac".into(), "--audio-quality".into(), "0".into()]);
                }
                "audio_wav" => {
                    args.extend(["--audio-format".into(), "wav".into(), "--audio-quality".into(), "0".into()]);
                }
                _ => {
                    args.extend(["--audio-format".into(), "mp3".into(), "--audio-quality".into(), "0".into()]);
                }
            }
        } else {
            args.extend(["-f".into(), "bestaudio[ext=m4a]/bestaudio[ext=webm]/bestaudio".into()]);
        }
    } else {
        let fmt = if has_ffmpeg {
            if option_id == "video_min" {
                "worstvideo[ext=mp4]+worstaudio[ext=m4a]/worst[ext=mp4]/worst".to_string()
            } else if option_id == "video_best" {
                "bestvideo[ext=mp4][vcodec^=avc1]+bestaudio[ext=m4a]/bestvideo[ext=mp4]+bestaudio[ext=m4a]/bestvideo+bestaudio/best".to_string()
            } else if let Some(h) = option_id.strip_prefix("video_").and_then(|s| s.parse::<i64>().ok()) {
                format!("bestvideo[height<={h}][ext=mp4][vcodec^=avc1]+bestaudio[ext=m4a]/bestvideo[height<={h}][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<={h}]+bestaudio/best[height<={h}]/best")
            } else {
                "bestvideo[ext=mp4][vcodec^=avc1]+bestaudio[ext=m4a]/bestvideo[ext=mp4]+bestaudio[ext=m4a]/best".to_string()
            }
        } else {
            "best[ext=mp4]/bestvideo[ext=mp4][vcodec^=avc1][height<=720]/best".to_string()
        };
        args.extend(["-f".into(), fmt]);
        if has_ffmpeg {
            args.extend(["--merge-output-format".into(), "mp4".into(), "--embed-thumbnail".into()]);
        }
    }
    args.push(url.to_string());

    let mut cmd = Command::new(ytdlp);
    cmd.args(&args).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let mut child = cmd.spawn().map_err(|e| format!("Error ejecutando yt-dlp: {e}"))?;
    on_progress(DownloadProgressInfo {
        pct: 1,
        speed: String::new(),
        detail: "Iniciando descarga...".into(),
    });

    let mut final_path_str = String::new();
    let mut last_pct: u8 = 1;
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if let Some(p) = trimmed.strip_prefix("__PARROT_OUT__:") {
                final_path_str = p.trim().to_string();
            } else if let Some(prog) = trimmed.strip_prefix("__PARROT_PROG__:") {
                let parts: Vec<&str> = prog.split('|').collect();
                let pct_raw = parts.first().copied().unwrap_or("").trim().trim_end_matches('%').trim();
                let parsed = pct_raw.parse::<f32>().ok().map(|v| v.round().clamp(1.0, 96.0) as u8);
                let pct_val = parsed.unwrap_or(last_pct).max(last_pct).min(96);
                last_pct = pct_val;
                let speed = parts.get(1).copied().unwrap_or("").trim().replace("MiB/s", "MB/s").replace("KiB/s", "KB/s").replace("N/A", "");
                let total = parts.get(2).copied().unwrap_or("").trim().replace("MiB", "MB").replace("KiB", "KB").replace("GiB", "GB").replace("N/A", "");
                let eta = parts.get(3).copied().unwrap_or("").trim().replace("Unknown", "").replace("N/A", "");
                let detail = if !speed.is_empty() && !total.is_empty() {
                    if !eta.is_empty() {
                        format!("{speed} - {pct_val}% de {total}, {eta} restantes")
                    } else {
                        format!("{speed} - {pct_val}% de {total}")
                    }
                } else if !speed.is_empty() {
                    format!("{speed} - {pct_val}%")
                } else {
                    format!("Descargando {pct_val}%...")
                };
                on_progress(DownloadProgressInfo { pct: pct_val, speed, detail });
            } else if trimmed.starts_with("[download]") && trimmed.contains('%') {
                let pct_val = trimmed
                    .find('%')
                    .and_then(|pos| trimmed[..pos].split_whitespace().last())
                    .and_then(|s| s.parse::<f32>().ok())
                    .map(|v| v.round().clamp(1.0, 96.0) as u8)
                    .unwrap_or(last_pct)
                    .max(last_pct);
                last_pct = pct_val;
                let total = trimmed
                    .split(" of ")
                    .nth(1)
                    .and_then(|s| s.split(" at ").next())
                    .unwrap_or("")
                    .trim()
                    .replace("MiB", "MB")
                    .replace("KiB", "KB")
                    .replace("GiB", "GB");
                let speed = trimmed
                    .split(" at ")
                    .nth(1)
                    .and_then(|s| s.split(" ETA ").next())
                    .unwrap_or("")
                    .trim()
                    .replace("MiB/s", "MB/s")
                    .replace("KiB/s", "KB/s");
                let eta = trimmed.split(" ETA ").nth(1).unwrap_or("").trim().to_string();
                let detail = if !speed.is_empty() && !total.is_empty() {
                    if !eta.is_empty() && eta != "Unknown" {
                        format!("{speed} - {pct_val}% de {total}, {eta} restantes")
                    } else {
                        format!("{speed} - {pct_val}% de {total}")
                    }
                } else {
                    format!("{pct_val}%")
                };
                on_progress(DownloadProgressInfo {
                    pct: pct_val,
                    speed,
                    detail,
                });
            } else if trimmed.starts_with("[ExtractAudio]") || trimmed.starts_with("[Merger]") || trimmed.starts_with("[EmbedThumbnail]") {
                last_pct = 98;
                on_progress(DownloadProgressInfo {
                    pct: 98,
                    speed: String::new(),
                    detail: "Integrando miniatura, letras y formato...".into(),
                });
            }
        }
    }

    let status = child.wait().map_err(|e| format!("Error esperando yt-dlp: {e}"))?;
    if !status.success() {
        let mut err_msg = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            let _ = io::Read::read_to_string(&mut stderr, &mut err_msg);
        }
        let err = err_msg.trim().to_string();
        return Err(if err.is_empty() { "Error descargando multimedia".into() } else { err });
    }
    on_progress(DownloadProgressInfo {
        pct: 100,
        speed: String::new(),
        detail: "Completado".into(),
    });
    let final_path = PathBuf::from(final_path_str.trim());
    let fname = final_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Multimedia")
        .to_string();
    Ok((fname, final_path, url.to_string()))
}

#[derive(Debug, Clone, Serialize)]
pub struct DownloadProgressInfo {
    pub pct: u8,
    pub speed: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaFormatOption {
    pub id: String,
    pub label: String,
    pub hint: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct YouTubeFormatsResult {
    pub ok: bool,
    pub title: String,
    pub audio_options: Vec<MediaFormatOption>,
    pub video_options: Vec<MediaFormatOption>,
    pub error: Option<String>,
}

const VR_UA: &str = "com.google.android.apps.youtube.vr.oculus/1.60.19 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip";

pub fn extract_video_id(raw_url: &str) -> Option<String> {
    let lower = raw_url.to_lowercase();
    if lower.contains("youtu.be/") {
        let after = raw_url.split("youtu.be/").nth(1)?;
        let id = after.split(['?', '&', '#', '/']).next()?.trim();
        return if id.is_empty() { None } else { Some(id.to_string()) };
    }
    for prefix in ["/shorts/", "/live/", "/embed/"] {
        if let Some(pos) = lower.find(prefix) {
            let after = &raw_url[pos + prefix.len()..];
            let id = after.split(['?', '&', '#', '/']).next()?.trim();
            if !id.is_empty() {
                return Some(id.to_string());
            }
        }
    }
    if let Some(q_pos) = raw_url.find('?') {
        let query = &raw_url[q_pos + 1..];
        for pair in query.split('&') {
            if let Some(val) = pair.strip_prefix("v=") {
                let id = val.split('#').next().unwrap_or(val).trim();
                if !id.is_empty() {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

fn query_innertube(video_id: &str) -> Option<Value> {
    // 1. Primary: VISIONOS with fresh watch session cookies + VISITOR_DATA (bypasses LOGIN_REQUIRED)
    let watch_url = format!("https://www.youtube.com/watch?v={video_id}&bpctr=9999999999&has_verified=1");
    let mut cookies = vec!["PREF=hl=en&tz=UTC".to_string(), "SOCS=CAI".to_string()];
    let mut visitor_data = String::new();
    if let Ok(wresp) = ureq::get(&watch_url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36")
        .set("Cookie", "PREF=hl=en&tz=UTC; SOCS=CAI")
        .call()
    {
        for raw_ck in wresp.all("set-cookie") {
            if let Some(pair) = raw_ck.split(';').next() {
                let p = pair.trim();
                if !p.is_empty() && p.contains('=') {
                    cookies.push(p.to_string());
                }
            }
        }
        if let Ok(html) = wresp.into_string() {
            if let Some(pos) = html.find("\"VISITOR_DATA\":\"") {
                let rest = &html[pos + 16..];
                if let Some(end) = rest.find('"') {
                    visitor_data = rest[..end].to_string();
                }
            }
        }
    }
    let cookie_hdr = cookies.join("; ");
    let vision_ua = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
    let vision_payload = json!({
        "context": {
            "client": {
                "clientName": "VISIONOS",
                "clientVersion": "1.02",
                "deviceMake": "Apple",
                "deviceModel": "RealityDevice17,1",
                "userAgent": vision_ua,
                "osName": "visionOS",
                "osVersion": "26.5.23O471",
                "hl": "en",
                "timeZone": "UTC",
                "utcOffsetMinutes": 0
            }
        },
        "videoId": video_id,
        "playbackContext": { "contentPlaybackContext": { "html5Preference": "HTML5_PREF_WANTS" } },
        "contentCheckOk": true,
        "racyCheckOk": true
    });
    let mut vreq = ureq::post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .set("Content-Type", "application/json")
        .set("User-Agent", vision_ua)
        .set("X-Youtube-Client-Name", "101")
        .set("X-Youtube-Client-Version", "1.02")
        .set("Origin", "https://www.youtube.com")
        .set("Cookie", &cookie_hdr);
    if !visitor_data.is_empty() {
        vreq = vreq.set("X-Goog-Visitor-Id", &visitor_data);
    }
    if let Ok(r) = vreq.send_json(vision_payload) {
        if let Ok(v) = r.into_json::<Value>() {
            let has_url = v["streamingData"]["formats"].as_array().map(|a| a.iter().any(|f| f["url"].is_string())).unwrap_or(false)
                || v["streamingData"]["adaptiveFormats"].as_array().map(|a| a.iter().any(|f| f["url"].is_string())).unwrap_or(false);
            if has_url {
                return Some(v);
            }
        }
    }

    // 2. Secondary: ANDROID_VR / ANDROID / IOS with session
    let clients = [
        ("ANDROID_VR", "1.60.19", "28", VR_UA),
        ("ANDROID", "19.09.37", "3", "com.google.android.youtube/19.09.37 (Linux; U; Android 14) gzip"),
        ("IOS", "19.45.4", "5", "com.google.ios.youtube/19.45.4 (iPhone16,2; U; CPU iOS 18_1 like Mac OS X)"),
    ];
    for (name, version, id_header, ua) in clients {
        let payload = json!({
            "videoId": video_id,
            "context": {
                "client": {
                    "clientName": name,
                    "clientVersion": version,
                    "hl": "es",
                    "gl": "US"
                }
            }
        });
        let mut req = ureq::post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .set("Content-Type", "application/json")
            .set("User-Agent", ua)
            .set("X-YouTube-Client-Name", id_header)
            .set("X-YouTube-Client-Version", version)
            .set("Origin", "https://www.youtube.com")
            .set("Cookie", &cookie_hdr);
        if !visitor_data.is_empty() {
            req = req.set("X-Goog-Visitor-Id", &visitor_data);
        }
        if let Ok(r) = req.send_json(payload) {
            if let Ok(v) = r.into_json::<Value>() {
                let has_url = v["streamingData"]["formats"]
                    .as_array()
                    .map(|a| a.iter().any(|f| f["url"].is_string()))
                    .unwrap_or(false)
                    || v["streamingData"]["adaptiveFormats"]
                        .as_array()
                        .map(|a| a.iter().any(|f| f["url"].is_string()))
                        .unwrap_or(false);
                if has_url {
                    return Some(v);
                }
            }
        }
    }
    query_piped_fallback(video_id)
}

fn query_piped_fallback(video_id: &str) -> Option<Value> {
    for host in ["https://pipedapi.kavin.rocks", "https://api.piped.private.coffee"] {
        let url = format!("{host}/streams/{video_id}");
        if let Ok(resp) = ureq::get(&url).set("User-Agent", "ParrotBrowser/1.0").call() {
            if let Ok(raw) = resp.into_json::<Value>() {
                let mut formats = Vec::new();
                let mut adaptive = Vec::new();
                if let Some(vs) = raw["videoStreams"].as_array() {
                    for s in vs {
                        if let Some(u) = s["url"].as_str() {
                            let entry = json!({
                                "url": u,
                                "height": s["height"].as_i64().unwrap_or(0),
                                "mimeType": s["mimeType"].as_str().unwrap_or("video/mp4"),
                            });
                            if !s["videoOnly"].as_bool().unwrap_or(true) {
                                formats.push(entry);
                            } else {
                                adaptive.push(entry);
                            }
                        }
                    }
                }
                if let Some(aus) = raw["audioStreams"].as_array() {
                    for s in aus {
                        if let Some(u) = s["url"].as_str() {
                            adaptive.push(json!({
                                "url": u,
                                "bitrate": s["bitrate"].as_i64().unwrap_or(128000),
                                "mimeType": s["mimeType"].as_str().unwrap_or("audio/mp4"),
                            }));
                        }
                    }
                }
                if !formats.is_empty() || !adaptive.is_empty() {
                    return Some(json!({
                        "videoDetails": { "title": raw["title"].as_str().unwrap_or("YouTube") },
                        "streamingData": { "formats": formats, "adaptiveFormats": adaptive }
                    }));
                }
            }
        }
    }
    None
}

pub fn fetch_youtube_formats_with_fallback(
    url: &str,
    captured: Option<(String, String, String)>,
) -> YouTubeFormatsResult {
    if !is_supported_media_url(url) {
        return YouTubeFormatsResult {
            ok: false,
            title: String::new(),
            audio_options: vec![],
            video_options: vec![],
            error: Some("Abre un video o canción en YouTube, TikTok, Instagram o SoundCloud.".into()),
        };
    }

    // 1. Try yt-dlp.exe first (supports YouTube, YouTube Music, TikTok, Instagram, SoundCloud, etc.)
    if let Some(yd) = query_yt_dlp_json(url) {
        let title = yd["title"].as_str().unwrap_or("Multimedia").to_string();
        let mut heights: Vec<i64> = Vec::new();
        if let Some(arr) = yd["formats"].as_array() {
            for f in arr {
                if let Some(h) = f["height"].as_i64() {
                    if h > 0 && !heights.contains(&h) {
                        heights.push(h);
                    }
                }
            }
        }
        heights.sort_unstable();
        if heights.is_empty() {
            heights.extend([360, 720, 1080]);
        }
        return build_formats_result(title, heights);
    }

    let Some(video_id) = extract_video_id(url) else {
        return YouTubeFormatsResult {
            ok: false,
            title: String::new(),
            audio_options: vec![],
            video_options: vec![],
            error: Some("No se pudo analizar este enlace multimedia.".into()),
        };
    };

    let data = query_innertube(&video_id);
    if data.is_none() && captured.is_none() {
        return YouTubeFormatsResult {
            ok: false,
            title: String::new(),
            audio_options: vec![],
            video_options: vec![],
            error: Some("No se pudo analizar este video en este momento. Inténtalo de nuevo.".into()),
        };
    }

    let (title, mut heights) = if let Some(ref d) = data {
        let t = d["videoDetails"]["title"].as_str().unwrap_or("Video").to_string();
        let mut hs: Vec<i64> = Vec::new();
        for key in ["formats", "adaptiveFormats"] {
            if let Some(arr) = d["streamingData"][key].as_array() {
                for f in arr {
                    if f["url"].is_string() {
                        if let Some(h) = f["height"].as_i64() {
                            if h > 0 && !hs.contains(&h) {
                                hs.push(h);
                            }
                        }
                    }
                }
            }
        }
        (t, hs)
    } else if let Some((cap_title, _, cap_vid)) = captured {
        let mut hs = Vec::new();
        if !cap_vid.is_empty() {
            hs.extend([360, 720, 1080]);
        }
        (if cap_title.is_empty() { "YouTube".into() } else { cap_title }, hs)
    } else {
        ("YouTube".into(), Vec::new())
    };
    heights.sort_unstable();
    build_formats_result(title, heights)
}

fn build_formats_result(title: String, mut heights: Vec<i64>) -> YouTubeFormatsResult {
    heights.sort_unstable();

    let mut video_options = Vec::new();
    if let Some(&first_h) = heights.first() {
        video_options.push(MediaFormatOption {
            id: "video_min".into(),
            label: format!("Video Mínima ({first_h}p)"),
            hint: "Menor calidad · archivo ligero para ahorrar espacio.".into(),
        });
        for &h in &heights {
            let tag = if h >= 2160 {
                format!("{h}p (4K)")
            } else if h >= 1440 {
                format!("{h}p (2K)")
            } else if h >= 1080 {
                format!("{h}p (Full HD)")
            } else if h >= 720 {
                format!("{h}p (HD)")
            } else {
                format!("{h}p")
            };
            let hint = if h <= 360 {
                "Calidad básica · ideal para ahorrar datos y espacio."
            } else if h <= 720 {
                "Calidad equilibrada HD · buena imagen y peso moderado."
            } else {
                "Mejor calidad / máxima nitidez · archivo más pesado."
            };
            video_options.push(MediaFormatOption {
                id: format!("video_{h}"),
                label: format!("Video {tag}"),
                hint: hint.into(),
            });
        }
        if let Some(&last_h) = heights.last() {
            video_options.push(MediaFormatOption {
                id: "video_best".into(),
                label: format!("Video Máxima ({last_h}p)"),
                hint: "Mejor calidad disponible · máxima resolución.".into(),
            });
        }
    }

    let audio_options = vec![
        MediaFormatOption {
            id: "audio_min".into(),
            label: "Audio Mínimo (64 kbps MP3/M4A)".into(),
            hint: "Menor calidad y peso mínimo · ideal si tienes poco espacio.".into(),
        },
        MediaFormatOption {
            id: "audio_128".into(),
            label: "Audio Estándar (128 kbps M4A)".into(),
            hint: "Equilibrado · buena calidad diaria sin ocupar mucho.".into(),
        },
        MediaFormatOption {
            id: "audio_320".into(),
            label: "Audio Alta Calidad (320 kbps MP3/M4A)".into(),
            hint: "Alta calidad · sonido muy nítido recomendado para audífonos.".into(),
        },
        MediaFormatOption {
            id: "audio_opus".into(),
            label: "Audio Nativo Máximo (Opus)".into(),
            hint: "Óptimo nativo · mejor relación calidad/peso directa de YouTube.".into(),
        },
        MediaFormatOption {
            id: "audio_flac".into(),
            label: "Audio Sin Pérdida (FLAC)".into(),
            hint: "Máxima fidelidad sin pérdida · archivo grande.".into(),
        },
        MediaFormatOption {
            id: "audio_wav".into(),
            label: "Audio Sin Compresión (WAV)".into(),
            hint: "Sin compresión (estudio) · máxima calidad, archivo más pesado.".into(),
        },
    ];

    YouTubeFormatsResult {
        ok: true,
        title,
        audio_options,
        video_options,
        error: None,
    }
}

pub fn download_youtube_media_with_fallback<F: Fn(DownloadProgressInfo)>(
    url: &str,
    option_id: &str,
    downloads_dir: &PathBuf,
    captured: Option<(String, String, String)>,
    on_progress: F,
) -> Result<(String, PathBuf, String), String> {
    if let Ok(res) = download_with_yt_dlp(url, option_id, downloads_dir, &on_progress) {
        return Ok(res);
    }
    // Retry yt-dlp with clean client args (android_vr / tv) without optional subtitle flags in case subs/postproc errored
    if let Some(ytdlp) = has_yt_dlp() {
        let ffmpeg = find_tool("ffmpeg.exe");
        let out_tmpl = downloads_dir.join("%(title).90s.%(ext)s").to_string_lossy().to_string();
        let has_ff = ffmpeg.as_ref().map(|p| p.exists()).unwrap_or(false);
        let mut args: Vec<String> = vec![
            "--no-warnings".into(), "--no-playlist".into(), "--windows-filenames".into(), "--no-overwrites".into(),
            "-o".into(), out_tmpl, "--print".into(), "after_move:__PARROT_OUT__:%(filepath)s".into(),
        ];
        if let Some(ref ff) = ffmpeg {
            if ff.exists() {
                if let Some(dir) = ff.parent() { args.extend(["--ffmpeg-location".into(), dir.to_string_lossy().to_string()]); }
            }
        }
        if option_id.starts_with("audio_") {
            if has_ff {
                args.extend(["-x".into(), "--audio-format".into(), if option_id == "audio_wav" { "wav" } else if option_id == "audio_flac" { "flac" } else if option_id == "audio_opus" { "opus" } else if option_id == "audio_128" { "m4a" } else { "mp3" }.into()]);
            } else {
                args.extend(["-f".into(), "bestaudio[ext=m4a]/bestaudio".into()]);
            }
        } else if has_ff {
            args.extend(["-f".into(), "bestvideo[ext=mp4]+bestaudio[ext=m4a]/best[ext=mp4]/best".into(), "--merge-output-format".into(), "mp4".into()]);
        } else {
            args.extend(["-f".into(), "best[ext=mp4]/bestvideo[ext=mp4][height<=720]/best".into()]);
        }
        args.push(url.to_string());
        let mut cmd = Command::new(ytdlp);
        cmd.args(&args);
        #[cfg(target_os = "windows")]
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout);
                if let Some(p) = s.lines().find_map(|l| l.trim().strip_prefix("__PARROT_OUT__:")) {
                    let fp = PathBuf::from(p.trim());
                    let fnm = fp.file_name().and_then(|n| n.to_str()).unwrap_or("Multimedia").to_string();
                    return Ok((fnm, fp, url.to_string()));
                }
            }
        }
    }
    let video_id = extract_video_id(url).ok_or_else(|| "URL multimedia no soportada sin yt-dlp".to_string())?;
    let innertube = query_innertube(&video_id);
    let (raw_title, chosen_url, ext, dl_ua) = if let Some(data) = innertube {
        let rt = data["videoDetails"]["title"].as_str().unwrap_or("AdDock_Media").to_string();
        let muxed: Vec<Value> = data["streamingData"]["formats"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f["url"].is_string())
            .collect();
        let adaptive: Vec<Value> = data["streamingData"]["adaptiveFormats"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|f| f["url"].is_string())
            .collect();

        let (cu, ex) = if option_id.starts_with("audio_") {
            let mut audios: Vec<Value> = adaptive
                .into_iter()
                .filter(|f| f["mimeType"].as_str().unwrap_or("").starts_with("audio/"))
                .collect();
            audios.sort_by_key(|f| f["bitrate"].as_i64().unwrap_or(0));
            if audios.is_empty() {
                return Err("No se encontró flujo de audio directo".into());
            }
            let chosen = match option_id {
                "audio_min" => audios.first().cloned(),
                "audio_opus" | "audio_flac" | "audio_wav" => audios
                    .iter()
                    .rev()
                    .find(|f| f["mimeType"].as_str().unwrap_or("").contains("webm"))
                    .cloned()
                    .or_else(|| audios.last().cloned()),
                "audio_320" => audios.last().cloned(),
                _ => audios
                    .iter()
                    .rev()
                    .find(|f| f["mimeType"].as_str().unwrap_or("").contains("mp4"))
                    .cloned()
                    .or_else(|| audios.last().cloned()),
            }.ok_or_else(|| "No se encontró flujo de audio directo".to_string())?;
            let mt = chosen["mimeType"].as_str().unwrap_or("audio/mp4");
            let ext = if mt.contains("webm") { "webm" } else { "m4a" };
            let url_str = chosen["url"].as_str().ok_or_else(|| "Flujo de audio sin URL directa".to_string())?;
            (url_str.to_string(), ext)
        } else {
            let target_h = option_id.strip_prefix("video_").and_then(|s| s.parse::<i64>().ok());
            let mut combined = muxed.clone();
            combined.extend(adaptive.into_iter().filter(|f| f["mimeType"].as_str().unwrap_or("").starts_with("video/mp4")));
            if combined.is_empty() {
                return Err("No se encontró flujo de video directo".into());
            }
            let chosen = if option_id == "video_min" {
                muxed.iter().min_by_key(|f| f["height"].as_i64().unwrap_or(9999)).cloned().or_else(|| combined.first().cloned())
            } else if option_id == "video_best" {
                muxed.iter().max_by_key(|f| f["height"].as_i64().unwrap_or(0)).cloned().or_else(|| combined.last().cloned())
            } else if let Some(th) = target_h {
                muxed.iter().find(|f| f["height"].as_i64() == Some(th)).cloned().or_else(|| {
                    combined.into_iter().min_by_key(|f| (f["height"].as_i64().unwrap_or(720) - th).abs())
                })
            } else {
                muxed.last().cloned().or_else(|| combined.first().cloned())
            }.ok_or_else(|| "No se encontró flujo de video directo".to_string())?;
            let url_str = chosen["url"].as_str().ok_or_else(|| "Flujo de video sin URL directa".to_string())?;
            (url_str.to_string(), "mp4")
        };
        (rt, cu, ex, VR_UA)
    } else if let Some((cap_title, cap_audio, cap_video)) = captured {
        let (cu, ex) = if option_id.starts_with("audio_") {
            if cap_audio.is_empty() {
                return Err("No se pudo extraer el flujo de audio directo para este enlace.".into());
            }
            let ex = if cap_audio.contains("mime=audio%2Fwebm") || cap_audio.contains("mime=audio/webm") { "webm" } else { "m4a" };
            (cap_audio, ex)
        } else {
            let cu = if !cap_video.is_empty() { cap_video } else { cap_audio };
            if cu.is_empty() {
                return Err("No se pudo extraer el flujo de video directo para este enlace.".into());
            }
            (cu, "mp4")
        };
        (if cap_title.is_empty() { "AdDock_Media".into() } else { cap_title }, cu, ex, "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36")
    } else {
        return Err("No se pudo resolver el enlace multimedia en este momento. Inténtalo de nuevo.".into());
    };

    let safe_title: String = raw_title
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(80)
        .collect();
    let safe_title = if safe_title.is_empty() { "Multimedia".to_string() } else { safe_title };

    let _ = std::fs::create_dir_all(downloads_dir);
    let file_name = format!("{safe_title}.{ext}");
    let out_path = downloads_dir.join(&file_name);

    let resp = ureq::get(&chosen_url)
        .set("User-Agent", dl_ua)
        .set("Origin", "https://www.youtube.com")
        .set("Referer", "https://www.youtube.com/")
        .call()
        .map_err(|e| format!("Error descargando stream: {e}"))?;
    let total_bytes = resp.header("Content-Length").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let mut reader = resp.into_reader();
    let mut file = File::create(&out_path).map_err(|e| format!("Error creando archivo: {e}"))?;
    let mut buf = [0u8; 32768];
    let mut downloaded = 0u64;
    let mut last_pct = 0u8;
    loop {
        let n = io::Read::read(&mut reader, &mut buf).map_err(|e| format!("Error leyendo stream: {e}"))?;
        if n == 0 {
            break;
        }
        io::Write::write_all(&mut file, &buf[..n]).map_err(|e| format!("Error guardando archivo: {e}"))?;
        downloaded += n as u64;
        if total_bytes > 0 {
            let pct = ((downloaded * 100) / total_bytes).min(99) as u8;
            if pct != last_pct {
                last_pct = pct;
                let dl_mb = downloaded as f64 / 1_048_576.0;
                let tot_mb = total_bytes as f64 / 1_048_576.0;
                on_progress(DownloadProgressInfo {
                    pct,
                    speed: String::new(),
                    detail: format!("{dl_mb:.1} MB de {tot_mb:.1} MB ({pct}%)"),
                });
            }
        }
    }
    on_progress(DownloadProgressInfo {
        pct: 100,
        speed: String::new(),
        detail: "Completado".into(),
    });

    Ok((file_name, out_path, chosen_url))
}
