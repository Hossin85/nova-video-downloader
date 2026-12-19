// Generates the NOVA Download Capture extension icons (no dependencies).
// Usage: node browser-extension/make_icons.mjs
import { deflateSync } from "node:zlib";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const outDir = join(here, "shared", "icons");
mkdirSync(outDir, { recursive: true });

let crcTable;
function crc32(buf) {
  if (!crcTable) {
    crcTable = new Uint32Array(256);
    for (let n = 0; n < 256; n++) {
      let c = n;
      for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
      crcTable[n] = c >>> 0;
    }
  }
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = crcTable[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}

function chunk(type, data) {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length, 0);
  const t = Buffer.from(type, "ascii");
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(Buffer.concat([t, data])), 0);
  return Buffer.concat([len, t, data, crc]);
}

function encodePng(width, height, rgba) {
  const sig = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0);
  ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 6; // RGBA
  ihdr[10] = 0;
  ihdr[11] = 0;
  ihdr[12] = 0;
  const stride = width * 4;
  const raw = Buffer.alloc((stride + 1) * height);
  for (let y = 0; y < height; y++) {
    raw[y * (stride + 1)] = 0;
    rgba.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride);
  }
  return Buffer.concat([
    sig,
    chunk("IHDR", ihdr),
    chunk("IDAT", deflateSync(raw, { level: 9 })),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

function inRoundRect(u, v, x0, y0, x1, y1, r) {
  if (u < x0 || u > x1 || v < y0 || v > y1) return false;
  const cx = Math.min(Math.max(u, x0 + r), x1 - r);
  const cy = Math.min(Math.max(v, y0 + r), y1 - r);
  const dx = u - cx;
  const dy = v - cy;
  return dx * dx + dy * dy <= r * r + 1e-9;
}

function inTriangle(u, v, ax, ay, bx, by, cx, cy) {
  const d1 = (u - bx) * (ay - by) - (ax - bx) * (v - by);
  const d2 = (u - cx) * (by - cy) - (bx - cx) * (v - cy);
  const d3 = (u - ax) * (cy - ay) - (cx - ax) * (v - ay);
  const neg = d1 < 0 || d2 < 0 || d3 < 0;
  const pos = d1 > 0 || d2 > 0 || d3 > 0;
  return !(neg && pos);
}

// Returns [r,g,b,a] for normalized coordinates (u,v) in [0,1].
function sample(u, v) {
  // Rounded-square background with a purple -> blue diagonal gradient.
  if (!inRoundRect(u, v, 0.02, 0.02, 0.98, 0.98, 0.22)) return [0, 0, 0, 0];
  const t = Math.min(1, Math.max(0, (u + v) / 2));
  let r = Math.round(0x6d + (0x2f - 0x6d) * t);
  let g = Math.round(0x5d + (0x8c - 0x5d) * t);
  let b = Math.round(0xfc + (0xeb - 0xfc) * t);
  const white = 255;

  // Down arrow: shaft, head and tray.
  const shaft = inRoundRect(u, v, 0.42, 0.18, 0.58, 0.58, 0.03);
  const head = inTriangle(u, v, 0.27, 0.5, 0.73, 0.5, 0.5, 0.8);
  const tray = inRoundRect(u, v, 0.24, 0.84, 0.76, 0.93, 0.045);
  if (shaft || head || tray) {
    // Soft shadow under the arrow for depth.
    const shadow =
      inTriangle(u, v, 0.27, 0.525, 0.73, 0.525, 0.5, 0.83) ||
      inRoundRect(u, v, 0.24, 0.862, 0.76, 0.955, 0.045) ||
      inRoundRect(u, v, 0.42, 0.2, 0.58, 0.6, 0.03);
    if (shadow && !(shaft || head || tray)) {
      return [Math.round(r * 0.55), Math.round(g * 0.55), Math.round(b * 0.65), 150];
    }
    r = white;
    g = white;
    b = white;
  }
  return [r, g, b, 255];
}

function render(size) {
  const ss = 4;
  const out = Buffer.alloc(size * size * 4);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      let r = 0, g = 0, b = 0, a = 0;
      for (let sy = 0; sy < ss; sy++) {
        for (let sx = 0; sx < ss; sx++) {
          const u = (x + (sx + 0.5) / ss) / size;
          const v = (y + (sy + 0.5) / ss) / size;
          const [sr, sg, sb, sa] = sample(u, v);
          const af = sa / 255;
          r += sr * af;
          g += sg * af;
          b += sb * af;
          a += sa;
        }
      }
      const n = ss * ss;
      const alpha = a / n;
      const i = (y * size + x) * 4;
      const af = alpha / 255;
      out[i] = af > 0 ? Math.round(r / n / af) : 0;
      out[i + 1] = af > 0 ? Math.round(g / n / af) : 0;
      out[i + 2] = af > 0 ? Math.round(b / n / af) : 0;
      out[i + 3] = Math.round(alpha);
    }
  }
  return encodePng(size, size, out);
}

for (const size of [16, 32, 48, 128]) {
  const file = join(outDir, `icon${size}.png`);
  writeFileSync(file, render(size));
  console.log("wrote", file, `${size}x${size}`);
}
