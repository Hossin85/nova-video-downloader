// Application shell: titlebar, nav, page routing, global event wiring.
import "./styles/theme.css";
import "./styles/base.css";
import "./styles/components.css";
import "./styles/pages.css";

import { createTitlebar } from "./components/titlebar";
import { icon } from "./components/icons";
import { toast, setNotificationSettings } from "./components/toast";
import { api } from "./services/api";
import { connectEvents } from "./services/events";
import { store } from "./services/store";
import type { DownloadRecord } from "./services/types";
import { setLang, t, onLangChange, type Lang } from "./i18n";
import { renderHome, setClipboardSuggestion } from "./pages/home";
import { renderDownloads, teardownDownloads, notifyStateChange } from "./pages/downloads";
import { renderHistory } from "./pages/history";
import { renderSettings, applyTheme, applyFontScale, applyAnimations, teardownSettings, flushPendingSettings } from "./pages/settings";
import { createCaptureController } from "./components/capture";

type PageId = "home" | "downloads" | "history" | "settings";

const appEl = document.getElementById("app")!;
let main: HTMLElement;
let navEl: HTMLElement;
let currentPage: PageId = "home";
let pageCleanup: (() => void) | null = null;

function buildShell() {
  appEl.innerHTML = "";
  const onSettings = () => void navigate("settings");
  const titlebar = createTitlebar(onSettings);
  navEl = document.createElement("nav");
  navEl.className = "nav";
  main = document.createElement("main");
  main.className = "main";

  appEl.appendChild(titlebar);
  appEl.appendChild(navEl);
  appEl.appendChild(main);
  renderNav();
}

function renderNav() {
  const items: Array<{ id: PageId; label: string; ic: string }> = [
    { id: "home", label: t("nav.home"), ic: "link" },
    { id: "downloads", label: t("nav.downloads"), ic: "download" },
    { id: "history", label: t("nav.history"), ic: "history" },
    { id: "settings", label: t("nav.settings"), ic: "settings" },
  ];
  navEl.innerHTML = "";
  for (const item of items) {
    const btn = document.createElement("button");
    btn.className = "nav-btn" + (currentPage === item.id ? " active" : "");
    btn.dataset.page = item.id;
    btn.innerHTML = `${icon(item.ic as never)}<span>${item.label}</span>`;
    btn.addEventListener("click", () => void navigate(item.id));
    navEl.appendChild(btn);
  }
}

async function navigate(page: PageId) {
  if (currentPage === page) return;
  // never lose a setting that is still waiting for its debounce timer
  await flushPendingSettings();
  currentPage = page;
  renderNav();
  await mount(page);
}

async function mount(page: PageId) {
  pageCleanup?.();
  pageCleanup = null;
  main.innerHTML = "";
  main.scrollTop = 0;
  switch (page) {
    case "home":
      main.appendChild(renderHome());
      break;
    case "downloads":
      main.appendChild(renderDownloads());
      pageCleanup = teardownDownloads;
      break;
    case "history":
      main.appendChild(renderHistory());
      break;
    case "settings":
      main.appendChild(await renderSettings());
      pageCleanup = teardownSettings;
      break;
  }
}

// notifications for terminal states (system tray toasts)
function watchStateEvents() {
  store.subscribe(() => {
    // compare previous statuses to fire system notifications exactly once
    for (const row of store.all()) {
      const rec = row.record as DownloadRecord;
      const key = `nova-notified-${rec.id}-${rec.status}`;
      if (["completed", "failed"].includes(rec.status) && !sessionStorage.getItem(key)) {
        sessionStorage.setItem(key, "1");
        notifyStateChange(rec.status, rec.title);
      }
    }
  });
}

async function init() {
  const settings = await api.getSettings();
  setLang(settings.language as Lang);
  applyTheme(settings.theme);
  applyFontScale(settings.fontScale);
  applyAnimations(settings.animations);
  setNotificationSettings(settings);

  buildShell();
  await mount("home");

  onLangChange(() => {
    renderNav();
    // Re-mount the current page so all labels follow the language change.
    void mount(currentPage);
  });

  const capture = createCaptureController();

  await connectEvents(
    (url) => {
      // Always remember the captured link so the home page shows the
      // suggestion chip even if the user was on another page.
      setClipboardSuggestion(url);
      // Analyze in the background right now: by the time the user clicks
      // "use link" the qualities are already cached (instant).
      void api.prefetchAnalysis(url);
      if (currentPage !== "home") {
        toast("info", t("url.clipboardFound"));
      }
    },
    () => {
      void (async () => {
        const s = await api.getSettings();
        if (s.theme) applyTheme(s.theme);
      })();
    },
    {
      onCapture: (req) => capture.enqueue(req),
      onCaptureResolved: (requestId) => capture.resolve(requestId, ""),
    },
  );

  // A capture request emitted before the listeners were ready (e.g. while
  // the webview was still starting) is picked up here, so it is not lost.
  try {
    const pending = await api.browserPendingCapture();
    if (pending) capture.enqueue(pending);
  } catch {
    /* bridge not ready — live events still work */
  }

  // Seed the store so the downloads badge/nav reflects reality on launch.
  try {
    const views = await api.listDownloads({});
    store.seed(views);
  } catch {
    // first run before engine setup: list may be empty, that is fine
  }

  watchStateEvents();

  // Optional update check at startup.
  if (settings.checkUpdates) {
    void api
      .checkAppUpdate()
      .then((res) => {
        if (res.updateAvailable && res.latest) {
          toast("info", t("set.updateAvailable", { version: res.latest }));
        }
      })
      .catch(() => undefined);
  }
}

window.addEventListener("DOMContentLoaded", () => {
  void init();
});
