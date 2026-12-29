# Opal — Verified 1-Line Windows 11 Installer (https://opalbridge.ch/install.ps1)
# Usage in PowerShell:  irm https://opalbridge.ch/install.ps1 | iex
# Verifies cryptographic SHA-256 against GitHub Release, clears Mark-of-the-Web (no false SmartScreen block),
# installs Opal (.NET 10 Liquid Glass HUD) + DeskDive (@lymvista Rust core), and opens the 30-second Opal Setup popup.

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

Write-Host ""
Write-Host "  Opal for Windows 11 — Native Dynamic Island & Computer-Use Assistant" -ForegroundColor White
Write-Host "  https://opalbridge.ch  |  MIT / Apache-2.0  |  Core: DeskDive (@lymvista)" -ForegroundColor DarkGray
Write-Host ""

$repo = "simoneggert16-png/opal"
$apiUrl = "https://api.github.com/repos/$repo/releases/latest"
Write-Host "  [1/4] Fetching latest verified release metadata from GitHub..." -ForegroundColor Gray
$rel = Invoke-RestMethod -Uri $apiUrl -Headers @{ "User-Agent" = "Opal-Windows-Installer/1.7.0" }

$exeAsset = $rel.assets | Where-Object { $_.name -eq "Opal-Setup.exe" } | Select-Object -First 1
if (-not $exeAsset) {
    throw "Opal-Setup.exe not found in latest release ($($rel.tag_name)). Visit https://github.com/$repo/releases"
}

$tmpDir = Join-Path $env:TEMP "OpalVerifiedInstall"
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null
$installerPath = Join-Path $tmpDir "Opal-Setup.exe"

Write-Host "  [2/4] Downloading Opal-Setup.exe ($($rel.tag_name))..." -ForegroundColor Gray
Invoke-WebRequest -Uri $exeAsset.browser_download_url -OutFile $installerPath -UseBasicParsing

$shaAsset = $rel.assets | Where-Object { $_.name -eq "Opal-Setup.exe.sha256" } | Select-Object -First 1
$actualHash = (Get-FileHash -Path $installerPath -Algorithm SHA256).Hash.ToLowerInvariant()

if ($shaAsset) {
    $expectedRaw = (Invoke-WebRequest -Uri $shaAsset.browser_download_url -UseBasicParsing).Content
    if ($expectedRaw -is [byte[]]) { $expectedRaw = [System.Text.Encoding]::UTF8.GetString($expectedRaw) }
    $expectedHash = ($expectedRaw.Trim() -split '\s+')[0].ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        Remove-Item $installerPath -Force -ErrorAction SilentlyContinue
        throw "SHA-256 checksum mismatch! Expected $expectedHash, got $actualHash."
    }
    Write-Host "  [3/4] SHA-256 verified: $actualHash" -ForegroundColor Green
} else {
    Write-Host "  [3/4] Package SHA-256: $actualHash" -ForegroundColor Gray
}

Unblock-File -Path $installerPath -ErrorAction SilentlyContinue
Write-Host "  [4/4] Launching Opal 30-second Setup Popup..." -ForegroundColor White
Start-Process -FilePath $installerPath
Write-Host ""
Write-Host "  Done! Pick '$0.00 Free Local Mode' or 'Instant Voice' in the Opal Setup popup." -ForegroundColor Green
Write-Host ""
