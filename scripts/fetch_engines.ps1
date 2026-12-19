# fetch_engines.ps1 - download yt-dlp.exe / ffmpeg.exe / ffprobe.exe into
# src-tauri\binaries so they ship inside the installer and the portable build.
#
#   yt-dlp  : official GitHub release, verified against SHA2-256SUMS  (Unlicense)
#   FFmpeg  : BtbN "latest" win64 GPL build, extracted from the zip    (GPL, see THIRD_PARTY_LICENSES.md)
#
# Usage: powershell -ExecutionPolicy Bypass -File scripts\fetch_engines.ps1 [-SkipFFmpeg]

param(
    [string]$Dest = "$PSScriptRoot\..\src-tauri\binaries",
    [switch]$SkipFFmpeg
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
$ProgressPreference = "SilentlyContinue"

New-Item -ItemType Directory -Force -Path $Dest | Out-Null

function Fetch-File {
    param([string]$Url, [string]$OutPath, [int]$MinSizeMB = 1)
    if (Test-Path $OutPath) {
        $mb = [math]::Round((Get-Item $OutPath).Length / 1MB, 1)
        Write-Host "  [SKIP] $(Split-Path $OutPath -Leaf) already present ($mb MB)" -ForegroundColor DarkGray
        return $true
    }
    Write-Host "  [GET ] $Url" -ForegroundColor Cyan
    try {
        Invoke-WebRequest -Uri $Url -OutFile $OutPath -UseBasicParsing -TimeoutSec 600
    } catch {
        Write-Host "  [FAIL] download failed: $($_.Exception.Message)" -ForegroundColor Red
        if (Test-Path $OutPath) { Remove-Item $OutPath -Force }
        return $false
    }
    $mb = [math]::Round((Get-Item $OutPath).Length / 1MB, 1)
    if ($mb -lt $MinSizeMB) {
        Write-Host "  [FAIL] file too small ($mb MB) - looks invalid" -ForegroundColor Red
        Remove-Item $OutPath -Force
        return $false
    }
    Write-Host "  [OK  ] $(Split-Path $OutPath -Leaf) ($mb MB)" -ForegroundColor Green
    return $true
}

Write-Host ""
Write-Host "=== Fetching external engines into $Dest ===" -ForegroundColor Cyan

# ── 1. yt-dlp.exe (+ SHA-256 verification from the official checksums file) ──
$ytdlpPath = Join-Path $Dest "yt-dlp.exe"
$ytdlpUrl  = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe"
$sumsUrl   = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS"

if (Fetch-File -Url $ytdlpUrl -OutPath $ytdlpPath -MinSizeMB 5) {
    try {
        $tmpSums = Join-Path $env:TEMP "nova-sha2-256sums.txt"
        if (Fetch-File -Url $sumsUrl -OutPath $tmpSums -MinSizeMB 0) {
            $expected = $null
            foreach ($line in Get-Content $tmpSums) {
                if ($line -match "^([0-9a-fA-F]{64})\s+\*?yt-dlp\.exe\s*$") { $expected = $Matches[1].ToLower(); break }
            }
            if ($expected) {
                $actual = (Get-FileHash -Path $ytdlpPath -Algorithm SHA256).Hash.ToLower()
                if ($actual -eq $expected) {
                    Write-Host "  [OK  ] yt-dlp.exe SHA-256 verified" -ForegroundColor Green
                } else {
                    Write-Host "  [FAIL] yt-dlp.exe SHA-256 MISMATCH - removing the file" -ForegroundColor Red
                    Remove-Item $ytdlpPath -Force
                    Remove-Item $tmpSums -Force -ErrorAction SilentlyContinue
                    exit 1
                }
            } else {
                Write-Host "  [WARN] could not parse SHA2-256SUMS for yt-dlp.exe - skipping verification" -ForegroundColor Yellow
            }
            Remove-Item $tmpSums -Force -ErrorAction SilentlyContinue
        }
    } catch {
        Write-Host "  [WARN] verification step failed: $($_.Exception.Message)" -ForegroundColor Yellow
    }
} else {
    Write-Host "ERROR: yt-dlp.exe could not be downloaded." -ForegroundColor Red
    exit 1
}

# ── 2. FFmpeg (ffmpeg.exe + ffprobe.exe from the BtbN win64 GPL build) ───────
if (-not $SkipFFmpeg) {
    $ffmpegZip = Join-Path $Dest "ffmpeg-latest.zip"
    $ffmpegUrl = "https://github.com/BtbN/FFmpeg-Builds/releases/latest/download/ffmpeg-master-latest-win64-gpl.zip"
    if (Fetch-File -Url $ffmpegUrl -OutPath $ffmpegZip -MinSizeMB 10) {
        try {
            $tmpDir = Join-Path $env:TEMP ("nova-ffmpeg-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
            Expand-Archive -Path $ffmpegZip -DestinationPath $tmpDir -Force
            $ok = $true
            foreach ($bin in "ffmpeg.exe", "ffprobe.exe") {
                $found = Get-ChildItem -Path $tmpDir -Recurse -Filter $bin | Select-Object -First 1
                if ($found) {
                    Copy-Item $found.FullName (Join-Path $Dest $bin) -Force
                    Write-Host "  [OK  ] extracted $bin" -ForegroundColor Green
                } else {
                    Write-Host "  [FAIL] $bin not found inside the archive" -ForegroundColor Red
                    $ok = $false
                }
            }
            Remove-Item $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
            Remove-Item $ffmpegZip -Force -ErrorAction SilentlyContinue
            if (-not $ok) { exit 1 }
        } catch {
            Write-Host "  [FAIL] extraction failed: $($_.Exception.Message)" -ForegroundColor Red
            exit 1
        }
    } else {
        Write-Host "ERROR: FFmpeg archive could not be downloaded." -ForegroundColor Red
        exit 1
    }
}

# -- 2b. aria2c.exe - multi-connection download accelerator -------------------
# yt-dlp hands plain HTTP(S) streams to aria2c (up to 16 connections per file),
# which is several times faster than a single connection on throttled CDNs.
# The zip is pinned to an exact SHA-256 (official aria2 1.37.0 release,
# GPL-2.0-or-later with OpenSSL exception). Failure is NON-fatal: the app
# simply keeps using yt-dlp's built-in downloader.
$aria2Path = Join-Path $Dest "aria2c.exe"
if (-not (Test-Path $aria2Path)) {
    $aria2Url  = "https://github.com/aria2/aria2/releases/download/release-1.37.0/aria2-1.37.0-win-64bit-build1.zip"
    $aria2Sha  = "67d015301eef0b612191212d564c5bb0a14b5b9c4796b76454276a4d28d9b288"
    $aria2Zip  = Join-Path $env:TEMP "nova-aria2.zip"
    try {
        Write-Host "  [GET ] $aria2Url" -ForegroundColor Cyan
        Invoke-WebRequest -Uri $aria2Url -OutFile $aria2Zip -UseBasicParsing -TimeoutSec 300
        $actual = (Get-FileHash -Path $aria2Zip -Algorithm SHA256).Hash.ToLower()
        if ($actual -ne $aria2Sha) { throw "SHA-256 mismatch (got $actual)" }
        $x = Join-Path $env:TEMP ("nova-aria2-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
        Expand-Archive -Path $aria2Zip -DestinationPath $x -Force
        $f = Get-ChildItem $x -Recurse -Filter "aria2c.exe" | Select-Object -First 1
        if (-not $f) { throw "aria2c.exe not found in archive" }
        Copy-Item $f.FullName $aria2Path -Force
        Remove-Item $x -Recurse -Force -ErrorAction SilentlyContinue
        $ver = & $aria2Path --version 2>&1 | Select-Object -First 1
        Write-Host "  [OK  ] aria2c.exe ready, SHA-256 verified ($ver)" -ForegroundColor Green
    } catch {
        Write-Host "  [WARN] aria2c.exe unavailable ($($_.Exception.Message)) - downloads will use the built-in downloader" -ForegroundColor Yellow
        if (Test-Path $aria2Path) { Remove-Item $aria2Path -Force -ErrorAction SilentlyContinue }
    } finally {
        Remove-Item $aria2Zip -Force -ErrorAction SilentlyContinue
    }
} else {
    Write-Host "  [SKIP] aria2c.exe already present" -ForegroundColor DarkGray
}

# -- 3. QuickJS (qjs.exe) - JavaScript runtime used by yt-dlp for YouTube ----
# Without a JS runtime, YouTube downloads are throttled to ~50 KB/s.
# quickjs-ng is MIT licensed and tiny (~1 MB). Failure here is non-fatal.
$qjsPath = Join-Path $Dest "qjs.exe"
if (-not (Test-Path $qjsPath)) {
    try {
        $headers = @{ "User-Agent" = "nova-build" }
        if ($env:GITHUB_TOKEN) { $headers["Authorization"] = "Bearer $($env:GITHUB_TOKEN)" }
        $rel = Invoke-RestMethod -Uri "https://api.github.com/repos/quickjs-ng/quickjs/releases/latest" -Headers $headers
        Write-Host "  quickjs-ng release $($rel.tag_name); assets: $((($rel.assets | ForEach-Object { $_.name }) -join ', '))" -ForegroundColor DarkGray
        $cands = $rel.assets | Where-Object { $_.name -match "windows" -and $_.name -match "x86_64|x64|amd64" -and $_.name -notmatch "arm|i686|mingw|\.sha|\.sig" }
        $asset = ($cands | Where-Object { $_.name -match "^qjs" } | Select-Object -First 1)
        if (-not $asset) { $asset = $cands | Select-Object -First 1 }
        if ($asset) {
            $tmp = Join-Path $env:TEMP $asset.name
            Invoke-WebRequest -Uri $asset.browser_download_url -OutFile $tmp -UseBasicParsing -TimeoutSec 300
            if ($asset.name -like "*.zip") {
                $x = Join-Path $env:TEMP ("qjs-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
                Expand-Archive -Path $tmp -DestinationPath $x -Force
                $f = Get-ChildItem $x -Recurse -Filter "qjs*.exe" | Where-Object { $_.Name -notmatch "qjsc" } | Select-Object -First 1
                if ($f) { Copy-Item $f.FullName $qjsPath -Force }
                Remove-Item $x -Recurse -Force -ErrorAction SilentlyContinue
            } else {
                Copy-Item $tmp $qjsPath -Force
            }
            Remove-Item $tmp -Force -ErrorAction SilentlyContinue
        }
        if (Test-Path $qjsPath) {
            $ver = & $qjsPath --help 2>&1 | Select-Object -First 1
            if ($LASTEXITCODE -gt 1) { throw "qjs.exe does not run (exit $LASTEXITCODE)" }
            Write-Host "  [OK  ] qjs.exe ready ($ver)" -ForegroundColor Green
        } else {
            Write-Host "  [WARN] qjs.exe not found in quickjs-ng release - YouTube may be slow" -ForegroundColor Yellow
        }
    } catch {
        Write-Host "  [WARN] qjs.exe download failed: $($_.Exception.Message)" -ForegroundColor Yellow
        if (Test-Path $qjsPath) { Remove-Item $qjsPath -Force -ErrorAction SilentlyContinue }
    }
} else {
    Write-Host "  [SKIP] qjs.exe already present" -ForegroundColor DarkGray
}

Write-Host ""
Write-Host "=== Engine binaries ready ===" -ForegroundColor Green
Get-ChildItem $Dest | ForEach-Object {
    $mb = [math]::Round($_.Length / 1MB, 1)
    Write-Host ("  {0}  {1} MB" -f $_.Name, $mb)
}
Write-Host ""
exit 0
