# Writes a version of the suite into a folder: the packed programs with their list, which installed suites update from, and the installer
# for who does not have it yet. Raise the version in crates\apps\Cargo.toml and run scripts\build-release.ps1 first.
#   scripts\release-suite.ps1 -Notes notes.txt -Key D:\keys\suite.txt
# It publishes nothing. docs\updates.md tells what to do with the folder.
param([string]$Build = 'target\publish\release', [string]$Out = 'dist\release', [string]$Notes, [string]$Key)
$ErrorActionPreference = 'Stop'
$Build = (Resolve-Path $Build).Path
$full = { param($p) $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($p) }
$Out = & $full $Out
if ($Notes) { $Notes = (Resolve-Path $Notes).Path }
if ($Key) { $Key = (Resolve-Path $Key).Path }
$given = 'release', "`"$Build`"", "`"$Out`""
if ($Notes) { $given += "`"$Notes`"" }
$before = $env:SUITE_SIGN_KEY
try {
    $env:SUITE_SIGN_KEY = if ($Key) { $Key } else { $null }
    # (it checks the packages and the programs before anything is written)
    & "$PSScriptRoot\pack-suite.ps1" -Build $Build -Out "$Out\Setup.exe" -Notes $Notes
    $p = Start-Process (Join-Path $Build 'setup.exe') -ArgumentList $given -Wait -PassThru -NoNewWindow
} finally { $env:SUITE_SIGN_KEY = $before }
if ($p.ExitCode) { throw "The version was not written (code $($p.ExitCode))." }
