# Third-party licenses

Every component below is used and redistributed under its own license.
Binaries are **fetched at build time** from the official sources listed —
they are not committed to this repository.

## Rust crates (dependencies)

| Crate | License | Notes |
|---|---|---|
| tauri, tauri-build | MIT / Apache-2.0 | desktop framework |
| tauri-plugin-clipboard-manager, dialog, notification, opener, autostart, single-instance | MIT / Apache-2.0 | official Tauri plugins |
| wry / tao (via tauri) | MIT / Apache-2.0 | WebView wrapper |
| tokio, tokio-macros | MIT | async runtime |
| reqwest, hyper, rustls, rustls-native-certs, webpki-roots, … | MIT / Apache-2.0 | HTTP stack (TLS via rustls, no OpenSSL) |
| serde, serde_json | MIT / Apache-2.0 | serialization |
| rusqlite (+ libsqlite3-sys bundled SQLite) | MIT / Apache-2.0; SQLite is public domain | database |
| tracing, tracing-subscriber | MIT | logging |
| thiserror | MIT / Apache-2.0 | error derive |
| anyhow | MIT / Apache-2.0 | error handling |
| uuid | MIT / Apache-2.0 | ids |
| chrono | MIT / Apache-2.0 | timestamps |
| directories | MIT / Apache-2.0 | system folders |
| fs2 | MIT / Apache-2.0 | disk free space |
| zip | MIT | FFmpeg archive extraction |
| futures-util | MIT / Apache-2.0 | async streams |
| tempfile (dev) | MIT / Apache-2.0 | tests |

The authoritative list with exact versions is in `Cargo.lock` after a build.
Run `cargo license` to regenerate per-crate license text.

## Frontend (npm)

| Package | License |
|---|---|
| @tauri-apps/api, @tauri-apps/cli | MIT / Apache-2.0 |
| @tauri-apps/plugin-* (dialog, clipboard-manager, notification, opener, autostart) | MIT / Apache-2.0 |
| vite | MIT |
| typescript | Apache-2.0 |

## Bundled engine binaries (downloaded by scripts/fetch_engines.ps1)

| Binary | Source | License |
|---|---|---|
| `yt-dlp.exe` | https://github.com/yt-dlp/yt-dlp/releases (SHA2-256SUMS verified) | **The Unlicense** (public domain) |
| `ffmpeg.exe`, `ffprobe.exe` | https://github.com/BtbN/FFmpeg-Builds/releases (`ffmpeg-master-latest-win64-gpl.zip`) | **GPL v3** build of FFmpeg. FFmpeg itself is LGPL-2.1+ with optional GPL components; this build enables them. Source: https://ffmpeg.org/download.html and the BtbN repository above. |
| `qjs.exe` | https://github.com/quickjs-ng/quickjs/releases | QuickJS-ng JavaScript engine, **MIT**. Used by yt-dlp to solve YouTube JS challenges. |
| `aria2c.exe` | https://github.com/aria2/aria2/releases (`aria2-1.37.0-win-64bit-build1.zip`, SHA-256 pinned in `scripts/fetch_engines.ps1`) | aria2 download utility, **GPL-2.0-or-later** (with OpenSSL linking exception). Used as yt-dlp's external downloader for multi-connection transfers; run as a separate process. Source: https://github.com/aria2/aria2. |

GPL compliance note: distributing a GPL FFmpeg build requires offering the
corresponding source. The source is available from the URLs above; keep this
file together with any redistribution of the installer or portable build.

## Tooling used during development (not distributed)

| Tool | License |
|---|---|
| Pillow (icon generation script) | MIT-CMU |
| Node.js | MIT |
| Rust toolchain (rustup/rustc) | MIT / Apache-2.0 |

## Webview

| Component | License |
|---|---|
| Microsoft Edge WebView2 Runtime (required on end-user machines; bootstrapped by the NSIS installer when missing) | Proprietary Microsoft license, free to redistribute the bootstrapper per Microsoft's terms |
