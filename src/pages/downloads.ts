// Downloads page: queue toolbar + live download cards.
import { api } from "../services/api";
import { store } from "../services/store";
import type { DownloadRow } from "../services/store";
import { confirmDialog } from "../components/modal";
import { toast, systemNotify } from "../components/toast";
import { icon } from "../components/icons";
import { t } from "../i18n";
import { fmtBytes, fmtEta, fmtPercent, fmtSpeed } from "../services/format";

let root: HTMLElement;
let unsub: (() => void) | null = null;
let renderedIds = new Map<string, HTMLElement>();
let lastStatus = new Map<string, string>();
let seedTimer: number | undefined;

export function renderDownloads(): HTMLElement {
  root = document.createElement("section");
  root.className = "page page-downloads";
  build();
  void seed();
  unsub?.();
  unsub = store.subscribe(() => {
    // Status transitions (e.g. completed) can change server-owned fields such
    // as outPath / totalBytes: refresh the rows from the backend once.
    let transitioned = false;
    for (const row of store.all()) {
      const id = row.record.id;
      const st = row.record.status;
      const prev = lastStatus.get(id);
      if (prev !== undefined && prev !== st) transitioned = true;
      lastStatus.set(id, st);
    }
    if (transitioned) seedSoon();
    scheduleRender();
  });
  return root;
}

export function teardownDownloads() {
  unsub?.();
  unsub = null;
  window.clearTimeout(seedTimer);
}

function seedSoon() {
  window.clearTimeout(seedTimer);
  seedTimer = window.setTimeout(() => void seed(), 120);
}

async function seed() {
  try {
    const views = await api.listDownloads({});
    store.seed(views);
  } catch {
    // transient backend error — the next event will retry
  }
}

let renderQueued = false;
function scheduleRender() {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => {
    renderQueued = false;
    if (!root?.isConnected) return;
    renderList();
    renderToolbar();
  });
}

function build() {
  root.innerHTML = `
    <div class="page-head">
      <h1>${t("dl.title")}</h1>
      <div class="dl-toolbar">
        <span class="chip chip-info dl-count" hidden></span>
        <button class="btn btn-mini" data-act="pause-queue">${icon("pause")}<span>${t("dl.pauseQueue")}</span></button>
        <button class="btn btn-mini" data-act="resume-queue">${icon("resume")}<span>${t("dl.resumeQueue")}</span></button>
        <button class="btn btn-mini" data-act="resume-paused">${icon("play")}<span>${t("dl.resumePaused")}</span></button>
        <button class="btn btn-mini btn-danger-ghost" data-act="cancel-all">${icon("close")}<span>${t("dl.cancelAll")}</span></button>
      </div>
    </div>
    <div class="dl-list"></div>
    <div class="empty-state dl-empty" hidden>
      ${icon("download")}
      <p class="empty-title">${t("dl.empty")}</p>
      <p class="empty-hint">${t("dl.emptyHint")}</p>
    </div>
  `;
  root.addEventListener("click", async (e) => {
    const btn = (e.target as HTMLElement).closest("[data-act]") as HTMLElement | null;
    if (!btn) return;
    const act = btn.dataset.act;
    const id = btn.closest("[data-id]")?.getAttribute("data-id") ?? "";
    try {
      switch (act) {
        case "pause-queue":
          await api.queuePauseAll();
          toast("info", t("dl.pauseQueue"));
          break;
        case "resume-queue":
          await api.queueResumeAll();
          toast("success", t("dl.resumeQueue"));
          break;
        case "resume-paused": {
          const n = await api.queueResumePaused();
          toast(n > 0 ? "success" : "info", n > 0 ? t("dl.resumePausedDone", { count: n }) : t("dl.resumePausedNone"));
          break;
        }
        case "start-all":
          await api.queueStartAll();
          break;
        case "cancel-all": {
          const res = await confirmDialog({
            title: t("dl.cancelAll"),
            body: t("dl.cancelAllConfirm"),
            confirmText: t("actions.confirm"),
            danger: true,
          });
          if (res.ok) await api.queueCancelAll();
          break;
        }
        case "pause":
          await api.pauseDownload(id);
          break;
        case "resume":
          await api.resumeDownload(id);
          break;
        case "cancel":
          await api.cancelDownload(id);
          break;
        case "retry":
          await api.retryDownload(id);
          break;
        case "open": {
          const row = store.get(id);
          if (row?.record.outPath) await api.openFileLocation(row.record.outPath);
          break;
        }
        case "play": {
          const row = store.get(id);
          if (row?.record.outPath) await api.openFile(row.record.outPath);
          break;
        }
        case "remove": {
          const row = store.get(id);
          if (!row) break;
          const res = await confirmDialog({
            title: t("dl.confirmDeleteTitle"),
            body: t("dl.confirmDeleteBody", { title: row.record.title }),
            checkbox: t("dl.deleteFileAlso"),
            confirmText: t("actions.confirm"),
            danger: true,
          });
          if (res.ok) {
            await api.removeDownload(id, res.checked);
            store.handle({ type: "removed", id });
          }
          break;
        }
        case "conflict-rename":
          await api.resolveConflict(id, "rename");
          break;
        case "conflict-overwrite":
          await api.resolveConflict(id, "overwrite");
          break;
        case "conflict-skip":
          await api.resolveConflict(id, "skip");
          break;
        case "move-up":
          await api.queueMove(id, "up");
          break;
        case "move-down":
          await api.queueMove(id, "down");
          break;
        case "priority": {
          const row = store.get(id);
          if (!row) break;
          const high = (row.record.priority ?? 0) > 0;
          await api.setPriority(id, high ? 0 : 1);
          break;
        }
        default:
          break;
      }
    } catch (err) {
      toast("error", String(err));
    }
    void seed();
  });
}

function renderToolbar() {
  const rows = store.sortedActive();
  const active = rows.filter((r) =>
    ["downloading", "merging", "converting"].includes(r.record.status),
  ).length;
  const queued = rows.filter((r) => r.record.status === "queued").length;
  const chip = root.querySelector(".dl-count") as HTMLElement;
  chip.hidden = active === 0 && queued === 0;
  chip.textContent =
    [active > 0 ? t("dl.active", { active }) : "", queued > 0 ? t("dl.queued", { queued }) : ""]
      .filter(Boolean)
      .join(" · ") || "";
  const emptyEl = root.querySelector(".dl-empty") as HTMLElement;
  emptyEl.hidden = rows.length > 0;
}

function renderList() {
  const list = root.querySelector(".dl-list") as HTMLElement;
  const rows = store.sortedActive();
  const seen = new Set<string>();
  for (const row of rows) {
    seen.add(row.record.id);
    let el = renderedIds.get(row.record.id);
    if (!el) {
      el = buildCard(row);
      renderedIds.set(row.record.id, el);
      list.appendChild(el);
    }
    updateCard(el, row);
  }
  // drop removed
  for (const [id, el] of [...renderedIds]) {
    if (!seen.has(id)) {
      el.remove();
      renderedIds.delete(id);
    }
  }
  // reorder in DOM to match sorted rows
  let prev: Element | null = null;
  for (const row of rows) {
    const el = renderedIds.get(row.record.id)!;
    if (prev) {
      prev.insertAdjacentElement("afterend", el);
    } else {
      list.prepend(el);
    }
    prev = el;
  }
}

function buildCard(row: DownloadRow): HTMLElement {
  const rec = row.record;
  const card = document.createElement("article");
  card.className = "dl-card card";
  card.dataset.id = rec.id;
  card.innerHTML = `
    <div class="dl-thumb-wrap"><img class="dl-thumb" alt=""/><span class="dl-quality"></span></div>
    <div class="dl-main">
      <div class="dl-top">
        <h3 class="dl-title"></h3>
        <span class="dl-state"></span>
      </div>
      <div class="dl-progress"><div class="dl-progress-fill"></div></div>
      <div class="dl-stats">
        <span class="dl-size"></span>
        <span class="dl-speed"></span>
        <span class="dl-eta"></span>
      </div>
      <div class="dl-conflict" hidden>
        <span></span>
        <div class="dl-conflict-btns">
          <button class="btn btn-mini" data-act="conflict-rename"></button>
          <button class="btn btn-mini" data-act="conflict-overwrite"></button>
          <button class="btn btn-mini btn-ghost" data-act="conflict-skip"></button>
        </div>
      </div>
      <div class="dl-error" hidden></div>
      <div class="dl-actions"></div>
    </div>
    <div class="dl-side">
      <button class="btn btn-icon btn-priority" data-act="priority" title="${t("dl.priorityHigh")}">${icon("star")}</button>
      <button class="btn btn-icon" data-act="move-up" title="${t("dl.moveUp")}">${icon("up")}</button>
      <button class="btn btn-icon" data-act="move-down" title="${t("dl.moveDown")}">${icon("down")}</button>
      <button class="btn btn-icon btn-danger-ghost" data-act="remove" title="${t("actions.remove")}">${icon("trash")}</button>
    </div>`;
  const img = card.querySelector("img") as HTMLImageElement;
  if (rec.thumbnail) {
    img.src = rec.thumbnail;
    img.addEventListener("error", () => {
      img.src = placeholderThumb();
    });
  } else {
    img.src = placeholderThumb();
  }
  (card.querySelector(".dl-title") as HTMLElement).textContent = rec.title;
  (card.querySelector(".dl-quality") as HTMLElement).textContent = rec.qualityLabel ?? "";
  const conflictSpan = card.querySelector(".dl-conflict > span") as HTMLElement;
  conflictSpan.textContent = t("dl.conflictBanner", { name: rec.filename ?? rec.title });
  const cBtns = card.querySelectorAll<HTMLElement>(".dl-conflict-btns .btn");
  cBtns[0].textContent = t("dl.conflictRename");
  cBtns[1].textContent = t("dl.conflictOverwrite");
  cBtns[2].textContent = t("dl.conflictSkip");
  return card;
}

function updateCard(card: HTMLElement, row: DownloadRow) {
  const rec = row.record;
  const live = row.live;
  const pct = live?.percent ?? (rec.totalBytes ? (rec.downloadedBytes / rec.totalBytes) * 100 : rec.status === "completed" ? 100 : 0);

  const stateEl = card.querySelector(".dl-state") as HTMLElement;
  stateEl.textContent = t(`state.${rec.status}`);
  stateEl.className = `dl-state st-${rec.status}`;

  const fill = card.querySelector(".dl-progress-fill") as HTMLElement;
  fill.style.width = `${Math.max(2, Math.min(100, pct))}%`;
  fill.className = `dl-progress-fill ${["downloading", "merging", "converting"].includes(rec.status) ? "active" : rec.status}`;

  const size = card.querySelector(".dl-size") as HTMLElement;
  const total = live?.total ?? rec.totalBytes;
  const done = live?.downloaded ?? rec.downloadedBytes;
  size.textContent =
    total != null ? `${fmtBytes(done)} / ${fmtBytes(total)}` : fmtBytes(done);
  const speed = card.querySelector(".dl-speed") as HTMLElement;
  speed.textContent = rec.status === "downloading" ? fmtSpeed(live?.speedBps) : "";
  const eta = card.querySelector(".dl-eta") as HTMLElement;
  eta.textContent =
    rec.status === "downloading"
      ? `${fmtEta(live?.etaSecs)} · ${fmtPercent(pct)}`
      : fmtPercent(pct);

  const prioBtn = card.querySelector(".btn-priority") as HTMLElement | null;
  if (prioBtn) {
    const high = (rec.priority ?? 0) > 0;
    prioBtn.classList.toggle("is-priority", high);
    prioBtn.title = high ? t("dl.priorityNormal") : t("dl.priorityHigh");
  }

  const conflict = card.querySelector(".dl-conflict") as HTMLElement;
  conflict.hidden = rec.status !== "conflict";

  const errEl = card.querySelector(".dl-error") as HTMLElement;
  if (rec.status === "failed") {
    errEl.hidden = false;
    const code = rec.errorCode ?? "other";
    const localized = t(`errors.${code}`);
    errEl.textContent = `${t("dl.errorLabel")}: ${localized !== `errors.${code}` ? localized : rec.error ?? ""}`;
  } else {
    errEl.hidden = true;
  }

  // Action buttons only depend on the lifecycle status: rebuild them only
  // when the status changes, never on every progress frame.
  const actions = card.querySelector(".dl-actions") as HTMLElement;
  if (actions.dataset.key === rec.status) return;
  actions.dataset.key = rec.status;
  const btnDefs: Array<{ act: string; ic: string; label: string }> = [];
  switch (rec.status) {
    case "downloading":
    case "merging":
    case "converting":
      btnDefs.push({ act: "pause", ic: "pause", label: t("actions.pause") });
      btnDefs.push({ act: "cancel", ic: "close", label: t("actions.cancel") });
      break;
    case "queued":
      btnDefs.push({ act: "cancel", ic: "close", label: t("actions.cancel") });
      break;
    case "paused":
      btnDefs.push({ act: "resume", ic: "resume", label: t("actions.resume") });
      btnDefs.push({ act: "cancel", ic: "close", label: t("actions.cancel") });
      break;
    case "failed":
    case "cancelled":
      btnDefs.push({ act: "retry", ic: "retry", label: t("actions.retry") });
      break;
    case "completed":
      btnDefs.push({ act: "play", ic: "play", label: t("actions.play") });
      btnDefs.push({ act: "open", ic: "folderOpen", label: t("actions.openFolder") });
      break;
    case "conflict":
      break;
  }
  actions.innerHTML = btnDefs
    .map((b) => `<button class="btn btn-mini" data-act="${b.act}">${icon(b.ic as never)}<span>${b.label}</span></button>`)
    .join("");
}

function placeholderThumb(): string {
  return (
    "data:image/svg+xml;utf8," +
    encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="10" fill="#1c2740"/><path d="M32 14v24m-10-10 10 10 10-10" stroke="#38bdf8" stroke-width="4" fill="none" stroke-linecap="round"/></svg>`,
    )
  );
}

/** System notifications on state transitions (called from app.ts). */
export function notifyStateChange(status: string, title: string) {
  if (status === "completed") {
    void systemNotify(t("notify.completed"), t("notify.completedBody", { title }));
  } else if (status === "failed") {
    void systemNotify(t("notify.failed"), t("notify.failedBody", { title }));
  }
}
