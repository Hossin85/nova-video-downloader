// Number / date formatting helpers.

export function fmtBytes(bytes: number | null | undefined): string {
  if (bytes == null || isNaN(bytes) || bytes < 0) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let v = bytes;
  let u = 0;
  while (v >= 1024 && u < units.length - 1) {
    v /= 1024;
    u++;
  }
  if (u === 0) return `${Math.round(v)} ${units[u]}`;
  return `${v.toFixed(1)} ${units[u]}`;
}

export function fmtSpeed(bps: number | null | undefined): string {
  if (bps == null || bps <= 0) return "—";
  return `${fmtBytes(bps)}/s`;
}

export function fmtEta(secs: number | null | undefined): string {
  if (secs == null || secs <= 0 || !isFinite(secs)) return "—";
  const h = Math.floor(secs / 3600);
  const m = Math.floor((secs % 3600) / 60);
  const s = Math.floor(secs % 60);
  if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function fmtDuration(secs: number | null | undefined): string {
  if (secs == null || secs <= 0) return "—";
  return fmtEta(Math.round(secs));
}

export function fmtPercent(x: number): string {
  return `${Math.max(0, Math.min(100, x)).toFixed(x >= 10 ? 0 : 1)}%`;
}

export function fmtDateTime(iso: string | null | undefined, locale: string): string {
  if (!iso) return "—";
  try {
    const d = new Date(iso);
    return d.toLocaleString(locale === "ar" ? "ar" : locale === "fr" ? "fr" : "en", {
      year: "numeric",
      month: "short",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return iso;
  }
}

export function qualityLabel(height: number | null | undefined): string {
  if (height == null) return "";
  if (height >= 4320) return "8K";
  if (height >= 2160) return "4K";
  if (height >= 1440) return "1440p";
  if (height >= 1080) return "1080p";
  if (height >= 720) return "720p";
  if (height >= 480) return "480p";
  if (height >= 360) return "360p";
  if (height >= 240) return "240p";
  return "144p";
}

/** Short codec chip text, e.g. "H.264" / "AAC". */
export function codecLabel(codec: string | null | undefined): string {
  if (!codec || codec === "none") return "";
  const c = codec.toLowerCase();
  if (c.startsWith("avc") || c.includes("h264")) return "H.264";
  if (c.startsWith("hev") || c.includes("h265")) return "H.265";
  if (c.startsWith("av01") || c.startsWith("av1")) return "AV1";
  if (c.startsWith("vp9")) return "VP9";
  if (c.startsWith("vp8")) return "VP8";
  if (c.startsWith("mp4a") || c === "aac") return "AAC";
  if (c === "mp3") return "MP3";
  if (c === "opus") return "Opus";
  if (c.includes("vorbis")) return "Vorbis";
  if (c.startsWith("ac-3") || c === "ac3") return "AC-3";
  if (c.startsWith("ec-3")) return "E-AC3";
  return codec;
}
