// Live download state shared across pages, fed by backend events.
import type { DlEvent, DownloadView, DownloadRecord, LiveProgress } from "./types";
import { recordOf } from "./types";

export interface DownloadRow {
  record: DownloadRecord;
  live: LiveProgress | null;
}

type Listener = () => void;

class DownloadStore {
  private rows = new Map<string, DownloadRow>();
  private listeners = new Set<Listener>();
  private counts: Array<[string, number]> = [];

  subscribe(fn: Listener): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private notify() {
    for (const fn of this.listeners) fn();
  }

  seed(views: DownloadView[]) {
    for (const v of views) {
      const rec = recordOf(v);
      this.rows.set(rec.id, { record: rec, live: (v as { live?: LiveProgress }).live ?? null });
    }
    this.notify();
  }

  get(id: string): DownloadRow | undefined {
    return this.rows.get(id);
  }

  all(): DownloadRow[] {
    return [...this.rows.values()];
  }

  countsSnapshot() {
    return this.counts;
  }

  setCounts(c: Array<[string, number]>) {
    this.counts = c;
    this.notify();
  }

  handle(ev: DlEvent) {
    switch (ev.type) {
      case "progress": {
        const row = this.rows.get(ev.id);
        if (!row) return;
        row.live = {
          percent: ev.percent,
          downloaded: ev.downloaded,
          total: ev.total,
          speedBps: ev.speedBps,
          etaSecs: ev.etaSecs,
        };
        row.record.downloadedBytes = ev.downloaded;
        if (ev.total != null) row.record.totalBytes = ev.total;
        this.notify();
        break;
      }
      case "state": {
        const row = this.rows.get(ev.id);
        if (row) {
          row.record.status = ev.status;
          row.record.error = ev.error;
          row.record.errorCode = ev.errorCode;
          if (["completed", "failed", "cancelled", "paused"].includes(ev.status)) row.live = null;
          if (ev.status === "completed" && row.record.totalBytes != null) {
            row.record.downloadedBytes = row.record.totalBytes;
          }
          this.notify();
        }
        break;
      }
      case "removed": {
        this.rows.delete(ev.id);
        this.notify();
        break;
      }
      default:
        break;
    }
    void (this as unknown as { conflict?: unknown });
  }

  handleConflict(id: string, _newPath: string, _existingPath: string) {
    const row = this.rows.get(id);
    if (row) {
      row.record.status = "conflict";
      this.notify();
    }
  }

  /** Ordering used by the downloads page. */
  sortedActive(): DownloadRow[] {
    const rank = (s: string) =>
      (["downloading", "merging", "converting"].includes(s) ? 0 : s === "conflict" ? 1 : s === "queued" ? 2 : s === "paused" ? 3 : 4);
    return this.all().sort((a, b) => {
      const r = rank(a.record.status) - rank(b.record.status);
      if (r !== 0) return r;
      const p = (b.record.priority ?? 0) - (a.record.priority ?? 0);
      if (p !== 0) return p;
      return a.record.queuePos - b.record.queuePos;
    });
  }
}

export const store = new DownloadStore();
