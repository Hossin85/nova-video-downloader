# repair_browser_integration.ps1
#
# Re-creates any missing or outdated browser integration files, manifests and
# Registry entries (missing manifest, wrong host path, missing registry entry,
# wrong extension id, missing extension files). Prefers repairing in place
# without reinstalling the whole application.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\repair_browser_integration.ps1

param(
    [string[]]$Browsers = @("chrome", "firefox", "brave", "edge"),
    [string]$DataDir = "",
    [string]$HostExe = "",
    [string]$ExtensionSource = "",
    [switch]$All
)

$ErrorActionPreference = "Stop"
$Browsers = @($Browsers | ForEach-Object { $_ -split "," } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($All) {
    if (-not $DataDir) { $DataDir = Join-Path $env:APPDATA "com.nova.videodownloader" }
    $browserDir = Join-Path $DataDir "browser"
    # Same targeted cleanup the in-app "Reinstall components" performs:
    # remove registrations, manifests and extension folders, keep user data.
    & (Join-Path $PSScriptRoot "uninstall_browser_integration.ps1") -Browsers $Browsers -DataDir $DataDir
    if (Test-Path (Join-Path $browserDir "native-host")) {
        Get-ChildItem (Join-Path $browserDir "native-host") -File -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
    }
}

$argsList = @("-Browsers", ($Browsers -join ","))
if ($DataDir) { $argsList += @("-DataDir", $DataDir) }
if ($HostExe) { $argsList += @("-HostExe", $HostExe) }
if ($ExtensionSource) { $argsList += @("-ExtensionSource", $ExtensionSource) }
& (Join-Path $PSScriptRoot "install_browser_integration.ps1") @argsList
exit $LASTEXITCODE
