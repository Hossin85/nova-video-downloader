// Shared application types mirroring the Rust payloads (serde camelCase).

export type DownloadStatus =
  | "queued"
  | "downloading"
  | "paused"
  | "merging"
  | "converting"
  | "completed"
  | "failed"
  | "cancelled"
  | "conflict";

export interface FormatOption {
  formatId: string;
  ext: string;
  vcodec: string;
  acodec: string;
  height: number | null;
  width: number | null;
  fps: number | null;
  filesize: number | null;
  filesizeApprox: number | null;
  tbr: number | null;
  abr: number | null;
  protocol: string;
  url: string;
  language: string | null;
  formatNote: string | null;
  hasVideo: boolean;
  hasAudio: boolean;
  isManifest: boolean;
}

export interface VideoInfo {
  id: string;
  title: string;
  uploader: string | null;
  channel: string | null;
  durationSecs: number | null;
  webpageUrl: string;
  sourceSite: string;
  sourceUrlHost: string;
  thumbnail: string | null;
  isLive: boolean;
  formats: FormatOption[];
  subtitleLangs: string[];
  audioLanguages: string[];
  bestHeight: number | null;
  estimatedBestSize: number | null;
}

export interface LiveProgress {
  percent: number;
  downloaded: number;
  total: number | null;
  speedBps: number | null;
  etaSecs: number | null;
}

export interface DownloadRecord {
  id: string;
  webpageUrl: string;
  downloadUrl: string | null;
  title: string;
  uploader: string | null;
  sourceSite: string | null;
  thumbnail: string | null;
  qualityLabel: string | null;
  formatSelector: string | null;
  formatId: string | null;
  container: string | null;
  ext: string | null;
  engine: string;
  filename: string | null;
  outDir: string | null;
  outPath: string | null;
  tempDir: string | null;
  totalBytes: number | null;
  downloadedBytes: number;
  status: DownloadStatus;
  error: string | null;
  errorCode: string | null;
  priority: number;
  queuePos: number;
  subtitleMode: string;
  audioLang: string | null;
  etag: string | null;
  lastModified: string | null;
  createdAt: string;
  updatedAt: string;
  completedAt: string | null;
}

export interface DownloadView {
  live: LiveProgress | null;
  [key: string]: unknown;
  // flattened DownloadRecord (see store.ts unwrap)
}

export interface Settings {
  language: string;
  theme: string;
  fontScale: number;
  animations: boolean;
  advancedInfo: boolean;
  autostart: boolean;
  startMinimized: boolean;
  checkUpdates: boolean;
  clipboardMonitor: boolean;
  notifications: boolean;
  defaultDir: string | null;
  useSiteSubfolder: boolean;
  maxConcurrentDownloads: number;
  connectionsPerDownload: number;
  fragmentConcurrency: number;
  maxSpeedKbps: number;
  retries: number;
  resumeOnStart: boolean;
  keepTempOnCancel: boolean;
  preferredFormat: string;
  subtitleMode: string;
  duplicatePolicy: string;
  ytdlpPath: string | null;
  ffmpegPath: string | null;
  updateUrl: string | null;
}

export interface EngineInfo {
  name: string;
  displayName: string;
  available: boolean;
  version: string | null;
  path: string | null;
  source: string | null;
}

export interface SystemInfo {
  appName: string;
  appVersion: string;
  os: string;
  arch: string;
  dataDir: string;
  tempDir: string;
  logsDir: string;
  dbPath: string;
  dbSize: number;
  logSize: number;
  logTail: string[];
  diskFree: number | null;
  downloadDir: string;
}

export type DlEvent =
  | { type: "state"; id: string; status: DownloadStatus; error: string | null; errorCode: string | null }
  | { type: "progress"; id: string; percent: number; downloaded: number; total: number | null; speedBps: number | null; etaSecs: number | null }
  | { type: "conflict"; id: string; newPath: string; existingPath: string }
  | { type: "removed"; id: string };

export interface CreateOptions {
  url: string;
  title: string;
  uploader?: string | null;
  sourceSite?: string | null;
  thumbnail?: string | null;
  webpageUrl?: string | null;
  quality: string;
  videoFormatId?: string | null;
  audioFormatId?: string | null;
  container?: string | null;
  audioLang?: string | null;
  subtitleMode?: string | null;
  formatUrl?: string | null;
  formatExt?: string | null;
  formatProtocol?: string | null;
  formatHasAudio?: boolean;
  formatHasVideo?: boolean;
  formatIsManifest?: boolean;
  outDir?: string | null;
}

export function recordOf(view: DownloadView): DownloadRecord {
  return view as unknown as DownloadRecord;
}
