// Local test server for NOVA browser-capture end-to-end checks.
// Serves a small page with direct download links, a JS-initiated download
// trigger and protected files that require the browser session cookie.
const http = require("http");
const crypto = require("crypto");

const PORT = Number(process.env.NOVA_E2E_PORT || 18080);

function payload(size, seed) {
  const out = Buffer.alloc(size);
  let block = crypto.createHash("sha256").update(String(seed)).digest();
  for (let off = 0; off < size; off += block.length) {
    block.copy(out, off, 0, Math.min(block.length, size - off));
    block = crypto.createHash("sha256").update(block).digest();
  }
  return out;
}

const FILES = new Map();
function addFile(path, size, opts) {
  const body = payload(size, path);
  FILES.set(path, { body, etag: `"${crypto.createHash("sha1").update(body).digest("hex")}"`, ...opts });
}
addFile("/files/report.pdf", 300 * 1024, { type: "application/pdf", name: "report.pdf" });
addFile("/files/archive.zip", 120 * 1024, { type: "application/zip", name: "archive.zip" });
addFile("/files/setup.exe", 900 * 1024, { type: "application/vnd.microsoft.portable-executable", name: "setup.exe" });
addFile("/files/photo.jpg", 250 * 1024, { type: "image/jpeg", name: "photo.jpg" });
addFile("/files/song.mp3", 400 * 1024, { type: "audio/mpeg", name: "song.mp3" });
addFile("/files/clip.mp4", 1200 * 1024, { type: "video/mp4", name: "clip.mp4" });
addFile("/files/big.iso", 6 * 1024 * 1024, { type: "application/octet-stream", name: "big.iso" });
addFile("/files/download", 180 * 1024, {
  type: "application/pdf",
  disposition: "attachment; filename*=UTF-8''%D8%AA%D9%82%D8%B1%D9%8A%D8%B1-%D9%86%D9%87%D8%A7%D8%A6%D9%8A.pdf",
});
addFile("/secure/secret.pdf", 210 * 1024, { type: "application/pdf", name: "secret.pdf", auth: true });
addFile("/files/button-package.zip", 150 * 1024, { type: "application/zip", name: "button-package.zip" });

const PAGE = `<!doctype html>
<html lang="ar" dir="rtl"><head><meta charset="utf-8"><title>NOVA E2E Test Page</title></head>
<body>
<h1>NOVA E2E Test Page</h1>
<a id="pdf" href="/files/report.pdf">تحميل PDF</a><br>
<a id="zip" href="/files/archive.zip">Download ZIP</a><br>
<a id="exe" href="/files/setup.exe" download="setup.exe">تحميل البرنامج</a><br>
<a id="jpg" href="/files/photo.jpg">تحميل صورة</a><br>
<a id="mp3" href="/files/song.mp3">تحميل أغنية</a><br>
<a id="mp4" href="/files/clip.mp4">تحميل فيديو</a><br>
<a id="iso" href="/files/big.iso">تحميل ملف كبير</a><br>
<a id="extless" href="/files/download?id=7">تحميل</a><br>
<a id="secure" href="/secure/secret.pdf">تحميل ملف يتطلب تسجيل الدخول</a><br>
<a id="redir" href="/redirect">تحميل عبر إعادة التوجيه</a><br>
<button id="btn" type="button" data-href="/files/button-package.zip">تحميل الحزمة</button><br>
<button id="jsdl" type="button">تحميل بواسطة جافاسكربت</button><br>
<a id="page" href="/plain.html">صفحة عادية</a>
<script>
  document.getElementById("jsdl").addEventListener("click", function () {
    var f = document.createElement("iframe");
    f.style.display = "none";
    f.src = "/files/download?id=9";
    document.body.appendChild(f);
  });
</script>
</body></html>`;

const requests = [];
const server = http.createServer((req, res) => {
  const u = new URL(req.url, `http://127.0.0.1:${PORT}`);
  requests.push({ path: u.pathname + u.search, cookie: req.headers.cookie || "", range: req.headers.range || "" });
  if (u.pathname === "/__log") {
    res.writeHead(200, { "content-type": "application/json" });
    res.end(JSON.stringify(requests));
    return;
  }
  if (u.pathname === "/" || u.pathname === "/page.html") {
    res.writeHead(200, {
      "content-type": "text/html; charset=utf-8",
      "set-cookie": "sid=ok; Path=/; SameSite=Lax",
      "cache-control": "no-store",
    });
    res.end(PAGE);
    return;
  }
  if (u.pathname === "/redirect") {
    res.writeHead(302, { location: "/files/report.pdf", "cache-control": "no-store" });
    res.end();
    return;
  }
  if (u.pathname === "/plain.html") {
    res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    res.end("<!doctype html><title>plain</title><h1>Plain page</h1>");
    return;
  }
  const f = FILES.get(u.pathname);
  if (!f) {
    res.writeHead(404, { "content-type": "text/plain" });
    res.end("not found");
    return;
  }
  if (f.auth && !/(^|;\s*)sid=ok(;|$)/.test(req.headers.cookie || "")) {
    res.writeHead(403, { "content-type": "text/plain" });
    res.end("login required");
    return;
  }
  const body = f.body;
  const total = body.length;
  const etag = f.etag;
  if (req.headers["if-none-match"] === etag) {
    res.writeHead(304, { etag });
    res.end();
    return;
  }
  const headers = {
    "content-type": f.type,
    "accept-ranges": "bytes",
    etag,
    "last-modified": "Mon, 01 Jan 2026 00:00:00 GMT",
    "cache-control": "no-store",
  };
  if (f.name) headers["content-disposition"] = `attachment; filename="${f.name}"`;
  else if (f.disposition) headers["content-disposition"] = f.disposition;

  let start = 0;
  let end = total - 1;
  let status = 200;
  const range = req.headers.range;
  if (range) {
    const m = /^bytes=(\d*)-(\d*)$/.exec(range.trim());
    if (!m) {
      res.writeHead(416, { "content-range": `bytes */${total}` });
      res.end();
      return;
    }
    if (m[1] === "") {
      start = Math.max(0, total - Number(m[2]));
    } else {
      start = Number(m[1]);
      if (m[2] !== "") end = Math.min(Number(m[2]), total - 1);
    }
    if (start > end || start >= total) {
      res.writeHead(416, { "content-range": `bytes */${total}` });
      res.end();
      return;
    }
    status = 206;
    headers["content-range"] = `bytes ${start}-${end}/${total}`;
  }
  headers["content-length"] = String(end - start + 1);
  res.writeHead(status, headers);
  if (req.method === "HEAD") {
    res.end();
    return;
  }
  res.end(body.subarray(start, end + 1));
});

server.listen(PORT, "127.0.0.1", () => {
  console.log(`NOVA E2E server on http://127.0.0.1:${PORT}`);
});
