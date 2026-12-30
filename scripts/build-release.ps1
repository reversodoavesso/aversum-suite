# Builds the suite to be given to others, in target\publish\release. The compiler leaves the paths of the sources in the programs: here they
# begin with ~ and not with the folder of who builds. scripts\release-suite.ps1 packs no program that tells it.
# Use -Only to rebuild only specific apps (plus setup.exe) when shared crates did not change:
#   scripts\build-release.ps1 -Only notes,browser
#   scripts\build-release.ps1 -Only rf-app
param([string[]]$Only)
$ErrorActionPreference = 'Stop'
$before = $env:CARGO_ENCODED_RUSTFLAGS; $beforeC = $env:CL
Push-Location (Split-Path $PSScriptRoot)
try {
    # In the place of the flags of .cargo\config.toml: the first two are the ones that are there.
    $env:CARGO_ENCODED_RUSTFLAGS = @('-C', 'target-feature=+crt-static', "--remap-path-prefix=$HOME=~") -join [char]0x1f
    # The same for the parts in C, which leave the path of their file in what they say of an error.
    $env:CL = "/d1trimfile:$HOME\ $beforeC".Trim()

    $targets = @()
    if ($Only) {
        foreach ($item in $Only) {
            foreach ($part in ($item -split ',')) {
                $name = $part.Trim().ToLowerInvariant()
                if ($name) { $targets += $name }
            }
        }
    }

    if ($targets.Count -eq 0) {
        & cargo build --release --locked --target-dir target\publish -p rf-app -p rf-elevate -p rf-shellguard -p apps
        if ($LASTEXITCODE) { throw 'The suite was not built.' }
    } else {
        $packages = New-Object System.Collections.Generic.HashSet[string]
        $bins = New-Object System.Collections.Generic.HashSet[string]
        foreach ($name in $targets) {
            switch ($name) {
                { $_ -in @('rf-app', 'suitefiles', 'files') } { [void]$packages.Add('rf-app') }
                { $_ -in @('rf-elevate', 'suitefiles-elevated') } { [void]$packages.Add('rf-elevate') }
                { $_ -in @('rf-shellguard', 'suitefiles-shellguard') } { [void]$packages.Add('rf-shellguard') }
                'dock' {
                    [void]$bins.Add('dock')
                    [void]$packages.Add('rf-shellguard')
                }
                'all' {
                    [void]$packages.Add('rf-app')
                    [void]$packages.Add('rf-elevate')
                    [void]$packages.Add('rf-shellguard')
                    [void]$packages.Add('apps')
                }
                default { [void]$bins.Add($name) }
            }
        }

        if ($packages.Contains('apps')) {
            $pkgArgs = @('build', '--release', '--locked', '--target-dir', 'target\publish')
            foreach ($p in ($packages | Sort-Object)) { $pkgArgs += '-p', $p }
            & cargo @pkgArgs
            if ($LASTEXITCODE) { throw 'The suite was not built.' }
        } else {
            if ($packages.Count -gt 0) {
                $pkgArgs = @('build', '--release', '--locked', '--target-dir', 'target\publish')
                foreach ($p in ($packages | Sort-Object)) { $pkgArgs += '-p', $p }
                & cargo @pkgArgs
                if ($LASTEXITCODE) { throw 'Selected packages were not built.' }
            }
            # Always rebuild setup so the embedded CARGO_PKG_VERSION matches the release.
            [void]$bins.Add('setup')
            $binArgs = @('build', '--release', '--locked', '--target-dir', 'target\publish', '-p', 'apps')
            foreach ($b in ($bins | Sort-Object)) { $binArgs += '--bin', $b }
            & cargo @binArgs
            if ($LASTEXITCODE) { throw 'Selected apps were not built.' }
        }
    }
} finally { Pop-Location; $env:CARGO_ENCODED_RUSTFLAGS = $before; $env:CL = $beforeC }
