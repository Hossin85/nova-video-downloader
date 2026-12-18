// Settings page: general / downloads / appearance / engines / system info.
import { api } from "../services/api";
import type { EngineInfo, Settings, SystemInfo } from "../services/types";
import { Dropdown } from "../components/dropdown";
import { icon } from "../components/icons";
import { toast } from "../components/toast";
import { t, setLang } from "../i18n";
import { fmtBytes } from "../services/format";
import { setNotificationSettings } from "../components/toast";

let root: HTMLElement;
let settings: Settings | null = null;
let saveTimer: number | undefined;

function scheduleSave(patch: Partial<Settings>) {
  if (!settings) return;
  settings = { ...settings, ...patch };
  window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(async () => {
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
      toast("error", String(e));
    }
  }, 350);
}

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
  toggle(gen.body, t("set.notifications"), "notifications");
  root.appendChild(gen.wrap);

  // ── downloads ──────────────────────────────────────────────────────────
  const dl = section(t("set.section.downloads"), "download");
  addFolderRow(dl.body, t("set.defaultDir"));
  toggle(dl.body, t("set.siteSubfolder"), "useSiteSubfolder");
  addStepper(dl.body, t("set.maxConcurrent"), "maxConcurrentDownloads", 1, 6);
  addStepper(dl.body, t("set.connections"), "connectionsPerDownload", 1, 8);
  addStepper(dl.body, t("set.fragmentConc"), "fragmentConcurrency", 1, 16);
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
    ${e.name !== "ffprobe" ? `<div class="engine-actions"><button class="btn btn-mini" data-act="update">${icon("retry")}<span>${t("set.engineUpdate")}</span></button></div>` : ""}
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

export function teardownSettings() {
  window.clearTimeout(saveTimer);
}
