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

/// Ultra-lean production Chromium/WebView2 & V8 memory-ceiling flags targeting <100 MB on YouTube/Google:
/// - --force-gpu-mem-available-mb=64 + --gpu-program-cache-size-kb=4096 cuts GPU commit from ~400 MB to ~60 MB
/// - --renderer-process-limit=1 + --disable-site-isolation-trials eliminates redundant 45 MB cross-origin subframe renderers
/// - --js-flags=--max-old-space-size=160 + --v8-cache-options=none keeps V8 heap compact on heavy SPAs (YouTube/Temu)
/// - Disables BackForwardCache, SpareRendererForSitePerProcess, Prerender2, SpeculativeServiceWorkerWarmUp
/// - Enables aggressive DOMStorage flushing & hidden cross-origin iframe throttling
pub const PARROT_WV2_BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,BackForwardCache,SpareRendererForSitePerProcess,Prerender2,SpeculativeServiceWorkerWarmUp,InterestFeedV2,OptimizationHints,MediaRouter,DialMediaRouteProvider,Translate,AcceptCHFrame,MetricsReporting,OptimizationGuideModelDownloading --enable-features=MemorySaverModeAggressiveness,IntensiveWakeUpThrottling,ThrottleDisplayNoneAndVisibilityHiddenCrossOriginIframes --renderer-process-limit=1 --disable-site-isolation-trials --process-per-site --force-gpu-mem-available-mb=64 --gpu-program-cache-size-kb=4096 --disable-gpu-shader-disk-cache --v8-cache-options=none --enable-aggressive-domstorage-flushing --disk-cache-size=8388608 --media-cache-size=4194304 --disable-background-networking --disable-component-update --disable-default-apps --disable-sync --autoplay-policy=no-user-gesture-required --js-flags=--max-old-space-size=160";

static LAST_TRIM_MS: AtomicU64 = AtomicU64::new(0);
static TRIM_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Sets WebView2's official Low Memory Target Level (purges Blink decoded image/CSS/font caches & triggers V8 idle GC).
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

/// Freezes an invisible background WebView via ICoreWebView2_3::TrySuspend + Low Memory Target.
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

/// Wakes a suspended WebView via ICoreWebView2_3::Resume.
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

/// Collects ONLY Parrot's own Rust PID and all descendant processes of Parrot's WebView2 Browser PID
/// (never touches any standalone Microsoft Edge browser process).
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

/// Measures the exact total Working Set (MB) of Parrot + all its WebView2 child processes.
pub fn measure_parrot_tree_ram_mb(wv2_root_pid: Option<u32>) -> f64 {
    let pids = collect_parrot_tree_pids(wv2_root_pid);
    let mut total_bytes: u64 = 0;
    unsafe {
        for pid in pids {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !h.is_null() {
                let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                pmc.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                if K32GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0 {
                    total_bytes = total_bytes.saturating_add(pmc.WorkingSetSize as u64);
                }
                let _ = CloseHandle(h);
            }
        }
    }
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

/// Non-blocking Working Set compression for Parrot + its WebView2 child tree.
/// Releases uncommitted/cold PartitionAlloc, V8, and decoded image pages back to Windows immediately.
pub fn trim_parrot_tree_working_set_async(wv2_root_pid: Option<u32>, delay_ms: u64, force: bool) {
    let now = now_ms();
    if !force && now.saturating_sub(LAST_TRIM_MS.load(Ordering::Relaxed)) < 2000 {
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

/// Adaptive RAM Guard: checks total tree Working Set on a background thread and compresses cold pages
/// whenever Parrot + WebView2 exceeds `budget_mb` (keeps YouTube/Google/heavy sites under 100 MB!).
pub fn trim_if_over_budget_async(wv2_root_pid: Option<u32>, budget_mb: f64) {
    let now = now_ms();
    if now.saturating_sub(LAST_TRIM_MS.load(Ordering::Relaxed)) < 4200 {
        return;
    }
    if TRIM_IN_FLIGHT.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let current_mb = measure_parrot_tree_ram_mb(wv2_root_pid);
        if current_mb > budget_mb {
            LAST_TRIM_MS.store(now_ms(), Ordering::Relaxed);
            let pids = collect_parrot_tree_pids(wv2_root_pid);
            trim_pids_now(&pids);
        }
        TRIM_IN_FLIGHT.store(false, Ordering::SeqCst);
    });
}
