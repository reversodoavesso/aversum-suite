# Writes the installer: one file with every program inside, that opens the setup's window. Build the suite first.
# Nothing is written when `cargo xtask check` fails, and the file goes away when Defender finds something in it.
#   scripts\pack-suite.ps1 -Build target\release -Out dist\Setup.exe
param([string]$Build = 'target\release', [string]$Out = 'dist\Setup.exe', [string]$Notes)
$ErrorActionPreference = 'Stop'
$Build = (Resolve-Path $Build).Path
function Test-Suite([string[]]$File) {
    Push-Location (Split-Path $PSScriptRoot)
    try { & cargo xtask check @File | Out-Host; return $LASTEXITCODE -eq 0 } finally { Pop-Location }
}
# Reelioz is not in the installer, and goes with the same version: it is looked at here too.
$beside = @(Join-Path $Build 'reelioz.exe' | Where-Object { Test-Path $_ })
if (-not (Test-Suite $beside)) { throw 'The installer was not written: a check failed.' }
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
# It is a program with windows: PowerShell waits for it only when told to.
$given = 'pack', "`"$Build`"", "`"$Out`""
if ($Notes) { $given += "`"$((Resolve-Path $Notes).Path)`"" }
$p = Start-Process (Join-Path $Build 'setup.exe') -ArgumentList $given -Wait -PassThru -NoNewWindow
if ($p.ExitCode) { throw "The installer was not written (code $($p.ExitCode))." }
if (-not (Test-Suite $Out)) { Remove-Item $Out; throw 'The installer was taken away: a check failed.' }
$file = Get-Item $Out
'{0}: {1:N0} MB, SHA-256 {2}' -f $file.FullName, ($file.Length / 1MB), (Get-FileHash $Out).Hash.ToLower()
