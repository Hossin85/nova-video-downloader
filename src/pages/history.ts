// History page: search, filters, sort, delete / clear.
import { api } from "../services/api";
import type { DownloadView } from "../services/types";
import { recordOf } from "../services/types";
import { confirmDialog } from "../components/modal";
import { toast } from "../components/toast";
import { icon } from "../components/icons";
import { t, lang } from "../i18n";
import { fmtBytes, fmtDateTime, qualityLabel } from "../services/format";

let root: HTMLElement;
let views: DownloadView[] = [];
let query = "";
let status = "";
let sort = "newest";

export function renderHistory(): HTMLElement {
  root = document.createElement("section");
  root.className = "page page-history";
  build();
  void load();
  return root;
}

function build() {
  root.innerHTML = `
    <div class="page-head">
      <h1>${t("hist.title")}</h1>
      <button class="btn btn-mini btn-danger-ghost" data-act="clear">${icon("trash")}<span>${t("actions.clearAll")}</span></button>
    </div>
    <div class="hist-toolbar card">
      <div class="search-wrap">${icon("search")}<input id="hist-search" type="text" placeholder="${t("hist.searchPlaceholder")}" dir="auto"/></div>
      <div class="hist-filters">
        <div class="seg" data-role="filter">
          <button data-v="">${t("hist.filterAll")}</button>
          <button data-v="completed">${t("hist.filterCompleted")}</button>
          <button data-v="failed">${t("hist.filterFailed")}</button>
          <button data-v="cancelled">${t("hist.filterCancelled")}</button>
        </div>
        <div class="seg" data-role="sort">
          <button data-v="newest">${t("hist.sortNewest")}</button>
          <button data-v="oldest">${t("hist.sortOldest")}</button>
          <button data-v="name">${t("hist.sortName")}</button>
        </div>
      </div>
    </div>
    <div class="hist-list"></div>
    <div class="empty-state hist-empty" hidden>
      ${icon("history")}
      <p class="empty-title">${t("hist.empty")}</p>
    </div>
  `;

  let debounce: number | undefined;
  root.querySelector("#hist-search")!.addEventListener("input", (e) => {
    query = (e.target as HTMLInputElement).value.trim();
    window.clearTimeout(debounce);
    debounce = window.setTimeout(() => void load(), 300);
  });

  root.querySelectorAll(".seg").forEach((seg) => {
    seg.addEventListener("click", (e) => {
      const btn = (e.target as HTMLElement).closest("button") as HTMLElement;
      seg.querySelectorAll("button").forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      const role = (seg as HTMLElement).dataset.role;
      if (role === "filter") status = btn.dataset.v ?? "";
      if (role === "sort") sort = btn.dataset.v ?? "newest";
      void load();
    });
    (seg.querySelectorAll("button")[0] as HTMLElement).classList.add("active");
  });

  root.addEventListener("click", async (e) => {
    const btn = (e.target as HTMLElement).closest("[data-act]") as HTMLElement | null;
    if (!btn) return;
    const act = btn.dataset.act;
    const id = btn.closest("[data-id]")?.getAttribute("data-id") ?? "";
    switch (act) {
      case "clear": {
        const res = await confirmDialog({
          title: t("actions.clearAll"),
          body: t("hist.clearConfirm"),
          danger: true,
          confirmText: t("actions.confirm"),
        });
        if (res.ok) {
          await api.clearHistory();
          await load();
          toast("success", t("hist.title"));
        }
        break;
      }
      case "open": {
        const v = views.find((x) => recordOf(x).id === id);
        const path = v ? recordOf(v).outPath : null;
        if (path) await api.openFileLocation(path);
        break;
      }
      case "play": {
        const v = views.find((x) => recordOf(x).id === id);
        const path = v ? recordOf(v).outPath : null;
        if (path) await api.openFile(path);
        break;
      }
      case "remove": {
        const res = await confirmDialog({
          title: t("actions.remove"),
          body: t("hist.deleteConfirm"),
          checkbox: t("dl.deleteFileAlso"),
          danger: true,
          confirmText: t("actions.confirm"),
        });
        if (res.ok) {
          await api.deleteHistoryRecord(id, res.checked);
          if (res.checked) toast("info", t("hist.fileDeleted"));
          await load();
        }
        break;
      }
      default:
        break;
    }
  });
}

async function load() {
  views = await api.getHistory({
    query: query || undefined,
    status: status || undefined,
    sort,
  });
  renderList();
}

function renderList() {
  const list = root.querySelector(".hist-list") as HTMLElement;
  list.innerHTML = "";
  const emptyEl = root.querySelector(".hist-empty") as HTMLElement;
  emptyEl.hidden = views.length > 0;

  for (const view of views) {
    const rec = recordOf(view);
    const row = document.createElement("article");
    row.className = "hist-row card";
    row.dataset.id = rec.id;
    const locale = lang();
    row.innerHTML = `
      <img class="hist-thumb" alt=""/>
      <div class="hist-main">
        <h3 class="hist-title" dir="auto"></h3>
        <div class="hist-meta">
          <span class="hist-date"></span>
          <span class="hist-quality"></span>
          <span class="hist-size"></span>
          <span class="hist-status st-badge"></span>
        </div>
        <p class="hist-path" dir="ltr"></p>
      </div>
      <div class="hist-actions">
        <button class="btn btn-icon" data-act="play" title="${t("actions.play")}">${icon("play")}</button>
        <button class="btn btn-icon" data-act="open" title="${t("actions.openFolder")}">${icon("folderOpen")}</button>
        <button class="btn btn-icon btn-danger-ghost" data-act="remove" title="${t("actions.remove")}">${icon("trash")}</button>
      </div>`;
    const img = row.querySelector("img") as HTMLImageElement;
    if (rec.thumbnail) {
      img.src = rec.thumbnail;
      img.addEventListener("error", () => (img.style.visibility = "hidden"));
    } else {
      img.style.visibility = "hidden";
    }
    (row.querySelector(".hist-title") as HTMLElement).textContent = rec.title;
    (row.querySelector(".hist-date") as HTMLElement).textContent = fmtDateTime(rec.completedAt ?? rec.createdAt, locale);
    (row.querySelector(".hist-quality") as HTMLElement).textContent = rec.qualityLabel ?? "";
    (row.querySelector(".hist-size") as HTMLElement).textContent = fmtBytes(rec.totalBytes);
    const st = row.querySelector(".hist-status") as HTMLElement;
    st.textContent = t(`state.${rec.status}`);
    st.className = `hist-status st-badge st-${rec.status}`;
    (row.querySelector(".hist-path") as HTMLElement).textContent = rec.outPath ?? rec.webpageUrl;
    list.appendChild(row);
  }
  void qualityLabel; // keep import used across refactors
}
