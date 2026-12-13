// AdDock - Spotify Web Content Script
// Detects audio/video ads on Spotify Web, mutes them, and displays floating mini status

(function () {
  'use strict';

  let config = {
    enabled: true,
    muteAds: true,
    showMiniDock: true,
    tabMute: false,
    cleanUrls: false,
    theme: 'slate',
    accent: 'sage',
    compactDock: false,
    dockOpacity: 0.94,
    dockBlur: 14,
    dockPosition: null,
    enabledSites: {}
  };

  const currentHost = window.location.hostname.toLowerCase().replace(/^www\./, '');
  let isSpotifyAdActive = false;
  let savedVolume = 1;
  let miniDockEl = null;

  function isSiteActive() {
    return Boolean(config.enabled && config.enabledSites && config.enabledSites[currentHost]);
  }

  async function loadConfig() {
    try {
      const stored = await chrome.storage.local.get(Object.keys(config));
      config = { ...config, ...stored };
      if (miniDockEl && window.AdDockShared) {
        window.AdDockShared.applyDockAppearance(miniDockEl, config);
      }
    } catch (e) {
      console.warn('[AdDock Spotify] Failed to load config:', e);
    }
  }

  chrome.storage.onChanged.addListener((changes, areaName) => {
    if (areaName === 'local') {
      for (const key of Object.keys(config)) {
        if (changes[key] !== undefined) {
          config[key] = changes[key].newValue;
        }
      }
      if (miniDockEl && window.AdDockShared) {
        window.AdDockShared.applyDockAppearance(miniDockEl, config);
      }
      if (!isSiteActive() && isSpotifyAdActive) {
        onSpotifyAdEnded();
      }
    }
  });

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
          <span class="ad-dock-title">AdDock - Spotify Silenciado</span>
        </div>
        <button class="ad-dock-close" title="Ocultar dock" aria-label="Ocultar">×</button>
      </div>
      <div class="ad-dock-badges">
        <span class="ad-dock-badge muted"><span class="ad-dock-pulse"></span> Silenciado</span>
        <span class="ad-dock-badge site">Spotify Web</span>
      </div>
      <div class="ad-dock-info">
        Anuncio de Spotify silenciado. Tu música se reanudará automáticamente al terminar.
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

  // Check if Spotify is playing an advertisement
  function isSpotifyAd() {
    // 1. Check title element
    const titleEl = document.querySelector('[data-testid="context-item-info-title"], [data-testid="track-info-advertiser"]');
    if (titleEl) {
      const text = (titleEl.textContent || '').trim().toLowerCase();
      if (text.includes('advertisement') || text.includes('publicidad') || text === 'spotify') {
        return true;
      }
    }

    // 2. Check advertiser label
    if (document.querySelector('[data-testid="track-info-advertiser"]')) {
      return true;
    }

    // 3. Check now-playing widget links (standard songs have artist/album links; ads don't)
    const nowPlaying = document.querySelector('[data-testid="now-playing-widget"]');
    if (nowPlaying) {
      const artistLink = nowPlaying.querySelector('[data-testid="context-item-info-artist"] a');
      const trackLink = nowPlaying.querySelector('[data-testid="context-item-info-title"] a');
      const titleText = (nowPlaying.textContent || '').toLowerCase();

      if (titleText.includes('advertisement') || titleText.includes('publicidad')) {
        return true;
      }

      // If playing but no links and title indicates promo
      if (!artistLink && !trackLink && titleText.includes('spotify')) {
        return true;
      }
    }

    return false;
  }

  // Find all active media elements on page
  function getAllMediaElements() {
    return Array.from(document.querySelectorAll('audio, video'));
  }

  function handleSpotifyAdState() {
    if (!isSiteActive()) {
      if (isSpotifyAdActive) {
        onSpotifyAdEnded();
      }
      return;
    }

    const isAd = isSpotifyAd();

    if (isAd) {
      if (!isSpotifyAdActive) {
        isSpotifyAdActive = true;

        if (config.showMiniDock) {
          const dock = getOrCreateMiniDock();
          dock.classList.remove('ad-dock-skipping');
          dock.classList.remove('hidden');
        }
        if (config.tabMute) {
          try { chrome.runtime.sendMessage({ type: 'TAB_MUTE_SET', muted: true }); } catch (_) {}
        }
      }

      // Mute all audio/video elements
      if (config.muteAds) {
        const mediaElements = getAllMediaElements();
        mediaElements.forEach(el => {
          if (!el.muted || el.volume > 0) {
            el.muted = true;
            el.volume = 0;
          }
        });

        // Also check Spotify native mute button if still unmuted
        const muteBtn = document.querySelector('[data-testid="volume-bar-toggle-mute-button"]');
        if (muteBtn) {
          const label = (muteBtn.getAttribute('aria-label') || '').toLowerCase();
          // If label says "Mute" / "Silenciar", clicking it will mute
          if (label.includes('mute') && !label.includes('unmute') || label.includes('silenciar')) {
            muteBtn.click();
          }
        }
      }

      // Attempt clicking skip if enabled and available
      const nextBtn = document.querySelector('[data-testid="control-button-skip-forward"]');
      if (nextBtn && !nextBtn.disabled) {
        // Some ads allow clicking next
        // nextBtn.click();
      }

    } else if (isSpotifyAdActive) {
      onSpotifyAdEnded();
    }
  }

  function onSpotifyAdEnded() {
    isSpotifyAdActive = false;

    if (config.tabMute) {
      try { chrome.runtime.sendMessage({ type: 'TAB_MUTE_SET', muted: false }); } catch (_) {}
    }

    // Unmute media elements
    if (config.muteAds) {
      const mediaElements = getAllMediaElements();
      mediaElements.forEach(el => {
        el.muted = false;
        el.volume = 1;
      });

      // Restore native mute button if it is currently muted
      const muteBtn = document.querySelector('[data-testid="volume-bar-toggle-mute-button"]');
      if (muteBtn) {
        const label = (muteBtn.getAttribute('aria-label') || '').toLowerCase();
        if (label.includes('unmute') || label.includes('activar sonido') || label.includes('desactivar silencio')) {
          muteBtn.click();
        }
      }
    }

    if (miniDockEl && !miniDockEl.classList.contains('hidden')) {
      const dockRef = miniDockEl;
      dockRef.classList.add('ad-dock-skipping');
      setTimeout(() => {
        if (!isSpotifyAdActive) {
          dockRef.classList.add('hidden');
          dockRef.classList.remove('ad-dock-skipping');
        }
      }, 280);
    }

    try {
      chrome.runtime.sendMessage({
        type: 'AD_PROCESSED',
        site: 'Spotify',
        duration: 30
      });
    } catch (_) {}
  }

  async function init() {
    await loadConfig();

    setInterval(handleSpotifyAdState, 300);

    const observer = new MutationObserver(() => {
      requestAnimationFrame(handleSpotifyAdState);
    });

    observer.observe(document.documentElement, {
      childList: true,
      subtree: true,
      characterData: true
    });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();

