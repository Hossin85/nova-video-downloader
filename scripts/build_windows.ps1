# build_windows.ps1 - full build pipeline for NOVA Video Downloader.
#
#   1. verify build dependencies
#   2. download yt-dlp.exe / ffmpeg.exe into src-tauri\binaries (if missing)
#   3. npm install
#   4. frontend build (tsc + vite -> dist/)
#   5. npx tauri build  -> release EXE + NSIS installer
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\build_windows.ps1              # full build
#   powershell -ExecutionPolicy Bypass -File scripts\build_windows.ps1 -SkipEngines # keep existing binaries
#   powershell -ExecutionPolicy Bypass -File scripts\build_windows.ps1 -Dev         # cargo dev-check only

param(
    [switch]$SkipEngines,
    [switch]$Dev
)

$ErrorActionPreference = "Stop"
$root    = Resolve-Path "$PSScriptRoot\.."
Set-Location $root

function Step($msg)  { Write-Host ""; Write-Host "==> $msg" -ForegroundColor Cyan }
function Fail($msg)  { Write-Host ""; Write-Host "BUILD FAILED: $msg" -ForegroundColor Red; exit 1 }

$sw = [System.Diagnostics.Stopwatch]::StartNew()
Write-Host "=============================================" -ForegroundColor Cyan
Write-Host " NOVA Video Downloader - Windows build"        -ForegroundColor Cyan
Write-Host "=============================================" -ForegroundColor Cyan

# ── 1. dependencies ──────────────────────────────────────────────────────────
Step "1/5 checking build dependencies"
& (Join-Path $PSScriptRoot "check_dependencies.ps1")
if ($LASTEXITCODE -ne 0) {
    Fail "install the missing components listed above, then run this script again"
}

# ── 2. engines ───────────────────────────────────────────────────────────────
if (-not $SkipEngines) {
    Step "2/5 fetching engines (yt-dlp / ffmpeg)"
    $binDir = Join-Path $root "src-tauri\binaries"
    $haveAll = (Test-Path (Join-Path $binDir "yt-dlp.exe")) -and
               (Test-Path (Join-Path $binDir "ffmpeg.exe")) -and
               (Test-Path (Join-Path $binDir "ffprobe.exe"))
    if ($haveAll) {
        Write-Host "    engines already present - skipping (use -SkipEngines behavior is automatic)" -ForegroundColor DarkGray
    } else {
        & (Join-Path $PSScriptRoot "fetch_engines.ps1")
        if ($LASTEXITCODE -ne 0) { Fail "engine download failed - check your internet connection and re-run" }
    }
} else {
    Step "2/5 skipping engine download (-SkipEngines)"
}

# ── 3. npm install ───────────────────────────────────────────────────────────
Step "3/5 installing frontend dependencies (npm install)"
if (-not (Test-Path (Join-Path $root "node_modules"))) {
    npm install --no-audit --no-fund
    if ($LASTEXITCODE -ne 0) { Fail "npm install failed" }
} else {
    Write-Host "    node_modules present - skipping" -ForegroundColor DarkGray
}

# ── 4. frontend build ────────────────────────────────────────────────────────
Step "4/5 building the frontend (tsc + vite)"
npm run build
if ($LASTEXITCODE -ne 0) { Fail "frontend build failed (tsc/vite) - fix the TypeScript errors listed above" }

# ── 5. tauri build ───────────────────────────────────────────────────────────
if ($Dev) {
    Step "5/5 development check (cargo check of the Tauri layer)"
    $ErrorActionPreference = "Continue"   # PS 5.1 turns native stderr into terminating errors otherwise
    npx tauri build --no-bundle 2>&1 | Select-Object -Last 15
    $ec = $LASTEXITCODE
    $ErrorActionPreference = "Stop"
    if ($ec -ne 0) { Fail "cargo check failed - see the compiler errors above" }
    Write-Host ""
    Write-Host "DEV CHECK OK" -ForegroundColor Green
    exit 0
}

Step "5/5 building the release EXE + NSIS installer (this can take 5-20 minutes on the first run)"
$ErrorActionPreference = "Continue"   # cargo writes progress to stderr; PS 5.1 would abort on it with "Stop"
npx tauri build --bundles nsis 2>&1 | ForEach-Object {
    $line = "$_"
    if ($line -match "error(\[|:)" -or $line -match "^error") { Write-Host $line -ForegroundColor Red }
    elseif ($line -match "warning") { Write-Host $line -ForegroundColor DarkYellow }
    else { Write-Host $line -ForegroundColor DarkGray }
}
$tauriExit = $LASTEXITCODE
$ErrorActionPreference = "Stop"
if ($tauriExit -ne 0) {
    Write-Host ""
    Write-Host "Common fixes:" -ForegroundColor Yellow
    Write-Host "  - 'link.exe not found'  -> install the MSVC 'Desktop development with C++' workload" -ForegroundColor Yellow
    Write-Host "  - 'WebView2' errors     -> only affects running, not building; installer bootstraps it" -ForegroundColor Yellow
    Write-Host "  - 'missing icon'        -> run: python scripts\make_icons.py" -ForegroundColor Yellow
    Fail "tauri build failed - see the compiler output above"
}

# ── collect outputs ──────────────────────────────────────────────────────────
# Cargo workspace -> the target folder lives at the project root (not in src-tauri)
$release = Join-Path $root "target\release"
$nsisDir = Join-Path $release "bundle\nsis"
$exe     = Get-ChildItem $release -Filter "*.exe" -ErrorAction SilentlyContinue | Where-Object { $_.Name -notlike "*-uninstall*" } | Sort-Object Length -Descending | Select-Object -First 1
$installer = Get-ChildItem $nsisDir -Filter "*.exe" -ErrorAction SilentlyContinue | Select-Object -First 1

$sw.Stop()
Write-Host ""
Write-Host "=============================================" -ForegroundColor Green
Write-Host " BUILD OK  (took $([math]::Round($sw.Elapsed.TotalMinutes, 1)) minutes)" -ForegroundColor Green
Write-Host "=============================================" -ForegroundColor Green
if ($exe)     { Write-Host ("  App      : " + $exe.FullName + "  (" + [math]::Round($exe.Length / 1MB, 1) + " MB)") -ForegroundColor Green }
if ($installer) { Write-Host ("  Installer: " + $installer.FullName + "  (" + [math]::Round($installer.Length / 1MB, 1) + " MB)") -ForegroundColor Green }
if ($installer) {
    $hash = (Get-FileHash $installer.FullName -Algorithm SHA256).Hash
    Write-Host ("  SHA-256  : " + $hash) -ForegroundColor Green
    Start-Process explorer.exe -ArgumentList "/select,`"$($installer.FullName)`""
} else {
    Write-Host "  WARNING: no installer found in $nsisDir" -ForegroundColor Yellow
}
Write-Host ""
Write-Host "Next: run scripts\package_release.ps1 to assemble a distributable Release folder."
Write-Host ""
exit 0
