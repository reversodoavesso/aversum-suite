# Bounded UI Automation measurements with generated SVG sources, no machine configuration changes.
param([string]$Build = "$PSScriptRoot\..\target\fast", [int]$Count = 3000)
$ErrorActionPreference = 'Stop'
if ($Count -lt 8) { throw 'At least eight sources required' }
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$data = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ("aversum-scale-" + [guid]::NewGuid()))).FullName
$root = Join-Path $data project
$oldData = $env:SUITE_DATA_DIR
$oldLang = $env:SUITE_LANG_DIR
$env:SUITE_DATA_DIR = $data
$env:SUITE_LANG_DIR = (Resolve-Path "$PSScriptRoot\..\crates\lang\words").Path
$A = [Windows.Automation.AutomationElement]
$all = [Windows.Automation.TreeScope]::Descendants
function Get-CreativeControl([string]$Id) {
    $condition = New-Object Windows.Automation.PropertyCondition $A::AutomationIdProperty,$Id
    $deadline = [Diagnostics.Stopwatch]::StartNew()
    while ($deadline.Elapsed.TotalSeconds -lt 90) {
        $e = $win.FindFirst($all, $condition)
        if ($e) { return $e }
        if ($app.HasExited) { throw "Application exited with $($app.ExitCode)" }
        Start-Sleep -Milliseconds 20
    }
    throw "No control $Id"
}
function Invoke-CreativeControl([string]$Id) {
    (Get-CreativeControl $Id).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
try {
    $paths = @{raw='raw';build='build';scenes='raw/scenes';surfaces='raw/surfaces';vectors='raw/vectors';audio='raw/audio';motion='raw/motion';plans='raw/plans';codex='raw/codex';ai_staging='.aversum/staging'}
    foreach ($folder in $paths.Values) { New-Item -ItemType Directory -Force -Path (Join-Path $root $folder) | Out-Null }
    $utf8 = New-Object Text.UTF8Encoding $false
    [IO.File]::WriteAllText("$data/aversum-creative-project.json", ($root | ConvertTo-Json), $utf8)
    [IO.File]::WriteAllText("$root/studio.json", (@{schema_version=1;id='scale';name='Scale';engine='Gravora Engine';created_unix=0;updated_unix=0;assets=@();paths=$paths} | ConvertTo-Json -Depth 6), $utf8)
    for ($i=0; $i -lt $Count; $i++) {
        $name = 'item-{0:d5}.svg' -f $i
        $color = '{0:x6}' -f (($i*9973) % 16777216)
        [IO.File]::WriteAllText("$root/raw/vectors/$name", ('<svg width="128" height="96"><rect width="100" height="80" fill="#' + $color + '"/></svg>'))
    }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $app = Start-Process -FilePath (Resolve-Path "$Build/glifora.exe").Path -PassThru
    while ($app.MainWindowHandle -eq [IntPtr]::Zero -and !$app.HasExited -and $clock.Elapsed.TotalSeconds -lt 45) { Start-Sleep -Milliseconds 20; $app.Refresh() }
    if ($app.HasExited) { throw "Startup failed $($app.ExitCode)" }
    $win = $A::FromHandle($app.MainWindowHandle)
    $null = Get-CreativeControl 'asset-browser'
    $launch = $clock.ElapsedMilliseconds
    $clock.Restart()
    Invoke-CreativeControl asset-browser
    $null = Get-CreativeControl asset-row-0
    $scan = $clock.ElapsedMilliseconds
    $app.Refresh()
    $memory = $app.WorkingSet64
    $clock.Restart()
    Invoke-CreativeControl asset-grid
    while ($clock.Elapsed.TotalSeconds -lt 30 -and @(Get-ChildItem "$root/.aversum/thumbnails" -Filter '*.png' -ErrorAction SilentlyContinue).Count -lt 8) {
        Start-Sleep -Milliseconds 10
    }
    $previews = $clock.ElapsedMilliseconds
    if (@(Get-ChildItem "$root/.aversum/thumbnails" -Filter '*.png').Count -lt 8) { throw 'Thumbnail timeout' }
    $field = $win.FindFirst($all,(New-Object Windows.Automation.PropertyCondition $A::ControlTypeProperty,([Windows.Automation.ControlType]::Edit)))
    $last = $Count - 1
    $clock.Restart()
    $field.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($name)
    $hit = Get-CreativeControl "asset-row-$last"
    $search = $clock.ElapsedMilliseconds
    if ($hit.Current.Name -ne $name) { throw "Wrong result $($hit.Current.Name)" }
    $clock.Restart()
    Invoke-CreativeControl doc-menu
    $null = Get-CreativeControl doc-save
    $menu = $clock.ElapsedMilliseconds
    Invoke-CreativeControl doc-actions-confirm
    $app.Refresh()
    [ordered]@{assets=$Count;launchMs=$launch;scanToRowsMs=$scan;workingSetBytes=$memory;peakWorkingSetBytes=$app.PeakWorkingSet64;eightThumbnailsMs=$previews;searchToRowMs=$search;menuMs=$menu} | ConvertTo-Json
} catch {
    Write-Warning "$($_.Exception.Message) $($_.ScriptStackTrace)"
    throw
} finally {
    if ($app -and !$app.HasExited) {
        $app.Refresh()
        [void]$app.CloseMainWindow()
        if (!$app.WaitForExit(5000)) { $app.Kill(); $app.WaitForExit(); throw 'Benchmark window did not close' }
        if ($app.ExitCode -ne 0) { throw "Benchmark exit $($app.ExitCode)" }
    }
    $env:SUITE_DATA_DIR = $oldData
    $env:SUITE_LANG_DIR = $oldLang
    Write-Verbose "Test files in $data"
}
