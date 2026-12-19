// Home page: URL bar, analysis, video card, real format list, download start.
import { api } from "../services/api";
import type { CmdError } from "../services/api";
import type { FormatOption, VideoInfo, CreateOptions, QuickPreview } from "../services/types";
import { Dropdown, closeAllDropdowns } from "../components/dropdown";
import { icon } from "../components/icons";
import { toast } from "../components/toast";
import { t } from "../i18n";
import { codecLabel, fmtBytes, fmtDuration, qualityLabel } from "../services/format";

interface HomeState {
  info: VideoInfo | null;
  preset: string;
  customVideo: FormatOption | null;
  customAudio: FormatOption | null;
  container: string;
  audioLang: string;
  subMode: string;
  outDir: string | null;
  showAll: boolean;
  /** instant title/thumbnail shown while the full analysis is still running */
  preview: QuickPreview | null;
}

const state: HomeState = {
  info: null,
  preset: "best",
  customVideo: null,
  customAudio: null,
  container: "original",
  audioLang: "",
  subMode: "",
  outDir: null,
  showAll: false,
  preview: null,
};

let root: HTMLElement;
let analyzing = false;
let analyzingUrl = "";
let analyzeSeq = 0;
let starting = false;
let clipboardUrl: string | null = null;
let autoAnalyze = true;
let elapsedTimer: number | undefined;

const looksLikeUrl = (v: string) => /^https?:\/\/\S+$/i.test(v.trim());

// mirrors nova-core/src/security/filename.rs (display only)
function sanitizePreview(name: string): string {
  const cleaned = name
    .replace(/[<>:"/\\|?*]/g, "_")
    .replace(/[\u202A-\u202E\u200E\u200F]/g, "")
    .replace(/_{2,}/g, "_")
    .trim()
    .replace(/^\.+/, "")
    .replace(/\.$/, "");
  return cleaned.length > 150 ? cleaned.slice(0, 150).trim() : cleaned || "video";
}

function losslessContainers(f: FormatOption | null, audio: FormatOption | null): Array<{ value: string; label: string }> {
  const v = f?.hasVideo ? (f?.vcodec ?? "none") : "none";
  const a = audio?.hasAudio ? audio.acodec : f?.hasAudio ? (f?.acodec ?? "none") : "none";
  const vf = v.toLowerCase();
  const af = a.toLowerCase();
  const out: Array<{ value: string; label: string }> = [{ value: "original", label: t("container.original") }];
  const mp4Video = /^(avc|h264|hev|h265|av01|av1|none)/.test(vf) || vf.includes("h264") || vf.includes("h265");
  const mp4Audio = /^(mp4a|aac|mp3|ac-3|ac3|ec-3|opus|none)/.test(af) || af === "aac";
  if (mp4Video && mp4Audio) out.push({ value: "mp4", label: "MP4" });
  const webmVideo = /^(vp8|vp9|av01|av1|none)/.test(vf);
  const webmAudio = /^(opus|vorbis|none)/.test(af);
  if (webmVideo && webmAudio) out.push({ value: "webm", label: "WebM" });
  out.push({ value: "mkv", label: "MKV" });
  return out;
}

function selectedFormat(): FormatOption | null {
  if (state.preset === "custom") return state.customVideo;
  // best matching real format for the preview (height cap)
  const infos = state.info;
  if (!infos) return null;
  const cap = state.preset === "best" || state.preset === "audio" ? Infinity : Number(state.preset);
  const videos = infos.formats.filter((f) => f.hasVideo && f.hasAudio && (f.height ?? 0) <= cap);
  const bestPair = videos.sort((a, b) => (b.height ?? 0) - (a.height ?? 0))[0];
  if (bestPair) return bestPair;
  const anyVideo = infos.formats
    .filter((f) => f.hasVideo && (f.height ?? 0) <= cap)
    .sort((a, b) => (b.height ?? 0) - (a.height ?? 0))[0];
  return anyVideo ?? null;
}

function isMergeNeeded(): boolean {
  if (state.preset === "custom") return Boolean(state.customAudio);
  if (state.preset === "audio") return false;
  const f = selectedFormat();
  return f ? f.hasVideo && !f.hasAudio : false;
}

function isManifest(): boolean {
  const f = selectedFormat();
  return f?.isManifest ?? false;
}

function isNative(): boolean {
  if (state.preset === "custom") {
    return Boolean(state.customVideo?.hasAudio && state.customVideo?.hasVideo && !state.customVideo?.isManifest);
  }
  const f = selectedFormat();
  return Boolean(f && f.hasAudio && f.hasVideo && !f.isManifest && (f.protocol === "https" || f.protocol === "http"));
}

export function renderHome(): HTMLElement {
  root = document.createElement("section");
  root.className = "page page-home";
  build();
  void api
    .getSettings()
    .then((s) => {
      autoAnalyze = s.autoAnalyze;
    })
    .catch(() => {});
  // Re-show a link captured by the clipboard watcher while another page was open.
  if (clipboardUrl) setClipboardSuggestion(clipboardUrl);
  return root;
}

export function setClipboardSuggestion(url: string | null) {
  clipboardUrl = url;
  const chip = root?.querySelector(".clip-chip") as HTMLElement | null;
  if (!chip) return;
  if (url) {
    chip.classList.add("show");
    (chip.querySelector(".clip-url") as HTMLElement).textContent =
      url.length > 60 ? `${url.slice(0, 60)}…` : url;
  } else {
    chip.classList.remove("show");
  }
}

export function prefillAndAnalyze(url: string) {
  const input = root.querySelector<HTMLInputElement>("#url-input");
  if (input) {
    input.value = url;
    void doAnalyze();
  }
}

function build() {
  root.innerHTML = `
    <div class="url-card card">
      <div class="clip-chip">
        ${icon("link")}
        <span class="clip-text">${t("url.clipboardFound")}</span>
        <span class="clip-url"></span>
        <button class="btn btn-mini btn-primary" data-act="clip-use">${t("actions.useLink")}</button>
        <button class="btn btn-mini btn-ghost" data-act="clip-dismiss">${t("actions.dismiss")}</button>
      </div>
      <div class="url-row">
        <div class="url-input-wrap">
          <input id="url-input" type="text" dir="auto" placeholder="${t("url.placeholder")}" spellcheck="false" autocomplete="off"/>
        </div>
        <button class="btn btn-icon" data-act="paste" title="${t("actions.paste")}">${icon("paste")}</button>
        <button class="btn btn-icon" data-act="clear" title="${t("actions.clear")}">${icon("clear")}</button>
        <button class="btn btn-primary btn-analyze" data-act="analyze">${icon("search")}<span>${t("actions.analyze")}</span></button>
      </div>
      <div class="analyze-status" hidden>
        <span class="spinner"></span><span class="analyze-status-text">${t("actions.analyzing")}</span>
      </div>
      <div class="error-banner" hidden></div>
    </div>
    <div class="video-area"></div>
  `;

  const input = root.querySelector<HTMLInputElement>("#url-input")!;
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") void doAnalyze();
  });
  // Pasting a link (Ctrl+V or the context menu) starts the analysis at once.
  input.addEventListener("paste", () => {
    window.setTimeout(() => {
      if (autoAnalyze && looksLikeUrl(input.value)) void doAnalyze();
    }, 0);
  });

  root.addEventListener("click", (e) => {
    const btn = (e.target as HTMLElement).closest("[data-act]") as HTMLElement | null;
    if (!btn) return;
    const act = btn.dataset.act;
    switch (act) {
      case "paste":
        void pasteFromClipboard();
        break;
      case "clear":
        input.value = "";
        state.info = null;
        state.preview = null;
        analyzeSeq++;
        analyzing = false;
        analyzingUrl = "";
        window.clearInterval(elapsedTimer);
        build();
        break;
      case "analyze":
        void doAnalyze();
        break;
      case "clip-use":
        if (clipboardUrl) {
          input.value = clipboardUrl;
          setClipboardSuggestion(null);
          void doAnalyze();
        }
        break;
      case "clip-dismiss":
        setClipboardSuggestion(null);
        break;
      case "pick-folder":
        void pickFolder();
        break;
      case "open-folder":
        void openFolder();
        break;
      case "start":
        void startDownload();
        break;
      case "toggle-all":
        state.showAll = !state.showAll;
        renderVideoCard();
        break;
      default:
        break;
    }
    closeAllDropdowns();
  });
}

async function pasteFromClipboard() {
  const text = await api.readClipboard();
  if (text) {
    (root.querySelector("#url-input") as HTMLInputElement).value = text.trim();
    const clipped = clipboardUrl;
    if (clipped) setClipboardSuggestion(null);
    if (autoAnalyze && looksLikeUrl(text)) void doAnalyze();
  }
}

async function pickFolder() {
  const dir = await api.chooseFolder();
  if (dir) {
    state.outDir = dir;
    renderVideoCard();
  }
}

async function openFolder() {
  const dir = state.outDir;
  if (!dir) {
    toast("info", t("set.defaultDir") + " — " + t("actions.chooseFolder"));
    return;
  }
  // reveal the folder itself through a dummy probe: open_file_location expects
  // a file; revealing a directory opens Explorer at it.
  await api.openFileLocation(dir);
}

async function doAnalyze() {
  const input = root.querySelector<HTMLInputElement>("#url-input")!;
  const url = input.value.trim();
  const statusEl = root.querySelector(".analyze-status") as HTMLElement;
  const errEl = root.querySelector(".error-banner") as HTMLElement;
  if (!url) {
    toast("error", t("url.empty"));
    return;
  }
  // Ignore a duplicate click on the same link while its analysis is running;
  // a different link supersedes the in-flight request (latest one wins).
  if (analyzing && analyzingUrl === url) return;
  const seq = ++analyzeSeq;
  analyzing = true;
  analyzingUrl = url;
  statusEl.hidden = false;
  errEl.hidden = true;
  root.querySelector(".video-empty")?.remove();
  state.info = null;
  state.preview = null;
  state.preset = "best";
  state.customVideo = null;
  state.customAudio = null;
  state.container = "original";
  state.showAll = false;
  renderVideoCard();

  // Live elapsed time so a slow site never looks frozen.
  const textEl = statusEl.querySelector(".analyze-status-text") as HTMLElement;
  const startedAt = Date.now();
  window.clearInterval(elapsedTimer);
  textEl.textContent = t("actions.analyzing");
  elapsedTimer = window.setInterval(() => {
    const secs = Math.floor((Date.now() - startedAt) / 1000);
    textEl.textContent = secs >= 2 ? `${t("actions.analyzing")} ${secs}s` : t("actions.analyzing");
  }, 500);

  // Title + thumbnail arrive in a fraction of a second; the format list
  // follows when yt-dlp finishes.
  void api.quickPreview(url).then((p) => {
    if (seq !== analyzeSeq || state.info || !p) return;
    state.preview = p;
    renderVideoCard();
  });

  try {
    const info = await api.analyzeUrl(url);
    if (seq !== analyzeSeq) return;
    state.info = info;
    state.preview = null;
    state.audioLang = "";
    state.subMode = "";
    renderVideoCard();
  } catch (e) {
    if (seq !== analyzeSeq) return;
    state.preview = null;
    const err = e as CmdError;
    errEl.hidden = false;
    errEl.textContent = t(`errors.${err.code}`) !== `errors.${err.code}` ? t(`errors.${err.code}`) : err.message;
    renderVideoCard();
  } finally {
    if (seq === analyzeSeq) {
      analyzing = false;
      analyzingUrl = "";
      statusEl.hidden = true;
      window.clearInterval(elapsedTimer);
    }
  }
}

/** Skeleton shown while the format list loads (with the instant preview when known). */
function loadingCard(preview: QuickPreview | null): HTMLElement {
  const card = document.createElement("div");
  card.className = "card video-card video-card-loading";
  const thumbWrap = document.createElement("div");
  thumbWrap.className = "thumb-wrap";
  if (preview?.thumbnail) {
    const img = document.createElement("img");
    img.className = "thumb";
    img.alt = "";
    img.src = preview.thumbnail;
    thumbWrap.appendChild(img);
  } else {
    thumbWrap.classList.add("skeleton");
  }
  const meta = document.createElement("div");
  meta.className = "video-meta";
  if (preview) {
    const title = document.createElement("h2");
    title.className = "video-title";
    title.dir = "auto";
    title.textContent = preview.title;
    meta.appendChild(title);
    const sub = document.createElement("p");
    sub.className = "video-sub";
    sub.dir = "auto";
    sub.textContent = preview.uploader ?? "";
    meta.appendChild(sub);
  } else {
    meta.innerHTML = '<div class="skeleton skeleton-line w80"></div><div class="skeleton skeleton-line w50"></div>';
  }
  card.appendChild(thumbWrap);
  card.appendChild(meta);
  const cfg = document.createElement("div");
  cfg.className = "video-config";
  cfg.innerHTML =
    '<div class="skeleton skeleton-line w100 tall"></div><div class="skeleton skeleton-line w100 tall"></div>';
  card.appendChild(cfg);
  return card;
}

function placeholderCard(): HTMLElement {
  const div = document.createElement("div");
  div.className = "video-empty";
  div.innerHTML = `${icon("film")}<p>${t("dl.emptyHint")}</p>`;
  return div;
}

function renderVideoCard() {
  const area = root.querySelector(".video-area") as HTMLElement;
  area.innerHTML = "";
  if (!state.info) {
    area.appendChild(analyzing ? loadingCard(state.preview) : placeholderCard());
    return;
  }
  const info = state.info;

  const card = document.createElement("div");
  card.className = "card video-card";

  const thumbWrap = document.createElement("div");
  thumbWrap.className = "thumb-wrap";
  const img = document.createElement("img");
  img.className = "thumb";
  img.loading = "lazy";
  img.alt = "";
  if (info.thumbnail) {
    img.src = info.thumbnail;
    img.addEventListener("error", () => {
      img.src = placeholderThumb();
    });
  } else {
    img.src = placeholderThumb();
  }
  thumbWrap.appendChild(img);
  const duration = document.createElement("span");
  duration.className = "thumb-duration";
  duration.textContent = fmtDuration(info.durationSecs);
  if (info.durationSecs) thumbWrap.appendChild(duration);

  const meta = document.createElement("div");
  meta.className = "video-meta";
  const title = document.createElement("h2");
  title.className = "video-title";
  title.dir = "auto";
  title.textContent = info.title;
  meta.appendChild(title);
  const sub = document.createElement("p");
  sub.className = "video-sub";
  sub.dir = "auto";
  sub.textContent = info.uploader ?? info.channel ?? info.sourceSite ?? "";
  meta.appendChild(sub);
  const badges = document.createElement("div");
  badges.className = "video-badges";
  const siteBadge = badge(info.sourceSite, "cpu");
  badges.appendChild(siteBadge);
  if (info.bestHeight) badges.appendChild(badge(qualityLabel(info.bestHeight), "film"));
  if (info.estimatedBestSize) {
    badges.appendChild(badge(`${t("video.sizeEstimate")}: ${fmtBytes(info.estimatedBestSize)}`, "download"));
  }
  if (info.isLive) badges.appendChild(badge("LIVE", "alert"));
  meta.appendChild(badges);

  card.appendChild(thumbWrap);
  card.appendChild(meta);

  if (info.isLive) {
    const warn = document.createElement("div");
    warn.className = "error-banner";
    warn.textContent = t("errors.unsupported_url");
    card.appendChild(warn);
  }

  // ── configuration ─────────────────────────────────────────────────────
  const config = document.createElement("div");
  config.className = "video-config";

  const bestLabel = info.bestHeight ? qualityLabel(info.bestHeight) : "";
  const presets: Array<{ value: string; label: string; hint?: string; disabled?: boolean }> = [
    { value: "best", label: t("quality.best"), hint: bestLabel },
    { value: "4320", label: "8K", hint: info.bestHeight! >= 4320 ? "" : t("quality.missing"), disabled: (info.bestHeight ?? 0) < 4320 },
    { value: "2160", label: "4K", hint: (info.bestHeight ?? 0) >= 2160 ? "" : t("quality.missing"), disabled: (info.bestHeight ?? 0) < 2160 },
    { value: "1440", label: "1440p", hint: (info.bestHeight ?? 0) >= 1440 ? "" : t("quality.missing"), disabled: (info.bestHeight ?? 0) < 1440 },
    { value: "1080", label: "1080p", hint: (info.bestHeight ?? 0) >= 1080 ? "" : t("quality.missing"), disabled: (info.bestHeight ?? 0) < 1080 },
    { value: "720", label: "720p", hint: (info.bestHeight ?? 0) >= 720 ? "" : t("quality.missing"), disabled: (info.bestHeight ?? 0) < 720 },
    { value: "480", label: "480p", hint: (info.bestHeight ?? 0) >= 480 ? "" : t("quality.missing"), disabled: (info.bestHeight ?? 0) < 480 },
    { value: "360", label: "360p", hint: (info.bestHeight ?? 0) >= 360 ? "" : t("quality.missing"), disabled: (info.bestHeight ?? 0) < 360 },
    { value: "audio", label: t("quality.audio") },
    { value: "custom", label: t("quality.custom") },
  ];

  const qualityDrop = new Dropdown({
    items: presets,
    value: state.preset,
    onChange: (v) => {
      state.preset = v;
      if (v !== "custom") {
        state.customVideo = null;
        state.customAudio = null;
      }
      state.container = "original";
      renderVideoCard();
    },
  });
  addField(config, t("video.quality"), qualityDrop.el);

  if (state.preset === "custom") {
    const listWrap = document.createElement("div");
    listWrap.className = "format-list";
    const formats = [...info.formats].sort((a, b) => {
      if (a.hasVideo !== b.hasVideo) return a.hasVideo ? -1 : 1;
      return (b.height ?? 0) - (a.height ?? 0) || (b.abr ?? 0) - (a.abr ?? 0);
    });
    const visible = state.showAll ? formats : formats.slice(0, 6);
    for (const f of visible) {
      listWrap.appendChild(formatRow(f));
    }
    config.appendChild(listWrap);
    const toggle = document.createElement("button");
    toggle.type = "button";
    toggle.className = "btn btn-link";
    toggle.dataset.act = "toggle-all";
    toggle.textContent = state.showAll ? t("quality.hideAll") : `${t("quality.showAll")} (${formats.length})`;
    config.appendChild(toggle);

    if (state.customVideo && !state.customVideo.hasAudio) {
      const audios = info.formats.filter((f) => f.hasAudio && !f.hasVideo);
      const audioItems = [
        { value: "", label: t("audioLang.default") },
        ...audios.map((a) => ({
          value: a.formatId,
          label: `${a.ext.toUpperCase()} · ${codecLabel(a.acodec)}${a.language ? ` · ${a.language}` : ""}`,
          hint: fmtBytes(a.filesize ?? a.filesizeApprox),
        })),
      ];
      const audioDrop = new Dropdown({
        items: audioItems,
        value: state.customAudio?.formatId ?? "",
        onChange: (v) => {
          state.customAudio = audios.find((a) => a.formatId === v) ?? null;
          renderVideoCard();
        },
      });
      addField(config, t("video.audioLang"), audioDrop.el);
    }
  }

  // audio language (multi-audio sources)
  if (info.audioLanguages.length > 1 && state.preset !== "audio") {
    const langItems = [
      { value: "", label: t("audioLang.default") },
      ...info.audioLanguages.map((l) => ({ value: l, label: l })),
    ];
    const langDrop = new Dropdown({
      items: langItems,
      value: state.audioLang,
      onChange: (v) => {
        state.audioLang = v;
      },
    });
    addField(config, t("video.audioLang"), langDrop.el);
  }

  // subtitles
  if (info.subtitleLangs.length > 0 && state.preset !== "audio") {
    const subItems = [
      { value: "none", label: t("subs.none") },
      { value: "embed", label: t("subs.embed") },
      { value: "file", label: t("subs.file") },
    ];
    const subDrop = new Dropdown({
      items: subItems,
      value: state.subMode || "none",
      onChange: (v) => {
        state.subMode = v;
      },
    });
    addField(config, t("video.subtitles"), subDrop.el);
  }

  // container (only for video downloads)
  if (state.preset !== "audio") {
    const items = losslessContainers(selectedFormat(), state.customAudio);
    const contDrop = new Dropdown({
      items,
      value: state.container,
      onChange: (v) => {
        state.container = v;
        renderVideoCard();
      },
    });
    addField(config, t("video.container"), contDrop.el);
  }

  // engine note
  const note = document.createElement("div");
  note.className = "engine-note";
  note.innerHTML = `${icon("info")}<span></span>`;
  const span = note.querySelector("span") as HTMLElement;
  if (isManifest()) span.textContent = t("video.engineNote.manifest");
  else if (isMergeNeeded()) span.textContent = t("video.engineNote.merge");
  else if (isNative()) span.textContent = t("video.engineNote.native");
  else span.textContent = t("video.engineNote.merge");
  config.appendChild(note);

  // folder row
  const folderRow = document.createElement("div");
  folderRow.className = "folder-row";
  const label = document.createElement("span");
  label.className = "folder-label";
  label.textContent = t("video.folder");
  const pathEl = document.createElement("span");
  pathEl.className = "folder-path";
  pathEl.dir = "ltr";
  pathEl.textContent = state.outDir ?? "—";
  folderRow.appendChild(label);
  folderRow.appendChild(pathEl);
  const pick = document.createElement("button");
  pick.type = "button";
  pick.className = "btn btn-mini";
  pick.dataset.act = "pick-folder";
  pick.innerHTML = `${icon("folder")}<span>${t("actions.chooseFolder")}</span>`;
  folderRow.appendChild(pick);
  config.appendChild(folderRow);

  // filename preview
  const fname = document.createElement("div");
  fname.className = "filename-preview";
  const fLabel = document.createElement("span");
  fLabel.textContent = t("video.filenamePreview");
  const fValue = document.createElement("span");
  fValue.dir = "auto";
  const sel = selectedFormat();
  const ext = state.preset === "audio" ? "m4a" : state.container !== "original" ? state.container : sel?.ext ?? "mp4";
  const qTag = state.preset === "custom" ? codecLabel(state.customVideo?.vcodec ?? "") || "custom" : state.preset === "audio" ? "audio" : state.preset === "best" ? qualityLabel(info.bestHeight) : qualityLabel(Number(state.preset));
  fValue.textContent = `${sanitizePreview(info.title)}_${sanitizePreview(qTag)}.${ext}`;
  fname.appendChild(fLabel);
  fname.appendChild(fValue);
  config.appendChild(fname);

  // start button
  const startBtn = document.createElement("button");
  startBtn.type = "button";
  startBtn.className = "btn btn-primary btn-start";
  startBtn.dataset.act = "start";
  startBtn.innerHTML = `${icon("download")}<span>${t("actions.start")}</span>`;
  config.appendChild(startBtn);

  card.appendChild(config);
  area.appendChild(card);
}

function formatRow(f: FormatOption): HTMLElement {
  const row = document.createElement("button");
  row.type = "button";
  row.className =
    "format-row" + (state.customVideo?.formatId === f.formatId ? " selected" : "");
  const label = document.createElement("span");
  label.className = "fr-label";
  const height = f.hasVideo
    ? `${qualityLabel(f.height)}${f.fps && f.fps > 1 ? String(Math.round(f.fps)) : ""}`
    : t("formats.audioOnly");
  label.textContent = `${height} · ${f.ext.toUpperCase()}`;
  const chips = document.createElement("span");
  chips.className = "fr-chips";
  const chipDefs: string[] = [];
  if (f.hasVideo) chipDefs.push(codecLabel(f.vcodec));
  if (f.hasAudio) chipDefs.push(codecLabel(f.acodec));
  if (f.hasVideo && !f.hasAudio) chipDefs.push(t("formats.videoOnly"));
  if (!f.hasVideo && f.hasAudio) chipDefs.push(t("formats.audioOnly"));
  if (f.isManifest) chipDefs.push(t("formats.manifest"));
  if (f.language) chipDefs.push(f.language);
  if (f.fps) chipDefs.push(t("formats.fps", { fps: Math.round(f.fps) }));
  const size = f.filesize ?? f.filesizeApprox;
  if (size) chipDefs.push(fmtBytes(size));
  chips.textContent = chipDefs.join(" · ");
  row.appendChild(label);
  row.appendChild(chips);
  row.addEventListener("click", () => {
    if (f.hasVideo) {
      state.customVideo = f;
      if (!f.hasAudio) {
        // auto-pick the best audio unless the user already chose one
        const best = state.info?.formats
          .filter((x) => x.hasAudio && !x.hasVideo)
          .sort((a, b) => (b.abr ?? 0) - (a.abr ?? 0))[0];
        state.customAudio = best ?? null;
      } else {
        state.customAudio = null;
      }
      state.preset = "custom";
    } else {
      // audio-only rows are chosen as the audio track of a video selection
      state.customAudio = f;
      if (!state.customVideo) state.preset = "audio";
    }
    renderVideoCard();
  });
  return row;
}

function badge(text: string, iconName: string): HTMLElement {
  const b = document.createElement("span");
  b.className = "badge";
  b.innerHTML = `${icon(iconName as never)}<span></span>`;
  (b.querySelector("span") as HTMLElement).textContent = text;
  return b;
}

function addField(parent: HTMLElement, label: string, control: HTMLElement) {
  const field = document.createElement("div");
  field.className = "field";
  const l = document.createElement("span");
  l.className = "field-label";
  l.textContent = label;
  field.appendChild(l);
  field.appendChild(control);
  parent.appendChild(field);
}

function placeholderThumb(): string {
  return "data:image/svg+xml;utf8," +
    encodeURIComponent(
      `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 160 90"><rect width="160" height="90" fill="#1c2740"/><circle cx="80" cy="45" r="22" fill="none" stroke="#38bdf8" stroke-width="3"/><path d="M74 37v16l14-8z" fill="#38bdf8"/></svg>`,
    );
}

async function startDownload() {
  const info = state.info;
  if (!info || starting) return;
  const startBtn = root.querySelector<HTMLButtonElement>(".btn-start");
  starting = true;
  if (startBtn) {
    startBtn.disabled = true;
    startBtn.classList.add("is-busy");
  }
  const opts: CreateOptions = {
    url: info.webpageUrl,
    title: info.title,
    uploader: info.uploader,
    sourceSite: info.sourceSite,
    thumbnail: info.thumbnail,
    webpageUrl: info.webpageUrl,
    quality: state.preset,
    container: state.container === "original" ? null : state.container,
    audioLang: state.audioLang || null,
    subtitleMode: state.subMode || "none",
    outDir: state.outDir,
  };
  if (state.preset === "custom") {
    if (!state.customVideo) {
      toast("error", t("quality.custom"));
      return;
    }
    opts.videoFormatId = state.customVideo.formatId;
    opts.audioFormatId = state.customAudio?.formatId ?? null;
    opts.formatUrl = state.customVideo.url || null;
    opts.formatExt = state.customVideo.ext;
    opts.formatProtocol = state.customVideo.protocol;
    opts.formatHasAudio = state.customVideo.hasAudio;
    opts.formatHasVideo = state.customVideo.hasVideo;
    opts.formatIsManifest = state.customVideo.isManifest;
  }
  try {
    await api.createDownload(opts);
    toast("success", `${t("actions.start")} — ${info.title.slice(0, 40)}`);
  } catch (e) {
    const err = e as CmdError;
    const msg = t(`errors.${err.code}`) !== `errors.${err.code}` ? t(`errors.${err.code}`) : err.message;
    toast("error", msg);
  } finally {
    starting = false;
    const btn = root.querySelector<HTMLButtonElement>(".btn-start");
    if (btn) {
      btn.disabled = false;
      btn.classList.remove("is-busy");
    }
  }
}

// FormatOption.url comes straight from the yt-dlp payload (Rust serializes it).
