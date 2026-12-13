// AdDock Shared UI & Utility Helpers (v1.3.0)
(function () {
  'use strict';

  const TRACKING_PARAMS = [
    'utm_source',
    'utm_medium',
    'utm_campaign',
    'utm_term',
    'utm_content',
    'utm_id',
    'fbclid',
    'gclid',
    'dclid',
    'mc_cid',
    'mc_eid',
    'si',
    'pp'
  ];

  function applyDockAppearance(dock, config) {
    if (!dock || !config) return;
    dock.dataset.theme = config.theme || 'slate';
    dock.dataset.accent = config.accent || 'sage';

    const opacity = typeof config.dockOpacity === 'number' ? config.dockOpacity : 0.94;
    const blur = typeof config.dockBlur === 'number' ? config.dockBlur : 14;
    dock.style.setProperty('--dock-opacity', String(opacity));
    dock.style.setProperty('--dock-blur', `${blur}px`);

    if (config.compactDock) {
      dock.classList.add('ad-dock-compact');
    } else {
      dock.classList.remove('ad-dock-compact');
    }

    if (config.dockPosition && typeof config.dockPosition.left === 'number' && typeof config.dockPosition.top === 'number') {
      const maxX = Math.max(8, window.innerWidth - 160);
      const maxY = Math.max(8, window.innerHeight - 60);
      const left = Math.min(Math.max(8, config.dockPosition.left), maxX);
      const top = Math.min(Math.max(8, config.dockPosition.top), maxY);
      dock.style.setProperty('left', `${left}px`, 'important');
      dock.style.setProperty('top', `${top}px`, 'important');
      dock.style.setProperty('right', 'auto', 'important');
      dock.style.setProperty('bottom', 'auto', 'important');
    }
  }

  function makeDockDraggable(dock) {
    if (!dock || dock.dataset.draggableBound === '1') return;
    dock.dataset.draggableBound = '1';

    const header = dock.querySelector('.ad-dock-header');
    if (!header) return;

    header.style.setProperty('cursor', 'grab', 'important');

    let dragging = false;
    let offsetX = 0;
    let offsetY = 0;

    header.addEventListener('mousedown', (e) => {
      if (e.target && e.target.closest('.ad-dock-close')) return;
      dragging = true;
      const rect = dock.getBoundingClientRect();
      offsetX = e.clientX - rect.left;
      offsetY = e.clientY - rect.top;
      header.style.setProperty('cursor', 'grabbing', 'important');
      e.preventDefault();
    });

    window.addEventListener('mousemove', (e) => {
      if (!dragging) return;
      const maxX = Math.max(8, window.innerWidth - dock.offsetWidth - 8);
      const maxY = Math.max(8, window.innerHeight - dock.offsetHeight - 8);
      const left = Math.min(Math.max(8, e.clientX - offsetX), maxX);
      const top = Math.min(Math.max(8, e.clientY - offsetY), maxY);
      dock.style.setProperty('left', `${left}px`, 'important');
      dock.style.setProperty('top', `${top}px`, 'important');
      dock.style.setProperty('right', 'auto', 'important');
      dock.style.setProperty('bottom', 'auto', 'important');
    });

    window.addEventListener('mouseup', () => {
      if (!dragging) return;
      dragging = false;
      header.style.setProperty('cursor', 'grab', 'important');
      const rect = dock.getBoundingClientRect();
      try {
        chrome.storage.local.set({
          dockPosition: {
            left: Math.round(rect.left),
            top: Math.round(rect.top)
          }
        });
      } catch (_) {}
    });
  }

  function cleanTrackingParams() {
    try {
      const url = new URL(window.location.href);
      let changed = false;
      TRACKING_PARAMS.forEach((param) => {
        if (url.searchParams.has(param)) {
          url.searchParams.delete(param);
          changed = true;
        }
      });
      if (changed) {
        window.history.replaceState(null, '', url.toString());
      }
    } catch (_) {}
  }

  window.AdDockShared = {
    applyDockAppearance,
    makeDockDraggable,
    cleanTrackingParams
  };
})();
