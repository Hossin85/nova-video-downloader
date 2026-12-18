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

Write-Host ""
Write-Host "=== Engine binaries ready ===" -ForegroundColor Green
Get-ChildItem $Dest | ForEach-Object {
    $mb = [math]::Round($_.Length / 1MB, 1)
    Write-Host ("  {0}  {1} MB" -f $_.Name, $mb)
}
Write-Host ""
exit 0
