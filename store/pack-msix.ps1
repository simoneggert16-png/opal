param(
    [string]$IdentityName = "OpalBridge.Opal",
    [string]$PublisherCn = "CN=Simon Eggert",
    [string]$PublisherDisplay = "Simon Eggert",
    [string]$Version = "2.0.0",
    [ValidateSet("x64", "arm64", "x86")]
    [string]$Arch = "x64",
    [switch]$SkipRustBuild,
    [string]$OutMsix = ""
)

$ErrorActionPreference = 'Stop'

if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "Invalid -Version '$Version'. Expected semantic 3-part numeric version matching ^\d+\.\d+\.\d+$ (e.g., 2.0.0)."
}
foreach ($part in ($Version -split '\.')) {
    if ([int]$part -gt 65535) {
        throw "Invalid -Version '$Version': MSIX version components must be <= 65535."
    }
}

$repo = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutMsix)) {
    $OutMsix = Join-Path $repo "dist\Opal-$Version.0-$Arch.msix"
}

$archMap = @{
    x64   = @{ Rid = "win-x64";   RustTarget = "x86_64-pc-windows-msvc" }
    arm64 = @{ Rid = "win-arm64"; RustTarget = "aarch64-pc-windows-msvc" }
    x86   = @{ Rid = "win-x86";   RustTarget = "i686-pc-windows-msvc" }
}
$rid = $archMap[$Arch].Rid
$rustTarget = $archMap[$Arch].RustTarget

$hostArch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
$makeappx = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Filter 'makeappx.exe' -Recurse -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -like "*\$hostArch\*" -or $_.FullName -like '*\x64\*' } |
    Sort-Object { $_.FullName -like "*\$hostArch\*" }, FullName -Descending |
    Select-Object -First 1
if (-not $makeappx) {
    throw "Windows 10/11 SDK makeappx.exe not found."
}

$stage = Join-Path $env:TEMP ("opal_msix_stage_" + [Guid]::NewGuid().ToString("N"))

function Save-Png {
    param(
        [Parameter(Mandatory = $true)][System.Drawing.Image]$Img,
        [Parameter(Mandatory = $true)][int]$Width,
        [Parameter(Mandatory = $true)][int]$Height,
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][bool]$Pad
    )
    $bmp = $null
    $g = $null
    try {
        $bmp = New-Object System.Drawing.Bitmap($Width, $Height)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        $g.Clear([System.Drawing.Color]::FromArgb(255, 11, 12, 16))
        if ($Pad) {
            $side = [Math]::Min($Width, $Height)
            $g.DrawImage($Img, [int](($Width - $side) / 2), [int](($Height - $side) / 2), $side, $side)
        }
        else {
            $g.DrawImage($Img, 0, 0, $Width, $Height)
        }
        $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png)
    }
    finally {
        if ($g) { $g.Dispose() }
        if ($bmp) { $bmp.Dispose() }
    }
}

try {
    New-Item -ItemType Directory -Force -Path (Join-Path $stage 'Assets') | Out-Null

    $r2rArg = if ($Arch -eq 'x86') { '-p:PublishReadyToRun=false' } else { '-p:PublishReadyToRun=true' }
    dotnet publish (Join-Path $repo 'opal-hud\Opal.csproj') -c Release -r $rid --self-contained true $r2rArg -o $stage
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $ddExe = Join-Path $repo "deskdive-core\target\$rustTarget\release\deskdive.exe"
    if (-not $SkipRustBuild) {
        Push-Location (Join-Path $repo 'deskdive-core')
        try {
            cargo build --release --locked --bin deskdive --target $rustTarget
            if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        }
        finally {
            Pop-Location
        }
    }

    if (-not (Test-Path -LiteralPath $ddExe)) {
        throw "DeskDive binary not found at '$ddExe'. Run without -SkipRustBuild to compile it."
    }
    Copy-Item -LiteralPath $ddExe -Destination (Join-Path $stage 'deskdive.exe') -Force

    Add-Type -AssemblyName System.Drawing
    $logo = $null
    try {
        $logo = [System.Drawing.Image]::FromFile((Join-Path $repo 'opal-hud\Assets\opal_logo.jpg'))
        Save-Png -Img $logo -Width 44  -Height 44  -Path (Join-Path $stage 'Assets\Square44x44Logo.png')  -Pad $false
        Save-Png -Img $logo -Width 50  -Height 50  -Path (Join-Path $stage 'Assets\StoreLogo.png')        -Pad $false
        Save-Png -Img $logo -Width 150 -Height 150 -Path (Join-Path $stage 'Assets\Square150x150Logo.png') -Pad $false
        Save-Png -Img $logo -Width 310 -Height 150 -Path (Join-Path $stage 'Assets\Wide310x150Logo.png')   -Pad $true
    }
    finally {
        if ($logo) { $logo.Dispose() }
    }

    $escapedIdentity = [System.Security.SecurityElement]::Escape($IdentityName)
    $escapedPublisherCn = [System.Security.SecurityElement]::Escape($PublisherCn)
    $escapedPublisherDisplay = [System.Security.SecurityElement]::Escape($PublisherDisplay)
    $escapedVersion = [System.Security.SecurityElement]::Escape($Version)
    $escapedArch = [System.Security.SecurityElement]::Escape($Arch)

    $manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'AppxManifest.template.xml') -Raw
    $manifest = $manifest.Replace('__STORE_IDENTITY_NAME__', $escapedIdentity)
    $manifest = $manifest.Replace('__STORE_PUBLISHER_CN__', $escapedPublisherCn)
    $manifest = $manifest.Replace('__STORE_PUBLISHER_DISPLAY__', $escapedPublisherDisplay)
    $manifest = $manifest.Replace('__APP_VERSION__', $escapedVersion)
    $manifest = $manifest.Replace('__PROCESSOR_ARCH__', $escapedArch)

    [System.IO.File]::WriteAllText(
        (Join-Path $stage 'AppxManifest.xml'),
        $manifest,
        (New-Object System.Text.UTF8Encoding($false))
    )

    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $OutMsix) | Out-Null
    & $makeappx.FullName pack /d $stage /p $OutMsix /o
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    Write-Host "Packed Microsoft Store MSIX ($Arch): $OutMsix" -ForegroundColor Green
}
finally {
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
    }
}
