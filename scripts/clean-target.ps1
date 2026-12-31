# Trim target\fast to what recent builds use. Preview by default; -Apply deletes.
# A build unit (build\<crate>\<hash>) or an incremental cache (incremental\<crate>-<hash>) is kept when it
# is one of the $Keep newest for its target, or was written in the last $Hours hours. The rest only costs a
# rebuild if it is needed again. Nothing happens while cargo holds the profile's locks.
param([switch]$Apply, [ValidateRange(1,100)][int]$Keep = 2, [ValidateRange(1,8760)][int]$Hours = 24,
      [string]$Profile = 'fast')
$ErrorActionPreference = 'Stop'
$root = [IO.DirectoryInfo](Join-Path (Split-Path $PSScriptRoot -Parent) "target\$Profile")
if (!$root.Exists -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint)) { return }
$cutoff = [DateTime]::UtcNow.AddHours(-$Hours)

function Get-Size([IO.DirectoryInfo]$dir) {
    $sum = 0L
    foreach ($f in $dir.EnumerateFiles('*', 'AllDirectories')) { $sum += $f.Length }
    $sum
}

function Remove-Stale($groups) {
    $count = 0; $bytes = 0L
    foreach ($group in $groups) {
        $stale = $group.Group | Sort-Object { $_.Dir.LastWriteTimeUtc } -Descending | Select-Object -Skip $Keep |
            Where-Object { $_.Dir.LastWriteTimeUtc -lt $cutoff -and
                !($_.Dir.Attributes -band [IO.FileAttributes]::ReparsePoint) }
        foreach ($item in $stale) {
            if ($item.Lock) {
                # An active rustc session holds its lock; leave that cache alone.
                try { ([IO.File]::Open($item.Lock, 'Open', 'ReadWrite', 'None')).Dispose() }
                catch [IO.IOException] { continue }
            }
            $bytes += Get-Size $item.Dir
            if ($Apply) { $item.Dir.Delete($true) }
            $count++
        }
    }
    @($count, $bytes)
}

$locks = @()
try {
    foreach ($name in '.cargo-lock','.cargo-build-lock','.cargo-artifact-lock') {
        $path = Join-Path $root.FullName $name
        if ([IO.File]::Exists($path)) {
            try { $locks += [IO.File]::Open($path, 'Open', 'ReadWrite', 'None') }
            catch [IO.IOException] { "cargo is building in target\$Profile; nothing removed"; return }
        }
    }

    # Build units: the target they build is named by their fingerprint files (lib-x, bin-y, test-bin-z...).
    $units = @()
    $build = [IO.DirectoryInfo](Join-Path $root.FullName 'build')
    if ($build.Exists) {
        foreach ($crate in $build.GetDirectories()) {
            if ($crate.Attributes -band [IO.FileAttributes]::ReparsePoint) { continue }
            foreach ($dir in $crate.GetDirectories()) {
                $fp = [IO.DirectoryInfo](Join-Path $dir.FullName 'fingerprint')
                $kind = if ($fp.Exists) {
                    ($fp.GetFiles() | Where-Object { $_.Name -notmatch '^(dep-|output-|invoked)|\.json$' } |
                        ForEach-Object Name | Sort-Object) -join ','
                } else { '' }
                $units += [pscustomobject]@{ Key = "$($crate.Name)|$kind"; Dir = $dir; Lock = $null }
            }
        }
    }
    $b = Remove-Stale ($units | Group-Object Key)

    # Incremental caches: <crate>-<hash>, each with one session lock.
    $caches = @()
    $inc = [IO.DirectoryInfo](Join-Path $root.FullName 'incremental')
    if ($inc.Exists) {
        foreach ($dir in $inc.GetDirectories()) {
            if ($dir.Name -notmatch '^([a-z0-9_]+)-[a-z0-9]{13}$') { continue }
            $lock = $dir.GetFiles('*.lock') | Select-Object -First 1
            $caches += [pscustomobject]@{ Key = $Matches[1]; Dir = $dir; Lock = $lock.FullName }
        }
    }
    $i = Remove-Stale ($caches | Group-Object Key)

    "Build units: $($b[0]) ({0:N2} GiB); incremental caches: $($i[0]) ({1:N2} GiB); applied: $Apply" -f
        ($b[1] / 1GB), ($i[1] / 1GB)
} finally {
    foreach ($lock in $locks) { $lock.Dispose() }
}
