// AdDock - Pop-up & Redirect Guard (MAIN world, active only when dataset.adDockGuard === '1')
(function () {
  'use strict';

  const AD_POPUP_REGEX = /doubleclick|googlesyndication|popads|popcash|exoclick|propellerads|adsterra|adnxs|clickadu|hilltopads|trafficjunky|juicyads|adserver|outbrain|taboola/i;
  const originalOpen = window.open;

  window.open = function (url, target, features) {
    const isActive = document.documentElement && document.documentElement.dataset.adDockGuard === '1';
    if (isActive) {
      const urlStr = String(url || '');
      let isCrossOrigin = false;
      try {
        if (urlStr && urlStr !== 'about:blank') {
          const parsed = new URL(urlStr, window.location.href);
          isCrossOrigin = parsed.hostname !== window.location.hostname;
        }
      } catch (_) {}

      if (!urlStr || urlStr === 'about:blank' || AD_POPUP_REGEX.test(urlStr) || isCrossOrigin) {
        try {
          window.dispatchEvent(new CustomEvent('adDockPopupBlocked', { detail: { url: urlStr } }));
        } catch (_) {}
        return {
          closed: true,
          focus: function () {},
          blur: function () {},
          close: function () {},
          location: { href: urlStr }
        };
      }
    }

    return originalOpen.apply(window, arguments);
  };
})();
