# Writes a version of the suite into a folder: the packed programs with their list, which installed suites update from, and the installer
# for who does not have it yet. Raise the version in crates\apps\Cargo.toml and run scripts\build-release.ps1 first.
#   scripts\release-suite.ps1 -Notes notes.txt -Key C:\Users\name\lioz-signing\signing-key.txt
# It publishes nothing. docs\updates.md tells what to do with the folder.
param([string]$Build = 'target\publish\release', [string]$Out = 'dist\release', [string]$Notes, [string]$Key, [switch]$AllowUnsigned)
$ErrorActionPreference = 'Stop'
$Build = (Resolve-Path $Build).Path
$repo = Split-Path $PSScriptRoot
$full = { param($p) $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($p) }
$Out = & $full $Out
if ($Notes) { $Notes = (Resolve-Path $Notes).Path }

# Resolve signing key: explicit -Key, then SUITE_SIGN_KEY env var, then the standard local key path.
if (-not $Key -and $env:SUITE_SIGN_KEY) { $Key = $env:SUITE_SIGN_KEY }
if (-not $Key) {
    $defaultKey = Join-Path $env:USERPROFILE 'lioz-signing\signing-key.txt'
    if (Test-Path $defaultKey) { $Key = $defaultKey }
}
if ($Key) { $Key = (Resolve-Path $Key).Path }

# Refuse unsigned releases when release.txt configures a public key.
$releaseFile = Join-Path $repo 'crates\apps\release.txt'
$requiresKey = $false
if (Test-Path $releaseFile) {
    $requiresKey = [bool](Get-Content $releaseFile | Where-Object { $_ -notmatch '^\s*#' -and $_ -match '^\s*key\s*\|\s*\S+' })
}
if ($requiresKey -and -not $Key -and -not $AllowUnsigned) {
    throw 'crates/apps/release.txt requires a signing key: pass -Key <path> (or set SUITE_SIGN_KEY). Use -AllowUnsigned only for local testing.'
}

# Remove stale files from previous versions before writing the new release.
if (Test-Path $Out) {
    Get-ChildItem -Path $Out -File | Remove-Item -Force
} else {
    New-Item -ItemType Directory -Force $Out | Out-Null
}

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

if (-not (Test-Path (Join-Path $Out 'list.json'))) {
    throw "list.json was not written to $Out."
}
if ($Key -and -not (Test-Path (Join-Path $Out 'list.sig'))) {
    throw "list.sig was not written to $Out even though a signing key was supplied."
}
