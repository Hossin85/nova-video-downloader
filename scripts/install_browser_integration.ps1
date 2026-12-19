# install_browser_integration.ps1
#
# File + registry based installer for the NOVA browser integration (native
# messaging host, per-browser manifests and prepared extension folders). The
# desktop app performs the same setup automatically on first run; this script
# is for unattended installs / scripted repairs.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\install_browser_integration.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\install_browser_integration.ps1 -Browsers chrome,firefox
#
# Safe to run repeatedly: only missing/different files are rewritten and the
# registrations are refreshed idempotently. Never touches app settings, the
# database or downloaded files.

param(
    [string[]]$Browsers = @("chrome", "firefox", "brave", "edge"),
    [string]$DataDir = "",
    [string]$HostExe = "",
    [string]$ExtensionSource = ""
)

$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..")

# Accept both `-Browsers chrome,firefox` (single comma-separated string when
# invoked with powershell -File) and `-Browsers @("chrome","firefox")`.
$Browsers = @($Browsers | ForEach-Object { $_ -split "," } | ForEach-Object { $_.Trim() } | Where-Object { $_ })

if (-not $DataDir) { $DataDir = Join-Path $env:APPDATA "com.nova.videodownloader" }
$browserDir = Join-Path $DataDir "browser"
if (-not $ExtensionSource) { $ExtensionSource = Join-Path $root "browser-extension" }

if (-not $HostExe) {
    $candidates = @(
        (Join-Path $root "src-tauri\binaries\nova-native-host.exe"),
        (Join-Path $root "target\release\nova-native-host.exe")
    )
    $HostExe = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $HostExe -or -not (Test-Path $HostExe)) {
    Write-Host "ERROR: nova-native-host.exe not found. Build it with: cargo build --release -p nova-native-host" -ForegroundColor Red
    exit 1
}
if (-not (Test-Path (Join-Path $ExtensionSource "shared\background.js"))) {
    Write-Host "ERROR: extension sources not found under $ExtensionSource" -ForegroundColor Red
    exit 1
}

# App version (matches env!("CARGO_PKG_VERSION") in the Rust sources).
$version = "1.0.1"
$conf = Join-Path $root "src-tauri\tauri.conf.json"
if (Test-Path $conf) {
    try {
        $j = Get-Content $conf -Raw | ConvertFrom-Json
        if ($j.version) { $version = [string]$j.version }
    } catch { }
}

$hostBytes = [System.IO.File]::ReadAllBytes($HostExe)
$sha = ([System.Security.Cryptography.SHA256]::Create().ComputeHash($hostBytes) | ForEach-Object { $_.ToString("x2") }) -join ""
$versionedHost = "nova-native-host-$version-$($sha.Substring(0, 8)).exe"

$hostDir = Join-Path $browserDir "native-host"
$manifestsDir = Join-Path $browserDir "manifests"
$hostDest = Join-Path $hostDir $versionedHost

New-Item -ItemType Directory -Force -Path $hostDir, $manifestsDir | Out-Null
Copy-Item -Force $HostExe $hostDest

$bridgeFile = Join-Path $browserDir "bridge.json"
$logFile = Join-Path $browserDir "native-host.log"
$hostConfig = @{ bridgeFile = $bridgeFile; logFile = $logFile } | ConvertTo-Json
[System.IO.File]::WriteAllText((Join-Path $hostDir "host-config.json"), $hostConfig, (New-Object System.Text.UTF8Encoding($false)))

$CHROMIUM_ID = "bmbodmolnfbgdcpiflnccfladpfpefpj"
$FIREFOX_ID = "nova-downloader@nova.app"
$CHROMIUM_ORIGIN = "chrome-extension://$CHROMIUM_ID/"

$registryKeys = @{
    chrome = "Software\Google\Chrome\NativeMessagingHosts\nova_downloader"
    brave  = "Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\nova_downloader"
    edge   = "Software\Microsoft\Edge\NativeMessagingHosts\nova_downloader"
}

function Write-IfChanged([string]$Path, [byte[]]$Bytes) {
    $dir = Split-Path -Parent $Path
    if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Force -Path $dir | Out-Null }
    if (Test-Path $Path) {
        $old = [System.IO.File]::ReadAllBytes($Path)
        if ($old.Length -eq $Bytes.Length) {
            $same = $true
            for ($i = 0; $i -lt $old.Length; $i++) { if ($old[$i] -ne $Bytes[$i]) { $same = $false; break } }
            if ($same) { return $false }
        }
    }
    [System.IO.File]::WriteAllBytes($Path, $Bytes)
    return $true
}

function Write-TextIfChanged([string]$Path, [string]$Text) {
    return Write-IfChanged $Path ([System.Text.Encoding]::UTF8.GetBytes($Text))
}

$utf8 = New-Object System.Text.UTF8Encoding($false)
$failed = @()
$done = @()

foreach ($b in $Browsers) {
    $kind = $b.ToLowerInvariant()
    if ($kind -notin @("chrome", "firefox", "brave", "edge")) {
        Write-Host "Skipping unknown browser: $b" -ForegroundColor Yellow
        continue
    }
    try {
        $extDir = Join-Path $browserDir "extensions\$kind"
        New-Item -ItemType Directory -Force -Path (Join-Path $extDir "icons") | Out-Null

        # Shared extension files + icons.
        foreach ($f in @("background.js", "content.js", "popup.html", "popup.js")) {
            $src = Join-Path $ExtensionSource "shared\$f"
            [void](Write-IfChanged (Join-Path $extDir $f) ([System.IO.File]::ReadAllBytes($src)))
        }
        foreach ($f in @("icon16.png", "icon32.png", "icon48.png", "icon128.png")) {
            $src = Join-Path $ExtensionSource "shared\icons\$f"
            [void](Write-IfChanged (Join-Path $extDir "icons\$f") ([System.IO.File]::ReadAllBytes($src)))
        }
        $manifestSrc = if ($kind -eq "firefox") { "firefox" } else { "chromium" }
        [void](Write-IfChanged (Join-Path $extDir "manifest.json") ([System.IO.File]::ReadAllBytes((Join-Path $ExtensionSource "$manifestSrc\manifest.json"))))
        [void](Write-TextIfChanged (Join-Path $extDir "browser-target.js") "globalThis.NOVA_TARGET_BROWSER = `"$kind`";`n")

        # Native messaging host manifest.
        if ($kind -eq "firefox") {
            $manifest = [ordered]@{
                name               = "nova_downloader"
                description        = "NOVA Video Downloader - download capture native messaging host"
                path               = $hostDest
                type               = "stdio"
                allowed_extensions = @($FIREFOX_ID)
            }
            $manifestPath = Join-Path $env:APPDATA "Mozilla\NativeMessagingHosts\nova_downloader.json"
        } else {
            $manifest = [ordered]@{
                name            = "nova_downloader"
                description     = "NOVA Video Downloader - download capture native messaging host"
                path            = $hostDest
                type            = "stdio"
                allowed_origins = @($CHROMIUM_ORIGIN)
            }
            $manifestPath = Join-Path $manifestsDir "nova_downloader.$kind.json"
        }
        $json = ($manifest | ConvertTo-Json -Depth 4) + "`n"
        [void](Write-TextIfChanged $manifestPath $json)

        if ($kind -ne "firefox") {
            $key = "HKCU:\$($registryKeys[$kind])"
            New-Item -Force -Path $key | Out-Null
            Set-ItemProperty -Path $key -Name "(default)" -Value $manifestPath
        }
        $done += $kind
        Write-Host "  [ok] $kind  extension: $extDir" -ForegroundColor Green
    } catch {
        $failed += $kind
        Write-Host "  [FAILED] ${kind}: $($_.Exception.Message)" -ForegroundColor Red
    }
}

Write-Host ""
Write-Host "Prepared: $($done -join ', ')"
if ($failed.Count -gt 0) {
    Write-Host "Failed:   $($failed -join ', ')" -ForegroundColor Red
    exit 1
}
Write-Host "Next: load the unpacked extension in each browser (see the app's Settings page for exact steps)."
exit 0
