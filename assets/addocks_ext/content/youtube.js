// AdDock - YouTube Content Script
// Minimizes ads into a muted mini floating dock and accelerates playback (16x)

(function () {
  'use strict';

  let config = {
    enabled: true,
    hyperSpeed: true,
    muteAds: true,
    autoSkip: true,
    showMiniDock: true,
    parallelPlayback: false,
    tabMute: false,
    hideShorts: false,
    hideEndCards: false,
    cleanUrls: false,
    returnDislike: true,
    theme: 'slate',
    accent: 'sage',
    compactDock: false,
    dockOpacity: 0.94,
    dockBlur: 14,
    cinemaMode: false,
    ytCustomPlayer: false,
    ytBgImage: '',
    ytBgOpacity: 0.35,
    ytBgBlur: 4,
    dockPosition: null
  };

  const ACCENT_HEX = {
    sage: '#4b7c69',
    steel: '#4f7091',
    terracotta: '#9c6252',
    graphite: '#646b78',
    lavender: '#6e658a'
  };

  let isAdActive = false;
  let savedVolume = 1;
  let savedMuted = false;
  let miniDockEl = null;
  let stealthCoverEl = null;
  let parallelContainerEl = null;
  let extractedLabelEl = null;
  let bgLayerEl = null;
  let lastBgKey = '';
  let lastDislikeVideoId = '';
  let lastDislikeCount = null;
  let dislikeFetching = false;
  let lastDislikeCheckAt = 0;
  let lastMainVideoTime = 0;
  let lastMainVideoId = '';
  let parallelStartedAt = 0;
  let parallelBaseTime = 0;
  let enforcementTimer = null;

  function applyYouTubeAesthetics() {
    const root = document.documentElement;
    if (!root) return;

    root.classList.toggle('ad-dock-hide-shorts', Boolean(config.enabled && config.hideShorts));
    root.classList.toggle('ad-dock-hide-endcards', Boolean(config.enabled && config.hideEndCards));
    root.classList.toggle('ad-dock-cinema-mode', Boolean(config.enabled && config.cinemaMode));
    root.classList.toggle('ad-dock-custom-player', Boolean(config.enabled && config.ytCustomPlayer));
    root.style.setProperty('--ad-dock-yt-accent', ACCENT_HEX[config.accent] || '#4b7c69');

    if (config.enabled && config.ytBgImage) {
      root.classList.add('ad-dock-custom-bg');
      if (!bgLayerEl || !document.body?.contains(bgLayerEl)) {
        if (document.body) {
          bgLayerEl = document.createElement('div');
          bgLayerEl.id = 'ad-dock-yt-bg-layer';
          document.body.prepend(bgLayerEl);
          lastBgKey = '';
        }
      }
      const nextKey = `${config.ytBgImage.length}:${config.ytBgOpacity}:${config.ytBgBlur}`;
      if (bgLayerEl && nextKey !== lastBgKey) {
        lastBgKey = nextKey;
        bgLayerEl.style.setProperty('background-image', `url("${config.ytBgImage}")`, 'important');
        bgLayerEl.style.setProperty('opacity', String(config.ytBgOpacity ?? 0.35), 'important');
        bgLayerEl.style.setProperty('filter', `blur(${config.ytBgBlur ?? 4}px)`, 'important');
      }
    } else {
      lastBgKey = '';
      root.classList.remove('ad-dock-custom-bg');
      if (bgLayerEl && bgLayerEl.parentNode) {
        bgLayerEl.parentNode.removeChild(bgLayerEl);
        bgLayerEl = null;
      }
    }

    if (miniDockEl && window.AdDockShared) {
      window.AdDockShared.applyDockAppearance(miniDockEl, config);
    }
  }

  function formatCompactNumber(num) {
    if (!Number.isFinite(num)) return '';
    if (num >= 1_000_000) return `${(num / 1_000_000).toFixed(1).replace(/\.0$/, '')}M`;
    if (num >= 1_000) return `${(num / 1_000).toFixed(1).replace(/\.0$/, '')}K`;
    return String(num);
  }

  function findVisibleDislikeButton() {
    const selectors = [
      'ytd-watch-metadata dislike-button-view-model button',
      'ytd-watch-metadata #segmented-dislike-button button',
      '#above-the-fold dislike-button-view-model button',
      '#below dislike-button-view-model button',
      'dislike-button-view-model button',
      '#segmented-dislike-button button',
      'ytd-watch-metadata button[aria-label*="no me gusta" i]',
      'ytd-watch-metadata button[aria-label*="dislike" i]',
      'button[aria-label*="no me gusta" i]',
      'button[aria-label*="dislike" i]'
    ];
    for (const sel of selectors) {
      const list = document.querySelectorAll(sel);
      for (let i = 0; i < list.length; i++) {
        const b = list[i];
        if (b && b.getBoundingClientRect().width > 0) {
          return b;
        }
      }
    }
    return null;
  }

  async function updateDislikeButton(force = false) {
    if (!config.enabled || !config.returnDislike) {
      document.querySelectorAll('.ad-dock-dislike-count').forEach((el) => el.remove());
      return;
    }

    const now = Date.now();
    if (!force && now - lastDislikeCheckAt < 1000) return;
    lastDislikeCheckAt = now;

    const vid = getYouTubeVideoId();
    if (!vid) return;

    if (vid !== lastDislikeVideoId) {
      lastDislikeVideoId = vid;
      lastDislikeCount = null;
      dislikeFetching = true;
      try {
        const res = await chrome.runtime.sendMessage({ type: 'FETCH_DISLIKES', videoId: vid });
        if (res && res.ok && res.data && lastDislikeVideoId === vid) {
          lastDislikeCount = res.data.dislikes;
        }
      } catch (_) {}
      dislikeFetching = false;
    } else if (lastDislikeCount === null && !dislikeFetching) {
      dislikeFetching = true;
      try {
        const res = await chrome.runtime.sendMessage({ type: 'FETCH_DISLIKES', videoId: vid });
        if (res && res.ok && res.data && lastDislikeVideoId === vid) {
          lastDislikeCount = res.data.dislikes;
        }
      } catch (_) {}
      dislikeFetching = false;
    }

    if (lastDislikeCount === null) return;

    const btn = findVisibleDislikeButton();
    if (!btn) return;

    let label = btn.querySelector('.ad-dock-dislike-count');
    if (!label) {
      label = document.createElement('span');
      label.className = 'ad-dock-dislike-count';
      btn.appendChild(label);
    }
    const formatted = formatCompactNumber(lastDislikeCount);
    if (label.textContent !== formatted) {
      label.textContent = formatted;
    }
  }

  // Load configuration from storage
  async function loadConfig() {
    try {
      const stored = await chrome.storage.local.get(Object.keys(config));
      config = { ...config, ...stored };
      applyYouTubeAesthetics();
      if (config.enabled && config.cleanUrls && window.AdDockShared) {
        window.AdDockShared.cleanTrackingParams();
      }
    } catch (e) {
      console.warn('[AdDock] Failed to read settings:', e);
    }
  }

  // Listen for configuration updates
  chrome.storage.onChanged.addListener((changes, areaName) => {
    if (areaName === 'local') {
      for (const key of Object.keys(config)) {
        if (changes[key] !== undefined) {
          config[key] = changes[key].newValue;
        }
      }
      applyYouTubeAesthetics();
      if (!config.enabled && isAdActive) {
        onAdEnded();
      }
    }
  });

  // Create or get the floating mini-dock element
  function getOrCreateMiniDock() {
    if (miniDockEl && document.body.contains(miniDockEl)) {
      return miniDockEl;
    }

    const dock = document.createElement('div');
    dock.id = 'ad-minimizer-dock';
    dock.innerHTML = `
      <div class="ad-dock-header">
        <div class="ad-dock-title-group">
          <div class="ad-dock-icon">AD</div>
          <span class="ad-dock-title">AdDock - Anuncio Minimizado</span>
        </div>
        <button class="ad-dock-close" title="Ocultar dock" aria-label="Ocultar">×</button>
      </div>
      <div class="ad-dock-badges">
        <span class="ad-dock-badge speed"><span class="ad-dock-pulse"></span> 16x Velocidad</span>
        <span class="ad-dock-badge muted">Silenciado</span>
        <span class="ad-dock-badge site">YouTube</span>
      </div>
      <div class="ad-dock-info">
        El anuncio se reproduce en segundo plano para evitar detección anti-bloqueo.
      </div>
      <div class="ad-dock-progress-bg">
        <div class="ad-dock-progress-bar"></div>
      </div>
    `;

    dock.querySelector('.ad-dock-close').addEventListener('click', () => {
      dock.classList.add('hidden');
    });

    document.body.appendChild(dock);
    miniDockEl = dock;
    if (window.AdDockShared) {
      window.AdDockShared.applyDockAppearance(dock, config);
      window.AdDockShared.makeDockDraggable(dock);
    }
    return dock;
  }

  // Create or get the stealth cover over the main player
  function getOrCreateStealthCover(player) {
    if (stealthCoverEl && player.contains(stealthCoverEl)) {
      return stealthCoverEl;
    }

    const cover = document.createElement('div');
    cover.className = 'ad-stealth-cover';
    cover.innerHTML = `
      <div class="ad-stealth-spinner"></div>
      <div class="ad-stealth-title">Optimizando reproducción...</div>
      <div class="ad-stealth-subtitle">
        Anuncio minimizado en la esquina inferior y silenciado. Tu video comenzará inmediatamente sin avisos de bloqueo.
      </div>
    `;

    player.appendChild(cover);
    stealthCoverEl = cover;
    return cover;
  }

  // Detect whether YouTube is currently playing an ad
  function isYouTubeAdShowing(player) {
    if (!player) return false;

    // Check standard ad classes on #movie_player
    if (player.classList.contains('ad-showing') || player.classList.contains('ad-interrupting')) {
      return true;
    }

    // Check presence of ad containers with active elements
    const adContainer = player.querySelector('.video-ads.ytp-ad-module');
    if (adContainer && adContainer.children.length > 0) {
      return true;
    }

    // Check overlay or preview indicators
    if (player.querySelector('.ytp-ad-player-overlay, .ytp-ad-preview-container, .ytp-ad-text')) {
      return true;
    }

    return false;
  }

  function getYouTubeVideoId() {
    try {
      const params = new URLSearchParams(window.location.search);
      const v = params.get('v');
      if (v) return v;
      const m = window.location.pathname.match(/\/shorts\/([a-zA-Z0-9_-]+)/);
      if (m) return m[1];
    } catch (_) {}
    return '';
  }

  function startParallelPlayback(player, video) {
    const vid = getYouTubeVideoId() || lastMainVideoId;
    if (!vid) {
      getOrCreateStealthCover(player);
      return;
    }

    const startSec = Math.max(0, Math.floor(lastMainVideoTime || 0));
    parallelBaseTime = startSec;
    parallelStartedAt = Date.now();

    // Visually extract the real ad <video> into a tiny corner window
    if (video) {
      video.classList.add('ad-dock-extracted-ad');
    }

    if (!extractedLabelEl) {
      const label = document.createElement('div');
      label.className = 'ad-dock-extracted-label';
      label.textContent = 'Anuncio en silencio (16x)';
      document.body.appendChild(label);
      extractedLabelEl = label;
    }

    if (!parallelContainerEl) {
      const container = document.createElement('div');
      container.id = 'ad-dock-parallel-container';
      const iframe = document.createElement('iframe');
      iframe.allow = 'autoplay; encrypted-media; picture-in-picture';
      iframe.allowFullscreen = true;
      iframe.referrerPolicy = 'strict-origin-when-cross-origin';
      iframe.src = `https://www.youtube.com/embed/${encodeURIComponent(vid)}?autoplay=1&start=${startSec}&rel=0&enablejsapi=1&origin=${encodeURIComponent(window.location.origin)}`;
      container.appendChild(iframe);
      player.appendChild(container);
      parallelContainerEl = container;

      // Tell YouTube embed iframe to listen for errors (e.g. 150/152 copyright embed block)
      const onEmbedMsg = (ev) => {
        if (!ev.origin || !ev.origin.includes('youtube.com')) return;
        try {
          const msg = typeof ev.data === 'string' ? JSON.parse(ev.data) : ev.data;
          if (msg && (msg.event === 'onError' || (msg.info && msg.info.playerState === -1 && msg.info.errorCode))) {
            // Copyrighted music / blocked embed -> seamlessly fall back to stealth cover
            window.removeEventListener('message', onEmbedMsg);
            if (parallelContainerEl && parallelContainerEl.parentNode) {
              parallelContainerEl.parentNode.removeChild(parallelContainerEl);
              parallelContainerEl = null;
            }
            if (video) video.classList.remove('ad-dock-extracted-ad');
            if (extractedLabelEl && extractedLabelEl.parentNode) {
              extractedLabelEl.parentNode.removeChild(extractedLabelEl);
              extractedLabelEl = null;
            }
            if (isAdActive) {
              if (config.showMiniDock) {
                const dock = getOrCreateMiniDock();
                dock.classList.remove('ad-dock-skipping');
                dock.classList.remove('hidden');
              }
              getOrCreateStealthCover(player);
            }
          }
        } catch (_) {}
      };
      window.addEventListener('message', onEmbedMsg);
      iframe.addEventListener('load', () => {
        try {
          iframe.contentWindow?.postMessage(JSON.stringify({ event: 'listening', id: 1 }), '*');
        } catch (_) {}
      });
    }
  }

  function stopParallelPlayback(video) {
    if (video) {
      video.classList.remove('ad-dock-extracted-ad');
      if (parallelStartedAt > 0) {
        const elapsed = (Date.now() - parallelStartedAt) / 1000;
        const targetTime = parallelBaseTime + elapsed;
        setTimeout(() => {
          try {
            if (video && isFinite(targetTime) && targetTime > 1) {
              video.currentTime = targetTime;
            }
          } catch (_) {}
        }, 120);
      }
    }
    parallelStartedAt = 0;

    if (parallelContainerEl && parallelContainerEl.parentNode) {
      parallelContainerEl.parentNode.removeChild(parallelContainerEl);
    }
    parallelContainerEl = null;

    if (extractedLabelEl && extractedLabelEl.parentNode) {
      extractedLabelEl.parentNode.removeChild(extractedLabelEl);
    }
    extractedLabelEl = null;
  }

  // Main ad handling routine
  function handleAdState(player, video) {
    if (!config.enabled) return;

    const isAd = isYouTubeAdShowing(player);

    if (isAd) {
      if (!isAdActive) {
        // Transition: Regular video -> Ad started
        isAdActive = true;
        savedVolume = video.volume;
        savedMuted = video.muted;

        if (config.parallelPlayback) {
          startParallelPlayback(player, video);
        } else {
          if (config.showMiniDock) {
            const dock = getOrCreateMiniDock();
            dock.classList.remove('ad-dock-skipping');
            dock.classList.remove('hidden');
          }
          getOrCreateStealthCover(player);
        }

        if (config.tabMute) {
          try { chrome.runtime.sendMessage({ type: 'TAB_MUTE_SET', muted: true }); } catch (_) {}
        }
      }

      // 1. Mute ad audio instantly
      if (config.muteAds) {
        if (!video.muted || video.volume > 0) {
          video.muted = true;
          video.volume = 0;
        }
      }

      // 2. Accelerate ad to 16x speed
      if (config.hyperSpeed) {
        if (video.playbackRate < 16) {
          video.playbackRate = 16.0;
        }
      }

      // 3. Fast-forward / auto-skip unskippable ads if duration is known
      if (isFinite(video.duration) && video.duration > 0 && video.currentTime < video.duration - 0.2) {
        try {
          // Attempt jump towards end so it completes in milliseconds
          video.currentTime = video.duration - 0.1;
        } catch (_) {}
      }

      // 4. Auto-click Skip Ad buttons
      if (config.autoSkip) {
        clickSkipButtons(player);
      }

      // 5. Close any banner or overlay ads
      closeOverlayBanners(player);

    } else if (isAdActive) {
      // Transition: Ad finished -> Regular video resumes
      onAdEnded(player, video);
    } else if (video && !video.paused && isFinite(video.currentTime)) {
      lastMainVideoTime = video.currentTime;
      const vid = getYouTubeVideoId();
      if (vid) lastMainVideoId = vid;
    }
  }

  // Clean up when ad finishes
  function onAdEnded(player, video) {
    isAdActive = false;

    if (!player) player = document.getElementById('movie_player');
    if (!video && player) video = player.querySelector('video');

    stopParallelPlayback(video);

    if (config.tabMute) {
      try { chrome.runtime.sendMessage({ type: 'TAB_MUTE_SET', muted: false }); } catch (_) {}
    }

    if (video) {
      // Restore user audio settings
      if (config.muteAds) {
        video.muted = savedMuted;
        video.volume = savedVolume;
      }
      // Restore normal playback speed
      video.playbackRate = 1.0;
    }

    // Remove player stealth cover with motion exit
    if (stealthCoverEl && stealthCoverEl.parentNode) {
      const coverToRemove = stealthCoverEl;
      stealthCoverEl = null;
      coverToRemove.classList.add('ad-dock-cover-exit');
      setTimeout(() => {
        if (coverToRemove.parentNode) {
          coverToRemove.parentNode.removeChild(coverToRemove);
        }
      }, 250);
    }

    // Animate mini dock skip-out before hiding
    if (miniDockEl && !miniDockEl.classList.contains('hidden')) {
      const dockRef = miniDockEl;
      dockRef.classList.add('ad-dock-skipping');
      setTimeout(() => {
        if (!isAdActive) {
          dockRef.classList.add('hidden');
          dockRef.classList.remove('ad-dock-skipping');
        }
      }, 280);
    }

    // Send notification to background service worker for stats
    try {
      chrome.runtime.sendMessage({
        type: 'AD_PROCESSED',
        site: 'YouTube',
        duration: 15
      });
    } catch (_) {}
  }

  // Click any available skip button variant
  function clickSkipButtons(player) {
    const skipSelectors = [
      '.ytp-skip-ad-button',
      '.ytp-ad-skip-button-modern',
      '.ytp-ad-skip-button',
      'button.ytp-ad-skip-button-text',
      '.ytp-ad-preview-container button',
      'button[id^="skip-button"]'
    ];

    for (const selector of skipSelectors) {
      const btn = player.querySelector(selector) || document.querySelector(selector);
      if (btn && typeof btn.click === 'function') {
        btn.click();
        break;
      }
    }
  }

  // Close overlay banners/promos that popup over the video
  function closeOverlayBanners(player) {
    const closeButtons = player.querySelectorAll('.ytp-ad-overlay-close-button, .ytp-ad-image-overlay button');
    closeButtons.forEach(btn => {
      if (typeof btn.click === 'function') {
        btn.click();
      }
    });

    // Also close YouTube anti-adblock prompt dialogs if any appear
    const dialogs = document.querySelectorAll('ytd-popup-container yt-confirm-dialog-renderer, tp-yt-paper-dialog');
    dialogs.forEach(dialog => {
      const dismissBtn = dialog.querySelector('yt-button-shape button');
      if (dismissBtn && typeof dismissBtn.click === 'function') {
        dismissBtn.click();
      }
    });
  }

  // Initialize watchers (low-overhead, no page-wide mutation storms)
  async function init() {
    await loadConfig();

    let observedPlayer = null;
    let playerObserver = null;

    const attachPlayerObserver = (player) => {
      if (!player || player === observedPlayer) return;
      observedPlayer = player;
      if (playerObserver) playerObserver.disconnect();
      playerObserver = new MutationObserver(() => {
        const video = player.querySelector('video.html5-main-video') || player.querySelector('video');
        if (video) handleAdState(player, video);
      });
      playerObserver.observe(player, {
        attributes: true,
        attributeFilter: ['class']
      });
    };

    const loop = () => {
      if (config.enabled && config.ytBgImage && (!bgLayerEl || !document.body?.contains(bgLayerEl))) {
        applyYouTubeAesthetics();
      }
      updateDislikeButton(false);

      const player = document.getElementById('movie_player') || document.querySelector('.html5-video-player');
      if (player) {
        attachPlayerObserver(player);
        const video = player.querySelector('video.html5-main-video') || player.querySelector('video');
        if (video) {
          handleAdState(player, video);
        }
      }
    };

    enforcementTimer = setInterval(loop, 220);

    window.addEventListener('yt-navigate-finish', () => {
      if (config.enabled && config.cleanUrls && window.AdDockShared) {
        window.AdDockShared.cleanTrackingParams();
      }
      updateDislikeButton(true);
    });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();

