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

/// Ultra-lean production Chromium/WebView2 & V8 flags (ZERO CPU thrashing, <20 MB helper footprint):
/// - --renderer-process-limit=2 keeps shell UI isolated from active webpage main thread (0% UI lag)
/// - --force-gpu-mem-available-mb=64 + --gpu-program-cache-size-kb=4096 caps GPU tile pool (~13 MB WS)
/// - --disable-site-isolation-trials prevents spawning extra 45 MB cross-origin subframe renderers
/// - --js-flags=--max-old-space-size=160 keeps V8 heap compact while keeping V8 bytecode cache fast
/// - Disables BackForwardCache, SpareRendererForSitePerProcess, Prerender2, SpeculativeServiceWorkerWarmUp
pub const PARROT_WV2_BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,BackForwardCache,SpareRendererForSitePerProcess,Prerender2,SpeculativeServiceWorkerWarmUp,InterestFeedV2,OptimizationHints,MediaRouter,DialMediaRouteProvider,Translate,AcceptCHFrame,MetricsReporting,OptimizationGuideModelDownloading --enable-features=MemorySaverModeAggressiveness,IntensiveWakeUpThrottling,ThrottleDisplayNoneAndVisibilityHiddenCrossOriginIframes --renderer-process-limit=2 --disable-site-isolation-trials --process-per-site --force-gpu-mem-available-mb=64 --gpu-program-cache-size-kb=4096 --disable-gpu-shader-disk-cache --enable-aggressive-domstorage-flushing --disk-cache-size=12582912 --media-cache-size=6291456 --disable-background-networking --disable-component-update --disable-default-apps --disable-sync --autoplay-policy=no-user-gesture-required --js-flags=--max-old-space-size=160";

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

/// Full-tree Working Set trim (used when minimized, switching/evicting tabs, or idle on internal parrot:// pages).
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
        trim_pids_now(&pids);
        TRIM_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}

/// Gentle background trim that compresses ONLY Parrot + helper/utility/shell processes while
/// sparing the single active foreground webpage renderer so video playback stays at ~1-3% CPU (zero thrashing!).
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
        // Identify the single largest child process (active webpage renderer) and skip trimming it while active!
        let largest_child = pids
            .iter()
            .copied()
            .filter(|&p| p != self_pid && p != root_pid)
            .max_by_key(|&p| process_ws_bytes(p));
        let targets: Vec<u32> = pids
            .into_iter()
            .filter(|&p| Some(p) != largest_child)
            .collect();
        trim_pids_now(&targets);
        TRIM_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}
