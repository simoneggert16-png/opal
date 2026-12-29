<#
.SYNOPSIS
  Builds and installs DeskDive Rust Core (upstream by @lymvista + Opal extensions)
  and Opal .NET 10 Dark Liquid Glass Dynamic Island on Windows 11.
#>
$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot

$rawArch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
$rid = switch -Regex ($rawArch) {
    'ARM64'        { 'win-arm64' }
    '^(x86|IA32)$' { 'win-x86' }
    default        { 'win-x64' }
}

function Stop-ProcessesMatchingPath {
    param(
        [Parameter(Mandatory = $true)][string]$ImageName,
        [Parameter(Mandatory = $true)][string[]]$TargetPaths
    )
    $normalized = @($TargetPaths | ForEach-Object { [System.IO.Path]::GetFullPath($_).ToLowerInvariant() })
    $procs = Get-CimInstance Win32_Process -Filter "Name = '$ImageName'" -ErrorAction SilentlyContinue
    foreach ($p in $procs) {
        if ([string]::IsNullOrWhiteSpace($p.ExecutablePath)) { continue }
        $exeFull = [System.IO.Path]::GetFullPath($p.ExecutablePath).ToLowerInvariant()
        if ($normalized -contains $exeFull) {
            Stop-Process -Id $p.ProcessId -Force -ErrorAction SilentlyContinue
        }
    }
}

$ddDest = Join-Path $env:LOCALAPPDATA "DeskDive\bin"
$ddExe = Join-Path $ddDest "deskdive.exe"
$opalDest = Join-Path $env:LOCALAPPDATA "Opal"
$opalExe = Join-Path $opalDest "Opal.exe"
$opalShadowDd = Join-Path $opalDest "deskdive.exe"

Write-Host "==> [1/3] Building DeskDive native Rust core (release, --locked)..." -ForegroundColor Cyan
Push-Location (Join-Path $repoRoot "deskdive-core")
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
    New-Item -ItemType Directory -Path $ddDest -Force | Out-Null

    # Stop ONLY deskdive processes running from the target install or shadow paths (never unrelated MCP servers)
    Stop-ProcessesMatchingPath -ImageName "deskdive.exe" -TargetPaths @($ddExe, $opalShadowDd)
    Start-Sleep -Milliseconds 200

    try {
        Copy-Item -LiteralPath "target\release\deskdive.exe" -Destination $ddExe -Force
    }
    catch [System.IO.IOException] {
        $backup = "$ddExe.old.$([DateTimeOffset]::UtcNow.ToUnixTimeSeconds())"
        if (Test-Path -LiteralPath $ddExe) {
            Move-Item -LiteralPath $ddExe -Destination $backup -Force
        }
        Copy-Item -LiteralPath "target\release\deskdive.exe" -Destination $ddExe -Force
    }

    # Remove any stale %LOCALAPPDATA%\Opal\deskdive.exe so it never shadows %LOCALAPPDATA%\DeskDive\bin\deskdive.exe
    if (Test-Path -LiteralPath $opalShadowDd) {
        try {
            Remove-Item -LiteralPath $opalShadowDd -Force
        }
        catch [System.IO.IOException] {
            $shadowBackup = "$opalShadowDd.old.$([DateTimeOffset]::UtcNow.ToUnixTimeSeconds())"
            Move-Item -LiteralPath $opalShadowDd -Destination $shadowBackup -Force
        }
    }

    Write-Host "    Installed: $ddExe" -ForegroundColor Green
}
finally {
    Pop-Location
}

Write-Host "==> [2/3] Publishing Opal .NET 10 Liquid Glass HUD ($rid self-contained)..." -ForegroundColor Cyan
Push-Location (Join-Path $repoRoot "opal-hud")
try {
    Stop-ProcessesMatchingPath -ImageName "Opal.exe" -TargetPaths @($opalExe)
    Start-Sleep -Milliseconds 200

    New-Item -ItemType Directory -Path $opalDest -Force | Out-Null
    dotnet publish -c Release -r $rid --self-contained true -o $opalDest
    if ($LASTEXITCODE -ne 0) { throw "dotnet publish failed" }

    # Ensure publish step did not leave a stale shadow deskdive.exe inside $opalDest
    if (Test-Path -LiteralPath $opalShadowDd) {
        Remove-Item -LiteralPath $opalShadowDd -Force -ErrorAction SilentlyContinue
    }

    Write-Host "    Installed: $opalExe" -ForegroundColor Green
}
finally {
    Pop-Location
}

Write-Host "==> [3/3] Running DeskDive hardware & DPI diagnostics..." -ForegroundColor Cyan
& $ddExe doctor

Write-Host "`nStarting Opal Dynamic Island..." -ForegroundColor Cyan
Start-Process -FilePath $opalExe -WorkingDirectory $opalDest
Write-Host "Done. Press Rear Mouse Button (XBUTTON1) or Ctrl+Alt+Space to talk, or run 'deskdive mcp' for `$0 coding-agent computer use." -ForegroundColor Green
