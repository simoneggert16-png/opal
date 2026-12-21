<#
.SYNOPSIS
  Opens Opal's isolated 1920x1080 Virtual Browser profile ONCE so you can sign into
  Google Search Console, TikTok, Instagram, Meta Business, SignPath & Microsoft WDSI.
  Close the window when done — from then on Opal/Antigravity runs 100% invisibly
  on its Virtual Screen at 20x speed while your real screen & mouse stay completely free.
#>
$Daemon = Join-Path $PSScriptRoot "opal_vscreen_daemon.py"
Start-Process -FilePath "python" -ArgumentList "`"$Daemon`" login --url https://search.google.com/search-console/welcome" -WindowStyle Hidden
Write-Host "Opal Virtual Browser login window opened (6 tabs ready). Close it once signed in." -ForegroundColor Green
