use crate::models::RemoteSearchItem;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const DISCOVERY_PORT: u16 = 47820;
pub const HTTP_PORT_START: u16 = 47821;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemoteMediaSnapshot {
    pub tab_title: String,
    pub tab_url: String,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub thumbnail: String,
    pub current_time: f64,
    pub duration: f64,
    pub is_muted: bool,
    pub volume: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemoteClientProfile {
    pub profile_name: String,
    pub account: String,
    pub device_name: String,
    pub avatar: String,
    pub avatar_color: String,
    pub client_ip: String,
    pub server_ip: String,
    pub server_port: u16,
    pub transport: String,
    pub auth_mode: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemoteNotchEvent {
    pub seq: u64,
    pub connected: bool,
    pub action_kind: String,
    pub action_title: String,
    pub action_detail: String,
    pub reason: String,
    pub client: RemoteClientProfile,
    pub timestamp_ms: u64,
}

#[derive(Debug, Clone)]
pub struct RemoteRuntimeShared {
    pub enabled: bool,
    pub device_id: String,
    pub device_name: String,
    pub account: String,
    pub pin: String,
    pub port: u16,
    pub media: RemoteMediaSnapshot,
    pub search_results: Vec<RemoteSearchItem>,
    pub last_connected_client: String,
    pub active_client: RemoteClientProfile,
    pub notch_seq: u64,
    pub last_mouse_notch_ms: u64,
}

#[derive(Debug, Clone)]
pub enum RemoteAction {
    ClientConnected(String),
    NotchEvent(RemoteNotchEvent),
    PlayPause,
    Next,
    Prev,
    SeekRel(f64),
    SeekTo(f64),
    ToggleMute,
    SetVolume(f64),
    Back,
    Enter,
    MouseMove(i32, i32),
    MouseClick(bool),
    MouseScroll(i32),
    KeyNav(String),
    Search(String),
    OpenUrl(String),
}

pub fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| format!("Parrot · {}", s.trim()))
        .unwrap_or_else(|| "Parrot Desktop".to_string())
}

pub fn generate_pin() -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(1234);
    format!("{:04}", (ts % 9000) + 1000)
}

pub fn local_ipv4_hint() -> String {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                return addr.ip().to_string();
            }
        }
    }
    "127.0.0.1".to_string()
}

fn encode_query_component(q: &str) -> String {
    q.bytes()
        .flat_map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                vec![b as char]
            } else if b == b' ' {
                vec!['+']
            } else {
                format!("%{b:02X}").chars().collect()
            }
        })
        .collect()
}

fn extract_yt_initial_data(html: &str) -> Option<Value> {
    let markers = [
        "var ytInitialData = ",
        "window[\"ytInitialData\"] = ",
        "ytInitialData = ",
    ];
    for marker in markers {
        if let Some(start_idx) = html.find(marker) {
            let rest = &html[start_idx + marker.len()..];
            if let Some(end_idx) = rest.find(";</script>") {
                let json_slice = &rest[..end_idx];
                if let Ok(val) = serde_json::from_str::<Value>(json_slice) {
                    return Some(val);
                }
            }
        }
    }
    None
}

pub fn search_youtube_remote(query: &str) -> Vec<RemoteSearchItem> {
    let q = query.trim();
    if q.is_empty() {
        return vec![];
    }

    let mut out: Vec<RemoteSearchItem> = Vec::new();

    // 1. Primary: Official YouTube search HTML -> ytInitialData (fastest & most reliable)
    let enc = encode_query_component(q);
    let url = format!("https://www.youtube.com/results?search_query={enc}");
    if let Ok(resp) = ureq::get(&url)
        .timeout(Duration::from_secs(9))
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .set("Accept-Language", "es-ES,es;q=0.9,en;q=0.8")
        .set("Cookie", "CONSENT=YES+1; SOCS=CAI")
        .call()
    {
        if let Ok(html) = resp.into_string() {
            if let Some(val) = extract_yt_initial_data(&html) {
                collect_video_renderers(&val, &mut out);
            }
        }
    }

    // 2. Fallback: YouTube Innertube API
    if out.is_empty() {
        let body = json!({
            "context": {
                "client": {
                    "clientName": "WEB",
                    "clientVersion": "2.20260101.00.00",
                    "hl": "es",
                    "gl": "US"
                }
            },
            "query": q
        });
        if let Ok(r) = ureq::post("https://www.youtube.com/youtubei/v1/search")
            .timeout(Duration::from_secs(8))
            .set("Content-Type", "application/json")
            .set("Cookie", "CONSENT=YES+1; SOCS=CAI")
            .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .send_json(body)
        {
            if let Ok(val) = r.into_json::<Value>() {
                collect_video_renderers(&val, &mut out);
            }
        }
    }

    out.truncate(20);
    out
}

fn collect_video_renderers(v: &Value, out: &mut Vec<RemoteSearchItem>) {
    if out.len() >= 22 {
        return;
    }
    match v {
        Value::Object(map) => {
            if let Some(vr) = map.get("videoRenderer") {
                if let Some(vid) = vr["videoId"].as_str() {
                    if vid.len() == 11 && !out.iter().any(|x| x.video_id == vid) {
                        let title = vr["title"]["runs"]
                            .as_array()
                            .and_then(|a| a.first())
                            .and_then(|x| x["text"].as_str())
                            .or_else(|| vr["title"]["simpleText"].as_str())
                            .unwrap_or("Video")
                            .to_string();
                        let channel = vr["ownerText"]["runs"]
                            .as_array()
                            .and_then(|a| a.first())
                            .and_then(|x| x["text"].as_str())
                            .or_else(|| vr["longBylineText"]["runs"].as_array().and_then(|a| a.first()).and_then(|x| x["text"].as_str()))
                            .unwrap_or("YouTube")
                            .to_string();
                        let duration = vr["lengthText"]["simpleText"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        let thumbnail = format!("https://i.ytimg.com/vi/{vid}/mqdefault.jpg");
                        out.push(RemoteSearchItem {
                            video_id: vid.to_string(),
                            title,
                            channel,
                            duration,
                            thumbnail,
                            url: format!("https://www.youtube.com/watch?v={vid}"),
                        });
                    }
                }
            } else if let Some(lm) = map.get("lockupViewModel") {
                if let Some(vid) = lm["contentId"].as_str() {
                    if vid.len() == 11 && !out.iter().any(|x| x.video_id == vid) {
                        let title = lm["metadata"]["lockupMetadataViewModel"]["title"]["content"]
                            .as_str()
                            .unwrap_or("Video")
                            .to_string();
                        let channel = lm["metadata"]["lockupMetadataViewModel"]["metadata"]["contentMetadataViewModel"]["metadataRows"]
                            .as_array()
                            .and_then(|rows| rows.first())
                            .and_then(|r| r["metadataParts"].as_array())
                            .and_then(|parts| parts.first())
                            .and_then(|p| p["text"]["content"].as_str())
                            .unwrap_or("YouTube")
                            .to_string();
                        let thumbnail = format!("https://i.ytimg.com/vi/{vid}/mqdefault.jpg");
                        out.push(RemoteSearchItem {
                            video_id: vid.to_string(),
                            title,
                            channel,
                            duration: String::new(),
                            thumbnail,
                            url: format!("https://www.youtube.com/watch?v={vid}"),
                        });
                    }
                }
            }
            for child in map.values() {
                collect_video_renderers(child, out);
            }
        }
        Value::Array(arr) => {
            for child in arr {
                collect_video_renderers(child, out);
            }
        }
        _ => {}
    }
}

pub fn start_remote_servers<F>(shared: Arc<Mutex<RemoteRuntimeShared>>, on_action: F)
where
    F: Fn(RemoteAction) + Send + Sync + 'static,
{
    let on_action = Arc::new(on_action);

    // 1. Bind HTTP TCP server on 47821..47835
    let mut listener_opt = None;
    let mut chosen_port = HTTP_PORT_START;
    for port in HTTP_PORT_START..(HTTP_PORT_START + 15) {
        if let Ok(l) = TcpListener::bind(("0.0.0.0", port)) {
            chosen_port = port;
            listener_opt = Some(l);
            break;
        }
    }
    if let Ok(mut sh) = shared.lock() {
        sh.port = chosen_port;
    }

    // 2. Spawn HTTP control server thread
    if let Some(listener) = listener_opt {
        let sh_http = shared.clone();
        let act_http = on_action.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let sh_req = sh_http.clone();
                let act_req = act_http.clone();
                std::thread::spawn(move || {
                    handle_http_client(stream, sh_req, act_req);
                });
            }
        });
    }

    // 3. Spawn UDP discovery responder + periodic beacon broadcaster
    let sh_udp = shared.clone();
    std::thread::spawn(move || {
        // Bind responder on DISCOVERY_PORT if available, otherwise ephemeral port for beacon
        let sock = UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT))
            .or_else(|_| UdpSocket::bind("0.0.0.0:0"));
        let Ok(sock) = sock else { return; };
        let _ = sock.set_broadcast(true);
        let _ = sock.set_read_timeout(Some(Duration::from_millis(900)));

        let mut buf = [0u8; 512];
        let mut last_beacon = std::time::Instant::now() - Duration::from_secs(5);

        loop {
            let (enabled, payload_bytes) = {
                let sh = sh_udp.lock().unwrap();
                let p = json!({
                    "type": "PARROT_DESKTOP_ANNOUNCE",
                    "device_id": sh.device_id,
                    "device_name": sh.device_name,
                    "account": sh.account,
                    "port": sh.port,
                    "ip": local_ipv4_hint(),
                    "playing_title": sh.media.title,
                    "is_playing": sh.media.is_playing
                })
                .to_string()
                .into_bytes();
                (sh.enabled, p)
            };

            if enabled && last_beacon.elapsed() >= Duration::from_secs(2) {
                let _ = sock.send_to(&payload_bytes, ("255.255.255.255", DISCOVERY_PORT));
                last_beacon = std::time::Instant::now();
            }

            if let Ok((n, src)) = sock.recv_from(&mut buf) {
                if enabled {
                    let msg = String::from_utf8_lossy(&buf[..n]);
                    if msg.contains("PARROT_DISCOVER") {
                        let _ = sock.send_to(&payload_bytes, src);
                    }
                }
            }
        }
    });
}

fn normalize_account(s: &str) -> String {
    s.trim().to_lowercase()
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn read_http_request(stream: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::with_capacity(8192);
    let mut chunk = [0u8; 4096];
    let mut header_end: Option<usize> = None;
    let mut content_length: usize = 0;

    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let hdr = String::from_utf8_lossy(&buf[..pos]);
                        for line in hdr.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.trim().eq_ignore_ascii_case("content-length") {
                                    content_length = v.trim().parse::<usize>().unwrap_or(0).min(131_072);
                                }
                            }
                        }
                    }
                }
                if let Some(he) = header_end {
                    if buf.len() >= he + content_length {
                        break;
                    }
                }
                if buf.len() >= 139_264 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    if buf.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).to_string())
}

fn handle_http_client<F>(
    mut stream: TcpStream,
    shared: Arc<Mutex<RemoteRuntimeShared>>,
    on_action: Arc<F>,
) where
    F: Fn(RemoteAction) + Send + Sync + 'static,
{
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let peer_ip = stream
        .peer_addr()
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "Red local".to_string());
    let Some(req_str) = read_http_request(&mut stream) else {
        return;
    };
    let mut lines = req_str.lines();
    let first_line = lines.next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let path = parts.next().unwrap_or("/");

    let mut req_account = String::new();
    let mut req_pin = String::new();
    let mut req_client = String::new();
    let mut req_profile = String::new();
    let mut req_device = String::new();
    let mut req_color = String::new();
    let mut req_client_ip = String::new();
    for line in &mut lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let kl = k.trim().to_lowercase();
            match kl.as_str() {
                "x-parrot-account" => req_account = v.trim().to_string(),
                "x-parrot-pin" => req_pin = v.trim().to_string(),
                "x-parrot-client" => req_client = v.trim().to_string(),
                "x-parrot-profile" => req_profile = v.trim().to_string(),
                "x-parrot-device" => req_device = v.trim().to_string(),
                "x-parrot-color" => req_color = v.trim().to_string(),
                "x-parrot-client-ip" => req_client_ip = v.trim().to_string(),
                _ => {}
            }
        }
    }

    let body_str = req_str
        .split_once("\r\n\r\n")
        .or_else(|| req_str.split_once("\n\n"))
        .map(|(_, b)| b.trim())
        .unwrap_or("");

    let (enabled, authorized, auth_mode, device_id, device_name, account, port, media, results) = {
        let sh = shared.lock().unwrap();
        let my_acc = normalize_account(&sh.account);
        let their_acc = normalize_account(&req_account);
        let by_acc = !my_acc.is_empty() && my_acc == their_acc;
        let by_pin = !req_pin.trim().is_empty() && req_pin.trim() == sh.pin;
        let auth = by_acc || by_pin;
        let mode = if by_acc {
            "Cuenta vinculada"
        } else if by_pin {
            "PIN autorizado"
        } else {
            "Sin autorizar"
        };
        (
            sh.enabled,
            auth,
            mode.to_string(),
            sh.device_id.clone(),
            sh.device_name.clone(),
            sh.account.clone(),
            sh.port,
            sh.media.clone(),
            sh.search_results.clone(),
        )
    };

    if !enabled {
        write_json(&mut stream, 403, json!({ "ok": false, "error": "Control remoto desactivado en este PC" }));
        return;
    }

    if path == "/discover" {
        write_json(
            &mut stream,
            200,
            json!({
                "ok": true,
                "device_id": device_id,
                "device_name": device_name,
                "account": account,
                "port": port,
                "playing_title": media.title,
                "is_playing": media.is_playing
            }),
        );
        return;
    }

    if !authorized {
        write_json(
            &mut stream,
            401,
            json!({
                "ok": false,
                "error": "Cuenta diferente. Ingresa el PIN del dispositivo o vincula la misma cuenta.",
                "requires_pin": true,
                "device_name": device_name,
                "account": account
            }),
        );
        return;
    }

    let body_json: Value = serde_json::from_str(body_str).unwrap_or(json!({}));

    let build_profile = |prev: &RemoteClientProfile| -> RemoteClientProfile {
        let pname = body_json["profile_name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())
            .or_else(|| if !req_profile.is_empty() { Some(req_profile.clone()) } else { None })
            .or_else(|| if !prev.profile_name.is_empty() { Some(prev.profile_name.clone()) } else { None })
            .or_else(|| if !req_client.is_empty() { Some(req_client.clone()) } else { None })
            .unwrap_or_else(|| "Parrot Android".to_string());
        let dev = body_json["device_name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())
            .or_else(|| if !req_device.is_empty() { Some(req_device.clone()) } else { None })
            .or_else(|| if !prev.device_name.is_empty() { Some(prev.device_name.clone()) } else { None })
            .unwrap_or_else(|| "Parrot Android".to_string());
        let acc = body_json["account"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())
            .or_else(|| if !req_account.is_empty() { Some(req_account.clone()) } else { None })
            .unwrap_or_else(|| prev.account.clone());
        let avatar = if let Some(av) = body_json["avatar"].as_str() {
            av.trim().to_string()
        } else {
            prev.avatar.clone()
        };
        let color = body_json["avatar_color"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().to_string())
            .or_else(|| if !req_color.is_empty() { Some(req_color.clone()) } else { None })
            .or_else(|| if !prev.avatar_color.is_empty() { Some(prev.avatar_color.clone()) } else { None })
            .unwrap_or_else(|| "#3A6B88".to_string());
        let cip = if !peer_ip.is_empty() && peer_ip != "127.0.0.1" {
            peer_ip.clone()
        } else if !req_client_ip.is_empty() {
            req_client_ip.clone()
        } else {
            body_json["client_ip"].as_str().unwrap_or(&peer_ip).to_string()
        };
        RemoteClientProfile {
            profile_name: pname,
            account: acc,
            device_name: dev,
            avatar,
            avatar_color: color,
            client_ip: cip,
            server_ip: local_ipv4_hint(),
            server_port: port,
            transport: "Red local Wi-Fi (LAN)".to_string(),
            auth_mode: auth_mode.clone(),
        }
    };

    let emit_notch = |connected: bool, kind: &str, title: &str, detail: String, reason: &str| {
        let ev = {
            let mut sh = shared.lock().unwrap();
            let prof = build_profile(&sh.active_client);
            sh.active_client = prof.clone();
            sh.notch_seq = sh.notch_seq.saturating_add(1);
            RemoteNotchEvent {
                seq: sh.notch_seq,
                connected,
                action_kind: kind.to_string(),
                action_title: title.to_string(),
                action_detail: detail,
                reason: reason.to_string(),
                client: prof,
                timestamp_ms: now_millis(),
            }
        };
        on_action(RemoteAction::NotchEvent(ev));
    };

    if method == "POST" && path == "/connect" {
        let client_key = format!("{}@{}", req_profile, peer_ip);
        {
            let mut sh = shared.lock().unwrap();
            sh.last_connected_client = client_key;
        }
        emit_notch(
            true,
            "connected",
            "Conectado para controlar la reproducción",
            format!("Sesión remota iniciada en {device_name}"),
            "Parrot Android se enlazó por red local Wi-Fi para controlar multimedia, búsqueda y navegación",
        );
        write_json(&mut stream, 200, json!({ "ok": true }));
        return;
    }

    if method == "POST" && path == "/disconnect" {
        {
            let mut sh = shared.lock().unwrap();
            sh.last_connected_client.clear();
        }
        emit_notch(
            false,
            "disconnected",
            "Control remoto desconectado",
            format!("Finalizó la sesión remota en {device_name}"),
            "El dispositivo Android cerró la conexión de control remoto",
        );
        write_json(&mut stream, 200, json!({ "ok": true }));
        return;
    }

    // Notify Desktop user if a client connects directly without /connect
    let client_label = if !req_profile.is_empty() {
        format!("{}@{}", req_profile, peer_ip)
    } else if !req_client.is_empty() {
        req_client.clone()
    } else if !req_account.is_empty() {
        req_account.clone()
    } else {
        peer_ip.clone()
    };
    let should_notify_connect = {
        let mut sh = shared.lock().unwrap();
        if sh.last_connected_client != client_label {
            sh.last_connected_client = client_label.clone();
            true
        } else {
            false
        }
    };
    if should_notify_connect {
        emit_notch(
            true,
            "connected",
            "Conectado para controlar la reproducción",
            format!("Sesión remota activa en {device_name}"),
            "Parrot Android se enlazó por red local Wi-Fi",
        );
    }

    if method == "GET" && path == "/status" {
        write_json(
            &mut stream,
            200,
            json!({
                "ok": true,
                "device_id": device_id,
                "device_name": device_name,
                "account": account,
                "tab_title": media.tab_title,
                "tab_url": media.tab_url,
                "is_playing": media.is_playing,
                "title": media.title,
                "artist": media.artist,
                "thumbnail": media.thumbnail,
                "current_time": media.current_time,
                "duration": media.duration,
                "is_muted": media.is_muted,
                "volume": media.volume,
                "search_results": results
            }),
        );
        return;
    }

    if method == "POST" && path == "/cmd" {
        let v = &body_json;
        let action = v["action"].as_str().unwrap_or("");
        let media_now = if !media.title.is_empty() {
            media.title.clone()
        } else if !media.tab_title.is_empty() {
            media.tab_title.clone()
        } else {
            "Reproductor activo".to_string()
        };
        match action {
            "play_pause" => {
                let next_title = if media.is_playing { "Pausando reproducción" } else { "Reanudando reproducción" };
                let kind = if media.is_playing { "pause" } else { "play" };
                emit_notch(
                    true,
                    kind,
                    next_title,
                    format!("Control multimedia en «{media_now}»"),
                    "Se pulsó Reproducir / Pausa desde el control remoto",
                );
                on_action(RemoteAction::PlayPause);
            }
            "next" => {
                emit_notch(
                    true,
                    "next",
                    "Siguiente canción o video",
                    format!("Saltando desde «{media_now}»"),
                    "Se pulsó Siguiente en el control remoto",
                );
                on_action(RemoteAction::Next);
            }
            "prev" => {
                emit_notch(
                    true,
                    "prev",
                    "Canción o video anterior",
                    format!("Retrocediendo desde «{media_now}»"),
                    "Se pulsó Anterior en el control remoto",
                );
                on_action(RemoteAction::Prev);
            }
            "seek_rel" => {
                let delta = v["delta"].as_f64().unwrap_or(10.0);
                let label = if delta >= 0.0 {
                    format!("Adelantando +{} s", delta.round() as i64)
                } else {
                    format!("Retrocediendo {} s", delta.round() as i64)
                };
                emit_notch(
                    true,
                    "seek",
                    &label,
                    format!("Ajuste de línea de tiempo en «{media_now}»"),
                    "Se usó el botón de avance/retroceso rápido remoto",
                );
                on_action(RemoteAction::SeekRel(delta));
            }
            "seek_to" => {
                let t = v["time"].as_f64().unwrap_or(0.0).max(0.0);
                let mins = (t as u64) / 60;
                let secs = (t as u64) % 60;
                emit_notch(
                    true,
                    "seek",
                    "Cambiando posición de reproducción",
                    format!("Saltando a {mins}:{secs:02} en «{media_now}»"),
                    "Se movió la barra de progreso desde el teléfono",
                );
                on_action(RemoteAction::SeekTo(t));
            }
            "mute" => {
                let label = if media.is_muted { "Activando sonido" } else { "Silenciando audio" };
                emit_notch(
                    true,
                    "mute",
                    label,
                    format!("Audio del navegador en «{media_now}»"),
                    "Se pulsó Silenciar desde el control remoto",
                );
                on_action(RemoteAction::ToggleMute);
            }
            "volume" => {
                let vol = v["value"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0);
                let pct = (vol * 100.0).round() as i32;
                emit_notch(
                    true,
                    "volume",
                    &format!("Ajustando volumen al {pct}%"),
                    format!("Nivel de audio de «{media_now}»"),
                    "Se deslizó el control de volumen remoto",
                );
                on_action(RemoteAction::SetVolume(vol));
            }
            "back" => {
                emit_notch(
                    true,
                    "back",
                    "Volviendo a la página anterior",
                    "Navegación atrás en la pestaña activa".to_string(),
                    "Se pulsó Atrás en el control remoto",
                );
                on_action(RemoteAction::Back);
            }
            "enter" => {
                emit_notch(
                    true,
                    "enter",
                    "Confirmando selección (Enter)",
                    "Ejecutando acción sobre el elemento enfocado".to_string(),
                    "Se pulsó Enter desde el control remoto",
                );
                on_action(RemoteAction::Enter);
            }
            "mouse_move" => {
                let dx = v["dx"].as_i64().unwrap_or(0) as i32;
                let dy = v["dy"].as_i64().unwrap_or(0) as i32;
                let should_emit = {
                    let mut sh = shared.lock().unwrap();
                    let now = now_millis();
                    if now.saturating_sub(sh.last_mouse_notch_ms) >= 700 {
                        sh.last_mouse_notch_ms = now;
                        true
                    } else {
                        false
                    }
                };
                if should_emit {
                    emit_notch(
                        true,
                        "mouse",
                        "Controlando el cursor",
                        "Movimiento en tiempo real desde el panel táctil".to_string(),
                        "Modo Panel táctil activo en Parrot Android",
                    );
                }
                on_action(RemoteAction::MouseMove(dx, dy));
            }
            "mouse_click" => {
                emit_notch(
                    true,
                    "click",
                    "Clic izquierdo remoto",
                    "Pulsación enviada desde el panel táctil".to_string(),
                    "Modo Panel táctil activo en Parrot Android",
                );
                on_action(RemoteAction::MouseClick(false));
            }
            "mouse_right_click" => {
                emit_notch(
                    true,
                    "click",
                    "Clic derecho remoto",
                    "Menú contextual solicitado desde el panel táctil".to_string(),
                    "Modo Panel táctil activo en Parrot Android",
                );
                on_action(RemoteAction::MouseClick(true));
            }
            "mouse_scroll" => {
                let dy = v["dy"].as_i64().unwrap_or(0) as i32;
                let dir = if dy >= 0 { "hacia arriba" } else { "hacia abajo" };
                emit_notch(
                    true,
                    "scroll",
                    &format!("Desplazando página {dir}"),
                    "Scroll remoto desde el panel táctil".to_string(),
                    "Modo Panel táctil activo en Parrot Android",
                );
                on_action(RemoteAction::MouseScroll(dy));
            }
            "key_nav" => {
                let key = v["key"].as_str().unwrap_or("").to_string();
                if !key.is_empty() {
                    let klabel = match key.as_str() {
                        "up" => "Flecha Arriba",
                        "down" => "Flecha Abajo",
                        "left" => "Flecha Izquierda",
                        "right" => "Flecha Derecha",
                        "tab" => "Tabulador (siguiente elemento)",
                        "shift_tab" => "Shift + Tab (elemento anterior)",
                        "enter" => "Enter (abrir / seleccionar)",
                        other => other,
                    };
                    emit_notch(
                        true,
                        "key",
                        &format!("Navegación con teclado: {klabel}"),
                        "Desplazando el foco de la página".to_string(),
                        "Modo D-Pad / Teclas activo en Parrot Android",
                    );
                    on_action(RemoteAction::KeyNav(key));
                }
            }
            "open_url" => {
                if let Some(u) = v["url"].as_str() {
                    let title = v["title"].as_str().unwrap_or("").trim();
                    let detail = if !title.is_empty() {
                        format!("Abriendo «{title}»")
                    } else {
                        format!("Cargando {u}")
                    };
                    emit_notch(
                        true,
                        "open_url",
                        "Reproduciendo desde el control remoto",
                        detail,
                        "Se seleccionó un resultado en Parrot Android para transmitirlo al PC",
                    );
                    on_action(RemoteAction::OpenUrl(u.to_string()));
                }
            }
            "search" => {
                let q = v["query"].as_str().unwrap_or("").trim().to_string();
                emit_notch(
                    true,
                    "search",
                    &format!("Buscando «{q}»"),
                    "Consultando resultados en YouTube para tu PC".to_string(),
                    "Se envió una búsqueda desde el control remoto de Parrot Android",
                );
                let found = search_youtube_remote(&q);
                if let Ok(mut sh) = shared.lock() {
                    sh.search_results = found.clone();
                }
                on_action(RemoteAction::Search(q));
                write_json(&mut stream, 200, json!({ "ok": true, "results": found }));
                return;
            }
            _ => {
                write_json(&mut stream, 400, json!({ "ok": false, "error": "Comando desconocido" }));
                return;
            }
        }
        write_json(&mut stream, 200, json!({ "ok": true }));
        return;
    }

    write_json(&mut stream, 404, json!({ "ok": false, "error": "Not found" }));
}

fn write_json(stream: &mut TcpStream, status: u16, body: Value) {
    let payload = body.to_string();
    let status_text = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        _ => "Not Found",
    };
    let resp = format!(
        "HTTP/1.1 {status} {status_text}\r\nContent-Type: application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
        payload.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}
