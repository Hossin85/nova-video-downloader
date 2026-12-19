# Changelog

## 1.1.0 — 2026-12-19

Speed release: instant quality lists, much faster downloads, safer settings.

### Analysis (qualities appear fast)

- **Instant preview**: YouTube title, channel and thumbnail appear within a
  fraction of a second (oEmbed) while the full quality list is still loading,
  with a loading skeleton and a live elapsed-time counter instead of a frozen
  spinner.
- **Clipboard pre-fetch**: a link is analyzed in the background the moment it
  is copied, so pressing "Use link" shows the qualities immediately.
- **Auto-analyze on paste** (Ctrl+V, context menu or the paste button); can be
  turned off in Settings.
- **Persistent analysis cache** (30 minutes, survives restarts) on top of the
  in-memory cache, plus de-duplication so a pre-fetch and a click on the same
  link share one yt-dlp process.
- yt-dlp is started once in the background at launch (the one-file build
  unpacks itself and is scanned by antivirus on first run), uses a persistent
  `--cache-dir` so solved YouTube player signatures are reused, and skips the
  extra requests that only list auto-translated subtitles.

### Download speed

- **Turbo downloads with aria2c** (up to 16 connections per file) for plain
  HTTP(S) streams handled by yt-dlp — including YouTube video and audio
  streams. HLS/DASH fragment streams keep yt-dlp's parallel fragment
  downloader. If aria2c is missing or an accelerated run fails for a reason
  that may be its fault, the same job is retried automatically with yt-dlp's
  built-in downloader (resume files are shared). New settings: *Turbo download*
  and *Turbo connections per file*.
- The 10 MiB ranged-request workaround is now applied only to YouTube hosts
  (it slowed every other site down); `--throttled-rate 100K` makes yt-dlp
  re-extract when a CDN throttles the connection.
- Native engine default raised from 6 to 8 parallel connections.
- `scripts/fetch_engines.ps1` fetches aria2c 1.37.0 pinned to a SHA-256
  (non-fatal if unavailable).

### Settings

- **Fixed lost changes**: toggling two options within the 350 ms debounce
  window only saved the last one. Changes are now merged and flushed when you
  leave the page or close the window; failed saves are retried with the next
  change and show the real error message.
- Settings written by older versions upgrade cleanly (new keys use defaults;
  covered by a unit test).

### Quality

- New unit tests: aria2c/yt-dlp argument builder, chunk-size host detection,
  disk cache round-trip/expiry/pruning, accelerator fallback policy, settings
  upgrade. The produced yt-dlp command line was also executed against yt-dlp
  2026.12.12 and aria2c 1.37.0 on a local range server.
- Workspace / app / installer bumped to 1.1.0.


## 1.0.1 — 2026-12-17

Security hardening after the first user build triggered a Kaspersky
heuristic warning (false positive — full analysis in `docs/SECURITY_AUDIT.md`).

### Security

- **SHA-256 verification for the in-app yt-dlp updater**: the downloaded
  `yt-dlp.exe` is now checked against the official `SHA2-256SUMS` manifest of
  the same release; on mismatch the file is deleted immediately and the update
  fails with a clear message. Previously only a size sanity check was applied
  (the pre-build script `fetch_engines.ps1` already verified checksums).
  Manifest parser lives in `nova-core/src/utils.rs::parse_sha256_sums` with
  unit tests; hashing is streamed via the `sha2` crate.
- Success message now distinguishes "SHA-256 verified" vs "verified by size
  only" (manifest unreachable) for full transparency.

### Docs

- `docs/SECURITY_AUDIT.md`: line-by-line security audit (every URL, spawned
  process, registry write, clipboard access, secret grep) plus the full
  explanation of why unsigned installers bundling PyInstaller-packed engines
  get heuristic flags, and the mitigation checklist (Kaspersky false-positive
  report, code signing, offline WebView2 installer option).

### Versions

- Workspace / app / installer bumped to 1.0.1.

## 1.0.0 — 2026-12-17

First public release of the full source package.

### Core (Rust — nova-core)

- URL validation/extraction (forbidden schemes, control chars, length caps).
- Windows-safe filename sanitization (illegal chars, bidi-control stripping,
  reserved device names, trailing dots/spaces, length cap) + duplicate naming
  + path-confinement helpers.
- yt-dlp JSON parsing: video info, real format list (storyboards filtered),
  quality labels, format selectors for every preset, custom `id+audio`
  selectors with charset validation, lossless-container rules (mp4/webm/mkv).
- Native HTTP engine: Range resume with ETag/Last-Modified validation and a
  safe restart on change, 1–8 parallel connections, token-bucket rate
  limiting, retries with exponential back-off, disk-space checks,
  cooperative cancellation, .part + .part.meta.json on-disk format.
- SQLite storage: downloads/history repository, key/value settings store,
  engine registry, schema migrations.
- Settings model with defaults, JSON patches and range clamping.
- Unit + integration tests (including a local HTTP test server exercising
  resume / resource-change / cancel / parallel downloads).

### App layer (Rust — src-tauri)

- Download manager: queue scheduling (priority + FIFO), pause/resume/cancel/
  retry/remove, filename-conflict dialog flow, startup restore, graceful
  shutdown pause, engine fallback (native → yt-dlp) on expired URLs.
- yt-dlp process runner: argument-vector spawning (never a shell),
  `--progress-template` parsing, phase detection (merging/converting),
  stderr tail capture with secret scrubbing.
- Commands: analyze_url, create_download, list/get/pause/resume/cancel/retry/
  remove_download, resolve_filename_conflict, queue controls, history CRUD,
  settings get/update, engines info/update (yt-dlp self-download + FFmpeg
  zip update), system info, choose_folder, open_file(_location), clipboard,
  app update check.
- Clipboard URL watcher with suggestions (never auto-starts).
- Custom window frame (44px titlebar, min/max/close), autostart sync,
  start-minimized, graceful close.

### Frontend (TypeScript)

- Three locales (ar/en/fr) with full RTL, centralized i18n.
- Home: URL bar with paste/clear, clipboard suggestion chip, video card with
  thumbnail/badges, quality presets with real availability hints, full format
  list, container choice limited to lossless options, subtitles and audio
  language, filename preview, folder picker.
- Downloads: live progress cards (speed/ETA/state chips), queue toolbar,
  conflict resolution banner, delete-with-file dialog.
- History: search/filter/sort/clear, per-record open/play/delete.
- Settings: general/downloads/appearance/engines/system-info with live save.
- Dark/light themes, font scaling, animation toggle, toast + Windows
  notifications.

### Build & packaging

- BUILD_WINDOWS.bat + scripts (check_dependencies / fetch_engines / 
  build_windows / package_release / make_icons).
- NSIS installer (per-user, Arabic/English/French language selector,
  WebView2 bootstrapper, desktop shortcut with the custom icon).
- Portable packaging script (EXE + engines + readme, zip).
- Icons generated from the user's uploaded artwork (ICO 16→256 + PNG set).
