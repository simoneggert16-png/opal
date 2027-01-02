<#
.SYNOPSIS
    Opal Release & Update Push Engine — single command to bump versions across the repo,
    run all tests, build Opal-Setup-x64.exe + Opal-Windows-x64.zip + SHA256SUMS.txt,
    tag & push to GitHub (triggering multi-arch CI), publish the GitHub Release,
    optionally deploy opalbridge.ch, and update the local PC installation.
.EXAMPLE
    .\scripts\opal-release.ps1 -Bump patch -Notes "Faster Spotlight & in-app auto-updater"
.EXAMPLE
    .\scripts\opal-release.ps1 -Version 2.1.0 -DeployWebsite -UpdateLocal
.EXAMPLE
    .\scripts\opal-release.ps1 -Rollback v2.0.1
#>
[CmdletBinding()]
param(
    [string]$Version = "",
    [ValidateSet("", "patch", "minor", "major")]
    [string]$Bump = "",
    [string]$Notes = "",
    [string]$NotesFile = "",
    [switch]$PreRelease,
    [switch]$Draft,
    [switch]$SkipTests,
    [switch]$SkipBuild,
    [switch]$SkipGitPush,
    [switch]$SkipGitHubRelease,
    [switch]$DeployWebsite,
    [switch]$UpdateLocal,
    [switch]$DryRun,
    [string]$Rollback = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path

function Write-Step([string]$Msg) {
    Write-Host "[OPAL-RELEASE] $Msg" -ForegroundColor Cyan
}

function Write-Ok([string]$Msg) {
    Write-Host "[OK] $Msg" -ForegroundColor Green
}

function Write-Warn([string]$Msg) {
    Write-Host "[WARN] $Msg" -ForegroundColor Yellow
}

function Get-CurrentOpalVersion {
    $csproj = Join-Path $RepoRoot "opal-hud\Opal.csproj"
    $raw = Get-Content -Path $csproj -Raw -Encoding UTF8
    if ($raw -match '<Version>(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)</Version>') {
        return $Matches[1]
    }
    throw "Could not read <Version> from opal-hud\Opal.csproj"
}

function Resolve-TargetVersion([string]$cur, [string]$explicit, [string]$bumpKind) {
    if (-not [string]::IsNullOrWhiteSpace($explicit)) {
        $clean = $explicit.Trim().TrimStart('v', 'V')
        if ($clean -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
            throw "Invalid semantic version '$explicit'. Expected X.Y.Z or X.Y.Z-beta.1"
        }
        return $clean
    }
    if (-not [string]::IsNullOrWhiteSpace($bumpKind)) {
        $core = ($cur -split '-')[0]
        $parts = $core.Split('.')
        $mj = [int]$parts[0]; $mn = [int]$parts[1]; $pt = [int]$parts[2]
        switch ($bumpKind) {
            "major" { return "$($mj + 1).0.0" }
            "minor" { return "$mj.$($mn + 1).0" }
            "patch" { return "$mj.$mn.$($pt + 1)" }
        }
    }
    return $cur
}

function Get-AutoChangelog {
    Set-Location $RepoRoot
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $lastTag = (& git describe --tags --abbrev=0 2>$null)
        $hasTag = ($LASTEXITCODE -eq 0 -and -not [string]::IsNullOrWhiteSpace($lastTag))
        $commits = if ($hasTag) {
            & git log "$lastTag..HEAD" --pretty=format:"- %s (%h)" --no-merges 2>$null
        } else {
            & git log -n 10 --pretty=format:"- %s (%h)" --no-merges 2>$null
        }
    } finally {
        $ErrorActionPreference = $prevEap
    }
    if (-not $commits) {
        return "- Maintenance release and stability improvements."
    }
    return ($commits -join "`n")
}

function Set-FileUtf8([string]$Path, [string]$Content) {
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Update-RepoVersions([string]$ver) {
    $coreVer = ($ver -split '-')[0]
    $ver4 = "$coreVer.0"

    $targets = @(
        @{
            Path = Join-Path $RepoRoot "opal-hud\Opal.csproj"
            Replacements = @(
                @{ Pattern = '<Version>[^<]+</Version>'; Value = "<Version>$ver</Version>" },
                @{ Pattern = '<AssemblyVersion>[^<]+</AssemblyVersion>'; Value = "<AssemblyVersion>$ver4</AssemblyVersion>" },
                @{ Pattern = '<FileVersion>[^<]+</FileVersion>'; Value = "<FileVersion>$ver4</FileVersion>" }
            )
        },
        @{
            Path = Join-Path $RepoRoot "opal-hud\app.manifest"
            Replacements = @(
                @{ Pattern = '<assemblyIdentity version="[^"]+"'; Value = "<assemblyIdentity version=`"$ver4`"" }
            )
        },
        @{
            Path = Join-Path $RepoRoot "installer\OpalSetup.csproj"
            Replacements = @(
                @{ Pattern = '<Version>[^<]+</Version>'; Value = "<Version>$ver</Version>" },
                @{ Pattern = '<AssemblyVersion>[^<]+</AssemblyVersion>'; Value = "<AssemblyVersion>$ver4</AssemblyVersion>" },
                @{ Pattern = '<FileVersion>[^<]+</FileVersion>'; Value = "<FileVersion>$ver4</FileVersion>" }
            )
        },
        @{
            Path = Join-Path $RepoRoot "tools\OpalReleaseStudio\OpalReleaseStudio.csproj"
            Replacements = @(
                @{ Pattern = '<Version>[^<]+</Version>'; Value = "<Version>$ver</Version>" },
                @{ Pattern = '<AssemblyVersion>[^<]+</AssemblyVersion>'; Value = "<AssemblyVersion>$ver4</AssemblyVersion>" },
                @{ Pattern = '<FileVersion>[^<]+</FileVersion>'; Value = "<FileVersion>$ver4</FileVersion>" }
            )
        },
        @{
            Path = Join-Path $RepoRoot "store\pack-msix.ps1"
            Replacements = @(
                @{ Pattern = '\[string\]\$Version = "[^"]+"'; Value = "[string]`$Version = `"$coreVer`"" }
            )
        },
        @{
            Path = Join-Path $RepoRoot "website-src\public\install.ps1"
            Replacements = @(
                @{ Pattern = 'Opal-Windows-Installer/[0-9]+\.[0-9]+\.[0-9]+[^\s"'']*'; Value = "Opal-Windows-Installer/$ver" }
            )
        },
        @{
            Path = Join-Path $RepoRoot "website\install.ps1"
            Replacements = @(
                @{ Pattern = 'Opal-Windows-Installer/[0-9]+\.[0-9]+\.[0-9]+[^\s"'']*'; Value = "Opal-Windows-Installer/$ver" }
            )
        },
        @{
            Path = Join-Path $RepoRoot "website-src\index.html"
            Replacements = @(
                @{ Pattern = '"softwareVersion":\s*"[^"]+"'; Value = "`"softwareVersion`": `"$ver`"" }
            )
        },
        @{
            Path = Join-Path $RepoRoot "website\index.html"
            Replacements = @(
                @{ Pattern = '"softwareVersion":\s*"[^"]+"'; Value = "`"softwareVersion`": `"$ver`"" }
            )
        }
    )

    foreach ($t in $targets) {
        if (-not (Test-Path $t.Path)) { continue }
        $raw = Get-Content -Path $t.Path -Raw -Encoding UTF8
        $updated = $raw
        foreach ($r in $t.Replacements) {
            $updated = [regex]::Replace($updated, $r.Pattern, $r.Value)
        }
        if ($updated -ne $raw) {
            if ($DryRun) {
                Write-Step "[DryRun] Would bump version to $ver in $($t.Path)"
            } else {
                Set-FileUtf8 -Path $t.Path -Content $updated
                Write-Ok "Bumped version -> $ver in $(Split-Path $t.Path -Leaf)"
            }
        }
    }
}

# === ROLLBACK / YANK MODE ===
if (-not [string]::IsNullOrWhiteSpace($Rollback)) {
    $tag = "v" + $Rollback.Trim().TrimStart('v', 'V')
    Write-Step "Rolling back / yanking GitHub release $tag ..."
    if ($DryRun) {
        Write-Step "[DryRun] Would run: gh release delete $tag --yes --cleanup-tag"
        exit 0
    }
    & gh release delete $tag --yes --cleanup-tag
    if ($LASTEXITCODE -ne 0) { throw "Failed to delete release $tag" }
    Write-Ok "Deleted GitHub release & remote tag $tag."
    exit 0
}

Set-Location $RepoRoot
$curVer = Get-CurrentOpalVersion
$targetVer = Resolve-TargetVersion -cur $curVer -explicit $Version -bumpKind $Bump
$tagName = "v$targetVer"
if ($targetVer -match '-') { $PreRelease = $true }

Write-Step "=== OPAL RELEASE ENGINE ==="
Write-Step "Current version : v$curVer"
Write-Step "Target version  : $tagName (PreRelease=$PreRelease, Draft=$Draft, DryRun=$DryRun)"

# 1. Resolve Release Notes
if (-not [string]::IsNullOrWhiteSpace($NotesFile) -and (Test-Path $NotesFile)) {
    $Notes = Get-Content -Path $NotesFile -Raw -Encoding UTF8
}
if ([string]::IsNullOrWhiteSpace($Notes)) {
    $Notes = Get-AutoChangelog
}

# 2. Bump versions across all repo files
Write-Step "Step 1/6: Synchronizing version $targetVer across repo manifests..."
Update-RepoVersions -ver $targetVer

# 3. Run full test suites
if (-not $SkipTests) {
    Write-Step "Step 2/6: Running Rust & C# xUnit test suites..."
    if (-not $DryRun) {
        Push-Location (Join-Path $RepoRoot "deskdive-core")
        try {
            & cargo test --lib --tests
            if ($LASTEXITCODE -ne 0) { throw "Rust tests failed!" }
        } finally { Pop-Location }

        & dotnet test (Join-Path $RepoRoot "opal-hud.Tests\Opal.Tests.csproj") -c Release --nologo
        if ($LASTEXITCODE -ne 0) { throw "C# xUnit tests failed!" }
        Write-Ok "All Rust & C# tests passed."
    } else {
        Write-Step "[DryRun] Skipping actual test execution."
    }
} else {
    Write-Warn "Step 2/6 skipped (-SkipTests)."
}

# 4. Build x64 release binaries, self-contained Opal-Setup-x64.exe, portable zip & SHA256SUMS.txt
$distDir = Join-Path $RepoRoot "release-out\$tagName"
$payloadZip = Join-Path $RepoRoot "installer\payload.zip"
$uploadedAssets = @()

if (-not $SkipBuild) {
    Write-Step "Step 3/6: Building deskdive.exe, Opal.exe, Opal-Setup-x64.exe & SHA-256 checksums..."
    if (-not $DryRun) {
        if (Test-Path $distDir) { Remove-Item $distDir -Recurse -Force }
        New-Item -ItemType Directory -Force -Path $distDir | Out-Null

        # 4a. Rust release binary
        Push-Location (Join-Path $RepoRoot "deskdive-core")
        try {
            & cargo build --release --locked --bin deskdive
            if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed!" }
        } finally { Pop-Location }

        # 4b. Publish Opal.exe (win-x64 single-file R2R)
        $stageHud = Join-Path $distDir "_stage_hud"
        & dotnet publish (Join-Path $RepoRoot "opal-hud\Opal.csproj") `
            -c Release -r win-x64 --self-contained true `
            -p:PublishSingleFile=true -p:PublishReadyToRun=true `
            -p:IncludeNativeLibrariesForSelfExtract=true `
            -p:DebugType=none -p:DebugSymbols=false `
            -o $stageHud --nologo
        if ($LASTEXITCODE -ne 0) { throw "dotnet publish Opal.csproj failed!" }

        # 4c. Pack installer\payload.zip (Opal/ + DeskDive/) and flat portable zip (Opal.exe + deskdive.exe side-by-side)
        $stagePack = Join-Path $distDir "_stage_pack"
        $stagePortable = Join-Path $distDir "_stage_portable"
        New-Item -ItemType Directory -Force -Path (Join-Path $stagePack "Opal"), (Join-Path $stagePack "DeskDive"), $stagePortable | Out-Null

        Copy-Item -Path (Join-Path $stageHud "*") -Destination (Join-Path $stagePack "Opal") -Recurse -Force
        Copy-Item -LiteralPath (Join-Path $RepoRoot "opal-hud\local_stt_worker.py") -Destination (Join-Path $stagePack "Opal\local_stt_worker.py") -Force
        Copy-Item -LiteralPath (Join-Path $RepoRoot "deskdive-core\target\release\deskdive.exe") -Destination (Join-Path $stagePack "DeskDive\deskdive.exe") -Force

        Copy-Item -Path (Join-Path $stageHud "*") -Destination $stagePortable -Recurse -Force
        Copy-Item -LiteralPath (Join-Path $RepoRoot "opal-hud\local_stt_worker.py") -Destination (Join-Path $stagePortable "local_stt_worker.py") -Force
        Copy-Item -LiteralPath (Join-Path $RepoRoot "deskdive-core\target\release\deskdive.exe") -Destination (Join-Path $stagePortable "deskdive.exe") -Force

        $portableZip = Join-Path $distDir "Opal-Windows-x64.zip"
        if (Test-Path -LiteralPath $payloadZip) { Remove-Item -LiteralPath $payloadZip -Force }
        if (Test-Path -LiteralPath $portableZip) { Remove-Item -LiteralPath $portableZip -Force }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [System.IO.Compression.ZipFile]::CreateFromDirectory($stagePack, $payloadZip, [System.IO.Compression.CompressionLevel]::Optimal, $false)
        [System.IO.Compression.ZipFile]::CreateFromDirectory($stagePortable, $portableZip, [System.IO.Compression.CompressionLevel]::Optimal, $false)

        # 4d. Publish self-contained Opal-Setup-x64.exe (and Opal-Setup.exe alias)
        $stageSetup = Join-Path $distDir "_stage_setup"
        try {
            & dotnet publish (Join-Path $RepoRoot "installer\OpalSetup.csproj") `
                -c Release -r win-x64 --self-contained true `
                -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true `
                -p:DebugType=none -p:DebugSymbols=false `
                -o $stageSetup --nologo
            if ($LASTEXITCODE -ne 0) { throw "dotnet publish OpalSetup.csproj failed!" }
        } finally {
            if (Test-Path -LiteralPath $payloadZip) { Remove-Item -LiteralPath $payloadZip -Force }
        }

        $builtSetup = Join-Path $stageSetup "Opal-Setup.exe"
        $setupArchExe = Join-Path $distDir "Opal-Setup-x64.exe"
        $setupCompatExe = Join-Path $distDir "Opal-Setup.exe"
        Copy-Item -LiteralPath $builtSetup -Destination $setupArchExe -Force
        Copy-Item -LiteralPath $builtSetup -Destination $setupCompatExe -Force

        # Clean staging subdirs
        Remove-Item $stageHud, $stagePack, $stagePortable, $stageSetup -Recurse -Force -ErrorAction SilentlyContinue

        # 4e. Compute SHA256SUMS.txt + per-file .sha256
        $assetFiles = @($setupArchExe, $setupCompatExe, $portableZip)
        $sumLines = New-Object System.Collections.Generic.List[string]
        foreach ($f in $assetFiles) {
            $h = (Get-FileHash -Path $f -Algorithm SHA256).Hash.ToLowerInvariant()
            $leaf = Split-Path $f -Leaf
            $line = "$h  $leaf"
            $sumLines.Add($line)
            $perSha = "$f.sha256"
            Set-FileUtf8 -Path $perSha -Content "$line`n"
            $uploadedAssets += $f
            $uploadedAssets += $perSha
        }
        $sumsPath = Join-Path $distDir "SHA256SUMS.txt"
        Set-FileUtf8 -Path $sumsPath -Content (($sumLines -join "`n") + "`n")
        $uploadedAssets += $sumsPath

        Write-Ok "Built & hashed release artifacts in $distDir"
        foreach ($line in $sumLines) { Write-Host "  $line" -ForegroundColor DarkGray }
    } else {
        Write-Step "[DryRun] Would build deskdive.exe, Opal.exe, Opal-Setup-x64.exe, Opal-Windows-x64.zip & SHA256SUMS.txt"
    }
} else {
    Write-Warn "Step 3/6 skipped (-SkipBuild)."
}

# 5. Git commit, annotated tag & push (triggers GitHub Multi-Arch CI for ARM64 & x86 too!)
if (-not $SkipGitPush) {
    Write-Step "Step 4/6: Committing version bump, tagging $tagName & pushing to origin/main..."
    if (-not $DryRun) {
        $versionFiles = @(
            "opal-hud\Opal.csproj",
            "opal-hud\app.manifest",
            "installer\OpalSetup.csproj",
            "tools\OpalReleaseStudio\OpalReleaseStudio.csproj",
            "store\pack-msix.ps1",
            "website-src\public\install.ps1",
            "website\install.ps1",
            "website-src\index.html",
            "website\index.html"
        ) | Where-Object { Test-Path -LiteralPath (Join-Path $RepoRoot $_) }

        if ($versionFiles.Count -gt 0) {
            & git add -- @versionFiles
            if ($LASTEXITCODE -ne 0) { throw "git add version files failed!" }
            $prevEap = $ErrorActionPreference
            $ErrorActionPreference = "Continue"
            try {
                & git diff --cached --quiet
                $hasStagedChanges = ($LASTEXITCODE -ne 0)
            } finally {
                $ErrorActionPreference = $prevEap
            }
            if ($hasStagedChanges) {
                & git commit -m "Release $tagName"
                if ($LASTEXITCODE -ne 0) { throw "git commit for $tagName failed!" }
            } else {
                Write-Step "Version manifests already match $tagName (no version-bump commit needed)."
            }
        }

        $existingTag = (& git tag -l $tagName)
        if ($existingTag) {
            Write-Warn "Local tag $tagName already exists; moving tag to HEAD."
            & git tag -d $tagName | Out-Null
        }
        & git tag -a $tagName -m "Opal $tagName"
        if ($LASTEXITCODE -ne 0) { throw "git tag -a $tagName failed!" }
        & git push origin main
        if ($LASTEXITCODE -ne 0) { throw "git push origin main failed!" }
        & git push origin $tagName --force
        if ($LASTEXITCODE -ne 0) { throw "git push origin $tagName failed!" }
        Write-Ok "Pushed main + tag $tagName (Multi-Arch GitHub Actions CI triggered!)."
    } else {
        Write-Step "[DryRun] Would commit, tag $tagName, and push to origin."
    }
} else {
    Write-Warn "Step 4/6 skipped (-SkipGitPush)."
}

# 6. Publish GitHub Release immediately (or skip so multi-arch CI publishes x64 + ARM64 + x86 atomically)
if (-not $SkipGitHubRelease) {
    Write-Step "Step 5/6: Publishing GitHub Release $tagName via gh CLI..."
    if (-not $DryRun) {
        $ghCmd = Get-Command gh -ErrorAction SilentlyContinue
        if (-not $ghCmd) { throw "GitHub CLI (gh) is not installed!" }

        if ($uploadedAssets.Count -eq 0) {
            Write-Warn "No build artifacts were staged for upload (-SkipBuild). Release will wait for multi-arch CI assets."
        }

        $notesTemp = Join-Path ([System.IO.Path]::GetTempPath()) ("opal_notes_" + [Guid]::NewGuid().ToString("N") + ".md")
        try {
            $verifyLine = 'All binaries are verified with SHA-256 (`SHA256SUMS.txt` & per-file `.sha256`). Installed Opal apps update automatically via **Opal Updates** or `irm https://opalbridge.ch/install.ps1 | iex`.'
            $body = "## Opal $tagName`n`n$Notes`n`n### Verification`n$verifyLine`n"
            Set-FileUtf8 -Path $notesTemp -Content $body

            $prevEap = $ErrorActionPreference
            $ErrorActionPreference = "Continue"
            try {
                & gh release view $tagName 2>$null | Out-Null
                $exists = ($LASTEXITCODE -eq 0)
            } finally {
                $ErrorActionPreference = $prevEap
            }

            if ($exists) {
                Write-Step "Release $tagName exists — updating notes & clobber-uploading assets..."
                $editArgs = @("release", "edit", $tagName, "--title", "Opal $tagName", "--notes-file", $notesTemp)
                if ($Draft) {
                    $editArgs += "--draft"
                } elseif ($PreRelease) {
                    $editArgs += @("--draft=false", "--prerelease", "--latest=false")
                } else {
                    $editArgs += @("--draft=false", "--prerelease=false", "--latest")
                }
                & gh @editArgs
                if ($LASTEXITCODE -ne 0) { throw "gh release edit failed!" }
                if ($uploadedAssets.Count -gt 0) {
                    & gh release upload $tagName @uploadedAssets --clobber
                    if ($LASTEXITCODE -ne 0) { throw "gh release upload failed!" }
                }
            } else {
                $ghArgs = @("release", "create", $tagName, "--title", "Opal $tagName", "--notes-file", $notesTemp)
                if ($Draft) {
                    $ghArgs += "--draft"
                } elseif ($PreRelease) {
                    $ghArgs += @("--prerelease", "--latest=false")
                } else {
                    $ghArgs += "--latest"
                }
                foreach ($a in $uploadedAssets) { $ghArgs += $a }
                & gh @ghArgs
                if ($LASTEXITCODE -ne 0) { throw "gh release create failed!" }
            }

            if (-not $Draft -and -not $SkipGitPush -and $uploadedAssets.Count -gt 0) {
                Write-Warn "Published x64 assets now; ARM64 & x86 binaries + unified SHA256SUMS.txt will replace them once Multi-Arch CI completes (use -SkipGitHubRelease or -Draft to avoid the multi-arch window)."
            }
            Write-Ok "GitHub Release $tagName is LIVE: https://github.com/simoneggert16-png/opal/releases/tag/$tagName"
        } finally {
            if (Test-Path -LiteralPath $notesTemp) { Remove-Item -LiteralPath $notesTemp -Force -ErrorAction SilentlyContinue }
        }
    } else {
        Write-Step "[DryRun] Would create/update GitHub Release $tagName with $($uploadedAssets.Count) assets."
    }
} else {
    Write-Warn "Step 5/6 skipped (-SkipGitHubRelease). Multi-Arch CI (.github/workflows/release-multiarch.yml) will publish x64, ARM64, x86 & unified SHA256SUMS.txt atomically at https://github.com/simoneggert16-png/opal/actions."
}

# 7. Optional Website Deploy + Local PC Update
Write-Step "Step 6/6: Post-release hooks..."
if ($DeployWebsite) {
    Write-Step "Building & deploying opalbridge.ch via Vercel CLI..."
    if (-not $DryRun) {
        Push-Location (Join-Path $RepoRoot "website-src")
        try {
            & npm run build
            if ($LASTEXITCODE -ne 0) { throw "npm run build failed!" }
        } finally { Pop-Location }

        $webDir = Join-Path $RepoRoot "website"
        $distDirWeb = Join-Path $RepoRoot "website-src\dist"
        $distAssets = Join-Path $distDirWeb "assets"
        $webAssets = Join-Path $webDir "assets"
        if ((Test-Path -LiteralPath $distAssets) -and (Test-Path -LiteralPath $webAssets)) {
            Remove-Item -LiteralPath $webAssets -Recurse -Force
        }
        Copy-Item -Path (Join-Path $distDirWeb "*") -Destination $webDir -Recurse -Force

        Push-Location $webDir
        try {
            & vercel deploy --prod --yes
            if ($LASTEXITCODE -ne 0) { throw "vercel deploy failed!" }
            if (Test-Path ".env.local") { Remove-Item ".env.local" -Force }
        } finally { Pop-Location }
        Write-Ok "opalbridge.ch deployed live!"
    } else {
        Write-Step "[DryRun] Would rebuild website-src, prune stale website/assets, and deploy website to Vercel."
    }
}

if ($UpdateLocal) {
    Write-Step "Updating local PC installation (%LOCALAPPDATA%\Opal)..."
    if (-not $DryRun) {
        $opalDir = Join-Path $env:LOCALAPPDATA "Opal"
        $ddBin = Join-Path $env:LOCALAPPDATA "DeskDive\bin"
        $ddExeDest = Join-Path $ddBin "deskdive.exe"
        $staleShadow = Join-Path $opalDir "deskdive.exe"
        Get-Process -Name "Opal" -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        Get-CimInstance Win32_Process -Filter "Name='deskdive.exe'" -ErrorAction SilentlyContinue | ForEach-Object {
            if ($_.ExecutablePath -and $_.ExecutablePath.StartsWith($opalDir, [System.StringComparison]::OrdinalIgnoreCase)) {
                Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue
            }
        }
        Start-Sleep -Milliseconds 500
        New-Item -ItemType Directory -Force -Path $opalDir | Out-Null
        $setupExe = Join-Path $distDir "Opal-Setup-x64.exe"
        if (Test-Path -LiteralPath $setupExe) {
            $proc = Start-Process -FilePath $setupExe -ArgumentList @("--silent", "--relaunch") -Wait -PassThru
            if ($proc.ExitCode -ne 0) { throw "Local installer exited with code $($proc.ExitCode)." }
            Write-Ok "Local Opal updated & relaunched!"
        } else {
            # Update canonical %LOCALAPPDATA%\DeskDive\bin\deskdive.exe (never create a stale shadow copy in %LOCALAPPDATA%\Opal\)
            $srcDd = Join-Path $RepoRoot "deskdive-core\target\release\deskdive.exe"
            if (Test-Path -LiteralPath $srcDd) {
                New-Item -ItemType Directory -Force -Path $ddBin | Out-Null
                $lockedDd = @(Get-CimInstance Win32_Process -Filter "Name='deskdive.exe'" -ErrorAction SilentlyContinue |
                    Where-Object { $_.ExecutablePath -and $_.ExecutablePath.Equals($ddExeDest, [System.StringComparison]::OrdinalIgnoreCase) })
                if ($lockedDd.Count -gt 0) {
                    $pids = ($lockedDd | ForEach-Object { $_.ProcessId }) -join ', '
                    Write-Warn "Skipped copying deskdive.exe to $ddExeDest because running DeskDive process (PID $pids) holds it open. No shadow copy was written to $opalDir."
                } else {
                    try {
                        Copy-Item -LiteralPath $srcDd -Destination $ddExeDest -Force
                        Write-Ok "Updated $ddExeDest"
                        if (Test-Path -LiteralPath $staleShadow) {
                            Remove-Item -LiteralPath $staleShadow -Force -ErrorAction SilentlyContinue
                        }
                    } catch {
                        Write-Warn "Could not overwrite $ddExeDest ($($_.Exception.Message)). Skipped without writing a shadow copy to $opalDir."
                    }
                }
            }
            Copy-Item -LiteralPath (Join-Path $RepoRoot "opal-hud\local_stt_worker.py") -Destination (Join-Path $opalDir "local_stt_worker.py") -Force
            $localOpalExe = Join-Path $opalDir "Opal.exe"
            if (Test-Path -LiteralPath $localOpalExe) {
                Start-Process explorer.exe -ArgumentList "`"$localOpalExe`""
                Write-Ok "Local Opal updated & relaunched!"
            } else {
                Write-Warn "Opal.exe not found at $localOpalExe; skipped relaunch."
            }
        }
    } else {
        Write-Step "[DryRun] Would update local %LOCALAPPDATA%\Opal and %LOCALAPPDATA%\DeskDive\bin\deskdive.exe (if unlocked)."
    }
}

Write-Ok "=== RELEASE $tagName COMPLETE ==="
