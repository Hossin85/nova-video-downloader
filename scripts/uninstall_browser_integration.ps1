# uninstall_browser_integration.ps1
#
# Removes the NOVA browser integration registrations and prepared files.
# By default it keeps the native host executable and everything outside
# <DataDir>\browser untouched (settings, database, downloads).
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\uninstall_browser_integration.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\uninstall_browser_integration.ps1 -All

param(
    [string[]]$Browsers = @("chrome", "firefox", "brave", "edge"),
    [string]$DataDir = "",
    [switch]$All
)

$ErrorActionPreference = "Stop"
$Browsers = @($Browsers | ForEach-Object { $_ -split "," } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if (-not $DataDir) { $DataDir = Join-Path $env:APPDATA "com.nova.videodownloader" }
$browserDir = Join-Path $DataDir "browser"

$registryKeys = @{
    chrome = "Software\Google\Chrome\NativeMessagingHosts\nova_downloader"
    brave  = "Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\nova_downloader"
    edge   = "Software\Microsoft\Edge\NativeMessagingHosts\nova_downloader"
}

foreach ($b in $Browsers) {
    $kind = $b.ToLowerInvariant()
    if ($kind -notin @("chrome", "firefox", "brave", "edge")) { continue }
    $extDir = Join-Path $browserDir "extensions\$kind"
    if (Test-Path $extDir) { Remove-Item -Recurse -Force $extDir -ErrorAction SilentlyContinue }

    if ($kind -eq "firefox") {
        $fm = Join-Path $env:APPDATA "Mozilla\NativeMessagingHosts\nova_downloader.json"
        if (Test-Path $fm) { Remove-Item -Force $fm -ErrorAction SilentlyContinue }
    } else {
        $mf = Join-Path $browserDir "manifests\nova_downloader.$kind.json"
        if (Test-Path $mf) { Remove-Item -Force $mf -ErrorAction SilentlyContinue }
        $key = "HKCU:\$($registryKeys[$kind])"
        if (Test-Path $key) { Remove-Item -Force -Recurse $key -ErrorAction SilentlyContinue }
    }
    Write-Host "  [removed] $kind" -ForegroundColor Green
}

if ($All) {
    if (Test-Path $browserDir) {
        Remove-Item -Recurse -Force $browserDir -ErrorAction SilentlyContinue
        Write-Host "  [removed] $browserDir" -ForegroundColor Green
    }
}
exit 0
