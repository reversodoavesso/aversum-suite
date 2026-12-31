# Exercise real agent pipes with isolated data and explicit editor PIDs. Never answer a consent dialog.
param([string]$Build = "$PSScriptRoot\..\target\fast",
      [ValidateSet('glifora','cromel','skendor','plandra','tablen','kadrel','ondel','ignera')]
      [string[]]$Editors = @('glifora','cromel','skendor','plandra','tablen','kadrel','ondel','ignera'))
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$seq = 0
$utf8 = New-Object System.Text.UTF8Encoding($false)
function Start-TestProgram([string]$Name, [switch]$Pipe) {
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = (Resolve-Path (Join-Path $Build "$Name.exe")).Path
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['SUITE_DATA_DIR'] = $data
    $start.EnvironmentVariables['SUITE_LANG_DIR'] = (Resolve-Path "$PSScriptRoot\..\crates\lang\words").Path
    if ($Pipe) {
        $start.RedirectStandardInput = $true
        $start.RedirectStandardOutput = $true
        $start.StandardOutputEncoding = $utf8
        $start.CreateNoWindow = $true
    }
    [System.Diagnostics.Process]::Start($start)
}
function Set-TestAccess([bool]$On, [bool]$Contents) {
    $settings = @{}
    $settings[$editor] = @{ on = $On; contents = $Contents }
    [IO.File]::WriteAllText((Join-Path $data 'agents.json'), ($settings | ConvertTo-Json), $utf8)
}
function Invoke-TestTool([string]$Tool, [hashtable]$Params, [string]$Failure = '') {
    $script:seq++
    $request = @{ jsonrpc='2.0'; id=$script:seq; method='tools/call'; params=@{name=$Tool; arguments=$Params} }
    $agent.StandardInput.WriteLine(($request | ConvertTo-Json -Depth 16 -Compress))
    $pending = $agent.StandardOutput.ReadLineAsync()
    if (!$pending.Wait(20000) -or !$pending.Result) { throw "$editor $Tool timed out or exited" }
    $reply = $pending.Result | ConvertFrom-Json
    if ($reply.id -ne $script:seq -or !$reply.result) { throw "Invalid $Tool reply" }
    $message = $reply.result.content[0].text
    if ($Failure) {
        if (!$reply.result.isError -or $message -notmatch $Failure -or $reply.result.content.Count -ne 1) {
            throw "$editor $Tool expected $Failure, received $message"
        }
        return
    }
    if ($reply.result.isError) { throw "$editor $Tool $message" }
    return $reply.result
}
function Assert-TestImage($Result, [switch]$Screen, [int]$Limit = 256) {
    $block = $Result.content[1]
    if ($block.type -ne 'image' -or $block.mimeType -ne 'image/png') { throw "$editor missing PNG" }
    $stream = [IO.MemoryStream]::new([Convert]::FromBase64String($block.data))
    try {
        $bitmap = [Drawing.Bitmap]::new($stream)
        try {
            if ([Math]::Max($bitmap.Width, $bitmap.Height) -gt $Limit) { throw "$editor oversized PNG" }
            if ($bitmap.RawFormat.Guid -ne [Drawing.Imaging.ImageFormat]::Png.Guid) { throw "$editor invalid format" }
            if ($Screen) {
                $colors = @{}
                for ($y=0; $y -lt $bitmap.Height; $y+=4) {
                    for ($x=0; $x -lt $bitmap.Width; $x+=4) {
                        $colors[$bitmap.GetPixel($x,$y).ToArgb()] = $true
                    }
                }
                if ($colors.Count -lt 8) { throw "$editor window capture appears blank" }
            }
        } finally { $bitmap.Dispose() }
    } finally { $stream.Dispose() }
}
foreach ($editor in $Editors) {
    $data = (New-Item -ItemType Directory -Path (Join-Path $env:TEMP ("aversum-mcp-" + [guid]::NewGuid()))).FullName
    $app = $agent = $null
    try {
        Set-TestAccess $true $false
        if ($editor -eq 'ignera') {
            $staging = New-Item -ItemType Directory -Path (Join-Path $data '.aversum/staging')
            $proposal = @{id='test'; source_app='ignera'; agent_name='local'; kind='vector'; status='pending';
                target_rel_path='.aversum/staging/test.svg'; prompt='rectangle'; created_unix=0}
            [IO.File]::WriteAllText((Join-Path $staging.Parent.FullName 'approvals.json'),
                (@{proposals=@($proposal)} | ConvertTo-Json -Depth 5), $utf8)
            [IO.File]::WriteAllText((Join-Path $staging.FullName 'test.svg'),
                '<svg xmlns="http://www.w3.org/2000/svg" width="600" height="400"><rect width="500" height="300" fill="blue"/></svg>', $utf8)
        }
        $agent = Start-TestProgram agent -Pipe
        $app = Start-TestProgram $editor
        $target = @{app=$editor; window=$app.Id}
        for ($i = 0; $i -lt 100; $i++) {
            if ($app.HasExited) { throw "$editor exited with $($app.ExitCode)" }
            $list = Invoke-TestTool apps @{}
            $windows = ($list.content[0].text | ConvertFrom-Json).data.apps[0].windows
            if ($windows -contains $app.Id) { break }
            Start-Sleep -Milliseconds 150
        }
        if ($windows -notcontains $app.Id) { throw "$editor has no isolated agent pipe" }
        Start-Sleep -Milliseconds 900
        $read = if ($editor -eq 'ignera') { 'list-proposals' } else { 'get-doc' }
        $query = $target + @{command=$read}
        $preview = $target + @{command='render-preview'; with=@{max_size=256}}
        $denied = ((Invoke-TestTool commands $target).content[0].text | ConvertFrom-Json).data
        $private = @(Get-Content "$PSScriptRoot/../crates/apps/commands.txt" | ForEach-Object {
            if ($_ -match "^$editor\.([a-z-]+) .+, private$") { $Matches[1] }
        })
        if ($private.Count -lt 2) { throw "$editor missing content declarations" }
        foreach ($name in $private) {
            $entry = $denied | Where-Object { $_.name -eq $name }
            if ($entry.refused -ne 'contents-off') { throw "$editor.$name exposed without consent" }
        }
        Invoke-TestTool run $query 'contents-off'
        Invoke-TestTool run $preview 'contents-off'
        Invoke-TestTool screenshot $target 'contents-off'
        Set-TestAccess $true $true
        $catalog = ((Invoke-TestTool commands $target).content[0].text | ConvertFrom-Json).data
        foreach ($entry in $catalog) {
            if ($entry.refused) { throw "$editor.$($entry.name) unexpectedly refused" }
            if ($entry.level -in 'reaches','destructive' -and !$entry.asks) { throw "$editor missing consent for $($entry.name)" }
        }
        $before = (Invoke-TestTool run $query).content[0].text
        if ($editor -eq 'ignera') {
            Invoke-TestTool run $preview 'proposal not found'
            $preview.with.id = 'test'
        }
        Assert-TestImage (Invoke-TestTool run $preview)
        if ((Invoke-TestTool run $query).content[0].text -ne $before) { throw "$editor preview changed state" }
        Assert-TestImage (Invoke-TestTool screenshot ($target + @{max_size=256})) -Screen
        Invoke-TestTool screenshot @{app=$editor; window=4294967295} 'no window'
        if ($editor -eq 'glifora') {
            $batch = @{ops=@(@{op='add-rect'; x=12; y=12; w=40; h=32}); preview=$true}
            $bad = $batch + @{preview_opts=@{region=@{x=-10; y=0; width=1; height=1}}}
            Invoke-TestTool run ($target + @{command='batch'; with=$bad}) 'batch not applied'
            if ((Invoke-TestTool run $query).content[0].text -ne $before) { throw 'Failed batch changed state' }
            $batch.preview_opts = @{max_size=256}
            Assert-TestImage (Invoke-TestTool run ($target + @{command='batch'; with=$batch}))
            $edited = ((Invoke-TestTool run $query).content[0].text | ConvertFrom-Json).data
            if ($edited.counts.paths -ne 1) { throw 'Missing rectangle' }
            foreach ($action in 'remove-path','remove-layer','clear') {
                $example = ($catalog | Where-Object { $_.name -eq $action }).example
                $null = Invoke-TestTool run ($target + @{command=$action; with=$example})
                $removed = ((Invoke-TestTool run $query).content[0].text | ConvertFrom-Json).data
                if ($removed.counts.paths -ne 0) { throw "$action did not remove the rectangle" }
                $null = Invoke-TestTool run ($target + @{command='undo'})
                $again = ((Invoke-TestTool run $query).content[0].text | ConvertFrom-Json).data
                if ($again.counts.paths -ne 1 -or $again.paths[0].id -ne $edited.paths[0].id) { throw "$action lost the rectangle" }
            }
            $null = Invoke-TestTool run ($target + @{command='undo'})
            $restored = ((Invoke-TestTool run $query).content[0].text | ConvertFrom-Json).data
            if ($restored.counts.paths -ne 0) { throw 'Undo did not restore document' }
        } elseif ($editor -ne 'ignera') {
            $field = @{cromel='layers'; kadrel='clips'; plandra='rooms'; skendor='nodes'; tablen='dialogues'; ondel='tracks'}[$editor]
            $initial = ($before | ConvertFrom-Json).data.$field.Count
            if ($editor -eq 'ondel') {
                $null = Invoke-TestTool run ($target + @{command='add-track'; with=@{name='Voice'}})
            } else {
                $example = ($catalog | Where-Object { $_.name -eq 'batch' }).example
                $bad = @{ops=@($example.ops) + @(@{op='unknown-operation'})}
                Invoke-TestTool run ($target + @{command='batch'; with=$bad}) 'batch not applied'
                if ((Invoke-TestTool run $query).content[0].text -ne $before) { throw "$editor invalid batch changed state" }
                Assert-TestImage (Invoke-TestTool run ($target + @{command='batch'; with=$example})) -Limit 768
            }
            $after = (Invoke-TestTool run $query).content[0].text
            if (($after | ConvertFrom-Json).data.$field.Count -ne ($initial + 1)) { throw "$editor edit missing" }
            Assert-TestImage (Invoke-TestTool run $preview)
            if ((Invoke-TestTool run $query).content[0].text -ne $after) { throw "$editor populated preview changed state" }
            $null = Invoke-TestTool run ($target + @{command='undo'})
            $restored = ((Invoke-TestTool run $query).content[0].text | ConvertFrom-Json).data
            if ($restored.$field.Count -ne $initial) { throw "$editor undo failed" }
        }
        Set-TestAccess $false $true
        Invoke-TestTool screenshot $target '"kind":"off"'
    } finally {
        if ($agent) { $agent.StandardInput.Close(); [void]$agent.WaitForExit(3000); $agent.Dispose() }
        if ($app) {
            if (!$app.HasExited) {
                [void]$app.CloseMainWindow()
                if (!$app.WaitForExit(15000)) { Write-Warning "$editor test window $($app.Id) did not close" }
            }
            $app.Dispose()
        }
    }
    "$editor passed, isolated data in $data"
}
