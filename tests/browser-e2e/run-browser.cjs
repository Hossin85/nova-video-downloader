// Real-browser E2E driver for the NOVA browser integration.
//
// Launches a Chromium browser (Chrome / Brave / Edge) with an isolated temp
// profile, loads the prepared extension folder, clicks links through CDP and
// checks what reaches the emulated app bridge and the browser download folder.
//
// It does NOT run the desktop GUI: `app-emulator.cjs` implements the same
// loopback bridge protocol as src-tauri/src/browser/bridge.rs (ping -> pong,
// capture -> capture-result), so the real extension + real native messaging
// host + real HKCU registration/manifest are exercised end to end.
//
// Prereqs:
//   1. node tests/browser-e2e/server.cjs
//   2. cargo build --release -p nova-native-host
//      powershell -File scripts/install_browser_integration.ps1 -DataDir <dir> -HostExe <host.exe>
//   3. node tests/browser-e2e/run-browser.cjs <label> <browserExe> <dataDir>\browser <debugPort>
//      label = chrome | brave | edge  (the prepared extension folder name)
const { spawn } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");
const http = require("http");

const [label, browserExe, browserDir, debugPortArg] = process.argv.slice(2);
if (!label || !browserExe || !browserDir) {
  console.error("usage: node run-browser.cjs <label> <browserExe> <browserDir> <debugPort>");
  process.exit(2);
}
const debugPort = Number(debugPortArg || 9333);
const here = __dirname;
const extDir = path.join(browserDir, "extensions", label);
const runDir = path.join(os.tmpdir(), "nova-e2e-run-" + label);
const profileDir = path.join(runDir, "profile");
const downloadDir = path.join(runDir, "downloads");
const eventsFile = path.join(browserDir, "e2e-events.jsonl");
const decisionFile = path.join(browserDir, "e2e-decision.json");
const pageUrl = process.env.NOVA_E2E_URL || "http://127.0.0.1:18080/";

fs.rmSync(runDir, { recursive: true, force: true });
fs.mkdirSync(profileDir, { recursive: true });
fs.mkdirSync(downloadDir, { recursive: true });
fs.writeFileSync(eventsFile, "");
fs.writeFileSync(decisionFile, JSON.stringify({ default: "app" }));

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function getJson(url) {
  return new Promise((resolve, reject) => {
    http
      .get(url, (res) => {
        let b = "";
        res.on("data", (c) => (b += c));
        res.on("end", () => {
          try { resolve(JSON.parse(b)); } catch (e) { reject(e); }
        });
      })
      .on("error", reject);
  });
}

function readEvents() {
  try {
    return fs
      .readFileSync(eventsFile, "utf8")
      .split("\n")
      .filter(Boolean)
      .map((l) => JSON.parse(l));
  } catch (_) {
    return [];
  }
}

function downloadFiles() {
  try {
    return fs
      .readdirSync(downloadDir)
      .filter((f) => f !== "downloads.htm" && !f.endsWith(".crdownload") && !f.endsWith(".tmp"));
  } catch (_) {
    return [];
  }
}

class Cdp {
  constructor(wsUrl) {
    this.ws = new WebSocket(wsUrl);
    this.seq = 0;
    this.pending = new Map();
    this.ready = new Promise((resolve, reject) => {
      this.ws.addEventListener("open", () => resolve());
      this.ws.addEventListener("error", (e) => reject(new Error("ws error " + String(e && e.message))));
    });
    this.ws.addEventListener("message", (ev) => {
      let msg;
      try { msg = JSON.parse(String(ev.data)); } catch (_) { return; }
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(msg.error.message || JSON.stringify(msg.error)));
        else resolve(msg.result);
      }
    });
  }
  send(method, params) {
    const id = ++this.seq;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params: params || {} }));
    });
  }
  close() {
    try { this.ws.close(); } catch (_) {}
  }
}

async function waitFor(fn, timeoutMs, stepMs = 100) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const v = await fn();
    if (v) return v;
    await sleep(stepMs);
  }
  return null;
}

async function startEmulator() {
  fs.rmSync(path.join(browserDir, "bridge.json"), { force: true });
  const emu = spawn(process.execPath, [path.join(here, "app-emulator.cjs"), browserDir], {
    stdio: ["ignore", "pipe", "pipe"],
  });
  emu.on("error", () => {});
  await waitFor(() => fs.existsSync(path.join(browserDir, "bridge.json")), 5000);
  return emu;
}

(async () => {
  const results = [];
  const record = (name, pass, detail) => {
    results.push({ name, pass, detail });
    console.log(`[${label}] ${pass ? "PASS" : "FAIL"} ${name} :: ${detail || ""}`);
  };

  let browserLog = "";
  let emulator = await startEmulator();
  record("emulator-bridge-ready", fs.existsSync(path.join(browserDir, "bridge.json")), "bridge.json written");

  // Official branded Chrome ignores --load-extension; the extension is loaded
  // through the DevTools `Extensions.loadUnpacked` command instead (needs the
  // --enable-unsafe-extension-debugging switch on current builds).
  const flags = [
    "--headless=new",
    "--disable-gpu",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-sync",
    "--metrics-recording-only",
    "--password-store=basic",
    "--use-mock-keychain",
    "--enable-unsafe-extension-debugging",
    `--user-data-dir=${profileDir}`,
    `--remote-debugging-port=${debugPort}`,
    "about:blank",
  ];
  const browser = spawn(browserExe, flags, { stdio: ["ignore", "pipe", "pipe"] });
  browser.stdout.on("data", (d) => (browserLog += d));
  browser.stderr.on("data", (d) => (browserLog += d).slice(-20000));
  let browserVersion = "";
  let browserWs = null;
  let page = null;
  let exited = false;
  browser.on("exit", () => (exited = true));

  try {
    const version = await waitFor(async () => {
      try { return await getJson(`http://127.0.0.1:${debugPort}/json/version`); } catch (_) { return null; }
    }, 20000);
    if (!version) throw new Error("browser did not open DevTools: " + browserLog.slice(-800));
    browserVersion = version.Browser || "";
    console.log(`[${label}] browser: ${browserVersion}`);
    browserWs = new Cdp(version.webSocketDebuggerUrl);
    await browserWs.ready;
    await browserWs.send("Browser.setDownloadBehavior", {
      behavior: "allow",
      downloadPath: downloadDir,
      eventsEnabled: true,
    });

    let loadedId = null;
    try {
      const res = await browserWs.send("Extensions.loadUnpacked", { path: extDir });
      loadedId = res && res.id;
    } catch (e) {
      loadedId = "ERR:" + e.message;
    }
    record("extension-load-unpacked", /^[a-p]{32}$/.test(String(loadedId)), "id=" + loadedId);

    const targets = await getJson(`http://127.0.0.1:${debugPort}/json/list`);
    const target = targets.find((t) => t.type === "page");
    if (!target) throw new Error("no page target");
    page = new Cdp(target.webSocketDebuggerUrl);
    await page.ready;
    await page.send("Page.enable");
    await page.send("Runtime.enable");
    await page.send("Page.navigate", { url: pageUrl });
    await sleep(1500);

    // The content script's "nova-ensure-connected" on page load guarantees
    // the background starts its native port, then wait for the ping through
    // the real registry + manifest + host.
    const ping = await waitFor(() => {
      const p = readEvents().find((e) => e.kind === "envelope" && e.message && e.message.type === "ping" && e.tokenOk && e.originOk);
      return p || null;
    }, 15000);
    record(
      "native-host-ping",
      !!ping,
      ping ? `origin=${ping.origin} browser=${ping.message.browser} version=${ping.message.version}` : "no ping through registry + host",
    );
    if (ping) {
      record("ping-browser-identity", ping.message.browser === label, `reported=${ping.message.browser} expected=${label}`);
      record("ping-version", ping.message.version === "1.0.1", `version=${ping.message.version}`);
    }
    // Let the connection settle before the first click.
    await sleep(600);

    const click = async (id) => {
      await page.send("Runtime.evaluate", {
        expression: `document.getElementById(${JSON.stringify(id)}).click(); "clicked"`,
        returnByValue: true,
      });
    };
    const evaluate = async (expr) => {
      const r = await page.send("Runtime.evaluate", { expression: expr, returnByValue: true });
      return r && r.result ? r.result.value : undefined;
    };
    const countCaptures = () =>
      readEvents().filter((e) => e.kind === "envelope" && e.message && e.message.type === "capture").length;
    const waitCapture = async (pred, timeoutMs = 7000) => {
      const startCount = countCaptures();
      return waitFor(() => {
        const caps = readEvents().filter((e) => e.kind === "envelope" && e.message && e.message.type === "capture");
        return caps.slice(startCount).find(pred) || null;
      }, timeoutMs);
    };
    const writeDecision = (d) => fs.writeFileSync(decisionFile, JSON.stringify(d));
    const waitFile = (name, timeoutMs = 5000) =>
      waitFor(() => {
        const files = downloadFiles();
        if (name) return files.includes(name) ? files : null;
        return files.length ? files : null;
      }, timeoutMs);

    // 1. Direct PDF link, app accepts.
    writeDecision({ default: "app", delayMs: 250 });
    let cap = waitCapture((e) => e.message.url.endsWith("/files/report.pdf"));
    await click("pdf");
    let c = await cap;
    record("pdf-captured", !!c, c ? `requestId=${c.message.requestId} filename=${c.message.filename}` : "missing");
    if (c) {
      const m = c.message;
      record("pdf-origin-ok", c.originOk === true, `origin=${c.origin}`);
      record("pdf-session-cookie", /(^|;\s*)sid=ok(;|$)/.test(m.cookies || ""), `cookies=${m.cookies}`);
      record("pdf-referer-ua", /http:\/\/127\.0\.0\.1:18080\//.test(m.referer || "") && /Chrome|Edg|Brave/.test(m.userAgent || ""), `referer=${m.referer}`);
      record("pdf-source-click", m.source === "click" && m.browser === label, `source=${m.source} browser=${m.browser}`);
      record("pdf-filename-hint", m.filename === "report.pdf" && /تحميل/.test(m.linkText || ""), `filename=${m.filename} linkText=${m.linkText}`);
    }
    await sleep(1200);
    record("pdf-app-no-browser-copy", !downloadFiles().includes("report.pdf"), `downloads=${JSON.stringify(downloadFiles())}`);

    // 2. Duplicate prevention: a JS download of the same URL accepted above
    //    must be cancelled silently (no second capture, no browser file).
    const capsBefore = countCaptures();
    await evaluate(`(() => { const f = document.createElement("iframe"); f.style.display = "none"; f.src = "/files/report.pdf"; document.body.appendChild(f); return 1; })()`);
    await sleep(1800);
    {
      const capsNow = countCaptures();
      const reportFiles = downloadFiles().filter((f) => /report/i.test(f));
      record(
        "duplicate-accepted-url",
        capsNow === capsBefore && reportFiles.length === 0,
        `newCaptures=${capsNow - capsBefore} files=${JSON.stringify(downloadFiles())}`,
      );
    }

    // 3. Session-protected link: cookie must be forwarded (sid=ok).
    cap = waitCapture((e) => e.message.url.endsWith("/secure/secret.pdf"));
    await click("secure");
    c = await cap;
    record("secure-link-captured-with-session", !!c && /(^|;\s*)sid=ok(;|$)/.test(c.message.cookies || ""), c ? `cookies=${c.message.cookies}` : "missing");

    // 4. App declines ("browser"): browser fallback must download the file.
    writeDecision({ default: "app", delayMs: 200, byPath: { "/files/archive.zip": "browser" } });
    cap = waitCapture((e) => e.message.url.endsWith("/files/archive.zip"));
    await click("zip");
    c = await cap;
    record("zip-capture", !!c, c ? `url=${c.message.url}` : "missing");
    let got = await waitFile("archive.zip", 6000);
    record("zip-browser-fallback-download", !!got, `files=${JSON.stringify(downloadFiles())}`);

    // 5. User cancels in the app: nothing downloads.
    writeDecision({ default: "app", delayMs: 200, byPath: { "/files/song.mp3": "cancel" } });
    cap = waitCapture((e) => e.message.url.endsWith("/files/song.mp3"));
    await click("mp3");
    c = await cap;
    record("mp3-captured", !!c, c ? `url=${c.message.url}` : "missing");
    await sleep(1500);
    record("mp3-cancel-no-file", !downloadFiles().includes("song.mp3"), `files=${JSON.stringify(downloadFiles())}`);

    // 6. Remaining direct types: EXE (download attr), extensionless, redirect, in-page button.
    writeDecision({ default: "app", delayMs: 200 });
    cap = waitCapture((e) => e.message.url.endsWith("/files/setup.exe"));
    await click("exe");
    c = await cap;
    record("exe-captured", !!c && c.message.filename === "setup.exe", c ? `filename=${c.message.filename}` : "missing");

    cap = waitCapture((e) => e.message.url.includes("/files/download?id=7"));
    await click("extless");
    c = await cap;
    record("extensionless-captured", !!c, c ? `url=${c.message.url} filename=${c.message.filename}` : "missing");

    cap = waitCapture((e) => e.message.url.endsWith("/redirect"));
    await click("redir");
    c = await cap;
    record("redirect-link-captured", !!c, c ? `url=${c.message.url}` : "missing");

    cap = waitCapture((e) => e.message.url.endsWith("/files/button-package.zip"));
    await click("btn");
    c = await cap;
    record("inpage-button-captured", !!c && c.message.source === "button-click", c ? `source=${c.message.source}` : "missing");

    await sleep(1200);
    {
      const files = downloadFiles();
      record(
        "app-accepted-no-browser-copies",
        !files.some((f) => /secret|setup|button-package|song|report/i.test(f)),
        `files=${JSON.stringify(files)}`,
      );
    }

    // 7. JS-initiated download (no click on a link): Downloads API helper.
    writeDecision({ default: "app", delayMs: 250 });
    cap = waitCapture((e) => e.message.source === "downloads-api", 8000);
    await click("jsdl");
    c = await cap;
    record("js-initiated-download-captured", !!c && c.message.url.includes("/files/download?id=9"), c ? `url=${c.message.url} filename=${c.message.filename}` : "missing");
    await sleep(1500);
    {
      const files = downloadFiles();
      record("js-initiated-no-browser-copy", !files.some((f) => /download|تقرير/i.test(f)), `files=${JSON.stringify(files)}`);
    }

    // 8. App closed (bridge gone): normal browser download must still work.
    try { emulator.kill(); } catch (_) {}
    await sleep(500);
    const capsBeforeFallback = countCaptures();
    cap = waitCapture((e) => e.message.url.endsWith("/files/photo.jpg"));
    await click("jpg");
    await sleep(2500);
    got = await waitFile("photo.jpg", 6000);
    {
      const capsNow = countCaptures();
      record(
        "app-closed-browser-download-still-works",
        !!got && capsNow === capsBeforeFallback,
        `files=${JSON.stringify(downloadFiles())} newCaptures=${capsNow - capsBeforeFallback}`,
      );
    }

    // 9. App closed + Downloads API initiated URL: also falls back to browser.
    await evaluate(`(() => { const f = document.createElement("iframe"); f.style.display = "none"; f.src = "/files/setup.exe?js=1"; document.body.appendChild(f); return 1; })()`);
    got = await waitFile("setup.exe", 6000);
    record("app-closed-js-download-still-works", !!got, `files=${JSON.stringify(downloadFiles())}`);

    // 10. App restarted while the browser stays open: the next click must
    //     reconnect automatically and be captured again.
    emulator = await startEmulator();
    writeDecision({ default: "app", delayMs: 200 });
    cap = waitCapture((e) => e.message.url.endsWith("/files/report.pdf"), 9000);
    await click("pdf");
    c = await cap;
    record("reconnect-after-app-restart", !!c, c ? `requestId=${c.message.requestId}` : "missing");
    await sleep(1200);
    record(
      "reconnect-app-no-browser-copy",
      !downloadFiles().some((f) => /report\.pdf$/i.test(f)),
      `files=${JSON.stringify(downloadFiles())}`,
    );
  } catch (e) {
    record("driver-exception", false, String(e && e.stack ? e.stack : e));
  } finally {
    try { if (page) page.close(); } catch (_) {}
    try { if (browserWs) browserWs.close(); } catch (_) {}
    try { emulator.kill(); } catch (_) {}
    try { browser.kill(); } catch (_) {}
    await sleep(800);
    try { if (!exited) browser.kill(); } catch (_) {}
    try { fs.rmSync(path.join(browserDir, "bridge.json"), { force: true }); } catch (_) {}
  }

  const outFile = path.join(os.tmpdir(), `nova-e2e-results-${label}.json`);
  fs.writeFileSync(outFile, JSON.stringify({ label, browserExe, browserVersion, results, browserLogTail: browserLog.slice(-3000) }, null, 2));
  const failed = results.filter((r) => !r.pass);
  console.log(`[${label}] SUMMARY ${results.length - failed.length}/${results.length} passed; results in ${outFile}`);
  process.exit(failed.length ? 1 : 0);
})();
