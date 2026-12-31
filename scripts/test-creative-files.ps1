# Verify native dialogs with the same actions and accessibility IDs a user interacts with.
param([string]$Build = "$PSScriptRoot\..\target\fast", [string[]]$Only)
$ErrorActionPreference = 'Stop'
$oldData = $env:SUITE_DATA_DIR
$oldLang = $env:SUITE_LANG_DIR
$data = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ("aversum-files-" + [guid]::NewGuid()))).FullName
$run = Join-Path $PSScriptRoot try-app.ps1
function Test-CreativeFiles([string]$Editor,[string]$Ext,[string]$Edit,[string]$Property) {
    if ($Only -and $Only -notcontains $Editor) { return }
    $exe = Join-Path $Build "$Editor.exe"
    $first = Join-Path $data "source.$Ext.json"
    $second = Join-Path $data "revision.$Ext.json"
    $copy = Join-Path $data "copy.$Ext.json"
    $steps = @($Edit,'wait:350','press:doc-menu','press:doc-save-as',"choose:$first",'wait:650',
        'read:doc-name','press:doc-menu','press:doc-save-as',"choose:$second",'wait:650',
        'press:doc-menu','press:doc-copy',"choose:$copy",'wait:650','read:doc-name',
        'press:doc-menu','press:doc-close','wait:350','press:doc-menu','press:doc-open',"choose:$first",'wait:650','read:doc-name')
    $result = @(& $run -Data $data -Exe $exe -Do $steps)
    if ($result.Count -ne 3 -or $result[0] -notlike "*source.$Ext.json*" -or $result[1] -notlike "*revision.$Ext.json*" -or $result[2] -notlike "*source.$Ext.json*") {
        throw "$Editor file association changed incorrectly ($result)"
    }
    $original = Get-Content -Raw $first | ConvertFrom-Json
    if ($Property) {
        $propVal = $original.$Property
        if ($null -eq $propVal -or ($propVal -is [array] -and !$propVal.Count)) { throw "$Editor file is missing $Property" }
    }
    if (@((Get-FileHash -LiteralPath @($first,$second,$copy)).Hash | Sort-Object -Unique).Count -ne 1) { throw "$Editor copy differs" }
    $reopen = @(& $run -Data $data -Exe $exe -With @($copy) -Do 'wait:500','read:doc-name')
    if ($reopen.Count -ne 1 -or $reopen[0] -notlike "*copy.$Ext.json*") { throw "$Editor could not reopen a copy ($reopen)" }
    "$Editor verified save as, copy, close, open and process restart"
}
try {
    $env:SUITE_LANG_DIR = (Resolve-Path "$PSScriptRoot\..\crates\lang\words").Path
    # Give the native picker an isolated starting folder even before the file name is filled in.
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $paths = @{raw='raw';build='build';scenes='raw/scenes';surfaces='raw/surfaces';vectors='raw/vectors';audio='raw/audio';motion='raw/motion';plans='raw/plans';codex='raw/codex';ai_staging='.aversum/staging'}
    foreach ($folder in $paths.Values) {
        New-Item -ItemType Directory -Force -Path (Join-Path $data $folder) | Out-Null
    }
    $studio = @{schema_version=1;id='files';name='File tests';engine='Gravora Engine';created_unix=0;updated_unix=0;assets=@();paths=$paths}
    [IO.File]::WriteAllText("$data/studio.json", ($studio | ConvertTo-Json -Depth 6), $utf8)
    [IO.File]::WriteAllText("$data/aversum-creative-project.json", ($data | ConvertTo-Json), $utf8)
    Test-CreativeFiles glifora vector press:add-rect paths
    Test-CreativeFiles plandra plan press:add-room rooms
    Test-CreativeFiles tablen codex press:add-tbl tables
    Test-CreativeFiles cromel surface 'click:@sl-exp:45,10' grade
    Test-CreativeFiles ondel audio press:add-trk tracks
    Test-CreativeFiles kadrel motion press:add-clip clips
    Test-CreativeFiles skendor scene press:add-node nodes
} finally {
    $env:SUITE_DATA_DIR = $oldData
    $env:SUITE_LANG_DIR = $oldLang
    "Test files in $data"
}
