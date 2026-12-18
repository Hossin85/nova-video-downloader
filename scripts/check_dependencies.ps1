# check_dependencies.ps1 — verify every tool needed to build NOVA Video Downloader.
# Usage:  powershell -ExecutionPolicy Bypass -File scripts\check_dependencies.ps1
# Exit code 0 = everything present, 1 = something is missing.

$ErrorActionPreference = "Continue"
$script:failed = $false

function Write-Ok($msg)   { Write-Host "  [OK]   $msg" -ForegroundColor Green }
function Write-Miss($msg) { Write-Host "  [MISS] $msg" -ForegroundColor Red;  $script:failed = $true }
function Write-Warn2($msg){ Write-Host "  [WARN] $msg" -ForegroundColor Yellow }

Write-Host ""
Write-Host "=== NOVA Video Downloader - build dependency check ===" -ForegroundColor Cyan

# 1. Windows
if ($env:OS -like "*Windows*") { Write-Ok "Windows detected" }
else { Write-Miss "This project builds on Windows 10/11 only (current OS: $($env:OS))" }

# 2. Rust (rustc + cargo)
$rustc = Get-Command rustc -ErrorAction SilentlyContinue
$cargo = Get-Command cargo -ErrorAction SilentlyContinue
if ($rustc -and $cargo) {
    Write-Ok "Rust toolchain: $( (& rustc --version) ) / $( (& cargo --version) )"
} else {
    Write-Miss "Rust toolchain (rustc/cargo) not found on PATH"
    Write-Host "         Install it with:  winget install Rustlang.Rustup   (then: rustup default stable-msvc)" -ForegroundColor Yellow
    Write-Host "         or from https://rustup.rs  (needs the MSVC 'Desktop development with C++' workload too)" -ForegroundColor Yellow
}

# 2b. MSVC C++ build tools + MSVC Rust host (checked always, not only when Rust is missing)
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (Test-Path $vswhere) {
    $vc = & $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    if ($vc) { Write-Ok "MSVC C++ build tools found" }
    else { Write-Miss "MSVC 'Desktop development with C++' workload (required to link the EXE)" }
} else {
    Write-Miss "Visual Studio Build Tools not detected (MSVC C++ is required to link the EXE)"
    Write-Host '         Install: winget install Microsoft.VisualStudio.2022.BuildTools --override "--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"' -ForegroundColor Yellow
}
if ($rustc) {
    $host_ = (& rustc -vV | Select-String "^host:").ToString()
    if ($host_ -match "msvc") { Write-Ok "Rust host is MSVC ($($host_.Trim()))" }
    else { Write-Miss "Rust host is not MSVC ($($host_.Trim())) - run: rustup default stable-msvc" }
}

# 3. Node.js + npm
$node = Get-Command node -ErrorAction SilentlyContinue
$npm  = Get-Command npm  -ErrorAction SilentlyContinue
if ($node -and $npm) {
    Write-Ok "Node.js: $( (& node --version) )   npm: $( (& npm --version) )"
} else {
    Write-Miss "Node.js + npm not found on PATH"
    Write-Host "         Install with:  winget install OpenJS.NodeJS.LTS" -ForegroundColor Yellow
}

# 4. WebView2 runtime (required to run the app, checked via registry)
$wv2 = $null
foreach ($root in "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients", "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients", "HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients") {
    $key = Get-ItemProperty -Path "$root\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" -ErrorAction SilentlyContinue
    if ($key -and $key.pv) { $wv2 = $key.pv; break }
}
if ($wv2) { Write-Ok "WebView2 Runtime $wv2 installed" }
else {
    Write-Warn2 "WebView2 Runtime not detected via registry"
    Write-Host "         The NSIS installer installs it automatically (downloadBootstrapper)." -ForegroundColor Yellow
    Write-Host "         Manual installer: https://developer.microsoft.com/microsoft-edge/webview2/" -ForegroundColor Yellow
}

# 5. Internet connectivity to the registries used during the build
try {
    Invoke-WebRequest -Uri "https://registry.npmjs.org" -Method Head -TimeoutSec 10 -UseBasicParsing | Out-Null
    Write-Ok "npm registry reachable"
} catch { Write-Warn2 "npm registry not reachable (offline build will fail)" }

try {
    Invoke-WebRequest -Uri "https://static.crates.io" -Method Head -TimeoutSec 10 -UseBasicParsing | Out-Null
    Write-Ok "crates.io reachable"
} catch { Write-Warn2 "crates.io not reachable (cargo will fail to fetch dependencies)" }

# 6. Disk space on the system drive
$freeGB = [math]::Round((Get-PSDrive C).Free / 1GB, 1)
if ($freeGB -ge 10) { Write-Ok "Free disk space: $freeGB GB" }
else { Write-Miss "Free disk space below 10 GB ($freeGB GB) - a full build needs ~10-15 GB" }

Write-Host ""
if ($script:failed) {
    Write-Host "RESULT: missing required components - fix the [MISS] lines above, then run the check again." -ForegroundColor Red
    exit 1
}
Write-Host "RESULT: all required build components are present. You can run scripts\build_windows.ps1" -ForegroundColor Green
exit 0
