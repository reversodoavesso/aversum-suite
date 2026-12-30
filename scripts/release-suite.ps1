# Writes a version of the suite into a folder: the packed programs with their list, which installed suites update from, and the installer
# for who does not have it yet. Raise the version in crates\apps\Cargo.toml and run scripts\build-release.ps1 first.
#   scripts\release-suite.ps1 -Notes notes.txt -Key C:\Users\name\lioz-signing\signing-key.txt
#   scripts\release-suite.ps1 -Notes notes.txt -BaseTag v0.2.6   # delta/hotfix release linking unchanged apps to v0.2.6
# It publishes nothing. docs\updates.md tells what to do with the folder.
param(
    [string]$Build = 'target\publish\release',
    [string]$Out = 'dist\release',
    [string]$Notes,
    [string]$Key,
    [string]$Reuse,
    [string]$BaseTag,
    [switch]$SkipInstaller,
    [switch]$WithInstaller,
    [switch]$AllowUnsigned
)
$ErrorActionPreference = 'Stop'
$Build = (Resolve-Path $Build).Path
$repo = Split-Path $PSScriptRoot
$full = { param($p) $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($p) }
$Out = & $full $Out
if ($Notes) { $Notes = (Resolve-Path $Notes).Path }
if ($Reuse) { $Reuse = (Resolve-Path $Reuse).Path }

# Resolve signing key: explicit -Key, then SUITE_SIGN_KEY env var, then the standard local key path.
if (-not $Key -and $env:SUITE_SIGN_KEY) { $Key = $env:SUITE_SIGN_KEY }
if (-not $Key) {
    $defaultKey = Join-Path $env:USERPROFILE 'lioz-signing\signing-key.txt'
    if (Test-Path $defaultKey) { $Key = $defaultKey }
}
if ($Key) { $Key = (Resolve-Path $Key).Path }

# Read release.txt for signing requirement and default GitHub repository address.
$releaseFile = Join-Path $repo 'crates\apps\release.txt'
$requiresKey = $false
$releaseAddress = ''
if (Test-Path $releaseFile) {
    foreach ($line in (Get-Content $releaseFile)) {
        if ($line -match '^\s*#' -or $line -notmatch '\|') { continue }
        $parts = $line -split '\|', 2
        $name = $parts[0].Trim()
        $val = $parts[1].Trim()
        if ($name -eq 'key' -and $val) { $requiresKey = $true }
        if ($name -eq 'address' -and $val) { $releaseAddress = $val }
    }
}
if ($requiresKey -and -not $Key -and -not $AllowUnsigned) {
    throw 'crates/apps/release.txt requires a signing key: pass -Key <path> (or set SUITE_SIGN_KEY). Use -AllowUnsigned only for local testing.'
}

function Test-ReleaseRepoChecks {
    Push-Location $repo
    try { & cargo xtask check | Out-Host; return $LASTEXITCODE -eq 0 } finally { Pop-Location }
}

function Resolve-BaseUrl([string]$address, [string]$tag) {
    if ($address -match '^(https://github\.com/[^/]+/[^/]+)/') {
        return "$($Matches[1])/releases/download/$tag/"
    }
    throw "Cannot derive download URL for tag '$tag' from release.txt address '$address'."
}

$baseUrl = $null
$tempReuse = $null
$effectiveReuse = $Reuse
$cacheDir = Join-Path (Split-Path $Out) '.release-cache'

try {
    # Preserve the previous output as a local .zst reuse cache before cleaning $Out.
    if (-not $effectiveReuse -and (Test-Path (Join-Path $Out 'list.json'))) {
        if (Test-Path $cacheDir) { Remove-Item -Recurse -Force $cacheDir }
        New-Item -ItemType Directory -Force $cacheDir | Out-Null
        Get-ChildItem -Path $Out -File | Where-Object { $_.Name -eq 'list.json' -or $_.Name -like '*.zst' } | ForEach-Object {
            Move-Item -Path $_.FullName -Destination (Join-Path $cacheDir $_.Name) -Force
        }
        $effectiveReuse = $cacheDir
    }

    if ($BaseTag) {
        $baseUrl = Resolve-BaseUrl $releaseAddress $BaseTag
        $wantVersion = $BaseTag.TrimStart('v')
        $reuseMatches = $false
        if ($effectiveReuse -and (Test-Path (Join-Path $effectiveReuse 'list.json'))) {
            $prevList = Get-Content (Join-Path $effectiveReuse 'list.json') -Raw | ConvertFrom-Json
            if ($prevList.version -eq $wantVersion) { $reuseMatches = $true }
        }
        if (-not $reuseMatches) {
            $tempReuse = Join-Path ([System.IO.Path]::GetTempPath()) ("aversum-base-" + [guid]::NewGuid().ToString('N'))
            New-Item -ItemType Directory -Force $tempReuse | Out-Null
            $baseListUrl = "${baseUrl}list.json"
            Write-Host "Fetching base manifest: $baseListUrl"
            Invoke-WebRequest -Uri $baseListUrl -OutFile (Join-Path $tempReuse 'list.json') -UseBasicParsing
            $effectiveReuse = $tempReuse
        }
    }

    # Remove stale files from previous versions before writing the new release.
    if (Test-Path $Out) {
        Get-ChildItem -Path $Out -File | Remove-Item -Force
    } else {
        New-Item -ItemType Directory -Force $Out | Out-Null
    }

    $buildInstaller = if ($WithInstaller) { $true } elseif ($SkipInstaller -or $BaseTag) { $false } else { $true }

    $given = @('release', "`"$Build`"", "`"$Out`"")
    if ($Notes) { $given += "`"$Notes`"" }
    if ($effectiveReuse) { $given += '--reuse', "`"$effectiveReuse`"" }
    if ($baseUrl) { $given += '--base-url', "`"$baseUrl`"" }

    $before = $env:SUITE_SIGN_KEY
    try {
        $env:SUITE_SIGN_KEY = if ($Key) { $Key } else { $null }
        if ($buildInstaller) {
            # (it checks the packages and the programs before anything is written)
            & "$PSScriptRoot\pack-suite.ps1" -Build $Build -Out "$Out\Setup.exe" -Notes $Notes
        } elseif (-not (Test-ReleaseRepoChecks)) {
            throw 'The version was not written: cargo xtask check failed.'
        }
        $p = Start-Process (Join-Path $Build 'setup.exe') -ArgumentList $given -Wait -PassThru -NoNewWindow
    } finally { $env:SUITE_SIGN_KEY = $before }
    if ($p.ExitCode) { throw "The version was not written (code $($p.ExitCode))." }

    if (-not (Test-Path (Join-Path $Out 'list.json'))) {
        throw "list.json was not written to $Out."
    }
    if ($Key -and -not (Test-Path (Join-Path $Out 'list.sig'))) {
        throw "list.sig was not written to $Out even though a signing key was supplied."
    }
} finally {
    if ($tempReuse -and (Test-Path $tempReuse)) {
        Remove-Item -Recurse -Force $tempReuse
    }
}
