param(
    [string]$IdentityName = "OpalBridge.Opal",
    [string]$PublisherCn = "CN=Simon Eggert",
    [string]$PublisherDisplay = "Simon Eggert",
    [string]$Version = "1.4.6",
    [string]$OutMsix = "$PSScriptRoot\..\dist\Opal-$Version.0-x64.msix"
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$makeappx = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Filter 'makeappx.exe' -Recurse -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -like '*\x64\*' } | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $makeappx) { throw "Windows 10/11 SDK makeappx.exe not found." }

$stage = Join-Path $env:TEMP "opal_msix_stage_$Version"
if (Test-Path $stage) { Remove-Item $stage -Recurse -Force }
New-Item -ItemType Directory -Force -Path (Join-Path $stage 'Assets') | Out-Null

dotnet publish (Join-Path $repo 'opal-hud\Opal.csproj') -c Release -r win-x64 --self-contained true -o $stage
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$ddExe = Join-Path $repo 'deskdive-core\target\release\deskdive.exe'
if (-not (Test-Path $ddExe)) {
    Push-Location (Join-Path $repo 'deskdive-core')
    cargo build --release
    if ($LASTEXITCODE -ne 0) { Pop-Location; exit $LASTEXITCODE }
    Pop-Location
}
Copy-Item $ddExe (Join-Path $stage 'deskdive.exe') -Force

Add-Type -AssemblyName System.Drawing
$logo = [System.Drawing.Image]::FromFile((Join-Path $repo 'opal-hud\Assets\opal_logo.jpg'))
function Save-Png($img, $w, $h, $path, $pad) {
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $g.Clear([System.Drawing.Color]::FromArgb(255, 11, 12, 16))
    if ($pad) {
        $side = [Math]::Min($w, $h)
        $g.DrawImage($img, [int](($w - $side) / 2), [int](($h - $side) / 2), $side, $side)
    } else {
        $g.DrawImage($img, 0, 0, $w, $h)
    }
    $g.Dispose()
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $bmp.Dispose()
}
Save-Png $logo 44 44 (Join-Path $stage 'Assets\Square44x44Logo.png') $false
Save-Png $logo 50 50 (Join-Path $stage 'Assets\StoreLogo.png') $false
Save-Png $logo 150 150 (Join-Path $stage 'Assets\Square150x150Logo.png') $false
Save-Png $logo 310 150 (Join-Path $stage 'Assets\Wide310x150Logo.png') $true
$logo.Dispose()

$manifest = (Get-Content (Join-Path $PSScriptRoot 'AppxManifest.template.xml') -Raw) `
    -replace '__STORE_IDENTITY_NAME__', $IdentityName `
    -replace '__STORE_PUBLISHER_CN__', $PublisherCn `
    -replace '__STORE_PUBLISHER_DISPLAY__', $PublisherDisplay `
    -replace '__APP_VERSION__', $Version
[System.IO.File]::WriteAllText((Join-Path $stage 'AppxManifest.xml'), $manifest, (New-Object System.Text.UTF8Encoding($false)))

New-Item -ItemType Directory -Force -Path (Split-Path -Parent $OutMsix) | Out-Null
& $makeappx.FullName pack /d $stage /p $OutMsix /o
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Write-Host "Packed Microsoft Store MSIX: $OutMsix" -ForegroundColor Green
