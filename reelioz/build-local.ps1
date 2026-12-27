# Builds Reelioz into dist\: the program, its licences and, from local\ when they are there, FFmpeg, yt-dlp and the definitions of sites.
#   powershell -NoProfile -ExecutionPolicy Bypass -File .\build-local.ps1 [-SkipAudit] [-Fast]
# -Fast is to try changes: no audit and no whole-program optimisation. It goes to dist-fast\.
# local\ is not in the repository: tools\bin and tools\licenses hold the helpers, definitions\ the .yml files.
param([switch]$SkipAudit, [switch]$Fast)
$ErrorActionPreference = 'Stop'
$repo = $PSScriptRoot
$out = Join-Path $repo 'dist'
$folder = 'release'
$with = @('--release')
if ($Fast) {
    $SkipAudit = $true
    $out = "$out-fast"
    $folder = 'rapido'
    $with = @('--profile', 'rapido', '--config', "profile.rapido.inherits='release'", '--config', 'profile.rapido.lto=false',
        '--config', 'profile.rapido.codegen-units=16', '--config', 'profile.rapido.incremental=true')
}
$before = $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS
Push-Location $repo
try {
    if (-not $SkipAudit) {
        & cargo deny check advisories bans licenses sources
        if ($LASTEXITCODE) { throw "cargo deny did not pass (code $LASTEXITCODE)" }
    }
    # The C runtime goes inside, so that it opens on a Windows without the Visual C++ Redistributable. No path tells who built it.
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$HOME=~"
    & cargo build @with --locked -p reelioz
    if ($LASTEXITCODE) { throw "it was not built (code $LASTEXITCODE)" }
} finally { Pop-Location; $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $before }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item "$target\$folder\reelioz.exe" "$out\Reelioz.exe" -Force
Copy-Item "$repo\LICENSE" "$out\LICENSE.txt" -Force
Copy-Item "$repo\THIRD_PARTY_NOTICES.md", "$repo\FORK_NOTES.md", "$repo\LIBRARIES.txt" $out -Force
if (Test-Path "$repo\local\definitions") {
    New-Item -ItemType Directory -Force "$out\definitions" | Out-Null
    Copy-Item "$repo\local\definitions\*" "$out\definitions" -Force
}
# Beside the program: Windows looks for them there first. Where they come from: THIRD_PARTY_NOTICES.md.
if (Test-Path "$repo\local\tools\bin\ffmpeg.exe") {
    New-Item -ItemType Directory -Force "$out\licenses" | Out-Null
    Copy-Item "$repo\local\tools\bin\*" $out -Force
    Copy-Item "$repo\local\tools\licenses\*" "$out\licenses" -Force
} else { 'local\tools is not there: built without FFmpeg, ffprobe and yt-dlp' }
"built in $out"
