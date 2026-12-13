// AdDock Background Service Worker (Manifest V3) - v1.3.0

const AD_TRACKER_PATTERNS = [
  '||doubleclick.net^',
  '||googlesyndication.com^',
  '||googleadservices.com^',
  '||adnxs.com^',
  '||taboola.com^',
  '||outbrain.com^',
  '||criteo.com^',
  '||pubmatic.com^',
  '||rubiconproject.com^',
  '||openx.net^',
  '||amazon-adsystem.com^',
  '||popads.net^',
  '||popcash.net^',
  '||exoclick.com^',
  '||propellerads.com^',
  '||adsterra.com^',
  '||scorecardresearch.com^',
  '||quantserve.com^',
  '||mgid.com^',
  '||revcontent.com^'
];

const DEFAULT_SETTINGS = {
  enabled: true,
  hyperSpeed: true,
  muteAds: true,
  autoSkip: true,
  showMiniDock: true,
  netBlocking: true,
  blockPopups: true,
  cleanCookies: true,
  parallelPlayback: false,
  tabMute: false,
  hideShorts: false,
  hideEndCards: false,
  cleanUrls: false,
  returnDislike: true,
  pausedUntil: 0,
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
  dockPosition: null,
  enabledSites: {},
  customSelectors: {},
  siteStats: {},
  totalAdsHandled: 0,
  totalSecondsSaved: 0
};

const dislikeCache = new Map();

function normalizeHost(hostname) {
  return (hostname || '').toLowerCase().replace(/^www\./, '');
}

function isYouTubeHost(host) {
  return host === 'youtube.com' || host.endsWith('.youtube.com') || host === 'youtu.be';
}

async function ensureDefaults() {
  const current = await chrome.storage.local.get(Object.keys(DEFAULT_SETTINGS));
  const toSet = {};

  for (const [key, value] of Object.entries(DEFAULT_SETTINGS)) {
    if (current[key] === undefined) {
      toSet[key] = value;
    }
  }

  if (Object.keys(toSet).length > 0) {
    await chrome.storage.local.set(toSet);
  }
}

async function syncNetworkBlockingRules() {
  try {
    const {
      enabled = true,
      netBlocking = true,
      enabledSites = {}
    } = await chrome.storage.local.get(['enabled', 'netBlocking', 'enabledSites']);

    const existingRules = await chrome.declarativeNetRequest.getDynamicRules();
    const removeRuleIds = existingRules.map((r) => r.id);

    const activeDomains = Object.entries(enabledSites || {})
      .filter(([, isOn]) => Boolean(isOn))
      .map(([domain]) => normalizeHost(domain))
      .filter((d) => Boolean(d) && !isYouTubeHost(d));

    const addRules = [];
    if (enabled && netBlocking && activeDomains.length > 0) {
      AD_TRACKER_PATTERNS.forEach((urlFilter, index) => {
        addRules.push({
          id: index + 1,
          priority: 1,
          action: { type: 'block' },
          condition: {
            urlFilter,
            initiatorDomains: activeDomains,
            resourceTypes: [
              'script',
              'image',
              'sub_frame',
              'xmlhttprequest',
              'ping',
              'media',
              'other'
            ]
          }
        });
      });
    }

    await chrome.declarativeNetRequest.updateDynamicRules({
      removeRuleIds,
      addRules
    });
  } catch (err) {
    console.error('[AdDock SW] Error syncing declarativeNetRequest rules:', err);
  }
}

async function checkPauseExpiration() {
  try {
    const { enabled, pausedUntil = 0 } = await chrome.storage.local.get(['enabled', 'pausedUntil']);
    if (!enabled && pausedUntil > 0 && Date.now() >= pausedUntil) {
      await chrome.storage.local.set({ enabled: true, pausedUntil: 0 });
      await syncNetworkBlockingRules();
      await updateBadge();
    }
  } catch (_) {}
}

async function updateBadge() {
  try {
    const { enabled = true, totalAdsHandled = 0 } = await chrome.storage.local.get([
      'enabled',
      'totalAdsHandled'
    ]);

    if (!enabled) {
      await chrome.action.setBadgeText({ text: 'OFF' });
      await chrome.action.setBadgeBackgroundColor({ color: '#4b5563' });
      return;
    }

    if (totalAdsHandled > 0) {
      const text = totalAdsHandled > 999 ? `${Math.floor(totalAdsHandled / 1000)}k` : String(totalAdsHandled);
      await chrome.action.setBadgeText({ text });
      await chrome.action.setBadgeBackgroundColor({ color: '#374151' });
    } else {
      await chrome.action.setBadgeText({ text: 'ON' });
      await chrome.action.setBadgeBackgroundColor({ color: '#3d6b58' });
    }
  } catch (err) {
    console.error('[AdDock SW] Error updating badge:', err);
  }
}

chrome.runtime.onInstalled.addListener(async () => {
  await ensureDefaults();
  await syncNetworkBlockingRules();
  await updateBadge();
});

chrome.runtime.onStartup.addListener(async () => {
  await checkPauseExpiration();
  await syncNetworkBlockingRules();
  await updateBadge();
});

chrome.alarms.onAlarm.addListener(async (alarm) => {
  if (alarm && alarm.name === 'ad-dock-resume') {
    await chrome.storage.local.set({ enabled: true, pausedUntil: 0 });
    await syncNetworkBlockingRules();
    await updateBadge();
  }
});

// Keyboard shortcut handler (Alt+Shift+A)
chrome.commands.onCommand.addListener(async (command) => {
  if (command !== 'toggle-current-site') return;

  try {
    const tabs = await chrome.tabs.query({ active: true, currentWindow: true });
    const tab = tabs && tabs[0];
    if (!tab || !tab.url) return;

    const parsed = new URL(tab.url);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return;

    const host = normalizeHost(parsed.hostname);
    if (!host) return;

    if (isYouTubeHost(host)) {
      const { enabled = true } = await chrome.storage.local.get(['enabled']);
      await chrome.storage.local.set({ enabled: !enabled, pausedUntil: 0 });
    } else {
      const { enabledSites = {} } = await chrome.storage.local.get(['enabledSites']);
      const nextSites = { ...(enabledSites || {}) };
      if (nextSites[host]) {
        delete nextSites[host];
      } else {
        nextSites[host] = true;
      }
      await chrome.storage.local.set({ enabledSites: nextSites });
    }

    await syncNetworkBlockingRules();
    await updateBadge();
  } catch (err) {
    console.error('[AdDock SW] Command error:', err);
  }
});

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  (async () => {
    try {
      if (message.type === 'AD_PROCESSED') {
        const { duration = 15, site = '' } = message;
        const data = await chrome.storage.local.get([
          'totalAdsHandled',
          'totalSecondsSaved',
          'siteStats'
        ]);
        const count = (data.totalAdsHandled || 0) + 1;
        const saved = (data.totalSecondsSaved || 0) + duration;
        const siteStats = { ...(data.siteStats || {}) };
        const normSite = normalizeHost(site);
        if (normSite) {
          siteStats[normSite] = (siteStats[normSite] || 0) + 1;
        }

        await chrome.storage.local.set({
          totalAdsHandled: count,
          totalSecondsSaved: saved,
          siteStats
        });

        await updateBadge();
        sendResponse({ success: true, count, saved });
      } else if (message.type === 'SETTINGS_CHANGED' || message.type === 'SYNC_RULES') {
        await syncNetworkBlockingRules();
        await updateBadge();
        sendResponse({ success: true });
      } else if (message.type === 'SET_TEMP_PAUSE') {
        const minutes = Number(message.minutes) || 15;
        const pausedUntil = Date.now() + minutes * 60 * 1000;
        await chrome.storage.local.set({ enabled: false, pausedUntil });
        await chrome.alarms.clear('ad-dock-resume');
        await chrome.alarms.create('ad-dock-resume', { delayInMinutes: minutes });
        await syncNetworkBlockingRules();
        await updateBadge();
        sendResponse({ success: true, pausedUntil });
      } else if (message.type === 'CANCEL_TEMP_PAUSE') {
        await chrome.alarms.clear('ad-dock-resume');
        await chrome.storage.local.set({ enabled: true, pausedUntil: 0 });
        await syncNetworkBlockingRules();
        await updateBadge();
        sendResponse({ success: true });
      } else if (message.type === 'TAB_MUTE_SET') {
        if (sender && sender.tab && sender.tab.id !== undefined) {
          await chrome.tabs.update(sender.tab.id, { muted: Boolean(message.muted) });
        }
        sendResponse({ success: true });
      } else if (message.type === 'FETCH_DISLIKES') {
        const videoId = String(message.videoId || '').trim();
        if (!videoId) {
          sendResponse({ ok: false });
          return;
        }
        if (dislikeCache.has(videoId)) {
          sendResponse({ ok: true, data: dislikeCache.get(videoId) });
          return;
        }
        const resp = await fetch(`https://returnyoutubedislikeapi.com/votes?videoId=${encodeURIComponent(videoId)}`, {
          headers: { Accept: 'application/json' }
        });
        if (!resp.ok) {
          sendResponse({ ok: false });
          return;
        }
        const json = await resp.json();
        const payload = { dislikes: json.dislikes || 0, likes: json.likes || 0 };
        dislikeCache.set(videoId, payload);
        sendResponse({ ok: true, data: payload });
      } else {
        sendResponse({ error: 'Unknown message type' });
      }
    } catch (err) {
      console.error('[AdDock SW] Error handling message:', err);
      sendResponse({ error: err.message });
    }
  })();

  return true;
});
