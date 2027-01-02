#![windows_subsystem = "windows"]
#![recursion_limit = "512"]

mod adblock_native;
mod browser_import;
mod discord_rpc;
mod extensions;
mod models;
mod music_api;
mod ram_optimizer;
mod remote;
mod sari_ai;
mod sari_voice;
mod shell_html;
mod youtube;

use directories::UserDirs;
use models::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::windows::WindowExtWindows;
use tao::window::{Fullscreen, Icon, Window, WindowBuilder};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Deferral, ICoreWebView2NewWindowRequestedEventArgs,
};
use webview2_com::{
    take_pwstr, ContainsFullScreenElementChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    WindowCloseRequestedEventHandler,
};
use windows::core::PWSTR;
use windows::Win32::System::WinRT::EventRegistrationToken;
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, mouse_event, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, VK_DOWN, VK_LEFT, VK_RETURN,
    VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindow, SetCursorPos, SetWindowPos, GW_CHILD, HWND_BOTTOM, HWND_TOP,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
};
use wry::{Rect, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

static POPUP_REQ_SEQ: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static PENDING_POPUPS: RefCell<HashMap<u64, (ICoreWebView2NewWindowRequestedEventArgs, ICoreWebView2Deferral)>> =
        RefCell::new(HashMap::new());
}

#[derive(Debug)]
enum UserEvent {
    ShellIpc(String),
    TabNav { tab_id: String, url: String, title: String, favicon: String },
    TabMedia { tab_id: String, has_media: bool, is_playing: bool },
    AccountDetected { provider: String, email: String, name: String },
    CaptureLogin { site: String, username: String, password: String },
    CtxAction { tab_id: String, action: String, url: String },
    TranslateBatch { tab_id: String, texts: Vec<String>, tl: String },
    TranslateResult { tab_id: String, translations: Vec<String> },
    TranslateSelection { tab_id: String, text: String, tl: String },
    TranslateSelectionResult { tab_id: String, translated: String },
    YtStreams { url: String, title: String, audio_url: String, video_url: String },
    DownloadProgress(Option<(String, youtube::DownloadProgressInfo)>),
    DownloadCompletedId(String),
    AdBlocked(u64),
    OpenVideoDownload(String),
    InstallStoreExt { ext_id: String, store: String },
    NativeDownloadStarted { url: String, file_name: String, dest: PathBuf },
    NativeDownloadCompleted { url: String, filepath: Option<PathBuf>, success: bool },
    WebDownloadStart { url: String, file_name: String, dest: PathBuf },
    YtFormats(youtube::YouTubeFormatsResult),
    Toast(String),
    UpdateAvailable(AppUpdateInfo),
    UpdateCheckStatus(String),
    UpdateProgress(Option<(u32, String)>),
    SariReplyReady(Result<sari_ai::SariReply, String>, Option<String>),
    SariDictationReady(String),
    SariVoiceCallUtterance {
        text: String,
        include_page: bool,
        study_mode: bool,
        camera_img: Option<String>,
    },
    SariWorkProgress(String, Vec<sari_ai::SariWorkStep>, u32),
    SariTtsReady(Option<String>),
    SariAttachProgress(String),
    SariAttachmentsAdded(Vec<sari_ai::SariAttachment>),
    ToggleFullscreen,
    WebFullscreenChanged(bool),
    ToggleBgAudio,
    TogglePip,
    TabMediaMeta {
        tab_id: String,
        url: String,
        title: String,
        artist: String,
        thumbnail: String,
        current_time: f64,
        duration: f64,
        is_playing: bool,
        is_muted: bool,
        volume: f64,
    },
    RemoteCmd(remote::RemoteAction),
    ExternalOpenUrl(String),
    PopupWindowRequested {
        req_id: u64,
        parent_tab_id: String,
        url: String,
    },
    OpenLinkInParrotTab {
        parent_tab_id: String,
        url: String,
    },
    VerifyPopupLoaded {
        tab_id: String,
        fallback_url: String,
    },
    TabWindowCloseRequested(String),
    ListenTogetherSync {
        url: String,
        current_time: f64,
        is_playing: bool,
    },
    OmniboxSuggestionsReady {
        query: String,
        items: Vec<String>,
    },
    TabScroll {
        tab_id: String,
        scroll_y: f64,
    },
    TabLoading {
        tab_id: String,
        is_loading: bool,
    },
    MemoryTick,
    SyncUi,
}

fn url_decode_simple(s: &str) -> String {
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

struct AppPaths {
    extensions_dir: PathBuf,
    downloads_dir: PathBuf,
    state_file: PathBuf,
}

impl AppPaths {
    fn new() -> Self {
        let base = directories::ProjectDirs::from("com", "parrot", "ParrotBrowser")
            .map(|p| p.data_local_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from("parrot_data"));
        let extensions_dir = base.join("extensions");
        let downloads_dir = UserDirs::new()
            .and_then(|u| u.download_dir().map(|d| d.join("AdDock")))
            .unwrap_or_else(|| base.join("downloads"));
        let _ = fs::create_dir_all(&base);
        let _ = fs::create_dir_all(&extensions_dir);
        let _ = fs::create_dir_all(&downloads_dir);
        Self {
            state_file: base.join("state.json"),
            extensions_dir,
            downloads_dir,
        }
    }
}

struct RuntimeState {
    persisted: PersistedState,
    tabs: Vec<BrowserTab>,
    closed_tabs: Vec<BrowserTab>,
    active_tab_id: String,
    overlay: String,
    menu_open: bool,
    top_h: f64,
    has_active_media: bool,
    is_media_playing: bool,
    is_default_browser: bool,
    available_update: Option<AppUpdateInfo>,
    update_check_status: String,
    update_progress: Option<(u32, String)>,
    detected_browsers: Vec<browser_import::DetectedBrowserProfile>,
    sari_messages: Vec<sari_ai::SariMessage>,
    sari_attachments: Vec<sari_ai::SariAttachment>,
    sari_loading: bool,
    sari_status: String,
    sari_live_steps: Vec<sari_ai::SariWorkStep>,
    sari_eta_secs: u32,
    sari_work_started_ms: u64,
    sari_persona: String,
    discord_state: Arc<Mutex<discord_rpc::DiscordListenState>>,
    pending_cred_prompt: Option<PendingCredentialPrompt>,
    external_app_prompt: Option<ExternalAppPrompt>,
    dismissed_app_hosts: Vec<String>,
    protocol_cache: HashMap<String, bool>,
    split_tab_id: Option<String>,
    is_maximized: bool,
    is_fullscreen: bool,
    status_message: Option<String>,
    download_progress: Option<(String, youtube::DownloadProgressInfo)>,
    download_paused: Arc<AtomicBool>,
    download_cancelled: Arc<AtomicBool>,
    native_dl_done: Arc<AtomicBool>,
    native_dl_dest: Option<(String, PathBuf)>,
    captured_yt_streams: HashMap<String, (String, String, String)>,
    tab_scroll_y: HashMap<String, f64>,
    tab_last_active_ms: HashMap<String, u64>,
    dl_size_cache: HashMap<String, u64>,
    ram_usage_mb: f64,
}

fn is_windows_protocol_installed(scheme: &str, cache: &mut HashMap<String, bool>) -> bool {
    if let Some(&v) = cache.get(scheme) {
        return v;
    }
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    let check_key = |key: &str| -> bool {
        let mut cmd = Command::new("reg");
        cmd.args(["query", key]);
        #[cfg(windows)]
        cmd.creation_flags(0x08000000);
        cmd.output().map(|o| o.status.success()).unwrap_or(false)
    };
    let installed = check_key(&format!("HKCR\\{scheme}"))
        || check_key(&format!("HKCU\\Software\\Classes\\{scheme}"));
    cache.insert(scheme.to_string(), installed);
    installed
}

fn check_windows_app_for_url(
    url: &str,
    cache: &mut HashMap<String, bool>,
) -> Option<(String, String, String, bool)> {
    // Returns (app_name, deep_link, host, auto_open)
    let low = url.to_lowercase();
    if !low.starts_with("http://") && !low.starts_with("https://") {
        return None;
    }
    let after = url.split("://").nth(1)?;
    let host = after.split('/').next()?.split('?').next()?.to_lowercase();
    let path = after.split_once('/').map(|(_, p)| format!("/{p}")).unwrap_or_default();
    let path_low = path.to_lowercase();

    // 1. Microsoft Store auto-open (except account/settings/orders)
    if host == "apps.microsoft.com" || host == "www.microsoft.com" && path_low.contains("/store/apps/") {
        let excluded = ["/account", "/settings", "/profile", "/orders", "/payment"];
        if !excluded.iter().any(|ex| path_low.contains(ex)) {
            if is_windows_protocol_installed("ms-windows-store", cache) {
                let prod_id = path.split('/').filter(|s| s.len() == 12 && s.chars().all(|c| c.is_ascii_alphanumeric())).last();
                let deep = if let Some(pid) = prod_id {
                    format!("ms-windows-store://pdp/?ProductId={pid}")
                } else {
                    "ms-windows-store://home".to_string()
                };
                return Some(("Microsoft Store".into(), deep, host, true));
            }
        }
        return None;
    }

    // 2. Installed Windows desktop apps -> prompt user
    let mapping: Option<(&str, &str, String)> = if host == "open.spotify.com" {
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let deep = if parts.len() >= 2 {
            format!("spotify:{}:{}", parts[0], parts[1].split('?').next().unwrap_or(""))
        } else {
            "spotify:".into()
        };
        Some(("Spotify", "spotify", deep))
    } else if (host == "discord.com" && (path_low.starts_with("/channels/") || path_low.starts_with("/invite/"))) || host == "discord.gg" {
        Some(("Discord", "discord", url.replace("https://", "discord://")))
    } else if host == "wa.me" || host == "api.whatsapp.com" || host == "chat.whatsapp.com" {
        Some(("WhatsApp", "whatsapp", format!("whatsapp://send?text={}", url)))
    } else if host == "t.me" || host == "telegram.me" {
        let handle = path.trim_start_matches('/').split('/').next().unwrap_or("");
        Some(("Telegram", "tg", format!("tg://resolve?domain={handle}")))
    } else if host == "store.steampowered.com" && path_low.starts_with("/app/") {
        Some(("Steam", "steam", format!("steam://openurl/{url}")))
    } else if host.ends_with("zoom.us") && path_low.contains("/j/") {
        Some(("Zoom", "zoommtg", url.replace("https://", "zoommtg://")))
    } else if host == "teams.microsoft.com" && path_low.starts_with("/l/") {
        Some(("Microsoft Teams", "msteams", url.replace("https://", "msteams://")))
    } else if host == "app.slack.com" {
        Some(("Slack", "slack", "slack://open".into()))
    } else if host == "www.notion.so" || host == "notion.so" {
        Some(("Notion", "notion", url.replace("https://", "notion://")))
    } else if (host == "www.figma.com" || host == "figma.com") && (path_low.starts_with("/file/") || path_low.starts_with("/design/")) {
        Some(("Figma", "figma", url.replace("https://", "figma://")))
    } else if host == "www.roblox.com" && path_low.starts_with("/games/") {
        Some(("Roblox", "roblox", "roblox://".into()))
    } else if host == "store.epicgames.com" {
        Some(("Epic Games", "com.epicgames.launcher", "com.epicgames.launcher://store".into()))
    } else if host == "vscode.dev" {
        Some(("Visual Studio Code", "vscode", "vscode://".into()))
    } else {
        None
    };

    if let Some((app_name, scheme, deep)) = mapping {
        if is_windows_protocol_installed(scheme, cache) {
            return Some((app_name.into(), deep, host, false));
        }
    }
    None
}

fn load_persisted(path: &PathBuf) -> PersistedState {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_persisted(path: &PathBuf, state: &PersistedState) {
    if let Ok(json) = serde_json::to_string_pretty(state) {
        let _ = fs::write(path, json);
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((triple >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(triple & 0x3F) as usize] as char } else { '=' });
    }
    out
}

fn load_window_icon() -> Option<Icon> {
    let bytes = include_bytes!("../assets/parrot_logo.png");
    let img = image::load_from_memory(bytes).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).ok()
}

fn resolve_input(raw: &str, engine: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return search_home(engine).to_string();
    }
    let low = trimmed.to_lowercase();
    if low == "parrot://youtube" || low == "parrot://yt" {
        return format!("http://127.0.0.1:{}/player?mode=youtube", music_api::MUSIC_SERVER_PORT);
    }
    if low == "parrot://ytmusic" || low == "parrot://youtubemusic" {
        return format!("http://127.0.0.1:{}/player?mode=ytmusic", music_api::MUSIC_SERVER_PORT);
    }
    if low == "parrot://spotify" {
        return format!("http://127.0.0.1:{}/player?mode=spotify", music_api::MUSIC_SERVER_PORT);
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") || trimmed.starts_with("about:") {
        return trimmed.to_string();
    }
    if !trimmed.contains(' ') && trimmed.contains('.') {
        return format!("https://{trimmed}");
    }
    let encoded: String = trimmed
        .chars()
        .map(|c| match c {
            ' ' => "+".to_string(),
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' | '.' => c.to_string(),
            _ => format!("%{:02X}", c as u32),
        })
        .collect();
    match engine {
        "bing" => format!("https://www.bing.com/search?q={encoded}"),
        "duckduckgo" => format!("https://duckduckgo.com/?q={encoded}"),
        "brave" => format!("https://search.brave.com/search?q={encoded}"),
        "startpage" => format!("https://www.startpage.com/sp/search?query={encoded}"),
        _ => format!("https://www.google.com/search?q={encoded}"),
    }
}

fn search_home(engine: &str) -> &'static str {
    match engine {
        "bing" => "https://www.bing.com",
        "duckduckgo" => "https://duckduckgo.com",
        "brave" => "https://search.brave.com",
        "startpage" => "https://www.startpage.com",
        _ => "https://www.google.com",
    }
}

fn ua_string(profile: &str, url: &str, force_desktop: bool) -> &'static str {
    let lower = url.to_lowercase();
    if lower.contains("microsoftedge.microsoft.com") {
        return "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
    }
    if lower.contains("chromewebstore.google.com") || lower.contains("chrome.google.com/webstore") || force_desktop {
        return "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
    }
    match profile {
        "edge_desktop" => "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0",
        "chrome_mobile" => "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36",
        "edge_mobile" => "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36 EdgA/131.0.0.0",
        _ => "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
    }
}

fn is_media_site(url: &str) -> bool {
    let l = url.to_lowercase();
    l.contains("youtube.com") || l.contains("youtu.be") || l.contains("spotify.com") || l.contains("deezer.com") || l.contains("twitch.tv") || l.contains("soundcloud.com")
}

fn is_yt_watch(url: &str) -> bool {
    youtube::is_supported_media_url(url)
}

fn check_windows_default_browser() -> bool {
    let out = Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
            "/v",
            "ProgId",
        ])
        .output();
    match out {
        Ok(o) => String::from_utf8_lossy(&o.stdout).contains("ParrotHTML"),
        Err(_) => false,
    }
}

unsafe fn is_oauth_or_dialog_popup(
    uri: &str,
    args: &ICoreWebView2NewWindowRequestedEventArgs,
) -> bool {
    let trimmed = uri.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("about:blank") {
        return true;
    }
    let low = trimmed.to_lowercase();
    let oauth_markers = [
        "accounts.google.com/o/oauth2",
        "accounts.google.com/gsi/",
        "accounts.google.com/signin/oauth",
        "login.microsoftonline.com",
        "login.live.com/oauth",
        "discord.com/oauth2",
        "discord.com/api/oauth2",
        "appleid.apple.com/auth",
        "facebook.com/dialog/oauth",
        "github.com/login/oauth",
        "api.twitter.com/oauth",
        "x.com/i/oauth2",
        "paypal.com/checkoutnow",
        "/oauth2/authorize",
        "/oauth/authorize",
        "response_type=code",
        "response_type=token",
    ];
    if oauth_markers.iter().any(|m| low.contains(m)) {
        return true;
    }
    // Check if JS explicitly requested a sized popup dialog without browser toolbar
    if let Ok(wf) = args.WindowFeatures() {
        let mut has_size = windows::Win32::Foundation::BOOL(0);
        let mut show_tb = windows::Win32::Foundation::BOOL(1);
        let _ = wf.HasSize(&mut has_size);
        let _ = wf.ShouldDisplayToolbar(&mut show_tb);
        if has_size.as_bool() && !show_tb.as_bool() {
            return true;
        }
    }
    false
}

fn create_tab_webview(
    window: &Window,
    tab: &BrowserTab,
    ua: &str,
    paths: &AppPaths,
    proxy: EventLoopProxy<UserEvent>,
    bounds: Rect,
) -> Option<WebView> {
    create_tab_webview_ext(window, tab, ua, paths, proxy, bounds, false, 0.0)
}

fn create_tab_webview_with_scroll(
    window: &Window,
    tab: &BrowserTab,
    ua: &str,
    paths: &AppPaths,
    proxy: EventLoopProxy<UserEvent>,
    bounds: Rect,
    restore_scroll_y: f64,
) -> Option<WebView> {
    create_tab_webview_ext(window, tab, ua, paths, proxy, bounds, false, restore_scroll_y)
}

fn create_tab_webview_ext(
    window: &Window,
    tab: &BrowserTab,
    ua: &str,
    paths: &AppPaths,
    proxy: EventLoopProxy<UserEvent>,
    bounds: Rect,
    skip_initial_url: bool,
    restore_scroll_y: f64,
) -> Option<WebView> {
    let tab_id = tab.id.clone();
    let tab_id_nav = tab.id.clone();
    let tab_id_ipc = tab.id.clone();
    let proxy_nav = proxy.clone();
    let proxy_ipc = proxy.clone();
    let proxy_dl = proxy.clone();
    let ext_script = extensions::build_content_script_bundle(&paths.extensions_dir, &tab.url);
    let native_ab_script = adblock_native::build_native_adblock_js(&load_persisted(&paths.state_file), &tab.url);
    let streaming_ram_script = ram_optimizer::STREAMING_RAM_OPTIMIZER_JS;
    let saved_y = if restore_scroll_y.is_finite() && restore_scroll_y > 1.0 { restore_scroll_y } else { 0.0 };
    let init_js = format!(
        r#"
        (function(){{
          try {{
            var IS_TOP_FRAME = (window === window.top);
            // Native Multi-Platform Video/Music/Web AdBlocker + Live YouTube Stream Capturer
            (function(){{
              var AD_RE = /doubleclick\.net|googlesyndication\.com|googleadservices\.com|adservice\.google|pagead2\.googlesyndication|spclient\.wg\.spotify\.com\/ads|adeventtracker\.spotify\.com|audio-ak-spotify-com.*\/ad|gql\.twitch\.tv.*Ad|usher\.ttvnw\.net.*stitched-ad|imasdk\.googleapis\.com|adnxs\.com|taboola\.com|outbrain\.com|criteo\.com|pubmatic\.com|rubiconproject\.com|openx\.net|amazon-adsystem\.com|popads\.net|popcash\.net|exoclick\.com|propellerads\.com|adsterra\.com|scorecardresearch\.com|quantserve\.com|mgid\.com|revcontent\.com/i;
              var capAudio = '', capVideo = '', capHref = '';
              function cleanStreamUrl(u){{
                return u.replace(/&range=[^&]+/g, '').replace(/\?range=[^&]+&?/, '?');
              }}
              function maybeCaptureStream(u){{
                if (!IS_TOP_FRAME || !u || typeof u !== 'string' || u.indexOf('googlevideo.com/videoplayback') < 0) return;
                if (location.href !== capHref) {{ capHref = location.href; capAudio = ''; capVideo = ''; }}
                var cu = cleanStreamUrl(u);
                var changed = false;
                if ((cu.indexOf('mime=audio') >= 0 || cu.indexOf('mime%3Daudio') >= 0) && cu !== capAudio) {{
                  capAudio = cu; changed = true;
                }} else if ((cu.indexOf('mime=video') >= 0 || cu.indexOf('mime%3Dvideo') >= 0) && cu !== capVideo) {{
                  capVideo = cu; changed = true;
                }}
                if (changed && window.ipc) {{
                  window.ipc.postMessage(JSON.stringify({{
                    type: 'yt_streams',
                    url: location.href,
                    title: document.title || 'YouTube',
                    audio_url: capAudio,
                    video_url: capVideo
                  }}));
                }}
              }}
              var origFetch = window.fetch;
              if (origFetch) {{
                window.fetch = function(input, init){{
                  var u = typeof input === 'string' ? input : (input && input.url ? input.url : '');
                  if (u && AD_RE.test(u)) {{
                    return Promise.resolve(new Response('', {{ status: 204, statusText: 'No Content' }}));
                  }}
                  maybeCaptureStream(u);
                  return origFetch.apply(this, arguments);
                }};
              }}
              var origXhrOpen = XMLHttpRequest.prototype.open;
              XMLHttpRequest.prototype.open = function(method, url){{
                if (typeof url === 'string') {{
                  if (AD_RE.test(url)) url = 'about:blank';
                  else maybeCaptureStream(url);
                }}
                return origXhrOpen.apply(this, [method, url].concat(Array.prototype.slice.call(arguments, 2)));
              }};
              if (navigator.sendBeacon) {{
                var origBeacon = navigator.sendBeacon.bind(navigator);
                navigator.sendBeacon = function(url, data){{
                  if (typeof url === 'string' && AD_RE.test(url)) return true;
                  return origBeacon(url, data);
                }};
              }}
              var origWinOpen = window.open;
              window.open = function(url){{
                if (typeof url === 'string' && AD_RE.test(url)) return null;
                return origWinOpen ? origWinOpen.apply(window, arguments) : null;
              }};
              if (!IS_TOP_FRAME) return;
              var h0 = (location.hostname || '').toLowerCase();
              if (h0.includes('youtube.com')) {{
                function scanPerfStreams(){{
                  if (document.hidden) return;
                  try {{
                    if (!performance || !performance.getEntriesByType) return;
                    var entries = performance.getEntriesByType('resource');
                    for (var i = Math.max(0, entries.length - 25); i < entries.length; i++) {{
                      var u = entries[i] && entries[i].name;
                      if (u && u.indexOf('googlevideo.com/videoplayback') >= 0) maybeCaptureStream(u);
                    }}
                  }} catch(_){{}}
                }}
                setInterval(scanPerfStreams, 3200);
              }}
              if (h0.includes('twitch.tv') || h0.includes('dailymotion.com') || h0.includes('soundcloud.com') || h0.includes('deezer.com')) {{
                setInterval(function(){{
                  if (document.hidden) return;
                  try {{
                    document.querySelectorAll('[class*="ad-banner"],[class*="adBanner"],[id*="ad-slot"],[data-a-target="video-ad-label"]').forEach(function(el){{ el.style.display='none'; }});
                  }} catch(_){{}}
                }}, 1200);
              }}
              document.addEventListener('keydown', function(e){{
                try {{
                  if (e.code !== 'Space' && e.key !== ' ') return;
                  var t = e.target;
                  if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable)) return;
                  if (location.hostname.toLowerCase().includes('youtube.com') && location.pathname.indexOf('/shorts') === 0) {{
                    var v = document.querySelector('ytd-reel-video-renderer[is-active] video, #shorts-player video');
                    if (!v) {{
                      var vids = Array.from(document.querySelectorAll('video'));
                      v = vids.find(function(x){{ var r = x.getBoundingClientRect(); return r.height > 100 && r.top < window.innerHeight && r.bottom > 0; }}) || vids[0];
                    }}
                    if (v) {{
                      e.preventDefault();
                      e.stopPropagation();
                      e.stopImmediatePropagation();
                      if (v.paused) v.play(); else v.pause();
                    }}
                  }}
                }} catch(_){{}}
              }}, true);
            }})();

            // Subframes NEVER mount UI menus, ShadowDOM bars, or background DOM pollers (eliminates iframe RAM bloat!)
            if (!IS_TOP_FRAME) return;

            // Restore exact scroll position when waking a hibernated tab + track scroll changes passively
            (function(){{
              var targetY = {saved_y};
              if (targetY > 1) {{
                var applyScroll = function(){{ try {{ window.scrollTo(0, targetY); }} catch(_){{}} }};
                window.addEventListener('DOMContentLoaded', function(){{ setTimeout(applyScroll, 60); setTimeout(applyScroll, 380); }}, {{ once: true }});
                window.addEventListener('load', function(){{ setTimeout(applyScroll, 80); }}, {{ once: true }});
              }}
              var scTimer = null;
              window.addEventListener('scroll', function(){{
                if (scTimer) return;
                scTimer = setTimeout(function(){{
                  scTimer = null;
                  if (window.ipc) {{
                    window.ipc.postMessage(JSON.stringify({{ type: 'scroll_pos', y: Math.round(window.scrollY || 0) }}));
                  }}
                }}, 850);
              }}, {{ passive: true }});
            }})();

            // In-Page Google Translate (immune to CSP & proxy blocks)
            window.__parrotOrigNodes = [];
            window.__parrotStartTranslate = function(tl){{
              try {{
                if (!document.body) return;
                window.__parrotOrigNodes = [];
                var texts = [];
                var walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT, null);
                var n;
                while ((n = walker.nextNode())) {{
                  var p = n.parentElement;
                  if (!p) continue;
                  var tag = p.tagName;
                  if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT' || tag === 'CODE' || tag === 'PRE' || tag === 'TEXTAREA' || tag === 'INPUT') continue;
                  if (p.closest && p.closest('#__parrot_tr_pill,#__parrot_ctx_menu')) continue;
                  var t = (n.nodeValue || '').trim();
                  if (t.length < 2 || /^[\d\s.,:%+\-/$€]+$/.test(t)) continue;
                  window.__parrotOrigNodes.push({{ node: n, orig: n.nodeValue }});
                  texts.push(t);
                  if (texts.length >= 220) break;
                }}
                if (texts.length && window.ipc) {{
                  window.ipc.postMessage(JSON.stringify({{ type: 'translate_batch', texts: texts, tl: tl || 'es' }}));
                }}
              }} catch(_){{}}
            }};
            window.__parrotApplyTranslations = function(arr){{
              try {{
                if (!Array.isArray(arr) || !window.__parrotOrigNodes) return;
                for (var i = 0; i < window.__parrotOrigNodes.length && i < arr.length; i++) {{
                  if (arr[i]) window.__parrotOrigNodes[i].node.nodeValue = arr[i];
                }}
                var old = document.getElementById('__parrot_tr_pill');
                if (old) old.remove();
                var pill = document.createElement('div');
                pill.id = '__parrot_tr_pill';
                pill.style.cssText = 'position:fixed;top:14px;right:14px;z-index:2147483647;background:#ffffff;color:#1f2328;padding:8px 14px;border-radius:999px;box-shadow:0 8px 24px rgba(0,0,0,.18);font-family:-apple-system,Segoe UI,Roboto,sans-serif;font-size:12.5px;display:flex;align-items:center;gap:10px;';
                pill.innerHTML = '<span>Traducido al Español</span><button type="button" style="border:none;background:#EDEBE7;color:#1f2328;padding:4px 10px;border-radius:999px;cursor:pointer;font-size:12px;font-weight:600;">Original</button>';
                pill.querySelector('button').onclick = function(){{
                  window.__parrotOrigNodes.forEach(function(item){{ item.node.nodeValue = item.orig; }});
                  pill.remove();
                }};
                document.documentElement.appendChild(pill);
              }} catch(_){{}}
            }};

            if (location.hostname.includes('chromewebstore.google.com') || location.hostname.includes('microsoftedge.microsoft.com')) {{
              Object.defineProperty(navigator, 'platform', {{ get: () => 'Win32', configurable: true }});
              Object.defineProperty(navigator, 'maxTouchPoints', {{ get: () => 0, configurable: true }});
            }}
            window.addEventListener('DOMContentLoaded', function(){{
              var ic = document.querySelector('link[rel~="icon"], link[rel="shortcut icon"]');
              var fav = (ic && ic.href) ? ic.href : (location.origin && location.origin.startsWith('http') ? location.origin + '/favicon.ico' : '');
              if (window.ipc) window.ipc.postMessage(JSON.stringify({{ type: 'nav', url: location.href, title: document.title || location.href, favicon: fav }}));
            }});

            // Chrome-like Autofill & Password Capture
            window.__parrotCreds = [];
            window.__parrotSetCreds = function(list){{ window.__parrotCreds = Array.isArray(list) ? list : []; }};
            function setNativeVal(el, val){{
              try {{
                var desc = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value');
                if (desc && desc.set) desc.set.call(el, val);
                else el.value = val;
                el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                el.dispatchEvent(new Event('change', {{ bubbles: true }}));
              }} catch(_){{ el.value = val; }}
            }}
            var afBox = null;
            function hideAf(){{ if (afBox) {{ afBox.remove(); afBox = null; }} }}
            function showAf(target){{
              hideAf();
              if (!window.__parrotCreds || !window.__parrotCreds.length || !target) return;
              var r = target.getBoundingClientRect();
              afBox = document.createElement('div');
              afBox.style.cssText = 'position:fixed;z-index:2147483647;left:'+Math.max(8,r.left)+'px;top:'+(r.bottom+4)+'px;min-width:'+Math.max(220,r.width)+'px;background:#ffffff;color:#232524;border-radius:14px;box-shadow:0 12px 30px rgba(0,0,0,.22);padding:6px;font-family:-apple-system,Segoe UI,Roboto,sans-serif;font-size:13px;';
              window.__parrotCreds.forEach(function(c){{
                var row = document.createElement('button');
                row.type = 'button';
                row.style.cssText = 'display:flex;align-items:center;justify-content:space-between;width:100%;border:none;background:transparent;padding:8px 10px;border-radius:10px;cursor:pointer;text-align:left;color:#232524;';
                row.onmouseenter = function(){{ row.style.background='#EDEBE7'; }};
                row.onmouseleave = function(){{ row.style.background='transparent'; }};
                row.innerHTML = '<span style="font-weight:600;">'+String(c.username||'').replace(/</g,'&lt;')+'</span><span style="opacity:.6;font-size:11px;">Autocompletar</span>';
                row.onmousedown = function(ev){{
                  ev.preventDefault();
                  var form = target.form || target.closest('form') || document;
                  var uEl = form.querySelector('input[type="email"],input[name*="user" i],input[name*="email" i],input[name*="login" i],input[autocomplete="username"],input[type="text"]');
                  var pEl = form.querySelector('input[type="password"]');
                  if (uEl && c.username) setNativeVal(uEl, c.username);
                  if (pEl && c.password) setNativeVal(pEl, c.password);
                  if (!uEl && !pEl) setNativeVal(target, c.username || c.password || '');
                  hideAf();
                }};
                afBox.appendChild(row);
              }});
              document.documentElement.appendChild(afBox);
            }}
            document.addEventListener('focusin', function(e){{
              var t = e.target;
              if (!t || t.tagName !== 'INPUT') return;
              var tp = (t.type || '').toLowerCase();
              var nm = ((t.name || '') + ' ' + (t.autocomplete || '')).toLowerCase();
              if (tp === 'password' || tp === 'email' || nm.indexOf('user') >= 0 || nm.indexOf('login') >= 0 || nm.indexOf('email') >= 0) {{
                showAf(t);
              }}
            }}, true);
            document.addEventListener('focusout', function(){{ setTimeout(hideAf, 180); }}, true);

            function tryCaptureForm(root){{
              try {{
                var scope = root || document;
                var pEl = scope.querySelector('input[type="password"]');
                if (!pEl || !pEl.value) return;
                var uEl = scope.querySelector('input[type="email"],input[name*="user" i],input[name*="email" i],input[name*="login" i],input[autocomplete="username"],input[type="text"]');
                var u = (uEl && uEl.value ? uEl.value.trim() : '') || window.__parrotLastTypedEmail || '';
                if (u && pEl.value && window.ipc) {{
                  window.ipc.postMessage(JSON.stringify({{ type: 'capture_login', site: location.hostname, username: u, password: pEl.value }}));
                }}
              }} catch(_){{}}
            }}
            document.addEventListener('submit', function(e){{ tryCaptureForm(e.target); }}, true);
            document.addEventListener('input', function(e){{
              var t = e.target;
              if (t && t.tagName === 'INPUT' && ((t.type||'').toLowerCase() === 'email' || (t.name||'').match(/identifier|loginfmt|email/i))) {{
                if (t.value && t.value.indexOf('@') > 0) window.__parrotLastTypedEmail = t.value.trim();
              }}
            }}, true);

            // Automatic Google & Microsoft Account Recognition
            function reportDetectedAccount(provider, email, name){{
              if (!email || email.indexOf('@') < 1) return;
              var key = provider + ':' + email.toLowerCase();
              if (window.__parrotDetectedKey === key) return;
              window.__parrotDetectedKey = key;
              if (window.ipc) window.ipc.postMessage(JSON.stringify({{ type: 'account_detected', provider: provider, email: email.trim(), name: (name || '').trim() }}));
            }}
            function scanProviderAccounts(){{
              try {{
                var h = location.hostname.toLowerCase();
                if (h.includes('youtube.com') || h.includes('spotify.com')) {{
                  var svc = h.includes('music.youtube.com') ? 'ytmusic' : h.includes('spotify.com') ? 'spotify' : 'youtube';
                  var pName = '';
                  if (svc === 'spotify') {{
                    var spBtn = document.querySelector('[data-testid="user-widget-link"], [data-testid="user-widget-avatar"]');
                    pName = (spBtn && (spBtn.getAttribute('aria-label') || spBtn.getAttribute('title') || spBtn.innerText)) || '';
                  }} else {{
                    var ytAva = document.querySelector('#avatar-btn, button#avatar-btn, ytmusic-settings-button img, #img.yt-img-shadow');
                    if (ytAva) {{
                      var alt = ytAva.getAttribute('alt') || ytAva.getAttribute('aria-label') || '';
                      pName = alt.replace(/Imagen del avatar|Avatar image|Account menu|Menú de cuenta/gi, '').trim() || 'Cuenta YouTube';
                    }}
                  }}
                  if (pName && window.__parrotMusicAccSent !== (svc + ':' + pName)) {{
                    window.__parrotMusicAccSent = svc + ':' + pName;
                    fetch('http://127.0.0.1:47825/api/account_sync', {{
                      method: 'POST',
                      headers: {{ 'Content-Type': 'application/json' }},
                      body: JSON.stringify({{ connected: true, service: svc, name: pName }})
                    }}).catch(function(){{}});
                  }}
                }}
                if (h.includes('google.com') || h.includes('youtube.com')) {{
                  var gInput = document.querySelector('#identifierId, input[name="identifier"], input[type="email"]');
                  if (gInput && gInput.value && gInput.value.indexOf('@') > 0 && h.includes('accounts.google')) {{
                    reportDetectedAccount('google', gInput.value, '');
                  }}
                  var gEls = document.querySelectorAll('[data-email], a[aria-label*="@"], button[aria-label*="@"]');
                  for (var i=0; i<gEls.length; i++) {{
                    var el = gEls[i];
                    var em = el.getAttribute('data-email') || '';
                    var lbl = el.getAttribute('aria-label') || '';
                    var m = (em || lbl).match(/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{{2,}}/);
                    if (m) {{
                      var nm = lbl.replace(m[0], '').replace(/Cuenta de Google:?|Google Account:?|[()]/gi, '').trim();
                      reportDetectedAccount('google', m[0], nm);
                      break;
                    }}
                  }}
                }} else if (h.includes('live.com') || h.includes('microsoft.com') || h.includes('bing.com')) {{
                  var mInput = document.querySelector('#i0116, input[name="loginfmt"], input[type="email"]');
                  if (mInput && mInput.value && mInput.value.indexOf('@') > 0 && (h.includes('login.live') || h.includes('microsoft'))) {{
                    reportDetectedAccount('microsoft', mInput.value, '');
                  }}
                  var msSec = document.querySelector('#mectrl_currentAccount_secondary, #O365_MainLink_Me, [data-testid="mectrl_currentAccount_secondary"]');
                  var msPri = document.querySelector('#mectrl_currentAccount_primary');
                  var txt = ((msSec && msSec.textContent) || '') + ' ' + (document.body ? document.body.innerText.slice(0, 1200) : '');
                  var mm = msSec && (msSec.textContent || '').match(/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{{2,}}/);
                  if (mm) {{
                    reportDetectedAccount('microsoft', mm[0], msPri ? msPri.textContent : '');
                  }}
                }}
              }} catch(_){{}}
            }}
            var hostAcc = (location.hostname || '').toLowerCase();
            if (hostAcc.includes('google.com') || hostAcc.includes('youtube.com') || hostAcc.includes('spotify.com') || hostAcc.includes('live.com') || hostAcc.includes('microsoft.com') || hostAcc.includes('bing.com')) {{
              setInterval(function(){{ if (!document.hidden && !window.__parrotDetectedKey) scanProviderAccounts(); }}, 2600);
              setTimeout(scanProviderAccounts, 900);
            }}
            setInterval(function(){{
              var els = document.querySelectorAll('video,audio');
              if (els.length === 0) {{
                if (window.__parrotLastHadMedia) {{
                  window.__parrotLastHadMedia = false;
                  if (window.ipc) window.ipc.postMessage(JSON.stringify({{ type: 'tick', url: location.href, title: document.title || location.href, hasMedia: false, isPlaying: false }}));
                }}
                return;
              }}
              window.__parrotLastHadMedia = true;
              var arr = Array.from(els);
              var playing = arr.some(function(m){{ return !m.paused && !m.ended && m.currentTime > 0; }});
              if (document.hidden && !playing && window.__parrotLastPlaying === false) return;
              window.__parrotLastPlaying = playing;
              var sig = playing + ':' + location.href;
              if (sig !== window.__parrotLastSig && window.ipc) {{
                window.__parrotLastSig = sig;
                window.ipc.postMessage(JSON.stringify({{ type: 'tick', url: location.href, title: document.title || location.href, hasMedia: playing, isPlaying: playing }}));
              }}
              if (window.ipc && (playing || !document.hidden)) {{
                var m = arr.find(function(x){{ return !x.paused && !x.ended; }}) || arr[0];
                var ms = (navigator.mediaSession && navigator.mediaSession.metadata) ? navigator.mediaSession.metadata : null;
                var mTitle = (ms && ms.title) || (document.title || '').replace(/\s*-\s*YouTube(\s+Music)?$/i, '').trim() || location.hostname;
                var mArtist = (ms && ms.artist) || '';
                if (!mArtist) {{
                  var ch = document.querySelector('ytd-channel-name a, #channel-name a, .byline');
                  if (ch) mArtist = (ch.textContent || '').trim();
                }}
                var mThumb = '';
                if (ms && ms.artwork && ms.artwork.length) {{
                  mThumb = ms.artwork[ms.artwork.length - 1].src || '';
                }}
                if (!mThumb) {{
                  var vm = location.href.match(/[?&]v=([A-Za-z0-9_-]{{11}})/) || location.href.match(/\/shorts\/([A-Za-z0-9_-]{{11}})/);
                  if (vm) mThumb = 'https://i.ytimg.com/vi/' + vm[1] + '/hqdefault.jpg';
                }}
                var ct = isFinite(m.currentTime) ? m.currentTime : 0;
                var dur = isFinite(m.duration) ? m.duration : 0;
                var metaSig = mTitle + '|' + Math.floor(ct) + '|' + Math.floor(dur) + '|' + (!m.paused) + '|' + m.muted;
                if (metaSig !== window.__parrotLastMetaSig) {{
                  window.__parrotLastMetaSig = metaSig;
                  window.ipc.postMessage(JSON.stringify({{
                    type: 'media_meta',
                    url: location.href,
                    title: mTitle,
                    artist: mArtist,
                    thumbnail: mThumb,
                    currentTime: ct,
                    duration: dur,
                    isPlaying: !m.paused && !m.ended,
                    isMuted: !!m.muted,
                    volume: typeof m.volume === 'number' ? m.volume : 1
                  }}));
                }}
              }}
            }}, 1400);

            // Custom in-page right-click context menu (Chrome/Edge style, zero borders, vector icons)
            var ctxMenu = null;
            function hideCtx(){{ if (ctxMenu) {{ ctxMenu.remove(); ctxMenu = null; }} }}
            document.addEventListener('mousedown', function(ev){{ if (ctxMenu && !ctxMenu.contains(ev.target)) hideCtx(); }}, true);
            document.addEventListener('scroll', hideCtx, true);
            window.addEventListener('blur', hideCtx);
            document.addEventListener('contextmenu', function(e){{
              try {{
                e.preventDefault();
                hideCtx();
                var linkEl = e.target && e.target.closest ? e.target.closest('a[href]') : null;
                var linkUrl = linkEl ? linkEl.href : '';
                var imgEl = e.target && e.target.closest ? e.target.closest('img[src]') : null;
                var imgUrl = imgEl ? imgEl.src : '';
                var selText = (window.getSelection ? String(window.getSelection()) : '').trim();
                function cleanTrackUrl(u){{
                  try {{
                    var pu = new URL(u);
                    ['fbclid','gclid','si','igshid','mc_cid','mc_eid','ref','ref_src'].forEach(function(k){{ pu.searchParams.delete(k); }});
                    Array.from(pu.searchParams.keys()).forEach(function(k){{ if (k.toLowerCase().indexOf('utm_') === 0) pu.searchParams.delete(k); }});
                    return pu.toString();
                  }} catch(_){{ return u; }}
                }}
                var dark = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
                var bg = dark ? '#2B2B2D' : '#FFFFFF';
                var fg = dark ? '#F1F2F4' : '#1F2328';
                var hov = dark ? '#38383C' : '#EFEFEF';
                var sepC = dark ? 'rgba(255,255,255,0.08)' : 'rgba(0,0,0,0.07)';
                ctxMenu = document.createElement('div');
                ctxMenu.id = '__parrot_ctx_menu';
                ctxMenu.style.cssText = 'position:fixed;z-index:2147483647;min-width:236px;max-width:290px;background:'+bg+';color:'+fg+';border-radius:14px;box-shadow:0 14px 36px rgba(0,0,0,.24);padding:6px;font-family:-apple-system,Segoe UI,Roboto,sans-serif;font-size:13px;opacity:0;transform:scale(.96);transition:opacity .16s cubic-bezier(.22,1,.36,1),transform .16s cubic-bezier(.22,1,.36,1);';
                function addItem(svgPath, label, fn){{
                  var b = document.createElement('button');
                  b.type = 'button';
                  b.style.cssText = 'display:flex;align-items:center;gap:10px;width:100%;border:none;outline:none;background:transparent;color:'+fg+';padding:8px 10px;border-radius:9px;cursor:pointer;text-align:left;font-size:13px;font-family:inherit;transition:background .12s;';
                  b.onmouseenter = function(){{ b.style.background = hov; }};
                  b.onmouseleave = function(){{ b.style.background = 'transparent'; }};
                  b.innerHTML = '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" style="flex-shrink:0;opacity:.85;">'+svgPath+'</svg><span style="flex:1;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;">'+label+'</span>';
                  b.onclick = function(ev){{ ev.stopPropagation(); hideCtx(); fn(); }};
                  ctxMenu.appendChild(b);
                }}
                function addSep(){{
                  var d = document.createElement('div');
                  d.style.cssText = 'height:1px;margin:4px 8px;background:'+sepC+';';
                  ctxMenu.appendChild(d);
                }}
                function sendCtx(act, u){{
                  if (window.ipc) window.ipc.postMessage(JSON.stringify({{ type: 'ctx_action', action: act, url: u || '' }}));
                }}
                if (linkUrl) {{
                  addItem('<path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/><polyline points="15 3 21 3 21 9"/><line x1="10" y1="14" x2="21" y2="3"/>', 'Abrir enlace', function(){{ location.href = linkUrl; }});
                  addItem('<rect x="3" y="3" width="18" height="18" rx="3"/><path d="M12 8v8M8 12h8"/>', 'Abrir en nueva pestaña', function(){{ sendCtx('open_new_tab', linkUrl); }});
                  addItem('<path d="M12 3 5.5 5.8v5.5c0 4.4 2.8 8.2 6.5 9.7 3.7-1.5 6.5-5.3 6.5-9.7V5.8z"/>', 'Abrir en incógnito', function(){{ sendCtx('open_incognito', linkUrl); }});
                  addItem('<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>', 'Copiar dirección del vínculo', function(){{ try{{ navigator.clipboard.writeText(linkUrl); }}catch(_){{}} }});
                  addItem('<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>', 'Copiar enlace limpio', function(){{ try{{ navigator.clipboard.writeText(cleanTrackUrl(linkUrl)); }}catch(_){{}} }});
                  addItem('<path d="M5 4h14a1 1 0 0 1 1 1v15l-8-4-8 4V5a1 1 0 0 1 1-1z"/>', 'Guardar en Lista de lectura', function(){{ sendCtx('reading_list_add', linkUrl); }});
                  addItem('<rect x="3.5" y="3.5" width="6.5" height="6.5" rx="1.2"/><rect x="14" y="3.5" width="6.5" height="6.5" rx="1.2"/><rect x="3.5" y="14" width="6.5" height="6.5" rx="1.2"/>', 'Crear código QR del enlace', function(){{ sendCtx('qr_url', linkUrl); }});
                  addSep();
                }}
                if (imgUrl) {{
                  addItem('<rect x="3" y="4" width="18" height="16" rx="2"/><circle cx="8.5" cy="9.5" r="1.5"/><path d="m21 15-5-5L5 20"/>', 'Abrir imagen en nueva pestaña', function(){{ sendCtx('open_new_tab', imgUrl); }});
                  addItem('<path d="M12 4v11m0 0-4.5-4.5M12 15l4.5-4.5M5 19.5h14"/>', 'Guardar imagen como...', function(){{ sendCtx('download_url', imgUrl); }});
                  addItem('<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/>', 'Copiar dirección de imagen', function(){{ try{{ navigator.clipboard.writeText(imgUrl); }}catch(_){{}} }});
                  addSep();
                }}
                if (selText) {{
                  addItem('<rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>', 'Copiar', function(){{ try{{ navigator.clipboard.writeText(selText); }}catch(_){{ document.execCommand('copy'); }} }});
                  var shortSel = selText.length > 22 ? selText.slice(0, 22) + '…' : selText;
                  addItem('<circle cx="11" cy="11" r="6.5"/><path d="m16 16 4.2 4.2"/>', 'Buscar "' + shortSel.replace(/</g,'&lt;') + '"', function(){{ sendCtx('open_new_tab', 'https://www.google.com/search?q=' + encodeURIComponent(selText)); }});
                  addItem('<path d="M5 8l6 6M4 14l6-6 2-3M2 5h12M7 2h1"/><path d="M22 22l-5-10-5 10M14 18h6"/>', 'Traducir selección', function(){{ sendCtx('open_new_tab', 'https://translate.google.com/?sl=auto&tl=es&text=' + encodeURIComponent(selText)); }});
                  addSep();
                }}
                addItem('<path d="M15 18l-6-6 6-6"/>', 'Atrás', function(){{ history.back(); }});
                addItem('<path d="M9 18l6-6-6-6"/>', 'Adelante', function(){{ history.forward(); }});
                addItem('<path d="M21 12a9 9 0 1 1-3-6.7L21 8"/><path d="M21 3v5h-5"/>', 'Actualizar', function(){{ location.reload(); }});
                addSep();
                addItem('<path d="m5 8 6 6M4 14l6-6 2-3M2 5h12M7 2h1"/><path d="M22 22l-5-10-5 10M14 18h6"/>', 'Traducir página al español', function(){{ sendCtx('translate_page', ''); }});
                addItem('<path d="M11 5 6 9H2v6h4l5 4z"/><path d="M15.5 8.5a5 5 0 0 1 0 7"/>', 'Leer en voz alta', function(){{ sendCtx('read_aloud', ''); }});
                addItem('<rect x="3.5" y="5" width="17" height="14" rx="2.5"/><circle cx="12" cy="12" r="3"/>', 'Captura web (PNG)', function(){{ sendCtx('capture_page', ''); }});
                addItem('<rect x="3.5" y="3.5" width="6.5" height="6.5" rx="1.2"/><rect x="14" y="3.5" width="6.5" height="6.5" rx="1.2"/><rect x="3.5" y="14" width="6.5" height="6.5" rx="1.2"/>', 'Crear código QR de esta página', function(){{ sendCtx('qr_url', location.href); }});
                addSep();
                addItem('<path d="M19 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11l5 5v11a2 2 0 0 1-2 2z"/><polyline points="17 21 17 13 7 13 7 21"/>', 'Guardar página como', function(){{ sendCtx('save_page'); }});
                addItem('<polyline points="6 9 6 2 18 2 18 9"/><path d="M6 18H4a2 2 0 0 1-2-2v-5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v5a2 2 0 0 1-2 2h-2"/><rect x="6" y="14" width="12" height="8"/>', 'Imprimir', function(){{ window.print(); }});
                addItem('<polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/>', 'Ver código fuente', function(){{ sendCtx('open_new_tab', 'view-source:' + location.href); }});
                addItem('<polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/>', 'Inspeccionar (DevTools)', function(){{ sendCtx('devtools'); }});
                document.documentElement.appendChild(ctxMenu);
                var mw = ctxMenu.offsetWidth || 240;
                var mh = ctxMenu.offsetHeight || 360;
                var px = Math.min(Math.max(8, e.clientX), Math.max(8, window.innerWidth - mw - 8));
                var py = Math.min(Math.max(8, e.clientY), Math.max(8, window.innerHeight - mh - 8));
                ctxMenu.style.left = px + 'px';
                ctxMenu.style.top = py + 'px';
                requestAnimationFrame(function(){{
                  if (ctxMenu) {{ ctxMenu.style.opacity = '1'; ctxMenu.style.transform = 'scale(1)'; }}
                }});
              }} catch(_){{}}
            }}, true);

            // Floating Text Selection Mini-Bar (100% Pure DOM API — immune to Trusted Types on YouTube/Google)
            var selHost = null, selBar = null, selCutBtn = null, selTrBox = null, selTrTxt = null, selTextNow = '', selEditable = false;
            function hideSelBar(){{
              if (selBar) {{ selBar.style.opacity = '0'; selBar.style.transform = 'translate3d(-50%,6px,0) scale(0.96)'; selBar.style.pointerEvents = 'none'; }}
              if (selTrBox) selTrBox.style.display = 'none';
            }}
            function ensureSelBar(){{
              if (selHost && document.documentElement.contains(selHost)) return;
              selHost = document.createElement('div');
              selHost.id = '__parrot_sel_bar_host';
              selHost.style.cssText = 'position:fixed;top:0;left:0;z-index:2147483646;pointer-events:none;';
              document.documentElement.appendChild(selHost);
              var sr = selHost.attachShadow({{ mode: 'open' }});
              var st = document.createElement('style');
              st.textContent =
                ':host{{all:initial;font-family:"Segoe UI Variable","Segoe UI",system-ui,sans-serif;}}' +
                '.sbar{{position:fixed;left:0;top:0;pointer-events:none;opacity:0;transform:translate3d(-50%,6px,0) scale(0.96);transition:transform 170ms cubic-bezier(0.22,1,0.36,1),opacity 140ms ease-out;display:flex;flex-direction:column;align-items:center;gap:6px;will-change:transform,opacity;}}' +
                '.row{{display:inline-flex;align-items:center;gap:2px;background:#1A1C20;color:#F1F5F9;padding:4px 6px;border-radius:14px;box-shadow:0 10px 28px rgba(0,0,0,0.42);}}' +
                '.btn{{background:transparent;border:none;color:#E2E8F0;font-size:12px;font-weight:560;padding:6px 9px;border-radius:9px;cursor:pointer;display:inline-flex;align-items:center;gap:5px;white-space:nowrap;}}' +
                '.btn:hover{{background:#2B2F37;color:#FFFFFF;}}' +
                '.btn.pri{{color:#8CC8FF;}}' +
                '.trbox{{display:none;max-width:340px;background:#1A1C20;color:#F1F5F9;padding:10px 12px;border-radius:14px;box-shadow:0 12px 30px rgba(0,0,0,0.45);font-size:12.5px;line-height:1.4;}}' +
                '.trhead{{display:flex;align-items:center;justify-content:space-between;gap:8px;margin-bottom:4px;font-size:10.5px;font-weight:700;color:#8CC8FF;}}' +
                '.trcopy{{background:#282C34;border:none;color:#E2E8F0;font-size:10.5px;font-weight:600;padding:3px 8px;border-radius:8px;cursor:pointer;}}' +
                '.trcopy:hover{{background:#343A45;}}';
              sr.appendChild(st);
              selBar = document.createElement('div');
              selBar.className = 'sbar';
              var row = document.createElement('div');
              row.className = 'row';
              function mkBtn(lbl, cls, fn){{
                var b = document.createElement('button');
                b.className = 'btn' + (cls ? (' ' + cls) : '');
                b.textContent = lbl;
                b.onmousedown = function(e){{ e.preventDefault(); e.stopPropagation(); }};
                b.onclick = function(e){{ e.preventDefault(); e.stopPropagation(); fn(); }};
                return b;
              }}
              row.appendChild(mkBtn('Copiar', '', function(){{
                if (navigator.clipboard && selTextNow) navigator.clipboard.writeText(selTextNow).catch(function(){{}});
                try {{ document.execCommand('copy'); }} catch(_){{}}
                hideSelBar();
              }}));
              selCutBtn = mkBtn('Cortar', '', function(){{
                try {{ document.execCommand('cut'); }} catch(_){{}}
                hideSelBar();
              }});
              row.appendChild(selCutBtn);
              row.appendChild(mkBtn('Todo', '', function(){{
                try {{ document.execCommand('selectAll'); }} catch(_){{}}
              }}));
              row.appendChild(mkBtn('Traducir', 'pri', function(){{
                if (!selTextNow) return;
                selTrBox.style.display = 'block';
                selTrTxt.textContent = 'Traduciendo selección...';
                try {{
                  if (window.ipc && window.ipc.postMessage) {{
                    window.ipc.postMessage(JSON.stringify({{ type: 'translate_selection', text: selTextNow.slice(0, 1400), tl: 'es' }}));
                  }}
                }} catch(_){{}}
              }}));
              row.appendChild(mkBtn('Buscar', '', function(){{
                if (selTextNow) sendCtx('search_text', selTextNow);
                hideSelBar();
              }}));
              selTrBox = document.createElement('div');
              selTrBox.className = 'trbox';
              var trHead = document.createElement('div');
              trHead.className = 'trhead';
              var trLbl = document.createElement('span');
              trLbl.textContent = 'Traducción al español';
              var trCp = document.createElement('button');
              trCp.className = 'trcopy';
              trCp.textContent = 'Copiar';
              trCp.onmousedown = function(e){{ e.preventDefault(); e.stopPropagation(); }};
              trCp.onclick = function(e){{
                e.preventDefault(); e.stopPropagation();
                if (navigator.clipboard && selTrTxt.textContent) navigator.clipboard.writeText(selTrTxt.textContent).catch(function(){{}});
                trCp.textContent = 'Copiado';
                setTimeout(function(){{ trCp.textContent = 'Copiar'; }}, 1200);
              }};
              trHead.appendChild(trLbl); trHead.appendChild(trCp);
              selTrTxt = document.createElement('div');
              selTrBox.appendChild(trHead); selTrBox.appendChild(selTrTxt);
              selBar.appendChild(row); selBar.appendChild(selTrBox);
              sr.appendChild(selBar);
            }}
            window.__parrotShowSelTranslation = function(tr){{
              if (selTrBox && selTrTxt) {{
                selTrBox.style.display = 'block';
                selTrTxt.textContent = tr || 'No se pudo traducir la selección.';
              }}
            }};
            function maybeShowSelBar(clientX, clientY){{
              try {{
                var ae = document.activeElement;
                var isInput = ae && (ae.tagName === 'INPUT' || ae.tagName === 'TEXTAREA' || ae.isContentEditable);
                var txt = '';
                var rect = null;
                if (isInput && (ae.tagName === 'INPUT' || ae.tagName === 'TEXTAREA')) {{
                  var s0 = ae.selectionStart, s1 = ae.selectionEnd;
                  if (typeof s0 === 'number' && typeof s1 === 'number' && s1 > s0) {{
                    txt = String(ae.value || '').slice(s0, s1).trim();
                    rect = ae.getBoundingClientRect();
                  }}
                }} else {{
                  var sel = window.getSelection && window.getSelection();
                  txt = sel ? String(sel.toString() || '').trim() : '';
                  if (txt && sel.rangeCount > 0) {{
                    rect = sel.getRangeAt(0).getBoundingClientRect();
                  }}
                }}
                if (!txt || txt.length < 2) {{ hideSelBar(); return; }}
                ensureSelBar();
                selTextNow = txt;
                selEditable = !!isInput;
                selCutBtn.style.display = selEditable ? 'inline-flex' : 'none';
                selTrBox.style.display = 'none';
                var cx = (rect && rect.width > 0) ? (rect.left + rect.width / 2) : (clientX || window.innerWidth / 2);
                var ty = (rect && rect.height > 0) ? (rect.top - 48) : ((clientY || 120) - 48);
                if (ty < 12) ty = (rect && rect.bottom) ? (rect.bottom + 10) : ((clientY || 120) + 18);
                cx = Math.min(Math.max(150, cx), Math.max(150, window.innerWidth - 150));
                selBar.style.left = Math.round(cx) + 'px';
                selBar.style.top = Math.round(ty) + 'px';
                selBar.style.pointerEvents = 'auto';
                requestAnimationFrame(function(){{
                  selBar.style.opacity = '1';
                  selBar.style.transform = 'translate3d(-50%,0,0) scale(1)';
                }});
              }} catch(_){{}}
            }}
            document.addEventListener('mouseup', function(e){{
              if (e.button !== 0) return;
              if (selHost && (e.target === selHost || selHost.contains(e.target))) return;
              setTimeout(function(){{ maybeShowSelBar(e.clientX, e.clientY); }}, 35);
            }}, true);
            document.addEventListener('mousedown', function(e){{
              if (selHost && (e.target === selHost || selHost.contains(e.target))) return;
              hideSelBar();
            }}, true);
            document.addEventListener('scroll', hideSelBar, true);

            // SPA URL watcher (YouTube / modern SPAs) so switching videos ALWAYS updates the active tab URL immediately
            var lastSpaHref = location.href;
            function syncSpaUrl(){{
              if (location.href !== lastSpaHref) {{
                lastSpaHref = location.href;
                if (window.ipc) {{
                  window.ipc.postMessage(JSON.stringify({{ type: 'nav', url: location.href, title: document.title || location.href, favicon: '' }}));
                }}
              }}
            }}
            window.addEventListener('yt-navigate-finish', function(){{ setTimeout(syncSpaUrl, 120); }});
            window.addEventListener('popstate', function(){{ setTimeout(syncSpaUrl, 120); }});
            window.addEventListener('hashchange', function(){{ setTimeout(syncSpaUrl, 120); }});
            setInterval(function(){{ if (!document.hidden) syncSpaUrl(); }}, 1100);

            // Adaptive Black/White Draggable Download Button (Right-click: Fijar / Desfijar, 100% Pure DOM API)
            var vidDlBtn = null, vidDlMenu = null, vidDlPinDot = null, vidDlCanvas = null, vidDlCtx = null;
            var vidDlPinned = false;
            try {{ vidDlPinned = localStorage.getItem('__parrot_dl_pinned') === '1'; }} catch(_){{}}
            function hideVidDlMenu(){{ if (vidDlMenu) vidDlMenu.style.display = 'none'; }}
            function updateVidDlPinUi(){{
              if (vidDlPinDot) vidDlPinDot.style.display = vidDlPinned ? 'block' : 'none';
              if (vidDlBtn) vidDlBtn.style.cursor = vidDlPinned ? 'pointer' : 'grab';
            }}
            function mountVideoCornerButton(){{
              try {{
                var h = location.hostname.toLowerCase();
                var isSupported = h.indexOf('youtube.com') >= 0 || h.indexOf('tiktok.com') >= 0 || h.indexOf('instagram.com') >= 0 || h.indexOf('twitch.tv') >= 0 || h.indexOf('facebook.com') >= 0;
                if (!isSupported) return;
                var player = document.querySelector('#movie_player, .html5-video-player, ytd-reel-video-renderer[is-active] #player-container');
                if (!player) return;
                var v = player.querySelector('video');
                if (!v) return;
                var isWatch = location.pathname.indexOf('/watch') >= 0 || location.pathname.indexOf('/shorts/') >= 0 || location.pathname.indexOf('/live/') >= 0 || h.indexOf('youtube.com') < 0;
                if (!isWatch) {{
                  if (vidDlBtn) vidDlBtn.style.display = 'none';
                  hideVidDlMenu();
                  return;
                }}
                if (!vidDlBtn || !document.documentElement.contains(vidDlBtn)) {{
                  var NS = 'http://www.w3.org/2000/svg';
                  vidDlBtn = document.createElement('button');
                  vidDlBtn.id = '__parrot_vid_dl_btn';
                  vidDlBtn.type = 'button';
                  vidDlBtn.title = 'Descargar video o música (Arrastra para mover · Clic derecho para Fijar/Desfijar)';
                  var savedLeft = null, savedTop = null;
                  try {{
                    var rawPos = JSON.parse(localStorage.getItem('__parrot_dl_pos') || 'null');
                    if (rawPos && typeof rawPos.x === 'number' && typeof rawPos.y === 'number') {{
                      savedLeft = Math.min(Math.max(8, rawPos.x), Math.max(8, window.innerWidth - 48));
                      savedTop = Math.min(Math.max(8, rawPos.y), Math.max(8, window.innerHeight - 48));
                    }}
                  }} catch(_){{}}
                  var pr = player.getBoundingClientRect();
                  var initLeft = savedLeft !== null ? savedLeft : Math.min(Math.max(12, pr.right - 56), window.innerWidth - 52);
                  var initTop = savedTop !== null ? savedTop : Math.max(14, pr.top + 14);
                  vidDlBtn.style.cssText = 'position:fixed;left:' + Math.round(initLeft) + 'px;top:' + Math.round(initTop) + 'px;z-index:2147483644;width:40px;height:40px;border-radius:50%;border:none;display:flex;align-items:center;justify-content:center;background:#FFFFFF;color:#111111;box-shadow:0 4px 16px rgba(0,0,0,0.36);transition:background 200ms ease,color 200ms ease,opacity 180ms ease;opacity:0.94;padding:0;user-select:none;';
                  var svg = document.createElementNS(NS, 'svg');
                  svg.setAttribute('viewBox', '0 0 24 24');
                  svg.setAttribute('width', '19');
                  svg.setAttribute('height', '19');
                  svg.setAttribute('fill', 'none');
                  svg.setAttribute('stroke', 'currentColor');
                  svg.setAttribute('stroke-width', '2.3');
                  svg.setAttribute('stroke-linecap', 'round');
                  svg.setAttribute('stroke-linejoin', 'round');
                  var p1 = document.createElementNS(NS, 'path');
                  p1.setAttribute('d', 'M12 4v11m0 0-4.5-4.5M12 15l4.5-4.5M5 19.5h14');
                  svg.appendChild(p1);
                  vidDlBtn.appendChild(svg);
                  vidDlPinDot = document.createElement('span');
                  vidDlPinDot.style.cssText = 'position:absolute;right:1px;top:1px;width:9px;height:9px;border-radius:50%;background:#1A73E8;display:none;pointer-events:none;';
                  vidDlBtn.appendChild(vidDlPinDot);

                  // Right-click menu (Fijar / Desfijar)
                  vidDlMenu = document.createElement('div');
                  vidDlMenu.style.cssText = 'position:fixed;z-index:2147483645;display:none;flex-direction:column;gap:2px;background:#1A1C20;color:#F1F5F9;padding:5px;border-radius:12px;box-shadow:0 10px 28px rgba(0,0,0,0.45);font-family:"Segoe UI Variable","Segoe UI",system-ui,sans-serif;min-width:124px;';
                  function mkPinItem(lbl, pinVal){{
                    var b = document.createElement('button');
                    b.type = 'button';
                    b.textContent = lbl;
                    b.style.cssText = 'background:transparent;border:none;color:#E2E8F0;font-size:12.5px;font-weight:600;padding:7px 12px;border-radius:8px;cursor:pointer;text-align:left;';
                    b.onmouseenter = function(){{ b.style.background = '#2B2F37'; }};
                    b.onmouseleave = function(){{ b.style.background = 'transparent'; }};
                    b.onclick = function(e){{
                      e.preventDefault(); e.stopPropagation();
                      vidDlPinned = pinVal;
                      try {{ localStorage.setItem('__parrot_dl_pinned', pinVal ? '1' : '0'); }} catch(_){{}}
                      updateVidDlPinUi();
                      hideVidDlMenu();
                    }};
                    return b;
                  }}
                  vidDlMenu.appendChild(mkPinItem('Fijar', true));
                  vidDlMenu.appendChild(mkPinItem('Desfijar', false));
                  document.documentElement.appendChild(vidDlMenu);
                  document.addEventListener('mousedown', function(e){{
                    if (vidDlMenu && vidDlMenu.style.display !== 'none' && !vidDlMenu.contains(e.target) && e.target !== vidDlBtn) hideVidDlMenu();
                  }}, true);

                  vidDlBtn.oncontextmenu = function(e){{
                    e.preventDefault(); e.stopPropagation();
                    var r = vidDlBtn.getBoundingClientRect();
                    vidDlMenu.style.left = Math.min(Math.max(8, r.left - 80), window.innerWidth - 136) + 'px';
                    vidDlMenu.style.top = Math.min(Math.max(8, r.bottom + 6), window.innerHeight - 90) + 'px';
                    vidDlMenu.style.display = 'flex';
                  }};

                  var dragStarted = false, justDragged = false, sx = 0, sy = 0, ol = 0, ot = 0;
                  vidDlBtn.onmousedown = function(e){{
                    if (e.button !== 0 || vidDlPinned) return;
                    dragStarted = false; justDragged = false;
                    sx = e.clientX; sy = e.clientY;
                    var r = vidDlBtn.getBoundingClientRect();
                    ol = r.left; ot = r.top;
                    var onMove = function(ev){{
                      var dx = ev.clientX - sx, dy = ev.clientY - sy;
                      if (!dragStarted && (Math.abs(dx) > 5 || Math.abs(dy) > 5)) {{
                        dragStarted = true;
                        vidDlBtn.style.cursor = 'grabbing';
                        hideVidDlMenu();
                      }}
                      if (!dragStarted) return;
                      var nx = Math.min(Math.max(6, ol + dx), window.innerWidth - 46);
                      var ny = Math.min(Math.max(6, ot + dy), window.innerHeight - 46);
                      vidDlBtn.style.left = Math.round(nx) + 'px';
                      vidDlBtn.style.top = Math.round(ny) + 'px';
                    }};
                    var onUp = function(){{
                      document.removeEventListener('mousemove', onMove);
                      document.removeEventListener('mouseup', onUp);
                      if (dragStarted) {{
                        justDragged = true;
                        var r2 = vidDlBtn.getBoundingClientRect();
                        try {{ localStorage.setItem('__parrot_dl_pos', JSON.stringify({{ x: r2.left, y: r2.top }})); }} catch(_){{}}
                        updateVidDlPinUi();
                      }}
                    }};
                    document.addEventListener('mousemove', onMove);
                    document.addEventListener('mouseup', onUp);
                  }};

                  vidDlBtn.onclick = function(e){{
                    e.preventDefault(); e.stopPropagation();
                    if (justDragged) {{ justDragged = false; return; }}
                    hideVidDlMenu();
                    if (window.ipc && window.ipc.postMessage) {{
                      window.ipc.postMessage(JSON.stringify({{ type: 'open_video_download', url: location.href }}));
                    }}
                  }};
                  updateVidDlPinUi();
                  document.documentElement.appendChild(vidDlBtn);
                }}
                vidDlBtn.style.display = 'flex';
                // Adapt button contrast to the video brightness
                try {{
                  if (v.videoWidth > 32 && v.videoHeight > 32) {{
                    if (!vidDlCanvas) {{
                      vidDlCanvas = document.createElement('canvas');
                      vidDlCanvas.width = 12; vidDlCanvas.height = 12;
                      vidDlCtx = vidDlCanvas.getContext('2d', {{ willReadFrequently: true }});
                    }}
                    if (vidDlCtx) {{
                      vidDlCtx.drawImage(v, Math.max(0, v.videoWidth - 80), 0, 80, 80, 0, 0, 12, 12);
                      var px = vidDlCtx.getImageData(0, 0, 12, 12).data;
                      var sum = 0, cnt = 0;
                      for (var i = 0; i < px.length; i += 4) {{
                        sum += 0.299 * px[i] + 0.587 * px[i + 1] + 0.114 * px[i + 2];
                        cnt++;
                      }}
                      var luma = cnt ? (sum / cnt) : 60;
                      if (luma > 165) {{
                        vidDlBtn.style.background = '#121316';
                        vidDlBtn.style.color = '#FFFFFF';
                      }} else {{
                        vidDlBtn.style.background = '#FFFFFF';
                        vidDlBtn.style.color = '#121316';
                      }}
                    }}
                  }}
                }} catch(_){{}}
              }} catch(_){{}}
            }}
            var hostVid = (location.hostname || '').toLowerCase();
            if (hostVid.indexOf('youtube.com') >= 0 || hostVid.indexOf('tiktok.com') >= 0 || hostVid.indexOf('instagram.com') >= 0 || hostVid.indexOf('twitch.tv') >= 0 || hostVid.indexOf('facebook.com') >= 0) {{
              setInterval(function(){{ if (!document.hidden) mountVideoCornerButton(); }}, 2000);
              setTimeout(mountVideoCornerButton, 700);
            }}

            // Global F11 fullscreen hotkey from inside ANY webpage
            window.addEventListener('keydown', function(e){{
              if (e.key === 'F11') {{
                e.preventDefault();
                e.stopPropagation();
                try {{ if (window.ipc && window.ipc.postMessage) window.ipc.postMessage(JSON.stringify({{ type: 'toggle_fullscreen' }})); }} catch(_){{}}
              }}
            }}, true);

            // Unclipped, individually draggable & pinnable Headphones (Background Audio) + Mini-Window (PiP) buttons
            (function(){{
              var NS = 'http://www.w3.org/2000/svg';
              var mediaHosts = ['youtube.com','youtu.be','music.youtube.com','twitch.tv','spotify.com','soundcloud.com','vimeo.com','tiktok.com'];
              function isMediaPage(){{
                var h = location.hostname.toLowerCase();
                return mediaHosts.some(function(d){{ return h === d || h.endsWith('.' + d); }});
              }}
              var pinMenu = null;
              function closePinMenu(){{ if (pinMenu && pinMenu.parentNode) pinMenu.parentNode.removeChild(pinMenu); pinMenu = null; }}
              function makeDraggableFab(cfg){{
                if (document.getElementById(cfg.id)) return document.getElementById(cfg.id);
                var btn = document.createElement('button');
                btn.id = cfg.id;
                btn.type = 'button';
                btn.title = cfg.title;
                var savedPos = null;
                try {{ savedPos = JSON.parse(localStorage.getItem(cfg.posKey) || 'null'); }} catch(_){{}}
                var initX = (savedPos && typeof savedPos.x === 'number') ? Math.max(8, Math.min(window.innerWidth - 52, savedPos.x)) : Math.max(8, window.innerWidth - 62);
                var initY = (savedPos && typeof savedPos.y === 'number') ? Math.max(8, Math.min(window.innerHeight - 52, savedPos.y)) : Math.max(8, window.innerHeight - cfg.defaultBottom);
                btn.style.cssText = 'position:fixed;left:'+initX+'px;top:'+initY+'px;z-index:2147483635;width:44px;height:44px;border-radius:50%;border:none;display:none;align-items:center;justify-content:center;background:#1C1E24;color:#F4F6F8;box-shadow:0 6px 20px rgba(0,0,0,0.42);cursor:grab;padding:0;user-select:none;transition:transform .16s ease,background .18s ease,color .18s ease;';
                var svg = document.createElementNS(NS, 'svg');
                svg.setAttribute('viewBox', '0 0 24 24');
                svg.setAttribute('width', '20');
                svg.setAttribute('height', '20');
                svg.setAttribute('fill', 'none');
                svg.setAttribute('stroke', 'currentColor');
                svg.setAttribute('stroke-width', '2');
                svg.setAttribute('stroke-linecap', 'round');
                svg.setAttribute('stroke-linejoin', 'round');
                cfg.buildSvg(svg, NS);
                btn.appendChild(svg);

                var dot = document.createElement('span');
                dot.style.cssText = 'position:absolute;top:2px;right:2px;width:8px;height:8px;border-radius:50%;background:#38BDF8;pointer-events:none;display:none;';
                btn.appendChild(dot);

                function isPinned(){{ try {{ return localStorage.getItem(cfg.pinKey) === '1'; }} catch(_){{ return false; }} }}
                function setPinned(v){{
                  try {{ localStorage.setItem(cfg.pinKey, v ? '1' : '0'); }} catch(_){{}}
                  dot.style.display = v ? 'block' : 'none';
                  btn.style.cursor = v ? 'pointer' : 'grab';
                }}
                setPinned(isPinned());

                var dragging = false, moved = false, sx = 0, sy = 0, ol = 0, ot = 0;
                btn.addEventListener('mousedown', function(e){{
                  if (e.button !== 0 || isPinned()) return;
                  dragging = true; moved = false;
                  sx = e.clientX; sy = e.clientY;
                  var r = btn.getBoundingClientRect();
                  ol = r.left; ot = r.top;
                  btn.style.cursor = 'grabbing';
                  e.preventDefault();
                }});
                window.addEventListener('mousemove', function(e){{
                  if (!dragging) return;
                  var dx = e.clientX - sx, dy = e.clientY - sy;
                  if (Math.abs(dx) > 4 || Math.abs(dy) > 4) moved = true;
                  if (moved) {{
                    var nx = Math.max(8, Math.min(window.innerWidth - 52, ol + dx));
                    var ny = Math.max(8, Math.min(window.innerHeight - 52, ot + dy));
                    btn.style.left = nx + 'px';
                    btn.style.top = ny + 'px';
                  }}
                }});
                window.addEventListener('mouseup', function(){{
                  if (!dragging) return;
                  dragging = false;
                  btn.style.cursor = isPinned() ? 'pointer' : 'grab';
                  if (moved) {{
                    var r = btn.getBoundingClientRect();
                    try {{ localStorage.setItem(cfg.posKey, JSON.stringify({{ x: Math.round(r.left), y: Math.round(r.top) }})); }} catch(_){{}}
                  }}
                }});
                btn.addEventListener('contextmenu', function(e){{
                  e.preventDefault(); e.stopPropagation();
                  closePinMenu();
                  pinMenu = document.createElement('div');
                  var left = Math.max(8, Math.min(window.innerWidth - 146, e.clientX - 60));
                  var top = Math.max(8, Math.min(window.innerHeight - 92, e.clientY - 82));
                  pinMenu.style.cssText = 'position:fixed;left:'+left+'px;top:'+top+'px;z-index:2147483647;background:#1A1D22;color:#F4F6F8;border-radius:12px;padding:6px;min-width:132px;box-shadow:0 12px 28px rgba(0,0,0,0.48);font-family:"Segoe UI Variable","Segoe UI",sans-serif;display:flex;flex-direction:column;gap:4px;';
                  function opt(label, active, fn){{
                    var b = document.createElement('button');
                    b.type = 'button';
                    b.textContent = label + (active ? ' ✓' : '');
                    b.style.cssText = 'border:none;border-radius:8px;padding:8px 10px;text-align:left;font-size:12.5px;font-weight:600;cursor:pointer;background:'+(active ? 'rgba(56,189,248,0.22)' : 'transparent')+';color:'+(active ? '#7DD3FC' : '#F4F6F8')+';';
                    b.onclick = function(ev){{ ev.preventDefault(); ev.stopPropagation(); fn(); closePinMenu(); }};
                    return b;
                  }}
                  var pNow = isPinned();
                  pinMenu.appendChild(opt('Fijar', pNow, function(){{ setPinned(true); }}));
                  pinMenu.appendChild(opt('Desfijar', !pNow, function(){{ setPinned(false); }}));
                  document.documentElement.appendChild(pinMenu);
                  setTimeout(function(){{
                    var d = function(ev){{ if (pinMenu && !pinMenu.contains(ev.target)) {{ closePinMenu(); document.removeEventListener('mousedown', d, true); }} }};
                    document.addEventListener('mousedown', d, true);
                  }}, 30);
                }});
                btn.onclick = function(e){{
                  e.preventDefault(); e.stopPropagation();
                  if (moved) {{ moved = false; return; }}
                  closePinMenu();
                  cfg.onClick();
                }};
                document.documentElement.appendChild(btn);
                return btn;
              }}

              window.__parrotSyncMediaFabs = function(showDock, bgOn){{
                try {{
                  var ok = !!showDock && isMediaPage();
                  var bgBtn = makeDraggableFab({{
                    id: '__parrot_bg_audio_btn',
                    title: 'Reproducción en segundo plano (arrastra para mover · clic derecho: Fijar/Desfijar)',
                    posKey: '__parrot_bg_pos',
                    pinKey: '__parrot_bg_pin',
                    defaultBottom: 126,
                    buildSvg: function(svg, NS){{
                      var p = document.createElementNS(NS, 'path'); p.setAttribute('d', 'M4 14v-2a8 8 0 0 1 16 0v2'); svg.appendChild(p);
                      var r1 = document.createElementNS(NS, 'rect'); r1.setAttribute('x','3'); r1.setAttribute('y','13'); r1.setAttribute('width','4'); r1.setAttribute('height','7'); r1.setAttribute('rx','1.5'); svg.appendChild(r1);
                      var r2 = document.createElementNS(NS, 'rect'); r2.setAttribute('x','17'); r2.setAttribute('y','13'); r2.setAttribute('width','4'); r2.setAttribute('height','7'); r2.setAttribute('rx','1.5'); svg.appendChild(r2);
                    }},
                    onClick: function(){{
                      try {{ window.ipc && window.ipc.postMessage(JSON.stringify({{ type: 'toggle_bg_audio' }})); }} catch(_){{}}
                    }}
                  }});
                  var pipBtn = makeDraggableFab({{
                    id: '__parrot_pip_btn',
                    title: 'Mini Ventana (arrastra para mover · clic derecho: Fijar/Desfijar)',
                    posKey: '__parrot_pip_pos',
                    pinKey: '__parrot_pip_pin',
                    defaultBottom: 72,
                    buildSvg: function(svg, NS){{
                      var r1 = document.createElementNS(NS, 'rect'); r1.setAttribute('x','3'); r1.setAttribute('y','5'); r1.setAttribute('width','18'); r1.setAttribute('height','14'); r1.setAttribute('rx','2'); svg.appendChild(r1);
                      var r2 = document.createElementNS(NS, 'rect'); r2.setAttribute('x','12'); r2.setAttribute('y','11'); r2.setAttribute('width','7'); r2.setAttribute('height','5'); r2.setAttribute('rx','1'); r2.setAttribute('fill','currentColor'); svg.appendChild(r2);
                    }},
                    onClick: function(){{
                      try {{ window.ipc && window.ipc.postMessage(JSON.stringify({{ type: 'toggle_pip' }})); }} catch(_){{}}
                    }}
                  }});
                  bgBtn.style.display = ok ? 'flex' : 'none';
                  pipBtn.style.display = ok ? 'flex' : 'none';
                  if (bgOn) {{ bgBtn.style.background = '#16A34A'; bgBtn.style.color = '#FFFFFF'; }}
                  else {{ bgBtn.style.background = '#1C1E24'; bgBtn.style.color = '#F4F6F8'; }}
                }} catch(_){{}}
              }};
            }})();

            // Chrome Web Store / Edge Add-ons / Opera Add-ons 1-Click Installer (extensions & themes)
            function mountStoreInstallBtn(){{
              try {{
                var h = location.hostname.toLowerCase();
                var p = location.pathname;
                var info = null;
                if (h.indexOf('chromewebstore.google.com') >= 0 || h.indexOf('chrome.google.com') >= 0) {{
                  var m = p.match(/\/([a-p]{{32}})(?:\/|$|\?)/i);
                  if (m) info = {{ id: m[1], store: 'chrome' }};
                }} else if (h.indexOf('microsoftedge.microsoft.com') >= 0) {{
                  var m2 = p.match(/\/([a-p]{{32}})(?:\/|$|\?)/i);
                  if (m2) info = {{ id: m2[1], store: 'edge' }};
                }} else if (h.indexOf('addons.opera.com') >= 0) {{
                  var m3 = p.match(/\/extensions\/details\/([^\/?#]+)/i);
                  if (m3) info = {{ id: m3[1], store: 'opera' }};
                }}
                var existing = document.getElementById('__parrot_store_btn');
                if (!info) {{ if (existing) existing.remove(); return; }}
                if (!existing) {{
                  existing = document.createElement('button');
                  existing.id = '__parrot_store_btn';
                  existing.style.cssText = 'position:fixed;right:20px;bottom:20px;z-index:2147483645;background:#1A73E8;color:#FFFFFF;border:none;border-radius:999px;padding:12px 20px;font-size:13.5px;font-weight:700;font-family:"Segoe UI Variable","Segoe UI",system-ui,sans-serif;box-shadow:0 8px 24px rgba(0,0,0,0.32);cursor:pointer;';
                  existing.textContent = 'Instalar en Parrot';
                  document.documentElement.appendChild(existing);
                }}
                existing.onclick = function(){{
                  existing.textContent = 'Instalando...';
                  if (window.ipc && window.ipc.postMessage) {{
                    window.ipc.postMessage(JSON.stringify({{ type: 'install_store_ext', ext_id: info.id, store: info.store }}));
                  }}
                  setTimeout(function(){{ existing.textContent = 'Instalar en Parrot'; }}, 3000);
                }};
              }} catch(_){{}}
            }}
            var hostStore = (location.hostname || '').toLowerCase();
            if (hostStore.indexOf('chromewebstore.google.com') >= 0 || hostStore.indexOf('chrome.google.com') >= 0 || hostStore.indexOf('microsoftedge.microsoft.com') >= 0 || hostStore.indexOf('addons.opera.com') >= 0) {{
              setInterval(function(){{ if (!document.hidden) mountStoreInstallBtn(); }}, 1500);
              setTimeout(mountStoreInstallBtn, 500);
            }}
          }} catch(e){{}}
        }})();
        {streaming_ram_script}
        {native_ab_script}
        {ext_script}
        "#
    );

    let downloads_dir = paths.downloads_dir.clone();
    let proxy_dl_done = proxy.clone();
    let mut builder = WebViewBuilder::new()
        .with_additional_browser_args(ram_optimizer::PARROT_WV2_BROWSER_ARGS);
    if !skip_initial_url && !tab.url.trim().is_empty() {
        builder = builder.with_url(&tab.url);
    }
    builder
        .with_incognito(tab.is_incognito)
        .with_background_color((247, 246, 243, 255))
        .with_user_agent(ua)
        .with_initialization_script(&init_js)
        .with_bounds(bounds)
        .with_navigation_handler(move |url| {
            let _ = proxy_nav.send_event(UserEvent::TabNav {
                tab_id: tab_id_nav.clone(),
                url,
                title: String::new(),
                favicon: String::new(),
            });
            true
        })
        .with_ipc_handler(move |req| {
            let body = req.body();
            if let Ok(v) = serde_json::from_str::<Value>(body) {
                let kind = v["type"].as_str().unwrap_or("");
                if kind == "scroll_pos" {
                    let sy = v["y"].as_f64().unwrap_or(0.0);
                    let _ = proxy_ipc.send_event(UserEvent::TabScroll {
                        tab_id: tab_id_ipc.clone(),
                        scroll_y: sy,
                    });
                } else if kind == "nav" || kind == "tick" {
                    let u = v["url"].as_str().unwrap_or("").to_string();
                    let t = v["title"].as_str().unwrap_or("").to_string();
                    let fav = v["favicon"].as_str().unwrap_or("").to_string();
                    let _ = proxy_ipc.send_event(UserEvent::TabNav {
                        tab_id: tab_id_ipc.clone(),
                        url: u,
                        title: t,
                        favicon: fav,
                    });
                    if kind == "tick" {
                        let _ = proxy_ipc.send_event(UserEvent::TabMedia {
                            tab_id: tab_id_ipc.clone(),
                            has_media: v["hasMedia"].as_bool().unwrap_or(false),
                            is_playing: v["isPlaying"].as_bool().unwrap_or(false),
                        });
                    }
                } else if kind == "media_meta" {
                    let _ = proxy_ipc.send_event(UserEvent::TabMediaMeta {
                        tab_id: tab_id_ipc.clone(),
                        url: v["url"].as_str().unwrap_or("").to_string(),
                        title: v["title"].as_str().unwrap_or("").to_string(),
                        artist: v["artist"].as_str().unwrap_or("").to_string(),
                        thumbnail: v["thumbnail"].as_str().unwrap_or("").to_string(),
                        current_time: v["currentTime"].as_f64().unwrap_or(0.0),
                        duration: v["duration"].as_f64().unwrap_or(0.0),
                        is_playing: v["isPlaying"].as_bool().unwrap_or(false),
                        is_muted: v["isMuted"].as_bool().unwrap_or(false),
                        volume: v["volume"].as_f64().unwrap_or(1.0),
                    });
                } else if kind == "account_detected" {
                    let _ = proxy_ipc.send_event(UserEvent::AccountDetected {
                        provider: v["provider"].as_str().unwrap_or("google").to_string(),
                        email: v["email"].as_str().unwrap_or("").to_string(),
                        name: v["name"].as_str().unwrap_or("").to_string(),
                    });
                } else if kind == "capture_login" {
                    let _ = proxy_ipc.send_event(UserEvent::CaptureLogin {
                        site: v["site"].as_str().unwrap_or("").to_string(),
                        username: v["username"].as_str().unwrap_or("").to_string(),
                        password: v["password"].as_str().unwrap_or("").to_string(),
                    });
                } else if kind == "ctx_action" {
                    let _ = proxy_ipc.send_event(UserEvent::CtxAction {
                        tab_id: tab_id_ipc.clone(),
                        action: v["action"].as_str().unwrap_or("").to_string(),
                        url: v["url"].as_str().unwrap_or("").to_string(),
                    });
                } else if kind == "translate_batch" {
                    let texts = v["texts"]
                        .as_array()
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    let tl = v["tl"].as_str().unwrap_or("es").to_string();
                    let _ = proxy_ipc.send_event(UserEvent::TranslateBatch {
                        tab_id: tab_id_ipc.clone(),
                        texts,
                        tl,
                    });
                } else if kind == "translate_selection" {
                    let text = v["text"].as_str().unwrap_or("").trim().to_string();
                    let tl = v["tl"].as_str().unwrap_or("es").to_string();
                    if !text.is_empty() {
                        let _ = proxy_ipc.send_event(UserEvent::TranslateSelection {
                            tab_id: tab_id_ipc.clone(),
                            text,
                            tl,
                        });
                    }
                } else if kind == "ab_blocked" {
                    let count = v["count"].as_u64().unwrap_or(1);
                    let _ = proxy_ipc.send_event(UserEvent::AdBlocked(count));
                } else if kind == "open_video_download" {
                    let url = v["url"].as_str().unwrap_or("").trim().to_string();
                    if !url.is_empty() {
                        let _ = proxy_ipc.send_event(UserEvent::OpenVideoDownload(url));
                    }
                } else if kind == "toggle_fullscreen" {
                    let _ = proxy_ipc.send_event(UserEvent::ToggleFullscreen);
                } else if kind == "toggle_bg_audio" {
                    let _ = proxy_ipc.send_event(UserEvent::ToggleBgAudio);
                } else if kind == "toggle_pip" {
                    let _ = proxy_ipc.send_event(UserEvent::TogglePip);
                } else if kind == "install_store_ext" {
                    let ext_id = v["ext_id"].as_str().unwrap_or("").trim().to_string();
                    let store = v["store"].as_str().unwrap_or("chrome").trim().to_string();
                    if !ext_id.is_empty() {
                        let _ = proxy_ipc.send_event(UserEvent::InstallStoreExt { ext_id, store });
                    }
                } else if kind == "yt_streams" {
                    let _ = proxy_ipc.send_event(UserEvent::YtStreams {
                        url: v["url"].as_str().unwrap_or("").to_string(),
                        title: v["title"].as_str().unwrap_or("YouTube").to_string(),
                        audio_url: v["audio_url"].as_str().unwrap_or("").to_string(),
                        video_url: v["video_url"].as_str().unwrap_or("").to_string(),
                    });
                }
            }
        })
        .with_download_started_handler(move |url, dest| {
            let raw_name = dest
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "archivo".to_string());
            let (clean_name, target) = unique_download_path(&downloads_dir, &raw_name);
            let ul = url.to_lowercase();
            let needs_browser_cookies = !ul.starts_with("http://")
                && !ul.starts_with("https://")
                || ul.contains("drive.google.com")
                || ul.contains("docs.google.com")
                || ul.contains("mail.google.com")
                || ul.contains("googleusercontent.com")
                || ul.contains("onedrive.live.com")
                || ul.contains("sharepoint.com")
                || ul.contains("web.whatsapp.com")
                || ul.contains("mega.nz");
            if needs_browser_cookies {
                *dest = target.clone();
                let _ = proxy_dl.send_event(UserEvent::NativeDownloadStarted {
                    url,
                    file_name: clean_name,
                    dest: target,
                });
                true
            } else {
                let _ = proxy_dl.send_event(UserEvent::WebDownloadStart {
                    url,
                    file_name: clean_name,
                    dest: target,
                });
                false
            }
        })
        .with_download_completed_handler(move |url, filepath, success| {
            let _ = proxy_dl_done.send_event(UserEvent::NativeDownloadCompleted {
                url,
                filepath,
                success,
            });
        })
        .build_as_child(window)
        .ok()
        .map(|wv| {
            // Intercept ALL pop-ups (Google Sign-In OAuth, window.open, target="_blank")
            // and host them natively inside a Parrot tab with full window.opener linking!
            let proxy_pop = proxy.clone();
            let parent_tid = tab_id.clone();
            let proxy_close = proxy.clone();
            let close_tid = tab_id.clone();
            let proxy_nav_st = proxy.clone();
            let nav_st_tid = tab_id.clone();
            let proxy_nav_done = proxy.clone();
            let nav_done_tid = tab_id.clone();
            unsafe {
                if let Ok(core) = wv.controller().CoreWebView2() {
                    let mut tok_nav_st = EventRegistrationToken::default();
                    let _ = core.add_NavigationStarting(
                        &NavigationStartingEventHandler::create(Box::new(move |_, _| {
                            let _ = proxy_nav_st.send_event(UserEvent::TabLoading {
                                tab_id: nav_st_tid.clone(),
                                is_loading: true,
                            });
                            Ok(())
                        })),
                        &mut tok_nav_st,
                    );
                    let mut tok_nav_done = EventRegistrationToken::default();
                    let _ = core.add_NavigationCompleted(
                        &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                            let _ = proxy_nav_done.send_event(UserEvent::TabLoading {
                                tab_id: nav_done_tid.clone(),
                                is_loading: false,
                            });
                            Ok(())
                        })),
                        &mut tok_nav_done,
                    );
                    let mut tok_new = EventRegistrationToken::default();
                    let _ = core.add_NewWindowRequested(
                        &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                            let Some(args) = args else {
                                return Ok(());
                            };
                            let mut uri_ptr = PWSTR::null();
                            let _ = args.Uri(&mut uri_ptr);
                            let uri = take_pwstr(uri_ptr);
                            // Normal target="_blank" & multi-account links (e.g. Google Drive /drive/u/1):
                            // NEVER hold a NewWindowRequested deferral across WebView creation (prevents renderer site-instance deadlock!).
                            if !is_oauth_or_dialog_popup(&uri, &args) && !uri.trim().is_empty() {
                                let _ = args.SetHandled(true);
                                let _ = proxy_pop.send_event(UserEvent::OpenLinkInParrotTab {
                                    parent_tab_id: parent_tid.clone(),
                                    url: uri,
                                });
                                return Ok(());
                            }
                            if let Ok(deferral) = args.GetDeferral() {
                                let req_id = POPUP_REQ_SEQ.fetch_add(1, Ordering::Relaxed);
                                PENDING_POPUPS.with(|cell| {
                                    cell.borrow_mut().insert(req_id, (args, deferral));
                                });
                                let _ = proxy_pop.send_event(UserEvent::PopupWindowRequested {
                                    req_id,
                                    parent_tab_id: parent_tid.clone(),
                                    url: uri,
                                });
                            } else {
                                let _ = args.SetHandled(true);
                                if !uri.is_empty() {
                                    let _ = proxy_pop.send_event(UserEvent::OpenLinkInParrotTab {
                                        parent_tab_id: parent_tid.clone(),
                                        url: uri,
                                    });
                                }
                            }
                            Ok(())
                        })),
                        &mut tok_new,
                    );
                    let mut tok_close = EventRegistrationToken::default();
                    let _ = core.add_WindowCloseRequested(
                        &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                            let _ = proxy_close
                                .send_event(UserEvent::TabWindowCloseRequested(close_tid.clone()));
                            Ok(())
                        })),
                        &mut tok_close,
                    );
                    let proxy_fs = proxy.clone();
                    let mut tok_fs = EventRegistrationToken::default();
                    let _ = core.add_ContainsFullScreenElementChanged(
                        &ContainsFullScreenElementChangedEventHandler::create(Box::new(
                            move |wv_opt, _| {
                                if let Some(wv_core) = wv_opt {
                                    let mut is_fs = windows::Win32::Foundation::BOOL(0);
                                    if wv_core.ContainsFullScreenElement(&mut is_fs).is_ok() {
                                        let _ = proxy_fs.send_event(
                                            UserEvent::WebFullscreenChanged(is_fs.as_bool()),
                                        );
                                    }
                                }
                                Ok(())
                            },
                        )),
                        &mut tok_fs,
                    );
                }
            }
            wv
        })
}

fn build_dock_html() -> &'static str {
    r##"<!DOCTYPE html><html><head><meta charset="UTF-8"><style>
    :root{--surface:#FFFFFF;--text:#232524;--primary:#C43E37;--on-primary:#FAF9F7;--green:#288E56;}
    body.dark{--surface:#212325;--text:#E6E8E7;--primary:#D96B64;--on-primary:#1A1515;--green:#32A866;}
    *{box-sizing:border-box;margin:0;padding:0;user-select:none;}
    html,body{width:100%;height:100%;background:transparent;overflow:hidden;display:flex;flex-direction:column;align-items:flex-end;justify-content:flex-end;padding:6px 10px 10px 6px;gap:8px;}
    button{border:none;outline:none;cursor:pointer;display:grid;place-items:center;transition:transform .16s cubic-bezier(.22,1,.36,1),background .15s;}
    button:active{transform:scale(.9);}
    .fab-green{width:46px;height:46px;border-radius:23px;background:var(--green);color:#fff;position:relative;box-shadow:0 6px 16px rgba(40,142,86,.35);}
    .fab-dot{position:absolute;top:1px;right:1px;width:11px;height:11px;border-radius:6px;background:#63E69A;animation:pulse 1.6s infinite ease-in-out;}
    .fab-ring{position:absolute;inset:-3px;width:52px;height:52px;pointer-events:none;transform:rotate(-90deg);}
    .fab-pct{position:absolute;inset:0;display:none;place-items:center;font-size:11px;font-weight:800;font-family:-apple-system,Segoe UI,sans-serif;background:rgba(20,90,50,.92);border-radius:23px;}
    .fab-circle{width:42px;height:42px;border-radius:21px;background:var(--surface);color:var(--text);box-shadow:0 6px 16px rgba(0,0,0,.18);}
    .fab-circle.active{background:var(--primary);color:var(--on-primary);}
    svg{width:19px;height:19px;}
    @keyframes pulse{0%,100%{transform:scale(.9);opacity:.7;}50%{transform:scale(1.15);opacity:1;}}
    </style></head><body>
    <button class="fab-circle" id="btnPip" title="Mini Ventana" onclick="sendIpc('toggle_pip')"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="11" width="7" height="5" rx="1" fill="currentColor"/></svg></button>
    <button class="fab-circle" id="btnBg" title="Reproducción en segundo plano" onclick="sendIpc('toggle_bg_audio')"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M4 14v-2a8 8 0 0 1 16 0v2"/><rect x="3" y="13" width="4" height="7" rx="1.5"/><rect x="17" y="13" width="4" height="7" rx="1.5"/></svg></button>
    <script>
    function sendIpc(cmd){const m=JSON.stringify({cmd});if(window.ipc&&window.ipc.postMessage)window.ipc.postMessage(m);else if(window.chrome&&window.chrome.webview)window.chrome.webview.postMessage(m);}
    window.onDockState=function(d){document.body.classList.toggle('dark',!!d.is_dark);document.getElementById('btnBg').classList.toggle('active',!!d.bg);};
    </script></body></html>"##
}

fn is_newer_version(remote: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u32> {
        s.trim_start_matches('v')
            .split('.')
            .map(|p| p.parse::<u32>().unwrap_or(0))
            .collect()
    };
    let r = parse(remote);
    let c = parse(current);
    for i in 0..r.len().max(c.len()) {
        let rv = *r.get(i).unwrap_or(&0);
        let cv = *c.get(i).unwrap_or(&0);
        if rv != cv {
            return rv > cv;
        }
    }
    false
}

fn parse_github_release_json(body: &str) -> Result<Option<AppUpdateInfo>, String> {
    let v: Value = serde_json::from_str(body).map_err(|e| format!("Respuesta inválida de GitHub: {e}"))?;
    let tag = v["tag_name"].as_str().unwrap_or("").trim().trim_start_matches('v');
    if tag.is_empty() {
        return Err("GitHub no devolvió etiqueta de versión.".into());
    }
    if !is_newer_version(tag, env!("CARGO_PKG_VERSION")) {
        return Ok(None);
    }
    let url = v["assets"]
        .as_array()
        .and_then(|arr| arr.iter().find(|a| a["name"].as_str().unwrap_or("").to_lowercase().ends_with(".exe")))
        .and_then(|a| a["browser_download_url"].as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://github.com/TRYN28/Parrot-Desktop/releases/download/v{tag}/Parrot-Setup-v{tag}.exe"));
    Ok(Some(AppUpdateInfo {
        version: tag.to_string(),
        notes: v["body"].as_str().unwrap_or("").to_string(),
        download_url: url,
    }))
}

fn fetch_latest_release_info() -> Result<Option<AppUpdateInfo>, String> {
    use std::os::windows::process::CommandExt;
    // 1. Primary: ureq -> GitHub REST API (exact .exe asset URL, same as Parrot Android)
    if let Ok(resp) = ureq::get("https://api.github.com/repos/TRYN28/Parrot-Desktop/releases/latest")
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", "Parrot-Desktop-Updater")
        .timeout(std::time::Duration::from_secs(12))
        .call()
    {
        if let Ok(body) = resp.into_string() {
            if let Ok(parsed) = parse_github_release_json(&body) {
                return Ok(parsed);
            }
        }
    }
    // 2. Reliable Windows native TLS fallback: system curl.exe (built into Windows 10/11)
    if let Ok(out) = Command::new("curl.exe")
        .args([
            "-fsSL",
            "--max-time", "12",
            "-H", "Accept: application/vnd.github+json",
            "-H", "User-Agent: Parrot-Desktop-Updater",
            "https://api.github.com/repos/TRYN28/Parrot-Desktop/releases/latest",
        ])
        .creation_flags(0x08000000)
        .output()
    {
        if out.status.success() {
            let body = String::from_utf8_lossy(&out.stdout);
            if let Ok(parsed) = parse_github_release_json(&body) {
                return Ok(parsed);
            }
        }
    }
    // 3. Fallback: GitHub web /releases/latest redirect
    if let Ok(resp) = ureq::get("https://github.com/TRYN28/Parrot-Desktop/releases/latest")
        .set("User-Agent", "Parrot-Desktop-Updater")
        .timeout(std::time::Duration::from_secs(12))
        .call()
    {
        let final_url = resp.get_url().to_string();
        if let Some(tag_part) = final_url.split("/releases/tag/").nth(1) {
            let tag = tag_part.split(['?', '#', '/']).next().unwrap_or("").trim_start_matches('v').to_string();
            if !tag.is_empty() {
                if is_newer_version(&tag, env!("CARGO_PKG_VERSION")) {
                    return Ok(Some(AppUpdateInfo {
                        version: tag.clone(),
                        notes: String::new(),
                        download_url: format!("https://github.com/TRYN28/Parrot-Desktop/releases/download/v{tag}/Parrot-Setup-v{tag}.exe"),
                    }));
                } else {
                    return Ok(None);
                }
            }
        }
    }
    Err("No se pudo conectar con GitHub para comprobar actualizaciones.".into())
}

fn spawn_auto_update(tag: String, download_url: String, proxy: EventLoopProxy<UserEvent>) {
    static UPDATING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if UPDATING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        let _ = proxy.send_event(UserEvent::UpdateProgress(Some((1, format!("Conectando para descargar v{tag}...")))));
        let dest = std::env::temp_dir().join(format!("Parrot-Setup-v{tag}.exe"));
        let mut ok = false;
        let mut err_msg = String::new();
        match ureq::get(&download_url)
            .set("User-Agent", "Parrot-Desktop-Updater")
            .timeout(std::time::Duration::from_secs(180))
            .call()
        {
            Ok(resp) => {
                let total_len: u64 = resp
                    .header("Content-Length")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                let mut reader = resp.into_reader();
                match std::fs::File::create(&dest) {
                    Ok(mut file) => {
                        let mut buf = [0u8; 65536];
                        let mut downloaded: u64 = 0;
                        let mut last_pct: u32 = 0;
                        loop {
                            match reader.read(&mut buf) {
                                Ok(0) => {
                                    ok = downloaded > 5_000_000;
                                    if !ok {
                                        err_msg = "El archivo descargado está incompleto.".into();
                                    }
                                    break;
                                }
                                Ok(n) => {
                                    if file.write_all(&buf[..n]).is_err() {
                                        err_msg = "Error escribiendo el instalador en disco.".into();
                                        break;
                                    }
                                    downloaded += n as u64;
                                    let pct = if total_len > 0 {
                                        ((downloaded * 100) / total_len).min(99) as u32
                                    } else {
                                        ((downloaded / (1024 * 1024)) as u32).min(95).max(2)
                                    };
                                    if pct != last_pct {
                                        last_pct = pct;
                                        let dl_mb = downloaded as f64 / 1_048_576.0;
                                        let detail = if total_len > 0 {
                                            let tot_mb = total_len as f64 / 1_048_576.0;
                                            format!("{pct}% · {dl_mb:.1} MB de {tot_mb:.1} MB")
                                        } else {
                                            format!("{pct}% · {dl_mb:.1} MB descargados")
                                        };
                                        let _ = proxy.send_event(UserEvent::UpdateProgress(Some((pct, detail))));
                                    }
                                }
                                Err(e) => {
                                    err_msg = format!("Error de red durante la descarga: {e}");
                                    break;
                                }
                            }
                        }
                    }
                    Err(e) => err_msg = format!("No se pudo crear el archivo temporal: {e}"),
                }
            }
            Err(e) => err_msg = format!("No se pudo conectar con GitHub: {e}"),
        }
        if ok {
            let _ = proxy.send_event(UserEvent::UpdateProgress(Some((100, format!("Abriendo instalador v{tag}...")))));
            std::thread::sleep(std::time::Duration::from_millis(500));
            if Command::new(&dest).spawn().is_ok() {
                std::thread::sleep(std::time::Duration::from_millis(700));
                std::process::exit(0);
            } else {
                err_msg = "No se pudo ejecutar el instalador descargado.".into();
            }
        }
        UPDATING.store(false, std::sync::atomic::Ordering::SeqCst);
        let _ = proxy.send_event(UserEvent::UpdateProgress(None));
        if !err_msg.is_empty() {
            let _ = proxy.send_event(UserEvent::Toast(err_msg));
        }
    });
}

fn layout_bounds(window: &Window, state: &RuntimeState) -> (Rect, Rect, Rect) {
    let phys = window.inner_size();
    let scale = window.scale_factor();
    let is_internal_tab = state
        .tabs
        .iter()
        .find(|t| t.id == state.active_tab_id)
        .map(|t| t.url == "parrot://settings" || t.url == "parrot://newtab" || t.url == "parrot://downloads" || t.url == "parrot://sari")
        .unwrap_or(false);
    let full_shell = state.overlay != "none" || state.menu_open || is_internal_tab;
    let top_h = if state.is_fullscreen && !full_shell {
        0
    } else {
        (state.top_h.max(84.0) * scale).round() as u32
    };
    let sidebar_w = if state.persisted.vertical_tabs && !full_shell && !state.is_fullscreen {
        (224.0 * scale).round() as u32
    } else {
        0
    };

    let shell_rect = Rect {
        position: PhysicalPosition::new(0i32, 0i32).into(),
        size: PhysicalSize::new(
            phys.width,
            if state.is_fullscreen && !full_shell {
                0
            } else if full_shell || state.persisted.vertical_tabs {
                phys.height
            } else {
                top_h
            },
        )
        .into(),
    };
    let tab_rect = Rect {
        position: PhysicalPosition::new(sidebar_w as i32, top_h as i32).into(),
        size: PhysicalSize::new(
            phys.width.saturating_sub(sidebar_w).max(200),
            phys.height.saturating_sub(top_h).max(100),
        )
        .into(),
    };
    let dock_w = (62.0 * scale).round() as u32;
    let dock_h = (164.0 * scale).round() as u32;
    let margin_r = (22.0 * scale).round() as i32;
    let margin_b = (22.0 * scale).round() as i32;
    let dock_rect = Rect {
        position: PhysicalPosition::new(
            (phys.width as i32 - dock_w as i32 - margin_r).max(0),
            (phys.height as i32 - dock_h as i32 - margin_b).max(top_h as i32),
        )
        .into(),
        size: PhysicalSize::new(dock_w, dock_h).into(),
    };
    (shell_rect, tab_rect, dock_rect)
}

fn sync_shell(shell: &WebView, state: &mut RuntimeState, paths: &AppPaths) {
    let active_idx = state
        .tabs
        .iter()
        .position(|t| t.id == state.active_tab_id)
        .unwrap_or(0);
    let active_url = state.tabs[active_idx].url.clone();
    let active_title = state.tabs[active_idx].title.clone();
    let is_dark = match state.persisted.theme_mode.as_str() {
        "dark" => true,
        "light" => false,
        _ => false,
    };
    let mut exts = extensions::list_extensions(&paths.extensions_dir);
    exts.retain(|e| e.id != "addocks_ext");
    let yt_detected_url = state
        .tabs
        .iter()
        .find(|t| is_yt_watch(&t.url))
        .map(|t| t.url.clone());

    // Project profiles WITHOUT multi-megabyte cookies_json & duplicated sub-profile arrays on every IPC tick!
    let slim_profiles: Vec<Value> = state
        .persisted
        .profiles
        .iter()
        .map(|p| {
            json!({
                "id": p.id,
                "name": p.name,
                "email": p.email,
                "provider": p.provider,
                "avatar_color": p.avatar_color,
                "sync_enabled": p.sync_enabled,
                "last_synced": p.last_synced,
                "source_browser": p.source_browser,
                "active_sub_profile_id": p.active_sub_profile_id,
                "sub_profiles": p.sub_profiles.iter().map(|sp| json!({
                    "id": sp.id,
                    "name": sp.name,
                    "email": sp.email
                })).collect::<Vec<_>>()
            })
        })
        .collect();

    let downloads_json: Vec<Value> = state
        .persisted
        .downloads
        .iter()
        .map(|d| {
            let sz = if let Some(&cached) = state.dl_size_cache.get(&d.path) {
                cached
            } else {
                let disk_sz = fs::metadata(&d.path).map(|m| m.len()).unwrap_or(0);
                if disk_sz > 0 {
                    state.dl_size_cache.insert(d.path.clone(), disk_sz);
                }
                disk_sz
            };
            json!({
                "id": d.id,
                "file_name": d.file_name,
                "url": d.url,
                "path": d.path,
                "timestamp": d.timestamp,
                "removed": d.removed,
                "size_bytes": sz
            })
        })
        .collect();

    let sleeping_count = state.tabs.iter().filter(|t| t.is_sleeping).count();

    let payload = json!({
        "is_dark": is_dark,
        "theme_mode": state.persisted.theme_mode,
        "search_engine": state.persisted.search_engine,
        "ua_profile": state.persisted.ua_profile,
        "adblock_enabled": state.persisted.adblock_enabled,
        "ab_mode": state.persisted.ab_mode,
        "ab_engine_network": state.persisted.ab_engine_network,
        "ab_engine_yt_skip": state.persisted.ab_engine_yt_skip,
        "ab_engine_dom": state.persisted.ab_engine_dom,
        "ab_engine_player_strip": state.persisted.ab_engine_player_strip,
        "ab_engine_popups": state.persisted.ab_engine_popups,
        "ab_whitelist": state.persisted.ab_whitelist,
        "ab_blocked_count": state.persisted.ab_blocked_count,
        "home_theme_id": state.persisted.home_theme_id,
        "home_bg_mode": state.persisted.home_bg_mode,
        "home_bg_image": state.persisted.home_bg_image,
        "home_bg_media_url": state.persisted.home_bg_media_url,
        "home_bg_media_type": state.persisted.home_bg_media_type,
        "home_bg_muted": state.persisted.home_bg_muted,
        "home_bg_server_port": BG_MEDIA_PORT.load(std::sync::atomic::Ordering::Relaxed),
        "theme_frame_color": state.persisted.theme_frame_color,
        "theme_toolbar_color": state.persisted.theme_toolbar_color,
        "theme_tab_text_color": state.persisted.theme_tab_text_color,
        "theme_accent_color": state.persisted.theme_accent_color,
        "pinned_sites": state.persisted.pinned_sites,
        "background_playback_enabled": state.persisted.background_playback_enabled,
        "developer_mode": state.persisted.developer_mode,
        "show_default_ext_icon": state.persisted.show_default_ext_icon,
        "show_media_dock": state.persisted.show_media_dock,
        "show_downloads_btn": state.persisted.show_downloads_btn,
        "show_bookmarks_bar": state.persisted.show_bookmarks_bar,
        "vertical_tabs": state.persisted.vertical_tabs,
        "startup_mode": state.persisted.startup_mode,
        "home_style": state.persisted.home_style,
        "tab_groups": state.persisted.tab_groups,
        "split_tab_id": state.split_tab_id,
        "closed_tabs": state.closed_tabs,
        "text_zoom": state.persisted.text_zoom,
        "is_default_browser": state.is_default_browser,
        "default_browser_prompt_dismissed": state.persisted.default_browser_prompt_dismissed,
        "app_version": env!("CARGO_PKG_VERSION"),
        "available_update": state.available_update,
        "update_check_status": state.update_check_status,
        "update_progress": state.update_progress.as_ref().map(|(pct, detail)| json!({ "pct": pct, "detail": detail })),
        "detected_browsers": state.detected_browsers,
        "sari_messages": state.sari_messages,
        "sari_attachments": state.sari_attachments.iter().map(|a| json!({ "name": a.name, "size_bytes": a.size_bytes, "mime": a.mime })).collect::<Vec<_>>(),
        "sari_loading": state.sari_loading,
        "sari_status": state.sari_status,
        "sari_live_steps": state.sari_live_steps,
        "sari_eta_secs": state.sari_eta_secs,
        "sari_work_started_ms": state.sari_work_started_ms,
        "sari_persona": state.sari_persona,
        "discord": state.discord_state.lock().unwrap().clone(),
        "is_fullscreen": state.is_fullscreen,
        "pending_cred_prompt": state.pending_cred_prompt,
        "external_app_prompt": state.external_app_prompt,
        "profiles": slim_profiles,
        "active_profile_id": state.persisted.active_profile_id,
        "auto_detect_accounts": state.persisted.auto_detect_accounts,
        "autofill_enabled": state.persisted.autofill_enabled,
        "offer_save_passwords": state.persisted.offer_save_passwords,
        "memory_saver_enabled": state.persisted.memory_saver_enabled,
        "ram_usage_mb": state.ram_usage_mb,
        "sleeping_tabs_count": sleeping_count,
        "remote_enabled": state.persisted.remote_enabled,
        "remote_device_name": state.persisted.remote_device_name,
        "remote_account": state.persisted.remote_account,
        "remote_pin": state.persisted.remote_pin,
        "remote_ip": remote::local_ipv4_hint(),
        "reading_list": state.persisted.reading_list,
        "collections": state.persisted.collections,
        "is_in_reading_list": state.persisted.reading_list.iter().any(|r| r.url == active_url),
        "is_bookmarked": state.persisted.bookmarks.iter().any(|b| b.url == active_url),
        "can_reopen_tab": !state.closed_tabs.is_empty(),
        "is_maximized": state.is_maximized,
        "tabs": state.tabs,
        "active_tab_id": state.active_tab_id,
        "active_url": active_url,
        "active_title": active_title,
        "is_media_site": is_media_site(&active_url),
        "is_yt_watch": is_yt_watch(&active_url),
        "yt_detected_url": yt_detected_url,
        "has_active_media": state.has_active_media,
        "is_media_playing": state.is_media_playing,
        "extensions": exts,
        "bookmarks": state.persisted.bookmarks,
        "bookmark_folders": state.persisted.bookmark_folders,
        "history": state.persisted.history,
        "credentials": state.persisted.credentials,
        "downloads": downloads_json,
        "status_message": state.status_message,
        "download_progress": state.download_progress.as_ref().map(|(_, p)| p.pct),
        "active_download": state.download_progress.as_ref().map(|(name, p)| json!({
            "file_name": name,
            "pct": p.pct,
            "speed": p.speed,
            "detail": p.detail,
            "paused": state.download_paused.load(Ordering::Relaxed)
        })),
    });
    let _ = shell.evaluate_script(&format!("if(window.onParrotState)window.onParrotState({payload});"));
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut cli_url: Option<String> = None;
    let mut cli_pos: Option<(i32, i32)> = None;
    let mut idx = 1;
    while idx < args.len() {
        let arg = args[idx].trim();
        if arg == "--url" && idx + 1 < args.len() {
            cli_url = Some(args[idx + 1].trim().to_string());
            idx += 2;
        } else if arg == "--pos" && idx + 1 < args.len() {
            let parts: Vec<&str> = args[idx + 1].split(',').collect();
            if parts.len() == 2 {
                if let (Ok(x), Ok(y)) = (parts[0].parse::<i32>(), parts[1].parse::<i32>()) {
                    cli_pos = Some((x, y));
                }
            }
            idx += 2;
        } else if cli_url.is_none() && !arg.starts_with('-') && !arg.is_empty() {
            let low = arg.to_lowercase();
            if low.starts_with("http://") || low.starts_with("https://") || low.starts_with("file://") {
                cli_url = Some(arg.to_string());
            } else if low.ends_with(".html") || low.ends_with(".htm") || low.ends_with(".pdf") || low.ends_with(".svg") {
                let norm = arg.replace('\\', "/");
                cli_url = Some(format!("file:///{}", norm.trim_start_matches('/')));
            }
            idx += 1;
        } else {
            idx += 1;
        }
    }

    // Single-instance handoff: if another Parrot Desktop window is already running
    // and Windows opened an external link (without --pos detach), forward the URL to it!
    if cli_pos.is_none() {
        if let Some(ref open_u) = cli_url {
            if let Ok(mut stream) = std::net::TcpStream::connect_timeout(
                &"127.0.0.1:47819".parse().unwrap(),
                std::time::Duration::from_millis(250),
            ) {
                let _ = stream.set_write_timeout(Some(std::time::Duration::from_millis(400)));
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(400)));
                let msg = format!("OPEN {open_u}\n");
                if stream.write_all(msg.as_bytes()).is_ok() {
                    let mut ack = [0u8; 8];
                    if let Ok(n) = stream.read(&mut ack) {
                        if n >= 2 && &ack[..2] == b"OK" {
                            return;
                        }
                    }
                }
            }
        }
    }

    let paths = AppPaths::new();
    setup_persistent_webview2_profile(&paths);
    extensions::install_bundled_addocks(&paths.extensions_dir);
    let bg_dir = paths.state_file.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
    let bg_port = ensure_bg_media_server(bg_dir);

    let mut persisted = load_persisted(&paths.state_file);
    if persisted.home_bg_media_url.starts_with("http://127.0.0.1:") && persisted.home_bg_media_url.contains("/bg") {
        let q = persisted.home_bg_media_url.split("/bg").nth(1).unwrap_or("");
        persisted.home_bg_media_url = format!("http://127.0.0.1:{bg_port}/bg{q}");
    }
    let mut remote_changed = false;
    if persisted.remote_device_name.trim().is_empty() {
        persisted.remote_device_name = remote::default_device_name();
        remote_changed = true;
    }
    if persisted.remote_pin.trim().is_empty() {
        persisted.remote_pin = remote::generate_pin();
        remote_changed = true;
    }
    if persisted.remote_device_id.trim().is_empty() {
        let now_id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(1);
        persisted.remote_device_id = format!("pc-{now_id}");
        remote_changed = true;
    }
    if persisted.remote_account.trim().is_empty() {
        if let Some(p) = persisted.profiles.iter().find(|p| !p.email.trim().is_empty()) {
            persisted.remote_account = p.email.clone();
            remote_changed = true;
        }
    }
    if remote_changed {
        save_persisted(&paths.state_file, &persisted);
    }
    let remote_shared = Arc::new(Mutex::new(remote::RemoteRuntimeShared {
        enabled: persisted.remote_enabled,
        device_id: persisted.remote_device_id.clone(),
        device_name: persisted.remote_device_name.clone(),
        account: persisted.remote_account.clone(),
        pin: persisted.remote_pin.clone(),
        port: remote::HTTP_PORT_START,
        media: remote::RemoteMediaSnapshot::default(),
        search_results: vec![],
        last_connected_client: String::new(),
        active_client: remote::RemoteClientProfile::default(),
        notch_seq: 0,
        last_mouse_notch_ms: 0,
    }));
    let mut initial_tabs: Vec<BrowserTab> = Vec::new();
    if persisted.startup_mode == "continue" && !persisted.saved_session_urls.is_empty() && cli_pos.is_none() {
        let mut restored_idx = 0usize;
        for u in persisted.saved_session_urls.iter().take(200) {
            if is_direct_download_url(u) {
                continue;
            }
            restored_idx += 1;
            initial_tabs.push(BrowserTab {
                id: format!("tab-{restored_idx}"),
                title: u.clone(),
                url: u.clone(),
                is_incognito: false,
                is_desktop: false,
                is_loading: false,
                is_pinned: false,
                is_muted: false,
                is_playing_audio: false,
                favicon: String::new(),
                group_id: None,
                is_sleeping: false,
            });
        }
    }
    let mut active_initial_idx = 0usize;
    if let Some(ext_url) = cli_url {
        let new_id = format!("tab-{}", initial_tabs.len() + 1);
        initial_tabs.push(BrowserTab {
            id: new_id,
            title: ext_url.clone(),
            url: ext_url,
            is_incognito: false,
            is_desktop: false,
            is_loading: false,
            is_pinned: false,
            is_muted: false,
            is_playing_audio: false,
            favicon: String::new(),
            group_id: None,
            is_sleeping: false,
        });
        active_initial_idx = initial_tabs.len() - 1;
    } else if initial_tabs.is_empty() {
        initial_tabs.push(BrowserTab {
            id: "tab-1".into(),
            title: "Inicio".into(),
            url: "parrot://newtab".to_string(),
            is_incognito: false,
            is_desktop: false,
            is_loading: false,
            is_pinned: false,
            is_muted: false,
            is_playing_audio: false,
            favicon: String::new(),
            group_id: None,
            is_sleeping: false,
        });
    }
    let first_tab = initial_tabs[active_initial_idx].clone();

    let discord_state = Arc::new(Mutex::new(discord_rpc::DiscordListenState {
        rpc_enabled: true,
        rpc_connected: false,
        rpc_status: "Conectando con Discord en tu PC...".into(),
        ..Default::default()
    }));

    let state = Arc::new(Mutex::new(RuntimeState {
        persisted,
        tabs: initial_tabs.clone(),
        closed_tabs: vec![],
        active_tab_id: first_tab.id.clone(),
        overlay: "none".into(),
        menu_open: false,
        top_h: 98.0,
        has_active_media: false,
        is_media_playing: false,
        is_default_browser: check_windows_default_browser(),
        available_update: None,
        update_check_status: String::new(),
        update_progress: None,
        detected_browsers: browser_import::scan_installed_browsers(),
        sari_messages: Vec::new(),
        sari_attachments: vec![],
        sari_loading: false,
        sari_status: String::new(),
        sari_live_steps: Vec::new(),
        sari_eta_secs: 0,
        sari_work_started_ms: 0,
        sari_persona: "femenina".into(),
        discord_state: discord_state.clone(),
        pending_cred_prompt: None,
        external_app_prompt: None,
        dismissed_app_hosts: vec![],
        protocol_cache: HashMap::new(),
        split_tab_id: None,
        is_maximized: false,
        is_fullscreen: false,
        status_message: None,
        download_progress: None,
        download_paused: Arc::new(AtomicBool::new(false)),
        download_cancelled: Arc::new(AtomicBool::new(false)),
        native_dl_done: Arc::new(AtomicBool::new(true)),
        native_dl_dest: None,
        captured_yt_streams: HashMap::new(),
        tab_scroll_y: HashMap::new(),
        tab_last_active_ms: HashMap::new(),
        dl_size_cache: HashMap::new(),
        ram_usage_mb: 0.0,
    }));

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    {
        let proxy_dc = proxy.clone();
        discord_rpc::spawn_discord_rpc_worker(discord_state.clone(), move || {
            let _ = proxy_dc.send_event(UserEvent::ListenTogetherSync {
                url: String::new(),
                current_time: 0.0,
                is_playing: false,
            });
        });
        music_api::start_music_server(discord_state.clone());
        if let Some(p) = state.lock().unwrap().persisted.profiles.iter().find(|p| !p.email.is_empty()) {
            let label = if !p.name.is_empty() { p.name.clone() } else { p.email.clone() };
            music_api::seed_account("youtube", &label);
            music_api::seed_account("ytmusic", &label);
        }
        // Register parrot:// custom URL protocol in HKCU so Discord "Escuchar juntos" opens Parrot directly
        std::thread::spawn(|| {
            use std::os::windows::process::CommandExt;
            const NO_WIN: u32 = 0x08000000;
            if let Ok(exe) = std::env::current_exe() {
                let exe_str = exe.to_string_lossy().to_string();
                let cmd_val = format!("\"{exe_str}\" \"%1\"");
                let _ = Command::new("reg.exe")
                    .args(["add", r"HKCU\Software\Classes\parrot", "/ve", "/d", "URL:Parrot Browser Protocol", "/f"])
                    .creation_flags(NO_WIN)
                    .output();
                let _ = Command::new("reg.exe")
                    .args(["add", r"HKCU\Software\Classes\parrot", "/v", "URL Protocol", "/d", "", "/f"])
                    .creation_flags(NO_WIN)
                    .output();
                let _ = Command::new("reg.exe")
                    .args(["add", r"HKCU\Software\Classes\parrot\shell\open\command", "/ve", "/d", &cmd_val, "/f"])
                    .creation_flags(NO_WIN)
                    .output();
            }
        });
    }

    {
        let proxy_rem = proxy.clone();
        remote::start_remote_servers(remote_shared.clone(), move |action| {
            let _ = proxy_rem.send_event(UserEvent::RemoteCmd(action));
        });
    }
    // Single-instance listener so external links opened via Windows default browser
    // open cleanly in a new tab inside this running Parrot window
    {
        let proxy_ext = proxy.clone();
        std::thread::spawn(move || {
            if let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:47819") {
                for mut stream in listener.incoming().flatten() {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                    let mut buf = [0u8; 4096];
                    if let Ok(n) = stream.read(&mut buf) {
                        let line = String::from_utf8_lossy(&buf[..n]).trim().to_string();
                        if let Some(url) = line.strip_prefix("OPEN ") {
                            let clean = url.trim().to_string();
                            if !clean.is_empty() {
                                let _ = proxy_ext.send_event(UserEvent::ExternalOpenUrl(clean));
                            }
                            let _ = stream.write_all(b"OK\n");
                        }
                    }
                }
            }
        });
    }

    let mut wb = WindowBuilder::new()
        .with_title("Parrot")
        .with_decorations(false)
        .with_resizable(true)
        .with_inner_size(LogicalSize::new(1280.0, 820.0));
    if let Some((px, py)) = cli_pos {
        wb = wb.with_position(PhysicalPosition::new(px, py));
    }
    if let Some(icon) = load_window_icon() {
        wb = wb.with_window_icon(Some(icon));
    }
    let window = wb.build(&event_loop).expect("No se pudo crear la ventana");

    let shell_html = shell_html::build_shell_html("", "", "");

    let (shell_rect, tab_rect, _dock_rect) = {
        let st = state.lock().unwrap();
        layout_bounds(&window, &st)
    };

    let proxy_shell = proxy.clone();
    let shell_html_arc: Arc<[u8]> = Arc::from(shell_html.into_bytes());
    static LOGO_PNG: &[u8] = include_bytes!("../assets/parrot_logo.png");
    static ADDOCK_PNG: &[u8] = include_bytes!("../assets/addocks_ext/icons/icon-128.png");
    static SARI_PNG: &[u8] = include_bytes!("../assets/sari_logo.png");
    let shell_wv = WebViewBuilder::new()
        .with_additional_browser_args(ram_optimizer::PARROT_WV2_BROWSER_ARGS)
        .with_custom_protocol("parrot".into(), move |_id, req| {
            let path = req.uri().path();
            if path.ends_with("/logo.png") {
                return wry::http::Response::builder()
                    .header("Content-Type", "image/png")
                    .header("Cache-Control", "public, max-age=31536000, immutable")
                    .body(std::borrow::Cow::Borrowed(LOGO_PNG))
                    .unwrap();
            }
            if path.ends_with("/addock.png") {
                return wry::http::Response::builder()
                    .header("Content-Type", "image/png")
                    .header("Cache-Control", "public, max-age=31536000, immutable")
                    .body(std::borrow::Cow::Borrowed(ADDOCK_PNG))
                    .unwrap();
            }
            if path.ends_with("/sari.png") {
                return wry::http::Response::builder()
                    .header("Content-Type", "image/png")
                    .header("Cache-Control", "public, max-age=31536000, immutable")
                    .body(std::borrow::Cow::Borrowed(SARI_PNG))
                    .unwrap();
            }
            wry::http::Response::builder()
                .header("Content-Type", "text/html; charset=utf-8")
                .body(std::borrow::Cow::Owned(shell_html_arc.to_vec()))
                .unwrap()
        })
        .with_url("http://parrot.localhost/shell.html")
        .with_transparent(true)
        .with_bounds(shell_rect)
        .with_ipc_handler(move |req| {
            let _ = proxy_shell.send_event(UserEvent::ShellIpc(req.body().to_string()));
        })
        .build_as_child(&window)
        .expect("No se pudo inicializar la interfaz de Parrot");

    // Put shell UI WebView permanently in Low Memory Target mode (~60% smaller V8/Blink cache footprint)
    ram_optimizer::set_webview_memory_low(&shell_wv);
    let wv2_browser_pid = ram_optimizer::browser_process_id(&shell_wv);
    let shell_hwnd = unsafe { GetWindow(window.hwnd() as _, GW_CHILD) };

    // RAM Optimization: O(1) Constant-RAM Virtualized Tab Engine (50+ tabs consume near-zero extra RAM!)
    let mut tab_webviews: HashMap<String, WebView> = HashMap::new();
    let mut popup_parents: HashMap<String, String> = HashMap::new();
    {
        let mut st = state.lock().unwrap();
        let active_id = st.active_tab_id.clone();
        let ua_prof = st.persisted.ua_profile.clone();
        let text_zoom = st.persisted.text_zoom;
        let boot_ms = ram_optimizer::now_ms();
        for t in &mut st.tabs {
            let is_internal = t.url == "parrot://newtab" || t.url == "parrot://settings" || t.url == "parrot://downloads" || t.url == "parrot://sari";
            if t.id != active_id {
                t.is_sleeping = !is_internal;
                continue;
            }
            if is_internal {
                continue;
            }
            let ua = ua_string(&ua_prof, &t.url, false);
            if let Some(wv) = create_tab_webview(&window, t, ua, &paths, proxy.clone(), tab_rect) {
                let _ = wv.zoom(text_zoom as f64 / 100.0);
                let _ = wv.set_visible(true);
                tab_webviews.insert(t.id.clone(), wv);
            }
        }
        st.tab_last_active_ms.insert(active_id, boot_ms);
        sync_shell(&shell_wv, &mut st, &paths);
    }
    ram_optimizer::trim_parrot_tree_working_set_async(wv2_browser_pid, 2400, true);

    // Periodic lightweight Memory Engine heartbeat (hibernates idle warm tabs & enforces <100 MB budget!)
    {
        let proxy_mem = proxy.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(4));
            let _ = proxy_mem.send_event(UserEvent::MemoryTick);
        });
    }

    // Background GitHub update check (notifies clearly in top banner & Información de Parrot like Android)
    let proxy_upd = proxy.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1800));
        if let Ok(Some(info)) = fetch_latest_release_info() {
            let _ = proxy_upd.send_event(UserEvent::UpdateAvailable(info));
        }
    });

    let _ = proxy.send_event(UserEvent::SyncUi);

    let mut last_shell_key = String::new();
    let mut last_tab_keys: HashMap<String, (bool, String)> = HashMap::new();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                let mut st = state.lock().unwrap();
                st.persisted.saved_session_urls = st
                    .tabs
                    .iter()
                    .filter(|t| !t.is_incognito && t.url != "parrot://settings" && !is_direct_download_url(&t.url))
                    .map(|t| t.url.clone())
                    .collect();
                save_persisted(&paths.state_file, &st.persisted);
                *control_flow = ControlFlow::Exit;
            }
            Event::WindowEvent { event: WindowEvent::Resized(_), .. } => {
                let is_min = window.is_minimized();
                let mut st = state.lock().unwrap();
                st.is_maximized = window.is_maximized();
                if is_min {
                    drop(st);
                    ram_optimizer::trim_parrot_tree_working_set_async(wv2_browser_pid, 200, true);
                } else {
                    let (sr, tr, _dr) = layout_bounds(&window, &st);
                    let _ = shell_wv.set_bounds(sr);
                    for wv in tab_webviews.values() {
                        let _ = wv.set_bounds(tr);
                    }
                }
            }
            Event::UserEvent(ue) => match ue {
                UserEvent::TabScroll { tab_id, scroll_y } => {
                    if scroll_y >= 0.0 {
                        state.lock().unwrap().tab_scroll_y.insert(tab_id, scroll_y);
                    }
                }
                UserEvent::TabLoading { tab_id, is_loading } => {
                    let changed = {
                        let mut st = state.lock().unwrap();
                        if let Some(t) = st.tabs.iter_mut().find(|t| t.id == tab_id) {
                            if t.is_loading != is_loading {
                                t.is_loading = is_loading;
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    };
                    if !is_loading {
                        if let Some(wv) = tab_webviews.get(&tab_id) {
                            ram_optimizer::set_webview_memory_low(wv);
                        }
                        ram_optimizer::trim_helpers_only_async(wv2_browser_pid);
                    }
                    if changed {
                        let _ = proxy.send_event(UserEvent::SyncUi);
                    }
                }
                UserEvent::MemoryTick => {
                    let is_min = window.is_minimized();
                    let mut evicted_any = false;
                    let mut refresh_settings_ui = false;
                    {
                        let mut st = state.lock().unwrap();
                        let now = ram_optimizer::now_ms();
                        let active_id = st.active_tab_id.clone();
                        let active_url = st
                            .tabs
                            .iter()
                            .find(|t| t.id == active_id)
                            .map(|t| t.url.clone())
                            .unwrap_or_default();
                        let is_internal_active = active_url == "parrot://settings"
                            || active_url == "parrot://newtab"
                            || active_url == "parrot://downloads"
                            || active_url == "parrot://sari";
                        if !is_internal_active && !is_min {
                            st.tab_last_active_ms.insert(active_id.clone(), now);
                        }
                        if st.persisted.memory_saver_enabled {
                            let split_id = st.split_tab_id.clone();
                            let bg_audio = st.persisted.background_playback_enabled;
                            let mut evict_ids: Vec<String> = Vec::new();
                            for id in tab_webviews.keys() {
                                let is_vis_active = !is_internal_active && !is_min && (id == &active_id || split_id.as_deref() == Some(id.as_str()));
                                if is_vis_active {
                                    continue;
                                }
                                let is_popup_linked = popup_parents.contains_key(id) || popup_parents.values().any(|p| p == id);
                                if is_popup_linked {
                                    continue;
                                }
                                let playing_audio = st
                                    .tabs
                                    .iter()
                                    .find(|t| &t.id == id)
                                    .map(|t| t.is_playing_audio && bg_audio)
                                    .unwrap_or(false);
                                if playing_audio {
                                    continue;
                                }
                                let last_ms = st.tab_last_active_ms.get(id).copied().unwrap_or(0);
                                // Evict inactive tabs after 2.5s idle (10s when minimized) for constant O(1) RAM even with 50-60 YouTube tabs!
                                let grace_ms = if id == &active_id && is_min { 10_000 } else { 2_500 };
                                if now.saturating_sub(last_ms) >= grace_ms {
                                    evict_ids.push(id.clone());
                                } else if let Some(wv) = tab_webviews.get(id) {
                                    ram_optimizer::suspend_webview(wv);
                                }
                            }
                            for eid in evict_ids {
                                tab_webviews.remove(&eid);
                                last_tab_keys.remove(&eid);
                                if let Some(t) = st.tabs.iter_mut().find(|t| t.id == eid) {
                                    t.is_sleeping = true;
                                }
                                evicted_any = true;
                            }
                        }
                        // Keep active tab & shell in Low Memory Target + enforce <80 MB adaptive Working Set budget!
                        if let Some(active_wv) = tab_webviews.get(&active_id) {
                            ram_optimizer::set_webview_memory_low(active_wv);
                        }
                        ram_optimizer::set_webview_memory_low(&shell_wv);
                        if active_url == "parrot://settings" {
                            st.ram_usage_mb = ram_optimizer::measure_parrot_tree_ram_mb(wv2_browser_pid);
                            refresh_settings_ui = true;
                        }
                    }
                    if evicted_any || is_min {
                        ram_optimizer::trim_parrot_tree_working_set_async(wv2_browser_pid, 60, false);
                    } else {
                        ram_optimizer::trim_helpers_only_async(wv2_browser_pid);
                    }
                    if evicted_any || refresh_settings_ui {
                        let _ = proxy.send_event(UserEvent::SyncUi);
                    }
                }
                UserEvent::SyncUi => {
                    // 1. Auto-wake active or split-view tab if it was hibernated (e.g. after closing a tab or switching)
                    let to_wake: Vec<(BrowserTab, String, i32, f64, Rect)> = {
                        let mut st = state.lock().unwrap();
                        let now = ram_optimizer::now_ms();
                        let active_id = st.active_tab_id.clone();
                        st.tab_last_active_ms.insert(active_id.clone(), now);
                        let split_id = st.split_tab_id.clone();
                        if let Some(ref sid) = split_id {
                            st.tab_last_active_ms.insert(sid.clone(), now);
                        }
                        let (_, tr, _) = layout_bounds(&window, &st);
                        let ua_prof = st.persisted.ua_profile.clone();
                        let zoom = st.persisted.text_zoom;
                        let scroll_map = st.tab_scroll_y.clone();
                        let mut list = Vec::new();
                        for t in st.tabs.iter_mut() {
                            let needed = t.id == active_id || split_id.as_deref() == Some(t.id.as_str());
                            let is_internal = t.url == "parrot://settings" || t.url == "parrot://newtab" || t.url == "parrot://downloads" || t.url == "parrot://sari";
                            if needed && !is_internal && !tab_webviews.contains_key(&t.id) {
                                t.is_sleeping = false;
                                let ua = ua_string(&ua_prof, &t.url, t.is_desktop).to_string();
                                let sy = scroll_map.get(&t.id).copied().unwrap_or(0.0);
                                list.push((t.clone(), ua, zoom, sy, tr));
                            }
                        }
                        list
                    };
                    for (tc, ua, zoom, sy, tr) in to_wake {
                        if let Some(wv) = create_tab_webview_with_scroll(&window, &tc, &ua, &paths, proxy.clone(), tr, sy) {
                            let _ = wv.zoom(zoom as f64 / 100.0);
                            ram_optimizer::set_webview_memory_low(&wv);
                            tab_webviews.insert(tc.id, wv);
                        }
                    }

                    // 2. Enforce O(1) Constant-RAM Tab Budget immediately (50+ tabs = max 1 active WebView + max 1 short-lived suspended tab!)
                    let mut did_evict_or_suspend = false;
                    {
                        let mut st = state.lock().unwrap();
                        if st.persisted.memory_saver_enabled {
                            let now = ram_optimizer::now_ms();
                            let active_id = st.active_tab_id.clone();
                            let active_url = st.tabs.iter().find(|t| t.id == active_id).map(|t| t.url.clone()).unwrap_or_default();
                            let is_internal_active = active_url == "parrot://settings" || active_url == "parrot://newtab" || active_url == "parrot://downloads" || active_url == "parrot://sari";
                            let split_id = st.split_tab_id.clone();
                            let bg_audio = st.persisted.background_playback_enabled;

                            let mut candidates: Vec<(String, u64)> = Vec::new();
                            for id in tab_webviews.keys() {
                                let is_vis = !is_internal_active && (id == &active_id || split_id.as_deref() == Some(id.as_str()));
                                if is_vis {
                                    if let Some(wv) = tab_webviews.get(id) {
                                        ram_optimizer::resume_webview(wv, true);
                                    }
                                    continue;
                                }
                                let is_popup_linked = popup_parents.contains_key(id) || popup_parents.values().any(|p| p == id);
                                let playing_audio = st.tabs.iter().find(|t| &t.id == id).map(|t| t.is_playing_audio && bg_audio).unwrap_or(false);
                                if is_popup_linked || playing_audio {
                                    continue;
                                }
                                let last_ms = st.tab_last_active_ms.get(id).copied().unwrap_or(0);
                                candidates.push((id.clone(), last_ms));
                            }
                            // Sort most-recently-active first: keep at most 1 suspended warm tab (<4s old), evict ALL others (#2..#50+) immediately!
                            candidates.sort_by(|a, b| b.1.cmp(&a.1));
                            for (idx, (cid, last_ms)) in candidates.into_iter().enumerate() {
                                if idx == 0 && now.saturating_sub(last_ms) < 4_000 {
                                    if let Some(wv) = tab_webviews.get(&cid) {
                                        ram_optimizer::suspend_webview(wv);
                                        did_evict_or_suspend = true;
                                    }
                                } else {
                                    tab_webviews.remove(&cid);
                                    last_tab_keys.remove(&cid);
                                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == cid) {
                                        t.is_sleeping = true;
                                    }
                                    did_evict_or_suspend = true;
                                }
                            }
                        }
                    }
                    if did_evict_or_suspend {
                        ram_optimizer::trim_parrot_tree_working_set_async(wv2_browser_pid, 120, false);
                    }

                    let mut st = state.lock().unwrap();
                    let (sr, tr, _dr) = layout_bounds(&window, &st);
                    let sr_k = format!("{:?}", sr);
                    if sr_k != last_shell_key {
                        last_shell_key = sr_k;
                        let _ = shell_wv.set_bounds(sr);
                    }
                    let active_url = st
                        .tabs
                        .iter()
                        .find(|t| t.id == st.active_tab_id)
                        .map(|t| t.url.clone())
                        .unwrap_or_default();
                    let is_internal_tab = active_url == "parrot://settings" || active_url == "parrot://newtab" || active_url == "parrot://downloads" || active_url == "parrot://sari";
                    let hide_tabs = st.overlay != "none" || is_internal_tab;
                    let split_id = st.split_tab_id.clone().filter(|sid| sid != &st.active_tab_id && tab_webviews.contains_key(sid));
                    let phys = window.inner_size();
                    let scale = window.scale_factor();
                    let top_h = (st.top_h.max(84.0) * scale).round() as u32;
                    let full_shell = st.overlay != "none" || st.menu_open || is_internal_tab;
                    let sidebar_w = if st.persisted.vertical_tabs && !full_shell { (224.0 * scale).round() as u32 } else { 0 };
                    let avail_w = phys.width.saturating_sub(sidebar_w).max(200);
                    let avail_h = phys.height.saturating_sub(top_h).max(100);
                    for (id, wv) in &tab_webviews {
                        if let Some(ref sid) = split_id {
                            let is_left = id == &st.active_tab_id;
                            let is_right = id == sid;
                            let show_tab = !hide_tabs && (is_left || is_right);
                            let r = if show_tab {
                                let half_w = (avail_w / 2).saturating_sub(2).max(100);
                                let rx = if is_left { sidebar_w as i32 } else { (sidebar_w + half_w + 4) as i32 };
                                Rect {
                                    position: PhysicalPosition::new(rx, top_h as i32).into(),
                                    size: PhysicalSize::new(half_w, avail_h).into(),
                                }
                            } else {
                                tr
                            };
                            let rk = format!("{:?}", r);
                            let prev = last_tab_keys.get(id).cloned();
                            if prev.as_ref().map(|p| p.0) != Some(show_tab) || (show_tab && prev.as_ref().map(|p| &p.1) != Some(&rk)) {
                                if show_tab {
                                    let _ = wv.set_bounds(r);
                                }
                                let _ = wv.set_visible(show_tab);
                                last_tab_keys.insert(id.clone(), (show_tab, rk));
                            }
                        } else {
                            let show_tab = !hide_tabs && id == &st.active_tab_id;
                            let rk = format!("{:?}", tr);
                            let prev = last_tab_keys.get(id).cloned();
                            if prev.as_ref().map(|p| p.0) != Some(show_tab) || (show_tab && prev.as_ref().map(|p| &p.1) != Some(&rk)) {
                                if show_tab {
                                    let _ = wv.set_bounds(tr);
                                }
                                let _ = wv.set_visible(show_tab);
                                last_tab_keys.insert(id.clone(), (show_tab, rk));
                            }
                        }
                    }
                    if !shell_hwnd.is_null() {
                        unsafe {
                            let z = if full_shell { HWND_TOP } else if st.persisted.vertical_tabs { HWND_BOTTOM } else { HWND_TOP };
                            if full_shell || st.persisted.vertical_tabs {
                                SetWindowPos(shell_hwnd, z, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                            }
                        }
                    }
                    let show_dock = st.persisted.show_media_dock && is_media_site(&active_url) && !full_shell;
                    if let Some(active_wv) = tab_webviews.get(&st.active_tab_id) {
                        let bg_on = st.persisted.background_playback_enabled;
                        let _ = active_wv.evaluate_script(&format!(
                            "if(window.__parrotSyncMediaFabs)window.__parrotSyncMediaFabs({show_dock},{bg_on});"
                        ));
                    }
                    if false && full_shell && !shell_hwnd.is_null() {
                        unsafe {
                            SetWindowPos(
                                shell_hwnd,
                                std::ptr::null_mut(),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                    sync_shell(&shell_wv, &mut st, &paths);
                    st.status_message = None;
                }
                UserEvent::Toast(msg) => {
                    state.lock().unwrap().status_message = Some(msg);
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::UpdateAvailable(info) => {
                    let mut st = state.lock().unwrap();
                    st.update_check_status = format!("Nueva versión disponible: v{}", info.version);
                    st.available_update = Some(info);
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::UpdateCheckStatus(msg) => {
                    state.lock().unwrap().update_check_status = msg;
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::SariAttachProgress(msg) => {
                    state.lock().unwrap().sari_status = msg;
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::SariAttachmentsAdded(items) => {
                    let mut st = state.lock().unwrap();
                    st.sari_attachments.extend(items);
                    st.sari_status.clear();
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::SariWorkProgress(label, steps, eta) => {
                    let mut st = state.lock().unwrap();
                    st.sari_status = label;
                    st.sari_live_steps = steps;
                    st.sari_eta_secs = eta;
                    drop(st);
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::SariReplyReady(res, pre_tts_b64) => {
                    let mut st = state.lock().unwrap();
                    st.sari_loading = false;
                    st.sari_status.clear();
                    st.sari_live_steps.clear();
                    st.sari_eta_secs = 0;
                    st.sari_work_started_ms = 0;
                    match res {
                        Ok(reply) => {
                            let spoken = reply.text.clone();
                            let pending_actions = reply.actions.clone();
                            st.sari_messages.push(sari_ai::SariMessage {
                                role: "assistant".into(),
                                content: reply.text,
                                attachments: vec![],
                                generated_files: reply.generated_files,
                                work_steps: reply.work_steps,
                                total_ms: reply.total_ms,
                            });
                            drop(st);
                            for act in pending_actions {
                                execute_sari_desktop_action(act, &proxy);
                            }
                            let spoken_js = serde_json::to_string(&spoken).unwrap_or_else(|_| "\"\"".into());
                            let tts_js = match pre_tts_b64 {
                                Some(ref b) => serde_json::to_string(b).unwrap_or_else(|_| "null".into()),
                                None => "null".into(),
                            };
                            let _ = shell_wv.evaluate_script(&format!(
                                "if(window.onSariAssistantReply)window.onSariAssistantReply({spoken_js},{tts_js});"
                            ));
                        }
                        Err(err) => {
                            st.sari_messages.push(sari_ai::SariMessage {
                                role: "assistant".into(),
                                content: err,
                                attachments: vec![],
                                generated_files: vec![],
                                work_steps: vec![],
                                total_ms: 0,
                            });
                        }
                    }
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::SariDictationReady(txt) => {
                    let js_arg = serde_json::to_string(&txt).unwrap_or_else(|_| "\"\"".into());
                    let _ = shell_wv.evaluate_script(&format!(
                        "if(window.onSariDictationReady)window.onSariDictationReady({js_arg});"
                    ));
                }
                UserEvent::SariVoiceCallUtterance { text, include_page, study_mode, camera_img } => {
                    let prompt = text.trim().to_string();
                    if !prompt.is_empty() {
                        let js_sub = serde_json::to_string(&prompt).unwrap_or_else(|_| "\"\"".into());
                        let _ = shell_wv.evaluate_script(&format!(
                            "if(window.onSariUserSpoke)window.onSariUserSpoke({js_sub});"
                        ));
                        let (hist_snap, atts_snap, persona, page_ctx) = {
                            let mut st = state.lock().unwrap();
                            let att_names: Vec<String> = st.sari_attachments.iter().map(|a| a.name.clone()).collect();
                            let atts = std::mem::take(&mut st.sari_attachments);
                            let hist = st.sari_messages.clone();
                            st.sari_messages.push(sari_ai::SariMessage {
                                role: "user".into(),
                                content: prompt.clone(),
                                attachments: att_names,
                                generated_files: vec![],
                                work_steps: vec![],
                                total_ms: 0,
                            });
                            st.sari_loading = true;
                            st.sari_status = "Respondiendo en llamada...".into();
                            st.sari_live_steps.clear();
                            st.sari_eta_secs = 2;
                            st.sari_work_started_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                            let pctx = if include_page {
                                let active = st.tabs.iter().find(|t| t.id == st.active_tab_id);
                                active.map(|t| format!("Título: {}\nURL: {}", t.title, t.url)).unwrap_or_default()
                            } else {
                                String::new()
                            };
                            (hist, atts, st.sari_persona.clone(), pctx)
                        };
                        let _ = proxy.send_event(UserEvent::SyncUi);
                        let p = proxy.clone();
                        let p_prog = proxy.clone();
                        let out_dir = paths.downloads_dir.join("Sari");
                        std::thread::spawn(move || {
                            let res = sari_ai::chat_with_sari(
                                &hist_snap,
                                &prompt,
                                &persona,
                                &page_ctx,
                                &atts_snap,
                                &out_dir,
                                true,
                                study_mode,
                                camera_img.as_deref(),
                                |lbl, steps, eta| {
                                    let _ = p_prog.send_event(UserEvent::SariWorkProgress(lbl, steps, eta));
                                },
                            );
                            let pre_tts = res
                                .as_ref()
                                .ok()
                                .and_then(|r| sari_ai::synthesize_sari_voice_mp3(&r.text, &persona))
                                .map(|bytes| base64_encode(&bytes));
                            let _ = p.send_event(UserEvent::SariReplyReady(res, pre_tts));
                        });
                    }
                }
                UserEvent::SariTtsReady(b64_opt) => {
                    let arg = match b64_opt {
                        Some(b) => serde_json::to_string(&b).unwrap_or_else(|_| "null".into()),
                        None => "null".into(),
                    };
                    let _ = shell_wv.evaluate_script(&format!(
                        "if(window.onSariTtsAudio)window.onSariTtsAudio({arg});"
                    ));
                }
                UserEvent::UpdateProgress(prog) => {
                    state.lock().unwrap().update_progress = prog;
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::ToggleFullscreen => {
                    let entering = window.fullscreen().is_none();
                    if entering {
                        window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                    } else {
                        window.set_fullscreen(None);
                    }
                    {
                        let mut st = state.lock().unwrap();
                        st.is_fullscreen = entering;
                    }
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::WebFullscreenChanged(entering) => {
                    if entering {
                        if window.fullscreen().is_none() {
                            window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                        }
                    } else if window.fullscreen().is_some() {
                        window.set_fullscreen(None);
                    }
                    {
                        let mut st = state.lock().unwrap();
                        st.is_fullscreen = entering;
                        if entering {
                            st.menu_open = false;
                            st.overlay = "none".into();
                        }
                    }
                    let (sr, tr, _) = {
                        let st = state.lock().unwrap();
                        layout_bounds(&window, &st)
                    };
                    let _ = shell_wv.set_bounds(sr);
                    let active_id = state.lock().unwrap().active_tab_id.clone();
                    if let Some(wv) = tab_webviews.get(&active_id) {
                        let _ = wv.set_bounds(tr);
                    }
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::ToggleBgAudio => {
                    let enabled = {
                        let mut st = state.lock().unwrap();
                        st.persisted.background_playback_enabled = !st.persisted.background_playback_enabled;
                        save_persisted(&paths.state_file, &st.persisted);
                        st.status_message = Some(if st.persisted.background_playback_enabled {
                            "Reproducción en segundo plano activada".into()
                        } else {
                            "Reproducción en segundo plano desactivada".into()
                        });
                        st.persisted.background_playback_enabled
                    };
                    let _ = enabled;
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::TogglePip => {
                    let tid = state.lock().unwrap().active_tab_id.clone();
                    if let Some(wv) = tab_webviews.get(&tid) {
                        let _ = wv.evaluate_script(
                            "(async function(){try{if(document.pictureInPictureElement){await document.exitPictureInPicture();return;}var v=Array.from(document.querySelectorAll('video')).find(function(x){return x.readyState>=2;})||document.querySelector('video');if(v&&v.requestPictureInPicture){await v.requestPictureInPicture();}}catch(e){}})();"
                        );
                    }
                }
                UserEvent::TabMediaMeta { tab_id, url, title, artist, thumbnail, current_time, duration, is_playing, is_muted, volume } => {
                    let is_active = state.lock().unwrap().active_tab_id == tab_id;
                    if is_active || is_playing {
                        let platform = discord_rpc::detect_media_platform(&url);
                        let (host_room, should_broadcast) = {
                            let mut ds = discord_state.lock().unwrap();
                            let changed = ds.now_playing.url != url
                                || ds.now_playing.is_playing != is_playing
                                || (ds.now_playing.current_time - current_time).abs() > 4.5;
                            ds.now_playing = discord_rpc::NowPlayingInfo {
                                url: url.clone(),
                                title: title.clone(),
                                artist: artist.clone(),
                                platform: platform.clone(),
                                thumbnail: thumbnail.clone(),
                                current_time,
                                duration,
                                is_playing,
                            };
                            (if ds.room_role == "host" { ds.room_code.clone() } else { String::new() }, changed)
                        };
                        if !host_room.is_empty() && should_broadcast && !url.is_empty() {
                            discord_rpc::publish_room_event(
                                &host_room,
                                json!({
                                    "type": "sync",
                                    "url": url,
                                    "title": title,
                                    "artist": artist,
                                    "platform": platform,
                                    "currentTime": current_time,
                                    "duration": duration,
                                    "isPlaying": is_playing
                                }),
                            );
                        }
                        if let Ok(mut sh) = remote_shared.lock() {
                            sh.media.tab_url = url;
                            sh.media.tab_title = title.clone();
                            sh.media.title = title;
                            sh.media.artist = artist;
                            sh.media.thumbnail = thumbnail;
                            sh.media.current_time = current_time;
                            sh.media.duration = duration;
                            sh.media.is_playing = is_playing;
                            sh.media.is_muted = is_muted;
                            sh.media.volume = volume;
                        }
                    }
                }
                UserEvent::ListenTogetherSync { url, current_time, is_playing } => {
                    if !url.is_empty() {
                        let active_id = state.lock().unwrap().active_tab_id.clone();
                        let cur_url = state.lock().unwrap().tabs.iter().find(|t| t.id == active_id).map(|t| t.url.clone()).unwrap_or_default();
                        if cur_url != url {
                            let _ = proxy.send_event(UserEvent::ExternalOpenUrl(url));
                        } else if let Some(wv) = tab_webviews.get(&active_id) {
                            let js = format!(
                                "(function(){{var m=document.querySelector('video,audio');if(m){{if(Math.abs(m.currentTime-({current_time}))>2.5)m.currentTime={current_time};if({is_playing}){{if(m.paused)m.play().catch(function(){{}});}}else{{if(!m.paused)m.pause();}}}}}})();"
                            );
                            let _ = wv.evaluate_script(&js);
                        }
                    }
                }
                UserEvent::OmniboxSuggestionsReady { query, items } => {
                    let q_js = serde_json::to_string(&query).unwrap_or_else(|_| "\"\"".into());
                    let arr_js = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
                    let _ = shell_wv.evaluate_script(&format!(
                        "window.onOmniboxSearchSuggestions&&window.onOmniboxSearchSuggestions({q_js},{arr_js});"
                    ));
                }
                UserEvent::ExternalOpenUrl(raw_url) => {
                    // Handle parrot://listen?room=PARROT-XXXX&url=... and parrot://open?url=...
                    let mut url = raw_url.clone();
                    if raw_url.to_lowercase().starts_with("parrot://listen") {
                        let query = raw_url.splitn(2, '?').nth(1).unwrap_or("");
                        let mut room_code = String::new();
                        let mut target_u = String::new();
                        for pair in query.split('&') {
                            let mut kv = pair.splitn(2, '=');
                            let k = kv.next().unwrap_or("");
                            let v = kv.next().unwrap_or("");
                            let dec = url_decode_simple(v);
                            if k == "room" { room_code = dec.trim().to_uppercase(); }
                            else if k == "url" { target_u = dec.trim().to_string(); }
                        }
                        if !room_code.is_empty() {
                            let who = state.lock().unwrap().persisted.profiles.first().map(|p| p.name.clone()).unwrap_or_else(|| "Amigo en Parrot".into());
                            {
                                let mut ds = discord_state.lock().unwrap();
                                ds.room_code = room_code.clone();
                                ds.room_role = "guest".into();
                                ds.room_status = format!("Solicitud enviada a {room_code} · esperando aprobación...");
                            }
                            let req_id = format!("req_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0));
                            discord_rpc::publish_room_event(&room_code, json!({ "type": "join_req", "id": req_id, "from": who }));
                            let ds_c = discord_state.clone();
                            let p_c = proxy.clone();
                            let code_c = room_code.clone();
                            discord_rpc::spawn_room_listener(room_code, ds_c.clone(), move |ev| {
                                match ev["type"].as_str().unwrap_or("") {
                                    "join_accepted" => {
                                        ds_c.lock().unwrap().room_status = format!("Conectado a sala {code_c} · Escuchando juntos");
                                        let u = ev["url"].as_str().unwrap_or("").to_string();
                                        let ct = ev["current_time"].as_f64().unwrap_or(0.0);
                                        let playing = ev["is_playing"].as_bool().unwrap_or(true);
                                        if !u.is_empty() {
                                            let _ = p_c.send_event(UserEvent::ListenTogetherSync { url: u, current_time: ct, is_playing: playing });
                                        }
                                    }
                                    "sync" => {
                                        let u = ev["url"].as_str().unwrap_or("").to_string();
                                        let ct = ev["current_time"].as_f64().unwrap_or(0.0);
                                        let playing = ev["is_playing"].as_bool().unwrap_or(true);
                                        if !u.is_empty() {
                                            let _ = p_c.send_event(UserEvent::ListenTogetherSync { url: u, current_time: ct, is_playing: playing });
                                        }
                                    }
                                    _ => {}
                                }
                            });
                            let _ = shell_wv.evaluate_script("openSettingsSection&&openSettingsSection('discord');");
                            let _ = proxy.send_event(UserEvent::SyncUi);
                            if target_u.is_empty() {
                                return;
                            }
                            url = target_u;
                        } else {
                            let _ = shell_wv.evaluate_script("openSettingsSection&&openSettingsSection('discord');");
                            return;
                        }
                    } else if raw_url.to_lowercase().starts_with("parrot://open") {
                        let query = raw_url.splitn(2, '?').nth(1).unwrap_or("");
                        for pair in query.split('&') {
                            let mut kv = pair.splitn(2, '=');
                            if kv.next() == Some("url") {
                                let dec = url_decode_simple(kv.next().unwrap_or(""));
                                if dec.starts_with("http://") || dec.starts_with("https://") {
                                    url = dec;
                                }
                            }
                        }
                    }
                    let new_id = format!(
                        "tab-{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0)
                    );
                    let new_tab = BrowserTab {
                        id: new_id.clone(),
                        title: url.clone(),
                        url: url.clone(),
                        is_incognito: false,
                        is_desktop: false,
                        is_loading: true,
                        is_pinned: false,
                        is_muted: false,
                        is_playing_audio: false,
                        favicon: String::new(),
                        group_id: None,
                        is_sleeping: false,
                    };
                    let (ua, tr, zoom) = {
                        let mut st = state.lock().unwrap();
                        st.tabs.push(new_tab.clone());
                        st.active_tab_id = new_id.clone();
                        st.overlay = "none".into();
                        st.menu_open = false;
                        let ua = ua_string(&st.persisted.ua_profile, &url, false).to_string();
                        let (_, tr, _) = layout_bounds(&window, &st);
                        (ua, tr, st.persisted.text_zoom)
                    };
                    if let Some(wv) = create_tab_webview(&window, &new_tab, &ua, &paths, proxy.clone(), tr) {
                        let _ = wv.zoom(zoom as f64 / 100.0);
                        for (tid, existing) in tab_webviews.iter() {
                            let _ = existing.set_visible(tid == &new_id);
                        }
                        tab_webviews.insert(new_id.clone(), wv);
                    }
                    window.set_minimized(false);
                    window.set_focus();
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::PopupWindowRequested { req_id, parent_tab_id, url } => {
                    let pending = PENDING_POPUPS.with(|cell| cell.borrow_mut().remove(&req_id));
                    let display_url = if url.trim().is_empty() { "about:blank".to_string() } else { url.clone() };
                    let new_id = format!(
                        "tab-pop-{}-{}",
                        req_id,
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0)
                    );
                    let is_incognito = {
                        let st = state.lock().unwrap();
                        st.tabs
                            .iter()
                            .find(|t| t.id == parent_tab_id)
                            .map(|t| t.is_incognito)
                            .unwrap_or(false)
                    };
                    let new_tab = BrowserTab {
                        id: new_id.clone(),
                        title: if display_url == "about:blank" { "Cargando...".into() } else { display_url.clone() },
                        url: display_url.clone(),
                        is_incognito,
                        is_desktop: false,
                        is_loading: true,
                        is_pinned: false,
                        is_muted: false,
                        is_playing_audio: false,
                        favicon: String::new(),
                        group_id: None,
                        is_sleeping: false,
                    };
                    let (ua, tr, zoom) = {
                        let mut st = state.lock().unwrap();
                        st.tabs.push(new_tab.clone());
                        st.active_tab_id = new_id.clone();
                        st.overlay = "none".into();
                        st.menu_open = false;
                        let ua = ua_string(&st.persisted.ua_profile, &display_url, false).to_string();
                        let (_, tr, _) = layout_bounds(&window, &st);
                        (ua, tr, st.persisted.text_zoom)
                    };
                    // Create child WebView WITHOUT initial Navigate("about:blank") so SetNewWindow links window.opener & navigates cleanly!
                    if let Some(wv) = create_tab_webview_ext(&window, &new_tab, &ua, &paths, proxy.clone(), tr, true, 0.0) {
                        let _ = wv.zoom(zoom as f64 / 100.0);
                        for (tid, existing) in tab_webviews.iter() {
                            let _ = existing.set_visible(tid == &new_id);
                        }
                        let _ = wv.set_visible(true);
                        if let Some((args, deferral)) = pending {
                            unsafe {
                                let linked = wv
                                    .controller()
                                    .CoreWebView2()
                                    .and_then(|new_core| args.SetNewWindow(&new_core))
                                    .is_ok();
                                let _ = args.SetHandled(true);
                                let _ = deferral.Complete();
                                if !linked && display_url != "about:blank" {
                                    let _ = wv.load_url(&display_url);
                                }
                            }
                        } else if display_url != "about:blank" {
                            let _ = wv.load_url(&display_url);
                        }
                        tab_webviews.insert(new_id.clone(), wv);
                        popup_parents.insert(new_id.clone(), parent_tab_id);
                        if display_url.starts_with("http://") || display_url.starts_with("https://") {
                            let p_chk = proxy.clone();
                            let tid_chk = new_id.clone();
                            let fb_chk = display_url.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(std::time::Duration::from_millis(650));
                                let _ = p_chk.send_event(UserEvent::VerifyPopupLoaded {
                                    tab_id: tid_chk,
                                    fallback_url: fb_chk,
                                });
                            });
                        }
                    } else if let Some((args, deferral)) = pending {
                        unsafe {
                            let _ = args.SetHandled(true);
                            let _ = deferral.Complete();
                        }
                    }
                    window.set_minimized(false);
                    window.set_focus();
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::OpenLinkInParrotTab { parent_tab_id, url } => {
                    let clean_url = url.trim().to_string();
                    if clean_url.is_empty() {
                        return;
                    }
                    let new_id = format!(
                        "tab-{}",
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0)
                    );
                    let is_incognito = {
                        let st = state.lock().unwrap();
                        st.tabs
                            .iter()
                            .find(|t| t.id == parent_tab_id)
                            .map(|t| t.is_incognito)
                            .unwrap_or(false)
                    };
                    let new_tab = BrowserTab {
                        id: new_id.clone(),
                        title: clean_url.clone(),
                        url: clean_url.clone(),
                        is_incognito,
                        is_desktop: false,
                        is_loading: true,
                        is_pinned: false,
                        is_muted: false,
                        is_playing_audio: false,
                        favicon: String::new(),
                        group_id: None,
                        is_sleeping: false,
                    };
                    let (ua, sr, tr, zoom) = {
                        let mut st = state.lock().unwrap();
                        st.tabs.push(new_tab.clone());
                        st.active_tab_id = new_id.clone();
                        st.overlay = "none".into();
                        st.menu_open = false;
                        let ua = ua_string(&st.persisted.ua_profile, &clean_url, false).to_string();
                        let (sr, tr, _) = layout_bounds(&window, &st);
                        (ua, sr, tr, st.persisted.text_zoom)
                    };
                    let _ = shell_wv.set_bounds(sr);
                    if let Some(wv) = create_tab_webview(&window, &new_tab, &ua, &paths, proxy.clone(), tr) {
                        let _ = wv.zoom(zoom as f64 / 100.0);
                        for (tid, existing) in tab_webviews.iter() {
                            let _ = existing.set_visible(tid == &new_id);
                        }
                        let _ = wv.set_visible(true);
                        tab_webviews.insert(new_id.clone(), wv);
                        popup_parents.insert(new_id.clone(), parent_tab_id);
                    }
                    window.set_minimized(false);
                    window.set_focus();
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::VerifyPopupLoaded { tab_id, fallback_url } => {
                    if let Some(wv) = tab_webviews.get(&tab_id) {
                        let needs_fallback = unsafe {
                            wv.controller()
                                .CoreWebView2()
                                .ok()
                                .and_then(|c| {
                                    let mut s_ptr = PWSTR::null();
                                    c.Source(&mut s_ptr).ok().map(|_| take_pwstr(s_ptr))
                                })
                                .map(|src| src.trim().is_empty() || src == "about:blank")
                                .unwrap_or(false)
                        };
                        if needs_fallback {
                            let _ = wv.load_url(&fallback_url);
                        }
                    }
                }
                UserEvent::TabWindowCloseRequested(close_tid) => {
                    let parent_opt = popup_parents.remove(&close_tid);
                    let next_active = {
                        let mut st = state.lock().unwrap();
                        if st.tabs.len() <= 1 {
                            None
                        } else {
                            st.tabs.retain(|t| t.id != close_tid);
                            if st.active_tab_id == close_tid {
                                let preferred = parent_opt
                                    .filter(|pid| st.tabs.iter().any(|t| &t.id == pid))
                                    .or_else(|| st.tabs.last().map(|t| t.id.clone()));
                                if let Some(ref p) = preferred {
                                    st.active_tab_id = p.clone();
                                }
                            }
                            Some(st.active_tab_id.clone())
                        }
                    };
                    if let Some(active_id) = next_active {
                        tab_webviews.remove(&close_tid);
                        for (tid, wv) in tab_webviews.iter() {
                            let _ = wv.set_visible(tid == &active_id);
                        }
                        let _ = proxy.send_event(UserEvent::SyncUi);
                    }
                }
                UserEvent::RemoteCmd(action) => {
                    // Find media-playing tab first, otherwise active tab
                    let target_tid = {
                        let st = state.lock().unwrap();
                        st.tabs.iter()
                            .find(|t| t.is_playing_audio || is_media_site(&t.url))
                            .map(|t| t.id.clone())
                            .unwrap_or_else(|| st.active_tab_id.clone())
                    };
                    match action {
                        remote::RemoteAction::ClientConnected(who) => {
                            state.lock().unwrap().status_message = Some(format!("Control Remoto conectado: {who}"));
                            let _ = proxy.send_event(UserEvent::SyncUi);
                        }
                        remote::RemoteAction::NotchEvent(ev) => {
                            let js = build_remote_notch_js(&ev);
                            let clear_js = "var h=document.getElementById('__parrot_remote_notch_host');if(h)h.remove();";
                            let (active_tid, full_shell) = {
                                let st = state.lock().unwrap();
                                let is_internal = st.tabs.iter()
                                    .find(|t| t.id == st.active_tab_id)
                                    .map(|t| t.url == "parrot://settings" || t.url == "parrot://newtab" || t.url == "parrot://downloads" || t.url == "parrot://sari")
                                    .unwrap_or(false);
                                (st.active_tab_id.clone(), st.overlay != "none" || st.menu_open || is_internal)
                            };
                            if !full_shell {
                                if let Some(wv) = tab_webviews.get(&active_tid) {
                                    let _ = shell_wv.evaluate_script(clear_js);
                                    let _ = wv.evaluate_script(&js);
                                } else {
                                    let _ = shell_wv.evaluate_script(&js);
                                }
                            } else {
                                if let Some(wv) = tab_webviews.get(&active_tid) {
                                    let _ = wv.evaluate_script(clear_js);
                                }
                                let _ = shell_wv.evaluate_script(&js);
                            }
                        }
                        remote::RemoteAction::PlayPause => {
                            if let Some(wv) = tab_webviews.get(&target_tid) {
                                let _ = wv.evaluate_script("(function(){var m=document.querySelector('video,audio');if(m){if(m.paused)m.play();else m.pause();}else{var b=document.querySelector('.ytp-play-button,ytmusic-player-bar #play-pause-button,[aria-label*=\"Play\"],[aria-label*=\"Reproducir\"]');if(b)b.click();}})()");
                            }
                        }
                        remote::RemoteAction::Next => {
                            if let Some(wv) = tab_webviews.get(&target_tid) {
                                let _ = wv.evaluate_script(r#"(function(){
                                  var b = document.querySelector('ytmusic-player-bar .next-button, .ytp-next-button:not([aria-disabled="true"]), button[data-testid="control-button-skip-forward"], button[aria-label*="Siguiente"], button[aria-label*="Next"]');
                                  if (b && b.offsetParent !== null) { b.click(); return; }
                                  var upNext = document.querySelector('ytd-compact-video-renderer a#thumbnail[href*="/watch"], ytd-watch-next-secondary-results-renderer a#thumbnail[href*="/watch"], a.yt-lockup-view-model-wiz__content-image[href*="/watch"]');
                                  if (upNext && upNext.href) { location.href = upNext.href; return; }
                                  document.dispatchEvent(new KeyboardEvent('keydown', {key:'N', code:'KeyN', shiftKey:true, keyCode:78, bubbles:true}));
                                })()"#);
                            }
                        }
                        remote::RemoteAction::Prev => {
                            if let Some(wv) = tab_webviews.get(&target_tid) {
                                let _ = wv.evaluate_script(r#"(function(){
                                  var m = document.querySelector('video,audio');
                                  if (m && isFinite(m.currentTime) && m.currentTime > 4) { m.currentTime = 0; return; }
                                  var b = document.querySelector('ytmusic-player-bar .previous-button, .ytp-prev-button:not([aria-disabled="true"]), button[data-testid="control-button-skip-back"], button[aria-label*="Anterior"], button[aria-label*="Previous"]');
                                  if (b && b.offsetParent !== null) { b.click(); return; }
                                  if (history.length > 1) { history.back(); return; }
                                  if (m) m.currentTime = 0;
                                })()"#);
                            }
                        }
                        remote::RemoteAction::MouseMove(dx, dy) => {
                            unsafe {
                                let mut pt = POINT { x: 0, y: 0 };
                                if GetCursorPos(&mut pt) != 0 {
                                    SetCursorPos(pt.x + dx, pt.y + dy);
                                }
                            }
                        }
                        remote::RemoteAction::MouseClick(right) => {
                            unsafe {
                                if right {
                                    mouse_event(MOUSEEVENTF_RIGHTDOWN, 0, 0, 0, 0);
                                    mouse_event(MOUSEEVENTF_RIGHTUP, 0, 0, 0, 0);
                                } else {
                                    mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
                                    mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
                                }
                            }
                        }
                        remote::RemoteAction::MouseScroll(dy) => {
                            unsafe {
                                mouse_event(MOUSEEVENTF_WHEEL, 0, 0, dy, 0);
                            }
                        }
                        remote::RemoteAction::KeyNav(k) => {
                            unsafe {
                                match k.as_str() {
                                    "up" => {
                                        keybd_event(VK_UP as u8, 0, 0, 0);
                                        keybd_event(VK_UP as u8, 0, KEYEVENTF_KEYUP, 0);
                                    }
                                    "down" => {
                                        keybd_event(VK_DOWN as u8, 0, 0, 0);
                                        keybd_event(VK_DOWN as u8, 0, KEYEVENTF_KEYUP, 0);
                                    }
                                    "left" => {
                                        keybd_event(VK_LEFT as u8, 0, 0, 0);
                                        keybd_event(VK_LEFT as u8, 0, KEYEVENTF_KEYUP, 0);
                                    }
                                    "right" => {
                                        keybd_event(VK_RIGHT as u8, 0, 0, 0);
                                        keybd_event(VK_RIGHT as u8, 0, KEYEVENTF_KEYUP, 0);
                                    }
                                    "tab" => {
                                        keybd_event(VK_TAB as u8, 0, 0, 0);
                                        keybd_event(VK_TAB as u8, 0, KEYEVENTF_KEYUP, 0);
                                    }
                                    "shift_tab" => {
                                        keybd_event(VK_SHIFT as u8, 0, 0, 0);
                                        keybd_event(VK_TAB as u8, 0, 0, 0);
                                        keybd_event(VK_TAB as u8, 0, KEYEVENTF_KEYUP, 0);
                                        keybd_event(VK_SHIFT as u8, 0, KEYEVENTF_KEYUP, 0);
                                    }
                                    "enter" => {
                                        keybd_event(VK_RETURN as u8, 0, 0, 0);
                                        keybd_event(VK_RETURN as u8, 0, KEYEVENTF_KEYUP, 0);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        remote::RemoteAction::SeekRel(delta) => {
                            if let Some(wv) = tab_webviews.get(&target_tid) {
                                let _ = wv.evaluate_script(&format!("(function(){{var m=document.querySelector('video,audio');if(m&&isFinite(m.duration)){{m.currentTime=Math.max(0,Math.min(m.duration,m.currentTime+({delta})));}}}})()"));
                            }
                        }
                        remote::RemoteAction::SeekTo(time) => {
                            if let Some(wv) = tab_webviews.get(&target_tid) {
                                let _ = wv.evaluate_script(&format!("(function(){{var m=document.querySelector('video,audio');if(m&&isFinite(m.duration)){{m.currentTime=Math.max(0,Math.min(m.duration,{time}));}}}})()"));
                            }
                        }
                        remote::RemoteAction::ToggleMute => {
                            if let Some(wv) = tab_webviews.get(&target_tid) {
                                let _ = wv.evaluate_script("(function(){document.querySelectorAll('video,audio').forEach(function(m){m.muted=!m.muted;});})()");
                            }
                        }
                        remote::RemoteAction::SetVolume(vol) => {
                            if let Some(wv) = tab_webviews.get(&target_tid) {
                                let _ = wv.evaluate_script(&format!("(function(){{document.querySelectorAll('video,audio').forEach(function(m){{m.volume={vol};if({vol}>0)m.muted=false;}});}})()"));
                            }
                        }
                        remote::RemoteAction::Back => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("history.back()");
                            }
                        }
                        remote::RemoteAction::Enter => {
                            if let Some(wv) = tab_webviews.get(&target_tid) {
                                let _ = wv.evaluate_script("(function(){var el=document.activeElement;if(el&&el!==document.body){el.click();el.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',code:'Enter',keyCode:13,bubbles:true}));}else{var v=document.querySelector('ytd-video-renderer a#thumbnail, video');if(v)v.click();}})()");
                            }
                        }
                        remote::RemoteAction::Search(q) => {
                            if !q.is_empty() {
                                let enc: String = q.bytes().flat_map(|b| {
                                    if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
                                        vec![b as char]
                                    } else if b == b' ' {
                                        vec!['+']
                                    } else {
                                        format!("%{b:02X}").chars().collect()
                                    }
                                }).collect();
                                let search_url = format!("https://www.youtube.com/results?search_query={enc}");
                                if let Some(wv) = tab_webviews.get(&target_tid) {
                                    let _ = wv.load_url(&search_url);
                                }
                            }
                        }
                        remote::RemoteAction::OpenUrl(url) => {
                            if url.starts_with("http") {
                                if let Some(wv) = tab_webviews.get(&target_tid) {
                                    let _ = wv.load_url(&url);
                                    let mut st = state.lock().unwrap();
                                    st.active_tab_id = target_tid.clone();
                                    st.overlay = "none".into();
                                } else {
                                    let tid = state.lock().unwrap().active_tab_id.clone();
                                    let (tab_opt, ua, zoom) = {
                                        let mut st = state.lock().unwrap();
                                        let ua = ua_string(&st.persisted.ua_profile, &url, false).to_string();
                                        let zoom = st.persisted.text_zoom;
                                        if let Some(t) = st.tabs.iter_mut().find(|t| t.id == tid) {
                                            t.url = url.clone();
                                            t.title = "YouTube".into();
                                            (Some(t.clone()), ua, zoom)
                                        } else { (None, ua, zoom) }
                                    };
                                    if let Some(tc) = tab_opt {
                                        let (_, tr, _) = {
                                            let st = state.lock().unwrap();
                                            layout_bounds(&window, &st)
                                        };
                                        if let Some(wv) = create_tab_webview(&window, &tc, &ua, &paths, proxy.clone(), tr) {
                                            let _ = wv.zoom(zoom as f64 / 100.0);
                                            tab_webviews.insert(tc.id.clone(), wv);
                                        }
                                    }
                                }
                                let _ = proxy.send_event(UserEvent::SyncUi);
                            }
                        }
                    }
                }
                UserEvent::TabNav { tab_id, url, title, favicon } => {
                    let creds_json = {
                        let mut st = state.lock().unwrap();
                        if let Some(tab) = st.tabs.iter_mut().find(|t| t.id == tab_id) {
                            if !url.is_empty() {
                                tab.url = url.clone();
                            }
                            if !title.is_empty() {
                                tab.title = title.clone();
                            }
                            if !favicon.is_empty() {
                                tab.favicon = favicon;
                            }
                            let is_incog = tab.is_incognito;
                            if !is_incog && !url.is_empty() && !title.is_empty() {
                                let same_top = st.persisted.history.first().map(|h| h.url == url).unwrap_or(false);
                                if !same_top {
                                    let ts = std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_secs())
                                        .unwrap_or(0);
                                    st.persisted.history.insert(0, HistoryItem { title, url: url.clone(), timestamp: ts });
                                    st.persisted.history.truncate(200);
                                    save_persisted(&paths.state_file, &st.persisted);
                                }
                            }
                        }
                        if st.active_tab_id == tab_id && !url.is_empty() {
                            if let Some((app_name, deep_link, host, auto_open)) = check_windows_app_for_url(&url, &mut st.protocol_cache) {
                                if auto_open {
                                    let _ = open::that(&deep_link);
                                    st.external_app_prompt = None;
                                } else if !st.dismissed_app_hosts.contains(&host) {
                                    st.external_app_prompt = Some(ExternalAppPrompt { app_name, deep_link, host });
                                }
                            } else if let Some(ref cur) = st.external_app_prompt {
                                if !url.to_lowercase().contains(&cur.host) {
                                    st.external_app_prompt = None;
                                }
                            }
                        }
                        if st.persisted.autofill_enabled {
                            let low_url = url.to_lowercase();
                            let matching: Vec<&SavedCredential> = st
                                .persisted
                                .credentials
                                .iter()
                                .filter(|c| {
                                    let site = c.site.trim().to_lowercase();
                                    !site.is_empty() && low_url.contains(&site)
                                })
                                .collect();
                            serde_json::to_string(&matching).unwrap_or_else(|_| "[]".into())
                        } else {
                            "[]".into()
                        }
                    };
                    if creds_json != "[]" {
                        if let Some(wv) = tab_webviews.get(&tab_id) {
                            let _ = wv.evaluate_script(&format!("if(window.__parrotSetCreds)window.__parrotSetCreds({creds_json});"));
                        }
                    }
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::AccountDetected { provider, email, name } => {
                    let clean_email = email.trim().to_string();
                    if clean_email.contains('@') {
                        let mut st = state.lock().unwrap();
                        if st.persisted.auto_detect_accounts {
                            let ts = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            if let Some(existing) = st.persisted.profiles.iter_mut().find(|p| p.email.eq_ignore_ascii_case(&clean_email) && p.provider == provider) {
                                existing.sync_enabled = true;
                                existing.last_synced = ts;
                                if !name.is_empty() {
                                    existing.name = name.clone();
                                }
                                let pid = existing.id.clone();
                                st.persisted.active_profile_id = pid;
                                save_persisted(&paths.state_file, &st.persisted);
                            } else {
                                let pid = format!("prof-{}-{}", provider, ts);
                                let display = if !name.is_empty() {
                                    name
                                } else {
                                    clean_email.split('@').next().unwrap_or("Usuario").to_string()
                                };
                                let color = if provider == "microsoft" { "#4F6D7A" } else { "#3A6B88" };
                                st.persisted.profiles.push(UserProfile {
                                    id: pid.clone(),
                                    name: display,
                                    email: clean_email.clone(),
                                    provider: provider.clone(),
                                    avatar_color: color.to_string(),
                                    sync_enabled: true,
                                    last_synced: ts,
                                    source_browser: String::new(),
                                    sub_profiles: Vec::new(),
                                    active_sub_profile_id: "all".to_string(),
                                });
                                st.persisted.active_profile_id = pid;
                                save_persisted(&paths.state_file, &st.persisted);
                                st.status_message = Some(format!("Perfil sincronizado: {clean_email}"));
                            }
                            drop(st);
                            let _ = proxy.send_event(UserEvent::SyncUi);
                        }
                    }
                }
                UserEvent::CaptureLogin { site, username, password } => {
                    if !site.is_empty() && !username.is_empty() && !password.is_empty() {
                        let mut st = state.lock().unwrap();
                        if st.persisted.offer_save_passwords {
                            let already = st.persisted.credentials.iter().any(|c| {
                                c.site.eq_ignore_ascii_case(&site)
                                    && c.username.eq_ignore_ascii_case(&username)
                                    && c.password == password
                            });
                            if !already {
                                st.pending_cred_prompt = Some(PendingCredentialPrompt { site, username, password });
                                drop(st);
                                let _ = proxy.send_event(UserEvent::SyncUi);
                            }
                        }
                    }
                }
                UserEvent::CtxAction { tab_id, action, url } => {
                    match action.as_str() {
                        "open_new_tab" if !url.is_empty() => {
                            let _ = proxy.send_event(UserEvent::ShellIpc(
                                json!({"cmd": "new_tab", "url": url}).to_string()
                            ));
                        }
                        "open_incognito" if !url.is_empty() => {
                            let _ = proxy.send_event(UserEvent::ShellIpc(
                                json!({"cmd": "new_tab", "url": url, "incognito": true}).to_string()
                            ));
                        }
                        "reading_list_add" if !url.is_empty() => {
                            let _ = proxy.send_event(UserEvent::ShellIpc(
                                json!({"cmd": "reading_list_add", "url": url, "title": url}).to_string()
                            ));
                        }
                        "download_url" if !url.is_empty() => {
                            let fname = url.split('?').next().unwrap_or(&url).rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("imagen.jpg").to_string();
                            let dest = paths.downloads_dir.join(&fname);
                            let _ = proxy.send_event(UserEvent::WebDownloadStart { url, file_name: fname, dest });
                        }
                        "qr_url" if !url.is_empty() => {
                            if let Ok(u_json) = serde_json::to_string(&url) {
                                state.lock().unwrap().menu_open = true;
                                let _ = shell_wv.evaluate_script(&format!("if(window.openQrForUrl)window.openQrForUrl({u_json});"));
                            }
                        }
                        "translate_page" => {
                            let _ = proxy.send_event(UserEvent::ShellIpc(json!({"cmd": "translate_page"}).to_string()));
                        }
                        "read_aloud" => {
                            let _ = proxy.send_event(UserEvent::ShellIpc(json!({"cmd": "read_aloud"}).to_string()));
                        }
                        "capture_page" => {
                            let _ = proxy.send_event(UserEvent::ShellIpc(json!({"cmd": "capture_page"}).to_string()));
                        }
                        "devtools" => {
                            if let Some(wv) = tab_webviews.get(&tab_id) {
                                wv.open_devtools();
                            }
                        }
                        "desktop" => {
                            if let Some(wv) = tab_webviews.get(&tab_id) {
                                let _ = wv.evaluate_script("location.reload()");
                            }
                        }
                        "save_page" => {
                            if let Some(wv) = tab_webviews.get(&tab_id) {
                                let _ = wv.evaluate_script("document.execCommand('SaveAs',true,document.title+'.html')");
                            }
                        }
                        _ => {}
                    }
                }
                UserEvent::TranslateBatch { tab_id, texts, tl } => {
                    let p = proxy.clone();
                    std::thread::spawn(move || {
                        fn pct_encode(s: &str) -> String {
                            let mut out = String::with_capacity(s.len() * 2);
                            for b in s.as_bytes() {
                                match b {
                                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
                                    _ => out.push_str(&format!("%{:02X}", b)),
                                }
                            }
                            out
                        }
                        let mut translated: Vec<String> = Vec::with_capacity(texts.len());
                        let mut idx = 0;
                        while idx < texts.len() {
                            let mut chunk = Vec::new();
                            let mut chars = 0usize;
                            while idx < texts.len() && (chars + texts[idx].len() < 1800 || chunk.is_empty()) && chunk.len() < 25 {
                                chars += texts[idx].len() + 6;
                                chunk.push(texts[idx].clone());
                                idx += 1;
                            }
                            let joined = chunk.join("\n|||\n");
                            let api_url = format!(
                                "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={}&dt=t&q={}",
                                tl,
                                pct_encode(&joined)
                            );
                            let mut got_chunk: Option<Vec<String>> = None;
                            if let Ok(resp) = ureq::get(&api_url).set("User-Agent", "Mozilla/5.0").call() {
                                if let Ok(v) = resp.into_json::<Value>() {
                                    if let Some(segs) = v[0].as_array() {
                                        let full: String = segs
                                            .iter()
                                            .filter_map(|s| s[0].as_str())
                                            .collect::<Vec<_>>()
                                            .join("");
                                        let parts: Vec<String> = full.split("|||").map(|s| s.trim().to_string()).collect();
                                        if parts.len() == chunk.len() {
                                            got_chunk = Some(parts);
                                        }
                                    }
                                }
                            }
                            if let Some(parts) = got_chunk {
                                translated.extend(parts);
                            } else {
                                for item in chunk {
                                    let single_url = format!(
                                        "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={}&dt=t&q={}",
                                        tl,
                                        pct_encode(&item)
                                    );
                                    let tr = ureq::get(&single_url)
                                        .set("User-Agent", "Mozilla/5.0")
                                        .call()
                                        .ok()
                                        .and_then(|r| r.into_json::<Value>().ok())
                                        .and_then(|v| {
                                            v[0].as_array().map(|segs| {
                                                segs.iter().filter_map(|s| s[0].as_str()).collect::<Vec<_>>().join("")
                                            })
                                        })
                                        .unwrap_or(item);
                                    translated.push(tr);
                                }
                            }
                        }
                        let _ = p.send_event(UserEvent::TranslateResult { tab_id, translations: translated });
                    });
                }
                UserEvent::TranslateResult { tab_id, translations } => {
                    if let Some(wv) = tab_webviews.get(&tab_id) {
                        if let Ok(json) = serde_json::to_string(&translations) {
                            let _ = wv.evaluate_script(&format!("if(window.__parrotApplyTranslations)window.__parrotApplyTranslations({json});"));
                        }
                    }
                }
                UserEvent::TranslateSelection { tab_id, text, tl } => {
                    let p = proxy.clone();
                    std::thread::spawn(move || {
                        let mut enc = String::with_capacity(text.len() * 2);
                        for b in text.as_bytes() {
                            match b {
                                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => enc.push(*b as char),
                                _ => enc.push_str(&format!("%{:02X}", b)),
                            }
                        }
                        let api_url = format!(
                            "https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={tl}&dt=t&q={enc}"
                        );
                        let translated = ureq::get(&api_url)
                            .set("User-Agent", "Mozilla/5.0")
                            .call()
                            .ok()
                            .and_then(|r| r.into_json::<Value>().ok())
                            .and_then(|v| {
                                v[0].as_array().map(|segs| {
                                    segs.iter().filter_map(|s| s[0].as_str()).collect::<Vec<_>>().join("")
                                })
                            })
                            .unwrap_or_else(|| "No se pudo traducir la selección.".to_string());
                        let _ = p.send_event(UserEvent::TranslateSelectionResult { tab_id, translated });
                    });
                }
                UserEvent::TranslateSelectionResult { tab_id, translated } => {
                    if let Some(wv) = tab_webviews.get(&tab_id) {
                        if let Ok(js_str) = serde_json::to_string(&translated) {
                            let _ = wv.evaluate_script(&format!(
                                "if(window.__parrotShowSelTranslation)window.__parrotShowSelTranslation({js_str});"
                            ));
                        }
                    }
                }
                UserEvent::TabMedia { tab_id, has_media, is_playing } => {
                    let mut st = state.lock().unwrap();
                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == tab_id) {
                        t.is_playing_audio = has_media && is_playing;
                    }
                    if st.active_tab_id == tab_id {
                        st.has_active_media = has_media;
                        st.is_media_playing = is_playing;
                        drop(st);
                        let _ = proxy.send_event(UserEvent::SyncUi);
                    }
                }
                UserEvent::DownloadProgress(info) => {
                    let was_none = state.lock().unwrap().download_progress.is_none();
                    let is_none = info.is_none();
                    state.lock().unwrap().download_progress = info;
                    if was_none && !is_none {
                        state.lock().unwrap().menu_open = true;
                        let _ = shell_wv.evaluate_script("if(window.onDownloadStarted)window.onDownloadStarted();");
                    } else if !was_none && is_none {
                        let _ = shell_wv.evaluate_script("if(window.onDownloadFinished)window.onDownloadFinished();");
                    }
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::DownloadCompletedId(dl_id) => {
                    state.lock().unwrap().download_progress = None;
                    let _ = proxy.send_event(UserEvent::SyncUi);
                    if let Ok(id_js) = serde_json::to_string(&dl_id) {
                        let _ = shell_wv.evaluate_script(&format!(
                            "setTimeout(function(){{if(window.onDownloadFinished)window.onDownloadFinished({id_js});}},60);"
                        ));
                    }
                }
                UserEvent::AdBlocked(count) => {
                    let mut st = state.lock().unwrap();
                    st.persisted.ab_blocked_count = st.persisted.ab_blocked_count.saturating_add(count);
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::OpenVideoDownload(url) => {
                    let captured = {
                        let mut st = state.lock().unwrap();
                        let active_id = st.active_tab_id.clone();
                        if let Some(t) = st.tabs.iter_mut().find(|t| t.id == active_id) {
                            t.url = url.clone();
                        }
                        st.menu_open = true;
                        youtube::extract_video_id(&url).and_then(|vid| st.captured_yt_streams.get(&vid).cloned())
                    };
                    if let Ok(u_js) = serde_json::to_string(&url) {
                        let _ = shell_wv.evaluate_script(&format!("if(window.openVideoDownloadForUrl)window.openVideoDownloadForUrl({u_js});else openOverlay('yt_download');"));
                    }
                    let p = proxy.clone();
                    std::thread::spawn(move || {
                        let res = youtube::fetch_youtube_formats_with_fallback(&url, captured);
                        let _ = p.send_event(UserEvent::YtFormats(res));
                    });
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
                UserEvent::InstallStoreExt { ext_id, store } => {
                    let p = proxy.clone();
                    let ext_dir = paths.extensions_dir.clone();
                    let st_arc = Arc::clone(&state);
                    let state_file = paths.state_file.clone();
                    std::thread::spawn(move || {
                        let crx_url = match store.to_lowercase().as_str() {
                            "edge" => format!("https://edge.microsoft.com/extensionwebstorebase/v1/crx?response=redirect&x=id%3D{ext_id}%26installsource%3Dondemand%26uc"),
                            "opera" => format!("https://addons.opera.com/extensions/download/{ext_id}/"),
                            _ => format!("https://clients2.google.com/service/update2/crx?response=redirect&prodversion=131.0.6778.200&acceptformat=crx2,crx3&x=id%3D{ext_id}%26uc"),
                        };
                        let bytes = ureq::get(&crx_url)
                            .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
                            .call()
                            .ok()
                            .and_then(|r| {
                                let mut buf = Vec::new();
                                r.into_reader().read_to_end(&mut buf).ok().map(|_| buf)
                            });
                        let Some(raw) = bytes else {
                            let _ = p.send_event(UserEvent::Toast("No se pudo descargar la extensión desde la tienda".into()));
                            return;
                        };
                        if let Some(theme) = extensions::try_extract_chrome_theme(&raw) {
                            let mut st = st_arc.lock().unwrap();
                            st.persisted.home_theme_id = "custom_crx".into();
                            st.persisted.theme_frame_color = theme.frame;
                            st.persisted.theme_toolbar_color = theme.toolbar;
                            st.persisted.theme_tab_text_color = theme.tab_text;
                            if !theme.accent.is_empty() {
                                st.persisted.theme_accent_color = theme.accent;
                            }
                            save_persisted(&state_file, &st.persisted);
                            drop(st);
                            let _ = p.send_event(UserEvent::Toast(format!("Tema aplicado: {}", theme.name)));
                            let _ = p.send_event(UserEvent::SyncUi);
                            return;
                        }
                        match extensions::install_extension_bytes(&ext_dir, &raw) {
                            Ok(_) => {
                                let _ = p.send_event(UserEvent::Toast("Extensión instalada en Parrot".into()));
                                let _ = p.send_event(UserEvent::SyncUi);
                            }
                            Err(e) => {
                                let _ = p.send_event(UserEvent::Toast(format!("Error instalando extensión: {e}")));
                            }
                        }
                    });
                }
                UserEvent::NativeDownloadStarted { url, file_name, dest } => {
                    let done_flag = {
                        let mut st = state.lock().unwrap();
                        st.download_paused.store(false, Ordering::Relaxed);
                        st.download_cancelled.store(false, Ordering::Relaxed);
                        st.native_dl_done.store(true, Ordering::Relaxed);
                        let fresh = Arc::new(AtomicBool::new(false));
                        st.native_dl_done = fresh.clone();
                        st.native_dl_dest = Some((file_name.clone(), dest.clone()));
                        fresh
                    };
                    let p_dl = proxy.clone();
                    let fname = file_name.clone();
                    let _ = p_dl.send_event(UserEvent::DownloadProgress(Some((
                        fname.clone(),
                        youtube::DownloadProgressInfo {
                            pct: 2,
                            speed: String::new(),
                            detail: "Descargando...".into(),
                        },
                    ))));
                    std::thread::spawn(move || {
                        let total: u64 = if url.starts_with("http://") || url.starts_with("https://") {
                            ureq::head(&url)
                                .timeout(std::time::Duration::from_secs(2))
                                .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
                                .call()
                                .ok()
                                .and_then(|r| r.header("Content-Length").and_then(|s| s.parse().ok()))
                                .unwrap_or(0)
                        } else {
                            0
                        };
                        let crdl = PathBuf::from(format!("{}.crdownload", dest.display()));
                        let start = std::time::Instant::now();
                        let mut last_tick = std::time::Instant::now();
                        let mut last_bytes: u64 = 0;
                        let mut tick_count: u64 = 0;
                        while !done_flag.load(Ordering::Relaxed) {
                            std::thread::sleep(std::time::Duration::from_millis(240));
                            if done_flag.load(Ordering::Relaxed) {
                                break;
                            }
                            tick_count += 1;
                            let cur_bytes = fs::metadata(&crdl)
                                .or_else(|_| fs::metadata(&dest))
                                .map(|m| m.len())
                                .unwrap_or(0);
                            let dt = last_tick.elapsed().as_secs_f64().max(0.05);
                            let bps = ((cur_bytes.saturating_sub(last_bytes)) as f64 / dt) as u64;
                            last_bytes = cur_bytes;
                            last_tick = std::time::Instant::now();
                            let pct = if total > 0 && cur_bytes > 0 {
                                ((cur_bytes * 100) / total).clamp(2, 99) as u8
                            } else {
                                ((tick_count * 4).min(92) as u8).max(3)
                            };
                            let spd = if bps >= 1_048_576 {
                                format!("{:.1} MB/s", bps as f64 / 1_048_576.0)
                            } else if bps > 0 {
                                format!("{} KB/s", (bps / 1024).max(1))
                            } else {
                                String::new()
                            };
                            let fmt_sz = |b: u64| if b >= 1_048_576 { format!("{:.1} MB", b as f64 / 1_048_576.0) } else { format!("{} KB", (b / 1024).max(1)) };
                            let detail = if total > 0 && cur_bytes > 0 {
                                let eta = if total > cur_bytes && bps > 0 {
                                    let rem = (total - cur_bytes) / bps;
                                    if rem < 60 { format!(", {} s restantes", rem.max(1)) } else { format!(", {} min {} s", rem / 60, rem % 60) }
                                } else { String::new() };
                                if spd.is_empty() {
                                    format!("{} de {}{eta}", fmt_sz(cur_bytes), fmt_sz(total))
                                } else {
                                    format!("{spd} - {} de {}{eta}", fmt_sz(cur_bytes), fmt_sz(total))
                                }
                            } else if cur_bytes > 0 {
                                if spd.is_empty() { fmt_sz(cur_bytes) } else { format!("{spd} - {}", fmt_sz(cur_bytes)) }
                            } else if start.elapsed().as_secs() < 2 {
                                "Conectando...".into()
                            } else {
                                "Descargando archivo...".into()
                            };
                            let _ = p_dl.send_event(UserEvent::DownloadProgress(Some((
                                fname.clone(),
                                youtube::DownloadProgressInfo { pct, speed: spd, detail },
                            ))));
                        }
                    });
                }
                UserEvent::NativeDownloadCompleted { url, filepath, success } => {
                    let fallback = {
                        let mut st = state.lock().unwrap();
                        st.native_dl_done.store(true, Ordering::Relaxed);
                        st.native_dl_dest.take()
                    };
                    let final_path = filepath
                        .or_else(|| fallback.as_ref().map(|(_, p)| p.clone()))
                        .unwrap_or_default();
                    let fname = final_path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .or_else(|| fallback.map(|(n, _)| n))
                        .unwrap_or_else(|| "archivo".to_string());
                    if success && final_path.exists() {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        let dl_id = format!("dl-{now}");
                        {
                            let mut st = state.lock().unwrap();
                            st.persisted.downloads.insert(0, DownloadEntry {
                                id: dl_id.clone(),
                                file_name: fname.clone(),
                                url: url.clone(),
                                path: final_path.to_string_lossy().to_string(),
                                timestamp: now,
                                removed: false,
                            });
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        let _ = proxy.send_event(UserEvent::DownloadCompletedId(dl_id));
                    } else {
                        let _ = proxy.send_event(UserEvent::DownloadProgress(None));
                    }
                }
                UserEvent::WebDownloadStart { url, file_name, dest } => {
                    let (paused_flag, cancel_flag, st_arc, state_file, referer) = {
                        let st = state.lock().unwrap();
                        st.download_paused.store(false, Ordering::Relaxed);
                        st.download_cancelled.store(false, Ordering::Relaxed);
                        let ref_url = st.tabs.iter().find(|t| t.id == st.active_tab_id).map(|t| t.url.clone()).unwrap_or_default();
                        (st.download_paused.clone(), st.download_cancelled.clone(), state.clone(), paths.state_file.clone(), ref_url)
                    };
                    let dir = dest.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| paths.downloads_dir.clone());
                    let (fname, dest) = unique_download_path(&dir, &file_name);
                    let p_dl = proxy.clone();
                    let _ = p_dl.send_event(UserEvent::DownloadProgress(Some((
                        fname.clone(),
                        youtube::DownloadProgressInfo {
                            pct: 2,
                            speed: String::new(),
                            detail: "Conectando...".into(),
                        },
                    ))));
                    std::thread::spawn(move || {
                        let mut req = ureq::get(&url)
                            .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
                            .set("Accept", "*/*");
                        if referer.starts_with("http") {
                            req = req.set("Referer", &referer);
                        }
                        let resp = req.call();
                        let mut ok_saved = false;
                        let mut was_cancelled = false;
                        if let Ok(r) = resp {
                            let total: u64 = r.header("Content-Length").and_then(|s| s.parse().ok()).unwrap_or(0);
                            if let Ok(mut out) = fs::File::create(&dest) {
                                let mut reader = r.into_reader();
                                let mut buf = [0u8; 32768];
                                let mut downloaded: u64 = 0;
                                let start = std::time::Instant::now();
                                let mut last_tick = std::time::Instant::now();
                                let mut last_bytes: u64 = 0;

                                loop {
                                    if cancel_flag.load(Ordering::Relaxed) {
                                        was_cancelled = true;
                                        break;
                                    }
                                    while paused_flag.load(Ordering::Relaxed) {
                                        if cancel_flag.load(Ordering::Relaxed) {
                                            was_cancelled = true;
                                            break;
                                        }
                                        std::thread::sleep(std::time::Duration::from_millis(180));
                                    }
                                    if was_cancelled { break; }
                                    match reader.read(&mut buf) {
                                        Ok(0) => { ok_saved = true; break; }
                                        Ok(n) => {
                                            if out.write_all(&buf[..n]).is_err() {
                                                was_cancelled = true;
                                                break;
                                            }
                                            downloaded += n as u64;
                                            if last_tick.elapsed().as_millis() >= 250 {
                                                let dt = last_tick.elapsed().as_secs_f64().max(0.05);
                                                let bps = ((downloaded.saturating_sub(last_bytes)) as f64 / dt) as u64;
                                                last_bytes = downloaded;
                                                last_tick = std::time::Instant::now();
                                                let pct = if total > 0 {
                                                    ((downloaded * 100) / total).clamp(2, 99) as u8
                                                } else {
                                                    ((start.elapsed().as_secs() * 7) % 90 + 5) as u8
                                                };
                                                let spd = if bps >= 1_048_576 {
                                                    format!("{:.1} MB/s", bps as f64 / 1_048_576.0)
                                                } else {
                                                    format!("{} KB/s", (bps / 1024).max(1))
                                                };
                                                let fmt_sz = |b: u64| if b >= 1_048_576 { format!("{:.1} MB", b as f64 / 1_048_576.0) } else { format!("{} KB", (b / 1024).max(1)) };
                                                let eta = if total > downloaded && bps > 0 {
                                                    let rem = (total - downloaded) / bps;
                                                    if rem < 60 { format!(", {} s restantes", rem.max(1)) } else { format!(", {} min {} s", rem / 60, rem % 60) }
                                                } else { String::new() };
                                                let detail = if total > 0 {
                                                    format!("{spd} - {} de {}{eta}", fmt_sz(downloaded), fmt_sz(total))
                                                } else {
                                                    format!("{spd} - {}", fmt_sz(downloaded))
                                                };
                                                let _ = p_dl.send_event(UserEvent::DownloadProgress(Some((
                                                    fname.clone(),
                                                    youtube::DownloadProgressInfo { pct, speed: spd, detail },
                                                ))));
                                            }
                                        }
                                        Err(_) => { break; }
                                    }
                                }
                                drop(out);
                            }
                        }
                        if !ok_saved && !was_cancelled {
                            // Fallback: Windows native curl.exe (handles HTTP/2, system certs, complex redirects)
                            #[cfg(windows)]
                            use std::os::windows::process::CommandExt;
                            let mut cmd = Command::new("curl.exe");
                            cmd.args([
                                "-L", "-f", "-sS",
                                "-A", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
                            ]);
                            if referer.starts_with("http") {
                                cmd.args(["-e", &referer]);
                            }
                            cmd.args(["-o", &dest.to_string_lossy(), &url]);
                            #[cfg(windows)]
                            cmd.creation_flags(0x08000000);
                            if let Ok(mut child) = cmd.spawn() {
                                loop {
                                    if cancel_flag.load(Ordering::Relaxed) {
                                        let _ = child.kill();
                                        let _ = child.wait();
                                        was_cancelled = true;
                                        break;
                                    }
                                    match child.try_wait() {
                                        Ok(Some(st)) => {
                                            if st.success() && dest.exists() {
                                                ok_saved = true;
                                            }
                                            break;
                                        }
                                        Ok(None) => std::thread::sleep(std::time::Duration::from_millis(160)),
                                        Err(_) => break,
                                    }
                                }
                            }
                        }
                        if was_cancelled || !ok_saved {
                            let _ = fs::remove_file(&dest);
                            let _ = p_dl.send_event(UserEvent::DownloadProgress(None));
                        } else {
                            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                            let dl_id = format!("dl-{now}");
                            {
                                let mut st = st_arc.lock().unwrap();
                                st.persisted.downloads.insert(0, DownloadEntry {
                                    id: dl_id.clone(),
                                    file_name: fname.clone(),
                                    url: url.clone(),
                                    path: dest.to_string_lossy().to_string(),
                                    timestamp: now,
                                    removed: false,
                                });
                                save_persisted(&state_file, &st.persisted);
                            }
                            let _ = p_dl.send_event(UserEvent::DownloadCompletedId(dl_id));
                        }
                    });
                }
                UserEvent::YtStreams { url, title, audio_url, video_url } => {
                    if let Some(vid) = youtube::extract_video_id(&url) {
                        let mut st = state.lock().unwrap();
                        let entry = st.captured_yt_streams.entry(vid).or_insert_with(|| (title.clone(), String::new(), String::new()));
                        if !title.is_empty() { entry.0 = title; }
                        if !audio_url.is_empty() { entry.1 = audio_url; }
                        if !video_url.is_empty() { entry.2 = video_url; }
                    }
                }
                UserEvent::YtFormats(res) => {
                    if let Ok(json) = serde_json::to_string(&res) {
                        let _ = shell_wv.evaluate_script(&format!("if(window.onYtFormatsLoaded)window.onYtFormatsLoaded({json});"));
                    }
                }
                UserEvent::ShellIpc(raw) => {
                    let Ok(v) = serde_json::from_str::<Value>(&raw) else { return; };
                    let cmd = v["cmd"].as_str().unwrap_or("");
                    match cmd {
                        "ready" => {
                            // Initial shell sync once DOMContentLoaded fires
                        }
                        "top_height" => {
                            if let Some(h) = v["h"].as_f64() {
                                let mut st = state.lock().unwrap();
                                if h >= 80.0 && (st.top_h - h).abs() > 0.5 {
                                    st.top_h = h;
                                } else {
                                    return;
                                }
                            }
                        }
                        "open_downloads_tab" => {
                            let existing_id = {
                                let st = state.lock().unwrap();
                                st.tabs.iter().find(|t| t.url == "parrot://downloads").map(|t| t.id.clone())
                            };
                            if let Some(eid) = existing_id {
                                let mut st = state.lock().unwrap();
                                st.active_tab_id = eid;
                                st.overlay = "none".into();
                            } else {
                                let id = format!(
                                    "tab-{}",
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_millis())
                                        .unwrap_or(0)
                                );
                                let mut st = state.lock().unwrap();
                                st.tabs.push(BrowserTab {
                                    id: id.clone(),
                                    title: "Descargas".into(),
                                    url: "parrot://downloads".into(),
                                    is_incognito: false,
                                    is_desktop: false,
                                    is_loading: false,
                                    is_pinned: false,
                                    is_muted: false,
                                    is_playing_audio: false,
                                    favicon: String::new(),
                                    group_id: None,
                                    is_sleeping: false,
                                });
                                st.active_tab_id = id;
                                st.overlay = "none".into();
                            }
                        }
                        "open_settings_tab" => {
                            let existing_id = {
                                let st = state.lock().unwrap();
                                st.tabs.iter().find(|t| t.url == "parrot://settings").map(|t| t.id.clone())
                            };
                            if let Some(eid) = existing_id {
                                let mut st = state.lock().unwrap();
                                st.active_tab_id = eid;
                                st.overlay = "none".into();
                            } else {
                                let id = format!(
                                    "tab-{}",
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_millis())
                                        .unwrap_or(0)
                                );
                                let mut st = state.lock().unwrap();
                                st.tabs.push(BrowserTab {
                                    id: id.clone(),
                                    title: "Configuración".into(),
                                    url: "parrot://settings".into(),
                                    is_incognito: false,
                                    is_desktop: false,
                                    is_loading: false,
                                    is_pinned: false,
                                    is_muted: false,
                                    is_playing_audio: false,
                                    favicon: String::new(),
                                    group_id: None,
                                    is_sleeping: false,
                                });
                                st.active_tab_id = id;
                                st.overlay = "none".into();
                            }
                        }
                        "navigate" => {
                            let input = v["input"].as_str().unwrap_or("");
                            let (tab_opt, resolved, ua, sr, tr, zoom, split_id) = {
                                let mut st = state.lock().unwrap();
                                let resolved = resolve_input(input, &st.persisted.search_engine);
                                let tid = st.active_tab_id.clone();
                                st.overlay = "none".into();
                                st.menu_open = false;
                                if let Some(t) = st.tabs.iter_mut().find(|t| t.id == tid) {
                                    t.url = resolved.clone();
                                    t.title = resolved.clone();
                                    t.is_loading = !resolved.starts_with("parrot://");
                                    t.is_sleeping = false;
                                }
                                let tab_opt = st.tabs.iter().find(|t| t.id == tid).cloned();
                                let (sr, tr, _) = layout_bounds(&window, &st);
                                let ua = ua_string(&st.persisted.ua_profile, &resolved, false).to_string();
                                let zoom = st.persisted.text_zoom;
                                (tab_opt, resolved, ua, sr, tr, zoom, st.split_tab_id.clone())
                            };
                            let _ = shell_wv.set_bounds(sr);
                            if let Some(tab) = tab_opt {
                                let is_internal = resolved == "parrot://settings"
                                    || resolved == "parrot://newtab"
                                    || resolved == "parrot://downloads"
                                    || resolved == "parrot://sari";
                                if is_internal {
                                    for (_, existing) in tab_webviews.iter() {
                                        let _ = existing.set_visible(false);
                                    }
                                } else if let Some(wv) = tab_webviews.get(&tab.id) {
                                    for (tid, existing) in tab_webviews.iter() {
                                        let vis = tid == &tab.id || split_id.as_deref() == Some(tid.as_str());
                                        let _ = existing.set_visible(vis);
                                    }
                                    let _ = wv.set_bounds(tr);
                                    unsafe {
                                        if let Ok(core) = wv.controller().CoreWebView2() {
                                            let _ = core.Stop();
                                        }
                                    }
                                    let _ = wv.load_url(&resolved);
                                } else if let Some(wv) = create_tab_webview(&window, &tab, &ua, &paths, proxy.clone(), tr) {
                                    let _ = wv.zoom(zoom as f64 / 100.0);
                                    for (tid, existing) in tab_webviews.iter() {
                                        let vis = split_id.as_deref() == Some(tid.as_str());
                                        let _ = existing.set_visible(vis);
                                    }
                                    let _ = wv.set_visible(true);
                                    tab_webviews.insert(tab.id, wv);
                                }
                            }
                        }
                        "new_tab" => {
                            let incog = v["incognito"].as_bool().unwrap_or(false);
                            let id = format!(
                                "tab-{}",
                                std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_millis())
                                    .unwrap_or(0)
                            );
                            let mut st = state.lock().unwrap();
                            st.tabs.push(BrowserTab {
                                id: id.clone(),
                                title: if incog { "Incógnito".into() } else { "Nueva pestaña".into() },
                                url: "parrot://newtab".into(),
                                is_incognito: incog,
                                is_desktop: false,
                                is_loading: false,
                                is_pinned: false,
                                is_muted: false,
                                is_playing_audio: false,
                                favicon: String::new(),
                                group_id: None,
                                is_sleeping: false,
                            });
                            st.active_tab_id = id;
                            st.overlay = "none".into();
                        }
                        "select_tab" => {
                            if let Some(id) = v["id"].as_str() {
                                let wake_info = {
                                    let mut st = state.lock().unwrap();
                                    st.active_tab_id = id.to_string();
                                    st.overlay = "none".into();
                                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                                        if t.is_sleeping {
                                            t.is_sleeping = false;
                                            let tc = t.clone();
                                            let ua = ua_string(&st.persisted.ua_profile, &tc.url, tc.is_desktop).to_string();
                                            let zoom = st.persisted.text_zoom;
                                            Some((tc, ua, zoom))
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    }
                                };
                                if let Some((tc, ua, zoom)) = wake_info {
                                    if !tc.url.starts_with("parrot://") && !tab_webviews.contains_key(&tc.id) {
                                        let (_, tr, _) = {
                                            let st = state.lock().unwrap();
                                            layout_bounds(&window, &st)
                                        };
                                        if let Some(wv) = create_tab_webview(&window, &tc, &ua, &paths, proxy.clone(), tr) {
                                            let _ = wv.zoom(zoom as f64 / 100.0);
                                            tab_webviews.insert(tc.id.clone(), wv);
                                        }
                                    }
                                }
                            }
                        }
                        "close_tab" => {
                            if let Some(id) = v["id"].as_str() {
                                let next_active = {
                                    let mut st = state.lock().unwrap();
                                    if let Some(closed) = st.tabs.iter().find(|t| t.id == id).cloned() {
                                        if closed.url != "parrot://settings" {
                                            st.closed_tabs.push(closed);
                                            if st.closed_tabs.len() > 15 {
                                                st.closed_tabs.remove(0);
                                            }
                                        }
                                    }
                                    st.tabs.retain(|t| t.id != id);
                                    if st.tabs.is_empty() {
                                        let url = search_home(&st.persisted.search_engine).to_string();
                                        let fid = format!(
                                            "tab-{}",
                                            std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .map(|d| d.as_millis())
                                                .unwrap_or(0)
                                        );
                                        let fresh = BrowserTab {
                                            id: fid,
                                            title: "Inicio".into(),
                                            url: url.clone(),
                                            is_incognito: false,
                                            is_desktop: false,
                                            is_loading: false,
                                            is_pinned: false,
                                            is_muted: false,
                                            is_playing_audio: false,
                                            favicon: String::new(),
                                            group_id: None,
                                            is_sleeping: false,
                                        };
                                        st.tabs.push(fresh.clone());
                                        st.active_tab_id = fresh.id.clone();
                                        let (_, tr, _) = layout_bounds(&window, &st);
                                        let ua = ua_string(&st.persisted.ua_profile, &url, false);
                                        let zoom = st.persisted.text_zoom;
                                        if let Some(wv) = create_tab_webview(&window, &fresh, ua, &paths, proxy.clone(), tr) {
                                            let _ = wv.zoom(zoom as f64 / 100.0);
                                            tab_webviews.insert(fresh.id.clone(), wv);
                                        }
                                    } else if st.active_tab_id == id {
                                        if let Some(last) = st.tabs.last() {
                                            st.active_tab_id = last.id.clone();
                                        }
                                    }
                                    st.active_tab_id.clone()
                                };
                                // Reveal next active tab BEFORE dropping the closed WebView to avoid white flash
                                if let Some(next_wv) = tab_webviews.get(&next_active) {
                                    let _ = next_wv.set_visible(true);
                                }
                                tab_webviews.remove(id);
                            }
                        }
                        "go_back" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("history.back()");
                            }
                        }
                        "go_forward" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("history.forward()");
                            }
                        }
                        "reload" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("location.reload()");
                            }
                        }
                        "go_home" => {
                            let (tid, home) = {
                                let st = state.lock().unwrap();
                                (st.active_tab_id.clone(), search_home(&st.persisted.search_engine).to_string())
                            };
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.load_url(&home);
                            }
                        }
                        "set_overlay" => {
                            state.lock().unwrap().overlay = v["overlay"].as_str().unwrap_or("none").to_string();
                        }
                        "set_menu_open" => {
                            state.lock().unwrap().menu_open = v["open"].as_bool().unwrap_or(false);
                        }
                        "set_theme" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.theme_mode = v["mode"].as_str().unwrap_or("system").to_string();
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_search_engine" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.search_engine = v["engine"].as_str().unwrap_or("google").to_string();
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_ua" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.ua_profile = v["ua"].as_str().unwrap_or("chrome_desktop").to_string();
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_adblock" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.adblock_enabled = v["enabled"].as_bool().unwrap_or(true);
                            extensions::set_extension_enabled(&paths.extensions_dir, "addocks_ext", st.persisted.adblock_enabled);
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_bg_audio" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.background_playback_enabled = v["enabled"].as_bool().unwrap_or(true);
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_dev_mode" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.developer_mode = v["enabled"].as_bool().unwrap_or(false);
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_show_ext_icon" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.show_default_ext_icon = v["enabled"].as_bool().unwrap_or(true);
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_show_media_dock" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.show_media_dock = v["enabled"].as_bool().unwrap_or(true);
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "open_yt_download" => {
                            state.lock().unwrap().menu_open = true;
                            let _ = shell_wv.evaluate_script("openOverlay('yt_download');");
                        }
                        "toggle_pip" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("(async function(){var v=document.querySelector('video');if(!v)return;if(document.pictureInPictureElement){await document.exitPictureInPicture();}else if(document.pictureInPictureEnabled){await v.requestPictureInPicture();}})();");
                            }
                        }
                        "toggle_bg_audio" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.background_playback_enabled = !st.persisted.background_playback_enabled;
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_text_zoom" => {
                            let z = v["zoom"].as_i64().unwrap_or(115).clamp(80, 180) as i32;
                            {
                                let mut st = state.lock().unwrap();
                                st.persisted.text_zoom = z;
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                            for wv in tab_webviews.values() {
                                let _ = wv.zoom(z as f64 / 100.0);
                            }
                        }
                        "toggle_ext" => {
                            if let Some(id) = v["id"].as_str() {
                                extensions::set_extension_enabled(&paths.extensions_dir, id, v["enabled"].as_bool().unwrap_or(true));
                            }
                        }
                        "remove_ext" => {
                            if let Some(id) = v["id"].as_str() {
                                extensions::remove_extension(&paths.extensions_dir, id);
                            }
                        }
                        "import_ext_file" => {
                            if let Some(path) = rfd::FileDialog::new().add_filter("Extensión", &["zip", "crx"]).pick_file() {
                                if let Ok(bytes) = fs::read(&path) {
                                    let msg = match extensions::install_extension_bytes(&paths.extensions_dir, &bytes) {
                                        Ok(_) => "Extensión instalada correctamente".into(),
                                        Err(e) => e,
                                    };
                                    state.lock().unwrap().status_message = Some(msg);
                                }
                            }
                        }
                        "import_ext_folder" => {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                let msg = match extensions::install_unpacked_dir(&paths.extensions_dir, &dir) {
                                    Ok(_) => "Extensión descomprimida cargada".into(),
                                    Err(e) => e,
                                };
                                state.lock().unwrap().status_message = Some(msg);
                            }
                        }
                        "save_cred" => {
                            let mut st = state.lock().unwrap();
                            let id = format!("c-{}", st.persisted.credentials.len() + 1);
                            st.persisted.credentials.push(SavedCredential {
                                id,
                                site: v["site"].as_str().unwrap_or("").into(),
                                username: v["username"].as_str().unwrap_or("").into(),
                                password: v["password"].as_str().unwrap_or("").into(),
                                note: String::new(),
                            });
                            save_persisted(&paths.state_file, &st.persisted);
                            st.status_message = Some("Credencial guardada en bóveda".into());
                        }
                        "delete_cred" => {
                            if let Some(id) = v["id"].as_str() {
                                let mut st = state.lock().unwrap();
                                st.persisted.credentials.retain(|c| c.id != id);
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "toggle_bookmark" => {
                            let mut st = state.lock().unwrap();
                            let tab = st.tabs.iter().find(|t| t.id == st.active_tab_id).cloned();
                            let req_folder = v["folder"].as_str().unwrap_or("").trim().to_string();
                            if let Some(t) = tab {
                                if let Some(pos) = st.persisted.bookmarks.iter().position(|b| b.url == t.url) {
                                    st.persisted.bookmarks.remove(pos);
                                    st.status_message = Some("Marcador eliminado".into());
                                } else {
                                    let fav = if t.favicon.starts_with("http") || t.favicon.starts_with("data:") {
                                        t.favicon.clone()
                                    } else {
                                        String::new()
                                    };
                                    if !req_folder.is_empty() && !st.persisted.bookmark_folders.iter().any(|f| f == &req_folder) {
                                        st.persisted.bookmark_folders.push(req_folder.clone());
                                    }
                                    st.persisted.bookmarks.push(BookmarkItem {
                                        title: t.title,
                                        url: t.url,
                                        favicon: fav,
                                        folder: req_folder,
                                    });
                                    st.status_message = Some("Marcador guardado".into());
                                }
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "create_bookmark_folder" => {
                            let name = v["name"].as_str().unwrap_or("").trim().to_string();
                            if !name.is_empty() {
                                let mut st = state.lock().unwrap();
                                if !st.persisted.bookmark_folders.iter().any(|f| f.eq_ignore_ascii_case(&name)) {
                                    st.persisted.bookmark_folders.push(name.clone());
                                    save_persisted(&paths.state_file, &st.persisted);
                                    st.status_message = Some(format!("Carpeta creada: {name}"));
                                }
                            }
                        }
                        "delete_bookmark_folder" => {
                            let name = v["name"].as_str().unwrap_or("").trim().to_string();
                            if !name.is_empty() {
                                let mut st = state.lock().unwrap();
                                st.persisted.bookmark_folders.retain(|f| f != &name);
                                for b in st.persisted.bookmarks.iter_mut() {
                                    if b.folder == name {
                                        b.folder.clear();
                                    }
                                }
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "save_bookmark_to_folder" => {
                            let folder = v["folder"].as_str().unwrap_or("").trim().to_string();
                            let url_in = v["url"].as_str().unwrap_or("").trim().to_string();
                            let title_in = v["title"].as_str().unwrap_or("").trim().to_string();
                            let mut st = state.lock().unwrap();
                            let active_tab = st.tabs.iter().find(|t| t.id == st.active_tab_id).cloned();
                            let target_url = if !url_in.is_empty() { url_in } else { active_tab.as_ref().map(|t| t.url.clone()).unwrap_or_default() };
                            if !target_url.is_empty() {
                                if !folder.is_empty() && !st.persisted.bookmark_folders.iter().any(|f| f == &folder) {
                                    st.persisted.bookmark_folders.push(folder.clone());
                                }
                                if let Some(b) = st.persisted.bookmarks.iter_mut().find(|b| b.url == target_url) {
                                    b.folder = folder.clone();
                                    if b.favicon.is_empty() {
                                        if let Some(at) = active_tab.as_ref().filter(|t| t.url == target_url) {
                                            b.favicon = at.favicon.clone();
                                        }
                                    }
                                } else {
                                    let title = if !title_in.is_empty() {
                                        title_in
                                    } else {
                                        active_tab.as_ref().map(|t| t.title.clone()).unwrap_or_else(|| target_url.clone())
                                    };
                                    let fav = active_tab.as_ref().filter(|t| t.url == target_url).map(|t| t.favicon.clone()).unwrap_or_default();
                                    st.persisted.bookmarks.push(BookmarkItem {
                                        title,
                                        url: target_url,
                                        favicon: fav,
                                        folder: folder.clone(),
                                    });
                                }
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "remove_bookmark" => {
                            let url = v["url"].as_str().unwrap_or("").trim().to_string();
                            if !url.is_empty() {
                                let mut st = state.lock().unwrap();
                                st.persisted.bookmarks.retain(|b| b.url != url);
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "reorder_bookmark" => {
                            let from_url = v["from_url"].as_str().unwrap_or("").trim();
                            let to_url = v["to_url"].as_str().unwrap_or("").trim();
                            if !from_url.is_empty() && !to_url.is_empty() && from_url != to_url {
                                let mut st = state.lock().unwrap();
                                let from_idx = st.persisted.bookmarks.iter().position(|b| b.url == from_url);
                                let to_idx = st.persisted.bookmarks.iter().position(|b| b.url == to_url);
                                if let (Some(fi), Some(ti)) = (from_idx, to_idx) {
                                    let item = st.persisted.bookmarks.remove(fi);
                                    st.persisted.bookmarks.insert(ti, item);
                                    save_persisted(&paths.state_file, &st.persisted);
                                }
                            }
                        }
                        "reopen_closed_tab" => {
                            let popped = state.lock().unwrap().closed_tabs.pop();
                            if let Some(mut tab) = popped {
                                let new_id = format!(
                                    "tab-{}",
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_millis())
                                        .unwrap_or(0)
                                );
                                tab.id = new_id.clone();
                                let (ua, tr, zoom) = {
                                    let mut st = state.lock().unwrap();
                                    st.tabs.push(tab.clone());
                                    st.active_tab_id = new_id.clone();
                                    st.overlay = "none".into();
                                    let (_, tr, _) = layout_bounds(&window, &st);
                                    let ua = ua_string(&st.persisted.ua_profile, &tab.url, false).to_string();
                                    (ua, tr, st.persisted.text_zoom)
                                };
                                if let Some(wv) = create_tab_webview(&window, &tab, &ua, &paths, proxy.clone(), tr) {
                                    let _ = wv.zoom(zoom as f64 / 100.0);
                                    tab_webviews.insert(new_id, wv);
                                }
                            }
                        }
                        "create_profile" => {
                            let name = v["name"].as_str().unwrap_or("Nuevo perfil").trim().to_string();
                            let color = v["color"].as_str().unwrap_or("#C43E37").to_string();
                            let ts = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            let id = format!("prof-{ts}");
                            let mut st = state.lock().unwrap();
                            st.persisted.profiles.push(UserProfile {
                                id: id.clone(),
                                name: if name.is_empty() { "Nuevo perfil".into() } else { name.clone() },
                                email: String::new(),
                                provider: "local".into(),
                                avatar_color: color,
                                sync_enabled: false,
                                last_synced: ts,
                                source_browser: String::new(),
                                sub_profiles: Vec::new(),
                                active_sub_profile_id: "all".to_string(),
                            });
                            st.persisted.active_profile_id = id;
                            save_persisted(&paths.state_file, &st.persisted);
                            st.status_message = Some(format!("Perfil creado: {}", if name.is_empty() { "Nuevo perfil" } else { &name }));
                        }
                        "switch_profile" => {
                            if let Some(pid) = v["id"].as_str() {
                                let (cookies_to_inject, tid) = {
                                    let mut st = state.lock().unwrap();
                                    let mut cks = Vec::new();
                                    if let Some(p) = st.persisted.profiles.iter().find(|p| p.id == pid).cloned() {
                                        st.persisted.active_profile_id = p.id;
                                        cks = browser_import::apply_active_profile_view(&mut st.persisted);
                                        save_persisted(&paths.state_file, &st.persisted);
                                        st.status_message = Some(format!("Perfil activo: {}", p.name));
                                    }
                                    (cks, st.active_tab_id.clone())
                                };
                                if !cookies_to_inject.is_empty() {
                                    let wv_ref = tab_webviews.get(&tid).unwrap_or(&shell_wv);
                                    let _ = browser_import::inject_cookies_into_webview(wv_ref, &cookies_to_inject);
                                }
                            }
                        }
                        "switch_sub_profile" => {
                            let pid = v["profile_id"].as_str().unwrap_or("");
                            let sid = v["sub_id"].as_str().unwrap_or("all");
                            let (cookies_to_inject, tid) = {
                                let mut st = state.lock().unwrap();
                                let mut cks = Vec::new();
                                if let Some(p) = st.persisted.profiles.iter_mut().find(|p| p.id == pid) {
                                    p.active_sub_profile_id = sid.to_string();
                                    let sub_label = if sid == "all" {
                                        "Todos los sub-perfiles".to_string()
                                    } else {
                                        p.sub_profiles.iter().find(|s| s.id == sid).map(|s| s.name.clone()).unwrap_or_else(|| sid.to_string())
                                    };
                                    let pname = p.name.clone();
                                    st.persisted.active_profile_id = pid.to_string();
                                    cks = browser_import::apply_active_profile_view(&mut st.persisted);
                                    save_persisted(&paths.state_file, &st.persisted);
                                    st.status_message = Some(format!("{pname} · Modo activo: {sub_label}"));
                                }
                                (cks, st.active_tab_id.clone())
                            };
                            if !cookies_to_inject.is_empty() {
                                let wv_ref = tab_webviews.get(&tid).unwrap_or(&shell_wv);
                                let _ = browser_import::inject_cookies_into_webview(wv_ref, &cookies_to_inject);
                            }
                        }
                        "toggle_profile_sync" => {
                            if let Some(pid) = v["id"].as_str() {
                                let ts = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map(|d| d.as_secs())
                                    .unwrap_or(0);
                                let mut st = state.lock().unwrap();
                                if let Some(p) = st.persisted.profiles.iter_mut().find(|p| p.id == pid) {
                                    p.sync_enabled = !p.sync_enabled;
                                    if p.sync_enabled { p.last_synced = ts; }
                                    save_persisted(&paths.state_file, &st.persisted);
                                }
                            }
                        }
                        "delete_profile" => {
                            if let Some(pid) = v["id"].as_str() {
                                let mut st = state.lock().unwrap();
                                if st.persisted.profiles.len() > 1 {
                                    st.persisted.profiles.retain(|p| p.id != pid);
                                    if st.persisted.active_profile_id == pid {
                                        st.persisted.active_profile_id = st.persisted.profiles[0].id.clone();
                                    }
                                    save_persisted(&paths.state_file, &st.persisted);
                                }
                            }
                        }
                        "set_autofill_prefs" => {
                            let mut st = state.lock().unwrap();
                            if let Some(b) = v["auto_detect_accounts"].as_bool() {
                                st.persisted.auto_detect_accounts = b;
                            }
                            if let Some(b) = v["autofill_enabled"].as_bool() {
                                st.persisted.autofill_enabled = b;
                            }
                            if let Some(b) = v["offer_save_passwords"].as_bool() {
                                st.persisted.offer_save_passwords = b;
                            }
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "save_pending_cred" => {
                            let mut st = state.lock().unwrap();
                            if let Some(p) = st.pending_cred_prompt.take() {
                                let id = format!("c-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(1));
                                st.persisted.credentials.push(SavedCredential {
                                    id,
                                    site: p.site,
                                    username: p.username,
                                    password: p.password,
                                    note: String::new(),
                                });
                                save_persisted(&paths.state_file, &st.persisted);
                                st.status_message = Some("Contraseña guardada en bóveda".into());
                            }
                        }
                        "dismiss_pending_cred" => {
                            state.lock().unwrap().pending_cred_prompt = None;
                        }
                        "win_minimize" => {
                            window.set_minimized(true);
                        }
                        "win_maximize" => {
                            let next = !window.is_maximized();
                            window.set_maximized(next);
                            state.lock().unwrap().is_maximized = next;
                        }
                        "win_close" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.saved_session_urls = st
                                .tabs
                                .iter()
                                .filter(|t| !t.is_incognito && t.url != "parrot://settings" && !is_direct_download_url(&t.url))
                                .map(|t| t.url.clone())
                                .collect();
                            save_persisted(&paths.state_file, &st.persisted);
                            *control_flow = ControlFlow::Exit;
                        }
                        "win_drag" => {
                            let _ = window.drag_window();
                        }
                        "reorder_tab" => {
                            if let (Some(id), Some(to_idx)) = (v["id"].as_str(), v["to_index"].as_u64()) {
                                let mut st = state.lock().unwrap();
                                if let Some(from_idx) = st.tabs.iter().position(|t| t.id == id) {
                                    let item = st.tabs.remove(from_idx);
                                    let target = (to_idx as usize).min(st.tabs.len());
                                    st.tabs.insert(target, item);
                                }
                            }
                        }
                        "detach_tab" => {
                            if let Some(id) = v["id"].as_str() {
                                let sx = v["screen_x"].as_i64().unwrap_or(120) as i32;
                                let sy = v["screen_y"].as_i64().unwrap_or(120) as i32;
                                let (detached_url, next_active, total_before) = {
                                    let st = state.lock().unwrap();
                                    let u = st.tabs.iter().find(|t| t.id == id).map(|t| t.url.clone()).unwrap_or_default();
                                    (u, st.active_tab_id.clone(), st.tabs.len())
                                };
                                if total_before > 1 && !detached_url.is_empty() && detached_url != "parrot://settings" {
                                    if let Ok(exe) = std::env::current_exe() {
                                        let _ = Command::new(exe)
                                            .arg("--url")
                                            .arg(&detached_url)
                                            .arg("--pos")
                                            .arg(format!("{},{}", (sx - 180).max(20), (sy - 20).max(20)))
                                            .spawn();
                                    }
                                    let next_id = {
                                        let mut st = state.lock().unwrap();
                                        st.tabs.retain(|t| t.id != id);
                                        if next_active == id {
                                            st.active_tab_id = st.tabs.last().map(|t| t.id.clone()).unwrap_or_default();
                                        }
                                        st.active_tab_id.clone()
                                    };
                                    if let Some(next_wv) = tab_webviews.get(&next_id) {
                                        let _ = next_wv.set_visible(true);
                                    }
                                    tab_webviews.remove(id);
                                }
                            }
                        }
                        "duplicate_tab" => {
                            if let Some(id) = v["id"].as_str() {
                                let new_id = format!(
                                    "tab-{}",
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_millis())
                                        .unwrap_or(0)
                                );
                                let dup_opt = {
                                    let mut st = state.lock().unwrap();
                                    if let Some(pos) = st.tabs.iter().position(|t| t.id == id) {
                                        let mut dup = st.tabs[pos].clone();
                                        dup.id = new_id.clone();
                                        dup.is_pinned = false;
                                        st.tabs.insert(pos + 1, dup.clone());
                                        st.active_tab_id = new_id.clone();
                                        let (_, tr, _) = layout_bounds(&window, &st);
                                        let ua = ua_string(&st.persisted.ua_profile, &dup.url, false).to_string();
                                        let zoom = st.persisted.text_zoom;
                                        Some((dup, ua, tr, zoom))
                                    } else {
                                        None
                                    }
                                };
                                if let Some((dup, ua, tr, zoom)) = dup_opt {
                                    if dup.url != "parrot://settings" && dup.url != "parrot://newtab" && dup.url != "parrot://downloads" && dup.url != "parrot://sari" {
                                        if let Some(wv) = create_tab_webview(&window, &dup, &ua, &paths, proxy.clone(), tr) {
                                            let _ = wv.zoom(zoom as f64 / 100.0);
                                            tab_webviews.insert(new_id, wv);
                                        }
                                    }
                                }
                            }
                        }
                        "pin_tab" => {
                            if let Some(id) = v["id"].as_str() {
                                let mut st = state.lock().unwrap();
                                if let Some(pos) = st.tabs.iter().position(|t| t.id == id) {
                                    let next_pin = !st.tabs[pos].is_pinned;
                                    st.tabs[pos].is_pinned = next_pin;
                                    let item = st.tabs.remove(pos);
                                    let insert_at = if next_pin {
                                        st.tabs.iter().take_while(|t| t.is_pinned).count()
                                    } else {
                                        st.tabs.iter().take_while(|t| t.is_pinned).count()
                                    };
                                    st.tabs.insert(insert_at, item);
                                }
                            }
                        }
                        "mute_tab" => {
                            if let Some(id) = v["id"].as_str() {
                                let next_mute = {
                                    let mut st = state.lock().unwrap();
                                    if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                                        t.is_muted = !t.is_muted;
                                        t.is_muted
                                    } else {
                                        false
                                    }
                                };
                                if let Some(wv) = tab_webviews.get(id) {
                                    let _ = wv.evaluate_script(&format!(
                                        "document.querySelectorAll('video,audio').forEach(function(m){{m.muted={};}});",
                                        if next_mute { "true" } else { "false" }
                                    ));
                                }
                            }
                        }
                        "close_other_tabs" => {
                            if let Some(id) = v["id"].as_str() {
                                let removed: Vec<String> = {
                                    let mut st = state.lock().unwrap();
                                    let rem: Vec<String> = st.tabs.iter().filter(|t| t.id != id && !t.is_pinned).map(|t| t.id.clone()).collect();
                                    st.tabs.retain(|t| t.id == id || t.is_pinned);
                                    st.active_tab_id = id.to_string();
                                    rem
                                };
                                if let Some(wv) = tab_webviews.get(id) {
                                    let _ = wv.set_visible(true);
                                }
                                for rid in removed {
                                    tab_webviews.remove(&rid);
                                }
                            }
                        }
                        "close_tabs_right" => {
                            if let Some(id) = v["id"].as_str() {
                                let removed: Vec<String> = {
                                    let mut st = state.lock().unwrap();
                                    if let Some(pos) = st.tabs.iter().position(|t| t.id == id) {
                                        let rem: Vec<String> = st.tabs.iter().skip(pos + 1).filter(|t| !t.is_pinned).map(|t| t.id.clone()).collect();
                                        let mut idx = 0usize;
                                        st.tabs.retain(|t| {
                                            let keep = idx <= pos || t.is_pinned;
                                            idx += 1;
                                            keep
                                        });
                                        if !st.tabs.iter().any(|t| t.id == st.active_tab_id) {
                                            st.active_tab_id = id.to_string();
                                        }
                                        rem
                                    } else {
                                        vec![]
                                    }
                                };
                                for rid in removed {
                                    tab_webviews.remove(&rid);
                                }
                            }
                        }
                        "set_show_bookmarks_bar" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.show_bookmarks_bar = v["enabled"].as_bool().unwrap_or(false);
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "toggle_fullscreen" => {
                            let entering = window.fullscreen().is_none();
                            if entering {
                                window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                            } else {
                                window.set_fullscreen(None);
                            }
                            state.lock().unwrap().is_fullscreen = entering;
                        }
                        "print_page" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("window.print();");
                            }
                        }
                        "open_devtools" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                wv.open_devtools();
                            }
                        }
                        "set_vertical_tabs" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.vertical_tabs = v["enabled"].as_bool().unwrap_or(false);
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_startup_mode" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.startup_mode = v["mode"].as_str().unwrap_or("new_tab").to_string();
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_home_style" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.home_style = v["style"].as_str().unwrap_or("chrome").to_string();
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "toggle_split_view" => {
                            let target = v["id"].as_str().map(|s| s.to_string());
                            let mut new_split_tab: Option<(BrowserTab, String, i32)> = None;
                            {
                                let mut st = state.lock().unwrap();
                                if st.split_tab_id.is_some() && target.is_none() {
                                    st.split_tab_id = None;
                                } else if let Some(tid) = target {
                                    if st.split_tab_id.as_deref() == Some(&tid) {
                                        st.split_tab_id = None;
                                    } else {
                                        st.split_tab_id = Some(tid);
                                    }
                                } else {
                                    let active_id = st.active_tab_id.clone();
                                    let home_url = search_home(&st.persisted.search_engine).to_string();
                                    if let Some(at) = st.tabs.iter_mut().find(|t| t.id == active_id) {
                                        if at.url.starts_with("parrot://") {
                                            at.url = home_url.clone();
                                            at.title = "Inicio".into();
                                            if let Some(wv) = tab_webviews.get(&active_id) {
                                                let _ = wv.load_url(&home_url);
                                            }
                                        }
                                    }
                                    let existing_other = st
                                        .tabs
                                        .iter()
                                        .find(|t| t.id != active_id && !t.url.starts_with("parrot://"))
                                        .map(|t| t.id.clone());
                                    if let Some(oid) = existing_other {
                                        st.split_tab_id = Some(oid);
                                    } else {
                                        let new_id = format!(
                                            "tab-{}",
                                            std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .map(|d| d.as_millis())
                                                .unwrap_or(0)
                                        );
                                        let tab = BrowserTab {
                                            id: new_id.clone(),
                                            title: "Google".into(),
                                            url: home_url.clone(),
                                            is_incognito: false,
                                            is_desktop: false,
                                            is_loading: false,
                                            is_pinned: false,
                                            is_muted: false,
                                            is_playing_audio: false,
                                            favicon: String::new(),
                                            group_id: None,
                                            is_sleeping: false,
                                        };
                                        let ua = ua_string(&st.persisted.ua_profile, &home_url, false).to_string();
                                        let zoom = st.persisted.text_zoom;
                                        st.tabs.push(tab.clone());
                                        st.split_tab_id = Some(new_id);
                                        new_split_tab = Some((tab, ua, zoom));
                                    }
                                }
                            }
                            if let Some((tab, ua, zoom)) = new_split_tab {
                                let (_, tr, _) = {
                                    let st = state.lock().unwrap();
                                    layout_bounds(&window, &st)
                                };
                                if let Some(wv) = create_tab_webview(&window, &tab, &ua, &paths, proxy.clone(), tr) {
                                    let _ = wv.zoom(zoom as f64 / 100.0);
                                    tab_webviews.insert(tab.id, wv);
                                }
                            }
                        }
                        "create_tab_group" => {
                            if let Some(tab_id) = v["tab_id"].as_str() {
                                let name = v["name"].as_str().unwrap_or("Grupo").to_string();
                                let color = v["color"].as_str().unwrap_or("#4F6D7A").to_string();
                                let gid = format!(
                                    "grp-{}",
                                    std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|d| d.as_millis())
                                        .unwrap_or(0)
                                );
                                let mut st = state.lock().unwrap();
                                st.persisted.tab_groups.push(TabGroup {
                                    id: gid.clone(),
                                    name,
                                    color,
                                    collapsed: false,
                                });
                                if let Some(t) = st.tabs.iter_mut().find(|t| t.id == tab_id) {
                                    t.group_id = Some(gid);
                                }
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "toggle_tab_group" => {
                            if let Some(gid) = v["group_id"].as_str() {
                                let mut st = state.lock().unwrap();
                                if let Some(g) = st.persisted.tab_groups.iter_mut().find(|g| g.id == gid) {
                                    g.collapsed = !g.collapsed;
                                    save_persisted(&paths.state_file, &st.persisted);
                                }
                            }
                        }
                        "remove_from_group" => {
                            if let Some(tab_id) = v["tab_id"].as_str() {
                                let mut st = state.lock().unwrap();
                                if let Some(t) = st.tabs.iter_mut().find(|t| t.id == tab_id) {
                                    t.group_id = None;
                                }
                            }
                        }
                        "read_aloud" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("if(window.speechSynthesis){if(speechSynthesis.speaking){speechSynthesis.cancel();}else{var u=new SpeechSynthesisUtterance((document.body.innerText||'').slice(0,4000));u.lang='es-ES';speechSynthesis.speak(u);}}");
                            }
                        }
                        "translate_page" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("if(window.__parrotStartTranslate)window.__parrotStartTranslate('es');");
                            }
                        }
                        "save_page" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("(function(){var a=document.createElement('a');a.href=URL.createObjectURL(new Blob([document.documentElement.outerHTML],{type:'text/html'}));a.download=(document.title||'pagina')+'.html';a.click();})();");
                            }
                        }
                        "open_folder" => {
                            let _ = open::that(&paths.downloads_dir);
                        }
                        "show_in_folder" => {
                            let p = v["path"].as_str().unwrap_or("");
                            if !p.is_empty() && std::path::Path::new(p).exists() {
                                let _ = Command::new("explorer").args(["/select,", p]).spawn();
                            } else {
                                let _ = open::that(&paths.downloads_dir);
                            }
                        }
                        "remove_download" => {
                            let id = v["id"].as_str().unwrap_or("");
                            let mut st = state.lock().unwrap();
                            if let Some(pos) = st.persisted.downloads.iter().position(|d| d.id == id) {
                                if st.persisted.downloads[pos].removed {
                                    st.persisted.downloads.remove(pos);
                                } else {
                                    st.persisted.downloads[pos].removed = true;
                                }
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "clear_downloads" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.downloads.clear();
                            save_persisted(&paths.state_file, &st.persisted);
                            st.status_message = Some("Historial de descargas borrado".into());
                        }
                        "toggle_pause_download" => {
                            let st = state.lock().unwrap();
                            let prev = st.download_paused.load(Ordering::Relaxed);
                            st.download_paused.store(!prev, Ordering::Relaxed);
                            drop(st);
                            let _ = proxy.send_event(UserEvent::SyncUi);
                        }
                        "cancel_download" => {
                            let native_path = {
                                let mut st = state.lock().unwrap();
                                st.download_cancelled.store(true, Ordering::Relaxed);
                                st.download_paused.store(false, Ordering::Relaxed);
                                st.native_dl_done.store(true, Ordering::Relaxed);
                                st.download_progress = None;
                                st.native_dl_dest.take().map(|(_, p)| p)
                            };
                            if let Some(p) = native_path {
                                let crdl = PathBuf::from(format!("{}.crdownload", p.display()));
                                let _ = fs::remove_file(&crdl);
                            }
                            let _ = shell_wv.evaluate_script("if(window.onDownloadFinished)window.onDownloadFinished();");
                            let _ = proxy.send_event(UserEvent::SyncUi);
                        }
                        "set_show_downloads_btn" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.show_downloads_btn = v["enabled"].as_bool().unwrap_or(true);
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "clear_site_cookies" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("try{document.cookie.split(';').forEach(function(c){document.cookie=c.replace(/^ +/,'').replace(/=.*/,'=;expires='+new Date().toUTCString()+';path=/');});localStorage.clear();sessionStorage.clear();}catch(e){}");
                            }
                            state.lock().unwrap().status_message = Some("Cookies y datos del sitio limpiados".into());
                        }
                        "clear_data" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.history.clear();
                            save_persisted(&paths.state_file, &st.persisted);
                            st.status_message = Some("Historial limpiado".into());
                        }
                        "clear_data_granular" => {
                            let clr_hist = v["history"].as_bool().unwrap_or(false);
                            let clr_dl = v["downloads"].as_bool().unwrap_or(false);
                            let clr_creds = v["credentials"].as_bool().unwrap_or(false);
                            let clr_cookies = v["cookies"].as_bool().unwrap_or(false);
                            let tid = {
                                let mut st = state.lock().unwrap();
                                if clr_hist { st.persisted.history.clear(); }
                                if clr_dl { st.persisted.downloads.clear(); }
                                if clr_creds { st.persisted.credentials.clear(); }
                                save_persisted(&paths.state_file, &st.persisted);
                                st.status_message = Some("Datos seleccionados eliminados".into());
                                st.active_tab_id.clone()
                            };
                            if clr_cookies {
                                if let Some(wv) = tab_webviews.get(&tid) {
                                    let _ = wv.evaluate_script("document.cookie.split(';').forEach(function(c){document.cookie=c.trim().split('=')[0]+'=;expires=Thu, 01 Jan 1970 00:00:00 GMT;path=/';});try{localStorage.clear();sessionStorage.clear();}catch(_){}");
                                }
                            }
                        }
                        "export_backup" => {
                            let st = state.lock().unwrap();
                            let txt = serde_json::to_string_pretty(&st.persisted).unwrap_or_default();
                            drop(st);
                            let dest = rfd::FileDialog::new()
                                .set_title("Guardar respaldo de Parrot Browser")
                                .set_file_name("parrot_backup.json")
                                .add_filter("Respaldo Parrot JSON", &["json"])
                                .save_file()
                                .unwrap_or_else(|| paths.downloads_dir.join("parrot_backup.json"));
                            if !txt.is_empty() && fs::write(&dest, txt).is_ok() {
                                let _ = proxy.send_event(UserEvent::Toast(format!("Respaldo guardado en {}", dest.display())));
                            } else {
                                let _ = proxy.send_event(UserEvent::Toast("No se pudo guardar el respaldo.".into()));
                            }
                        }
                        "import_backup" => {
                            if let Some(src) = rfd::FileDialog::new()
                                .set_title("Restaurar respaldo de Parrot Browser")
                                .add_filter("Respaldo Parrot JSON", &["json"])
                                .pick_file()
                            {
                                match fs::read_to_string(&src).ok().and_then(|s| serde_json::from_str::<PersistedState>(&s).ok()) {
                                    Some(restored) => {
                                        let mut st = state.lock().unwrap();
                                        st.persisted = restored;
                                        save_persisted(&paths.state_file, &st.persisted);
                                        st.status_message = Some("Respaldo restaurado correctamente (perfiles, marcadores, contraseñas y ajustes).".into());
                                    }
                                    None => {
                                        let _ = proxy.send_event(UserEvent::Toast("El archivo seleccionado no es un respaldo válido de Parrot.".into()));
                                    }
                                }
                            }
                        }
                        "scan_browsers" => {
                            let found = browser_import::scan_installed_browsers();
                            let count = found.len();
                            let mut st = state.lock().unwrap();
                            st.detected_browsers = found;
                            st.status_message = Some(format!("Se detectaron {count} perfiles de navegadores instalados."));
                        }
                        "import_browser_all" => {
                            let browser = v["browser"].as_str().unwrap_or("").trim().to_string();
                            if !browser.is_empty() {
                                let mut st = state.lock().unwrap();
                                let detected = st.detected_browsers.clone();
                                let msg = browser_import::import_entire_browser(&browser, &detected, &mut st.persisted);
                                save_persisted(&paths.state_file, &st.persisted);
                                st.status_message = Some(msg);
                            }
                        }
                        "import_passwords_csv" => {
                            if let Some(src) = rfd::FileDialog::new()
                                .set_title("Importar contraseñas CSV (Edge, Chrome, Firefox, Opera, Opera GX)")
                                .add_filter("Contraseñas CSV", &["csv"])
                                .pick_file()
                            {
                                match browser_import::parse_passwords_csv(&src) {
                                    Ok(creds) => {
                                        let mut st = state.lock().unwrap();
                                        let mut added = 0usize;
                                        for c in &creds {
                                            if !st.persisted.credentials.iter().any(|x| x.site.eq_ignore_ascii_case(&c.site) && x.username.eq_ignore_ascii_case(&c.username)) {
                                                st.persisted.credentials.push(c.clone());
                                                added += 1;
                                            }
                                        }
                                        // Also save into active browser profile's active sub-profile if any
                                        let apid = st.persisted.active_profile_id.clone();
                                        if let Some(prof) = st.persisted.profiles.iter_mut().find(|p| p.id == apid) {
                                            let sid = prof.active_sub_profile_id.clone();
                                            let target = if sid == "all" {
                                                prof.sub_profiles.first_mut()
                                            } else {
                                                prof.sub_profiles.iter_mut().find(|s| s.id == sid)
                                            };
                                            if let Some(sp) = target {
                                                for c in &creds {
                                                    if !sp.credentials.iter().any(|x| x.site.eq_ignore_ascii_case(&c.site) && x.username.eq_ignore_ascii_case(&c.username)) {
                                                        sp.credentials.push(c.clone());
                                                    }
                                                }
                                            }
                                        }
                                        save_persisted(&paths.state_file, &st.persisted);
                                        st.status_message = Some(format!(
                                            "Se importaron {added} contraseñas y sugerencias de autocompletado."
                                        ));
                                    }
                                    Err(e) => {
                                        let _ = proxy.send_event(UserEvent::Toast(e));
                                    }
                                }
                            }
                        }
                        "import_browser_profile" => {
                            let browser = v["browser"].as_str().unwrap_or("Navegador").to_string();
                            let pname = v["profile_name"].as_str().unwrap_or("Principal").to_string();
                            let email = v["email"].as_str().unwrap_or("").to_string();
                            let dir = PathBuf::from(v["profile_dir"].as_str().unwrap_or(""));
                            if dir.exists() {
                                let mut st = state.lock().unwrap();
                                let msg = browser_import::import_browser_profile_data(
                                    &browser,
                                    &pname,
                                    &email,
                                    &dir,
                                    &mut st.persisted,
                                );
                                save_persisted(&paths.state_file, &st.persisted);
                                st.status_message = Some(msg);
                            }
                        }
                        "import_custom_browser_dir" => {
                            if let Some(dir) = rfd::FileDialog::new()
                                .set_title("Seleccionar carpeta de perfil (Chrome, Edge, Opera, Opera Mini, Opera GX, Firefox, Chromium)")
                                .pick_folder()
                            {
                                let folder_name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("Personalizado").to_string();
                                let mut st = state.lock().unwrap();
                                let msg = browser_import::import_browser_profile_data(
                                    "Otro navegador",
                                    &folder_name,
                                    "",
                                    &dir,
                                    &mut st.persisted,
                                );
                                save_persisted(&paths.state_file, &st.persisted);
                                st.status_message = Some(msg);
                            }
                        }
                        "export_session_cookies" => {
                            let dest = rfd::FileDialog::new()
                                .set_title("Exportar sesión y cookies de Parrot")
                                .set_file_name("Parrot-Session-Cookies.json")
                                .add_filter("Sesión y Cookies JSON", &["json"])
                                .save_file();
                            if let Some(dest) = dest {
                                let (tid, persisted_snap) = {
                                    let st = state.lock().unwrap();
                                    (st.active_tab_id.clone(), st.persisted.clone())
                                };
                                let wv_ref = tab_webviews.get(&tid).unwrap_or(&shell_wv);
                                match browser_import::export_parrot_session_file(wv_ref, &persisted_snap, &dest) {
                                    Ok(cnt) => {
                                        let _ = proxy.send_event(UserEvent::Toast(format!(
                                            "Sesión exportada ({cnt} cookies, perfiles y marcadores) en {}",
                                            dest.display()
                                        )));
                                    }
                                    Err(e) => {
                                        let _ = proxy.send_event(UserEvent::Toast(e));
                                    }
                                }
                            }
                        }
                        "import_session_cookies" => {
                            if let Some(src) = rfd::FileDialog::new()
                                .set_title("Importar cookies / sesión (JSON o Netscape cookies.txt)")
                                .add_filter("Cookies y Sesiones (JSON / TXT)", &["json", "txt"])
                                .pick_file()
                            {
                                match browser_import::parse_cookies_file(&src) {
                                    Ok((cookies, maybe_bundle)) => {
                                        let tid = state.lock().unwrap().active_tab_id.clone();
                                        let wv_ref = tab_webviews.get(&tid).unwrap_or(&shell_wv);
                                        match browser_import::inject_cookies_into_webview(wv_ref, &cookies) {
                                            Ok(added) => {
                                                if let Some(bundle) = maybe_bundle {
                                                    let mut st = state.lock().unwrap();
                                                    for p in bundle.profiles {
                                                        if !st.persisted.profiles.iter().any(|x| x.id == p.id || (!p.email.is_empty() && x.email.eq_ignore_ascii_case(&p.email))) {
                                                            st.persisted.profiles.push(p);
                                                        }
                                                    }
                                                    for b in bundle.bookmarks {
                                                        if !st.persisted.bookmarks.iter().any(|x| x.url.eq_ignore_ascii_case(&b.url)) {
                                                            st.persisted.bookmarks.push(b);
                                                        }
                                                    }
                                                    save_persisted(&paths.state_file, &st.persisted);
                                                }
                                                if let Some(active_wv) = tab_webviews.get(&tid) {
                                                    let _ = active_wv.evaluate_script("location.reload();");
                                                }
                                                let _ = proxy.send_event(UserEvent::Toast(format!(
                                                    "Se importaron {added} cookies/sesiones directamente en Parrot."
                                                )));
                                            }
                                            Err(e) => {
                                                let _ = proxy.send_event(UserEvent::Toast(e));
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let _ = proxy.send_event(UserEvent::Toast(e));
                                    }
                                }
                            }
                        }
                        "find_in_page" => {
                            let q = v["q"].as_str().unwrap_or("");
                            let backwards = v["backwards"].as_bool().unwrap_or(false);
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let esc = serde_json::to_string(q).unwrap_or_default();
                                let _ = wv.evaluate_script(&format!("window.find({esc}, false, {backwards}, true);"));
                            }
                        }
                        "reader_mode" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("document.body.style.maxWidth='720px';document.body.style.margin='0 auto';document.body.style.lineHeight='1.7';");
                            }
                        }
                        "toggle_desktop" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("location.reload()");
                            }
                        }
                        "fetch_yt_formats" | "fetch_yt_for_addocks" => {
                            let (url, captured) = {
                                let st = state.lock().unwrap();
                                let u = v["url"]
                                    .as_str()
                                    .map(String::from)
                                    .or_else(|| st.tabs.iter().find(|t| is_yt_watch(&t.url)).map(|t| t.url.clone()))
                                    .unwrap_or_default();
                                let cap = youtube::extract_video_id(&u).and_then(|vid| st.captured_yt_streams.get(&vid).cloned());
                                (u, cap)
                            };
                            let p = proxy.clone();
                            std::thread::spawn(move || {
                                let res = youtube::fetch_youtube_formats_with_fallback(&url, captured);
                                let _ = p.send_event(UserEvent::YtFormats(res));
                            });
                        }
                        "download_yt" => {
                            let url = v["url"].as_str().unwrap_or("").to_string();
                            let option_id = v["option_id"].as_str().unwrap_or("audio_320").to_string();
                            let (captured, display_name) = {
                                let st = state.lock().unwrap();
                                let cap = youtube::extract_video_id(&url).and_then(|vid| st.captured_yt_streams.get(&vid).cloned());
                                let raw_t = cap
                                    .as_ref()
                                    .map(|c| c.0.clone())
                                    .filter(|t| !t.is_empty())
                                    .or_else(|| st.tabs.iter().find(|t| t.url == url).map(|t| t.title.clone()))
                                    .unwrap_or_else(|| "Multimedia".into());
                                let clean_t = raw_t.replace(" - YouTube", "").trim().to_string();
                                let ext = match option_id.as_str() {
                                    "audio_min" | "audio_320" => "mp3",
                                    "audio_128" => "m4a",
                                    "audio_opus" => "opus",
                                    "audio_flac" => "flac",
                                    "audio_wav" => "wav",
                                    _ => "mp4",
                                };
                                (cap, format!("{clean_t}.{ext}"))
                            };
                            let dl_dir = paths.downloads_dir.clone();
                            let st_arc = Arc::clone(&state);
                            let state_file = paths.state_file.clone();
                            let p = proxy.clone();
                            let p2 = proxy.clone();
                            let dn2 = display_name.clone();
                            let _ = p.send_event(UserEvent::DownloadProgress(Some((
                                display_name,
                                youtube::DownloadProgressInfo {
                                    pct: 1,
                                    speed: String::new(),
                                    detail: "Iniciando descarga...".into(),
                                },
                            ))));
                            std::thread::spawn(move || {
                                let res = youtube::download_youtube_media_with_fallback(&url, &option_id, &dl_dir, captured, |info| {
                                    let _ = p2.send_event(UserEvent::DownloadProgress(Some((dn2.clone(), info))));
                                });
                                match res {
                                    Ok((fname, out_path, stream_url)) => {
                                        let now = std::time::SystemTime::now()
                                            .duration_since(std::time::UNIX_EPOCH)
                                            .map(|d| d.as_secs())
                                            .unwrap_or(0);
                                        let dl_id = format!("dl-{now}-yt");
                                        {
                                            let mut st = st_arc.lock().unwrap();
                                            st.persisted.downloads.insert(
                                                0,
                                                DownloadEntry {
                                                    id: dl_id.clone(),
                                                    file_name: fname.clone(),
                                                    url: stream_url,
                                                    path: out_path.to_string_lossy().to_string(),
                                                    timestamp: now,
                                                    removed: false,
                                                },
                                            );
                                            save_persisted(&state_file, &st.persisted);
                                        }
                                        let _ = p.send_event(UserEvent::DownloadCompletedId(dl_id));
                                    }
                                    Err(e) => {
                                        let _ = p.send_event(UserEvent::DownloadProgress(None));
                                        let _ = p.send_event(UserEvent::Toast(e));
                                    }
                                }
                            });
                        }
                        "set_ab_mode" => {
                            let m = v["mode"].as_u64().unwrap_or(1).clamp(1, 5) as u8;
                            let tid = {
                                let mut st = state.lock().unwrap();
                                st.persisted.ab_mode = m;
                                save_persisted(&paths.state_file, &st.persisted);
                                st.active_tab_id.clone()
                            };
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("location.reload()");
                            }
                        }
                        "set_ab_engine" => {
                            let eng = v["engine"].as_str().unwrap_or("");
                            let en = v["enabled"].as_bool().unwrap_or(true);
                            let mut st = state.lock().unwrap();
                            match eng {
                                "network" => st.persisted.ab_engine_network = en,
                                "yt_skip" => st.persisted.ab_engine_yt_skip = en,
                                "dom" => st.persisted.ab_engine_dom = en,
                                "player" => st.persisted.ab_engine_player_strip = en,
                                "popups" => st.persisted.ab_engine_popups = en,
                                _ => {}
                            }
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "toggle_ab_whitelist" => {
                            let host = v["host"].as_str().unwrap_or("").trim().to_lowercase();
                            if !host.is_empty() {
                                let mut st = state.lock().unwrap();
                                if let Some(pos) = st.persisted.ab_whitelist.iter().position(|h| h == &host) {
                                    st.persisted.ab_whitelist.remove(pos);
                                } else {
                                    st.persisted.ab_whitelist.push(host);
                                }
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "set_home_theme" => {
                            let id = v["id"].as_str().unwrap_or("default").to_string();
                            let frame = v["frame"].as_str().unwrap_or("").to_string();
                            let toolbar = v["toolbar"].as_str().unwrap_or("").to_string();
                            let tab_text = v["tab_text"].as_str().unwrap_or("").to_string();
                            let accent = v["accent"].as_str().unwrap_or("").to_string();
                            let mut st = state.lock().unwrap();
                            st.persisted.home_theme_id = id;
                            st.persisted.theme_frame_color = frame;
                            st.persisted.theme_toolbar_color = toolbar;
                            st.persisted.theme_tab_text_color = tab_text;
                            st.persisted.theme_accent_color = accent;
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_home_bg" => {
                            let mode = v["mode"].as_str().unwrap_or("aurora").to_string();
                            let mut st = state.lock().unwrap();
                            st.persisted.home_bg_mode = mode;
                            if let Some(img) = v["image"].as_str() {
                                st.persisted.home_bg_image = img.to_string();
                            }
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "set_home_bg_url" => {
                            let raw_url = v["url"].as_str().unwrap_or("").trim().to_string();
                            if !raw_url.is_empty() {
                                let norm = if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
                                    raw_url
                                } else {
                                    format!("https://{raw_url}")
                                };
                                let low = norm.to_lowercase();
                                let mtype = if low.contains("youtube.com/watch") || low.contains("youtu.be/") || low.contains("youtube.com/shorts/") {
                                    "youtube"
                                } else if low.ends_with(".mp4") || low.ends_with(".webm") || low.ends_with(".mov") || low.contains(".mp4?") || low.contains(".webm?") {
                                    "video"
                                } else if low.ends_with(".gif") || low.ends_with(".png") || low.ends_with(".jpg") || low.ends_with(".jpeg") || low.ends_with(".webp") || low.contains(".gif?") || low.contains(".webp?") {
                                    "image"
                                } else {
                                    "web"
                                };
                                let mut st = state.lock().unwrap();
                                st.persisted.home_bg_mode = "media".into();
                                st.persisted.home_bg_media_url = norm;
                                st.persisted.home_bg_media_type = mtype.into();
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "set_home_bg_muted" => {
                            let muted = v["muted"].as_bool().unwrap_or(true);
                            let mut st = state.lock().unwrap();
                            st.persisted.home_bg_muted = muted;
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "pick_home_bg_image" => {
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Multimedia (Imagen, GIF, Video)", &["png", "jpg", "jpeg", "webp", "gif", "mp4", "webm", "mov", "mkv"])
                                .pick_file()
                            {
                                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("png").to_lowercase();
                                let is_vid = matches!(ext.as_str(), "mp4" | "webm" | "mov" | "mkv");
                                let bg_dir = paths.state_file.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
                                // Remove old home_bg_media.* files
                                if let Ok(rd) = fs::read_dir(&bg_dir) {
                                    for entry in rd.flatten() {
                                        if let Some(name) = entry.file_name().to_str() {
                                            if name.starts_with("home_bg_media.") {
                                                let _ = fs::remove_file(entry.path());
                                            }
                                        }
                                    }
                                }
                                let dest = bg_dir.join(format!("home_bg_media.{ext}"));
                                if fs::copy(&path, &dest).is_ok() {
                                    let port = ensure_bg_media_server(bg_dir);
                                    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(1);
                                    let url = format!("http://127.0.0.1:{port}/bg?v={ts}");
                                    let mut st = state.lock().unwrap();
                                    st.persisted.home_bg_mode = "media".into();
                                    st.persisted.home_bg_media_url = url;
                                    st.persisted.home_bg_media_type = if is_vid { "video".into() } else { "image".into() };
                                    save_persisted(&paths.state_file, &st.persisted);
                                }
                            }
                        }
                        "pin_home_site" => {
                            let url = v["url"].as_str().unwrap_or("").trim().to_string();
                            let title = v["title"].as_str().unwrap_or("").trim().to_string();
                            if !url.is_empty() {
                                let norm = if url.starts_with("http") { url } else { format!("https://{url}") };
                                let host = norm.split("://").nth(1).unwrap_or(&norm).split('/').next().unwrap_or("").to_string();
                                let fav = format!("https://www.google.com/s2/favicons?domain={host}&sz=64");
                                let mut st = state.lock().unwrap();
                                if !st.persisted.pinned_sites.iter().any(|s| s.url == norm) {
                                    st.persisted.pinned_sites.push(BookmarkItem {
                                        title: if title.is_empty() { host } else { title },
                                        url: norm,
                                        favicon: fav,
                                        folder: String::new(),
                                    });
                                    save_persisted(&paths.state_file, &st.persisted);
                                }
                            }
                        }
                        "unpin_home_site" => {
                            let url = v["url"].as_str().unwrap_or("").trim();
                            if !url.is_empty() {
                                let mut st = state.lock().unwrap();
                                st.persisted.pinned_sites.retain(|s| s.url != url);
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "media_toggle" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("var m=document.querySelector('video,audio');if(m){if(m.paused)m.play();else m.pause();}");
                            }
                        }
                        "media_prev" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("var b=document.querySelector('.ytp-prev-button,a[aria-label*=\"Anterior\"]');if(b)b.click();else history.back();");
                            }
                        }
                        "media_next" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("var b=document.querySelector('.ytp-next-button,a[aria-label*=\"Siguiente\"]');if(b)b.click();");
                            }
                        }
                        "media_mute" => {
                            let tid = state.lock().unwrap().active_tab_id.clone();
                            if let Some(wv) = tab_webviews.get(&tid) {
                                let _ = wv.evaluate_script("document.querySelectorAll('video,audio').forEach(function(m){m.muted=!m.muted;});");
                            }
                        }
                        "set_default_browser" => {
                            let _ = open::that("ms-settings:defaultapps");
                        }
                        "dismiss_default_prompt" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.default_browser_prompt_dismissed = true;
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "open_file" => {
                            if let Some(p) = v["path"].as_str() {
                                let _ = open::that(p);
                            }
                        }
                        "start_rewards" => {
                            let url = "https://www.bing.com/search?q=noticias+tecnologia+hoy".to_string();
                            let (tab_opt, ua, tr, zoom) = {
                                let mut st = state.lock().unwrap();
                                let tid = st.active_tab_id.clone();
                                if let Some(t) = st.tabs.iter_mut().find(|t| t.id == tid) {
                                    t.url = url.clone();
                                    t.title = "Bing Rewards".into();
                                }
                                let tab_opt = st.tabs.iter().find(|t| t.id == tid).cloned();
                                let (_, tr, _) = layout_bounds(&window, &st);
                                let ua = ua_string(&st.persisted.ua_profile, &url, false).to_string();
                                let zoom = st.persisted.text_zoom;
                                (tab_opt, ua, tr, zoom)
                            };
                            if let Some(tab) = tab_opt {
                                if let Some(wv) = tab_webviews.get(&tab.id) {
                                    let _ = wv.load_url(&url);
                                } else if let Some(wv) = create_tab_webview(&window, &tab, &ua, &paths, proxy.clone(), tr) {
                                    let _ = wv.zoom(zoom as f64 / 100.0);
                                    tab_webviews.insert(tab.id, wv);
                                }
                            }
                        }
                        "sari_set_persona" => {
                            let p = v["persona"].as_str().unwrap_or("femenina").to_string();
                            state.lock().unwrap().sari_persona = p;
                        }
                        "sari_clear" => {
                            let mut st = state.lock().unwrap();
                            st.sari_messages.truncate(1);
                            st.sari_attachments.clear();
                            st.sari_status.clear();
                        }
                        "sari_pick_files" => {
                            if let Some(files) = rfd::FileDialog::new()
                                .set_title("Adjuntar archivos para Sari (sin límite)")
                                .pick_files()
                            {
                                let p = proxy.clone();
                                std::thread::spawn(move || {
                                    let total = files.len();
                                    let mut extracted = Vec::with_capacity(total);
                                    for (idx, path) in files.iter().enumerate() {
                                        let _ = p.send_event(UserEvent::SariAttachProgress(format!(
                                            "Leyendo archivo {} de {}...",
                                            idx + 1,
                                            total
                                        )));
                                        extracted.push(sari_ai::extract_attachment_info(path));
                                    }
                                    let _ = p.send_event(UserEvent::SariAttachmentsAdded(extracted));
                                });
                            }
                        }
                        "sari_remove_attachment" => {
                            if let Some(idx) = v["index"].as_u64() {
                                let mut st = state.lock().unwrap();
                                if (idx as usize) < st.sari_attachments.len() {
                                    st.sari_attachments.remove(idx as usize);
                                }
                            }
                        }
                        "sari_open_file" => {
                            if let Some(fp) = v["path"].as_str() {
                                let _ = open::that(fp);
                            }
                        }
                        "sari_load_history" => {
                            if let Ok(msgs) = serde_json::from_value::<Vec<sari_ai::SariMessage>>(v["messages"].clone()) {
                                let mut st = state.lock().unwrap();
                                st.sari_messages = msgs;
                                st.sari_loading = false;
                                st.sari_status.clear();
                            }
                        }
                        "sari_paste_image" => {
                            let name = v["name"].as_str().unwrap_or("imagen_pegada.png").to_string();
                            let b64 = v["data_b64"].as_str().unwrap_or("");
                            if let Some(bytes) = decode_simple_b64(b64) {
                                let dir = paths.downloads_dir.join("Sari");
                                let _ = fs::create_dir_all(&dir);
                                let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(1);
                                let dest = dir.join(format!("pegado_{ts}_{name}"));
                                if fs::write(&dest, &bytes).is_ok() {
                                    let att = sari_ai::extract_attachment_info(&dest);
                                    state.lock().unwrap().sari_attachments.push(att);
                                }
                            }
                        }
                        "sari_tts" => {
                            let txt = v["text"].as_str().unwrap_or("").to_string();
                            let persona = v["persona"].as_str().unwrap_or("femenina").to_string();
                            let p = proxy.clone();
                            std::thread::spawn(move || {
                                let b64 = sari_ai::synthesize_sari_voice_mp3(&txt, &persona)
                                    .map(|bytes| base64_encode(&bytes));
                                let _ = p.send_event(UserEvent::SariTtsReady(b64));
                            });
                        }
                        "sari_transcribe_wav" => {
                            let wav_b64 = v["wav_b64"].as_str().unwrap_or("").to_string();
                            let auto_send = v["auto_send"].as_bool().unwrap_or(false);
                            let include_page = v["include_page"].as_bool().unwrap_or(false);
                            let study_mode = v["study_mode"].as_bool().unwrap_or(false);
                            let camera_img = v["camera_image"].as_str().map(|s| s.to_string()).filter(|s| !s.is_empty());
                            let p = proxy.clone();
                            std::thread::spawn(move || {
                                let Some(wav_bytes) = sari_voice::decode_b64(&wav_b64) else {
                                    if !auto_send {
                                        let _ = p.send_event(UserEvent::SariDictationReady(String::new()));
                                    }
                                    return;
                                };
                                let txt = sari_voice::transcribe_sari_wav(&wav_bytes).unwrap_or_default();
                                if auto_send {
                                    if !txt.trim().is_empty() {
                                        let _ = p.send_event(UserEvent::SariVoiceCallUtterance {
                                            text: txt,
                                            include_page,
                                            study_mode,
                                            camera_img,
                                        });
                                    }
                                } else {
                                    let _ = p.send_event(UserEvent::SariDictationReady(txt));
                                }
                            });
                        }
                        "fetch_omnibox_suggestions" => {
                            let q = v["q"].as_str().unwrap_or("").trim().to_string();
                            if !q.is_empty() && q.len() <= 120 {
                                let p = proxy.clone();
                                std::thread::spawn(move || {
                                    let enc = sari_ai::url_encode_component(&q);
                                    let api = format!("https://suggestqueries.google.com/complete/search?client=chrome&hl=es&q={enc}");
                                    let mut out: Vec<String> = Vec::new();
                                    if let Ok(resp) = ureq::get(&api)
                                        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/134.0.0.0 Safari/537.36")
                                        .timeout(std::time::Duration::from_secs(3))
                                        .call()
                                    {
                                        if let Ok(txt) = resp.into_string() {
                                            if let Ok(arr) = serde_json::from_str::<serde_json::Value>(&txt) {
                                                if let Some(list) = arr.get(1).and_then(|x| x.as_array()) {
                                                    for item in list.iter().take(3) {
                                                        if let Some(s) = item.as_str() {
                                                            let clean = s.trim();
                                                            if !clean.is_empty() && !clean.eq_ignore_ascii_case(&q) {
                                                                out.push(clean.to_string());
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    let _ = p.send_event(UserEvent::OmniboxSuggestionsReady { query: q, items: out });
                                });
                            }
                        }
                        "open_music_player" => {
                            let m = match v["mode"].as_str().unwrap_or("ytmusic") {
                                "youtube" => "youtube",
                                "spotify" => "spotify",
                                _ => "ytmusic",
                            };
                            let url = format!("http://127.0.0.1:{}/player?mode={m}", music_api::MUSIC_SERVER_PORT);
                            let existing_id = {
                                let st = state.lock().unwrap();
                                st.tabs.iter().find(|t| t.url == url).map(|t| t.id.clone())
                            };
                            if let Some(eid) = existing_id {
                                let mut st = state.lock().unwrap();
                                st.active_tab_id = eid;
                                st.overlay = "none".into();
                                st.menu_open = false;
                                drop(st);
                                let _ = proxy.send_event(UserEvent::SyncUi);
                            } else {
                                let _ = proxy.send_event(UserEvent::ExternalOpenUrl(url));
                            }
                        }
                        "discord_set_rpc" => {
                            let en = v["enabled"].as_bool().unwrap_or(true);
                            let mut ds = discord_state.lock().unwrap();
                            ds.rpc_enabled = en;
                            if en {
                                ds.force_reconnect = true;
                            }
                        }
                        "discord_reconnect" => {
                            let mut ds = discord_state.lock().unwrap();
                            ds.rpc_enabled = true;
                            ds.force_reconnect = true;
                            ds.rpc_status = "Buscando Discord en tu PC...".into();
                        }
                        "discord_set_app_id" => {
                            let id = v["app_id"].as_str().unwrap_or("").trim().to_string();
                            let mut ds = discord_state.lock().unwrap();
                            ds.app_id = id;
                            ds.force_reconnect = true;
                        }
                        "listen_create_room" => {
                            let code = discord_rpc::generate_room_code();
                            {
                                let mut ds = discord_state.lock().unwrap();
                                ds.room_code = code.clone();
                                ds.room_role = "host".into();
                                ds.room_status = format!("Sala activa: {code} (comparte el código)");
                                ds.pending_requests.clear();
                            }
                            let ds_c = discord_state.clone();
                            let p_c = proxy.clone();
                            let code_c = code.clone();
                            discord_rpc::spawn_room_listener(code, ds_c.clone(), move |ev| {
                                if ev["type"].as_str() == Some("join_req") {
                                    let req = discord_rpc::ListenJoinRequest {
                                        id: ev["id"].as_str().unwrap_or("req").to_string(),
                                        from: ev["from"].as_str().unwrap_or("Amigo").to_string(),
                                        room: code_c.clone(),
                                    };
                                    let mut ds = ds_c.lock().unwrap();
                                    if !ds.pending_requests.iter().any(|r| r.id == req.id) {
                                        ds.pending_requests.push(req);
                                    }
                                    drop(ds);
                                    let _ = p_c.send_event(UserEvent::SyncUi);
                                }
                            });
                        }
                        "listen_join_room" => {
                            let code = v["code"].as_str().unwrap_or("").trim().to_uppercase();
                            let who = v["name"].as_str().unwrap_or("Amigo en Parrot").to_string();
                            if !code.is_empty() {
                                {
                                    let mut ds = discord_state.lock().unwrap();
                                    ds.room_code = code.clone();
                                    ds.room_role = "guest".into();
                                    ds.room_status = format!("Solicitud enviada a {code} · esperando aprobación...");
                                }
                                let req_id = format!("req_{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(1));
                                discord_rpc::publish_room_event(&code, json!({ "type": "join_req", "id": req_id, "from": who }));
                                let ds_c = discord_state.clone();
                                let p_c = proxy.clone();
                                discord_rpc::spawn_room_listener(code.clone(), ds_c.clone(), move |ev| {
                                    match ev["type"].as_str().unwrap_or("") {
                                        "join_accept" => {
                                            ds_c.lock().unwrap().room_status = format!("Conectado escuchando juntos en {code}");
                                            let u = ev["url"].as_str().unwrap_or("").to_string();
                                            let ct = ev["currentTime"].as_f64().unwrap_or(0.0);
                                            let playing = ev["isPlaying"].as_bool().unwrap_or(true);
                                            let _ = p_c.send_event(UserEvent::ListenTogetherSync { url: u, current_time: ct, is_playing: playing });
                                            let _ = p_c.send_event(UserEvent::SyncUi);
                                        }
                                        "sync" => {
                                            let u = ev["url"].as_str().unwrap_or("").to_string();
                                            let ct = ev["currentTime"].as_f64().unwrap_or(0.0);
                                            let playing = ev["isPlaying"].as_bool().unwrap_or(true);
                                            let _ = p_c.send_event(UserEvent::ListenTogetherSync { url: u, current_time: ct, is_playing: playing });
                                        }
                                        _ => {}
                                    }
                                });
                            }
                        }
                        "listen_respond_request" => {
                            let id = v["id"].as_str().unwrap_or("").to_string();
                            let accept = v["accept"].as_bool().unwrap_or(false);
                            let (code, np) = {
                                let mut ds = discord_state.lock().unwrap();
                                ds.pending_requests.retain(|r| r.id != id);
                                (ds.room_code.clone(), ds.now_playing.clone())
                            };
                            if accept && !code.is_empty() {
                                discord_rpc::publish_room_event(
                                    &code,
                                    json!({
                                        "type": "join_accept",
                                        "id": id,
                                        "url": np.url,
                                        "title": np.title,
                                        "currentTime": np.current_time,
                                        "isPlaying": np.is_playing
                                    }),
                                );
                            }
                        }
                        "listen_leave_room" => {
                            let mut ds = discord_state.lock().unwrap();
                            ds.room_code.clear();
                            ds.room_role.clear();
                            ds.room_status.clear();
                            ds.pending_requests.clear();
                        }
                        "open_sari_tab" => {
                            let mut st = state.lock().unwrap();
                            st.overlay = "none".into();
                            st.menu_open = false;
                            if let Some(existing) = st.tabs.iter().find(|t| t.url == "parrot://sari").map(|t| t.id.clone()) {
                                st.active_tab_id = existing;
                            } else {
                                let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(1);
                                let id = format!("tab-sari-{ts}");
                                st.tabs.push(BrowserTab {
                                    id: id.clone(),
                                    title: "Sari AI".into(),
                                    url: "parrot://sari".into(),
                                    is_incognito: false,
                                    is_desktop: false,
                                    is_loading: false,
                                    is_pinned: false,
                                    is_muted: false,
                                    is_sleeping: false,
                                    is_playing_audio: false,
                                    favicon: String::new(),
                                    group_id: None,
                                });
                                st.active_tab_id = id;
                            }
                        }
                        "sari_send" => {
                            let prompt = v["text"].as_str().unwrap_or("").trim().to_string();
                            let include_page = v["include_page"].as_bool().unwrap_or(false);
                            let voice_mode = v["voice_mode"].as_bool().unwrap_or(false);
                            let study_mode = v["study_mode"].as_bool().unwrap_or(false);
                            let camera_img = v["camera_image"].as_str().map(|s| s.to_string()).filter(|s| !s.is_empty());
                            if !prompt.is_empty() {
                                let (hist_snap, atts_snap, persona, page_ctx) = {
                                    let mut st = state.lock().unwrap();
                                    let att_names: Vec<String> = st.sari_attachments.iter().map(|a| a.name.clone()).collect();
                                    let atts = std::mem::take(&mut st.sari_attachments);
                                    let hist = st.sari_messages.clone();
                                    st.sari_messages.push(sari_ai::SariMessage {
                                        role: "user".into(),
                                        content: prompt.clone(),
                                        attachments: att_names,
                                        generated_files: vec![],
                                        work_steps: vec![],
                                        total_ms: 0,
                                    });
                                    st.sari_loading = true;
                                    st.sari_status = "Analizando tu solicitud...".into();
                                    st.sari_live_steps.clear();
                                    st.sari_eta_secs = 8;
                                    st.sari_work_started_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                                    let pctx = if include_page {
                                        let active = st.tabs.iter().find(|t| t.id == st.active_tab_id);
                                        active.map(|t| format!("Título: {}\nURL: {}", t.title, t.url)).unwrap_or_default()
                                    } else {
                                        String::new()
                                    };
                                    (hist, atts, st.sari_persona.clone(), pctx)
                                };
                                let p = proxy.clone();
                                let p_prog = proxy.clone();
                                let out_dir = paths.downloads_dir.join("Sari");
                                std::thread::spawn(move || {
                                    let res = sari_ai::chat_with_sari(
                                        &hist_snap,
                                        &prompt,
                                        &persona,
                                        &page_ctx,
                                        &atts_snap,
                                        &out_dir,
                                        voice_mode,
                                        study_mode,
                                        camera_img.as_deref(),
                                        |lbl, steps, eta| {
                                            let _ = p_prog.send_event(UserEvent::SariWorkProgress(lbl, steps, eta));
                                        },
                                    );
                                    let pre_tts = if voice_mode {
                                        res.as_ref()
                                            .ok()
                                            .and_then(|r| sari_ai::synthesize_sari_voice_mp3(&r.text, &persona))
                                            .map(|bytes| base64_encode(&bytes))
                                    } else {
                                        None
                                    };
                                    let _ = p.send_event(UserEvent::SariReplyReady(res, pre_tts));
                                });
                            }
                        }
                        "check_updates" => {
                            let proxy_chk = proxy.clone();
                            let _ = proxy_chk.send_event(UserEvent::UpdateCheckStatus("Buscando actualizaciones en GitHub...".into()));
                            std::thread::spawn(move || {
                                match fetch_latest_release_info() {
                                    Ok(Some(info)) => {
                                        let _ = proxy_chk.send_event(UserEvent::UpdateAvailable(info));
                                    }
                                    Ok(None) => {
                                        let _ = proxy_chk.send_event(UserEvent::UpdateCheckStatus(
                                            format!("Parrot está actualizado (v{})", env!("CARGO_PKG_VERSION"))
                                        ));
                                    }
                                    Err(err) => {
                                        let _ = proxy_chk.send_event(UserEvent::UpdateCheckStatus(err));
                                    }
                                }
                            });
                        }
                        "download_update" => {
                            let upd = state.lock().unwrap().available_update.clone();
                            if let Some(u) = upd {
                                spawn_auto_update(u.version, u.download_url, proxy.clone());
                            }
                        }
                        "dismiss_update" => {
                            state.lock().unwrap().available_update = None;
                        }
                        "open_external_app" => {
                            let link = {
                                let mut st = state.lock().unwrap();
                                st.external_app_prompt.take().map(|p| p.deep_link)
                            };
                            if let Some(dl) = link {
                                let _ = open::that(&dl);
                            }
                        }
                        "dismiss_external_app" => {
                            let mut st = state.lock().unwrap();
                            if let Some(p) = st.external_app_prompt.take() {
                                if !st.dismissed_app_hosts.contains(&p.host) {
                                    st.dismissed_app_hosts.push(p.host);
                                }
                            }
                        }
                        "set_remote_config" => {
                            let mut st = state.lock().unwrap();
                            if let Some(en) = v["enabled"].as_bool() {
                                st.persisted.remote_enabled = en;
                            }
                            if let Some(nm) = v["device_name"].as_str() {
                                let clean = nm.trim();
                                if !clean.is_empty() {
                                    st.persisted.remote_device_name = clean.to_string();
                                }
                            }
                            if let Some(acc) = v["account"].as_str() {
                                st.persisted.remote_account = acc.trim().to_string();
                            }
                            if v["regen_pin"].as_bool().unwrap_or(false) {
                                st.persisted.remote_pin = remote::generate_pin();
                            }
                            save_persisted(&paths.state_file, &st.persisted);
                            if let Ok(mut sh) = remote_shared.lock() {
                                sh.enabled = st.persisted.remote_enabled;
                                sh.device_name = st.persisted.remote_device_name.clone();
                                sh.account = st.persisted.remote_account.clone();
                                sh.pin = st.persisted.remote_pin.clone();
                            }
                            st.status_message = Some("Configuración de Control Remoto guardada".into());
                        }
                        "reading_list_add" => {
                            let mut st = state.lock().unwrap();
                            let active = st.tabs.iter().find(|t| t.id == st.active_tab_id).cloned();
                            let url = v["url"].as_str().map(|s| s.to_string()).or_else(|| active.as_ref().map(|t| t.url.clone())).unwrap_or_default();
                            let title = v["title"].as_str().map(|s| s.to_string()).or_else(|| active.as_ref().map(|t| t.title.clone())).unwrap_or_else(|| url.clone());
                            if url.starts_with("http") {
                                if !st.persisted.reading_list.iter().any(|r| r.url == url) {
                                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                                    st.persisted.reading_list.insert(0, ReadingListItem {
                                        id: format!("rl-{now}"),
                                        title,
                                        url,
                                        read: false,
                                        timestamp: now,
                                    });
                                    save_persisted(&paths.state_file, &st.persisted);
                                    st.status_message = Some("Guardado en Lista de lectura".into());
                                } else {
                                    st.status_message = Some("Ya está en tu Lista de lectura".into());
                                }
                            } else {
                                st.status_message = Some("Abre una página web para guardarla en Lista de lectura".into());
                            }
                        }
                        "reading_list_toggle" => {
                            if let Some(id) = v["id"].as_str() {
                                let mut st = state.lock().unwrap();
                                if let Some(item) = st.persisted.reading_list.iter_mut().find(|r| r.id == id) {
                                    item.read = !item.read;
                                    save_persisted(&paths.state_file, &st.persisted);
                                }
                            }
                        }
                        "reading_list_remove" => {
                            if let Some(id) = v["id"].as_str() {
                                let mut st = state.lock().unwrap();
                                st.persisted.reading_list.retain(|r| r.id != id);
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "collection_create" => {
                            let name = v["name"].as_str().unwrap_or("").trim().to_string();
                            if !name.is_empty() {
                                let mut st = state.lock().unwrap();
                                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                                st.persisted.collections.insert(0, CollectionGroup {
                                    id: format!("col-{now}"),
                                    name,
                                    items: vec![],
                                });
                                save_persisted(&paths.state_file, &st.persisted);
                                st.status_message = Some("Colección creada".into());
                            }
                        }
                        "collection_delete" => {
                            if let Some(id) = v["id"].as_str() {
                                let mut st = state.lock().unwrap();
                                st.persisted.collections.retain(|c| c.id != id);
                                save_persisted(&paths.state_file, &st.persisted);
                            }
                        }
                        "collection_add_page" => {
                            if let Some(cid) = v["collection_id"].as_str() {
                                let mut st = state.lock().unwrap();
                                let active = st.tabs.iter().find(|t| t.id == st.active_tab_id).cloned();
                                if let Some(t) = active {
                                    if t.url.starts_with("http") {
                                        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                                        if let Some(col) = st.persisted.collections.iter_mut().find(|c| c.id == cid) {
                                            col.items.insert(0, CollectionItem {
                                                id: format!("ci-{now}"),
                                                kind: "link".into(),
                                                title: t.title,
                                                url: t.url,
                                                note: String::new(),
                                            });
                                            save_persisted(&paths.state_file, &st.persisted);
                                            st.status_message = Some("Página añadida a la colección".into());
                                        }
                                    } else {
                                        st.status_message = Some("Abre una página web primero".into());
                                    }
                                }
                            }
                        }
                        "collection_add_note" => {
                            if let Some(cid) = v["collection_id"].as_str() {
                                let note = v["note"].as_str().unwrap_or("").trim().to_string();
                                if !note.is_empty() {
                                    let mut st = state.lock().unwrap();
                                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                                    if let Some(col) = st.persisted.collections.iter_mut().find(|c| c.id == cid) {
                                        col.items.insert(0, CollectionItem {
                                            id: format!("cn-{now}"),
                                            kind: "note".into(),
                                            title: "Nota".into(),
                                            url: String::new(),
                                            note,
                                        });
                                        save_persisted(&paths.state_file, &st.persisted);
                                        st.status_message = Some("Nota guardada en la colección".into());
                                    }
                                }
                            }
                        }
                        "collection_remove_item" => {
                            if let (Some(cid), Some(iid)) = (v["collection_id"].as_str(), v["item_id"].as_str()) {
                                let mut st = state.lock().unwrap();
                                if let Some(col) = st.persisted.collections.iter_mut().find(|c| c.id == cid) {
                                    col.items.retain(|i| i.id != iid);
                                    save_persisted(&paths.state_file, &st.persisted);
                                }
                            }
                        }
                        "collection_open_all" => {
                            if let Some(cid) = v["collection_id"].as_str() {
                                let links: Vec<(String, String)> = {
                                    let st = state.lock().unwrap();
                                    st.persisted.collections.iter()
                                        .find(|c| c.id == cid)
                                        .map(|c| c.items.iter().filter(|i| i.kind == "link" && i.url.starts_with("http")).map(|i| (i.title.clone(), i.url.clone())).collect())
                                        .unwrap_or_default()
                                };
                                if !links.is_empty() {
                                    let mut created: Vec<(BrowserTab, String, i32)> = Vec::new();
                                    let mut active_last_id = String::new();
                                    {
                                        let mut st = state.lock().unwrap();
                                        let base_ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                                        let zoom = st.persisted.text_zoom;
                                        let total_links = links.len().min(50);
                                        for (idx, (title, url)) in links.into_iter().take(50).enumerate() {
                                            let nid = format!("tab-{}-{}", base_ts, idx);
                                            let is_last = idx + 1 == total_links;
                                            let tab = BrowserTab {
                                                id: nid.clone(),
                                                title,
                                                url: url.clone(),
                                                is_incognito: false,
                                                is_desktop: false,
                                                is_loading: is_last,
                                                is_pinned: false,
                                                is_muted: false,
                                                is_playing_audio: false,
                                                favicon: String::new(),
                                                group_id: None,
                                                is_sleeping: !is_last,
                                            };
                                            let ua = ua_string(&st.persisted.ua_profile, &url, false).to_string();
                                            st.tabs.push(tab.clone());
                                            st.active_tab_id = nid.clone();
                                            if is_last {
                                                active_last_id = nid;
                                                created.push((tab, ua, zoom));
                                            }
                                        }
                                        st.overlay = "none".into();
                                        st.menu_open = false;
                                    }
                                    let _ = active_last_id;
                                    let (_, tr, _) = {
                                        let st = state.lock().unwrap();
                                        layout_bounds(&window, &st)
                                    };
                                    for (tab, ua, zoom) in created {
                                        if let Some(wv) = create_tab_webview(&window, &tab, &ua, &paths, proxy.clone(), tr) {
                                            let _ = wv.zoom(zoom as f64 / 100.0);
                                            tab_webviews.insert(tab.id.clone(), wv);
                                        }
                                    }
                                }
                            }
                        }
                        "set_memory_saver" => {
                            let mut st = state.lock().unwrap();
                            st.persisted.memory_saver_enabled = v["enabled"].as_bool().unwrap_or(true);
                            save_persisted(&paths.state_file, &st.persisted);
                        }
                        "sleep_tab" => {
                            if let Some(id) = v["id"].as_str() {
                                let should_remove = {
                                    let mut st = state.lock().unwrap();
                                    if st.active_tab_id != id {
                                        if let Some(t) = st.tabs.iter_mut().find(|t| t.id == id) {
                                            if !t.is_sleeping && !t.url.starts_with("parrot://") {
                                                t.is_sleeping = true;
                                                st.status_message = Some("Pestaña suspendida para ahorrar RAM".into());
                                                true
                                            } else { false }
                                        } else { false }
                                    } else {
                                        st.status_message = Some("Cambia de pestaña para suspenderla".into());
                                        false
                                    }
                                };
                                if should_remove {
                                    tab_webviews.remove(id);
                                }
                            }
                        }
                        "sleep_inactive_tabs" => {
                            let to_sleep: Vec<String> = {
                                let mut st = state.lock().unwrap();
                                let active_id = st.active_tab_id.clone();
                                let split_id = st.split_tab_id.clone();
                                let bg_audio = st.persisted.background_playback_enabled;
                                let mut ids = Vec::new();
                                for t in st.tabs.iter_mut() {
                                    let keep_audio = t.is_playing_audio && bg_audio;
                                    if t.id != active_id && Some(&t.id) != split_id.as_ref() && !keep_audio && !t.is_sleeping && !t.url.starts_with("parrot://") {
                                        t.is_sleeping = true;
                                        ids.push(t.id.clone());
                                    }
                                }
                                ids
                            };
                            let count = to_sleep.len();
                            for id in to_sleep {
                                tab_webviews.remove(&id);
                                last_tab_keys.remove(&id);
                            }
                            if let Some(active_wv) = tab_webviews.get(&state.lock().unwrap().active_tab_id) {
                                ram_optimizer::set_webview_memory_low(active_wv);
                            }
                            ram_optimizer::set_webview_memory_low(&shell_wv);
                            ram_optimizer::trim_parrot_tree_working_set_async(wv2_browser_pid, 40, true);
                            {
                                let mut st = state.lock().unwrap();
                                st.ram_usage_mb = ram_optimizer::measure_parrot_tree_ram_mb(wv2_browser_pid);
                                st.status_message = Some(if count > 0 {
                                    format!("RAM optimizada ({count} pestañas hibernadas · {:.1} MB activos)", st.ram_usage_mb)
                                } else {
                                    format!("RAM optimizada al mínimo ({:.1} MB activos)", st.ram_usage_mb)
                                });
                            }
                        }
                        "capture_page" => {
                            let (x, y, w, h, dl_dir, state_file) = {
                                let st = state.lock().unwrap();
                                let (_, tr, _) = layout_bounds(&window, &st);
                                let pos = window.inner_position().unwrap_or(PhysicalPosition::new(0, 0));
                                let (rx, ry) = match tr.position {
                                    tao::dpi::Position::Physical(p) => (p.x, p.y),
                                    tao::dpi::Position::Logical(p) => (p.x as i32, p.y as i32),
                                };
                                let (rw, rh) = match tr.size {
                                    tao::dpi::Size::Physical(s) => (s.width as i32, s.height as i32),
                                    tao::dpi::Size::Logical(s) => (s.width as i32, s.height as i32),
                                };
                                (pos.x + rx, pos.y + ry, rw.max(100), rh.max(100), paths.downloads_dir.clone(), paths.state_file.clone())
                            };
                            let st_arc = state.clone();
                            let p_cap = proxy.clone();
                            std::thread::spawn(move || {
                                std::thread::sleep(std::time::Duration::from_millis(180));
                                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                                let fname = format!("Parrot_Captura_{now}.png");
                                let out_path = dl_dir.join(&fname);
                                let out_str = out_path.to_string_lossy().replace('\'', "''");
                                let ps = format!(
                                    "Add-Type -AssemblyName System.Drawing; $b = New-Object System.Drawing.Bitmap({w},{h}); $g = [System.Drawing.Graphics]::FromImage($b); $g.CopyFromScreen({x},{y},0,0,$b.Size); $b.Save('{out_str}', [System.Drawing.Imaging.ImageFormat]::Png); $g.Dispose(); $b.Dispose()"
                                );
                                #[cfg(windows)]
                                use std::os::windows::process::CommandExt;
                                let mut cmd = Command::new("powershell");
                                cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps]);
                                #[cfg(windows)]
                                cmd.creation_flags(0x08000000);
                                if cmd.status().map(|s| s.success()).unwrap_or(false) && out_path.exists() {
                                    let mut st = st_arc.lock().unwrap();
                                    st.persisted.downloads.insert(0, DownloadEntry {
                                        id: format!("dl-cap-{now}"),
                                        file_name: fname.clone(),
                                        url: "parrot://capture".into(),
                                        path: out_path.to_string_lossy().to_string(),
                                        timestamp: now,
                                        removed: false,
                                    });
                                    save_persisted(&state_file, &st.persisted);
                                    let _ = p_cap.send_event(UserEvent::Toast(format!("Captura guardada: {fname}")));
                                } else {
                                    let _ = p_cap.send_event(UserEvent::Toast("No se pudo capturar la página".into()));
                                }
                            });
                        }
                        _ => {}
                    }
                    let _ = proxy.send_event(UserEvent::SyncUi);
                }
            },
            _ => {}
        }
    });
}

fn is_direct_download_url(url: &str) -> bool {
    let lower = url.trim().to_lowercase();
    let without_query = lower.split('?').next().unwrap_or(&lower).split('#').next().unwrap_or(&lower);
    let file_exts = [
        ".apk", ".xapk", ".exe", ".msi", ".zip", ".rar", ".7z", ".tar", ".gz",
        ".tgz", ".bz2", ".xz", ".iso", ".dmg", ".pkg", ".deb", ".rpm", ".bin",
        ".crx", ".xpi",
    ];
    if file_exts.iter().any(|ext| without_query.ends_with(ext)) {
        return true;
    }
    lower.contains("/releases/download/")
        || lower.contains("objects.githubusercontent.com")
        || lower.contains("codeload.github.com")
        || lower.contains("googlevideo.com/videoplayback")
        || lower.contains("download=1")
        || lower.contains("response-content-disposition=attachment")
        || lower.contains("export=download")
}

fn unique_download_path(dir: &std::path::Path, raw_name: &str) -> (String, PathBuf) {
    let sanitized: String = raw_name
        .trim()
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            other => other,
        })
        .collect();
    let base = sanitized.trim_matches('.').trim().to_string();
    let base = if base.is_empty() { "archivo".to_string() } else { base };
    let first = dir.join(&base);
    if !first.exists() {
        return (base, first);
    }
    let p = std::path::Path::new(&base);
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| base.clone());
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    for i in 1..1000 {
        let cand_name = format!("{stem} ({i}){ext}");
        let cand_path = dir.join(&cand_name);
        if !cand_path.exists() {
            return (cand_name, cand_path);
        }
    }
    (base, first)
}

fn build_remote_notch_js(ev: &remote::RemoteNotchEvent) -> String {
    let payload = serde_json::to_string(ev).unwrap_or_else(|_| "{}".to_string());
    format!(
        r#"(function(){{
  try {{
    var ev = {payload};
    if (!document.documentElement) return;
    var NS = 'http://www.w3.org/2000/svg';
    function el(tag, cls, txt) {{
      var n = document.createElement(tag);
      if (cls) n.className = cls;
      if (txt !== undefined) n.textContent = txt;
      return n;
    }}
    function svgEl(tag, attrs) {{
      var n = document.createElementNS(NS, tag);
      for (var k in attrs) n.setAttribute(k, attrs[k]);
      return n;
    }}
    function buildIcon(kind) {{
      var s = svgEl('svg', {{ viewBox: '0 0 24 24' }});
      if (kind === 'play') {{
        s.appendChild(svgEl('polygon', {{ points: '6 4 20 12 6 20 6 4', fill: 'currentColor', stroke: 'none' }}));
      }} else if (kind === 'pause') {{
        s.appendChild(svgEl('rect', {{ x: '6', y: '4', width: '4', height: '16', rx: '1', fill: 'currentColor', stroke: 'none' }}));
        s.appendChild(svgEl('rect', {{ x: '14', y: '4', width: '4', height: '16', rx: '1', fill: 'currentColor', stroke: 'none' }}));
      }} else if (kind === 'next') {{
        s.appendChild(svgEl('polygon', {{ points: '5 4 15 12 5 20 5 4', fill: 'currentColor', stroke: 'none' }}));
        s.appendChild(svgEl('line', {{ x1: '19', y1: '5', x2: '19', y2: '19' }}));
      }} else if (kind === 'prev') {{
        s.appendChild(svgEl('polygon', {{ points: '19 20 9 12 19 4 19 20', fill: 'currentColor', stroke: 'none' }}));
        s.appendChild(svgEl('line', {{ x1: '5', y1: '19', x2: '5', y2: '5' }}));
      }} else if (kind === 'search') {{
        s.appendChild(svgEl('circle', {{ cx: '11', cy: '11', r: '7' }}));
        s.appendChild(svgEl('line', {{ x1: '21', y1: '21', x2: '16.65', y2: '16.65' }}));
      }} else if (kind === 'mouse' || kind === 'click' || kind === 'scroll') {{
        s.appendChild(svgEl('rect', {{ x: '6', y: '3', width: '12', height: '18', rx: '6' }}));
        s.appendChild(svgEl('line', {{ x1: '12', y1: '7', x2: '12', y2: '11' }}));
      }} else if (kind === 'key' || kind === 'enter') {{
        s.appendChild(svgEl('rect', {{ x: '3', y: '5', width: '18', height: '14', rx: '2' }}));
        s.appendChild(svgEl('line', {{ x1: '7', y1: '10', x2: '7.01', y2: '10' }}));
        s.appendChild(svgEl('line', {{ x1: '11', y1: '10', x2: '11.01', y2: '10' }}));
        s.appendChild(svgEl('line', {{ x1: '15', y1: '10', x2: '15.01', y2: '10' }}));
        s.appendChild(svgEl('line', {{ x1: '8', y1: '14', x2: '16', y2: '14' }}));
      }} else if (kind === 'volume' || kind === 'mute') {{
        s.appendChild(svgEl('polygon', {{ points: '11 5 6 9 2 9 2 15 6 15 11 19 11 5' }}));
        s.appendChild(svgEl('path', {{ d: 'M15.54 8.46a5 5 0 0 1 0 7.07' }}));
      }} else if (kind === 'seek') {{
        s.appendChild(svgEl('circle', {{ cx: '12', cy: '12', r: '9' }}));
        s.appendChild(svgEl('polyline', {{ points: '12 7 12 12 15 15' }}));
      }} else if (kind === 'back') {{
        s.appendChild(svgEl('line', {{ x1: '19', y1: '12', x2: '5', y2: '12' }}));
        s.appendChild(svgEl('polyline', {{ points: '12 19 5 12 12 5' }}));
      }} else {{
        s.appendChild(svgEl('path', {{ d: 'M2 16.1A5 5 0 0 1 5.9 20M2 12.05A9 9 0 0 1 9.95 20M2 8V6a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-6' }}));
        s.appendChild(svgEl('line', {{ x1: '2', y1: '20', x2: '2.01', y2: '20' }}));
      }}
      return s;
    }}
    function setAvatar(box, color, avatarUrl, initial) {{
      box.style.background = color;
      var key = (avatarUrl || '') + '|' + initial;
      if (box.dataset.av === key) return;
      box.dataset.av = key;
      while (box.firstChild) box.removeChild(box.firstChild);
      if (avatarUrl && (avatarUrl.indexOf('data:image') === 0 || avatarUrl.indexOf('http') === 0)) {{
        var im = document.createElement('img');
        im.src = avatarUrl;
        im.alt = '';
        im.onerror = function() {{
          while (box.firstChild) box.removeChild(box.firstChild);
          box.textContent = initial;
        }};
        box.appendChild(im);
      }} else {{
        box.textContent = initial;
      }}
    }}

    var host = document.getElementById('__parrot_remote_notch_host');
    var isNew = false;
    if (!host) {{
      isNew = true;
      host = document.createElement('div');
      host.id = '__parrot_remote_notch_host';
      host.style.cssText = 'position:fixed;top:10px;left:50%;transform:translate3d(-50%,0,0);z-index:2147483647;pointer-events:none;contain:layout style;';
      document.documentElement.appendChild(host);
      var sr = host.attachShadow({{ mode: 'open' }});
      var st = document.createElement('style');
      st.textContent =
        ':host{{all:initial;font-family:"Segoe UI Variable","Segoe UI",system-ui,sans-serif;}}' +
        '.wrap{{pointer-events:auto;background:#17191D;color:#F1F3F5;border-radius:22px;box-shadow:0 12px 32px rgba(0,0,0,0.44);overflow:hidden;width:430px;max-width:calc(100vw - 24px);will-change:transform,opacity;transform:translate3d(0,-14px,0) scale(0.96);opacity:0;transition:transform 210ms cubic-bezier(0.22,1,0.36,1),opacity 180ms ease-out;}}' +
        '.wrap.show{{opacity:1;transform:translate3d(0,0,0) scale(1);}}' +
        '.wrap.compact{{width:auto;max-width:340px;border-radius:999px;cursor:pointer;}}' +
        '.compact-row{{display:none;align-items:center;gap:8px;padding:6px 13px 6px 8px;}}' +
        '.wrap.compact .compact-row{{display:flex;}}' +
        '.wrap.compact .full-body{{display:none;}}' +
        '.full-body{{padding:13px 15px 12px;display:flex;flex-direction:column;gap:10px;}}' +
        '.head{{display:flex;align-items:center;gap:11px;}}' +
        '.av-wrap{{position:relative;flex:0 0 auto;}}' +
        '.av{{width:40px;height:40px;border-radius:50%;overflow:hidden;display:flex;align-items:center;justify-content:center;font-weight:700;font-size:16px;color:#fff;background:#3A6B88;}}' +
        '.av.sm{{width:22px;height:22px;font-size:11px;}}' +
        '.av img{{width:100%;height:100%;object-fit:cover;display:block;}}' +
        '.dot{{position:absolute;right:-1px;bottom:-1px;width:11px;height:11px;border-radius:50%;background:#34A853;box-shadow:0 0 0 2.5px #17191D;}}' +
        '.dot.off{{background:#9AA0A6;}}' +
        '.meta{{flex:1;min-width:0;}}' +
        '.name-row{{display:flex;align-items:center;gap:6px;}}' +
        '.pname{{font-size:14px;font-weight:650;color:#F8FAFC;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;}}' +
        '.pill-live{{font-size:10px;font-weight:650;padding:2px 7px;border-radius:999px;background:rgba(52,168,83,0.18);color:#6EE7A0;flex:0 0 auto;}}' +
        '.pill-live.off{{background:rgba(154,160,166,0.2);color:#CBD5E1;}}' +
        '.sub{{font-size:11.5px;color:#A1A8B3;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;margin-top:2px;}}' +
        '.act-ico{{width:34px;height:34px;border-radius:12px;background:rgba(116,185,255,0.15);color:#8CC8FF;display:flex;align-items:center;justify-content:center;flex:0 0 auto;}}' +
        '.act-ico svg{{width:18px;height:18px;stroke:currentColor;fill:none;stroke-width:2;stroke-linecap:round;stroke-linejoin:round;}}' +
        '.card{{background:#21242A;border-radius:14px;padding:9px 11px;display:flex;flex-direction:column;gap:3px;}}' +
        '.what{{font-size:13px;font-weight:620;color:#F1F5F9;line-height:1.3;}}' +
        '.detail{{font-size:12px;color:#C7D0DC;line-height:1.35;word-break:break-word;}}' +
        '.why{{font-size:11px;color:#9099A6;line-height:1.3;margin-top:2px;}}' +
        '.net{{display:flex;flex-wrap:wrap;gap:6px;}}' +
        '.chip{{font-size:10.5px;color:#B8C2CE;background:#23272E;padding:4px 8px;border-radius:999px;display:inline-flex;align-items:center;gap:5px;}}' +
        '.chip b{{color:#E2E8F0;font-weight:600;}}' +
        '.c-text{{font-size:12px;font-weight:600;color:#F1F5F9;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;}}' +
        '.c-ip{{font-size:10.5px;color:#9AA3B0;white-space:nowrap;}}' +
        '.close-x{{background:#262A32;color:#CBD5E1;border:none;border-radius:50%;width:24px;height:24px;display:flex;align-items:center;justify-content:center;cursor:pointer;font-size:13px;flex:0 0 auto;}}' +
        '.close-x:hover{{background:#323741;}}';
      sr.appendChild(st);

      var wrap = el('div', 'wrap'); wrap.id = 'w';
      var cRow = el('div', 'compact-row'); cRow.id = 'cRow';
      var cAv = el('div', 'av sm'); cAv.id = 'cAv';
      var cTxt = el('span', 'c-text'); cTxt.id = 'cTxt';
      var cIp = el('span', 'c-ip'); cIp.id = 'cIp';
      cRow.appendChild(cAv); cRow.appendChild(cTxt); cRow.appendChild(cIp);

      var fBody = el('div', 'full-body');
      var head = el('div', 'head');
      var avWrap = el('div', 'av-wrap');
      var fAv = el('div', 'av'); fAv.id = 'fAv';
      var fDot = el('div', 'dot'); fDot.id = 'fDot';
      avWrap.appendChild(fAv); avWrap.appendChild(fDot);

      var meta = el('div', 'meta');
      var nameRow = el('div', 'name-row');
      var fName = el('span', 'pname'); fName.id = 'fName';
      var fLive = el('span', 'pill-live'); fLive.id = 'fLive';
      nameRow.appendChild(fName); nameRow.appendChild(fLive);
      var fSub = el('div', 'sub'); fSub.id = 'fSub';
      meta.appendChild(nameRow); meta.appendChild(fSub);

      var fIco = el('div', 'act-ico'); fIco.id = 'fIco';
      var cBtn = el('button', 'close-x', '×'); cBtn.id = 'cBtn'; cBtn.title = 'Ocultar';
      head.appendChild(avWrap); head.appendChild(meta); head.appendChild(fIco); head.appendChild(cBtn);

      var card = el('div', 'card');
      var fWhat = el('div', 'what'); fWhat.id = 'fWhat';
      var fDet = el('div', 'detail'); fDet.id = 'fDet';
      var fWhy = el('div', 'why'); fWhy.id = 'fWhy';
      card.appendChild(fWhat); card.appendChild(fDet); card.appendChild(fWhy);

      var net = el('div', 'net');
      function makeChip(lbl, id) {{
        var ch = el('span', 'chip');
        ch.appendChild(el('b', '', lbl));
        var v = el('span', ''); v.id = id;
        ch.appendChild(v);
        return ch;
      }}
      net.appendChild(makeChip('Red:', 'nTr'));
      net.appendChild(makeChip('IP origen:', 'nCip'));
      net.appendChild(makeChip('PC:', 'nSip'));
      net.appendChild(makeChip('Acceso:', 'nAuth'));

      fBody.appendChild(head); fBody.appendChild(card); fBody.appendChild(net);
      wrap.appendChild(cRow); wrap.appendChild(fBody);
      sr.appendChild(wrap);
    }}

    var sr = host.shadowRoot;
    var w = sr.getElementById('w');
    if (!w) return;

    var c = ev.client || {{}};
    var pname = c.profile_name || 'Parrot Android';
    var acc = c.account || '';
    var dev = c.device_name || 'Android';
    var color = c.avatar_color || '#3A6B88';
    var init = (pname.trim().charAt(0) || 'P').toUpperCase();
    var fromLine = acc ? (acc + ' · ' + dev) : ('Desde ' + dev + ' · Parrot Android');

    setAvatar(sr.getElementById('cAv'), color, c.avatar || '', init);
    setAvatar(sr.getElementById('fAv'), color, c.avatar || '', init);
    sr.getElementById('cTxt').textContent = pname + ' · ' + (ev.action_title || 'Control activo');
    sr.getElementById('cIp').textContent = c.client_ip || 'LAN';
    sr.getElementById('fName').textContent = pname;
    sr.getElementById('fSub').textContent = fromLine;
    var fDot = sr.getElementById('fDot'), fLive = sr.getElementById('fLive');
    fDot.className = ev.connected ? 'dot' : 'dot off';
    fLive.className = ev.connected ? 'pill-live' : 'pill-live off';
    fLive.textContent = ev.connected ? 'En vivo' : 'Desconectado';

    var fIco = sr.getElementById('fIco');
    while (fIco.firstChild) fIco.removeChild(fIco.firstChild);
    fIco.appendChild(buildIcon(ev.action_kind || 'connected'));

    sr.getElementById('fWhat').textContent = ev.action_title || '';
    sr.getElementById('fDet').textContent = ev.action_detail || '';
    sr.getElementById('fWhy').textContent = 'Por qué: ' + (ev.reason || '');
    sr.getElementById('nTr').textContent = c.transport || 'Red local Wi-Fi';
    sr.getElementById('nCip').textContent = c.client_ip || 'LAN';
    sr.getElementById('nSip').textContent = (c.server_ip || '127.0.0.1') + ':' + (c.server_port || 47821);
    sr.getElementById('nAuth').textContent = c.auth_mode || 'Autorizado';

    clearTimeout(window.__parrotNotchT1);
    clearTimeout(window.__parrotNotchT2);
    w.classList.remove('compact');
    if (isNew) {{
      requestAnimationFrame(function(){{ w.classList.add('show'); }});
    }} else {{
      w.classList.add('show');
    }}

    var cBtn = sr.getElementById('cBtn');
    if (cBtn) cBtn.onclick = function(e){{
      e.stopPropagation();
      if (ev.connected) {{ w.classList.add('compact'); }}
      else {{ w.classList.remove('show'); setTimeout(function(){{ if (host.parentNode) host.remove(); }}, 220); }}
    }};
    w.onclick = function(){{
      if (w.classList.contains('compact')) {{
        w.classList.remove('compact');
        clearTimeout(window.__parrotNotchT1);
        window.__parrotNotchT1 = setTimeout(function(){{ w.classList.add('compact'); }}, 5500);
      }}
    }};

    if (ev.connected) {{
      window.__parrotNotchT1 = setTimeout(function(){{ w.classList.add('compact'); }}, 4800);
    }} else {{
      window.__parrotNotchT2 = setTimeout(function(){{
        w.classList.remove('show');
        setTimeout(function(){{ if (host.parentNode) host.remove(); }}, 220);
      }}, 2600);
    }}
  }} catch(e){{}}
}})();"#,
        payload = payload
    )
}

static BG_MEDIA_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

fn copy_dir_recursive(src: &std::path::Path, dst: &std::path::Path) {
    if fs::create_dir_all(dst).is_err() {
        return;
    }
    if let Ok(entries) = fs::read_dir(src) {
        for entry in entries.flatten() {
            let sp = entry.path();
            let dp = dst.join(entry.file_name());
            if sp.is_dir() {
                copy_dir_recursive(&sp, &dp);
            } else if !dp.exists() {
                let _ = fs::copy(&sp, &dp);
            }
        }
    }
}

/// Ensures ALL versions of Parrot Desktop share ONE permanent, update-proof WebView2 profile folder
/// (%LOCALAPPDATA%\parrot\ParrotBrowser\data\WebView2Profile) so Google logins, cookies, and sessions
/// are NEVER lost on updates. On first run, automatically migrates any existing legacy session from
/// `Parrot.exe.WebView2` or `parrot_desktop.exe.WebView2`!
fn decode_simple_b64(input: &str) -> Option<Vec<u8>> {
    let clean = input.split(',').last().unwrap_or(input).trim();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in clean.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn execute_sari_desktop_action(act: sari_ai::SariAction, proxy: &EventLoopProxy<UserEvent>) {
    let p = proxy.clone();
    std::thread::spawn(move || {
        if act.delay_minutes > 0 {
            std::thread::sleep(std::time::Duration::from_secs(act.delay_minutes.min(1440) * 60));
        }
        let app_low = act.app.to_lowercase();
        let target_url = match act.action.as_str() {
            "open_url" => act.url.clone(),
            "send_message" | "schedule_message" => {
                let enc_msg = sari_ai::url_encode_component(&act.message);
                let digits: String = act.target.chars().filter(|c| c.is_ascii_digit()).collect();
                if app_low.contains("whatsapp") {
                    if !digits.is_empty() { format!("https://wa.me/{digits}?text={enc_msg}") } else { format!("https://web.whatsapp.com/send?text={enc_msg}") }
                } else if app_low.contains("telegram") {
                    format!("https://t.me/share/url?url=&text={enc_msg}")
                } else if app_low.contains("instagram") {
                    "https://www.instagram.com/direct/inbox/".to_string()
                } else if app_low.contains("messenger") || app_low.contains("facebook") {
                    "https://www.messenger.com/".to_string()
                } else {
                    format!("mailto:?body={enc_msg}")
                }
            }
            "open_app" => {
                let direct = match app_low.as_str() {
                    a if a.contains("whatsapp") => Some("whatsapp:"),
                    a if a.contains("telegram") => Some("tg:"),
                    a if a.contains("spotify") => Some("spotify:"),
                    a if a.contains("calc") => Some("calc.exe"),
                    a if a.contains("bloc") || a.contains("notepad") => Some("notepad.exe"),
                    a if a.contains("paint") => Some("mspaint.exe"),
                    a if a.contains("archivo") || a.contains("explorador") => Some("explorer.exe"),
                    _ => None,
                };
                if let Some(cmd) = direct {
                    let _ = open::that(cmd);
                    return;
                }
                if app_low.contains("instagram") { "https://www.instagram.com".to_string() }
                else if app_low.contains("facebook") { "https://www.facebook.com".to_string() }
                else if app_low.contains("youtube") { "https://www.youtube.com".to_string() }
                else if app_low.contains("tiktok") { "https://www.tiktok.com".to_string() }
                else { act.url.clone() }
            }
            _ => String::new(),
        };
        if !target_url.is_empty() {
            let _ = p.send_event(UserEvent::ExternalOpenUrl(target_url));
        }
    });
}

fn setup_persistent_webview2_profile(paths: &AppPaths) {
    let data_root = paths
        .state_file
        .parent()
        .unwrap_or(std::path::Path::new("."))
        .to_path_buf();
    let wv2_dir = data_root.join("WebView2Profile");
    let _ = fs::create_dir_all(&wv2_dir);

    let target_default = wv2_dir.join("EBWebView").join("Default");
    if !target_default.exists() {
        let mut legacy_candidates: Vec<PathBuf> = Vec::new();
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            let prog_parrot = PathBuf::from(&local_app).join("Programs").join("Parrot");
            // Priority 1: Old Inno Setup executable (Parrot.exe) — contains original Google sessions!
            legacy_candidates.push(prog_parrot.join("Parrot.exe.WebView2").join("EBWebView"));
            // Priority 2: Previous custom installer executable (parrot_desktop.exe)
            legacy_candidates.push(prog_parrot.join("parrot_desktop.exe.WebView2").join("EBWebView"));
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                legacy_candidates.push(dir.join("Parrot.exe.WebView2").join("EBWebView"));
                legacy_candidates.push(dir.join("parrot_desktop.exe.WebView2").join("EBWebView"));
            }
        }
        for cand in legacy_candidates {
            if cand.join("Default").exists() {
                copy_dir_recursive(&cand, &wv2_dir.join("EBWebView"));
                break;
            }
        }
    }

    // Automatic state.json safety backup & recovery
    let backup_file = data_root.join("state.backup.json");
    if paths.state_file.exists() {
        let _ = fs::copy(&paths.state_file, &backup_file);
    } else if backup_file.exists() {
        let _ = fs::copy(&backup_file, &paths.state_file);
    }

    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &wv2_dir);
    std::env::set_var(
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        ram_optimizer::PARROT_WV2_BROWSER_ARGS,
    );
}

fn ensure_bg_media_server(data_dir: PathBuf) -> u16 {
    let existing = BG_MEDIA_PORT.load(std::sync::atomic::Ordering::Relaxed);
    if existing != 0 {
        return existing;
    }
    let listener = match std::net::TcpListener::bind("127.0.0.1:0") {
        Ok(l) => l,
        Err(_) => return 0,
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    BG_MEDIA_PORT.store(port, std::sync::atomic::Ordering::Relaxed);
    std::thread::spawn(move || {
        use std::io::{Read, Seek, SeekFrom, Write};
        for stream in listener.incoming().flatten() {
            let dir = data_dir.clone();
            std::thread::spawn(move || {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
                let mut buf = [0u8; 4096];
                let n = match stream.read(&mut buf) {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                if path.starts_with("/yt-thumb?vid=") {
                    let vid = path.trim_start_matches("/yt-thumb?vid=").split('&').next().unwrap_or("");
                    if !vid.is_empty() && vid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
                        let url = format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg");
                        if let Ok(resp) = ureq::get(&url).call() {
                            let mut bytes = Vec::new();
                            if resp.into_reader().read_to_end(&mut bytes).is_ok() && !bytes.is_empty() {
                                let hdr = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: public, max-age=3600\r\nConnection: close\r\n\r\n",
                                    bytes.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes());
                                let _ = stream.write_all(&bytes);
                                return;
                            }
                        }
                    }
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n");
                    return;
                }
                if !path.starts_with("/bg") {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
                    return;
                }
                let media_file = fs::read_dir(&dir).ok().and_then(|rd| {
                    rd.flatten().map(|e| e.path()).find(|p| {
                        p.file_name().and_then(|n| n.to_str()).map(|s| s.starts_with("home_bg_media.")).unwrap_or(false)
                    })
                });
                let Some(file_path) = media_file else {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n");
                    return;
                };
                let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
                let mime = match ext.as_str() {
                    "mp4" => "video/mp4",
                    "webm" => "video/webm",
                    "mov" => "video/quicktime",
                    "mkv" => "video/x-matroska",
                    "gif" => "image/gif",
                    "webp" => "image/webp",
                    "jpg" | "jpeg" => "image/jpeg",
                    _ => "image/png",
                };
                let Ok(mut f) = fs::File::open(&file_path) else { return; };
                let total = f.metadata().map(|m| m.len()).unwrap_or(0);
                if total == 0 { return; }
                let range_hdr = req.lines().find(|l| l.to_ascii_lowercase().starts_with("range: bytes="));
                if let Some(rh) = range_hdr {
                    let spec = rh.split('=').nth(1).unwrap_or("").trim();
                    let mut parts = spec.split('-');
                    let start: u64 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
                    let end_req: u64 = parts.next().and_then(|s| if s.is_empty() { None } else { s.parse().ok() }).unwrap_or(total - 1);
                    let end = end_req.min(total - 1).min(start.saturating_add(4 * 1024 * 1024 - 1));
                    if start >= total {
                        let _ = stream.write_all(b"HTTP/1.1 416 Range Not Satisfiable\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let len = end - start + 1;
                    let hdr = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {len}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
                    );
                    if stream.write_all(hdr.as_bytes()).is_err() { return; }
                    if f.seek(SeekFrom::Start(start)).is_err() { return; }
                    let mut rem = len;
                    let mut chunk = [0u8; 65536];
                    while rem > 0 {
                        let to_read = (rem as usize).min(chunk.len());
                        match f.read(&mut chunk[..to_read]) {
                            Ok(0) | Err(_) => break,
                            Ok(r) => {
                                if stream.write_all(&chunk[..r]).is_err() { break; }
                                rem -= r as u64;
                            }
                        }
                    }
                } else {
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n"
                    );
                    if stream.write_all(hdr.as_bytes()).is_err() { return; }
                    let _ = std::io::copy(&mut f, &mut stream);
                }
            });
        }
    });
    port
}
