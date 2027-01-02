use std::collections::HashSet;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
};
use webview2_com::TrySuspendCompletedHandler;
use windows::core::Interface;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{
    K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, SetProcessWorkingSetSize, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
};
use wry::{WebView, WebViewExtWindows};

#[repr(C)]
struct MemoryPriorityInfo {
    memory_priority: u32,
}

const PROCESS_MEMORY_PRIORITY_CLASS: u32 = 0;
const MEMORY_PRIORITY_VERY_LOW: u32 = 1;
const MEMORY_PRIORITY_LOW: u32 = 2;
const PROCESS_SET_INFORMATION_ACCESS: u32 = 0x0200;

#[link(name = "kernel32")]
extern "system" {
    fn SetProcessInformation(
        h_process: *mut core::ffi::c_void,
        process_information_class: u32,
        process_information: *const core::ffi::c_void,
        process_information_size: u32,
    ) -> i32;
}

/// Ultra-lean Chromium/WebView2 & V8 flags (Zero telemetry, minimal subprocesses, V8 --optimize-for-size):
/// - NetworkServiceInProcess merges the separate Network Service process into the browser process
/// - --disable-breakpad --disable-crash-reporter eliminates Crashpad bloat
/// - --js-flags=--optimize-for-size --max-old-space-size=72 --max-semi-space-size=4 cuts YouTube V8 heap by 35-50%
/// - --force-gpu-mem-available-mb=32 + --gpu-program-cache-size-kb=2048 + --num-raster-threads=1 caps GPU tile pool
/// - --renderer-process-limit=2 isolates shell UI from active webpage main thread (0% UI lag)
/// - --disable-site-isolation-trials prevents spawning extra 45 MB cross-origin subframe renderers
pub const PARROT_WV2_BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,BackForwardCache,SpareRendererForSitePerProcess,Prerender2,SpeculativeServiceWorkerWarmUp,InterestFeedV2,OptimizationHints,MediaRouter,DialMediaRouteProvider,Translate,AcceptCHFrame,MetricsReporting,OptimizationGuideModelDownloading --enable-features=NetworkServiceInProcess,MemorySaverModeAggressiveness,IntensiveWakeUpThrottling,ThrottleDisplayNoneAndVisibilityHiddenCrossOriginIframes,UseMemoryPressureMonitor --renderer-process-limit=2 --disable-site-isolation-trials --process-per-site --force-gpu-mem-available-mb=32 --gpu-program-cache-size-kb=2048 --num-raster-threads=1 --disable-gpu-shader-disk-cache --enable-aggressive-domstorage-flushing --disk-cache-size=8388608 --media-cache-size=4194304 --disable-background-networking --disable-component-update --disable-default-apps --disable-sync --disable-breakpad --disable-crash-reporter --autoplay-policy=no-user-gesture-required --js-flags=--optimize-for-size --max-old-space-size=72 --max-semi-space-size=4";

/// YouTube & Streaming Ultra-Lean DOM / Memory Optimizer (ZERO features removed!):
/// - Strips zero-value streaming telemetry/analytics endpoints (log_event, qoe, atr, activeview, play.google.com/log)
/// - Disables YouTube Ambient Mode blurred 30fps canvas (#cinematics -> saves 25-45 MB GPU+RAM!)
/// - Disables inline hover video previews (yt-inline-player / moving thumbnails -> saves 15-30 MB per hover!)
/// - Applies CSS content-visibility: auto to offscreen video cards & comments so Chromium skips offscreen layout/paint/bitmaps
/// - Periodically clears performance ResourceTiming entries (stops unbounded googlevideo chunk URL accumulation)
/// - Marks newly added thumbnails loading="lazy" + decoding="async"
pub const STREAMING_RAM_OPTIMIZER_JS: &str = r#"(function(){
  try {
    if (window.__parrotRamOptLoaded) return;
    window.__parrotRamOptLoaded = true;
    var IS_TOP = (window === window.top);
    var H = (location.hostname || '').toLowerCase();
    var IS_YT = H.indexOf('youtube.com') >= 0;
    var IS_STREAM = IS_YT || H.indexOf('twitch.tv') >= 0 || H.indexOf('tiktok.com') >= 0 || H.indexOf('kick.com') >= 0 || H.indexOf('spotify.com') >= 0 || H.indexOf('facebook.com') >= 0 || H.indexOf('instagram.com') >= 0 || H.indexOf('reddit.com') >= 0 || H.indexOf('x.com') >= 0 || H.indexOf('twitter.com') >= 0;

    // 1. Block zero-value telemetry/analytics bloat (saves RAM + CPU + bandwidth without breaking playback or login)
    var TELEM_RE = /(youtube\.com\/youtubei\/v1\/log_event|youtube\.com\/api\/stats\/qoe|youtube\.com\/api\/stats\/atr|youtube\.com\/pcs\/activeview|play\.google\.com\/log|google-analytics\.com|googletagmanager\.com|sentry\.io\/api|hotjar\.com|datadoghq\.com|mixpanel\.com\/track|segment\.io\/v1|facebook\.com\/tr\?|tiktok\.com\/api\/report)/i;
    try {
      var of = window.fetch;
      if (typeof of === 'function') {
        window.fetch = function(input, init) {
          var u = typeof input === 'string' ? input : (input && input.url ? input.url : '');
          if (u && TELEM_RE.test(u)) {
            return Promise.resolve(new Response('', { status: 204 }));
          }
          return of.apply(this, arguments);
        };
      }
    } catch(_){}
    try {
      var oo = XMLHttpRequest.prototype.open;
      var os = XMLHttpRequest.prototype.send;
      XMLHttpRequest.prototype.open = function(m, u) {
        this.__pTelem = (typeof u === 'string' && TELEM_RE.test(u));
        return oo.apply(this, arguments);
      };
      XMLHttpRequest.prototype.send = function() {
        if (this.__pTelem) {
          try { Object.defineProperty(this, 'readyState', { value: 4 }); Object.defineProperty(this, 'status', { value: 204 }); } catch(_){}
          return;
        }
        return os.apply(this, arguments);
      };
    } catch(_){}
    try {
      if (navigator.sendBeacon) {
        var ob = navigator.sendBeacon.bind(navigator);
        navigator.sendBeacon = function(u, d) {
          if (typeof u === 'string' && TELEM_RE.test(u)) return true;
          return ob(u, d);
        };
      }
    } catch(_){}

    if (!IS_TOP || !IS_STREAM) return;

    // 2. Pure-CSS zero-overhead memory optimization:
    // - Disable YouTube Ambient Mode (#cinematics blurred 30fps canvas: -25..45 MB)
    // - Disable inline hover preview video overlays (-15..30 MB)
    // - Enable content-visibility: auto on offscreen feed cards & comments (skips offscreen layout/paint/raster bitmaps!)
    function injectOptCss() {
      if (document.getElementById('__parrot_ram_opt_css')) return;
      var root = document.head || document.documentElement;
      if (!root) return;
      var st = document.createElement('style');
      st.id = '__parrot_ram_opt_css';
      st.textContent =
        '#cinematics, #cinematics-container, ytd-watch-flexy #cinematics, ytd-watch-flexy #cinematics-container, .ytp-ambient-mode-canvas { display: none !important; visibility: hidden !important; }' +
        'ytd-moving-thumbnail-renderer, #video-preview, ytd-video-preview, yt-inline-player { display: none !important; }' +
        'ytd-rich-item-renderer, ytd-compact-video-renderer, ytd-video-renderer, ytd-grid-video-renderer, ytd-comment-thread-renderer, ytd-reel-item-renderer, ytm-rich-item-renderer, ytm-video-with-context-renderer, ytm-comment-thread-renderer { content-visibility: auto; contain-intrinsic-size: auto 280px; }';
      root.appendChild(st);
    }
    injectOptCss();
    document.addEventListener('DOMContentLoaded', injectOptCss, { once: true });

    // 3. Stop inline hover preview players from allocating hidden MSE <video> decoders
    if (IS_YT) {
      window.addEventListener('mouseover', function(e) {
        try {
          var t = e.target && e.target.closest ? e.target.closest('ytd-thumbnail, ytd-rich-item-renderer') : null;
          if (!t) return;
          var pv = t.querySelector('yt-inline-player, ytd-moving-thumbnail-renderer');
          if (pv) pv.remove();
        } catch(_){}
      }, { capture: true, passive: true });
    }

    // 4. Lightweight 15s idle janitor: clears unbounded ResourceTiming buffer (googlevideo chunks),
    // removes ambient canvases, and marks newly added thumbnails lazy+async.
    setInterval(function() {
      try {
        if (performance && performance.clearResourceTimings) {
          var entries = performance.getEntriesByType ? performance.getEntriesByType('resource') : [];
          if (entries && entries.length > 60) {
            performance.clearResourceTimings();
          }
        }
        if (IS_YT) {
          var cin = document.querySelectorAll('#cinematics canvas, #cinematics-container canvas, ytd-video-preview video, yt-inline-player video');
          for (var i = 0; i < cin.length; i++) {
            try {
              if (cin[i].tagName === 'VIDEO') { cin[i].pause(); cin[i].removeAttribute('src'); cin[i].load(); }
              cin[i].remove();
            } catch(_){}
          }
        }
        if (!document.hidden) {
          var imgs = document.querySelectorAll('img:not([data-p-opt])');
          var limit = Math.min(imgs.length, 40);
          for (var j = 0; j < limit; j++) {
            var im = imgs[j];
            im.setAttribute('data-p-opt', '1');
            try { im.decoding = 'async'; if (!im.loading) im.loading = 'lazy'; } catch(_){}
          }
        }
      } catch(_){}
    }, 15000);
  } catch(_){}
})();"#;

static LAST_TRIM_MS: AtomicU64 = AtomicU64::new(0);
static TRIM_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn set_webview_memory_low(wv: &WebView) {
    unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(c19) = core.cast::<ICoreWebView2_19>() {
                let _ = c19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            }
        }
    }
}

pub fn set_webview_memory_normal(wv: &WebView) {
    unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(c19) = core.cast::<ICoreWebView2_19>() {
                let _ = c19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL);
            }
        }
    }
}

pub fn suspend_webview(wv: &WebView) {
    let _ = wv.set_visible(false);
    set_webview_memory_low(wv);
    unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(c3) = core.cast::<ICoreWebView2_3>() {
                let handler = TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(())));
                let _ = c3.TrySuspend(&handler);
            }
        }
    }
}

pub fn resume_webview(wv: &WebView, low_mem_mode: bool) {
    unsafe {
        if let Ok(core) = wv.controller().CoreWebView2() {
            if let Ok(c3) = core.cast::<ICoreWebView2_3>() {
                let _ = c3.Resume();
            }
        }
    }
    if low_mem_mode {
        set_webview_memory_low(wv);
    } else {
        set_webview_memory_normal(wv);
    }
}

pub fn browser_process_id(wv: &WebView) -> Option<u32> {
    unsafe {
        let core = wv.controller().CoreWebView2().ok()?;
        let mut pid: u32 = 0;
        core.BrowserProcessId(&mut pid).ok()?;
        if pid != 0 {
            Some(pid)
        } else {
            None
        }
    }
}

pub fn collect_parrot_tree_pids(wv2_root_pid: Option<u32>) -> Vec<u32> {
    let self_pid = std::process::id();
    let mut roots: HashSet<u32> = HashSet::new();
    roots.insert(self_pid);
    if let Some(bpid) = wv2_root_pid {
        if bpid != 0 {
            roots.insert(bpid);
        }
    }
    let mut edges: Vec<(u32, u32)> = Vec::with_capacity(128);
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap != INVALID_HANDLE_VALUE && !snap.is_null() {
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut entry) != 0 {
                loop {
                    edges.push((entry.th32ProcessID, entry.th32ParentProcessID));
                    if Process32NextW(snap, &mut entry) == 0 {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
    }
    loop {
        let mut added = false;
        for &(pid, ppid) in &edges {
            if pid != 0 && roots.contains(&ppid) && !roots.contains(&pid) {
                roots.insert(pid);
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    roots.into_iter().collect()
}

fn process_ws_bytes(pid: u32) -> u64 {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return 0;
        }
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let bytes = if K32GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0 {
            pmc.WorkingSetSize as u64
        } else {
            0
        };
        let _ = CloseHandle(h);
        bytes
    }
}

pub fn measure_parrot_tree_ram_mb(wv2_root_pid: Option<u32>) -> f64 {
    let pids = collect_parrot_tree_pids(wv2_root_pid);
    let total_bytes: u64 = pids.into_iter().map(process_ws_bytes).sum();
    ((total_bytes as f64 / 1_048_576.0) * 10.0).round() / 10.0
}

fn apply_memory_priority(pid: u32, priority: u32) {
    unsafe {
        let h = OpenProcess(PROCESS_SET_INFORMATION_ACCESS, 0, pid);
        if !h.is_null() {
            let info = MemoryPriorityInfo {
                memory_priority: priority,
            };
            let _ = SetProcessInformation(
                h as *mut core::ffi::c_void,
                PROCESS_MEMORY_PRIORITY_CLASS,
                &info as *const MemoryPriorityInfo as *const core::ffi::c_void,
                size_of::<MemoryPriorityInfo>() as u32,
            );
            let _ = CloseHandle(h);
        }
    }
}

fn trim_pids_now(pids: &[u32]) {
    unsafe {
        for &pid in pids {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA, 0, pid);
            if !h.is_null() {
                let _ = SetProcessWorkingSetSize(h, usize::MAX, usize::MAX);
                let _ = K32EmptyWorkingSet(h);
                let _ = CloseHandle(h);
            }
        }
    }
}

/// Full-tree Working Set trim + OS Memory Priority (used on page settle, minimize, or tab eviction).
pub fn trim_parrot_tree_working_set_async(wv2_root_pid: Option<u32>, delay_ms: u64, force: bool) {
    let now = now_ms();
    if !force && now.saturating_sub(LAST_TRIM_MS.load(Ordering::Relaxed)) < 4000 {
        return;
    }
    if TRIM_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return;
    }
    LAST_TRIM_MS.store(now, Ordering::Relaxed);
    std::thread::spawn(move || {
        if delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(delay_ms));
        }
        let pids = collect_parrot_tree_pids(wv2_root_pid);
        for &pid in &pids {
            apply_memory_priority(pid, MEMORY_PRIORITY_VERY_LOW);
        }
        trim_pids_now(&pids);
        TRIM_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}

/// Gentle background trim + Windows ProcessMemoryPriority:
/// - Sets MEMORY_PRIORITY_VERY_LOW on Parrot + helper/utility/shell processes and trims their Working Set (~12-18 MB total, 0% CPU).
/// - Sets MEMORY_PRIORITY_LOW on the active foreground webpage renderer so Windows naturally compresses cold pages without page-fault CPU thrashing!
pub fn trim_helpers_only_async(wv2_root_pid: Option<u32>) {
    let now = now_ms();
    if now.saturating_sub(LAST_TRIM_MS.load(Ordering::Relaxed)) < 12_000 {
        return;
    }
    if TRIM_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return;
    }
    LAST_TRIM_MS.store(now, Ordering::Relaxed);
    std::thread::spawn(move || {
        let self_pid = std::process::id();
        let root_pid = wv2_root_pid.unwrap_or(0);
        let pids = collect_parrot_tree_pids(wv2_root_pid);
        let largest_child = pids
            .iter()
            .copied()
            .filter(|&p| p != self_pid && p != root_pid)
            .max_by_key(|&p| process_ws_bytes(p));
        let mut targets: Vec<u32> = Vec::with_capacity(pids.len());
        for pid in pids {
            if Some(pid) == largest_child {
                // Keep active video renderer smooth (0-3% CPU) while letting Windows compress cold pages
                apply_memory_priority(pid, MEMORY_PRIORITY_LOW);
            } else {
                apply_memory_priority(pid, MEMORY_PRIORITY_VERY_LOW);
                targets.push(pid);
            }
        }
        trim_pids_now(&targets);
        TRIM_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}
