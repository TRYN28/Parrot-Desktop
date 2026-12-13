// AdDock - Generic Web Content Script (v1.2.0)
// Inactive by default: only runs on websites explicitly activated by the user

(function () {
  'use strict';

  let config = {
    enabled: true,
    hyperSpeed: true,
    muteAds: true,
    autoSkip: true,
    showMiniDock: true,
    blockPopups: true,
    cleanCookies: true,
    tabMute: false,
    cleanUrls: false,
    theme: 'slate',
    accent: 'sage',
    compactDock: false,
    dockOpacity: 0.94,
    dockBlur: 14,
    dockPosition: null,
    enabledSites: {},
    customSelectors: {}
  };

  const currentHost = window.location.hostname.toLowerCase().replace(/^www\./, '');
  const COSMETIC_CLASS = 'ad-dock-cosmetic-hidden';
  const UNLOCK_CLASS = 'ad-dock-unlock-scroll';

  const COSMETIC_SELECTORS = [
    'ins.adsbygoogle',
    '.adsbygoogle',
    '[id^="google_ads_iframe"]',
    'iframe[src*="doubleclick.net"]',
    'iframe[src*="googlesyndication.com"]',
    '[data-ad="true"]',
    '[data-ad-slot]',
    '[class*="ad-banner" i]',
    '[id*="ad-banner" i]'
  ].join(',');

  const COOKIE_SELECTORS = [
    '#onetrust-banner-sdk',
    '#onetrust-consent-sdk',
    '#CybotCookiebotDialog',
    '.qc-cmp2-container',
    '.fc-consent-root',
    '[id*="cookie-banner" i]',
    '[class*="cookie-banner" i]',
    '[class*="cookie-consent" i]',
    '[id*="cookie-notice" i]',
    '[class*="cookie-notice" i]',
    '[aria-label*="cookie" i][role="dialog"]'
  ].join(',');

  let activeAdVideos = new Set();
  let hiddenElements = new Set();
  let miniDockEl = null;

  // Picker state
  let isPicking = false;
  let hoveredEl = null;
  let pickerBannerEl = null;

  function isSiteActive() {
    return Boolean(config.enabled && config.enabledSites && config.enabledSites[currentHost]);
  }

  function syncGuardFlag() {
    if (!document.documentElement) return;
    document.documentElement.dataset.adDockGuard = (isSiteActive() && config.blockPopups) ? '1' : '0';
  }

  async function loadConfig() {
    try {
      const stored = await chrome.storage.local.get(Object.keys(config));
      config = { ...config, ...stored };
      syncGuardFlag();
      if (miniDockEl && window.AdDockShared) {
        window.AdDockShared.applyDockAppearance(miniDockEl, config);
      }
    } catch (_) {}
  }

  function cleanupSiteEffects() {
    syncGuardFlag();
    activeAdVideos.forEach((media) => {
      try {
        if (config.muteAds) {
          media.muted = media._adDockOriginalMuted || false;
          media.volume = media._adDockOriginalVolume !== undefined ? media._adDockOriginalVolume : 1;
        }
        media.playbackRate = 1.0;
      } catch (_) {}
    });
    activeAdVideos.clear();

    hiddenElements.forEach((el) => {
      try {
        el.classList.remove(COSMETIC_CLASS);
      } catch (_) {}
    });
    hiddenElements.clear();

    if (document.documentElement) document.documentElement.classList.remove(UNLOCK_CLASS);
    if (document.body) document.body.classList.remove(UNLOCK_CLASS);

    if (miniDockEl) {
      miniDockEl.classList.add('hidden');
    }
  }

  chrome.storage.onChanged.addListener((changes, areaName) => {
    if (areaName === 'local') {
      for (const key of Object.keys(config)) {
        if (changes[key] !== undefined) {
          config[key] = changes[key].newValue;
        }
      }
      syncGuardFlag();
      if (miniDockEl && window.AdDockShared) {
        window.AdDockShared.applyDockAppearance(miniDockEl, config);
      }
      if (!isSiteActive()) {
        cleanupSiteEffects();
      } else {
        checkAll();
      }
    }
  });

  window.addEventListener('adDockPopupBlocked', () => {
    if (!isSiteActive()) return;
    try {
      chrome.runtime.sendMessage({
        type: 'AD_PROCESSED',
        site: currentHost,
        duration: 5
      });
    } catch (_) {}
  });

  function getOrCreateMiniDock(siteName) {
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
        <span class="ad-dock-badge muted"><span class="ad-dock-pulse"></span> Silenciado</span>
        <span class="ad-dock-badge speed">Acelerado</span>
        <span class="ad-dock-badge site">${siteName || 'Web'}</span>
      </div>
      <div class="ad-dock-info">
        Anuncio detectado, minimizado y silenciado en este sitio activado.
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

  function isMediaAd(media) {
    if (!media) return false;

    let current = media;
    let depth = 0;
    const adClassRegex = /ad-|ad_|advertisement|preroll|midroll|vjs-ad-|ima-ad|sponsor/i;

    while (current && current !== document.body && depth < 6) {
      const id = current.id || '';
      const className = typeof current.className === 'string' ? current.className : '';

      if (adClassRegex.test(id) || adClassRegex.test(className)) {
        return true;
      }

      if (current.getAttribute('data-ad') === 'true' || current.getAttribute('data-role') === 'ad') {
        return true;
      }

      current = current.parentElement;
      depth++;
    }

    const src = media.currentSrc || media.src || '';
    if (/doubleclick|googlesyndication|adnxs|ad-delivery|adserver/i.test(src)) {
      return true;
    }

    return false;
  }

  function hideElementsBySelector(selectorStr, trackCount) {
    if (!selectorStr) return;
    try {
      const candidates = document.querySelectorAll(selectorStr);
      let newlyHidden = 0;
      candidates.forEach((el) => {
        if (
          el !== document.documentElement &&
          el !== document.body &&
          !el.classList.contains(COSMETIC_CLASS) &&
          !el.closest('#ad-minimizer-dock') &&
          !el.closest('#ad-dock-picker-banner')
        ) {
          el.classList.add(COSMETIC_CLASS);
          hiddenElements.add(el);
          newlyHidden++;
        }
      });
      if (trackCount && newlyHidden > 0) {
        try {
          chrome.runtime.sendMessage({
            type: 'AD_PROCESSED',
            site: currentHost,
            duration: 5 * newlyHidden
          });
        } catch (_) {}
      }
    } catch (_) {}
  }

  let lastHeavyScanAt = 0;

  function neutralizeInvisibleOverlays() {
    if (!config.blockPopups || !document.body) return;
    try {
      const vw = window.innerWidth || 1000;
      const vh = window.innerHeight || 700;
      const fixedEls = document.body.children;
      for (let i = 0; i < fixedEls.length; i++) {
        const el = fixedEls[i];
        if (
          el.classList.contains(COSMETIC_CLASS) ||
          el.id === 'ad-minimizer-dock' ||
          el.id === 'ad-dock-picker-banner'
        ) {
          continue;
        }
        const style = window.getComputedStyle(el);
        if (style.position !== 'fixed') continue;
        const z = parseInt(style.zIndex, 10);
        if (!Number.isFinite(z) || z < 9999) continue;

        const rect = el.getBoundingClientRect();
        if (rect.width >= vw * 0.75 && rect.height >= vh * 0.75) {
          const isTransparent =
            style.opacity === '0' ||
            style.backgroundColor === 'rgba(0, 0, 0, 0)' ||
            style.backgroundColor === 'transparent';
          if (isTransparent && !el.querySelector('video') && el.innerText.trim() === '') {
            el.classList.add(COSMETIC_CLASS);
            hiddenElements.add(el);
          }
        }
      }
    } catch (_) {}
  }

  function cleanCookieWalls() {
    if (!config.cleanCookies) return;
    hideElementsBySelector(COOKIE_SELECTORS, false);

    try {
      const htmlStyle = window.getComputedStyle(document.documentElement);
      const bodyStyle = document.body ? window.getComputedStyle(document.body) : null;
      if (htmlStyle.overflow === 'hidden' || htmlStyle.overflowY === 'hidden') {
        document.documentElement.classList.add(UNLOCK_CLASS);
      }
      if (bodyStyle && (bodyStyle.overflow === 'hidden' || bodyStyle.overflowY === 'hidden')) {
        document.body.classList.add(UNLOCK_CLASS);
      }
    } catch (_) {}
  }

  function checkMedia() {
    const mediaList = document.querySelectorAll('video, audio');
    let hasAd = false;

    mediaList.forEach((media) => {
      if (isMediaAd(media)) {
        hasAd = true;

        if (!activeAdVideos.has(media)) {
          activeAdVideos.add(media);
          media._adDockOriginalVolume = media.volume;
          media._adDockOriginalMuted = media.muted;

          if (config.showMiniDock) {
            const dock = getOrCreateMiniDock(currentHost);
            dock.classList.remove('ad-dock-skipping');
            dock.classList.remove('hidden');
          }
          if (config.tabMute) {
            try { chrome.runtime.sendMessage({ type: 'TAB_MUTE_SET', muted: true }); } catch (_) {}
          }

          try {
            chrome.runtime.sendMessage({
              type: 'AD_PROCESSED',
              site: currentHost,
              duration: 15
            });
          } catch (_) {}
        }

        if (config.muteAds) {
          media.muted = true;
          media.volume = 0;
        }

        if (config.hyperSpeed) {
          try {
            media.playbackRate = 8.0;
          } catch (_) {}
        }

        if (config.autoSkip) {
          const skipBtn = document.querySelector(
            'button[class*="skip" i], .videoAdUiSkipButton, [aria-label*="skip" i], [aria-label*="saltar" i]'
          );
          if (skipBtn && typeof skipBtn.click === 'function') {
            skipBtn.click();
          }
        }
      } else if (activeAdVideos.has(media)) {
        activeAdVideos.delete(media);
        if (config.muteAds) {
          media.muted = media._adDockOriginalMuted || false;
          media.volume = media._adDockOriginalVolume !== undefined ? media._adDockOriginalVolume : 1;
        }
        media.playbackRate = 1.0;
      }
    });

    if (!hasAd && miniDockEl && !miniDockEl.classList.contains('hidden')) {
      if (config.tabMute) {
        try { chrome.runtime.sendMessage({ type: 'TAB_MUTE_SET', muted: false }); } catch (_) {}
      }
      const dockRef = miniDockEl;
      dockRef.classList.add('ad-dock-skipping');
      setTimeout(() => {
        if (activeAdVideos.size === 0) {
          dockRef.classList.add('hidden');
          dockRef.classList.remove('ad-dock-skipping');
        }
      }, 280);
    }
  }

  function checkAll() {
    if (!isSiteActive()) {
      return;
    }

    const now = Date.now();
    if (now - lastHeavyScanAt >= 2000) {
      lastHeavyScanAt = now;
      if (config.cleanUrls && window.AdDockShared) {
        window.AdDockShared.cleanTrackingParams();
      }
      hideElementsBySelector(COSMETIC_SELECTORS, true);
      const siteCustom = config.customSelectors && config.customSelectors[currentHost];
      if (Array.isArray(siteCustom) && siteCustom.length > 0) {
        hideElementsBySelector(siteCustom.join(','), false);
      }
      cleanCookieWalls();
      neutralizeInvisibleOverlays();
    }

    checkMedia();
  }

  // Visual Element Picker
  function buildCssSelector(el) {
    if (!el || el.nodeType !== 1) return '';
    if (el.id && /^[a-zA-Z][\w-]*$/.test(el.id)) {
      return `#${CSS.escape(el.id)}`;
    }

    const parts = [];
    let curr = el;
    let depth = 0;
    while (curr && curr.nodeType === 1 && curr !== document.body && curr !== document.documentElement && depth < 4) {
      let part = curr.tagName.toLowerCase();
      if (curr.classList && curr.classList.length > 0) {
        const cleanClasses = Array.from(curr.classList)
          .filter((c) => c !== 'ad-dock-picker-highlight' && c !== COSMETIC_CLASS && /^[a-zA-Z_-][\w-]*$/.test(c))
          .slice(0, 2);
        if (cleanClasses.length > 0) {
          part += '.' + cleanClasses.map((c) => CSS.escape(c)).join('.');
        }
      }
      const parent = curr.parentElement;
      if (parent) {
        const sameTag = Array.from(parent.children).filter((child) => child.tagName === curr.tagName);
        if (sameTag.length > 1) {
          const idx = sameTag.indexOf(curr) + 1;
          part += `:nth-of-type(${idx})`;
        }
      }
      parts.unshift(part);
      curr = curr.parentElement;
      depth++;
    }
    return parts.join(' > ');
  }

  function stopPicker() {
    isPicking = false;
    if (hoveredEl) {
      hoveredEl.classList.remove('ad-dock-picker-highlight');
      hoveredEl = null;
    }
    if (pickerBannerEl && pickerBannerEl.parentNode) {
      pickerBannerEl.parentNode.removeChild(pickerBannerEl);
    }
    pickerBannerEl = null;
    document.removeEventListener('mousemove', onPickerMouseMove, true);
    document.removeEventListener('click', onPickerClick, true);
    document.removeEventListener('keydown', onPickerKeyDown, true);
  }

  function onPickerMouseMove(e) {
    if (!isPicking) return;
    const target = e.target;
    if (!target || target.closest('#ad-dock-picker-banner') || target.closest('#ad-minimizer-dock')) {
      return;
    }
    if (hoveredEl && hoveredEl !== target) {
      hoveredEl.classList.remove('ad-dock-picker-highlight');
    }
    hoveredEl = target;
    hoveredEl.classList.add('ad-dock-picker-highlight');
  }

  async function onPickerClick(e) {
    if (!isPicking) return;
    const target = e.target;
    if (target && target.closest('#ad-dock-picker-banner')) {
      return;
    }
    e.preventDefault();
    e.stopPropagation();

    if (!target || target === document.body || target === document.documentElement) {
      stopPicker();
      return;
    }

    target.classList.remove('ad-dock-picker-highlight');
    const selector = buildCssSelector(target);
    stopPicker();

    if (!selector) return;

    try {
      const data = await chrome.storage.local.get(['enabledSites', 'customSelectors']);
      const nextSites = { ...(data.enabledSites || {}), [currentHost]: true };
      const nextSelectors = { ...(data.customSelectors || {}) };
      const list = Array.isArray(nextSelectors[currentHost]) ? [...nextSelectors[currentHost]] : [];
      if (!list.includes(selector)) {
        list.push(selector);
      }
      nextSelectors[currentHost] = list;

      await chrome.storage.local.set({
        enabledSites: nextSites,
        customSelectors: nextSelectors
      });
      await chrome.runtime.sendMessage({ type: 'SYNC_RULES' });

      hideElementsBySelector(selector, true);
    } catch (_) {}
  }

  function onPickerKeyDown(e) {
    if (e.key === 'Escape') {
      e.preventDefault();
      stopPicker();
    }
  }

  function startPicker() {
    if (isPicking) return;
    isPicking = true;

    const banner = document.createElement('div');
    banner.id = 'ad-dock-picker-banner';
    banner.innerHTML = `
      <span>Haz clic en cualquier elemento para ocultarlo en ${currentHost} (Esc para cancelar)</span>
      <button type="button">Cancelar</button>
    `;
    banner.querySelector('button').addEventListener('click', (e) => {
      e.stopPropagation();
      stopPicker();
    });
    document.body.appendChild(banner);
    pickerBannerEl = banner;

    document.addEventListener('mousemove', onPickerMouseMove, true);
    document.addEventListener('click', onPickerClick, true);
    document.addEventListener('keydown', onPickerKeyDown, true);
  }

  chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
    if (message && message.type === 'START_ELEMENT_PICKER') {
      startPicker();
      sendResponse({ ok: true });
    }
  });

  async function init() {
    await loadConfig();
    if (isSiteActive()) {
      checkAll();
    }
    setInterval(checkAll, 500);
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
