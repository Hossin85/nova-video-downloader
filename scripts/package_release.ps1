# package_release.ps1 - assemble a distributable Release folder:
#   Release/
#     NOVA-Video-Downloader-Setup-<version>.exe     (NSIS installer)
#     NOVA-Video-Downloader-<version>-Portable.zip  (portable: EXE + engines + readme)
#
# Run AFTER scripts\build_windows.ps1 finished successfully.

$ErrorActionPreference = "Stop"
$root  = Resolve-Path "$PSScriptRoot\.."
$version = (Get-Content (Join-Path $root "src-tauri\tauri.conf.json") -Raw | ConvertFrom-Json).version
$release = Join-Path $root "target\release"   # Cargo workspace root
$outDir  = Join-Path $root "Release"

$installer = Get-ChildItem (Join-Path $release "bundle\nsis") -Filter "*.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $installer) {
    Write-Host "ERROR: no NSIS installer found - run scripts\build_windows.ps1 first." -ForegroundColor Red
    exit 1
}

$exe = Get-ChildItem $release -Filter "nova-app.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
if (-not $exe) {
    $exe = Get-ChildItem $release -Filter "*.exe" | Where-Object { $_.Name -notlike "*-uninstall*" -and $_.Name -notlike "*.bak" } | Sort-Object Length -Descending | Select-Object -First 1
}

New-Item -ItemType Directory -Force -Path $outDir | Out-Null
Copy-Item $installer.FullName (Join-Path $outDir "NOVA-Video-Downloader-Setup-$version.exe") -Force
Write-Host "[OK] installer copied" -ForegroundColor Green

# ── portable build ───────────────────────────────────────────────────────────
$portable = Join-Path $outDir "portable-tmp"
New-Item -ItemType Directory -Force -Path (Join-Path $portable "binaries") | Out-Null
Copy-Item $exe.FullName (Join-Path $portable "NOVA Video Downloader.exe") -Force

$binDir = Join-Path $root "src-tauri\binaries"
foreach ($bin in "yt-dlp.exe", "ffmpeg.exe", "ffprobe.exe", "aria2c.exe", "qjs.exe") {
    $src = Join-Path $binDir $bin
    if (Test-Path $src) { Copy-Item $src (Join-Path $portable "binaries\$bin") -Force }
    else { Write-Host "[WARN] $bin missing - run scripts\fetch_engines.ps1" -ForegroundColor Yellow }
}

$readme = Join-Path $portable "README-PORTABLE.txt"
@"
NOVA Video Downloader $version - Portable
=========================================

Run "NOVA Video Downloader.exe".

Requirements:
  - Windows 10/11 with the WebView2 Runtime (preinstalled on up-to-date systems;
    if missing, install it from https://developer.microsoft.com/microsoft-edge/webview2/)
  - The engines in the "binaries" folder next to the EXE (yt-dlp / ffmpeg / ffprobe)

Notes:
  - Settings, database and logs live in %APPDATA%\com.nova.videodownloader
  - "binaries" engines are used when the per-user engines folder is empty
  - Keep this folder together when moving it to a USB drive
"@ | Set-Content -Path $readme -Encoding UTF8

$zipPath = Join-Path $outDir "NOVA-Video-Downloader-$version-Portable.zip"
if (Test-Path $zipPath) { Remove-Item $zipPath -Force }
Compress-Archive -Path "$portable\*" -DestinationPath $zipPath -Force
Remove-Item $portable -Recurse -Force

Write-Host "[OK] portable zip created" -ForegroundColor Green
$sums = Get-ChildItem $outDir -File | ForEach-Object { "$((Get-FileHash $_.FullName -Algorithm SHA256).Hash)  $($_.Name)" }
$sums | Set-Content (Join-Path $outDir "SHA256SUMS.txt") -Encoding ASCII
Write-Host "[OK] SHA256SUMS.txt written" -ForegroundColor Green

Write-Host ""
Write-Host "Release folder:" -ForegroundColor Cyan
Get-ChildItem $outDir | ForEach-Object {
    $mb = [math]::Round($_.Length / 1MB, 1)
    Write-Host ("  {0}  {1} MB" -f $_.Name, $mb)
}
Write-Host ""
exit 0
