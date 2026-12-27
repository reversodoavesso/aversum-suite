# Builds the suite to be given to others, in target\publish\release. The compiler leaves the paths of the sources in the programs: here they
# begin with ~ and not with the folder of who builds. scripts\release-suite.ps1 packs no program that tells it.
$ErrorActionPreference = 'Stop'
$before = $env:CARGO_ENCODED_RUSTFLAGS; $beforeC = $env:CL
Push-Location (Split-Path $PSScriptRoot)
try {
    # In the place of the flags of .cargo\config.toml: the first two are the ones that are there.
    $env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'target-feature=+crt-static', "--remap-path-prefix=$HOME=~") -join [char]0x1f
    # The same for the parts in C, which leave the path of their file in what they say of an error.
    $env:CL = "/d1trimfile:$HOME\ $beforeC".Trim()
    & cargo build --release --locked --target-dir target\publish -p rf-app -p rf-elevate -p rf-shellguard -p apps
    if ($LASTEXITCODE) { throw 'The suite was not built.' }
} finally { Pop-Location; $env:CARGO_ENCODED_RUSTFLAGS = $before; $env:CL = $beforeC }
