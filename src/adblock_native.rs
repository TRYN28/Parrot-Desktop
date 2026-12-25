use crate::models::PersistedState;

/// Generates the 100% native Parrot Ad Blocker script with 5 independent selectable modes
/// (if one mode fails on a site, the user can switch to any of the other 4 backup modes).
/// Pure DOM API (zero .innerHTML) — 100% Trusted Types safe on YouTube/Google.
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

    let mode = persisted.ab_mode.clamp(1, 5);
    // Mode 1: Escudo Híbrido (Red + Salto 16x)
    // Mode 2: Interceptor Innertube (JSON Stripper)
    // Mode 3: Cirujano DOM y Cosmético (CSS + MutationObserver + Anti-Adblock Modal Remover)
    // Mode 4: Reproductor Fantasma (Seek-to-End Instantáneo + Auto-Skip agresivo)
    // Mode 5: Fortaleza Total (Todos los motores + Anti-Popups y Rastreadores estricto)
    let e_net = mode == 1 || mode == 5;
    let e_yt_skip = mode == 1 || mode == 5;
    let e_player = mode == 2 || mode == 5;
    let e_dom = mode == 3 || mode == 5;
    let e_ghost = mode == 4 || mode == 5;
    let e_popups = mode == 5;

    format!(
        r#"(function(){{
  if (window.__parrotNativeShieldLoaded) return;
  window.__parrotNativeShieldLoaded = true;
  var MODE = {mode};
  var CFG = {{ net: {e_net}, ytSkip: {e_yt_skip}, dom: {e_dom}, player: {e_player}, ghost: {e_ghost}, popups: {e_popups} }};
  var blockedBatch = 0;
  function reportBlocked(n) {{ blockedBatch += (n || 1); }}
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

  // MODE 1 & 5: Network Shield (fetch + XHR)
  // MODE 2 & 5: YouTube Innertube JSON Player Stripper
  if (CFG.net || CFG.player) {{
    try {{
      var origFetch = window.fetch;
      if (typeof origFetch === 'function') {{
        window.fetch = function(input, init) {{
          var u = typeof input === 'string' ? input : (input && input.url ? input.url : '');
          if (CFG.net && u && AD_HOST_RE.test(u)) {{
            reportBlocked(1);
            return Promise.resolve(new Response('', {{ status: 204, statusText: 'Blocked by Parrot Shield' }}));
          }}
          var p = origFetch.apply(this, arguments);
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

    if (CFG.net) {{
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
  }}

  if (CFG.player) {{
    var stripYtObj = function(obj) {{
      if (!obj || typeof obj !== 'object') return;
      if (Array.isArray(obj.adPlacements) && obj.adPlacements.length) {{ reportBlocked(obj.adPlacements.length); obj.adPlacements = []; }}
      if (Array.isArray(obj.playerAds) && obj.playerAds.length) {{ reportBlocked(obj.playerAds.length); obj.playerAds = []; }}
      if (Array.isArray(obj.adSlots) && obj.adSlots.length) {{ reportBlocked(obj.adSlots.length); obj.adSlots = []; }}
    }};
    setInterval(function(){{ try {{ if (window.ytInitialPlayerResponse) stripYtObj(window.ytInitialPlayerResponse); }} catch(_){{}} }}, 700);
  }}

  // MODE 5: Strict Anti-Popups
  if (CFG.popups) {{
    try {{
      var origWinOpen = window.open;
      window.open = function(url) {{
        var u = String(url || '');
        if (u && AD_HOST_RE.test(u)) {{ reportBlocked(1); return null; }}
        return origWinOpen.apply(this, arguments);
      }};
    }} catch(_){{}}
  }}

  // MODE 3 & 5: Cosmetic & DOM Surgeon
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
    setInterval(function(){{
      try {{
        var nodes = document.querySelectorAll('ytd-ad-slot-renderer,ytd-in-feed-ad-layout-renderer,ytd-display-ad-renderer,#masthead-ad,ytd-enforcement-message-view-model,ins.adsbygoogle');
        nodes.forEach(function(n){{
          if (!n.dataset.__pBlk) {{ n.dataset.__pBlk = '1'; reportBlocked(1); }}
          n.style.setProperty('display', 'none', 'important');
        }});
        var dlg = document.querySelector('tp-yt-paper-dialog ytd-enforcement-message-view-model');
        if (dlg) {{
          var p = dlg.closest('tp-yt-paper-dialog'); if (p) p.remove();
          var bd = document.querySelector('tp-yt-iron-overlay-backdrop'); if (bd) bd.remove();
          var v = document.querySelector('video'); if (v && v.paused) v.play().catch(function(){{}});
          reportBlocked(1);
        }}
      }} catch(_){{}}
    }}, 900);
  }}

  // UNIVERSAL (ALL 5 MODES): Auto-click "Saltar anuncio" / circular clock skip button immediately
  (function(){{
    var SKIP_TEXT_RE = /^\s*(saltar(\s+anuncio(s)?)?|omitir(\s+anuncio)?|skip(\s+ad(s)?)?)\s*$/i;
    var SKIP_SEL = 'button.ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern, .ytp-skip-ad-button-slot button, .ytp-ad-skip-button-container button, button[id^="skip-button"], .ytp-ad-survey-interstitial-skip-button, [class*="skip-ad-button"]';
    function fireRealClick(el) {{
      try {{
        if (!el) return false;
        el.disabled = false;
        try {{ el.removeAttribute('disabled'); }} catch(_){{}}
        var r = el.getBoundingClientRect();
        if (r.width === 0 && r.height === 0) return false;
        var opts = {{ bubbles: true, cancelable: true, view: window, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 }};
        try {{ el.dispatchEvent(new PointerEvent('pointerdown', opts)); }} catch(_){{}}
        try {{ el.dispatchEvent(new MouseEvent('mousedown', opts)); }} catch(_){{}}
        try {{ el.dispatchEvent(new PointerEvent('pointerup', opts)); }} catch(_){{}}
        try {{ el.dispatchEvent(new MouseEvent('mouseup', opts)); }} catch(_){{}}
        try {{ el.dispatchEvent(new MouseEvent('click', opts)); }} catch(_){{}}
        try {{ el.click(); }} catch(_){{}}
        return true;
      }} catch(_) {{ return false; }}
    }}
    var lastSkipClickAt = 0;
    setInterval(function(){{
      try {{
        if (location.hostname.toLowerCase().indexOf('youtube.com') < 0) return;
        var now = Date.now();
        if (now - lastSkipClickAt < 250) return;
        var found = document.querySelector(SKIP_SEL);
        if (!found) {{
          var root = document.querySelector('#movie_player, .html5-video-player, ytd-player') || document.body;
          if (root) {{
            var btns = root.querySelectorAll('button, [role="button"]');
            for (var i = 0; i < btns.length; i++) {{
              var b = btns[i];
              var txt = (b.textContent || '').trim();
              var aria = (b.getAttribute('aria-label') || '').trim();
              if ((txt && SKIP_TEXT_RE.test(txt)) || (aria && SKIP_TEXT_RE.test(aria))) {{
                found = b;
                break;
              }}
            }}
          }}
        }}
        if (found && fireRealClick(found)) {{
          lastSkipClickAt = now;
          reportBlocked(1);
        }}
      }} catch(_){{}}
    }}, 140);
  }})();

  // MODE 1, 4 & 5: Video Ad Skipper (16x Hyper-Skip / Ghost Instant Jump)
  if (CFG.ytSkip || CFG.ghost) {{
    var skipOv = null, wasMuted = false, inAd = false;
    function showOv(player) {{
      if (!player) return;
      if (!skipOv || !player.contains(skipOv)) {{
        skipOv = document.createElement('div');
        skipOv.id = '__parrot_ad_skip_ov';
        skipOv.style.cssText = 'position:absolute;inset:0;z-index:99999;background:rgba(15,17,20,0.92);display:flex;flex-direction:column;align-items:center;justify-content:center;gap:6px;color:#F1F5F9;font-family:"Segoe UI Variable","Segoe UI",system-ui,sans-serif;pointer-events:none;';
        var t1 = document.createElement('div');
        t1.textContent = CFG.ghost && !CFG.ytSkip ? 'Parrot Modo 4 · Salto Fantasma' : 'Parrot Shield · Saltando anuncio 16x';
        t1.style.cssText = 'font-size:15px;font-weight:700;';
        skipOv.appendChild(t1);
        player.appendChild(skipOv);
      }}
      skipOv.style.display = 'flex';
    }}
    setInterval(function(){{
      try {{
        if (location.hostname.toLowerCase().indexOf('youtube.com') < 0) return;
        var player = document.querySelector('#movie_player, .html5-video-player');
        if (!player) return;
        var isAd = player.classList.contains('ad-showing') || player.classList.contains('ad-interrupting') || !!document.querySelector('.ytp-ad-player-overlay, .ytp-ad-player-overlay-layout');
        var v = player.querySelector('video');
        if (isAd) {{
          if (!inAd) {{ inAd = true; wasMuted = v ? !!v.muted : false; reportBlocked(1); }}
          showOv(player);
          if (v) {{
            v.muted = true;
            if (CFG.ghost && isFinite(v.duration) && v.duration > 0) {{
              try {{ v.currentTime = v.duration; }} catch(_){{}}
            }} else {{
              try {{ v.playbackRate = 16; }} catch(_){{}}
              if (isFinite(v.duration) && v.duration > 0 && v.currentTime < v.duration - 0.15) {{
                try {{ v.currentTime = v.duration - 0.05; }} catch(_){{}}
              }}
            }}
          }}
          var sk = document.querySelector('.ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern, button[id^="skip-button"]');
          if (sk) sk.click();
        }} else if (inAd) {{
          inAd = false;
          if (skipOv) skipOv.style.display = 'none';
          if (v) {{ try {{ v.playbackRate = 1; }} catch(_){{}} v.muted = wasMuted; }}
        }}
      }} catch(_){{}}
    }}, 140);
  }}
}})();"#,
        mode = mode,
        e_net = e_net,
        e_yt_skip = e_yt_skip,
        e_dom = e_dom,
        e_player = e_player,
        e_ghost = e_ghost,
        e_popups = e_popups
    )
}
