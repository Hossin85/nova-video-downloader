// NOVA Download Capture — background script (Chromium service worker + Firefox
// background page). Relays capture requests to the NOVA desktop app through the
// `nova_downloader` native messaging host and keeps normal browser downloads
// working whenever the app is unavailable, declines, or the URL is not a file.
//
// This file is intentionally written for both APIs:
//   * Chromium: `chrome.*` callbacks / promises, MV3 service worker
//   * Firefox:  `browser.*` promises, MV2 persistent background page
"use strict";

// Chromium MV3 service worker: load the per-browser identity marker written by
// the NOVA installer (`browser-target.js`). Firefox loads it via manifest.json.
if (typeof importScripts === "function") {
  try {
    importScripts("browser-target.js");
  } catch (_) {
    /* marker is optional */
  }
}

(function () {
  const g = globalThis;
  const isPromiseApi =
    typeof g.browser !== "undefined" &&
    g.browser &&
    g.browser.runtime &&
    typeof g.browser.runtime.getBrowserInfo === "function";
  const api = isPromiseApi ? g.browser : g.chrome;

  const HOST = "nova_downloader";
  const MAX_COOKIE_BYTES = 16000;
  // The app-side capture window waits up to 130 s; give it a little more.
  const CAPTURE_TIMEOUT_MS = 150 * 1000;
  const ACCEPT_TTL_MS = 45 * 1000;
  const DECLINE_TTL_MS = 20 * 1000;
  const REPLAY_TTL_MS = 6 * 1000;

  let port = null;
  let connected = false;
  let reconnectDelay = 1000;
  let reconnectTimer = null;
  let reqSeq = 0;

  /** requestId -> { finish(action), url, timer } */
  const pending = new Map();
  /** normalized url -> number of pending requests */
  const pendingUrls = new Map();
  /** normalized url -> expiry timestamp */
  const acceptedUrls = new Map();
  /** normalized url -> expiry timestamp (user/app declined or page replayed) */
  const declinedUrls = new Map();
  /** url keys -> expiry timestamp (browser download started by us as fallback) */
  const bypassUrls = new Map();

  function now() {
    return Date.now();
  }

  function log(...args) {
    try {
      console.debug("[NOVA]", ...args);
    } catch (_) {
      /* ignore */
    }
  }

  function normalizeUrl(u) {
    try {
      const x = new URL(u);
      x.hash = "";
      return x.toString();
    } catch (_) {
      return String(u || "");
    }
  }

  function userAgent() {
    return (g.navigator && g.navigator.userAgent) || "";
  }

  function uaBrowser() {
    const ua = userAgent();
    if (/Edg\//.test(ua)) return "edge";
    if (/Firefox\//.test(ua)) return "firefox";
    return "chrome";
  }

  // Per-browser folder identity written into each prepared extension folder.
  let browserId = "chrome";
  try {
    const declared = g.NOVA_TARGET_BROWSER;
    if (typeof declared === "string" && ["chrome", "brave", "edge", "firefox"].includes(declared)) {
      browserId = declared === "firefox" ? uaBrowser() === "firefox" ? "firefox" : uaBrowser() : declared;
    } else {
      browserId = uaBrowser();
    }
  } catch (_) {
    browserId = uaBrowser();
  }
  // Brave: navigator.brave.isBrave() is definitive when available.
  async function refineBrowser() {
    try {
      if (browserId === "chrome" && g.navigator && g.navigator.brave && typeof g.navigator.brave.isBrave === "function") {
        if (await g.navigator.brave.isBrave()) browserId = "brave";
      }
    } catch (_) {
      /* keep */
    }
  }
  const ready = refineBrowser();

  // ── expiry maps ─────────────────────────────────────────────────────────
  function setExpiry(map, key, ttl) {
    map.set(key, now() + ttl);
    if (map.size > 200) {
      const t = now();
      for (const [k, exp] of map) if (exp <= t) map.delete(k);
    }
  }

  function isFresh(map, url) {
    const raw = String(url || "");
    const norm = normalizeUrl(raw);
    const exp = Math.max(map.get(raw) || 0, map.get(norm) || 0);
    return exp > now();
  }

  function mark(map, url, ttl) {
    setExpiry(map, String(url || ""), ttl);
    setExpiry(map, normalizeUrl(url), ttl);
  }

  // ── API helpers that work with callbacks and promises ───────────────────
  function sendRuntimeMessage(msg) {
    return new Promise((resolve) => {
      try {
        if (isPromiseApi) {
          api.runtime.sendMessage(msg).then(resolve).catch(() => resolve(null));
          return;
        }
        api.runtime.sendMessage(msg, (res) => {
          if (api.runtime.lastError) {
            resolve(null);
            return;
          }
          resolve(res === undefined ? null : res);
        });
      } catch (_) {
        resolve(null);
      }
    });
  }

  function cancelDownloadItem(id) {
    return new Promise((resolve) => {
      try {
        if (isPromiseApi) {
          api.downloads.cancel(id).then(() => resolve(true)).catch(() => resolve(false));
          return;
        }
        api.downloads.cancel(id, () => {
          void api.runtime.lastError;
          resolve(true);
        });
      } catch (_) {
        resolve(false);
      }
    });
  }

  function eraseDownloadItem(id) {
    return new Promise((resolve) => {
      try {
        if (isPromiseApi) {
          api.downloads.erase({ id }).then(() => resolve(true)).catch(() => resolve(false));
          return;
        }
        api.downloads.erase({ id }, () => {
          void api.runtime.lastError;
          resolve(true);
        });
      } catch (_) {
        resolve(false);
      }
    });
  }

  function startDownload(opts) {
    return new Promise((resolve) => {
      try {
        if (isPromiseApi) {
          api.downloads.download(opts).then((id) => resolve(id ?? null)).catch(() => resolve(null));
          return;
        }
        api.downloads.download(opts, (id) => {
          void api.runtime.lastError;
          resolve(id ?? null);
        });
      } catch (_) {
        resolve(null);
      }
    });
  }

  function getAllCookies(url) {
    return new Promise((resolve) => {
      try {
        if (isPromiseApi) {
          api.cookies
            .getAll({ url })
            .then((cookies) => resolve(formatCookies(cookies)))
            .catch(() => resolve(""));
          return;
        }
        api.cookies.getAll({ url }, (cookies) => {
          if (api.runtime.lastError || !Array.isArray(cookies)) {
            resolve("");
            return;
          }
          resolve(formatCookies(cookies));
        });
      } catch (_) {
        resolve("");
      }
    });
  }

  function formatCookies(cookies) {
    if (!Array.isArray(cookies)) return "";
    let header = cookies.map((c) => `${c.name}=${c.value}`).join("; ");
    if (header.length > MAX_COOKIE_BYTES) header = header.slice(0, MAX_COOKIE_BYTES);
    return header;
  }

  // ── native messaging connection ─────────────────────────────────────────
  function postNative(msg) {
    if (!port) return false;
    try {
      port.postMessage(msg);
      return true;
    } catch (_) {
      return false;
    }
  }

  function broadcastStatus() {
    void sendRuntimeMessage({ type: "nova-status-changed", connected, browser: browserId }).catch(() => {});
  }

  function scheduleReconnect() {
    if (reconnectTimer) return;
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      connect();
    }, reconnectDelay);
  }

  function connect() {
    if (reconnectTimer) {
      clearTimeout(reconnectTimer);
      reconnectTimer = null;
    }
    if (port) {
      const old = port;
      port = null;
      connected = false;
      try {
        old.disconnect();
      } catch (_) {
        /* ignore */
      }
    }
    let myPort;
    try {
      myPort = api.runtime.connectNative(HOST);
    } catch (e) {
      port = null;
      connected = false;
      reconnectDelay = Math.min(30000, reconnectDelay * 2);
      scheduleReconnect();
      return;
    }
    port = myPort;
    myPort.onMessage.addListener((msg) => {
      if (port !== myPort || !msg || typeof msg !== "object") return;
      if (msg.type === "pong") {
        connected = true;
        reconnectDelay = 1000;
        broadcastStatus();
      } else if (msg.type === "capture-decision") {
        resolvePending(msg.requestId, msg.action);
      } else if (msg.type === "bridge-error") {
        connected = false;
      }
    });
    myPort.onDisconnect.addListener(() => {
      // Reading lastError suppresses "Unchecked runtime.lastError" noise.
      void api.runtime.lastError;
      // A stale port (we already reconnected) must never disturb the new one.
      if (port !== myPort) return;
      port = null;
      connected = false;
      reconnectDelay = Math.min(30000, reconnectDelay * 2);
      failAllPending("browser");
      broadcastStatus();
      scheduleReconnect();
    });
    void ready.then(() => {
      if (port === myPort) {
        postNative({
          type: "ping",
          browser: browserId,
          version: api.runtime.getManifest().version,
        });
      }
    });
    // No pong (app not running / host misconfigured): drop the port and retry.
    setTimeout(() => {
      if (!connected && port === myPort) {
        try {
          myPort.disconnect();
        } catch (_) {
          /* ignore */
        }
      }
    }, 10000);
  }

  function waitForConnection(ms) {
    if (connected && port) return Promise.resolve(true);
    // A click is a strong signal the app just started: reconnect immediately.
    reconnectDelay = 1000;
    connect();
    const started = now();
    return new Promise((resolve) => {
      const timer = setInterval(() => {
        if (connected && port) {
          clearInterval(timer);
          resolve(true);
        } else if (now() - started >= ms) {
          clearInterval(timer);
          resolve(false);
        }
      }, 60);
    });
  }

  // ── capture round-trips ─────────────────────────────────────────────────
  function cleanupPending(requestId) {
    const entry = pending.get(requestId);
    if (!entry) return null;
    pending.delete(requestId);
    if (entry.timer) clearTimeout(entry.timer);
    const left = (pendingUrls.get(entry.norm) || 1) - 1;
    if (left <= 0) pendingUrls.delete(entry.norm);
    else pendingUrls.set(entry.norm, left);
    return entry;
  }

  function resolvePending(requestId, action) {
    const entry = cleanupPending(requestId);
    if (!entry) return;
    const act = ["app", "cancel", "browser", "replay"].includes(action) ? action : "browser";
    if (entry.finish) entry.finish(act);
  }

  function failAllPending(action) {
    for (const id of [...pending.keys()]) resolvePending(id, action);
  }

  /**
   * Ask the app about one URL. Resolves `{ action }` where action is:
   *   app      – the app accepted and downloads it (browser copy must be prevented)
   *   cancel   – the user cancelled in the app (nothing should download)
   *   replay   – the URL is not a file (HTML page): let the browser handle the click
   *   browser  – app unavailable or declined: let the browser download normally
   */
  function sendCapture(payload, fallbackAction) {
    return new Promise((resolve) => {
      void ready.then(async () => {
        if (!(connected && port)) {
          const ok = await waitForConnection(1800);
          if (!ok || !connected || !port) {
            resolve({ action: "browser" });
            return;
          }
        }
        if (!/^https?:\/\//i.test(payload.url || "")) {
          resolve({ action: "browser" });
          return;
        }
        const requestId = `c${now()}_${++reqSeq}`;
        const norm = normalizeUrl(payload.url);
        const timer = setTimeout(() => resolvePending(requestId, fallbackAction || "browser"), CAPTURE_TIMEOUT_MS);
        pendingUrls.set(norm, (pendingUrls.get(norm) || 0) + 1);
        let settled = false;
        pending.set(requestId, {
          norm,
          timer,
          finish: (act) => {
            if (settled) return;
            settled = true;
            if (act === "app") {
              mark(acceptedUrls, payload.url, ACCEPT_TTL_MS);
            } else if (act === "replay") {
              mark(declinedUrls, payload.url, REPLAY_TTL_MS);
            } else if (act === "browser") {
              mark(declinedUrls, payload.url, DECLINE_TTL_MS);
            }
            resolve({ action: act });
          },
        });
        const msg = {
          type: "capture",
          requestId,
          browser: browserId,
          url: payload.url,
          pageUrl: payload.pageUrl || "",
          title: payload.title || "",
          filename: payload.filename || "",
          linkText: payload.linkText || "",
          referer: payload.referer || "",
          userAgent: payload.userAgent || userAgent(),
          cookies: payload.cookies || "",
          source: payload.source || "click",
        };
        if (!postNative(msg)) resolvePending(requestId, fallbackAction || "browser");
      });
    });
  }

  async function captureFromClick(msg) {
    void ready;
    const payload = {
      url: msg.url,
      pageUrl: msg.pageUrl || "",
      title: msg.title || "",
      filename: msg.filename || "",
      linkText: msg.linkText || "",
      referer: msg.referer || msg.pageUrl || "",
      userAgent: msg.userAgent || userAgent(),
      source: msg.source || "click",
    };
    if (!(connected && port)) {
      // Don't wait long: if the app isn't running the browser should download
      // immediately. waitForConnection() triggers an immediate reconnect.
      const ok = await waitForConnection(900);
      if (!ok) return { action: "browser" };
    }
    payload.cookies = await getAllCookies(payload.url);
    return sendCapture(payload, "browser");
  }

  async function captureFromContextMenu(url, pageUrl, title, linkText, filename) {
    if (!(connected && port)) {
      const ok = await waitForConnection(1500);
      if (!ok) return { action: "browser" };
    }
    const cookies = await getAllCookies(url);
    return sendCapture(
      {
        url,
        pageUrl: pageUrl || "",
        title: title || "",
        filename: filename || "",
        linkText: linkText || "",
        referer: pageUrl || "",
        userAgent: userAgent(),
        cookies,
        source: "context-menu",
      },
      "browser",
    );
  }

  async function browserFallback(url, filename) {
    if (!/^https?:\/\//i.test(url || "")) return false;
    mark(bypassUrls, url, 15000);
    const opts = { url, saveAs: false };
    if (filename && filename.length < 200 && !/[\\/:*?"<>|]/.test(filename)) {
      opts.filename = filename;
    }
    const id = await startDownload(opts);
    return id != null;
  }

  // ── messages from content script / popup ────────────────────────────────
  async function handleMessage(msg, _sender) {
    if (!msg || typeof msg !== "object") return undefined;
    switch (msg.type) {
      case "nova-capture-click":
        try {
          return await captureFromClick(msg);
        } catch (e) {
          log("capture failed", e);
          return { action: "browser" };
        }
      case "browser-fallback":
        return { ok: await browserFallback(msg.url, msg.filename || "") };
      case "get-status": {
        void ready;
        return {
          connected: connected && !!port,
          version: api.runtime.getManifest().version,
          browser: browserId,
        };
      }
      case "nova-ensure-connected": {
        // Content script announced a page load: make sure the native port is
        // alive so the very first download click is captured.
        if (!(connected && port)) {
          reconnectDelay = 1000;
          connect();
        }
        return { ok: true };
      }
      case "reconnect": {
        reconnectDelay = 1000;
        connect();
        await new Promise((r) => setTimeout(r, 1400));
        return { connected: connected && !!port, browser: browserId };
      }
      default:
        return undefined;
    }
  }

  if (isPromiseApi) {
    api.runtime.onMessage.addListener((msg, sender) => handleMessage(msg, sender));
  } else {
    api.runtime.onMessage.addListener((msg, sender, sendResponse) => {
      handleMessage(msg, sender)
        .then((res) => {
          try {
            sendResponse(res);
          } catch (_) {
            /* channel closed */
          }
        })
        .catch(() => {
          try {
            sendResponse(undefined);
          } catch (_) {
            /* ignore */
          }
        });
      return true;
    });
  }

  // ── context menu ────────────────────────────────────────────────────────
  function ensureContextMenu() {
    try {
      api.contextMenus.removeAll(() => {
        void api.runtime.lastError;
        try {
          api.contextMenus.create(
            {
              id: "nova-download-link",
              title: "تحميل باستخدام NOVA / Download with NOVA",
              contexts: ["link", "video", "audio", "image"],
            },
            () => {
              void api.runtime.lastError;
            },
          );
        } catch (_) {
          /* ignore */
        }
      });
    } catch (_) {
      /* ignore */
    }
  }

  api.runtime.onInstalled.addListener(() => {
    ensureContextMenu();
    connect();
  });
  api.runtime.onStartup.addListener(() => {
    ensureContextMenu();
    connect();
  });

  api.contextMenus.onClicked.addListener((info, tab) => {
    if (info.menuItemId !== "nova-download-link") return;
    void (async () => {
      const url = info.linkUrl || info.srcUrl || info.pageUrl || "";
      if (!/^https?:\/\//i.test(url)) return;
      const pageUrl = (tab && tab.url) || info.pageUrl || "";
      const title = (tab && tab.title) || "";
      const linkText = (info.selectionText || "").trim().slice(0, 180);
      const action = await captureFromContextMenu(url, pageUrl, title, linkText, "");
      if (action.action !== "app" && action.action !== "cancel") {
        // Context-menu clicks can't be replayed: start the browser download.
        await browserFallback(url, linkText);
      }
    })();
  });

  // ── JavaScript-initiated downloads: Downloads API as a helper ───────────
  async function onDownloadCreated(item) {
    try {
      const rawUrl = item.finalUrl || item.url || "";
      // blob:, data:, filesystem: … stay in the browser untouched.
      if (!/^https?:\/\//i.test(rawUrl)) return;
      const norm = normalizeUrl(rawUrl);

      // The app already accepted this URL (click or pending capture window):
      // cancel the browser's own copy → no duplicate download.
      const accepted = isFresh(acceptedUrls, rawUrl);
      const pendingNow = pendingUrls.has(norm);
      if (accepted || pendingNow) {
        await cancelDownloadItem(item.id);
        return;
      }
      // The user/app declined, the page was replayed, or this is our own
      // fallback download → leave the browser's download alone.
      if (isFresh(declinedUrls, rawUrl) || isFresh(bypassUrls, rawUrl)) return;

      // App not connected: never interrupt a normal browser download.
      if (!(connected && port)) {
        const ok = await waitForConnection(1200);
        if (!ok || !connected || !port) return;
      }
      // State may have changed while we waited for the connection.
      if (isFresh(acceptedUrls, rawUrl) || pendingUrls.has(norm)) {
        await cancelDownloadItem(item.id);
        return;
      }
      if (isFresh(declinedUrls, rawUrl) || isFresh(bypassUrls, rawUrl)) return;

      // JS-initiated download while the app is available: stop the browser
      // copy immediately, ask the app, and restore the browser download if the
      // app cannot take it.
      await cancelDownloadItem(item.id);
      await eraseDownloadItem(item.id);

      const cookies = await getAllCookies(rawUrl);
      const filename = item.filename || "";
      const action = await sendCapture(
        {
          url: rawUrl,
          pageUrl: item.referrer || "",
          title: filename,
          filename,
          linkText: "",
          referer: item.referrer || "",
          userAgent: userAgent(),
          cookies,
          source: "downloads-api",
        },
        "browser",
      );
      if (action.action !== "app") {
        await browserFallback(rawUrl, filename);
      }
    } catch (e) {
      log("downloads.onCreated", e);
    }
  }

  api.downloads.onCreated.addListener((item) => {
    void onDownloadCreated(item);
  });

  // Start the persistent native port and keep the service worker alive.
  connect();
  setInterval(() => {
    if (port && connected) {
      postNative({
        type: "ping",
        browser: browserId,
        version: api.runtime.getManifest().version,
      });
    }
  }, 20000);
})();
