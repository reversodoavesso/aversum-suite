# Exercise the shared file menu, project, approval storage and actual transfer receiver.
param([string]$Build = "$PSScriptRoot\..\target\fast", [string]$Evidence)
$ErrorActionPreference = 'Stop'
$oldData = $env:SUITE_DATA_DIR
$oldLang = $env:SUITE_LANG_DIR
$data = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ("aversum-ui-" + [guid]::NewGuid()))).FullName
$root = Join-Path $data project
$run = Join-Path $PSScriptRoot 'try-app.ps1'
if (!$Evidence) { $Evidence = Join-Path $data evidence }
$Evidence = (New-Item -ItemType Directory -Force -Path $Evidence).FullName
function Invoke-CreativeWindow([string]$Editor, [string[]]$Steps, [string]$Shot, [string[]]$Launch = @(), [switch]$Dirty) {
    $extra = @{}
    if ($Shot) { $extra.Out = Join-Path $Evidence "$Shot.png" }
    $result = @(& $run -Exe (Join-Path $Build "$Editor.exe") -Data $data -Do $Steps -With $Launch -ConfirmDraftClose:$Dirty @extra)
    if ($result -match 'did not close') { throw "$Editor failed to close" }
    $result
}
function Write-Utf8NoBom([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText($Path, $Text, (New-Object Text.UTF8Encoding $false))
}
try {
    $env:SUITE_LANG_DIR = (Resolve-Path "$PSScriptRoot\..\crates\lang\words").Path
    $paths = @{raw='raw';build='build';scenes='raw/scenes';surfaces='raw/surfaces';vectors='raw/vectors';audio='raw/audio';motion='raw/motion';plans='raw/plans';codex='raw/codex';ai_staging='.aversum/staging'}
    foreach ($folder in ($paths.Values + @('.aversum/handoff'))) {
        New-Item -ItemType Directory -Force -Path (Join-Path $root $folder) | Out-Null
    }
    Write-Utf8NoBom "$data/style.json" '{"theme":"vidro","material":"solid","clear":0,"stamp":1}'
    Write-Utf8NoBom "$data/aversum-creative-project.json" ($root | ConvertTo-Json)
    Write-Utf8NoBom "$root/studio.json" (@{schema_version=1;id='demo';name='Estúdio';engine='Gravora Engine';created_unix=0;updated_unix=0;assets=@();paths=$paths} | ConvertTo-Json -Depth 6)
    Write-Utf8NoBom "$root/raw/vectors/mark.svg" '<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="150" height="120" fill="#168595"/></svg>'
    $menu = Invoke-CreativeWindow glifora @('press:asset-browser','wait:600','press:asset-row-0','wait:500',"shot:$Evidence/library.png",'press:doc-menu','list','wait:300',"shot:$Evidence/file.png",'press:doc-actions-confirm')
    foreach ($id in 'doc-open','doc-save','doc-save-all','doc-save-as','doc-copy','doc-import','doc-export','doc-reload','doc-history','doc-recover','doc-properties','doc-inbox') {
        if (!($menu -match $id)) { throw "Missing $id" }
    }
    $asset = (Get-Content -Raw "$root/studio.json" | ConvertFrom-Json).assets[0]
    if (!$asset.id -or $asset.source_rel -ne 'raw/vectors/mark.svg') { throw 'Unregistered SVG' }
    $ticket = "$root/.aversum/handoff/demo.json"
    Write-Utf8NoBom $ticket (@{id='demo';from='skendor';to='glifora';asset_id=$asset.id;action='edit';payload_json='{}';status='pending';created_unix=1} | ConvertTo-Json)
    Invoke-CreativeWindow glifora @('wait:400','read:status') 'transfer' @('--handoff','demo',$root) -Dirty
    if ((Get-Content -Raw $ticket | ConvertFrom-Json).status -ne 'completed') { throw 'Unfinished transfer' }
    if (!(Get-Content -Raw "$root/.aversum/drafts/glifora.json" | ConvertFrom-Json).paths.Count) { throw 'SVG was not presented as an editable shape' }
    Invoke-CreativeWindow skendor @('press:add-node','wait:400','press:build','wait:900','read:status') 'skendor'
    if (!(Get-Content -Raw "$root/raw/scenes/main.scene.json" | ConvertFrom-Json).nodes.Count) { throw 'Missing scene node' }
    $scene = Invoke-CreativeWindow skendor @('list')
    if (!($scene -match 'node-0')) { throw 'Scene did not reopen' }
    Invoke-CreativeWindow ignera @('type:Harbor concept','press:ig-new','wait:400','read:status') 'ignera'
    $queue = Invoke-CreativeWindow ignera @('list')
    if (!($queue -match 'pr-0')) { throw 'Queue did not reopen' }

    # Plandra -> Skendor floorplan reference handoff.
    Write-Utf8NoBom "$root/raw/plans/hall.plan.json" '{"title":"Hall","snap_grid_m":0.5,"layers":["rooms"],"walls":[],"rooms":[{"id":"r1","label":"Main","origin":{"x":0,"y":0},"width_m":5,"depth_m":4}],"openings":[],"dimensions":[],"roads":[],"fixtures":[]}'
    Invoke-CreativeWindow skendor @('press:scan','wait:600')
    $planAsset = ((Get-Content -Raw "$root/studio.json" | ConvertFrom-Json).assets | Where-Object { $_.source_rel -eq 'raw/plans/hall.plan.json' }) | Select-Object -First 1
    if (!$planAsset) { throw 'Unregistered floorplan' }
    $planTicket = "$root/.aversum/handoff/plan-ref.json"
    Write-Utf8NoBom $planTicket (@{id='plan-ref';from='plandra';to='skendor';asset_id=$planAsset.id;action='reference';payload_json='{}';status='pending';created_unix=2} | ConvertTo-Json)
    Invoke-CreativeWindow skendor @('wait:900','read:status','read:doc-name') '' @('--handoff','plan-ref',$root) -Dirty
    if ((Get-Content -Raw $planTicket | ConvertFrom-Json).status -ne 'completed') { throw 'Unfinished floorplan reference transfer' }
    $skDraft = Get-Content -Raw "$root/.aversum/drafts/skendor.json" | ConvertFrom-Json
    if (!($skDraft.nodes | Where-Object { $_.asset_id -eq $planAsset.id })) { throw 'Skendor did not reference floorplan asset' }

    # Tablen -> Kadrel dialogue script reference handoff.
    Write-Utf8NoBom "$root/raw/codex/intro.codex.json" '{"title":"Intro","tables":[],"dialogues":[{"id":"d1","speaker":"Captain","line":"Land ahead."}]}'
    Invoke-CreativeWindow skendor @('press:scan','wait:600') -Dirty
    $codexAsset = ((Get-Content -Raw "$root/studio.json" | ConvertFrom-Json).assets | Where-Object { $_.source_rel -eq 'raw/codex/intro.codex.json' }) | Select-Object -First 1
    if (!$codexAsset) { throw 'Unregistered codex' }
    $codexTicket = "$root/.aversum/handoff/codex-ref.json"
    Write-Utf8NoBom $codexTicket (@{id='codex-ref';from='tablen';to='kadrel';asset_id=$codexAsset.id;action='reference';payload_json='{}';status='pending';created_unix=3} | ConvertTo-Json)
    Invoke-CreativeWindow kadrel @('wait:900','read:status') 'kadrel' @('--handoff','codex-ref',$root) -Dirty
    if ((Get-Content -Raw $codexTicket | ConvertFrom-Json).status -ne 'completed') { throw 'Unfinished codex reference transfer' }
    $kdDraft = Get-Content -Raw "$root/.aversum/drafts/kadrel.json" | ConvertFrom-Json
    if (!$kdDraft.scripts.$($codexAsset.id)) { throw 'Kadrel did not receive dialogue script reference' }
    'Creative window checks passed'
} finally {
    $env:SUITE_DATA_DIR = $oldData
    $env:SUITE_LANG_DIR = $oldLang
    "Evidence in $Evidence"
    "Isolated data in $data"
}
