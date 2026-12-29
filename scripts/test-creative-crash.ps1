# Verify forced crash recovery: edit, wait for draft flush, hard-kill process, verify recovery & stale temp cleanup.
param([string]$Build = "$PSScriptRoot\..\target\fast")
$ErrorActionPreference = 'Stop'
$oldData = $env:SUITE_DATA_DIR
$oldLang = $env:SUITE_LANG_DIR
$root = (New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ("aversum-crash-" + [guid]::NewGuid()))).FullName
$run = Join-Path $PSScriptRoot 'try-app.ps1'

function Test-CrashRecovery([string]$Editor, [string[]]$Steps, [string]$Readout = 'status') {
    $env:SUITE_DATA_DIR = $root
    $exe = (Resolve-Path (Join-Path $Build "$Editor.exe")).Path
    $draftPath = Join-Path $root "drafts\$Editor.json"

    # Launch editor, perform edits, wait for autosave draft, then hard-kill without graceful close.
    $p = Start-Process -FilePath $exe -PassThru
    try {
        for ($i = 0; $i -lt 100 -and $p.MainWindowHandle -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100; $p.Refresh() }
        if ($p.MainWindowHandle -eq [IntPtr]::Zero) { throw "$Editor window did not open" }
        Start-Sleep -Milliseconds 700
        Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
        $A = [Windows.Automation.AutomationElement]
        $All = [Windows.Automation.TreeScope]::Descendants
        $win = $A::FromHandle($p.MainWindowHandle)
        foreach ($step in $Steps) {
            $verb, $what = $step -split ':', 2
            if ($verb -eq 'press') {
                $cond = New-Object Windows.Automation.PropertyCondition $A::AutomationIdProperty, $what
                $el = $null
                for ($n = 0; $n -lt 25 -and !$el; $n++) { $el = $win.FindFirst($All, $cond); if (!$el) { Start-Sleep -Milliseconds 100 } }
                if (!$el) { throw "$Editor missing control $what" }
                $el.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
            } elseif ($verb -eq 'wait') {
                Start-Sleep -Milliseconds ([int]$what)
            }
            Start-Sleep -Milliseconds 120
        }
        # Wait until draft file exists and has flushed.
        for ($w = 0; $w -lt 30 -and !(Test-Path -LiteralPath $draftPath); $w++) { Start-Sleep -Milliseconds 100 }
        if (!(Test-Path -LiteralPath $draftPath)) { throw "$Editor did not persist draft before crash" }
        $cond = New-Object Windows.Automation.PropertyCondition $A::AutomationIdProperty, $Readout
        $before = $win.FindFirst($All, $cond).Current.Name
        # Plant a stale temp file (> 2h old) to verify cleanup on restart.
        $stale = Join-Path (Split-Path $draftPath) ".aversum-tmp-crash-stale"
        [IO.File]::WriteAllText($stale, "partial")
        (Get-Item -LiteralPath $stale).LastWriteTime = (Get-Date).AddHours(-2)
        # Hard-kill!
        Stop-Process -Id $p.Id -Force
        Start-Sleep -Milliseconds 400
    } finally {
        if (!$p.HasExited) { Stop-Process -Id $p.Id -Force }
    }

    # Restart and verify recovered state + stale temp cleaned.
    $after = @(& $run -Data $root -Exe $exe -Do "wait:500", "read:$Readout")
    if ($after.Count -ne 1 -or $after[0] -ne "$Readout = $before") {
        throw "$Editor did not recover after hard crash: before='$before' after='$after'"
    }
    if (Test-Path -LiteralPath $stale) {
        throw "$Editor did not clean stale temp file after crash"
    }
    "$Editor crash recovery OK ($before)"
}

try {
    $env:SUITE_LANG_DIR = (Resolve-Path "$PSScriptRoot\..\crates\lang\words").Path
    Test-CrashRecovery glifora @('press:add-rect','wait:400')
    Test-CrashRecovery plandra @('press:add-room','press:add-wall','wait:400')
    Test-CrashRecovery ondel   @('press:add-trk','wait:400')
    Test-CrashRecovery kadrel  @('press:add-clip','wait:400')
    'All crash recovery checks passed'
} finally {
    $env:SUITE_DATA_DIR = $oldData
    $env:SUITE_LANG_DIR = $oldLang
    "Crash test files in $root"
}
