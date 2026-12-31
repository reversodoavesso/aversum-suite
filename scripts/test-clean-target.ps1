# Exercise clean-target.ps1 and the post-commit hook in a disposable checkout.
$ErrorActionPreference = 'Stop'
$hook = Get-Content (Join-Path $PSScriptRoot '../.githooks/post-commit') -Raw
if ($hook -notmatch 'clean-target\.ps1 -Apply\s') { throw 'Hook does not run clean-target.ps1' }
$fixture = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
try {
    $scripts = New-Item -ItemType Directory -Path (Join-Path $fixture.FullName 'scripts')
    $clean = Join-Path $scripts.FullName 'clean-target.ps1'
    Copy-Item (Join-Path $PSScriptRoot 'clean-target.ps1') $clean
    $fast = Join-Path $fixture.FullName 'target/fast'
    $old = [datetime]::UtcNow.AddDays(-5)
    function Set-Age($items, $when) { foreach ($item in $items) { $item.LastWriteTimeUtc = $when } }

    # Five old units of lib-demo, three old of bin-tool, one recent extra of lib-demo.
    $build = Join-Path $fast 'build/demo'
    $units = @()
    foreach ($i in 1..5) {
        $dir = New-Item -ItemType Directory -Path (Join-Path $build ('{0:x16}' -f $i))
        $fp = New-Item -ItemType Directory -Path (Join-Path $dir.FullName 'fingerprint')
        $null = New-Item -ItemType File -Path (Join-Path $fp.FullName 'lib-demo')
        $null = New-Item -ItemType File -Path (Join-Path $fp.FullName 'lib-demo.json')
        Set-Age $dir $old.AddMinutes($i)
        $units += $dir
    }
    foreach ($i in 6..8) {
        $dir = New-Item -ItemType Directory -Path (Join-Path $build ('{0:x16}' -f $i))
        $fp = New-Item -ItemType Directory -Path (Join-Path $dir.FullName 'fingerprint')
        $null = New-Item -ItemType File -Path (Join-Path $fp.FullName 'bin-tool')
        Set-Age $dir $old.AddMinutes($i)
    }
    $recent = New-Item -ItemType Directory -Path (Join-Path $build ('{0:x16}' -f 9))
    $fp = New-Item -ItemType Directory -Path (Join-Path $recent.FullName 'fingerprint')
    $null = New-Item -ItemType File -Path (Join-Path $fp.FullName 'lib-demo')

    # Four old incremental caches of one crate.
    $inc = Join-Path $fast 'incremental'
    $caches = @()
    foreach ($i in 1..4) {
        $dir = New-Item -ItemType Directory -Path (Join-Path $inc ('demo-{0:D13}' -f $i))
        $lock = New-Item -ItemType File -Path (Join-Path $dir.FullName 's-a-b.lock')
        Set-Age $dir $old.AddMinutes($i)
        $caches += $dir
    }
    function Count($path) { (Get-ChildItem $path -Directory).Count }

    & $clean
    if ((Count $build) -ne 9 -or (Count $inc) -ne 4) { throw 'Preview removed data' }

    foreach ($name in '.cargo-lock','.cargo-build-lock','.cargo-artifact-lock') {
        $busy = [IO.File]::Create((Join-Path $fast $name))
        try { & $clean -Apply } finally { $busy.Dispose() }
        if ((Count $build) -ne 9 -or (Count $inc) -ne 4) { throw "Ignored $name" }
    }

    # The oldest cache is held by a running rustc session.
    $held = [IO.File]::Open((Join-Path $caches[0].FullName 's-a-b.lock'), 'Open', 'ReadWrite', 'None')
    try { & $clean -Apply } finally { $held.Dispose() }
    # lib-demo keeps the recent one and the newest old one (Keep 2); bin-tool keeps two of three.
    if ((Count $build) -ne 4) { throw "Expected 4 build units, found $(Count $build)" }
    if (!(Test-Path -LiteralPath $recent.FullName) -or !(Test-Path -LiteralPath $units[4].FullName)) {
        throw 'Lost a unit that should stay'
    }
    if ((Count $inc) -ne 3 -or !(Test-Path -LiteralPath $caches[0].FullName)) {
        throw 'Removed a cache with an active session lock, or kept too many'
    }
    & $clean -Apply
    if ((Count $inc) -ne 2) { throw 'Newest two caches should stay' }
    'clean-target: ok'
} finally {
    Remove-Item -LiteralPath $fixture.FullName -Recurse -Force
}
