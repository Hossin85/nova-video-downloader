// Typed wrappers around Tauri invoke — one place that knows every command.
import { invoke } from "@tauri-apps/api/core";
import type {
  CreateOptions,
  DownloadView,
  EngineInfo,
  Settings,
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
};
