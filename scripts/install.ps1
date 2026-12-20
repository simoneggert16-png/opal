<#
.SYNOPSIS
  Builds and installs DeskDive Rust Core (upstream by @lymvista + Opal extensions)
  and Opal .NET 10 Dark Liquid Glass Dynamic Island on Windows 11.
#>
$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot

Write-Host "==> [1/3] Building DeskDive native Rust core (release)..." -ForegroundColor Cyan
Push-Location (Join-Path $repoRoot "deskdive-core")
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    $ddDest = Join-Path $env:LOCALAPPDATA "DeskDive\bin"
    New-Item -ItemType Directory -Path $ddDest -Force | Out-Null
    Copy-Item "target\release\deskdive.exe" (Join-Path $ddDest "deskdive.exe") -Force
    Write-Host "    Installed: $ddDest\deskdive.exe" -ForegroundColor Green
}
finally {
    Pop-Location
}

Write-Host "==> [2/3] Publishing Opal .NET 10 Liquid Glass HUD (win-x64 self-contained)..." -ForegroundColor Cyan
Push-Location (Join-Path $repoRoot "opal-hud")
try {
    Get-Process Opal -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    $opalDest = Join-Path $env:LOCALAPPDATA "Opal"
    New-Item -ItemType Directory -Path $opalDest -Force | Out-Null
    dotnet publish -c Release -r win-x64 --self-contained true -o $opalDest
    if ($LASTEXITCODE -ne 0) { throw "dotnet publish failed" }
    Write-Host "    Installed: $opalDest\Opal.exe" -ForegroundColor Green
}
finally {
    Pop-Location
}

Write-Host "==> [3/3] Running DeskDive hardware & DPI diagnostics..." -ForegroundColor Cyan
& (Join-Path $env:LOCALAPPDATA "DeskDive\bin\deskdive.exe") doctor

Write-Host "`nStarting Opal Dynamic Island..." -ForegroundColor Cyan
Start-Process (Join-Path $env:LOCALAPPDATA "Opal\Opal.exe")
Write-Host "Done. Press Rear Mouse Button (XBUTTON1) or Ctrl+Alt+Space to talk, or run 'deskdive mcp' for $0 coding-agent computer use." -ForegroundColor Green
