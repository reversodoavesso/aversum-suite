# Preview by default. Only completed rustc sessions in the fast profile qualify.
param([switch]$Apply, [ValidateRange(1,2147483647)][int]$Limit = 2147483647)
$ErrorActionPreference = 'Stop'
$root = [IO.DirectoryInfo](Split-Path $PSScriptRoot -Parent)
foreach ($part in 'target','fast','incremental') {
    $root = [IO.DirectoryInfo](Join-Path $root.FullName $part)
    if (!$root.Exists -or ($root.Attributes -band [IO.FileAttributes]::ReparsePoint)) { return }
}
$locks = @()
try {
    foreach ($name in '.cargo-lock','.cargo-build-lock','.cargo-artifact-lock') {
        $path = Join-Path $root.Parent.FullName $name
        if ([IO.File]::Exists($path)) {
            try { $locks += [IO.File]::Open($path,'Open','ReadWrite','None') }
            catch [IO.IOException] { return }
        }
    }
    $cutoff = [DateTime]::UtcNow.AddHours(-72)
    $seen = @{}
    $count = 0
    $bytes = 0L
    foreach ($dir in ($root.GetDirectories() | Sort-Object LastWriteTimeUtc -Descending)) {
        if ($dir.Name -notmatch '^([a-z0-9_]+)-[a-z0-9]{13}$' -or
            ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) { continue }
        $crate = $Matches[1]
        if (!$seen.ContainsKey($crate)) { $seen[$crate] = $true; continue }
        if ($dir.LastWriteTimeUtc -ge $cutoff) { continue }
        $sessions = $dir.GetDirectories()
        $files = $dir.GetFiles()
        if ($sessions.Count -ne 1 -or $files.Count -ne 1) { continue }
        $session = $sessions[0]
        if ($session.Name -notmatch '^(s-[a-z0-9]+-[a-z0-9]+)-[a-z0-9]{25}$' -or
            $files[0].Name -ne "$($Matches[1]).lock" -or
            ($session.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
            $session.LastWriteTimeUtc -ge $cutoff -or $session.GetDirectories().Count) { continue }
        $size = 0L
        $safe = $true
        foreach ($file in ($files + $session.GetFiles())) {
            if (($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
                $file.LastWriteTimeUtc -ge $cutoff -or
                $file.Extension -notin '.lock','.o','.bin','.rmeta','.obj','.bc') {
                $safe = $false
                break
            }
            $size += $file.Length
        }
        if (!$safe) { continue }
        # Skip if an active rustc process holds this crate session lock directly.
        try {
            $sessionLock = [IO.File]::Open($files[0].FullName, 'Open', 'ReadWrite', 'None')
            $sessionLock.Dispose()
        } catch [IO.IOException] {
            continue
        }
        if ($Apply) { $dir.Delete($true) }
        $bytes += $size
        if (++$count -ge $Limit) { break }
    }
    "Incremental caches: $count ({0:N2} GiB), applied: $Apply" -f ($bytes / 1GB)
} finally {
    foreach ($lock in $locks) { $lock.Dispose() }
}
