# Copies the built suite to its folder. Changes no Windows setting: `setup.exe on` does that, and `setup.exe off`
# takes it back. For work on the suite: who only wants to use it gets the file that `pack-suite.ps1` writes.
param(
    [Parameter(Mandatory)][string]$Build,
    [string]$Name,
    [string]$To,
    [string[]]$Only
)
$ErrorActionPreference = 'Stop'

# Use the same identity as the resource compiler and the running apps.
if (-not $Name) {
    $source = [IO.File]::ReadAllText("$PSScriptRoot\..\crates\kit\src\files.rs")
    if ($source -cnotmatch 'pub const SUITE: &str = "([^"]+)";') { throw 'Missing suite name in kit' }
    $Name = $Matches[1]
}
if (-not $To) { $To = Join-Path $env:LOCALAPPDATA "Programs\$Name" }

# Built name, installed name
$files = @(
    'suitefiles.exe', "current\$Name.exe",
    'suitefiles-elevated.exe', 'current\suitefiles-elevated.exe',
    'suitefiles-shellguard.exe', 'suitefiles-shellguard.exe'
)
foreach ($line in [IO.File]::ReadAllLines("$PSScriptRoot\..\crates\apps\programs.txt") -notmatch '^#') {
    $cells = $line.Split('|').Trim(); if ($cells.Count -eq 5) { $files += "$($cells[0]).exe", $cells[1].Replace('{}', $Name) }
}
# With -Only, just these built names. The rest stays as it is installed.
if ($Only) {
    $files = @(for ($i = 0; $i -lt $files.Count; $i += 2) { if ($Only -contains ($files[$i] -replace '\.exe$')) { $files[$i], $files[$i + 1] } })
    if ($files.Count -ne 2 * $Only.Count) { throw "unknown program in: $Only" }
}
for ($i = 0; $i -lt $files.Count; $i += 2) {
    $needed = $Only -or $files[$i] -like 'suitefiles*' -or $files[$i] -in 'dock.exe', 'lock.exe', 'editor.exe', 'viewer.exe', 'player.exe', 'pdf.exe', 'fonts.exe', 'planner.exe', 'nearby.exe', 'draw.exe', 'camera.exe', 'setup.exe'
    if ($needed -and -not (Test-Path "$Build\$($files[$i])")) { throw "not built: $($files[$i])" }
}
New-Item -ItemType Directory -Force "$To\current", "$To\data" | Out-Null
for ($i = 0; $i -lt $files.Count; $i += 2) {
    $from = "$Build\$($files[$i])"; $file = "$To\$($files[$i + 1])"
    if (Test-Path $from) {
        # A program that is running can be renamed and not replaced. The new one runs from the next start.
        Get-ChildItem "$file.old*" -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
        try { Copy-Item $from $file -Force } catch [IO.IOException] {
            Move-Item -LiteralPath $file "$file.old$(Get-Date -Format yyyyMMddHHmmss)"; Copy-Item $from $file
            "in use, new from its next start: $($files[$i + 1])"
        }
    }
    else { "not built, left out: $($files[$i])" }
}

# The languages. Those that are no longer there go.
if (-not $Only) {
    New-Item -ItemType Directory -Force "$To\lang" | Out-Null
    $words = Get-ChildItem "$PSScriptRoot\..\crates\lang\words\*.json"
    Get-ChildItem "$To\lang\*.json" | Where-Object { $words.Name -notcontains $_.Name } | Remove-Item
    $words | Copy-Item -Destination "$To\lang"
}

# Files of earlier copies, which had other names. One that is running is renamed, and goes away the next time.
if (-not $Only) {
    foreach ($old in 'rustyfiles-shellguard.exe', 'current\rustyfiles-elevated.exe') {
        Get-ChildItem "$To\$old*" -ErrorAction SilentlyContinue | ForEach-Object {
            try { Remove-Item -LiteralPath $_.FullName -Force -ErrorAction Stop }
            catch { if ($_.TargetObject -and $_.TargetObject.Extension -eq '.exe') { "in use, left for the next time: $old" } }
        }
    }
}

# The file manager keeps its settings beside itself.
if (-not (Test-Path "$To\.portable")) { [IO.File]::WriteAllText("$To\.portable", '') }
if (-not (Test-Path "$To\data\settings.toml")) {
    $settings = @(
        'language = "system"', 'theme = "system"', 'backdrop = "acrylic"',
        'auto_update = false', 'run_in_background = false', 'show_whats_new = false',
        'star_asked = true', 'donate_never = true', 'tips_off = true', 'quick_setup_closed = true',
        'quick_search = false', 'dock_enabled = false', 'seasonal_decor = false', 'seasonal_desktop_snow = false'
    )
    [IO.File]::WriteAllText("$To\data\settings.toml", ($settings -join "`n") + "`n")
}
# Windows examines each new program before it first runs, for some seconds. From now on in the background, and not when it is opened.
if (Test-Path "$To\setup.exe") { Start-Process "$To\setup.exe" ready -WindowStyle Hidden }
"installed in $To"
