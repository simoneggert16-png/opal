<#
.SYNOPSIS
  Opens Opal's isolated Virtual Browser profile so you can sign into web services interactively.
  Close the browser window when done — from then on Opal/Antigravity can reuse the authenticated
  profile in background Virtual Screen mode without stealing your screen or mouse.
#>
param(
    [string]$Url = "https://opalbridge.ch/"
)

$ErrorActionPreference = "Stop"

if ($Url -notmatch '^https?://[^\s"''`]+$') {
    throw "Invalid URL '$Url'. Only http:// and https:// URLs are allowed."
}

$Daemon = Join-Path $PSScriptRoot "opal_vscreen_daemon.py"
if (-not (Test-Path -LiteralPath $Daemon)) {
    throw "Virtual Screen daemon script not found at '$Daemon'."
}

function Resolve-RealPython {
    $pyLauncher = Get-Command py -All -ErrorAction SilentlyContinue |
        Where-Object { $_.Source -and ($_.Source -notlike '*\WindowsApps\*') } |
        Select-Object -First 1
    if ($pyLauncher) {
        & $pyLauncher.Source -3 --version *> $null
        if ($LASTEXITCODE -eq 0) {
            return @{ Exe = $pyLauncher.Source; Prefix = @("-3") }
        }
    }

    foreach ($name in @("python", "python3")) {
        $candidates = Get-Command $name -All -ErrorAction SilentlyContinue |
            Where-Object { $_.Source -and ($_.Source -notlike '*\WindowsApps\*') }
        foreach ($cand in $candidates) {
            & $cand.Source --version *> $null
            if ($LASTEXITCODE -eq 0) {
                return @{ Exe = $cand.Source; Prefix = @() }
            }
        }
    }

    throw "No real Python 3 interpreter found (skipped WindowsApps Store stubs). Install Python 3 and retry."
}

$py = Resolve-RealPython
$argList = @()
$argList += $py.Prefix
$argList += @("`"$Daemon`"", "login", "--url", $Url)

Start-Process -FilePath $py.Exe -ArgumentList $argList -WindowStyle Hidden
Write-Host "Opal Virtual Browser login window opened at $Url. Close the window once signed in." -ForegroundColor Green
