# Exercise actual windows, with a separate data directory and no installed project.
param([string]$Build = "$PSScriptRoot\..\target\fast")
$ErrorActionPreference = 'Stop'
$oldData = $env:SUITE_DATA_DIR
$oldLang = $env:SUITE_LANG_DIR
$root = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ("aversum-drafts-" + [guid]::NewGuid()))).FullName
$run = Join-Path $PSScriptRoot 'try-app.ps1'

function Test-EditorDraft([string]$Editor, [string[]]$Steps, [string]$Readout = 'status') {
    $exe = Join-Path $Build "$Editor.exe"
    $read = "read:$Readout"
    $start = @(& $run -Data $root -Exe $exe -ConfirmDraftClose -Do ($Steps + $read))
    $file = Join-Path $root "drafts\$Editor.json"
    if (!(Test-Path -LiteralPath $file)) { throw "$Editor did not save a draft" }
    $null = Get-Content -LiteralPath $file -Raw -Encoding UTF8 | ConvertFrom-Json
    $end = @(& $run -Data $root -Exe $exe -Do $read)
    if ($start.Count -ne 1 -or $end.Count -ne 1 -or $start[0] -cne $end[0]) {
        throw "$Editor did not restore its last edit ($start / $end)"
    }
    if ($Editor -eq 'tablen' -and $end[0] -notmatch '= 36$') { throw "Formula was not restored: $end" }
    "$Editor $end"
}

try {
    $env:SUITE_LANG_DIR = (Resolve-Path "$PSScriptRoot\..\crates\lang\words").Path
    Test-EditorDraft glifora @('press:add-rect','press:add-circle','press:undo')
    Test-EditorDraft plandra @('press:add-room','press:add-wall')
    Test-EditorDraft tablen @(
        'press:add-tbl','press:add-row-0',
        'press:cell-0-0-0','type:12','press:apply-cell',
        'press:cell-0-0-1','type:3','press:apply-cell',
        'press:cell-0-0-2','type:=base * mult','press:apply-cell','press:undo','press:redo'
    ) 'cell-0-0-2'
    Test-EditorDraft ondel @('press:add-trk','press:add-trk','press:undo')
    Test-EditorDraft kadrel @('press:add-clip','press:add-cap')
    Test-EditorDraft cromel @('click:@sl-exp:45,10')
    $file = Join-Path $root 'drafts\glifora.json'
    [IO.File]::WriteAllText($file, '{')
    $screen = & $run -Data $root -Exe "$Build\glifora.exe" -Do 'list'
    if (!($screen -match 'retry-draft') -or [IO.File]::ReadAllText($file) -cne '{') {
        throw 'Invalid draft was not protected'
    }
    'Invalid draft preserved'
} finally {
    $env:SUITE_DATA_DIR = $oldData
    $env:SUITE_LANG_DIR = $oldLang
    "Test files in $root"
}
