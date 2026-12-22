use crate::models::PersistedState;

/// Generates the 100% native 5-engine Parrot Ad Blocker script (zero extension, pure DOM API, Trusted Types safe).
pub fn build_native_adblock_js(persisted: &PersistedState, url: &str) -> String {
    if !persisted.adblock_enabled {
        return String::new();
    }
    let host = url
        .split("://")
        .nth(1)
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or("")
        .to_lowercase();
    if persisted
        .ab_whitelist
        .iter()
        .any(|w| !w.trim().is_empty() && host.contains(&w.trim().to_lowercase()))
    {
        return String::new();
    }

    let e_net = persisted.ab_engine_network;
    let e_yt_skip = persisted.ab_engine_yt_skip;
    let e_dom = persisted.ab_engine_dom;
    let e_player = persisted.ab_engine_player_strip;
    let e_popups = persisted.ab_engine_popups;

    if !e_net && !e_yt_skip && !e_dom && !e_player && !e_popups {
        return String::new();
    }

    format!(
        r#"(function(){{
  if (window.__parrotNativeShieldLoaded) return;
  window.__parrotNativeShieldLoaded = true;
  var CFG = {{ net: {e_net}, ytSkip: {e_yt_skip}, dom: {e_dom}, player: {e_player}, popups: {e_popups} }};
  var blockedBatch = 0;
  function reportBlocked(n) {{
    blockedBatch += (n || 1);
  }}
  setInterval(function(){{
    if (blockedBatch > 0) {{
      var send = blockedBatch;
      blockedBatch = 0;
      try {{
        if (window.ipc && window.ipc.postMessage) {{
          window.ipc.postMessage(JSON.stringify({{ type: 'ab_blocked', count: send }}));
        }}
      }} catch(_){{}}
    }}
  }}, 1800);

  var AD_HOST_RE = /(doubleclick\.net|googlesyndication\.com|googleadservices\.com|adservice\.google|pagead2\.googlesyndication|youtube\.com\/pagead|youtube\.com\/api\/stats\/ads|youtube\.com\/ptracking|taboola\.com|outbrain\.com|criteo\.com|adnxs\.com|amazon-adsystem\.com|pubmatic\.com|rubiconproject\.com|popads\.net|propellerads\.com|adsterra|exoclick|trafficjunky|mgid\.com|revcontent\.com|openx\.net|zedo\.com|scorecardresearch\.com)/i;

  // ENGINE 1: Network Shield (fetch + XMLHttpRequest + sendBeacon)
  if (CFG.net) {{
    try {{
      var origFetch = window.fetch;
      if (typeof origFetch === 'function') {{
        window.fetch = function(input, init) {{
          var u = typeof input === 'string' ? input : (input && input.url ? input.url : '');
          if (u && AD_HOST_RE.test(u)) {{
            reportBlocked(1);
            return Promise.resolve(new Response('', {{ status: 204, statusText: 'Blocked by Parrot Shield' }}));
          }}
          var p = origFetch.apply(this, arguments);
          // ENGINE 4: YouTube Innertube JSON Player Stripper
          if (CFG.player && u && (u.indexOf('/youtubei/v1/player') >= 0 || u.indexOf('/youtubei/v1/next') >= 0)) {{
            return p.then(function(res) {{
              try {{
                var ct = res.headers && res.headers.get('content-type') || '';
                if (ct.indexOf('json') < 0) return res;
                return res.clone().json().then(function(data) {{
                  var stripped = 0;
                  if (data && typeof data === 'object') {{
                    if (Array.isArray(data.adPlacements) && data.adPlacements.length) {{ stripped += data.adPlacements.length; data.adPlacements = []; }}
                    if (Array.isArray(data.playerAds) && data.playerAds.length) {{ stripped += data.playerAds.length; data.playerAds = []; }}
                    if (Array.isArray(data.adSlots) && data.adSlots.length) {{ stripped += data.adSlots.length; data.adSlots = []; }}
                    if (data.adBreakHeartbeatParams) delete data.adBreakHeartbeatParams;
                  }}
                  if (stripped > 0) reportBlocked(stripped);
                  return new Response(JSON.stringify(data), {{
                    status: res.status,
                    statusText: res.statusText,
                    headers: res.headers
                  }});
                }}).catch(function(){{ return res; }});
              }} catch(_) {{ return res; }}
            }});
          }}
          return p;
        }};
      }}
    }} catch(_){{}}

    try {{
      var origOpen = XMLHttpRequest.prototype.open;
      var origSend = XMLHttpRequest.prototype.send;
      XMLHttpRequest.prototype.open = function(method, url) {{
        this.__parrotUrl = String(url || '');
        return origOpen.apply(this, arguments);
      }};
      XMLHttpRequest.prototype.send = function() {{
        if (this.__parrotUrl && AD_HOST_RE.test(this.__parrotUrl)) {{
          reportBlocked(1);
          try {{ Object.defineProperty(this, 'readyState', {{ value: 4 }}); Object.defineProperty(this, 'status', {{ value: 204 }}); }} catch(_){{}}
          return;
        }}
        return origSend.apply(this, arguments);
      }};
    }} catch(_){{}}
  }}

  // ENGINE 4 (initial payload): Strip ytInitialPlayerResponse ad keys immediately
  if (CFG.player) {{
    try {{
      var stripYtObj = function(obj) {{
        if (!obj || typeof obj !== 'object') return;
        if (Array.isArray(obj.adPlacements) && obj.adPlacements.length) {{ reportBlocked(obj.adPlacements.length); obj.adPlacements = []; }}
        if (Array.isArray(obj.playerAds) && obj.playerAds.length) {{ reportBlocked(obj.playerAds.length); obj.playerAds = []; }}
        if (Array.isArray(obj.adSlots) && obj.adSlots.length) {{ reportBlocked(obj.adSlots.length); obj.adSlots = []; }}
      }};
      if (window.ytInitialPlayerResponse) stripYtObj(window.ytInitialPlayerResponse);
      setInterval(function(){{ if (window.ytInitialPlayerResponse) stripYtObj(window.ytInitialPlayerResponse); }}, 900);
    }} catch(_){{}}
  }}

  // ENGINE 5: Strict Anti-Popups & Anti-Adblock Guard
  if (CFG.popups) {{
    try {{
      var origWinOpen = window.open;
      window.open = function(url) {{
        var u = String(url || '');
        if (u && AD_HOST_RE.test(u)) {{
          reportBlocked(1);
          return null;
        }}
        return origWinOpen.apply(this, arguments);
      }};
    }} catch(_){{}}
  }}

  // ENGINE 3: Cosmetic & DOM Surgeon (pure CSS + MutationObserver, zero innerHTML)
  if (CFG.dom) {{
    var injectCss = function() {{
      if (!document.head && !document.documentElement) return;
      if (document.getElementById('__parrot_shield_css')) return;
      var s = document.createElement('style');
      s.id = '__parrot_shield_css';
      s.textContent =
        'ytd-ad-slot-renderer,ytd-in-feed-ad-layout-renderer,ytd-display-ad-renderer,ytd-promoted-sparkles-web-renderer,ytd-banner-promo-renderer,ytd-statement-banner-renderer,ytd-companion-slot-renderer,#player-ads,#masthead-ad,.ytp-ad-overlay-container,.ytp-ad-text-overlay,.ytp-ad-image-overlay,.ytd-merch-shelf-renderer,ytd-enforcement-message-view-model,tp-yt-paper-dialog:has(ytd-enforcement-message-view-model),ins.adsbygoogle,[id^="google_ads_iframe"],[class*="sponsored-ad"],[data-ad-slot]{{display:none !important;visibility:hidden !important;height:0 !important;max-height:0 !important;pointer-events:none !important;}}';
      (document.head || document.documentElement).appendChild(s);
    }};
    injectCss();
    document.addEventListener('DOMContentLoaded', injectCss);
    var cleanDom = function() {{
      try {{
        var nodes = document.querySelectorAll('ytd-ad-slot-renderer,ytd-in-feed-ad-layout-renderer,ytd-display-ad-renderer,#masthead-ad,ytd-enforcement-message-view-model,ins.adsbygoogle');
        if (nodes.length) {{
          nodes.forEach(function(n){{
            if (!n.dataset.__pBlk) {{ n.dataset.__pBlk = '1'; reportBlocked(1); }}
            n.style.setProperty('display', 'none', 'important');
          }});
        }}
        // Dismiss YouTube anti-adblock popup modal if it appears
        var dlg = document.querySelector('tp-yt-paper-dialog ytd-enforcement-message-view-model');
        if (dlg) {{
          var parent = dlg.closest('tp-yt-paper-dialog');
          if (parent) parent.remove();
          var bd = document.querySelector('tp-yt-iron-overlay-backdrop');
          if (bd) bd.remove();
          var v = document.querySelector('video');
          if (v && v.paused) v.play().catch(function(){{}});
          reportBlocked(1);
        }}
      }} catch(_){{}}
    }};
    setInterval(cleanDom, 1100);
  }}

  // ENGINE 2: YouTube Hyper-Skip x16 with clean dark overlay (pure DOM API)
  if (CFG.ytSkip) {{
    var skipOv = null;
    var wasMutedBeforeAd = false;
    var inAd = false;
    function showSkipOverlay(player) {{
      if (!player) return;
      if (!skipOv || !player.contains(skipOv)) {{
        skipOv = document.createElement('div');
        skipOv.id = '__parrot_ad_skip_ov';
        skipOv.style.cssText = 'position:absolute;inset:0;z-index:99999;background:rgba(15,17,20,0.92);display:flex;flex-direction:column;align-items:center;justify-content:center;gap:8px;color:#F1F5F9;font-family:"Segoe UI Variable","Segoe UI",system-ui,sans-serif;pointer-events:none;';
        var t1 = document.createElement('div');
        t1.textContent = 'Parrot Shield · Saltando anuncio a 16x';
        t1.style.cssText = 'font-size:15px;font-weight:700;letter-spacing:0.2px;';
        var t2 = document.createElement('div');
        t2.textContent = 'Bloqueador nativo activo';
        t2.style.cssText = 'font-size:12px;color:#94A3B8;';
        skipOv.appendChild(t1);
        skipOv.appendChild(t2);
        player.appendChild(skipOv);
      }}
      skipOv.style.display = 'flex';
    }}
    function hideSkipOverlay() {{
      if (skipOv) skipOv.style.display = 'none';
    }}
    setInterval(function(){{
      try {{
        var h = location.hostname.toLowerCase();
        if (h.indexOf('youtube.com') < 0) return;
        var player = document.querySelector('#movie_player, .html5-video-player');
        if (!player) return;
        var isAd = player.classList.contains('ad-showing') || player.classList.contains('ad-interrupting') || !!document.querySelector('.ytp-ad-player-overlay, .ytp-ad-player-overlay-layout');
        var v = player.querySelector('video');
        if (isAd) {{
          if (!inAd) {{
            inAd = true;
            wasMutedBeforeAd = v ? !!v.muted : false;
            reportBlocked(1);
          }}
          showSkipOverlay(player);
          if (v) {{
            v.muted = true;
            try {{ v.playbackRate = 16; }} catch(_){{}}
            if (isFinite(v.duration) && v.duration > 0 && v.currentTime < v.duration - 0.15) {{
              try {{ v.currentTime = v.duration - 0.05; }} catch(_){{}}
            }}
          }}
          var skipBtn = document.querySelector('.ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern, button[id^="skip-button"]');
          if (skipBtn) skipBtn.click();
        }} else if (inAd) {{
          inAd = false;
          hideSkipOverlay();
          if (v) {{
            try {{ v.playbackRate = 1; }} catch(_){{}}
            v.muted = wasMutedBeforeAd;
          }}
        }}
      }} catch(_){{}}
    }}, 160);
  }}
}})();"#,
        e_net = e_net,
        e_yt_skip = e_yt_skip,
        e_dom = e_dom,
        e_player = e_player,
        e_popups = e_popups
    )
}
