# Engines folder (`src-tauri/binaries`)

This folder is bundled with the Windows installer / portable release.

`fetch_engines.ps1` downloads the two external engines here **before**
`tauri build` runs, so the user never has to install Python, yt-dlp or FFmpeg
manually:

| File          | Source (official releases)                                     | License |
| ------------- | -------------------------------------------------------------- | ------- |
| `yt-dlp.exe`  | https://github.com/yt-dlp/yt-dlp/releases (SHA2-256 verified)  | Unlicense (public domain) |
| `ffmpeg.exe`  | https://github.com/BtbN/FFmpeg-Builds/releases (latest win64)  | GPL-3.0 (FFmpeg build) — see THIRD_PARTY_LICENSES.md |
| `ffprobe.exe` | same FFmpeg archive                                            | GPL-3.0 |

The `.exe` files are **not committed** to the repository (see `.gitignore`);
`BUILD_WINDOWS.bat` fetches them automatically. At runtime the app prefers
engines found in the writable per-user folder (`engines/` under the app data
directory) so they can be updated in-app without admin rights, then falls
back to this bundled folder.

`binaries/` ships as a Tauri resource: `"resources": ["binaries/*"]`.
