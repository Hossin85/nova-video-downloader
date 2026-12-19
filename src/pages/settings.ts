// Settings page: general / downloads / appearance / engines / system info.
import { api } from "../services/api";
import type {
  BrowserIntegrationStatus,
  EngineInfo,
  Settings,
  SetupAllResult,
  SystemInfo,
} from "../services/types";
import { Dropdown } from "../components/dropdown";
import { icon } from "../components/icons";
import { browserLogo } from "../components/browserIcons";
import { toast } from "../components/toast";
import { confirmDialog } from "../components/modal";
import { t, setLang } from "../i18n";
import { fmtBytes } from "../services/format";
import { setNotificationSettings } from "../components/toast";

let root: HTMLElement;
let settings: Settings | null = null;
let saveTimer: number | undefined;

// Browser integration section state (kept across status refreshes).
const BROWSER_KEYS = ["chrome", "firefox", "brave", "edge"] as const;
let browserStatuses: Record<string, BrowserIntegrationStatus> = {};
let browserBusy: Record<string, boolean> = {};
let browserExpanded: Record<string, boolean> = {};
let browserLastSetup: SetupAllResult | null = null;
let browserRefreshTimer: number | undefined;
let browserStatusSig = "";

// Changes made within the debounce window are MERGED, so toggling two
// switches quickly never drops the first one, and the pending patch is flushed
// immediately when the user leaves the page or closes the window.
let pendingPatch: Partial<Settings> = {};

async function flushSettings() {
  window.clearTimeout(saveTimer);
  const patch = pendingPatch;
  pendingPatch = {};
  if (Object.keys(patch).length === 0) return;
  try {
    const saved = await api.updateSettings(patch);
    settings = saved;
    setNotificationSettings(saved);
    if (patch.language) setLang(patch.language as never);
    if (patch.theme) applyTheme(patch.theme);
    if (patch.fontScale) applyFontScale(patch.fontScale);
    if (patch.animations != null) applyAnimations(patch.animations);
    toast("success", t("set.saved"));
  } catch (e) {
    // keep the unsaved values so the next change retries them
    pendingPatch = { ...patch, ...pendingPatch };
    const msg = typeof e === "object" && e && "message" in e ? String((e as { message: unknown }).message) : String(e);
    toast("error", msg);
  }
}

function scheduleSave(patch: Partial<Settings>) {
  if (!settings) return;
  settings = { ...settings, ...patch };
  pendingPatch = { ...pendingPatch, ...patch };
  window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => void flushSettings(), 350);
}

/** Save anything still waiting (called when navigating away / closing). */
export function flushPendingSettings(): Promise<void> {
  return flushSettings();
}

window.addEventListener("beforeunload", () => void flushSettings());
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden") void flushSettings();
});

export function applyTheme(theme: string) {
  const resolved =
    theme === "system"
      ? window.matchMedia("(prefers-color-scheme: light)").matches
        ? "light"
        : "dark"
      : theme;
  document.documentElement.dataset.theme = resolved;
}

export function applyFontScale(scale: number) {
  document.documentElement.style.fontSize = `${Math.round(16 * scale)}px`;
}

export function applyAnimations(on: boolean) {
  document.documentElement.classList.toggle("no-anim", !on);
}

export async function renderSettings(): Promise<HTMLElement> {
  root = document.createElement("section");
  root.className = "page page-settings";
  settings = await api.getSettings();
  build();
  void loadEngines();
  void loadSystem();
  return root;
}

function section(title: string, iconName: string): { wrap: HTMLElement; body: HTMLElement } {
  const wrap = document.createElement("div");
  wrap.className = "card set-section";
  wrap.innerHTML = `<div class="set-head">${icon(iconName as never)}<h2></h2></div><div class="set-body"></div>`;
  (wrap.querySelector("h2") as HTMLElement).textContent = title;
  return { wrap, body: wrap.querySelector(".set-body") as HTMLElement };
}

function toggle(parent: HTMLElement, label: string, key: keyof Settings, hint?: string) {
  const row = document.createElement("label");
  row.className = "set-row";
  const text = document.createElement("div");
  text.className = "set-row-text";
  const l = document.createElement("span");
  l.className = "set-row-label";
  l.textContent = label;
  text.appendChild(l);
  if (hint) {
    const h = document.createElement("span");
    h.className = "set-row-hint";
    h.textContent = hint;
    text.appendChild(h);
  }
  const input = document.createElement("input");
  input.type = "checkbox";
  input.className = "switch";
  input.checked = Boolean(settings![key]);
  input.addEventListener("change", () => {
    scheduleSave({ [key]: input.checked } as Partial<Settings>);
  });
  row.appendChild(text);
  row.appendChild(input);
  parent.appendChild(row);
}

function addDropdown(parent: HTMLElement, label: string, items: Array<{ value: string; label: string }>, key: keyof Settings) {
  const field = document.createElement("div");
  field.className = "set-row";
  const text = document.createElement("span");
  text.className = "set-row-label";
  text.textContent = label;
  const drop = new Dropdown({
    items,
    value: String(settings![key] ?? items[0]?.value ?? ""),
    onChange: (v) => scheduleSave({ [key]: v } as Partial<Settings>),
  });
  field.appendChild(text);
  field.appendChild(drop.el);
  parent.appendChild(field);
}

function addStepper(parent: HTMLElement, label: string, key: keyof Settings, min: number, max: number, suffix = "") {
  const row = document.createElement("div");
  row.className = "set-row";
  const text = document.createElement("span");
  text.className = "set-row-label";
  text.textContent = label;
  const ctrl = document.createElement("div");
  ctrl.className = "stepper";
  const minus = document.createElement("button");
  minus.textContent = "−";
  const value = document.createElement("span");
  value.className = "stepper-value";
  const plus = document.createElement("button");
  plus.textContent = "+";
  const render = () => {
    value.textContent = `${String(settings![key] as number)}${suffix}`;
  };
  minus.addEventListener("click", () => {
    const n = Math.max(min, Number(settings![key]) - 1);
    scheduleSave({ [key]: n } as Partial<Settings>);
    render();
  });
  plus.addEventListener("click", () => {
    const n = Math.min(max, Number(settings![key]) + 1);
    scheduleSave({ [key]: n } as Partial<Settings>);
    render();
  });
  ctrl.appendChild(minus);
  ctrl.appendChild(value);
  ctrl.appendChild(plus);
  row.appendChild(text);
  row.appendChild(ctrl);
  render();
  parent.appendChild(row);
}

function addSlider(parent: HTMLElement, label: string, key: keyof Settings, min: number, max: number, step: number) {
  const row = document.createElement("div");
  row.className = "set-row";
  const text = document.createElement("span");
  text.className = "set-row-label";
  text.textContent = label;
  const input = document.createElement("input");
  input.type = "range";
  input.min = String(min);
  input.max = String(max);
  input.step = String(step);
  input.value = String(settings![key]);
  input.addEventListener("change", () => {
    scheduleSave({ [key]: Number(input.value) } as Partial<Settings>);
  });
  input.addEventListener("input", () => applyFontScale(Number(input.value)));
  row.appendChild(text);
  row.appendChild(input);
  parent.appendChild(row);
}

function addSpeed(parent: HTMLElement, label: string) {
  const row = document.createElement("div");
  row.className = "set-row";
  const text = document.createElement("span");
  text.className = "set-row-label";
  text.textContent = label;
  const wrap = document.createElement("div");
  wrap.className = "speed-ctrl";
  const drop = new Dropdown({
    items: [
      { value: "0", label: t("set.speed.unlimited") },
      { value: "500", label: "500 KB/s" },
      { value: "1024", label: "1 MB/s" },
      { value: "5120", label: "5 MB/s" },
      { value: "10240", label: "10 MB/s" },
    ],
    value: String(settings!.maxSpeedKbps),
    onChange: (v) => scheduleSave({ maxSpeedKbps: Number(v) }),
  });
  wrap.appendChild(drop.el);
  const custom = document.createElement("input");
  custom.type = "number";
  custom.min = "0";
  custom.placeholder = t("set.speed.unit");
  custom.value = settings!.maxSpeedKbps > 0 ? String(settings!.maxSpeedKbps) : "";
  custom.addEventListener("change", () => {
    const n = Math.max(0, Number(custom.value) || 0);
    scheduleSave({ maxSpeedKbps: n });
  });
  wrap.appendChild(custom);
  row.appendChild(text);
  row.appendChild(wrap);
  parent.appendChild(row);
}

function addFolderRow(parent: HTMLElement, label: string) {
  const row = document.createElement("div");
  row.className = "set-row";
  const text = document.createElement("span");
  text.className = "set-row-label";
  text.textContent = label;
  const ctrl = document.createElement("div");
  ctrl.className = "folder-ctrl";
  const pathEl = document.createElement("span");
  pathEl.className = "folder-path";
  pathEl.dir = "ltr";
  pathEl.textContent = settings!.defaultDir ?? "—";
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "btn btn-mini";
  btn.innerHTML = `${icon("folder")}<span>${t("actions.chooseFolder")}</span>`;
  btn.addEventListener("click", async () => {
    const dir = await api.chooseFolder();
    if (dir) {
      scheduleSave({ defaultDir: dir });
      pathEl.textContent = dir;
    }
  });
  ctrl.appendChild(pathEl);
  ctrl.appendChild(btn);
  row.appendChild(text);
  row.appendChild(ctrl);
  parent.appendChild(row);
}

function build() {
  root.innerHTML = `<div class="page-head"><h1>${t("set.title")}</h1></div>`;

  // ── general ────────────────────────────────────────────────────────────
  const gen = section(t("set.section.general"), "settings");
  addDropdown(
    gen.body,
    t("set.language"),
    [
      { value: "ar", label: "العربية" },
      { value: "en", label: "English" },
      { value: "fr", label: "Français" },
    ],
    "language",
  );
  toggle(gen.body, t("set.autostart"), "autostart");
  toggle(gen.body, t("set.startMinimized"), "startMinimized");
  toggle(gen.body, t("set.checkUpdates"), "checkUpdates");
  toggle(gen.body, t("set.clipboardMonitor"), "clipboardMonitor");
  toggle(gen.body, t("set.prefetchClipboard"), "prefetchClipboard", t("set.prefetchClipboardHint"));
  toggle(gen.body, t("set.autoAnalyze"), "autoAnalyze", t("set.autoAnalyzeHint"));
  toggle(gen.body, t("set.notifications"), "notifications");
  root.appendChild(gen.wrap);

  // ── downloads ──────────────────────────────────────────────────────────
  const dl = section(t("set.section.downloads"), "download");
  addFolderRow(dl.body, t("set.defaultDir"));
  toggle(dl.body, t("set.siteSubfolder"), "useSiteSubfolder");
  addStepper(dl.body, t("set.maxConcurrent"), "maxConcurrentDownloads", 1, 6);
  addStepper(dl.body, t("set.connections"), "connectionsPerDownload", 1, 8);
  addStepper(dl.body, t("set.fragmentConc"), "fragmentConcurrency", 1, 16);
  toggle(dl.body, t("set.accelerator"), "useAccelerator", t("set.acceleratorHint"));
  addStepper(dl.body, t("set.acceleratorConns"), "acceleratorConnections", 1, 16);
  addSpeed(dl.body, t("set.speedLimit"));
  addStepper(dl.body, t("set.retries"), "retries", 0, 30);
  toggle(dl.body, t("set.resumeOnStart"), "resumeOnStart");
  toggle(dl.body, t("set.keepTemp"), "keepTempOnCancel");
  addDropdown(
    dl.body,
    t("set.preferredFormat"),
    [
      { value: "original", label: t("container.original") },
      { value: "mp4", label: "MP4" },
      { value: "mkv", label: "MKV" },
      { value: "webm", label: "WebM" },
    ],
    "preferredFormat",
  );
  addDropdown(
    dl.body,
    t("set.subtitleMode"),
    [
      { value: "none", label: t("subs.none") },
      { value: "embed", label: t("subs.embed") },
      { value: "file", label: t("subs.file") },
    ],
    "subtitleMode",
  );
  addDropdown(
    dl.body,
    t("set.duplicatePolicy"),
    [
      { value: "rename", label: t("set.dup.rename") },
      { value: "overwrite", label: t("set.dup.overwrite") },
      { value: "ask", label: t("set.dup.ask") },
      { value: "skip", label: t("set.dup.skip") },
    ],
    "duplicatePolicy",
  );
  root.appendChild(dl.wrap);

  // ── appearance ─────────────────────────────────────────────────────────
  const app = section(t("set.section.appearance"), "sun");
  addDropdown(
    app.body,
    t("set.theme"),
    [
      { value: "dark", label: t("set.theme.dark") },
      { value: "light", label: t("set.theme.light") },
      { value: "system", label: t("set.theme.system") },
    ],
    "theme",
  );
  addSlider(app.body, t("set.fontScale"), "fontScale", 0.85, 1.3, 0.05);
  toggle(app.body, t("set.animations"), "animations");
  toggle(app.body, t("set.advancedInfo"), "advancedInfo");
  root.appendChild(app.wrap);

  // ── engines ────────────────────────────────────────────────────────────
  const eng = section(t("set.section.engines"), "cpu");
  eng.body.innerHTML = `
    <p class="set-hint">${t("set.engineHint")}</p>
    <div class="engine-cards"></div>`;
  root.appendChild(eng.wrap);

  // ── about / system info ────────────────────────────────────────────────
  const about = section(t("set.section.about"), "info");
  about.body.innerHTML = `
    <div class="sys-info">
      <div class="sys-row"><span>${t("set.aboutVersion")}</span><b class="sys-version"></b></div>
      <div class="sys-row"><span>${t("set.aboutOs")}</span><b class="sys-os"></b></div>
      <div class="sys-row"><span>${t("set.aboutDisk")}</span><b class="sys-disk"></b></div>
      <div class="sys-row"><span>${t("set.aboutData")}</span><b class="mono sys-data" dir="ltr"></b></div>
      <div class="sys-row"><span>${t("set.aboutTemp")}</span><b class="mono sys-temp" dir="ltr"></b></div>
      <div class="sys-row"><span>${t("set.aboutDb")}</span><b class="mono sys-db" dir="ltr"></b> <span class="sys-db-size"></span></div>
    </div>
    <div class="update-row">
      <button class="btn btn-mini" data-act="check-update">${icon("retry")}<span>${t("set.checkUpdateBtn")}</span></button>
      <span class="update-status"></span>
    </div>
    <div class="diag" hidden>
      <h3>${t("set.diagnostics")}</h3>
      <pre class="diag-log mono" dir="ltr"></pre>
    </div>`;
  about.body.querySelector('[data-act="check-update"]')!.addEventListener("click", () => void checkUpdate());
  root.appendChild(about.wrap);

  // ── browsers / download extension integration ─────────────────────────
  const br = section(t("set.section.browsers"), "link");
  br.wrap.classList.add("set-browsers");
  br.body.innerHTML = `
    <p class="set-hint">${t("set.browser.hint")}</p>
    <div class="browser-grid">
      ${BROWSER_KEYS.map((k) => `<div class="browser-card" data-bcard="${k}"></div>`).join("")}
    </div>
    <div class="browser-global-actions">
      <button type="button" class="btn btn-mini" data-bglobal="repair-all">${icon("retry")}<span>${t("set.browser.repairAll")}</span></button>
      <button type="button" class="btn btn-mini" data-bglobal="updates">${icon("refresh")}<span>${t("set.browser.checkUpdates")}</span></button>
      <button type="button" class="btn btn-mini btn-danger-ghost" data-bglobal="reinstall-all">${icon("alert")}<span>${t("set.browser.reinstallAll")}</span></button>
    </div>
    <div class="browser-update-report" hidden></div>
    <div class="browser-setup-report" hidden></div>`;
  br.body.addEventListener("click", (e) => {
    const btn = (e.target as HTMLElement).closest("[data-bact],[data-bglobal]") as HTMLElement | null;
    if (!btn) return;
    const globalAct = btn.dataset.bglobal;
    if (globalAct) {
      void onBrowserGlobal(globalAct, btn as HTMLButtonElement);
      return;
    }
    const act = btn.dataset.bact;
    const browser = btn.dataset.browser;
    if (!act || !browser) return;
    void onBrowserAction(act, browser, btn as HTMLButtonElement);
  });
  // <details> toggling is tracked so a poll refresh does not collapse the
  // instructions the user is reading.
  br.body.addEventListener("toggle", (e) => {
    const d = (e.target as HTMLElement).closest("details.browser-steps") as HTMLDetailsElement | null;
    const card = (e.target as HTMLElement).closest("[data-bcard]") as HTMLElement | null;
    if (d && card) browserExpanded[card.dataset.bcard ?? ""] = d.open;
  }, true);
  root.appendChild(br.wrap);
  void loadBrowsers(true);
}

async function loadEngines() {
  try {
    const engines = await api.enginesInfo();
    const wrap = root.querySelector(".engine-cards") as HTMLElement;
    wrap.innerHTML = "";
    for (const e of engines) {
      wrap.appendChild(engineCard(e));
    }
  } catch (e) {
    toast("error", String(e));
  }
}

function engineCard(e: EngineInfo): HTMLElement {
  const card = document.createElement("div");
  card.className = "engine-card";
  const dot = `<span class="engine-dot ${e.available ? "ok" : "bad"}"></span>`;
  card.innerHTML = `
    <div class="engine-top">
      ${dot}
      <b>${e.displayName}</b>
      <span class="engine-version mono"></span>
      <span class="engine-status">${e.available ? t("set.engineAvailable") : t("set.engineMissing")}</span>
    </div>
    <div class="engine-path mono" dir="ltr"></div>
    ${e.name !== "ffprobe" && e.name !== "aria2c" ? `<div class="engine-actions"><button class="btn btn-mini" data-act="update">${icon("retry")}<span>${t("set.engineUpdate")}</span></button></div>` : ""}
  `;
  (card.querySelector(".engine-version") as HTMLElement).textContent = e.version ?? "";
  (card.querySelector(".engine-path") as HTMLElement).textContent = e.path ?? "";
  const updateBtn = card.querySelector('[data-act="update"]') as HTMLButtonElement | null;
  if (updateBtn) {
    updateBtn.addEventListener("click", async () => {
      const span = updateBtn.querySelector("span") as HTMLElement;
      span.textContent = t("set.engineUpdating");
      updateBtn.disabled = true;
      try {
        const res = await api.updateEngine(e.name);
        if (res.ok) {
          toast("success", t("set.engineUpdated", { name: e.displayName, version: res.version ?? "✓" }));
        } else {
          toast("error", t("set.engineUpdateFailed", { name: e.displayName, message: res.message }));
        }
      } catch (err) {
        toast("error", String(err));
      } finally {
        void loadEngines();
      }
    });
  }
  return card;
}

async function loadSystem() {
  try {
    const info: SystemInfo = await api.systemInfo();
    (root.querySelector(".sys-version") as HTMLElement).textContent = info.appVersion;
    (root.querySelector(".sys-os") as HTMLElement).textContent = `${info.os} · ${info.arch}`;
    (root.querySelector(".sys-disk") as HTMLElement).textContent = info.diskFree != null ? fmtBytes(info.diskFree) : "—";
    (root.querySelector(".sys-data") as HTMLElement).textContent = info.dataDir;
    (root.querySelector(".sys-temp") as HTMLElement).textContent = info.tempDir;
    (root.querySelector(".sys-db") as HTMLElement).textContent = info.dbPath;
    (root.querySelector(".sys-db-size") as HTMLElement).textContent = fmtBytes(info.dbSize);

    if (settings?.advancedInfo) {
      const diag = root.querySelector(".diag") as HTMLElement;
      diag.hidden = false;
      const pre = diag.querySelector(".diag-log") as HTMLElement;
      pre.textContent = info.logTail.join("\n") || "—";
    }
  } catch {
    // system info is informational only
  }
}

async function checkUpdate() {
  const status = root.querySelector(".update-status") as HTMLElement;
  status.textContent = "…";
  try {
    const res = await api.checkAppUpdate();
    if (res.error) {
      status.textContent = res.error;
    } else if (res.updateAvailable) {
      status.textContent = t("set.updateAvailable", { version: res.latest ?? "" });
    } else {
      status.textContent = t("set.upToDate", { version: res.current });
    }
  } catch (e) {
    status.textContent = String(e);
  }
}

// ───────────────────────── browser integration UI ──────────────────────────

function errMsg(e: unknown): string {
  if (typeof e === "object" && e !== null && "message" in e) return String((e as { message: unknown }).message);
  return String(e);
}

function extStateLabel(state: string): string {
  switch (state) {
    case "installed":
      return t("set.browser.ext.installed");
    case "disabled":
      return t("set.browser.ext.disabled");
    case "not_installed":
      return t("set.browser.ext.not_installed");
    default:
      return t("set.browser.ext.unknown");
  }
}

function issueChip(code: string): string {
  const label = t(`set.browser.issue.${code}`);
  return `<span class="browser-issue-chip" title="${code}">${label === `set.browser.issue.${code}` ? code : label}</span>`;
}

function browserCardHtml(st: BrowserIntegrationStatus): string {
  const kind = st.browser;
  const connected = st.connected;
  const installLabel = st.storeUrl ? t("set.browser.openStore") : t("set.browser.installExtension");
  const facts: string[] = [];
  facts.push(
    `<div class="browser-fact"><span>${t("set.browser.fact.installed")}</span><b>${st.installed ? t("set.browser.browserYes") : t("set.browser.browserNo")}</b></div>`,
    `<div class="browser-fact"><span>${t("set.browser.fact.extension")}</span><b>${extStateLabel(st.extension.state)}</b></div>`,
    `<div class="browser-fact"><span>${t("set.browser.fact.components")}</span><b>${st.componentsReady ? t("set.browser.componentsReady") : t("set.browser.componentsNeedRepair")}</b></div>`,
    `<div class="browser-fact"><span>${t("set.browser.fact.host")}</span><b>${st.hostRegistered ? t("set.browser.hostReady") : t("set.browser.hostMissing")}</b></div>`,
  );
  if (st.bundledVersion || st.connectedVersion || st.extension.version) {
    facts.push(
      `<div class="browser-fact"><span>${t("set.browser.fact.versions")}</span><b dir="ltr">${st.connectedVersion ?? st.extension.version ?? "—"}${st.bundledVersion ? ` / ${st.bundledVersion}` : ""}</b></div>`,
    );
  }
  facts.push(
    `<div class="browser-fact browser-fact-wide"><span>${t("set.browser.fact.extensionDir")}</span><b class="mono" dir="ltr">${escapeHtml(st.extensionDir)}</b></div>`,
  );

  const issues = st.issues.length
    ? `<div class="browser-issues">${st.issues.map(issueChip).join("")}</div>`
    : "";

  return `
    <div class="browser-card-head">
      ${browserLogo(kind)}
      <div class="browser-card-title">
        <b>${escapeHtml(st.name)}</b>
        <span class="browser-installed-tag ${st.installed ? "ok" : "muted"}">${st.installed ? t("set.browser.browserInstalled") : t("set.browser.browserMissing")}</span>
      </div>
      <span class="browser-conn ${connected ? "ok" : "bad"}">
        <span class="engine-dot ${connected ? "ok" : "bad"}"></span>
        <span>${connected ? t("set.browser.connected") : t("set.browser.disconnected")}</span>
      </span>
    </div>
    ${st.lastSeenSecs != null && connected ? `<div class="browser-lastseen">${t("set.browser.lastSeen", { secs: st.lastSeenSecs })}</div>` : ""}
    <div class="browser-facts">${facts.join("")}</div>
    ${issues}
    <div class="browser-actions">
      <button type="button" class="btn btn-primary btn-mini" data-bact="store" data-browser="${kind}">${icon("download")}<span>${installLabel}</span></button>
      <button type="button" class="btn btn-mini" data-bact="folder" data-browser="${kind}">${icon("folderOpen")}<span>${t("set.browser.openFolder")}</span></button>
      <button type="button" class="btn btn-mini" data-bact="copy" data-browser="${kind}">${icon("copy")}<span>${t("set.browser.copyPath")}</span></button>
      <button type="button" class="btn btn-mini" data-bact="check" data-browser="${kind}">${icon("refresh")}<span>${t("set.browser.checkConnection")}</span></button>
      <button type="button" class="btn btn-mini" data-bact="repair" data-browser="${kind}">${icon("settings")}<span>${t("set.browser.repair")}</span></button>
      <button type="button" class="btn btn-mini" data-bact="reinstall" data-browser="${kind}">${icon("retry")}<span>${t("set.browser.reinstall")}</span></button>
      <button type="button" class="btn btn-mini btn-danger-ghost" data-bact="remove" data-browser="${kind}">${icon("trash")}<span>${t("set.browser.remove")}</span></button>
    </div>
    <details class="browser-steps"${browserExpanded[kind] ? " open" : ""}>
      <summary>${t("set.browser.stepsTitle", { browser: st.name })}</summary>
      <div class="browser-steps-body" data-steps="1"></div>
    </details>`;
}

function escapeHtml(s: string): string {
  return s
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function renderBrowserCards(): void {
  for (const kind of BROWSER_KEYS) {
    const card = root?.querySelector(`[data-bcard="${kind}"]`) as HTMLElement | null;
    if (!card) continue;
    const st = browserStatuses[kind];
    if (!st) {
      card.innerHTML = `<div class="browser-card-loading">${t("set.browser.loading")}</div>`;
      continue;
    }
    card.innerHTML = browserCardHtml(st);
    const body = card.querySelector('[data-steps="1"]') as HTMLElement | null;
    if (body) body.textContent = t(`set.browser.steps.${kind}`, { extPath: st.extensionDir });
    if (browserBusy[kind]) {
      for (const b of Array.from(card.querySelectorAll("button"))) {
        (b as HTMLButtonElement).disabled = true;
      }
    }
  }
}

function renderSetupReport(): void {
  const box = root?.querySelector(".browser-setup-report") as HTMLElement | null;
  if (!box) return;
  const last = browserLastSetup;
  if (!last || !last.reports?.length) {
    box.hidden = true;
    box.innerHTML = "";
    return;
  }
  box.hidden = false;
  const rows = last.reports
    .map((r) => {
      const name = browserStatuses[r.browser]?.name ?? r.browser;
      const fixed = r.fixed.length
        ? `<span class="browser-report-fixed">${t("set.browser.reportFixed", { list: r.fixed.map((c) => t(`set.browser.issue.${c}`) === `set.browser.issue.${c}` ? c : t(`set.browser.issue.${c}`)).join("، ") })}</span>`
        : "";
      const msg = r.message ? `<span class="browser-report-msg">${escapeHtml(r.message)}</span>` : "";
      return `<div class="browser-report-row ${r.ok ? "ok" : "bad"}">
        <b>${escapeHtml(name)}</b>
        <span class="browser-report-state">${r.ok ? "✓" : "✕"}</span>
        ${fixed}${msg}
      </div>`;
    })
    .join("");
  box.innerHTML = `<div class="browser-report-title">${icon("check")}<span>${t("set.browser.reportTitle")}</span></div>${rows}`;
}

function statusSignature(map: Record<string, BrowserIntegrationStatus>): string {
  return BROWSER_KEYS.map((k) => {
    const s = map[k];
    if (!s) return "x";
    return [
      k,
      s.connected ? 1 : 0,
      s.installed ? 1 : 0,
      s.extension.state,
      s.extension.version ?? "",
      s.connectedVersion ?? "",
      s.componentsReady ? 1 : 0,
      s.hostRegistered ? 1 : 0,
      s.issues.join(","),
    ].join("|");
  }).join(";");
}

async function refreshBrowserStatuses(force = false): Promise<void> {
  if (Object.values(browserBusy).some(Boolean)) return;
  try {
    const list = await api.browserStatus();
    const map: Record<string, BrowserIntegrationStatus> = {};
    for (const st of list) map[st.browser] = st;
    const sig = statusSignature(map);
    if (!force && sig === browserStatusSig) return;
    browserStatusSig = sig;
    browserStatuses = { ...browserStatuses, ...map };
    renderBrowserCards();
  } catch {
    /* status endpoint unavailable during startup: next poll retries */
  }
}

async function loadBrowsers(initial: boolean): Promise<void> {
  try {
    const [list, last] = await Promise.all([
      api.browserStatus(),
      api.browserLastSetup().catch(() => null),
    ]);
    const map: Record<string, BrowserIntegrationStatus> = {};
    for (const st of list) map[st.browser] = st;
    browserStatuses = map;
    browserLastSetup = last;
    browserStatusSig = statusSignature(map);
    renderBrowserCards();
    renderSetupReport();
  } catch (e) {
    if (initial) toast("error", errMsg(e));
  }
  if (initial) {
    window.clearInterval(browserRefreshTimer);
    browserRefreshTimer = window.setInterval(() => void refreshBrowserStatuses(false), 4000);
  }
}

async function onBrowserAction(act: string, kind: string, _btn: HTMLButtonElement): Promise<void> {
  if (browserBusy[kind]) return;
  if (act === "remove") {
    const name = browserStatuses[kind]?.name ?? kind;
    const ok = await confirmDialog({
      title: t("set.browser.removeTitle", { browser: name }),
      body: t("set.browser.removeBody"),
      confirmText: t("actions.confirm"),
      danger: true,
    });
    if (!ok.ok) return;
  }
  browserBusy[kind] = true;
  renderBrowserCards();
  try {
    switch (act) {
      case "store": {
        const res = await api.browserOpenStore(kind);
        if (res.mode === "store") toast("success", t("set.browser.storeOpened"));
        else toast("info", t("set.browser.folderOpened", { path: res.folder ?? "" }));
        break;
      }
      case "folder": {
        const p = await api.browserOpenFolder(kind);
        toast("info", t("set.browser.folderOpened", { path: p }));
        break;
      }
      case "copy": {
        const p = await api.browserCopyPath(kind);
        toast("success", t("set.browser.copied", { path: p }));
        break;
      }
      case "check": {
        const st = await api.browserCheckConnection(kind);
        browserStatuses[kind] = st;
        if (st.connected) toast("success", t("set.browser.connectedToast", { browser: st.name }));
        else toast("error", t("set.browser.notConnectedToast", { browser: st.name }));
        break;
      }
      case "repair":
      case "reinstall": {
        const rep = await api.browserSetup(kind, act);
        browserStatuses[kind] = rep.status;
        if (rep.ok) {
          toast("success", t("set.browser.setupOk", { browser: rep.status.name }));
        } else {
          toast("error", t("set.browser.setupFailed", { browser: rep.status.name, error: rep.message ?? "" }));
        }
        await loadBrowsers(false);
        break;
      }
      case "remove": {
        const rep = await api.browserRemove(kind);
        browserStatuses[kind] = rep.status;
        toast(rep.ok ? "success" : "error", rep.ok ? t("set.browser.removed", { browser: rep.status.name }) : (rep.message ?? "error"));
        await loadBrowsers(false);
        break;
      }
    }
  } catch (e) {
    toast("error", errMsg(e));
    await refreshBrowserStatuses(true);
  } finally {
    browserBusy[kind] = false;
    renderBrowserCards();
  }
}

async function onBrowserGlobal(act: string, btn: HTMLButtonElement): Promise<void> {
  if (Object.values(browserBusy).some(Boolean)) return;
  if (act === "reinstall-all") {
    const ok = await confirmDialog({
      title: t("set.browser.reinstallAllTitle"),
      body: t("set.browser.reinstallAllBody"),
      confirmText: t("actions.confirm"),
      danger: true,
    });
    if (!ok.ok) return;
  }
  btn.disabled = true;
  try {
    if (act === "repair-all" || act === "reinstall-all") {
      const mode = act === "reinstall-all" ? "reinstall" : "repair";
      const res = await api.browserSetupAll(mode);
      browserLastSetup = res;
      for (const r of res.reports) browserStatuses[r.browser] = r.status;
      renderBrowserCards();
      renderSetupReport();
      if (res.allOk) toast("success", t("set.browser.setupAllOk"));
      else toast("error", t("set.browser.setupAllPartial"));
    } else if (act === "updates") {
      const rep = await api.browserCheckUpdates();
      const box = root.querySelector(".browser-update-report") as HTMLElement | null;
      if (box) {
        box.hidden = false;
        const rows = rep.items
          .map((it) => {
            const name = browserStatuses[it.browser]?.name ?? it.browser;
            const status = it.updateAvailable
              ? `<span class="browser-report-state bad">${t("set.browser.updateNeeded")}</span>`
              : it.connected || it.installedVersion
                ? `<span class="browser-report-state ok">${t("set.browser.upToDate")}</span>`
                : `<span class="browser-report-state muted">${t("set.browser.notInstalledStatus")}</span>`;
            return `<div class="browser-report-row"><b>${escapeHtml(name)}</b><span class="browser-report-ver" dir="ltr">${it.installedVersion ?? "—"} / ${it.bundledVersion ?? "—"}</span>${status}</div>`;
          })
          .join("");
        box.innerHTML = `<div class="browser-report-title">${icon("refresh")}<span>${t("set.browser.updatesTitle", { version: rep.bundledVersion ?? "—" })}</span></div>${rows}${rep.componentsUpdated ? `<div class="browser-report-note">${t("set.browser.componentsUpdated")}</div>` : ""}`;
      }
      const anyUpdate = rep.items.some((i) => i.updateAvailable);
      toast(anyUpdate ? "info" : "success", anyUpdate ? t("set.browser.updatesFound") : t("set.browser.updatesNone"));
      await loadBrowsers(false);
    }
  } catch (e) {
    toast("error", errMsg(e));
  } finally {
    btn.disabled = false;
  }
}

export function teardownSettings() {
  window.clearTimeout(saveTimer);
  window.clearInterval(browserRefreshTimer);
  browserRefreshTimer = undefined;
}
