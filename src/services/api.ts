// Typed wrappers around Tauri invoke — one place that knows every command.
import { invoke } from "@tauri-apps/api/core";
import type {
  BrowserCaptureResult,
  BrowserIntegrationStatus,
  BrowserOpenResult,
  BrowserSetupReport,
  BrowserUpdateReport,
  CaptureProbe,
  CaptureRequest,
  CreateOptions,
  DownloadView,
  EngineInfo,
  QuickPreview,
  Settings,
  SetupAllResult,
  SystemInfo,
  VideoInfo,
} from "./types";

export interface CmdError {
  code: string;
  message: string;
}

function toCmdError(e: unknown): CmdError {
  if (typeof e === "object" && e !== null && "code" in e && "message" in e) {
    return e as CmdError;
  }
  return { code: "other", message: String(e) };
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (e) {
    throw toCmdError(e);
  }
}

export const api = {
  analyzeUrl: (url: string) => call<VideoInfo>("analyze_url", { url }),
  /** Warm the analysis cache in the background; never throws. */
  prefetchAnalysis: (url: string) =>
    call<boolean>("prefetch_analysis", { url }).catch(() => false),
  /** Instant title + thumbnail (YouTube); null for other sites or on failure. */
  quickPreview: (url: string) =>
    call<QuickPreview | null>("quick_preview", { url }).catch(() => null),

  createDownload: (options: CreateOptions) => call<DownloadView>("create_download", { options }),

  listDownloads: (opts?: { status?: string; query?: string; sort?: string; limit?: number; offset?: number }) =>
    call<DownloadView[]>("list_downloads", opts ?? {}),

  getDownload: (id: string) => call<DownloadView>("get_download", { id }),

  pauseDownload: (id: string) => call<boolean>("pause_download", { id }),
  resumeDownload: (id: string) => call<boolean>("resume_download", { id }),
  cancelDownload: (id: string) => call<boolean>("cancel_download", { id }),
  retryDownload: (id: string) => call<boolean>("retry_download", { id }),
  removeDownload: (id: string, deleteFile: boolean) =>
    call<boolean>("remove_download", { id, deleteFile }),
  resolveConflict: (id: string, choice: string) =>
    call<boolean>("resolve_filename_conflict", { id, choice }),

  queueMove: (id: string, direction: "up" | "down") =>
    call<boolean>("queue_move", { id, direction }),
  setPriority: (id: string, priority: number) =>
    call<boolean>("set_priority", { id, priority }),
  queuePauseAll: () => call<boolean>("queue_pause_all"),
  queueResumeAll: () => call<boolean>("queue_resume_all"),
  queueStartAll: () => call<boolean>("queue_start_all"),
  queueResumePaused: () => call<number>("queue_resume_paused"),
  queueCancelAll: () => call<boolean>("queue_cancel_all"),

  getHistory: (opts?: { query?: string; status?: string; sort?: string; offset?: number; limit?: number }) =>
    call<DownloadView[]>("get_history", opts ?? {}),
  historyCounts: () => call<Array<[string, number]>>("history_counts"),
  deleteHistoryRecord: (id: string, deleteFile: boolean) =>
    call<boolean>("delete_history_record", { id, deleteFile }),
  clearHistory: () => call<boolean>("clear_history"),

  getSettings: () => call<Settings>("get_settings"),
  updateSettings: (patch: Partial<Settings>) => call<Settings>("update_settings", { patch }),

  enginesInfo: () => call<EngineInfo[]>("engines_info"),
  updateEngine: (name: string) =>
    call<{ name: string; ok: boolean; message: string; version: string | null }>("update_engine", { name }),

  systemInfo: () => call<SystemInfo>("system_info"),
  chooseFolder: () => call<string | null>("choose_folder"),
  openFileLocation: (path: string) => call<boolean>("open_file_location", { path }),
  openFile: (path: string) => call<boolean>("open_file", { path }),
  readClipboard: () => call<string | null>("read_clipboard"),
  checkAppUpdate: () =>
    call<{
      current: string;
      latest: string | null;
      updateAvailable: boolean;
      url: string | null;
      error: string | null;
    }>("check_app_update"),

  // ── browser integration ────────────────────────────────────────────────
  browserStatus: () => call<BrowserIntegrationStatus[]>("browser_status"),
  browserLastSetup: () => call<SetupAllResult | null>("browser_last_setup"),
  browserCheckConnection: (browser: string) =>
    call<BrowserIntegrationStatus>("browser_check_connection", { browser }),
  browserSetup: (browser: string, mode: "install" | "repair" | "reinstall" = "install") =>
    call<BrowserSetupReport>("browser_setup", { browser, mode }),
  browserSetupAll: (mode: "install" | "repair" | "reinstall" = "repair") =>
    call<SetupAllResult>("browser_setup_all", { mode }),
  browserCheckUpdates: () => call<BrowserUpdateReport>("browser_check_updates"),
  browserOpenFolder: (browser: string, which: "extension" | "host" | "manifest" = "extension") =>
    call<string>("browser_open_folder", { browser, which }),
  browserOpenStore: (browser: string) => call<BrowserOpenResult>("browser_open_store", { browser }),
  browserCopyPath: (browser: string, which: "extension" | "host" | "manifest" = "extension") =>
    call<string>("browser_copy_path", { browser, which }),
  browserRemove: (browser: string) => call<BrowserSetupReport>("browser_remove", { browser }),
  browserPendingCapture: () => call<CaptureRequest | null>("browser_pending_capture"),
  browserProbeCapture: (requestId: string) =>
    call<CaptureProbe>("browser_probe_capture", { requestId }),
  browserCaptureDecide: (
    requestId: string,
    action: "app" | "cancel" | "browser",
    saveDir?: string | null,
    filename?: string | null,
  ) =>
    call<BrowserCaptureResult>("browser_capture_decide", {
      requestId,
      action,
      saveDir: saveDir ?? null,
      filename: filename ?? null,
    }),
};
