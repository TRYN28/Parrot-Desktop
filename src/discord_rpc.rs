use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_DISCORD_APP_ID: &str = "503557087041683458";
const YOUTUBE_MUSIC_APP_ID: &str = "463151177836658699";
const YOUTUBE_APP_ID: &str = "463097721130188830";

fn resolve_app_id(custom_app_id: &str, platform: &str) -> String {
    let custom = custom_app_id.trim();
    if !custom.is_empty() && custom.chars().all(|c| c.is_ascii_digit()) {
        return custom.to_string();
    }
    match platform {
        "YouTube Music" => YOUTUBE_MUSIC_APP_ID.to_string(),
        "YouTube" => YOUTUBE_APP_ID.to_string(),
        _ => DEFAULT_DISCORD_APP_ID.to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NowPlayingInfo {
    pub url: String,
    pub title: String,
    pub artist: String,
    pub platform: String,
    pub thumbnail: String,
    pub current_time: f64,
    pub duration: f64,
    pub is_playing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListenJoinRequest {
    pub id: String,
    pub from: String,
    pub room: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DiscordListenState {
    pub rpc_enabled: bool,
    pub rpc_connected: bool,
    pub rpc_status: String,
    pub discord_user: String,
    pub discord_avatar: String,
    pub app_id: String,
    pub force_reconnect: bool,
    pub room_code: String,
    pub room_role: String, // "" | "host" | "guest"
    pub room_status: String,
    pub pending_requests: Vec<ListenJoinRequest>,
    pub now_playing: NowPlayingInfo,
}

pub fn detect_media_platform(url: &str) -> String {
    let low = url.to_lowercase();
    if low.contains("music.youtube.com") {
        "YouTube Music".into()
    } else if low.contains("youtube.com") || low.contains("youtu.be") {
        "YouTube".into()
    } else if low.contains("spotify.com") {
        "Spotify".into()
    } else if low.contains("deezer.com") {
        "Deezer".into()
    } else if low.contains("claromusica.com") {
        "Claro Música".into()
    } else if low.contains("clarovideo.com") {
        "Claro Video".into()
    } else if low.contains("soundcloud.com") {
        "SoundCloud".into()
    } else if low.contains("music.apple.com") {
        "Apple Music".into()
    } else if low.contains("tidal.com") {
        "Tidal".into()
    } else if low.contains("twitch.tv") {
        "Twitch".into()
    } else if low.contains("vimeo.com") {
        "Vimeo".into()
    } else {
        "Parrot Browser".into()
    }
}

fn send_ipc_frame(pipe: &mut std::fs::File, opcode: u32, payload: &str) -> std::io::Result<()> {
    let bytes = payload.as_bytes();
    let mut header = [0u8; 8];
    header[0..4].copy_from_slice(&opcode.to_le_bytes());
    header[4..8].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
    pipe.write_all(&header)?;
    pipe.write_all(bytes)?;
    pipe.flush()?;
    Ok(())
}

fn read_ipc_frame(pipe: &mut std::fs::File) -> std::io::Result<String> {
    let mut header = [0u8; 8];
    pipe.read_exact(&mut header)?;
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > 256_000 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"));
    }
    let mut buf = vec![0u8; len];
    pipe.read_exact(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).to_string())
}

fn open_discord_pipe() -> Option<std::fs::File> {
    for i in 0..10 {
        let path = format!(r"\\.\pipe\discord-ipc-{i}");
        if let Ok(f) = OpenOptions::new().read(true).write(true).open(&path) {
            return Some(f);
        }
    }
    None
}

/// Persistent background worker that keeps Discord Desktop Rich Presence synced cleanly via Windows Named Pipes.
pub fn spawn_discord_rpc_worker<F>(shared: Arc<Mutex<DiscordListenState>>, on_change: F)
where
    F: Fn() + Send + 'static,
{
    std::thread::spawn(move || {
        let mut pipe: Option<std::fs::File> = None;
        let mut last_sig = String::new();
        let mut last_app_id = String::new();

        loop {
            std::thread::sleep(Duration::from_secs(2));
            let (snap, reconnect_req) = {
                let mut st = shared.lock().unwrap();
                let req = st.force_reconnect;
                st.force_reconnect = false;
                (st.clone(), req)
            };
            let app_id = resolve_app_id(&snap.app_id, &snap.now_playing.platform);

            if !snap.rpc_enabled {
                if let Some(ref mut p) = pipe {
                    let clear = json!({
                        "cmd": "SET_ACTIVITY",
                        "args": { "pid": std::process::id(), "activity": null },
                        "nonce": "parrot_clear"
                    })
                    .to_string();
                    let _ = send_ipc_frame(p, 1, &clear);
                }
                pipe = None;
                last_sig.clear();
                let changed = {
                    let mut st = shared.lock().unwrap();
                    let c = st.rpc_connected || st.rpc_status != "Desactivado";
                    st.rpc_connected = false;
                    st.rpc_status = "Desactivado".into();
                    c
                };
                if changed {
                    on_change();
                }
                continue;
            }

            if reconnect_req || last_app_id != app_id {
                pipe = None;
                last_app_id = app_id.clone();
                last_sig.clear();
            }

            if pipe.is_none() {
                if let Some(mut f) = open_discord_pipe() {
                    let hs = json!({ "v": 1, "client_id": app_id }).to_string();
                    if send_ipc_frame(&mut f, 0, &hs).is_ok() {
                        if let Ok(resp) = read_ipc_frame(&mut f) {
                            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&resp) {
                                if val["evt"].as_str() == Some("READY") {
                                    let u = &val["data"]["user"];
                                    let uname = u["username"].as_str().unwrap_or("");
                                    let gname = u["global_name"].as_str().unwrap_or(uname);
                                    let uid = u["id"].as_str().unwrap_or("");
                                    let av = u["avatar"].as_str().unwrap_or("");
                                    let user_label = if !gname.is_empty() && !uname.is_empty() && gname != uname {
                                        format!("{gname} (@{uname})")
                                    } else if !uname.is_empty() {
                                        format!("@{uname}")
                                    } else {
                                        "Discord Desktop".to_string()
                                    };
                                    let avatar_url = if !uid.is_empty() && !av.is_empty() {
                                        format!("https://cdn.discordapp.com/avatars/{uid}/{av}.png?size=128")
                                    } else {
                                        String::new()
                                    };
                                    pipe = Some(f);
                                    {
                                        let mut st = shared.lock().unwrap();
                                        st.rpc_connected = true;
                                        st.discord_user = user_label.clone();
                                        st.discord_avatar = avatar_url;
                                        st.rpc_status = format!("Conectado a Discord como {user_label}");
                                    }
                                    on_change();
                                } else {
                                    let msg = val["data"]["message"].as_str().unwrap_or("Error de conexión con Discord");
                                    let mut st = shared.lock().unwrap();
                                    st.rpc_connected = false;
                                    st.rpc_status = format!("Discord rechazó el ID ({msg})");
                                    on_change();
                                    continue;
                                }
                            }
                        }
                    }
                } else {
                    let changed = {
                        let mut st = shared.lock().unwrap();
                        let c = st.rpc_connected || st.rpc_status != "Abre Discord en tu PC para conectar automáticamente";
                        st.rpc_connected = false;
                        st.rpc_status = "Abre Discord en tu PC para conectar automáticamente".into();
                        c
                    };
                    if changed {
                        on_change();
                    }
                    continue;
                }
            }

            let np = &snap.now_playing;
            let sig = format!(
                "{}|{}|{}|{}|{}|{}",
                np.is_playing,
                np.title,
                np.artist,
                np.platform,
                (np.current_time / 5.0).floor() as i64,
                snap.room_code
            );
            if sig == last_sig {
                continue;
            }

            let now_secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let activity = if np.is_playing && !np.title.trim().is_empty() {
                let details: String = np.title.chars().take(120).collect();
                let state_str = if np.artist.trim().is_empty() {
                    format!("en {} · Parrot", np.platform)
                } else {
                    format!("{} · {}", np.artist.chars().take(60).collect::<String>(), np.platform)
                };

                let mut act = json!({
                    "type": 2, // 2 = Listening ("Escuchando...")
                    "details": details,
                    "state": state_str,
                    "instance": true
                });

                if np.duration > 1.0 && np.current_time >= 0.0 {
                    let start_ts = now_secs.saturating_sub(np.current_time as u64);
                    let end_ts = start_ts + (np.duration as u64);
                    act["timestamps"] = json!({ "start": start_ts, "end": end_ts });
                } else {
                    act["timestamps"] = json!({ "start": now_secs });
                }

                if np.thumbnail.starts_with("http://") || np.thumbnail.starts_with("https://") {
                    act["assets"] = json!({
                        "large_image": np.thumbnail,
                        "large_text": format!("{} en Parrot Browser", np.platform)
                    });
                }

                let mut buttons = Vec::new();
                let enc_url = crate::sari_ai::url_encode_component(&np.url);
                if !snap.room_code.is_empty() {
                    let listen_label = format!("Escuchar juntos ({})", snap.room_code);
                    let bridge_url = format!(
                        "https://tryn28.github.io/parrot-browser/?listen={}&url={}",
                        crate::sari_ai::url_encode_component(&snap.room_code),
                        enc_url
                    );
                    buttons.push(json!({ "label": listen_label.chars().take(31).collect::<String>(), "url": bridge_url }));
                } else if np.url.starts_with("http://") || np.url.starts_with("https://") {
                    let bridge_url = format!("https://tryn28.github.io/parrot-browser/?open={enc_url}");
                    buttons.push(json!({ "label": "Escuchar en Parrot", "url": bridge_url }));
                }
                buttons.push(json!({
                    "label": "Descargar Parrot Browser",
                    "url": "https://tryn28.github.io/parrot-browser/#descargas"
                }));
                if !buttons.is_empty() {
                    act["buttons"] = json!(buttons);
                }
                act
            } else {
                serde_json::Value::Null
            };

            let cmd = json!({
                "cmd": "SET_ACTIVITY",
                "args": {
                    "pid": std::process::id(),
                    "activity": activity
                },
                "nonce": format!("parrot_{now_secs}")
            })
            .to_string();

            if let Some(ref mut p) = pipe {
                if send_ipc_frame(p, 1, &cmd).is_ok() {
                    let _ = read_ipc_frame(p);
                    last_sig = sig;
                    let mut st = shared.lock().unwrap();
                    st.rpc_connected = true;
                    st.rpc_status = if np.is_playing && !np.title.is_empty() {
                        format!("Escuchando {} ({})", np.title.chars().take(34).collect::<String>(), np.platform)
                    } else if !st.discord_user.is_empty() {
                        format!("Conectado como {} · En espera de música", st.discord_user)
                    } else {
                        "Conectado a Discord · En espera".into()
                    };
                    drop(st);
                    on_change();
                } else {
                    pipe = None;
                    let mut st = shared.lock().unwrap();
                    st.rpc_connected = false;
                    st.rpc_status = "Reconectando con Discord...".into();
                    drop(st);
                    on_change();
                }
            }
        }
    });
}

/// Generates a short readable Listen Together room code (e.g. PARROT-4821)
pub fn generate_room_code() -> String {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_millis() % 9000) + 1000)
        .unwrap_or(4821);
    format!("PARROT-{n}")
}

/// Broadcasts a JSON message to the cross-platform Listen Together room (works between Windows & Android!)
pub fn publish_room_event(room_code: &str, payload: serde_json::Value) {
    let clean: String = room_code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    if clean.is_empty() {
        return;
    }
    let url = format!("https://ntfy.sh/parrot_listen_{}", clean.to_lowercase());
    let body = payload.to_string();
    std::thread::spawn(move || {
        let _ = ureq::post(&url)
            .set("Content-Type", "text/plain; charset=utf-8")
            .set("User-Agent", "ParrotBrowser/2.15")
            .timeout(Duration::from_secs(6))
            .send_string(&body);
    });
}

/// Subscribes to a Listen Together room via HTTPS SSE and triggers callback on every incoming room JSON event.
pub fn spawn_room_listener<F>(
    room_code: String,
    shared: Arc<Mutex<DiscordListenState>>,
    on_event: F,
) where
    F: Fn(serde_json::Value) + Send + 'static,
{
    let clean: String = room_code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
    if clean.is_empty() {
        return;
    }
    let url = format!("https://ntfy.sh/parrot_listen_{}/sse", clean.to_lowercase());
    std::thread::spawn(move || {
        loop {
            let still_in = { shared.lock().unwrap().room_code.eq_ignore_ascii_case(&room_code) };
            if !still_in {
                break;
            }
            if let Ok(resp) = ureq::get(&url)
                .set("User-Agent", "ParrotBrowser/2.15")
                .timeout(Duration::from_secs(65))
                .call()
            {
                let reader = BufReader::new(resp.into_reader());
                for line in reader.lines().flatten() {
                    let still = { shared.lock().unwrap().room_code.eq_ignore_ascii_case(&room_code) };
                    if !still {
                        return;
                    }
                    if let Some(data) = line.strip_prefix("data:") {
                        if let Ok(outer) = serde_json::from_str::<serde_json::Value>(data.trim()) {
                            if let Some(msg_str) = outer["message"].as_str() {
                                if let Ok(inner) = serde_json::from_str::<serde_json::Value>(msg_str) {
                                    on_event(inner);
                                }
                            }
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}
