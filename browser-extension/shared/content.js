// NOVA Download Capture — content script.
// Detects clicks on direct download links and in-page "Download" buttons and
// asks the NOVA app whether to take over. If the app cannot be reached (or the
// user rejects), the browser's normal download is restored — normal browsing
// is never broken.
(() => {
  "use strict";
  if (window.__novaCaptureInstalled) return;
  window.__novaCaptureInstalled = true;

  const isFirefox = typeof globalThis.browser !== "undefined" && globalThis.browser.runtime;
  const api = isFirefox ? globalThis.browser : globalThis.chrome;

  function send(msg) {
    return new Promise((resolve) => {
      try {
        if (isFirefox) {
          api.runtime.sendMessage(msg).then(resolve).catch(() => resolve(null));
        } else {
          api.runtime.sendMessage(msg, (res) => {
            if (api.runtime.lastError) {
              resolve(null);
              return;
            }
            resolve(res ?? null);
          });
        }
      } catch {
        resolve(null);
      }
    });
  }

  // All common direct-download formats + extensionless URLs via "download"
  // attributes or download-labelled links/buttons.
  const EXT_RE =
    /\.(exe|msi|msix|zip|rar|7z|tar|gz|bz2|xz|pdf|doc|docx|xls|xlsx|ppt|pptx|jpe?g|png|gif|webp|bmp|svg|ico|tiff?|mp3|wav|flac|ogg|oga|opus|m4a|aac|wma|mp4|m4v|mkv|webm|avi|mov|wmv|flv|3gp|ts|iso|img|dmg|apk|ipa|xpi|crx|deb|rpm|torrent|epub|mobi|csv|txt|rtf|json|xml|psd|ai|bin|dat|pkg)(?:$|[?#])/i;
  const KEY_RE =
    /(download|تحميل|تنزيل|ت Download|télécharger|téléchargement|descargar|descarga|скачать|загрузить|herunterladen|indir|baixar|download now|free download|تحميل مباشر|تحميل الآن|رابط التحميل)/i;
  const SKIP_RE = /\.(m3u8|mpd)(?:$|[?#])/i;

  let bypass = false;
  let last = { url: "", at: 0 };

  function isHttp(url) {
    return /^https?:\/\//i.test(url || "");
  }

  function safeUrl(raw, base) {
    try {
      const u = new URL(raw, base || location.href);
      if (u.protocol !== "http:" && u.protocol !== "https:") return null;
      return u;
    } catch {
      return null;
    }
  }

  function urlBasename(u) {
    try {
      const seg = u.pathname.split("/").filter(Boolean).pop() || "";
      const name = decodeURIComponent(seg);
      if (!name) return "";
      if (/\.[a-z0-9]{1,10}$/i.test(name)) return name;
      return "";
    } catch {
      return "";
    }
  }

  function textOf(el) {
    if (!el) return "";
    const t =
      el.innerText ||
      el.textContent ||
      el.getAttribute("aria-label") ||
      el.getAttribute("title") ||
      (el.tagName === "INPUT" ? el.value : "") ||
      "";
    return String(t).replace(/\s+/g, " ").trim().slice(0, 160);
  }

  function candidateFromClick(target) {
    if (!(target instanceof Element)) return null;

    const anchor = target.closest("a[href]");
    if (anchor) {
      const rawHref = anchor.getAttribute("href") || "";
      if (!rawHref || /^javascript:/i.test(rawHref) || rawHref.startsWith("#")) return null;
      const u = safeUrl(anchor.href, location.href);
      if (!u) return null;
      // Pure in-page anchors or the exact same page are not downloads.
      if (u.href === location.href && anchor.getAttribute("href").startsWith("#")) return null;
      if (SKIP_RE.test(u.pathname)) return null;

      const downloadAttr = anchor.hasAttribute("download");
      const hasExt = EXT_RE.test(u.pathname + u.search);
      const aria = `${anchor.getAttribute("aria-label") || ""} ${anchor.getAttribute("title") || ""}`;
      const label = textOf(anchor);
      const looksDownload = KEY_RE.test(label) || KEY_RE.test(aria) || KEY_RE.test(rawHref);

      if (!downloadAttr && !hasExt && !looksDownload) return null;

      let filename = "";
      const dl = anchor.getAttribute("download");
      if (dl && dl !== "." && !/[\\/]/.test(dl)) filename = dl.trim().slice(0, 180);
      if (!filename) filename = urlBasename(u);

      return {
        url: u.href,
        filename,
        linkText: label,
        source: "click",
        anchor,
        button: null,
      };
    }

    const btn = target.closest('button, [role="button"], input[type="submit"], input[type="button"]');
    if (btn) {
      const label = textOf(btn);
      const aria = `${btn.getAttribute("aria-label") || ""} ${btn.getAttribute("title") || ""}`;
      if (!KEY_RE.test(label) && !KEY_RE.test(aria)) return null;
      // Only intercept when we can determine the target URL. Otherwise let the
      // page's JS run and let the Downloads API helper capture the download.
      const ds = btn.dataset || {};
      const raw =
        ds.href || ds.url || ds.download || ds.downloadUrl || ds.src || btn.getAttribute("data-href") || "";
      let u = raw ? safeUrl(raw, location.href) : null;
      if (!u) {
        const form = btn.closest("form");
        if (form && (form.getAttribute("method") || "get").toLowerCase() === "get") {
          const action = form.getAttribute("action") || location.href;
          u = safeUrl(action, location.href);
        }
      }
      if (!u) return null;
      if (SKIP_RE.test(u.pathname)) return null;
      return {
        url: u.href,
        filename: urlBasename(u),
        linkText: label,
        source: "button-click",
        anchor: null,
        button: btn,
      };
    }
    return null;
  }

  async function onClick(ev) {
    if (bypass) return;
    if (ev.defaultPrevented) return;
    if (ev.button !== 0 || ev.ctrlKey || ev.metaKey || ev.shiftKey || ev.altKey) return;
    const cand = candidateFromClick(ev.target);
    if (!cand) return;
    if (!isHttp(cand.url)) return;
    if (SKIP_RE.test(cand.url)) return;

    const t = Date.now();
    if (last.url === cand.url && t - last.at < 1200) {
      // Second click of a double-click while the first capture is in flight.
      ev.preventDefault();
      return;
    }
    last = { url: cand.url, at: t };

    // Ask the app BEFORE the browser starts downloading.
    ev.preventDefault();
    ev.stopPropagation();

    let res = null;
    try {
      res = await send({
        type: "nova-capture-click",
        url: cand.url,
        pageUrl: location.href,
        title: document.title || "",
        filename: cand.filename,
        linkText: cand.linkText,
        referer: location.href,
        userAgent: navigator.userAgent,
        source: cand.source,
      });
    } catch {
      res = null;
    }

    const action = res && res.action ? res.action : "browser";
    if (action === "browser") {
      // Native host unavailable or the app declined: restore the browser's
      // own download through the Downloads API (bypassing our own hook).
      bypass = true;
      try {
        await send({ type: "browser-fallback", url: cand.url, filename: cand.filename });
      } catch {
        /* ignore */
      }
      setTimeout(() => {
        bypass = false;
      }, 0);
    }
    // action === "app": NOVA's engine downloads it, browser copy is prevented.
    // action === "cancel": user cancelled in NOVA, nothing is downloaded.
  }

  document.addEventListener("click", onClick, true);

  // A page became active: make sure the background script has a live native
  // port before the first download click (reconnects automatically if needed).
  void send({ type: "nova-ensure-connected" });
})();
