# Builds what is given to others, in target\publish\release: the suite, and Reelioz with the texts that go with it. The compiler leaves the
# paths of the sources in the programs: here they begin with ~ and not with the folder of who builds. scripts\release-suite.ps1 packs no
# program that tells it. -Only builds one of the two, as two machines can do at the same time.
param([ValidateSet('all', 'suite', 'reelioz')][string]$Only = 'all')
$ErrorActionPreference = 'Stop'
$before = $env:CARGO_ENCODED_RUSTFLAGS; $beforeC = $env:CL
$repo = Split-Path $PSScriptRoot
$to = "$repo\target\publish"
Push-Location $repo
try {
    # In the place of the flags of .cargo\config.toml: the first two are the ones that are there.
    $env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'target-feature=+crt-static', "--remap-path-prefix=$HOME=~") -join [char]0x1f
    # The same for the parts in C, which leave the path of their file in what they say of an error.
    $env:CL = "/d1trimfile:$HOME\ $beforeC".Trim()
    if ($Only -ne 'reelioz') {
        & cargo build --release --locked --target-dir $to -p rf-app -p rf-elevate -p rf-shellguard -p apps
        if ($LASTEXITCODE) { throw 'The suite was not built.' }
    }
    if ($Only -ne 'suite') {
        # A workspace of its own, with packages and a folder of its own.
        Set-Location reelioz
        & cargo build --release --locked --target-dir "$to-reelioz" -p reelioz
        if ($LASTEXITCODE) { throw 'Reelioz was not built.' }
        New-Item -ItemType Directory -Force "$to\release" | Out-Null
        Copy-Item "$to-reelioz\release\reelioz.exe" "$to\release\reelioz.exe" -Force
        # The names are those of BESIDE in crates\apps\src\bin\setup\catalog.rs. Nothing of reelioz\local goes along.
        $texts = @{ 'LICENSE' = 'license.txt'; 'THIRD_PARTY_NOTICES.md' = 'notices.md'; 'FORK_NOTES.md' = 'fork-notes.md'; 'LIBRARIES.txt' = 'libraries.txt' }
        foreach ($t in $texts.Keys) { Copy-Item $t "$to\release\reelioz-$($texts[$t])" -Force }
    }
} finally { Pop-Location; $env:CARGO_ENCODED_RUSTFLAGS = $before; $env:CL = $beforeC }
