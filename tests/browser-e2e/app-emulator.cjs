// Minimal emulator of the NOVA desktop app's loopback browser bridge.
// It speaks the exact bridge protocol described in src-tauri/src/browser/bridge.rs
// so the real extension + real native messaging host + real registry/manifest
// can be exercised end-to-end in a real browser without the GUI.
//
// Args: node app-emulator.cjs <browserDir>
//   writes <browserDir>/bridge.json, appends events to <browserDir>/e2e-events.jsonl
//   reads decisions from <browserDir>/e2e-decision.json
const net = require("net");
const fs = require("fs");
const path = require("path");
const crypto = require("crypto");

const browserDir = process.argv[2];
if (!browserDir) {
  console.error("usage: node app-emulator.cjs <browserDir>");
  process.exit(2);
}
const bridgeFile = path.join(browserDir, "bridge.json");
const eventsFile = path.join(browserDir, "e2e-events.jsonl");
const decisionFile = path.join(browserDir, "e2e-decision.json");

const token = crypto.randomBytes(32).toString("hex");
const allowedOrigins = new Set([
  "chrome-extension://bmbodmolnfbgdcpiflnccfladpfpefpj/",
  "nova-downloader@nova.app",
]);

function log(obj) {
  fs.appendFileSync(eventsFile, JSON.stringify({ at: new Date().toISOString(), ...obj }) + "\n");
}

function readDecision() {
  try {
    return JSON.parse(fs.readFileSync(decisionFile, "utf8"));
  } catch (_) {
    return { default: "app" };
  }
}

function frame(obj) {
  const body = Buffer.from(JSON.stringify(obj), "utf8");
  const head = Buffer.alloc(4);
  head.writeUInt32LE(body.length, 0);
  return Buffer.concat([head, body]);
}

const server = net.createServer((sock) => {
  let buf = Buffer.alloc(0);
  const timer = setTimeout(() => {
    try { sock.destroy(); } catch (_) {}
  }, 10000);
  sock.on("data", (chunk) => {
    buf = Buffer.concat([buf, chunk]);
    if (buf.length < 4) return;
    const len = buf.readUInt32LE(0);
    if (buf.length < 4 + len) return;
    clearTimeout(timer);
    const raw = buf.subarray(4, 4 + len);
    let env;
    try {
      env = JSON.parse(raw.toString("utf8"));
    } catch (_) {
      log({ kind: "bad-json" });
      sock.end();
      return;
    }
    const tokenOk = env && env.token === token;
    const originOk = env && allowedOrigins.has(env.origin);
    const msg = (env && env.message) || {};
    log({ kind: "envelope", v: env && env.v, tokenOk, originOk, origin: env && env.origin, message: msg });
    if (!tokenOk || !originOk || !env || env.v !== 1) {
      sock.end(frame({ type: "bridge-error", error: "unauthorized" }));
      return;
    }
    if (msg.type === "ping") {
      sock.end(frame({ type: "pong", app: "1.0.1" }));
      return;
    }
    if (msg.type === "capture") {
      const dec = readDecision();
      let action = dec.default || "app";
      let why = "default";
      try {
        const u = new URL(msg.url);
        if (dec.byPath && Object.prototype.hasOwnProperty.call(dec.byPath, u.pathname)) {
          action = dec.byPath[u.pathname];
          why = "byPath:" + u.pathname;
        }
        if (dec.bySource && Object.prototype.hasOwnProperty.call(dec.bySource, msg.source)) {
          action = dec.bySource[msg.source];
          why = "bySource:" + msg.source;
        }
      } catch (_) {}
      const delay = Number(dec.delayMs || 400);
      log({ kind: "decision", requestId: msg.requestId, url: msg.url, action, why });
      setTimeout(() => {
        try {
          // The app bridge answers with `capture-result`; the native host
          // translates it into the extension-facing `capture-decision`.
          sock.end(frame({ type: "capture-result", action, requestId: msg.requestId }));
        } catch (_) {}
      }, delay);
      return;
    }
    sock.end(frame({ type: "bridge-error", error: "unknown_type" }));
  });
  sock.on("error", () => {});
});

server.listen(0, "127.0.0.1", () => {
  const port = server.address().port;
  const tmp = bridgeFile + ".tmp";
  fs.writeFileSync(tmp, JSON.stringify({ version: 1, port, token }));
  fs.renameSync(tmp, bridgeFile);
  console.log("bridge emulator listening on " + port);
});

process.on("SIGTERM", () => {
  try { fs.unlinkSync(bridgeFile); } catch (_) {}
  process.exit(0);
});
