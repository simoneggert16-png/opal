# Opal — Verified 1-Line Windows 11 Installer (https://opalbridge.ch/install.ps1)
# Usage in PowerShell:  irm https://opalbridge.ch/install.ps1 | iex
# Verifies cryptographic SHA-256 (fail-closed) against official GitHub Release assets,
# clears Mark-of-the-Web only after hash verification, installs Opal (.NET 10 Liquid Glass HUD)
# + DeskDive (@lymvista Rust core), and opens the 30-second Opal Setup popup.

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

Write-Host ""
Write-Host "  Opal for Windows 11 — Native Dynamic Island & Computer-Use Assistant" -ForegroundColor White
Write-Host "  https://opalbridge.ch  |  MIT / Apache-2.0  |  Core: DeskDive (@lymvista)" -ForegroundColor DarkGray
Write-Host ""

$repo = "simoneggert16-png/opal"
$userAgent = "Opal-Windows-Installer/2.0.0"
$allowedDownloadPrefix = '^https://github\.com/simoneggert16-png/opal/releases/download/'
$apiUrl = "https://api.github.com/repos/$repo/releases/latest"

function Assert-TrustedReleaseUrl {
    param(
        [Parameter(Mandatory = $true)][string]$Url,
        [Parameter(Mandatory = $true)][string]$Label
    )
    if ([string]::IsNullOrWhiteSpace($Url) -or ($Url -notmatch $allowedDownloadPrefix)) {
        throw "Refusing untrusted $Label download URL: $Url"
    }
}

function Assert-NotReparsePoint {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (Test-Path -LiteralPath $Path) {
        $item = Get-Item -LiteralPath $Path -Force
        if (($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Security error: refusing to operate on NTFS reparse point '$Path'."
        }
    }
}

function Ensure-SafeDirectory {
    param([Parameter(Mandatory = $true)][string]$Path)
    Assert-NotReparsePoint -Path $Path
    if (-not (Test-Path -LiteralPath $Path)) {
        New-Item -ItemType Directory -Path $Path -Force | Out-Null
    }
    Assert-NotReparsePoint -Path $Path
}

function Get-TextFromWebResponse {
    param($Response)
    $raw = $Response.Content
    if ($raw -is [byte[]]) {
        return [System.Text.Encoding]::UTF8.GetString($raw)
    }
    return [string]$raw
}

function Resolve-ExpectedSha256 {
    param(
        [Parameter(Mandatory = $true)]$Release,
        [Parameter(Mandatory = $true)][string]$AssetName,
        [Parameter(Mandatory = $true)][string]$UserAgent
    )

    $perFileSha = $Release.assets | Where-Object { $_.name -eq "$AssetName.sha256" } | Select-Object -First 1
    $expectedHash = $null

    if ($perFileSha) {
        Assert-TrustedReleaseUrl -Url $perFileSha.browser_download_url -Label "$AssetName.sha256"
        $resp = Invoke-WebRequest -Uri $perFileSha.browser_download_url -Headers @{ "User-Agent" = $UserAgent } -UseBasicParsing
        $text = (Get-TextFromWebResponse -Response $resp).Trim()
        if ($text) {
            $expectedHash = ($text -split '\s+')[0].ToLowerInvariant()
        }
    }
    else {
        $sumsAsset = $Release.assets | Where-Object { $_.name -eq "SHA256SUMS.txt" } | Select-Object -First 1
        if (-not $sumsAsset) {
            throw "Release $($Release.tag_name) does not include '$AssetName.sha256' or 'SHA256SUMS.txt'. Aborting install (fail-closed)."
        }
        Assert-TrustedReleaseUrl -Url $sumsAsset.browser_download_url -Label "SHA256SUMS.txt"
        $resp = Invoke-WebRequest -Uri $sumsAsset.browser_download_url -Headers @{ "User-Agent" = $UserAgent } -UseBasicParsing
        $lines = (Get-TextFromWebResponse -Response $resp) -split "`r?`n"
        foreach ($line in $lines) {
            $trimmed = $line.Trim()
            if ($trimmed -match '^([0-9a-fA-F]{64})\s+\*?(.+)$') {
                $candidateHash = $Matches[1].ToLowerInvariant()
                $candidateName = $Matches[2].Trim() -replace '^\./', ''
                if ($candidateName -eq $AssetName) {
                    $expectedHash = $candidateHash
                    break
                }
            }
        }
        if (-not $expectedHash) {
            throw "SHA256SUMS.txt in release $($Release.tag_name) has no checksum entry for '$AssetName'. Aborting install (fail-closed)."
        }
    }

    if ([string]::IsNullOrWhiteSpace($expectedHash) -or ($expectedHash -notmatch '^[0-9a-f]{64}$')) {
        throw "Invalid SHA-256 checksum format received for '$AssetName' ('$expectedHash'). Aborting install (fail-closed)."
    }

    return $expectedHash
}

$rawArch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
$arch = switch -Regex ($rawArch) {
    'ARM64'        { 'arm64' }
    '^(x86|IA32)$' { 'x86' }
    default        { 'x64' }
}

Write-Host "  [1/4] Fetching latest verified release metadata from GitHub ($arch)..." -ForegroundColor Gray
$rel = Invoke-RestMethod -Uri $apiUrl -Headers @{ "User-Agent" = $userAgent }

$candidateNames = switch ($arch) {
    'arm64' { @("Opal-Setup-arm64.exe", "Opal-Windows-arm64.zip", "Opal-Setup.exe") }
    'x86'   { @("Opal-Setup-x86.exe", "Opal-Windows-x86.zip") }
    default { @("Opal-Setup-x64.exe", "Opal-Setup.exe", "Opal-Windows-x64.zip") }
}

$selectedAsset = $null
foreach ($name in $candidateNames) {
    $match = $rel.assets | Where-Object { $_.name -eq $name } | Select-Object -First 1
    if ($match) {
        $selectedAsset = $match
        break
    }
}

if (-not $selectedAsset) {
    throw "No compatible Windows ($arch) release asset found in $($rel.tag_name). Visit https://github.com/$repo/releases"
}

if ($selectedAsset.name -notmatch '^[A-Za-z0-9._-]+$') {
    throw "Refusing suspicious release asset name: $($selectedAsset.name)"
}

Assert-TrustedReleaseUrl -Url $selectedAsset.browser_download_url -Label $selectedAsset.name

# Fail closed: fetch and validate expected SHA-256 BEFORE downloading/verifying payload
$expectedHash = Resolve-ExpectedSha256 -Release $rel -AssetName $selectedAsset.name -UserAgent $userAgent

if ([string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
    throw "LOCALAPPDATA environment variable is not set."
}

$opalRoot = Join-Path $env:LOCALAPPDATA "Opal"
$tmpRoot = Join-Path $opalRoot "tmp"
Ensure-SafeDirectory -Path $opalRoot
Ensure-SafeDirectory -Path $tmpRoot

$tmpDir = Join-Path $tmpRoot ("OpalInstall_" + [Guid]::NewGuid().ToString("N"))
Ensure-SafeDirectory -Path $tmpDir

try {
    $downloadPath = Join-Path $tmpDir $selectedAsset.name
    Assert-NotReparsePoint -Path $downloadPath

    Write-Host "  [2/4] Downloading $($selectedAsset.name) ($($rel.tag_name))..." -ForegroundColor Gray
    Invoke-WebRequest -Uri $selectedAsset.browser_download_url -Headers @{ "User-Agent" = $userAgent } -OutFile $downloadPath -UseBasicParsing
    Assert-NotReparsePoint -Path $downloadPath

    $actualHash = (Get-FileHash -LiteralPath $downloadPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actualHash -ne $expectedHash) {
        throw "SHA-256 checksum mismatch for $($selectedAsset.name)! Expected $expectedHash, got $actualHash."
    }
    Write-Host "  [3/4] SHA-256 verified: $actualHash" -ForegroundColor Green

    # Only clear Mark-of-the-Web AFTER cryptographic SHA-256 verification succeeds
    Unblock-File -LiteralPath $downloadPath -ErrorAction SilentlyContinue

    if ($selectedAsset.name -like '*.exe') {
        Write-Host "  [4/4] Launching Opal 30-second Setup Popup..." -ForegroundColor White
        $proc = Start-Process -FilePath $downloadPath -Wait -PassThru
        if ($proc.ExitCode -ne 0) {
            throw "Installer exited with code $($proc.ExitCode)."
        }
    }
    elseif ($selectedAsset.name -like '*.zip') {
        Write-Host "  [4/4] Extracting verified portable archive ($arch)..." -ForegroundColor White
        $ddRoot = Join-Path $env:LOCALAPPDATA "DeskDive"
        $ddBin = Join-Path $ddRoot "bin"
        Ensure-SafeDirectory -Path $ddRoot
        Ensure-SafeDirectory -Path $ddBin

        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $opalFullRoot = [System.IO.Path]::GetFullPath($opalRoot)
        if (-not $opalFullRoot.EndsWith([System.IO.Path]::DirectorySeparatorChar)) {
            $opalFullRoot += [System.IO.Path]::DirectorySeparatorChar
        }

        $zip = [System.IO.Compression.ZipFile]::OpenRead($downloadPath)
        try {
            foreach ($entry in $zip.Entries) {
                $norm = $entry.FullName.Replace('\', '/').TrimStart('/')
                if ([string]::IsNullOrEmpty($norm) -or $norm.EndsWith('/')) { continue }

                if ($norm -ieq 'deskdive.exe') {
                    $dest = [System.IO.Path]::GetFullPath((Join-Path $ddBin "deskdive.exe"))
                    Assert-NotReparsePoint -Path $dest
                    [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $dest, $true)
                    continue
                }

                $dest = [System.IO.Path]::GetFullPath([System.IO.Path]::Combine($opalFullRoot, ($norm -replace '/', '\')))
                if (-not $dest.StartsWith($opalFullRoot, [System.StringComparison]::OrdinalIgnoreCase)) {
                    throw "Zip-Slip attempt blocked for entry '$($entry.FullName)'."
                }
                $parent = [System.IO.Path]::GetDirectoryName($dest)
                Ensure-SafeDirectory -Path $parent
                Assert-NotReparsePoint -Path $dest
                [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $dest, $true)
            }
        }
        finally {
            $zip.Dispose()
        }

        $staleShadow = Join-Path $opalRoot "deskdive.exe"
        if (Test-Path -LiteralPath $staleShadow) {
            Remove-Item -LiteralPath $staleShadow -Force -ErrorAction SilentlyContinue
        }

        $opalExe = Join-Path $opalRoot "Opal.exe"
        if (-not (Test-Path -LiteralPath $opalExe)) {
            throw "Extracted archive did not contain Opal.exe."
        }
        Start-Process -FilePath $opalExe -ArgumentList @("--setup") -WorkingDirectory $opalRoot
    }
    else {
        throw "Unsupported release asset type: $($selectedAsset.name)"
    }
}
finally {
    if (Test-Path -LiteralPath $tmpDir) {
        Remove-Item -LiteralPath $tmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Write-Host ""
Write-Host "  Done! Pick '`$0.00 Free Local Mode' or 'Instant Voice' in the Opal Setup popup." -ForegroundColor Green
Write-Host ""
