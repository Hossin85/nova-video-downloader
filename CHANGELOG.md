# Changelog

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
