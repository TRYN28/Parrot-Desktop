// AdDock Popup Controller (v1.3.0)

document.addEventListener('DOMContentLoaded', async () => {
  const toggleEnabled = document.getElementById('toggleEnabled');
  const toggleHyperSpeed = document.getElementById('toggleHyperSpeed');
  const toggleMuteAds = document.getElementById('toggleMuteAds');
  const toggleTabMute = document.getElementById('toggleTabMute');
  const toggleAutoSkip = document.getElementById('toggleAutoSkip');
  const toggleShowMiniDock = document.getElementById('toggleShowMiniDock');
  const toggleParallelPlayback = document.getElementById('toggleParallelPlayback');
  const toggleReturnDislike = document.getElementById('toggleReturnDislike');
  const toggleNetBlocking = document.getElementById('toggleNetBlocking');
  const toggleBlockPopups = document.getElementById('toggleBlockPopups');
  const toggleCleanCookies = document.getElementById('toggleCleanCookies');
  const toggleHideShorts = document.getElementById('toggleHideShorts');
  const toggleHideEndCards = document.getElementById('toggleHideEndCards');
  const toggleCleanUrls = document.getElementById('toggleCleanUrls');

  const btnPause15 = document.getElementById('btnPause15');
  const btnPause60 = document.getElementById('btnPause60');
  const masterDesc = document.getElementById('masterDesc');

  const statusPill = document.getElementById('statusPill');
  const statusText = document.getElementById('statusText');
  const statAdsCount = document.getElementById('statAdsCount');
  const statTimeSaved = document.getElementById('statTimeSaved');
  const btnResetStats = document.getElementById('btnResetStats');

  const siteDomainEl = document.getElementById('siteDomain');
  const btnToggleSite = document.getElementById('btnToggleSite');
  const btnPickElement = document.getElementById('btnPickElement');

  const tabBtnControl = document.getElementById('tabBtnControl');
  const tabBtnOptions = document.getElementById('tabBtnOptions');
  const tabBtnStyle = document.getElementById('tabBtnStyle');
  const tabBtnSites = document.getElementById('tabBtnSites');
  const panelControl = document.getElementById('panelControl');
  const panelOptions = document.getElementById('panelOptions');
  const panelStyle = document.getElementById('panelStyle');
  const panelSites = document.getElementById('panelSites');

  // Aesthetics
  const themeButtons = document.querySelectorAll('#themeSelector .seg-btn');
  const accentButtons = document.querySelectorAll('#accentSelector .swatch-btn');
  const toggleCompactDock = document.getElementById('toggleCompactDock');
  const rangeDockOpacity = document.getElementById('rangeDockOpacity');
  const rangeDockBlur = document.getElementById('rangeDockBlur');
  const valDockOpacity = document.getElementById('valDockOpacity');
  const valDockBlur = document.getElementById('valDockBlur');
  const btnResetDockPos = document.getElementById('btnResetDockPos');
  const toggleCinemaMode = document.getElementById('toggleCinemaMode');
  const toggleYtCustomPlayer = document.getElementById('toggleYtCustomPlayer');
  const btnPickYtBg = document.getElementById('btnPickYtBg');
  const btnClearYtBg = document.getElementById('btnClearYtBg');
  const ytBgFileInput = document.getElementById('ytBgFileInput');
  const rangeYtBgOpacity = document.getElementById('rangeYtBgOpacity');
  const rangeYtBgBlur = document.getElementById('rangeYtBgBlur');
  const valYtBgOpacity = document.getElementById('valYtBgOpacity');
  const valYtBgBlur = document.getElementById('valYtBgBlur');

  // Sites & Data
  const enabledSitesList = document.getElementById('enabledSitesList');
  const sitesCountLabel = document.getElementById('sitesCountLabel');
  const customSelectorsList = document.getElementById('customSelectorsList');
  const btnUndoSelector = document.getElementById('btnUndoSelector');
  const siteStatsList = document.getElementById('siteStatsList');
  const btnExportJson = document.getElementById('btnExportJson');
  const btnImportJson = document.getElementById('btnImportJson');
  const importFileInput = document.getElementById('importFileInput');
  const backupStatus = document.getElementById('backupStatus');

  // Motion ripple on all buttons
  document.addEventListener('pointerdown', (e) => {
    const btn = e.target.closest('button');
    if (!btn || btn.disabled) return;
    const rect = btn.getBoundingClientRect();
    const size = Math.max(rect.width, rect.height);
    const wave = document.createElement('span');
    wave.className = 'ad-ripple-wave';
    wave.style.width = `${size}px`;
    wave.style.height = `${size}px`;
    wave.style.left = `${e.clientX - rect.left - size / 2}px`;
    wave.style.top = `${e.clientY - rect.top - size / 2}px`;
    btn.appendChild(wave);
    setTimeout(() => wave.remove(), 460);
  });

  function pulseContainer(el) {
    if (!el) return;
    el.classList.remove('is-pulsing');
    void el.offsetWidth;
    el.classList.add('is-pulsing');
  }

  let activeTabId = null;
  let activeTabUrl = '';
  let currentHost = '';
  let isYouTubeSite = false;
  let enabledSites = {};
  let customSelectors = {};
  let siteStats = {};

  function normalizeHost(hostname) {
    return (hostname || '').toLowerCase().replace(/^www\./, '');
  }

  function isYouTubeDomain(host) {
    return host === 'youtube.com' || host.endsWith('.youtube.com') || host === 'youtu.be';
  }

  function switchTab(target) {
    const map = [
      [tabBtnControl, panelControl, 'control'],
      [tabBtnOptions, panelOptions, 'options'],
      [tabBtnStyle, panelStyle, 'style'],
      [tabBtnSites, panelSites, 'sites']
    ];
    map.forEach(([btn, panel, key]) => {
      const isActive = key === target;
      btn.classList.toggle('active', isActive);
      panel.classList.toggle('active', isActive);
      btn.setAttribute('aria-selected', isActive ? 'true' : 'false');
    });
  }

  tabBtnControl.addEventListener('click', () => switchTab('control'));
  if (tabBtnOptions) tabBtnOptions.addEventListener('click', () => switchTab('options'));
  tabBtnStyle.addEventListener('click', () => switchTab('style'));
  tabBtnSites.addEventListener('click', () => switchTab('sites'));

  function applyThemeUI(theme, accent) {
    document.body.dataset.theme = theme || 'slate';
    document.body.dataset.accent = accent || 'sage';
    themeButtons.forEach((b) => b.classList.toggle('active', b.dataset.theme === (theme || 'slate')));
    accentButtons.forEach((b) => b.classList.toggle('active', b.dataset.accent === (accent || 'sage')));
  }

  function animateCounter(el, targetVal, suffix = '') {
    const start = 0;
    const duration = 420;
    const t0 = performance.now();
    function frame(now) {
      const p = Math.min(1, (now - t0) / duration);
      const eased = 1 - Math.pow(1 - p, 3);
      const val = Math.round(start + (targetVal - start) * eased);
      el.textContent = suffix ? `${val}${suffix}` : String(val);
      if (p < 1) requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
  }

  function updateStatsUI(count, seconds) {
    if (count > 999) {
      statAdsCount.textContent = `${(count / 1000).toFixed(1)}k`;
    } else {
      animateCounter(statAdsCount, count);
    }

    if (seconds < 60) {
      animateCounter(statTimeSaved, seconds, 's');
    } else if (seconds < 3600) {
      animateCounter(statTimeSaved, Math.floor(seconds / 60), 'm');
    } else {
      statTimeSaved.textContent = `${(seconds / 3600).toFixed(1)}h`;
    }
  }

  async function detectActiveTab() {
    try {
      const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
      const activeTab = tabs && tabs[0];
      if (!activeTab || !activeTab.url) {
        siteDomainEl.textContent = 'Sin pestaña activa';
        btnToggleSite.textContent = 'No disponible';
        btnToggleSite.disabled = true;
        btnPickElement.disabled = true;
        return;
      }

      activeTabId = activeTab.id;
      activeTabUrl = activeTab.url;
      window.AdDockActiveTabUrl = activeTabUrl;
      const parsed = new URL(activeTab.url);
      if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
        siteDomainEl.textContent = 'Página del navegador';
        btnToggleSite.textContent = 'No aplica';
        btnToggleSite.disabled = true;
        btnPickElement.disabled = true;
        return;
      }

      currentHost = normalizeHost(parsed.hostname);
      isYouTubeSite = isYouTubeDomain(currentHost);
      siteDomainEl.textContent = currentHost;
      renderSiteButtons();
    } catch (_) {
      siteDomainEl.textContent = 'Sitio no detectado';
      btnToggleSite.textContent = 'No disponible';
      btnToggleSite.disabled = true;
      btnPickElement.disabled = true;
    }
  }

  function renderSiteButtons() {
    btnToggleSite.classList.remove('active', 'youtube-fixed');

    if (!currentHost) {
      btnToggleSite.disabled = true;
      btnPickElement.disabled = true;
      return;
    }

    if (isYouTubeSite) {
      btnToggleSite.textContent = 'Siempre activo';
      btnToggleSite.classList.add('youtube-fixed');
      btnToggleSite.disabled = true;
      btnPickElement.disabled = true;
    } else {
      const isSiteOn = Boolean(enabledSites[currentHost]);
      btnToggleSite.disabled = false;
      btnPickElement.disabled = false;
      if (isSiteOn) {
        btnToggleSite.textContent = 'Activo en este sitio';
        btnToggleSite.classList.add('active');
      } else {
        btnToggleSite.textContent = 'Activar en este sitio';
      }
    }
  }

  function renderEnabledSitesList() {
    const domains = Object.keys(enabledSites || {}).filter((d) => enabledSites[d]).sort();
    sitesCountLabel.textContent = domains.length === 1 ? '1 sitio' : `${domains.length} sitios`;

    if (domains.length === 0) {
      enabledSitesList.innerHTML = '<div class="empty-msg">Solo YouTube activo por defecto.</div>';
      return;
    }

    enabledSitesList.innerHTML = '';
    domains.forEach((domain) => {
      const customCount = Array.isArray(customSelectors[domain]) ? customSelectors[domain].length : 0;
      const row = document.createElement('div');
      row.className = 'list-row';

      const info = document.createElement('div');
      info.className = 'list-row-info';
      const nameEl = document.createElement('span');
      nameEl.className = 'list-row-name';
      nameEl.textContent = domain;
      const subEl = document.createElement('span');
      subEl.className = 'list-row-sub';
      subEl.textContent = customCount > 0 ? `${customCount} reglas personalizadas` : 'Protección activa';
      info.appendChild(nameEl);
      info.appendChild(subEl);

      const removeBtn = document.createElement('button');
      removeBtn.type = 'button';
      removeBtn.className = 'list-row-btn';
      removeBtn.textContent = 'Quitar';
      removeBtn.addEventListener('click', async () => {
        delete enabledSites[domain];
        await saveSetting('enabledSites', enabledSites);
        renderSiteButtons();
        renderEnabledSitesList();
      });

      row.appendChild(info);
      row.appendChild(removeBtn);
      enabledSitesList.appendChild(row);
    });
  }

  function renderCustomSelectorsList() {
    const rows = [];
    Object.entries(customSelectors || {}).forEach(([domain, list]) => {
      if (Array.isArray(list)) {
        list.forEach((selector, idx) => rows.push({ domain, selector, idx }));
      }
    });

    btnUndoSelector.disabled = rows.length === 0;

    if (rows.length === 0) {
      customSelectorsList.innerHTML = '<div class="empty-msg">Sin elementos ocultados manualmente.</div>';
      return;
    }

    customSelectorsList.innerHTML = '';
    rows.forEach(({ domain, selector, idx }) => {
      const row = document.createElement('div');
      row.className = 'list-row';

      const info = document.createElement('div');
      info.className = 'list-row-info';
      const nameEl = document.createElement('span');
      nameEl.className = 'list-row-name';
      nameEl.textContent = domain;
      const subEl = document.createElement('span');
      subEl.className = 'list-row-sub';
      subEl.textContent = selector;
      info.appendChild(nameEl);
      info.appendChild(subEl);

      const delBtn = document.createElement('button');
      delBtn.type = 'button';
      delBtn.className = 'list-row-btn';
      delBtn.textContent = '×';
      delBtn.title = 'Eliminar regla';
      delBtn.addEventListener('click', async () => {
        customSelectors[domain].splice(idx, 1);
        if (customSelectors[domain].length === 0) {
          delete customSelectors[domain];
        }
        await saveSetting('customSelectors', customSelectors);
        renderCustomSelectorsList();
        renderEnabledSitesList();
      });

      row.appendChild(info);
      row.appendChild(delBtn);
      customSelectorsList.appendChild(row);
    });
  }

  function renderSiteStatsList() {
    const entries = Object.entries(siteStats || {})
      .filter(([, count]) => count > 0)
      .sort((a, b) => b[1] - a[1]);

    if (entries.length === 0) {
      siteStatsList.innerHTML = '<div class="empty-msg">Sin actividad registrada aún.</div>';
      return;
    }

    siteStatsList.innerHTML = '';
    entries.forEach(([site, count]) => {
      const row = document.createElement('div');
      row.className = 'list-row';
      const nameEl = document.createElement('span');
      nameEl.className = 'list-row-name';
      nameEl.textContent = site;
      const countEl = document.createElement('span');
      countEl.className = 'list-row-sub';
      countEl.textContent = `${count} bloqueados`;
      row.appendChild(nameEl);
      row.appendChild(countEl);
      siteStatsList.appendChild(row);
    });
  }

  function updateStatusUI(isEnabled, pausedUntil = 0) {
    if (isEnabled) {
      statusPill.classList.remove('disabled');
      statusText.textContent = 'ACTIVO';
      masterDesc.textContent = 'Minimiza, silencia y bloquea en sitios activos';
    } else {
      statusPill.classList.add('disabled');
      statusText.textContent = 'PAUSADO';
      if (pausedUntil > Date.now()) {
        const minsLeft = Math.max(1, Math.ceil((pausedUntil - Date.now()) / 60000));
        masterDesc.textContent = `En pausa temporal (${minsLeft} min restantes)`;
      } else {
        masterDesc.textContent = 'Protección pausada manualmente';
      }
    }
  }

  async function loadSettings() {
    try {
      const data = await chrome.storage.local.get(null);
      toggleEnabled.checked = data.enabled !== undefined ? data.enabled : true;
      toggleHyperSpeed.checked = data.hyperSpeed !== undefined ? data.hyperSpeed : true;
      toggleMuteAds.checked = data.muteAds !== undefined ? data.muteAds : true;
      toggleTabMute.checked = Boolean(data.tabMute);
      toggleAutoSkip.checked = data.autoSkip !== undefined ? data.autoSkip : true;
      toggleShowMiniDock.checked = data.showMiniDock !== undefined ? data.showMiniDock : true;
      toggleParallelPlayback.checked = Boolean(data.parallelPlayback);
      toggleReturnDislike.checked = data.returnDislike !== undefined ? data.returnDislike : true;
      toggleNetBlocking.checked = data.netBlocking !== undefined ? data.netBlocking : true;
      toggleBlockPopups.checked = data.blockPopups !== undefined ? data.blockPopups : true;
      toggleCleanCookies.checked = data.cleanCookies !== undefined ? data.cleanCookies : true;
      toggleHideShorts.checked = Boolean(data.hideShorts);
      toggleHideEndCards.checked = Boolean(data.hideEndCards);
      toggleCleanUrls.checked = Boolean(data.cleanUrls);

      toggleCompactDock.checked = Boolean(data.compactDock);
      const dOp = Math.round(((data.dockOpacity !== undefined ? data.dockOpacity : 0.94) * 100));
      const dBl = data.dockBlur !== undefined ? data.dockBlur : 14;
      rangeDockOpacity.value = String(dOp);
      valDockOpacity.textContent = `${dOp}%`;
      rangeDockBlur.value = String(dBl);
      valDockBlur.textContent = `${dBl}px`;

      toggleCinemaMode.checked = Boolean(data.cinemaMode);
      toggleYtCustomPlayer.checked = Boolean(data.ytCustomPlayer);
      const bgOp = Math.round(((data.ytBgOpacity !== undefined ? data.ytBgOpacity : 0.35) * 100));
      const bgBl = data.ytBgBlur !== undefined ? data.ytBgBlur : 4;
      rangeYtBgOpacity.value = String(bgOp);
      valYtBgOpacity.textContent = `${bgOp}%`;
      rangeYtBgBlur.value = String(bgBl);
      valYtBgBlur.textContent = `${bgBl}px`;

      applyThemeUI(data.theme || 'slate', data.accent || 'sage');

      enabledSites = data.enabledSites && typeof data.enabledSites === 'object' ? data.enabledSites : {};
      customSelectors = data.customSelectors && typeof data.customSelectors === 'object' ? data.customSelectors : {};
      siteStats = data.siteStats && typeof data.siteStats === 'object' ? data.siteStats : {};

      updateStatusUI(toggleEnabled.checked, data.pausedUntil || 0);
      updateStatsUI(data.totalAdsHandled || 0, data.totalSecondsSaved || 0);
      renderSiteButtons();
      renderEnabledSitesList();
      renderCustomSelectorsList();
      renderSiteStatsList();
    } catch (err) {
      console.error('[AdDock Popup] Error loading settings:', err);
    }
  }

  async function saveSetting(key, value) {
    try {
      await chrome.storage.local.set({ [key]: value });
      await chrome.runtime.sendMessage({ type: 'SETTINGS_CHANGED' });
    } catch (err) {
      console.error('[AdDock Popup] Error saving setting:', err);
    }
  }

  btnToggleSite.addEventListener('click', async () => {
    if (!currentHost || isYouTubeSite) return;
    const nextState = !Boolean(enabledSites[currentHost]);
    if (nextState) {
      enabledSites[currentHost] = true;
    } else {
      delete enabledSites[currentHost];
    }
    pulseContainer(document.getElementById('siteCard'));
    renderSiteButtons();
    renderEnabledSitesList();
    await saveSetting('enabledSites', enabledSites);
  });

  btnPickElement.addEventListener('click', async () => {
    if (!activeTabId || isYouTubeSite) return;
    try {
      if (!enabledSites[currentHost]) {
        enabledSites[currentHost] = true;
        await saveSetting('enabledSites', enabledSites);
      }
      await chrome.tabs.sendMessage(activeTabId, { type: 'START_ELEMENT_PICKER' });
      window.close();
    } catch (_) {
      backupStatus.textContent = 'Recarga la pestaña para usar el selector.';
    }
  });

  btnPause15.addEventListener('click', async () => {
    const res = await chrome.runtime.sendMessage({ type: 'SET_TEMP_PAUSE', minutes: 15 });
    toggleEnabled.checked = false;
    updateStatusUI(false, res?.pausedUntil || 0);
  });

  btnPause60.addEventListener('click', async () => {
    const res = await chrome.runtime.sendMessage({ type: 'SET_TEMP_PAUSE', minutes: 60 });
    toggleEnabled.checked = false;
    updateStatusUI(false, res?.pausedUntil || 0);
  });

  toggleEnabled.addEventListener('change', async (e) => {
    pulseContainer(e.target.closest('.card'));
    if (e.target.checked) {
      await chrome.runtime.sendMessage({ type: 'CANCEL_TEMP_PAUSE' });
      updateStatusUI(true, 0);
    } else {
      await saveSetting('pausedUntil', 0);
      await saveSetting('enabled', false);
      updateStatusUI(false, 0);
    }
  });

  [
    ['hyperSpeed', toggleHyperSpeed],
    ['muteAds', toggleMuteAds],
    ['tabMute', toggleTabMute],
    ['autoSkip', toggleAutoSkip],
    ['showMiniDock', toggleShowMiniDock],
    ['parallelPlayback', toggleParallelPlayback],
    ['returnDislike', toggleReturnDislike],
    ['netBlocking', toggleNetBlocking],
    ['blockPopups', toggleBlockPopups],
    ['cleanCookies', toggleCleanCookies],
    ['hideShorts', toggleHideShorts],
    ['hideEndCards', toggleHideEndCards],
    ['cleanUrls', toggleCleanUrls],
    ['compactDock', toggleCompactDock],
    ['cinemaMode', toggleCinemaMode],
    ['ytCustomPlayer', toggleYtCustomPlayer]
  ].forEach(([key, inputEl]) => {
    inputEl.addEventListener('change', (e) => {
      pulseContainer(e.target.closest('.option-row') || e.target.closest('.section-block'));
      saveSetting(key, e.target.checked);
    });
  });

  themeButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      const theme = btn.dataset.theme;
      applyThemeUI(theme, document.body.dataset.accent);
      saveSetting('theme', theme);
    });
  });

  accentButtons.forEach((btn) => {
    btn.addEventListener('click', () => {
      const accent = btn.dataset.accent;
      applyThemeUI(document.body.dataset.theme, accent);
      saveSetting('accent', accent);
    });
  });

  rangeDockOpacity.addEventListener('input', (e) => {
    const v = Number(e.target.value);
    valDockOpacity.textContent = `${v}%`;
    saveSetting('dockOpacity', v / 100);
  });

  rangeDockBlur.addEventListener('input', (e) => {
    const v = Number(e.target.value);
    valDockBlur.textContent = `${v}px`;
    saveSetting('dockBlur', v);
  });

  btnResetDockPos.addEventListener('click', () => {
    saveSetting('dockPosition', null);
  });

  rangeYtBgOpacity.addEventListener('input', (e) => {
    const v = Number(e.target.value);
    valYtBgOpacity.textContent = `${v}%`;
    saveSetting('ytBgOpacity', v / 100);
  });

  rangeYtBgBlur.addEventListener('input', (e) => {
    const v = Number(e.target.value);
    valYtBgBlur.textContent = `${v}px`;
    saveSetting('ytBgBlur', v);
  });

  btnPickYtBg.addEventListener('click', () => ytBgFileInput.click());

  ytBgFileInput.addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    if (!file) return;
    try {
      const imgUrl = URL.createObjectURL(file);
      const img = new Image();
      img.onload = async () => {
        const maxDim = 1600;
        let w = img.width;
        let h = img.height;
        if (w > maxDim || h > maxDim) {
          const ratio = Math.min(maxDim / w, maxDim / h);
          w = Math.round(w * ratio);
          h = Math.round(h * ratio);
        }
        const canvas = document.createElement('canvas');
        canvas.width = w;
        canvas.height = h;
        const ctx = canvas.getContext('2d');
        ctx.drawImage(img, 0, 0, w, h);
        const dataUrl = canvas.toDataURL('image/jpeg', 0.82);
        URL.revokeObjectURL(imgUrl);
        await saveSetting('ytBgImage', dataUrl);
      };
      img.src = imgUrl;
    } catch (_) {}
    ytBgFileInput.value = '';
  });

  btnClearYtBg.addEventListener('click', () => saveSetting('ytBgImage', ''));

  btnUndoSelector.addEventListener('click', async () => {
    const domains = Object.keys(customSelectors || {}).filter((d) => Array.isArray(customSelectors[d]) && customSelectors[d].length > 0);
    if (domains.length === 0) return;
    const targetDomain = (currentHost && customSelectors[currentHost]?.length) ? currentHost : domains[domains.length - 1];
    customSelectors[targetDomain].pop();
    if (customSelectors[targetDomain].length === 0) {
      delete customSelectors[targetDomain];
    }
    await saveSetting('customSelectors', customSelectors);
    renderCustomSelectorsList();
    renderEnabledSitesList();
  });

  btnResetStats.addEventListener('click', async () => {
    try {
      siteStats = {};
      await chrome.storage.local.set({
        totalAdsHandled: 0,
        totalSecondsSaved: 0,
        siteStats: {}
      });
      updateStatsUI(0, 0);
      renderSiteStatsList();
      await chrome.runtime.sendMessage({ type: 'SETTINGS_CHANGED' });
    } catch (_) {}
  });

  btnExportJson.addEventListener('click', async () => {
    try {
      const data = await chrome.storage.local.get(null);
      const payload = {
        app: 'AdDock',
        version: '1.3.0',
        exportedAt: new Date().toISOString(),
        data
      };
      const blob = new Blob([JSON.stringify(payload, null, 2)], { type: 'application/json' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = 'ad-dock-backup.json';
      a.click();
      URL.revokeObjectURL(url);
      backupStatus.textContent = 'Configuración exportada en ad-dock-backup.json';
    } catch (_) {
      backupStatus.textContent = 'Error al exportar JSON.';
    }
  });

  btnImportJson.addEventListener('click', () => importFileInput.click());

  importFileInput.addEventListener('change', async (e) => {
    const file = e.target.files && e.target.files[0];
    if (!file) return;
    try {
      const text = await file.text();
      const parsed = JSON.parse(text);
      const imported = parsed && parsed.data ? parsed.data : parsed;
      if (!imported || typeof imported !== 'object') throw new Error('Formato inválido');
      await chrome.storage.local.set(imported);
      await chrome.runtime.sendMessage({ type: 'SYNC_RULES' });
      await loadSettings();
      backupStatus.textContent = 'Configuración importada correctamente.';
    } catch (_) {
      backupStatus.textContent = 'Archivo JSON inválido.';
    } finally {
      importFileInput.value = '';
    }
  });

  await detectActiveTab();
  await loadSettings();
});
