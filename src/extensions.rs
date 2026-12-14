use crate::models::ExtensionInfo;
use serde_json::Value;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

pub fn install_bundled_addocks(extensions_dir: &Path) {
    let target = extensions_dir.join("addocks_ext");
    let marker = target.join(".parrot_pc_v1");
    if marker.exists() {
        return;
    }
    let _ = fs::create_dir_all(target.join("content"));
    let _ = fs::create_dir_all(target.join("popup"));
    let _ = fs::create_dir_all(target.join("icons"));

    let files: &[(&str, &[u8])] = &[
        ("manifest.json", include_bytes!("../assets/addocks_ext/manifest.json")),
        ("background.js", include_bytes!("../assets/addocks_ext/background.js")),
        ("content/ad-dock.css", include_bytes!("../assets/addocks_ext/content/ad-dock.css")),
        ("content/dock-shared.js", include_bytes!("../assets/addocks_ext/content/dock-shared.js")),
        ("content/generic.js", include_bytes!("../assets/addocks_ext/content/generic.js")),
        ("content/popup-guard.js", include_bytes!("../assets/addocks_ext/content/popup-guard.js")),
        ("content/spotify.js", include_bytes!("../assets/addocks_ext/content/spotify.js")),
        ("content/youtube.js", include_bytes!("../assets/addocks_ext/content/youtube.js")),
        ("popup/popup.html", include_bytes!("../assets/addocks_ext/popup/popup.html")),
        ("popup/popup.css", include_bytes!("../assets/addocks_ext/popup/popup.css")),
        ("popup/popup.js", include_bytes!("../assets/addocks_ext/popup/popup.js")),
        ("popup/dev-downloader.js", include_bytes!("../assets/addocks_ext/popup/dev-downloader.js")),
        ("icons/icon-16.png", include_bytes!("../assets/addocks_ext/icons/icon-16.png")),
        ("icons/icon-48.png", include_bytes!("../assets/addocks_ext/icons/icon-48.png")),
        ("icons/icon-128.png", include_bytes!("../assets/addocks_ext/icons/icon-128.png")),
    ];

    for (rel, bytes) in files {
        let _ = fs::write(target.join(rel), bytes);
    }
    let meta = serde_json::json!({
        "id": "addocks_ext",
        "enabled": true
    });
    let _ = fs::write(target.join("parrot_meta.json"), meta.to_string());
    let _ = fs::write(marker, b"1");
}

pub fn list_extensions(extensions_dir: &Path) -> Vec<ExtensionInfo> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(extensions_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let manifest_path = dir.join("manifest.json");
        let Ok(raw_manifest) = fs::read_to_string(&manifest_path) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<Value>(&raw_manifest) else {
            continue;
        };
        let id = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("ext")
            .to_string();
        let meta_path = dir.join("parrot_meta.json");
        let enabled = fs::read_to_string(&meta_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["enabled"].as_bool())
            .unwrap_or(true);

        let name = manifest["name"].as_str().unwrap_or(&id).to_string();
        let version = manifest["version"].as_str().unwrap_or("1.0").to_string();
        let description = manifest["description"].as_str().unwrap_or("").to_string();
        let mv = manifest["manifest_version"].as_u64().unwrap_or(3) as u32;
        let permissions = manifest["permissions"]
            .as_array()
            .map(|arr| arr.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let content_script_count = manifest["content_scripts"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0);
        let popup_path = manifest["action"]["default_popup"]
            .as_str()
            .or_else(|| manifest["browser_action"]["default_popup"].as_str())
            .map(String::from);

        out.push(ExtensionInfo {
            id,
            name,
            version,
            description,
            manifest_version: mv,
            enabled,
            permissions,
            content_script_count,
            popup_path,
            root_dir: dir.to_string_lossy().to_string(),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn set_extension_enabled(extensions_dir: &Path, id: &str, enabled: bool) {
    let meta_path = extensions_dir.join(id).join("parrot_meta.json");
    let meta = serde_json::json!({ "id": id, "enabled": enabled });
    let _ = fs::write(meta_path, meta.to_string());
}

pub fn remove_extension(extensions_dir: &Path, id: &str) {
    let _ = fs::remove_dir_all(extensions_dir.join(id));
}

pub fn install_extension_bytes(extensions_dir: &Path, bytes: &[u8]) -> Result<String, String> {
    // Strip CRX2 / CRX3 header if present by locating PK\x03\x04
    let zip_start = bytes
        .windows(4)
        .position(|w| w == b"PK\x03\x04")
        .ok_or_else(|| "Archivo no es un .zip o .crx válido".to_string())?;
    let cursor = Cursor::new(&bytes[zip_start..]);
    let mut archive = ZipArchive::new(cursor).map_err(|e| format!("Error abriendo archivo: {e}"))?;

    let id = format!(
        "ext_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let target = extensions_dir.join(&id);
    fs::create_dir_all(&target).map_err(|e| format!("No se pudo crear carpeta: {e}"))?;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = file.enclosed_name().map(PathBuf::from) else {
            continue;
        };
        let out_path = target.join(rel);
        if file.is_dir() {
            let _ = fs::create_dir_all(&out_path);
        } else {
            if let Some(parent) = out_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let mut buf = Vec::new();
            let _ = file.read_to_end(&mut buf);
            let _ = fs::write(out_path, buf);
        }
    }

    if !target.join("manifest.json").exists() {
        let _ = fs::remove_dir_all(&target);
        return Err("No se encontró manifest.json dentro de la extensión".into());
    }
    set_extension_enabled(extensions_dir, &id, true);
    Ok(id)
}

pub fn install_unpacked_dir(extensions_dir: &Path, src: &Path) -> Result<String, String> {
    if !src.join("manifest.json").exists() {
        return Err("La carpeta seleccionada no contiene manifest.json".into());
    }
    let id = format!(
        "dev_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    );
    let dst = extensions_dir.join(&id);
    copy_dir_recursive(src, &dst).map_err(|e| format!("Error copiando carpeta: {e}"))?;
    set_extension_enabled(extensions_dir, &id, true);
    Ok(id)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst.join(entry.file_name()))?;
        } else {
            fs::copy(entry.path(), dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

pub fn build_content_script_bundle(extensions_dir: &Path, _url: &str) -> String {
    let mut bundle = String::from(
        r#"
(function(){
  if (window.__parrotChromeShimReady) return;
  window.__parrotChromeShimReady = true;
  var STORE_KEY = '__parrot_ext_storage_v1';
  var DEFAULTS = {
    enabled: true, hyperSpeed: true, muteAds: true, autoSkip: true,
    showMiniDock: true, netBlocking: true, blockPopups: true, cleanCookies: true,
    parallelPlayback: false, tabMute: false, hideShorts: false, hideEndCards: false,
    cleanUrls: false, returnDislike: true, pausedUntil: 0,
    theme: 'slate', accent: 'sage', compactDock: false, dockOpacity: 0.94, dockBlur: 14,
    cinemaMode: false, ytCustomPlayer: false, ytBgImage: '', ytBgOpacity: 0.35, ytBgBlur: 4,
    dockPosition: null, enabledSites: {}, customSelectors: {}, siteStats: {},
    totalAdsHandled: 0, totalSecondsSaved: 0
  };
  function readStore(){
    try {
      var raw = localStorage.getItem(STORE_KEY);
      return Object.assign({}, DEFAULTS, raw ? JSON.parse(raw) : {});
    } catch(_) { return Object.assign({}, DEFAULTS); }
  }
  function writeStore(obj){
    try {
      var cur = readStore();
      var next = Object.assign({}, cur, obj || {});
      localStorage.setItem(STORE_KEY, JSON.stringify(next));
      return next;
    } catch(_) { return readStore(); }
  }
  var storageListeners = [];
  var msgListeners = [];
  window.chrome = window.chrome || {};
  window.chrome.storage = window.chrome.storage || {
    local: {
      get: function(keys, cb){
        var st = readStore();
        var res = {};
        if (!keys) { res = st; }
        else if (Array.isArray(keys)) { keys.forEach(function(k){ res[k] = st[k]; }); }
        else if (typeof keys === 'string') { res[keys] = st[keys]; }
        else if (typeof keys === 'object') {
          Object.keys(keys).forEach(function(k){ res[k] = st[k] !== undefined ? st[k] : keys[k]; });
        }
        if (cb) cb(res);
        return Promise.resolve(res);
      },
      set: function(items, cb){
        var prev = readStore();
        var next = writeStore(items);
        var changes = {};
        Object.keys(items || {}).forEach(function(k){ changes[k] = { oldValue: prev[k], newValue: next[k] }; });
        storageListeners.forEach(function(fn){ try{ fn(changes, 'local'); }catch(_){} });
        if (cb) cb();
        return Promise.resolve();
      }
    },
    onChanged: {
      addListener: function(fn){ if (typeof fn === 'function') storageListeners.push(fn); }
    }
  };
  window.chrome.runtime = window.chrome.runtime || {
    id: 'addocks_ext',
    getURL: function(p){ return p || ''; },
    sendMessage: function(msg, cb){
      var p = Promise.resolve({ ok: true });
      if (msg && msg.type === 'FETCH_DISLIKES' && msg.videoId) {
        p = fetch('https://returnyoutubedislikeapi.com/votes?videoId=' + encodeURIComponent(msg.videoId))
          .then(function(r){ return r.json(); })
          .catch(function(){ return { dislikes: 0 }; });
      }
      if (cb) p.then(cb);
      return p;
    },
    onMessage: {
      addListener: function(fn){ if (typeof fn === 'function') msgListeners.push(fn); }
    }
  };
  window.__parrotMatchPatterns = function(patterns, excludes){
    var href = (location.href || '').toLowerCase();
    var host = (location.hostname || '').toLowerCase();
    if (!href.startsWith('http')) return false;
    function matchOne(pat){
      if (!pat) return false;
      if (pat === '<all_urls>' || pat.indexOf('://*/*') >= 0) return true;
      var hp = pat.split('://')[1] || pat;
      hp = hp.split('/')[0].replace(/^\*\./, '').toLowerCase();
      return hp ? (host === hp || host.endsWith('.' + hp) || href.indexOf(hp) >= 0) : false;
    }
    if (Array.isArray(excludes) && excludes.some(matchOne)) return false;
    return Array.isArray(patterns) && patterns.some(matchOne);
  };
})();
"#,
    );

    for ext in list_extensions(extensions_dir) {
        if !ext.enabled {
            continue;
        }
        let root = Path::new(&ext.root_dir);
        let Ok(raw) = fs::read_to_string(root.join("manifest.json")) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        let Some(scripts) = manifest["content_scripts"].as_array() else {
            continue;
        };
        for cs in scripts {
            let matches_json = serde_json::to_string(&cs["matches"]).unwrap_or_else(|_| "[]".into());
            let excludes_json = serde_json::to_string(&cs["exclude_matches"]).unwrap_or_else(|_| "[]".into());
            let run_at = cs["run_at"].as_str().unwrap_or("document_idle");

            let mut block = String::new();
            if let Some(css_arr) = cs["css"].as_array() {
                for css_file in css_arr.iter().filter_map(|v| v.as_str()) {
                    if let Ok(css) = fs::read_to_string(root.join(css_file)) {
                        let escaped = serde_json::to_string(&css).unwrap_or_default();
                        block.push_str(&format!(
                            "(function(){{var s=document.createElement('style');s.textContent={escaped};(document.head||document.documentElement).appendChild(s);}})();\n"
                        ));
                    }
                }
            }
            if let Some(js_arr) = cs["js"].as_array() {
                for js_file in js_arr.iter().filter_map(|v| v.as_str()) {
                    if let Ok(js) = fs::read_to_string(root.join(js_file)) {
                        block.push_str("(function(){\n");
                        block.push_str(&js);
                        block.push_str("\n})();\n");
                    }
                }
            }
            if block.is_empty() {
                continue;
            }
            let runner = if run_at == "document_start" {
                format!(
                    "if (window.__parrotMatchPatterns({matches_json}, {excludes_json})) {{\n{block}\n}}\n"
                )
            } else {
                format!(
                    "if (window.__parrotMatchPatterns({matches_json}, {excludes_json})) {{\n  var __run = function(){{\n{block}\n  }};\n  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', __run, {{once:true}});\n  else __run();\n}}\n"
                )
            };
            bundle.push_str(&runner);
        }
    }
    bundle
}
