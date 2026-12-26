use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabGroup {
    pub id: String,
    pub name: String,
    pub color: String,
    pub collapsed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserTab {
    pub id: String,
    pub title: String,
    pub url: String,
    pub is_incognito: bool,
    pub is_desktop: bool,
    pub is_loading: bool,
    #[serde(default)]
    pub is_pinned: bool,
    #[serde(default)]
    pub is_muted: bool,
    #[serde(default)]
    pub is_playing_audio: bool,
    #[serde(default)]
    pub favicon: String,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub is_sleeping: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadingListItem {
    pub id: String,
    pub title: String,
    pub url: String,
    pub read: bool,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionItem {
    pub id: String,
    pub kind: String, // "link" | "note"
    pub title: String,
    pub url: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionGroup {
    pub id: String,
    pub name: String,
    pub items: Vec<CollectionItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteSearchItem {
    pub video_id: String,
    pub title: String,
    pub channel: String,
    pub duration: String,
    pub thumbnail: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookmarkItem {
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub favicon: String,
    #[serde(default)]
    pub folder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryItem {
    pub title: String,
    pub url: String,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedCredential {
    pub id: String,
    pub site: String,
    pub username: String,
    pub password: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadEntry {
    pub id: String,
    pub file_name: String,
    pub url: String,
    pub path: String,
    pub timestamp: u64,
    #[serde(default)]
    pub removed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub manifest_version: u32,
    pub enabled: bool,
    pub permissions: Vec<String>,
    pub content_script_count: usize,
    pub popup_path: Option<String>,
    pub root_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppUpdateInfo {
    pub version: String,
    pub notes: String,
    pub download_url: String,
}

fn default_true() -> bool { true }
fn default_false() -> bool { false }
fn default_startup() -> String { "new_tab".to_string() }
fn default_home_style() -> String { "chrome".to_string() }
fn default_profile_id() -> String { "default".to_string() }
fn default_profiles() -> Vec<UserProfile> {
    vec![UserProfile {
        id: "default".to_string(),
        name: "Principal".to_string(),
        email: String::new(),
        provider: "local".to_string(),
        avatar_color: "#3A6B88".to_string(),
        sync_enabled: false,
        last_synced: 0,
        source_browser: String::new(),
        sub_profiles: Vec::new(),
        active_sub_profile_id: "all".to_string(),
    }]
}

fn default_sub_all() -> String { "all".to_string() }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserSubProfile {
    pub id: String,
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub bookmarks: Vec<BookmarkItem>,
    #[serde(default)]
    pub credentials: Vec<SavedCredential>,
    #[serde(default)]
    pub history: Vec<HistoryItem>,
    #[serde(default)]
    pub search_engine: String,
    #[serde(default)]
    pub cookies_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: String,
    pub name: String,
    pub email: String,
    pub provider: String, // "google" | "microsoft" | "local"
    pub avatar_color: String,
    pub sync_enabled: bool,
    pub last_synced: u64,
    #[serde(default)]
    pub source_browser: String,
    #[serde(default)]
    pub sub_profiles: Vec<BrowserSubProfile>,
    #[serde(default = "default_sub_all")]
    pub active_sub_profile_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingCredentialPrompt {
    pub site: String,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalAppPrompt {
    pub app_name: String,
    pub deep_link: String,
    pub host: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedState {
    pub theme_mode: String,
    pub search_engine: String,
    pub ua_profile: String,
    pub adblock_enabled: bool,
    pub youtube_hw_accel: bool,
    pub background_playback_enabled: bool,
    pub developer_mode: bool,
    pub show_default_ext_icon: bool,
    #[serde(default = "default_true")]
    pub show_media_dock: bool,
    #[serde(default = "default_true")]
    pub show_downloads_btn: bool,
    #[serde(default = "default_false")]
    pub show_bookmarks_bar: bool,
    #[serde(default = "default_false")]
    pub vertical_tabs: bool,
    #[serde(default = "default_startup")]
    pub startup_mode: String, // "new_tab" | "continue"
    #[serde(default = "default_home_style")]
    pub home_style: String, // "chrome" | "edge"
    #[serde(default)]
    pub saved_session_urls: Vec<String>,
    #[serde(default)]
    pub tab_groups: Vec<TabGroup>,
    pub text_zoom: i32,
    pub block_third_party_cookies: bool,
    pub do_not_track: bool,
    pub rewards_auto_enabled: bool,
    pub rewards_daily_notif_enabled: bool,
    pub rewards_mobile_searches: i32,
    pub rewards_desktop_searches: i32,
    pub rewards_delay_seconds: i32,
    pub default_browser_prompt_dismissed: bool,
    #[serde(default = "default_profiles")]
    pub profiles: Vec<UserProfile>,
    #[serde(default = "default_profile_id")]
    pub active_profile_id: String,
    #[serde(default = "default_true")]
    pub auto_detect_accounts: bool,
    #[serde(default = "default_true")]
    pub autofill_enabled: bool,
    #[serde(default = "default_true")]
    pub offer_save_passwords: bool,
    #[serde(default = "default_true")]
    pub memory_saver_enabled: bool,
    #[serde(default = "default_true")]
    pub remote_enabled: bool,
    #[serde(default)]
    pub remote_device_name: String,
    #[serde(default)]
    pub remote_account: String,
    #[serde(default)]
    pub remote_pin: String,
    #[serde(default)]
    pub remote_device_id: String,
    #[serde(default)]
    pub reading_list: Vec<ReadingListItem>,
    #[serde(default)]
    pub collections: Vec<CollectionGroup>,
    #[serde(default = "default_ab_mode")]
    pub ab_mode: u8, // 1=Híbrido Red+16x, 2=Innertube JSON, 3=Cirujano DOM, 4=Reproductor Fantasma, 5=Fortaleza Total
    #[serde(default = "default_true")]
    pub ab_engine_network: bool,
    #[serde(default = "default_true")]
    pub ab_engine_yt_skip: bool,
    #[serde(default = "default_true")]
    pub ab_engine_dom: bool,
    #[serde(default = "default_true")]
    pub ab_engine_player_strip: bool,
    #[serde(default = "default_true")]
    pub ab_engine_popups: bool,
    #[serde(default)]
    pub ab_whitelist: Vec<String>,
    #[serde(default)]
    pub ab_blocked_count: u64,
    #[serde(default = "default_home_theme")]
    pub home_theme_id: String,
    #[serde(default = "default_home_bg_mode")]
    pub home_bg_mode: String,
    #[serde(default)]
    pub home_bg_image: String,
    #[serde(default)]
    pub home_bg_media_url: String,
    #[serde(default)]
    pub home_bg_media_type: String,
    #[serde(default = "default_true")]
    pub home_bg_muted: bool,
    #[serde(default)]
    pub theme_frame_color: String,
    #[serde(default)]
    pub theme_toolbar_color: String,
    #[serde(default)]
    pub theme_tab_text_color: String,
    #[serde(default)]
    pub theme_accent_color: String,
    #[serde(default)]
    pub pinned_sites: Vec<BookmarkItem>,
    pub bookmarks: Vec<BookmarkItem>,
    #[serde(default)]
    pub bookmark_folders: Vec<String>,
    pub history: Vec<HistoryItem>,
    pub credentials: Vec<SavedCredential>,
    pub downloads: Vec<DownloadEntry>,
}

fn default_ab_mode() -> u8 {
    1
}

fn default_home_theme() -> String {
    "default".to_string()
}

fn default_home_bg_mode() -> String {
    "aurora".to_string()
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            theme_mode: "system".to_string(),
            search_engine: "google".to_string(),
            ua_profile: "chrome_desktop".to_string(),
            adblock_enabled: true,
            youtube_hw_accel: true,
            background_playback_enabled: true,
            developer_mode: false,
            show_default_ext_icon: true,
            show_media_dock: true,
            show_downloads_btn: true,
            show_bookmarks_bar: false,
            vertical_tabs: false,
            startup_mode: "new_tab".to_string(),
            home_style: "chrome".to_string(),
            saved_session_urls: vec![],
            tab_groups: vec![],
            text_zoom: 100,
            block_third_party_cookies: false,
            do_not_track: true,
            rewards_auto_enabled: false,
            rewards_daily_notif_enabled: true,
            rewards_mobile_searches: 20,
            rewards_desktop_searches: 10,
            rewards_delay_seconds: 8,
            default_browser_prompt_dismissed: false,
            profiles: default_profiles(),
            active_profile_id: default_profile_id(),
            auto_detect_accounts: true,
            autofill_enabled: true,
            offer_save_passwords: true,
            memory_saver_enabled: true,
            remote_enabled: true,
            remote_device_name: String::new(),
            remote_account: String::new(),
            remote_pin: String::new(),
            remote_device_id: String::new(),
            reading_list: vec![],
            collections: vec![],
            ab_mode: 1,
            ab_engine_network: true,
            ab_engine_yt_skip: true,
            ab_engine_dom: true,
            ab_engine_player_strip: true,
            ab_engine_popups: true,
            ab_whitelist: vec![],
            ab_blocked_count: 0,
            home_theme_id: "default".to_string(),
            home_bg_mode: "aurora".to_string(),
            home_bg_image: String::new(),
            home_bg_media_url: String::new(),
            home_bg_media_type: String::new(),
            home_bg_muted: true,
            theme_frame_color: String::new(),
            theme_toolbar_color: String::new(),
            theme_tab_text_color: String::new(),
            theme_accent_color: String::new(),
            pinned_sites: vec![
                BookmarkItem { title: "YouTube".into(), url: "https://www.youtube.com".into(), favicon: "https://www.google.com/s2/favicons?domain=www.youtube.com&sz=64".into(), folder: String::new() },
                BookmarkItem { title: "Google".into(), url: "https://www.google.com".into(), favicon: "https://www.google.com/s2/favicons?domain=www.google.com&sz=64".into(), folder: String::new() },
                BookmarkItem { title: "GitHub".into(), url: "https://github.com".into(), favicon: "https://www.google.com/s2/favicons?domain=github.com&sz=64".into(), folder: String::new() },
                BookmarkItem { title: "Chrome Store".into(), url: "https://chromewebstore.google.com".into(), favicon: "https://www.google.com/s2/favicons?domain=chromewebstore.google.com&sz=64".into(), folder: String::new() },
                BookmarkItem { title: "Edge Add-ons".into(), url: "https://microsoftedge.microsoft.com/addons/Microsoft-Edge-Extensions-Home".into(), favicon: "https://www.google.com/s2/favicons?domain=microsoftedge.microsoft.com&sz=64".into(), folder: String::new() },
            ],
            bookmarks: vec![
                BookmarkItem { title: "Google".into(), url: "https://www.google.com".into(), favicon: "https://www.google.com/s2/favicons?domain=www.google.com&sz=64".into(), folder: String::new() },
                BookmarkItem { title: "Bing (Rewards)".into(), url: "https://www.bing.com".into(), favicon: "https://www.google.com/s2/favicons?domain=www.bing.com&sz=64".into(), folder: String::new() },
                BookmarkItem { title: "Microsoft Rewards".into(), url: "https://rewards.bing.com".into(), favicon: "https://www.google.com/s2/favicons?domain=rewards.bing.com&sz=64".into(), folder: String::new() },
                BookmarkItem { title: "YouTube".into(), url: "https://www.youtube.com".into(), favicon: "https://www.google.com/s2/favicons?domain=www.youtube.com&sz=64".into(), folder: String::new() },
                BookmarkItem { title: "Chrome Web Store".into(), url: "https://chromewebstore.google.com".into(), favicon: "https://www.google.com/s2/favicons?domain=chromewebstore.google.com&sz=64".into(), folder: String::new() },
                BookmarkItem { title: "Edge Add-ons".into(), url: "https://microsoftedge.microsoft.com/addons/Microsoft-Edge-Extensions-Home".into(), favicon: "https://www.google.com/s2/favicons?domain=microsoftedge.microsoft.com&sz=64".into(), folder: String::new() },
            ],
            bookmark_folders: vec![],
            history: vec![],
            credentials: vec![],
            downloads: vec![],
        }
    }
}
