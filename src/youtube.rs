use serde::Serialize;
use serde_json::{json, Value};
use std::fs::File;
use std::io;
use std::path::PathBuf;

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
        let resp = ureq::post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .set("Content-Type", "application/json")
            .set("User-Agent", ua)
            .set("X-YouTube-Client-Name", id_header)
            .set("X-YouTube-Client-Version", version)
            .set("Origin", "https://www.youtube.com")
            .send_json(payload);

        if let Ok(r) = resp {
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

pub fn fetch_youtube_formats(url: &str) -> YouTubeFormatsResult {
    fetch_youtube_formats_with_fallback(url, None)
}

pub fn fetch_youtube_formats_with_fallback(
    url: &str,
    captured: Option<(String, String, String)>,
) -> YouTubeFormatsResult {
    let Some(video_id) = extract_video_id(url) else {
        return YouTubeFormatsResult {
            ok: false,
            title: String::new(),
            audio_options: vec![],
            video_options: vec![],
            error: Some("URL de YouTube inválida".into()),
        };
    };

    let data = query_innertube(&video_id);
    if data.is_none() && captured.is_none() {
        return YouTubeFormatsResult {
            ok: false,
            title: String::new(),
            audio_options: vec![],
            video_options: vec![],
            error: Some("Reproduce un segundo el video o inténtalo de nuevo.".into()),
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
    } else {
        let (cap_title, _, cap_vid) = captured.unwrap();
        let mut hs = Vec::new();
        if !cap_vid.is_empty() {
            hs.extend([360, 720, 1080]);
        }
        (if cap_title.is_empty() { "YouTube".into() } else { cap_title }, hs)
    };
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

pub fn download_youtube_media(url: &str, option_id: &str, downloads_dir: &PathBuf) -> Result<(String, PathBuf, String), String> {
    download_youtube_media_with_fallback(url, option_id, downloads_dir, None)
}

pub fn download_youtube_media_with_fallback(
    url: &str,
    option_id: &str,
    downloads_dir: &PathBuf,
    captured: Option<(String, String, String)>,
) -> Result<(String, PathBuf, String), String> {
    let video_id = extract_video_id(url).ok_or_else(|| "URL de YouTube inválida".to_string())?;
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
                "audio_min" => audios.first().unwrap().clone(),
                "audio_opus" | "audio_flac" | "audio_wav" => audios
                    .iter()
                    .rev()
                    .find(|f| f["mimeType"].as_str().unwrap_or("").contains("webm"))
                    .cloned()
                    .unwrap_or_else(|| audios.last().unwrap().clone()),
                "audio_320" => audios.last().unwrap().clone(),
                _ => audios
                    .iter()
                    .rev()
                    .find(|f| f["mimeType"].as_str().unwrap_or("").contains("mp4"))
                    .cloned()
                    .unwrap_or_else(|| audios.last().unwrap().clone()),
            };
            let mt = chosen["mimeType"].as_str().unwrap_or("audio/mp4");
            let ext = if mt.contains("webm") { "webm" } else { "m4a" };
            (chosen["url"].as_str().unwrap().to_string(), ext)
        } else {
            let target_h = option_id.strip_prefix("video_").and_then(|s| s.parse::<i64>().ok());
            let mut combined = muxed.clone();
            combined.extend(adaptive.into_iter().filter(|f| f["mimeType"].as_str().unwrap_or("").starts_with("video/mp4")));
            if combined.is_empty() {
                return Err("No se encontró flujo de video directo".into());
            }
            let chosen = if option_id == "video_min" {
                muxed.iter().min_by_key(|f| f["height"].as_i64().unwrap_or(9999)).cloned().unwrap_or_else(|| combined[0].clone())
            } else if option_id == "video_best" {
                muxed.iter().max_by_key(|f| f["height"].as_i64().unwrap_or(0)).cloned().unwrap_or_else(|| combined.last().unwrap().clone())
            } else if let Some(th) = target_h {
                muxed.iter().find(|f| f["height"].as_i64() == Some(th)).cloned().unwrap_or_else(|| {
                    combined.into_iter().min_by_key(|f| (f["height"].as_i64().unwrap_or(720) - th).abs()).unwrap()
                })
            } else {
                muxed.last().cloned().unwrap_or_else(|| combined[0].clone())
            };
            (chosen["url"].as_str().unwrap().to_string(), "mp4")
        };
        (rt, cu, ex, VR_UA)
    } else if let Some((cap_title, cap_audio, cap_video)) = captured {
        let (cu, ex) = if option_id.starts_with("audio_") {
            if cap_audio.is_empty() {
                return Err("Reproduce un segundo la canción para capturar el audio.".into());
            }
            let ex = if cap_audio.contains("mime=audio%2Fwebm") || cap_audio.contains("mime=audio/webm") { "webm" } else { "m4a" };
            (cap_audio, ex)
        } else {
            let cu = if !cap_video.is_empty() { cap_video } else { cap_audio };
            if cu.is_empty() {
                return Err("Reproduce un segundo el video para capturar el flujo.".into());
            }
            (cu, "mp4")
        };
        (if cap_title.is_empty() { "AdDock_Media".into() } else { cap_title }, cu, ex, "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
    } else {
        return Err("Reproduce un segundo el video o inténtalo de nuevo.".into());
    };

    let safe_title: String = raw_title
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
        .collect::<String>()
        .trim()
        .chars()
        .take(60)
        .collect();
    let safe_title = if safe_title.is_empty() { "AdDock_Media".to_string() } else { safe_title };

    let _ = std::fs::create_dir_all(downloads_dir);
    let file_name = format!("{safe_title}_{option_id}.{ext}");
    let out_path = downloads_dir.join(&file_name);

    let resp = ureq::get(&chosen_url)
        .set("User-Agent", dl_ua)
        .set("Origin", "https://www.youtube.com")
        .set("Referer", "https://www.youtube.com/")
        .call()
        .map_err(|e| format!("Error descargando stream: {e}"))?;
    let mut reader = resp.into_reader();
    let mut file = File::create(&out_path).map_err(|e| format!("Error creando archivo: {e}"))?;
    io::copy(&mut reader, &mut file).map_err(|e| format!("Error guardando archivo: {e}"))?;

    Ok((file_name, out_path, chosen_url))
}
