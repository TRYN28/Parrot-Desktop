// AdDock Dev-Mode Only Downloader UI (Native Messaging - No .bat to run manually!)
(function () {
  'use strict';

  const NATIVE_HOST = 'com.addocks.bridge';

  async function getActiveTabUrl() {
    if (window.ParrotExtBridge && typeof window.ParrotExtBridge.queryYouTubeTabUrl === 'function') {
      try {
        const ytUrl = window.ParrotExtBridge.queryYouTubeTabUrl();
        if (ytUrl) return ytUrl;
      } catch (_) {}
    }
    if (window.AdDockActiveTabUrl) return window.AdDockActiveTabUrl;
    try {
      const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
      return tabs && tabs[0] && tabs[0].url ? tabs[0].url : '';
    } catch (_) {
      return '';
    }
  }

  async function initDevDownloader() {
    const mount = document.getElementById('devDownloaderMount');
    if (!mount) return;

    let url = await getActiveTabUrl();
    let isYouTubeVideo = false;
    try {
      const u = new URL(url);
      isYouTubeVideo =
        (u.hostname.includes('youtube.com') && (u.searchParams.has('v') || u.pathname.startsWith('/shorts/') || u.pathname.startsWith('/live/') || u.pathname.startsWith('/embed/') || u.pathname.startsWith('/watch'))) ||
        u.hostname === 'youtu.be';
    } catch (_) {}

    const card = document.createElement('div');
    card.className = 'dev-dl-card';
    card.innerHTML = `
      <div class="section-header">
        <span class="section-title">Descargar Música / Video</span>
        <span class="section-meta" id="devDlBridgeState">${isYouTubeVideo ? 'Cargando...' : 'Listo'}</span>
      </div>
      ${isYouTubeVideo ? '' : '<input class="dev-dl-select" id="devDlUrlInput" type="url" placeholder="Pega enlace de YouTube o YouTube Music..." style="margin-bottom:8px;width:100%;" />'}
      <div class="dev-dl-row">
        <select class="dev-dl-select" id="devDlSelect" ${isYouTubeVideo ? 'disabled' : ''}>
          <option value="">${isYouTubeVideo ? 'Analizando calidades...' : 'Pega un enlace y toca Analizar'}</option>
        </select>
        <button class="flat-btn" id="devDlBtn" type="button" ${isYouTubeVideo ? 'disabled' : ''}>${isYouTubeVideo ? 'Descargar' : 'Analizar'}</button>
      </div>
      <select class="dev-dl-select" id="devDlUpscale" disabled>
        <option value="none">Escalado local: Sin escalado (Original)</option>
        <option value="ai_2x">Escalado local: Mejora 2x (Denoise + Nitidez CAS)</option>
        <option value="ai_1080">Escalado local: Escalar a 1080p HD (CAS)</option>
        <option value="ai_4k">Escalado local: Escalar a 4K 2160p (CAS)</option>
      </select>
      <span class="backup-status" id="devDlStatus"></span>
    `;
    mount.appendChild(card);

    const stateEl = document.getElementById('devDlBridgeState');
    const selectEl = document.getElementById('devDlSelect');
    const upscaleEl = document.getElementById('devDlUpscale');
    const btnEl = document.getElementById('devDlBtn');
    const statusEl = document.getElementById('devDlStatus');
    const urlInputEl = document.getElementById('devDlUrlInput');

    function syncUpscaleVisibility() {
      const val = selectEl.value || '';
      const isVideo = val.startsWith('video_');
      upscaleEl.disabled = !isVideo || selectEl.disabled;
      upscaleEl.style.display = isVideo ? 'block' : 'none';
    }

    async function loadFormats(targetUrl) {
      stateEl.textContent = 'Analizando...';
      selectEl.disabled = true;
      btnEl.disabled = true;
      try {
        const data = await chrome.runtime.sendNativeMessage(NATIVE_HOST, { action: 'formats', url: targetUrl });
        if (!data || !data.ok) throw new Error((data && data.error) || 'Error');

        url = targetUrl;
        stateEl.textContent = 'Listo';
        selectEl.innerHTML = '';

        const aGroup = document.createElement('optgroup');
        aGroup.label = 'Música / Audio';
        (data.audioOptions || []).forEach((opt) => {
          const o = document.createElement('option');
          o.value = opt.id;
          o.textContent = opt.label;
          aGroup.appendChild(o);
        });

        const vGroup = document.createElement('optgroup');
        vGroup.label = 'Video (MP4)';
        (data.videoOptions || []).forEach((opt) => {
          const o = document.createElement('option');
          o.value = opt.id;
          o.textContent = opt.label;
          vGroup.appendChild(o);
        });

        selectEl.appendChild(aGroup);
        selectEl.appendChild(vGroup);
        selectEl.disabled = false;
        btnEl.textContent = 'Descargar';
        btnEl.disabled = false;
        syncUpscaleVisibility();
        selectEl.addEventListener('change', syncUpscaleVisibility);
      } catch (err) {
        stateEl.textContent = 'No disponible';
        selectEl.innerHTML = '<option value="">No se pudieron leer las calidades</option>';
        statusEl.textContent = err && err.message ? err.message : 'Error conectando host nativo';
        btnEl.disabled = false;
      }
    }

    if (isYouTubeVideo) {
      await loadFormats(url);
    }

    btnEl.addEventListener('click', async () => {
      if (btnEl.textContent === 'Analizar' && urlInputEl) {
        const typed = (urlInputEl.value || '').trim();
        if (!typed) {
          statusEl.textContent = 'Pega una URL de YouTube o YouTube Music.';
          return;
        }
        await loadFormats(typed);
        return;
      }
      const optionId = selectEl.value;
      if (!optionId) return;
      const upscaleMode = optionId.startsWith('video_') ? upscaleEl.value : 'none';
      btnEl.disabled = true;
      upscaleEl.disabled = true;
      statusEl.textContent = upscaleMode !== 'none'
        ? 'Descargando y escalando localmente en Descargas\\AdDock...'
        : 'Descargando en Descargas\\AdDock...';
      try {
        const res = await chrome.runtime.sendNativeMessage(NATIVE_HOST, {
          action: 'download',
          url,
          optionId,
          upscaleMode
        });
        if (!res || !res.ok) throw new Error((res && res.error) || 'Fallo en descarga');
        statusEl.textContent = `Listo: ${res.file || 'guardado en Descargas\\AdDock'}`;
      } catch (err) {
        statusEl.textContent = `Error: ${err.message}`;
      } finally {
        btnEl.disabled = false;
        syncUpscaleVisibility();
      }
    });
  }

  initDevDownloader();
})();
