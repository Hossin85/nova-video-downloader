// In-app capture window: shown when the browser extension hands a download
// link / in-page download button to the NOVA engine. The actual download is
// created by the Rust backend through the existing DownloadManager; this
// component only collects the user's confirmation, filename and folder.
import { api, type CmdError } from "../services/api";
import type { CaptureProbe, CaptureRequest } from "../services/types";
import { icon } from "./icons";
import { t } from "../i18n";
import { toast } from "./toast";
import { store } from "../services/store";

export interface CaptureController {
  enqueue: (req: CaptureRequest) => void;
  resolve: (requestId: string, action: string) => void;
  dispose: () => void;
}

const BROWSER_NAMES: Record<string, string> = {
  chrome: "Chrome",
  brave: "Brave",
  edge: "Edge",
  firefox: "Firefox",
};

function fmtBytes(n: number | null | undefined): string {
  if (n == null || !Number.isFinite(n) || n < 0) return "—";
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v >= 100 ? 0 : v >= 10 ? 1 : 2)} ${units[i]}`;
}

function errText(e: unknown): string {
  if (typeof e === "object" && e !== null && "message" in e) {
    return String((e as CmdError).message);
  }
  return String(e);
}

export function createCaptureController(): CaptureController {
  const queue: CaptureRequest[] = [];
  let current: CaptureRequest | null = null;
  let overlay: HTMLElement | null = null;
  let disposed = false;
  let busy = false;
  let probeToken = 0;
  let chosenDir: string | null = null;
  let defaultDir: string | null = null;
  let defaultDirLoaded = false;

  async function ensureDefaultDir(): Promise<void> {
    if (defaultDirLoaded) return;
    defaultDirLoaded = true;
    try {
      const s = await api.getSettings();
      defaultDir = s.defaultDir ?? null;
    } catch {
      defaultDir = null;
    }
  }

  function closeOverlay(): void {
    if (!overlay) return;
    const el = overlay;
    overlay = null;
    el.classList.remove("open");
    window.setTimeout(() => el.remove(), 180);
  }

  function setField(sel: string, value: string): void {
    const el = overlay?.querySelector(sel) as HTMLElement | null;
    if (el) el.textContent = value;
  }

  function currentSaveDir(): string | null {
    return chosenDir ?? defaultDir;
  }

  function updateSaveDirLabel(): void {
    const dir = currentSaveDir();
    setField(".cap-folder", dir ?? t("capture.defaultFolder"));
    const note = overlay?.querySelector(".cap-folder-note") as HTMLElement | null;
    if (note) note.textContent = dir ? "" : t("capture.defaultFolderHint");
    const folderEl = overlay?.querySelector(".cap-folder") as HTMLElement | null;
    if (folderEl) folderEl.title = dir ?? "";
  }

  function setBusy(v: boolean): void {
    busy = v;
    if (!overlay) return;
    for (const b of Array.from(overlay.querySelectorAll("button"))) {
      (b as HTMLButtonElement).disabled = v;
    }
  }

  function applyProbe(p: CaptureProbe | null, req: CaptureRequest): void {
    if (!overlay || current?.requestId !== req.requestId) return;
    const sizeEl = overlay.querySelector(".cap-size") as HTMLElement | null;
    const typeEl = overlay.querySelector(".cap-type") as HTMLElement | null;
    const nameInput = overlay.querySelector(".cap-name-input") as HTMLInputElement | null;
    const urlEl = overlay.querySelector(".cap-url") as HTMLElement | null;
    const extra = overlay.querySelector(".cap-probe-note") as HTMLElement | null;

    if (!p) {
      if (sizeEl) sizeEl.textContent = t("capture.unknown");
      if (typeEl) typeEl.textContent = t("capture.unknown");
      return;
    }
    if (sizeEl) sizeEl.textContent = p.size != null ? fmtBytes(p.size) : t("capture.unknown");
    if (typeEl) typeEl.textContent = p.mime ?? t("capture.unknown");
    if (p.finalUrl && p.finalUrl !== req.url && urlEl) {
      urlEl.title = p.finalUrl;
    }
    // Server-provided filename only fills the field when the page gave none.
    if (p.filename && nameInput && !nameInput.value.trim()) {
      nameInput.value = p.filename;
    }
    if (extra) {
      const notes: string[] = [];
      if (p.acceptsRanges) notes.push(t("capture.resumable"));
      if (p.error) notes.push(t("capture.probeError", { error: p.error }));
      extra.textContent = notes.join(" · ");
    }
  }

  async function probe(req: CaptureRequest): Promise<void> {
    const token = ++probeToken;
    try {
      const p = await api.browserProbeCapture(req.requestId);
      if (disposed || token !== probeToken) return;
      applyProbe(p, req);
    } catch {
      if (token === probeToken) applyProbe(null, req);
    }
  }

  function show(req: CaptureRequest): void {
    current = req;
    chosenDir = null;
    busy = false;
    closeOverlay();

    const el = document.createElement("div");
    el.className = "modal-overlay capture-overlay";
    el.innerHTML = `
      <div class="modal capture-modal" role="dialog" aria-modal="true" aria-labelledby="cap-title">
        <div class="capture-head">
          <div class="capture-icon">${icon("download")}</div>
          <div class="capture-head-text">
            <h3 id="cap-title" class="modal-title">${t("capture.title")}</h3>
            <span class="capture-source"></span>
          </div>
        </div>

        <div class="capture-body">
          <label class="capture-field">
            <span class="capture-label">${t("capture.filename")}</span>
            <input class="cap-name-input capture-input" type="text" dir="auto" spellcheck="false" />
          </label>

          <div class="capture-meta">
            <div class="capture-meta-item">
              <span class="capture-label">${t("capture.size")}</span>
              <b class="cap-size">…</b>
            </div>
            <div class="capture-meta-item">
              <span class="capture-label">${t("capture.type")}</span>
              <b class="cap-type" dir="ltr">…</b>
            </div>
            <div class="capture-meta-item capture-meta-session">
              <span class="capture-label">${t("capture.session")}</span>
              <b class="cap-session"></b>
            </div>
          </div>

          <div class="capture-row">
            <span class="capture-label">${t("capture.titleLabel")}</span>
            <span class="cap-title-text"></span>
          </div>
          <div class="capture-row">
            <span class="capture-label">${t("capture.url")}</span>
            <span class="cap-url mono" dir="ltr"></span>
          </div>

          <div class="capture-folder-box">
            <div class="capture-folder-top">
              <span class="capture-label">${t("capture.folder")}</span>
              <button type="button" class="btn btn-mini" data-act="change-folder">${icon("folderOpen")}<span>${t("capture.changeFolder")}</span></button>
            </div>
            <div class="cap-folder mono" dir="ltr"></div>
            <div class="cap-folder-note capture-hint"></div>
          </div>
          <div class="cap-probe-note capture-hint"></div>
        </div>

        <div class="capture-actions">
          <button type="button" class="btn btn-ghost" data-act="browser">${t("capture.useBrowser")}</button>
          <span class="capture-actions-spacer"></span>
          <button type="button" class="btn btn-ghost" data-act="cancel">${t("actions.cancel")}</button>
          <button type="button" class="btn btn-primary" data-act="start">${icon("download")}<span>${t("capture.start")}</span></button>
        </div>
      </div>`;
    document.body.appendChild(el);
    overlay = el;
    requestAnimationFrame(() => el.classList.add("open"));

    // Fill the static fields.
    const browserName = BROWSER_NAMES[req.browser] ?? req.browser ?? "";
    (el.querySelector(".capture-source") as HTMLElement).textContent = t("capture.fromBrowser", {
      browser: browserName,
    });
    (el.querySelector(".cap-title-text") as HTMLElement).textContent =
      req.title || req.linkText || t("capture.untitled");
    (el.querySelector(".cap-url") as HTMLElement).textContent = req.url;
    (el.querySelector(".cap-url") as HTMLElement).title = req.url;
    (el.querySelector(".cap-session") as HTMLElement).textContent = req.hasSession
      ? t("capture.sessionYes")
      : t("capture.sessionNo");
    const nameInput = el.querySelector(".cap-name-input") as HTMLInputElement;
    nameInput.value = req.filename || "";
    nameInput.placeholder = t("capture.filenamePlaceholder");

    const startBtn = el.querySelector('[data-act="start"]') as HTMLButtonElement;
    const cancelBtn = el.querySelector('[data-act="cancel"]') as HTMLButtonElement;
    const browserBtn = el.querySelector('[data-act="browser"]') as HTMLButtonElement;
    const folderBtn = el.querySelector('[data-act="change-folder"]') as HTMLButtonElement;

    const decide = async (action: "app" | "cancel" | "browser") => {
      if (busy || !current || current.requestId !== req.requestId) return;
      if (action === "app") {
        const name = nameInput.value.trim();
        if (!name) {
          toast("error", t("capture.filenameRequired"));
          nameInput.focus();
          return;
        }
      }
      setBusy(true);
      const startLabel = startBtn.querySelector("span");
      if (action === "app" && startLabel) startLabel.textContent = t("capture.starting");
      try {
        const res = await api.browserCaptureDecide(
          req.requestId,
          action,
          action === "app" ? currentSaveDir() : null,
          action === "app" ? nameInput.value.trim() : null,
        );
        if (disposed) return;
        if (action === "app") {
          if (res.download) {
            store.handle({ type: "state", id: res.download.id as string, status: "queued", error: null, errorCode: null });
            try {
              const views = await api.listDownloads({});
              store.seed(views);
            } catch {
              /* the next live event refreshes the list */
            }
          }
          toast("success", res.duplicate ? t("capture.alreadyQueued") : t("capture.queued"));
        } else if (action === "cancel") {
          toast("info", t("capture.cancelled"));
        }
        // The backend emits browser-capture-resolved for all paths; resolve()
        // also handles the (rare) case where the event raced the response.
        finishLocal(req.requestId);
      } catch (e) {
        if (disposed) return;
        toast("error", t("capture.failed", { error: errText(e) }));
        finishLocal(req.requestId);
      }
    };

    startBtn.addEventListener("click", () => void decide("app"));
    cancelBtn.addEventListener("click", () => void decide("cancel"));
    browserBtn.addEventListener("click", () => void decide("browser"));
    folderBtn.addEventListener("click", async () => {
      if (busy) return;
      try {
        const dir = await api.chooseFolder();
        if (dir && current?.requestId === req.requestId) {
          chosenDir = dir;
          updateSaveDirLabel();
        }
      } catch (e) {
        toast("error", errText(e));
      }
    });
    el.addEventListener("keydown", (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        void decide("cancel");
      } else if (e.key === "Enter" && document.activeElement === nameInput) {
        e.preventDefault();
        void decide("app");
      }
    });

    nameInput.addEventListener("input", () => {
      // Never let path separators or control chars reach the backend name.
      const cleaned = nameInput.value.replace(/[\\/:*?"<>|\u0000-\u001f]/g, "");
      if (cleaned !== nameInput.value) nameInput.value = cleaned;
    });

    void ensureDefaultDir().then(() => {
      if (current?.requestId === req.requestId) updateSaveDirLabel();
    });
    updateSaveDirLabel();
    void probe(req);
    window.setTimeout(() => nameInput.focus(), 60);
  }

  /** Local cleanup after a decision or backend-side resolution. */
  function finishLocal(requestId: string): void {
    if (current?.requestId === requestId) {
      current = null;
      busy = false;
      probeToken++;
      closeOverlay();
      const next = queue.shift();
      if (next && !disposed) {
        window.setTimeout(() => {
          if (!current && !disposed) show(next);
        }, 190);
      }
    } else {
      const idx = queue.findIndex((q) => q.requestId === requestId);
      if (idx >= 0) queue.splice(idx, 1);
    }
  }

  return {
    enqueue(req: CaptureRequest) {
      if (disposed) return;
      if (current?.requestId === req.requestId) return;
      if (queue.some((q) => q.requestId === req.requestId)) return;
      if (!current) show(req);
      else queue.push(req);
    },
    resolve(requestId: string) {
      finishLocal(requestId);
    },
    dispose() {
      disposed = true;
      closeOverlay();
      current = null;
      queue.length = 0;
    },
  };
}
