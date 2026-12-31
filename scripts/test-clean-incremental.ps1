# Exercise the hook's cleanup policy in a disposable checkout.
$ErrorActionPreference = 'Stop'
$hook = Get-Content (Join-Path $PSScriptRoot '../.githooks/post-commit') -Raw
if ($hook -notmatch 'clean-incremental\.ps1 -Apply -Limit 50\s') { throw 'Unexpected hook limit' }
$fixture = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
try {
    $scripts = New-Item -ItemType Directory -Path (Join-Path $fixture.FullName 'scripts')
    $clean = Join-Path $scripts.FullName 'clean-incremental.ps1'
    Copy-Item (Join-Path $PSScriptRoot 'clean-incremental.ps1') $clean
    $cache = New-Item -ItemType Directory -Path (Join-Path $fixture.FullName 'target/fast/incremental')
    $old = [datetime]::UtcNow.AddDays(-5)
    foreach ($i in 1..52) {
        $dir = New-Item -ItemType Directory -Path (Join-Path $cache.FullName ('demo-{0:D13}' -f $i))
        $session = New-Item -ItemType Directory -Path (Join-Path $dir.FullName ('s-a-b-' + ('a' * 25)))
        $lock = New-Item -ItemType File -Path (Join-Path $dir.FullName 's-a-b.lock')
        $obj = New-Item -ItemType File -Path (Join-Path $session.FullName 'test.o')
        foreach ($item in $lock,$obj,$session,$dir) { $item.LastWriteTimeUtc = $old.AddMinutes($i) }
    }
    & $clean
    if ($cache.GetDirectories().Count -ne 52) { throw 'Preview removed data' }
    foreach ($name in '.cargo-lock','.cargo-build-lock','.cargo-artifact-lock') {
        $busy = [IO.File]::Create((Join-Path $cache.Parent.FullName $name))
        try { & $clean -Apply -Limit 50 } finally { $busy.Dispose() }
        if ($cache.GetDirectories().Count -ne 52) { throw "Ignored $name" }
    }
    $oldest = $cache.GetDirectories() | Sort-Object Name | Select-Object -First 1
    $oldestLock = Join-Path $oldest.FullName 's-a-b.lock'
    $busySession = [IO.File]::Open($oldestLock, 'Open', 'ReadWrite', 'None')
    try {
        & $clean -Apply -Limit 50
        if (!(Test-Path -LiteralPath $oldest.FullName)) { throw 'Removed cache with active session lock' }
        if ($cache.GetDirectories().Count -ne 2) { throw 'Expected oldest locked + newest remaining caches' }
    } finally {
        $busySession.Dispose()
    }
    & $clean -Apply -Limit 50
    if ($cache.GetDirectories().Count -ne 1 -or !(Test-Path -LiteralPath $dir.FullName)) { throw 'Newest cache was lost' }
} finally {
    Remove-Item -LiteralPath $fixture.FullName -Recurse -Force
}
