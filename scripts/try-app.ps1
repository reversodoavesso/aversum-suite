# Drives one program of the suite the way a screen reader does, with no mouse and without taking the screen, and photographs it.
#   scripts\try-app.ps1 -Exe target\fast\calculator.exe -Out shot.png -Do 'type:12*12','press:keys-23','wait:500'
# Steps: key:<code> (a virtual key code, such as 13 for Enter), in:<id> (go on in the window that has it), right:<id> (the right button), press:<id>, button:<id> (one whose id something else has too, as in a file dialog), type:<text> (into the first field), set:<id>=<text>, read:<id>, wait:<ms>, shot:<file>, run:<arguments> (start it a second time, to tell the first something), list.
# A control is found by its id, a field by its name too.
# The program keeps its data in a new empty folder, or in -Data, and is closed at the end.
param([Parameter(Mandatory)][string]$Exe, [string]$Out, [string[]]$Do = @(), [string[]]$With = @(), [string]$Data)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class TryApp {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Rr, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint how);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h, ref P p);
  [StructLayout(LayoutKind.Sequential)] public struct P { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
'@
[void][TryApp]::SetProcessDPIAware()
$own = -not $Data
if ($own) { $Data = Join-Path $env:TEMP "try-app-$PID" }
New-Item -ItemType Directory -Force $Data | Out-Null
$env:SUITE_DATA_DIR = $Data
$start = @{ FilePath = (Resolve-Path $Exe).Path; PassThru = $true }
if ($With) { $start.ArgumentList = $With | ForEach-Object { "`"$_`"" } }
$p = Start-Process @start
function Save-Shot([string]$file) {
    $r = New-Object TryApp+R; [void][TryApp]::GetWindowRect($script:at, [ref]$r)
    $b = New-Object Drawing.Bitmap ($r.Rr - $r.L), ($r.B - $r.T); $g = [Drawing.Graphics]::FromImage($b); $dc = $g.GetHdc()
    [void][TryApp]::PrintWindow($script:at, $dc, 2); $g.ReleaseHdc($dc); $b.Save($file); $g.Dispose(); $b.Dispose()
}
try {
    for ($i = 0; $i -lt 100 -and $p.MainWindowHandle -eq [IntPtr]::Zero; $i++) { Start-Sleep -Milliseconds 100; $p.Refresh(); if ($p.HasExited) { throw "it ended with $($p.ExitCode)" } }
    if ($p.MainWindowHandle -eq [IntPtr]::Zero) { throw 'no window' }
    Start-Sleep -Milliseconds 700
    $A = [Windows.Automation.AutomationElement]; $All = [Windows.Automation.TreeScope]::Descendants
    $script:at = $p.MainWindowHandle; $win = $A::FromHandle($at)
    function Find([string]$id) {
        $by = { param($p, $v) New-Object Windows.Automation.PropertyCondition $p, $v }
        $field = New-Object Windows.Automation.AndCondition (& $by $A::NameProperty $id), (& $by $A::ControlTypeProperty ([Windows.Automation.ControlType]::Edit))
        $or = New-Object Windows.Automation.OrCondition (& $by $A::AutomationIdProperty $id), $field
        for ($n = 0; $n -lt 20; $n++) {
            $e = $win.FindFirst($All, $or); if ($e) { return $e }
            Start-Sleep -Milliseconds 100
        }
        throw "no control is called $id"
    }
    function Set-Value($e, [string]$text) {
        $way = $null
        if ($e.TryGetCurrentPattern([Windows.Automation.RangeValuePattern]::Pattern, [ref]$way)) { $way.SetValue([double]::Parse($text, [Globalization.CultureInfo]::InvariantCulture)) }
        else { $e.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).SetValue($text) }
    }
    foreach ($step in $Do) {
        $verb, $what = $step -split ':', 2
        switch ($verb) {
            'in' {
                $mine = New-Object Windows.Automation.PropertyCondition $A::ProcessIdProperty, $p.Id; $named = New-Object Windows.Automation.PropertyCondition $A::AutomationIdProperty, $what; $hit = $null
                for ($n = 0; $n -lt 30 -and -not $hit; $n++) {
                    foreach ($w in $A::RootElement.FindAll([Windows.Automation.TreeScope]::Children, $mine)) { if ($w.FindFirst($All, $named)) { $hit = $w; break } }
                    if (-not $hit) { Start-Sleep -Milliseconds 100 }
                }
                if (-not $hit) { throw "no window has $what" }
                $win = $hit; $script:at = [IntPtr]$hit.Current.NativeWindowHandle
            }
            'right' {
                $b = (Find $what).Current.BoundingRectangle; $c = New-Object TryApp+P; $c.X = $b.X + $b.Width / 2; $c.Y = $b.Y + $b.Height / 2
                [void][TryApp]::ScreenToClient($at, [ref]$c); $l = [IntPtr]($c.Y * 65536 + $c.X)
                [void][TryApp]::PostMessage($at, 0x204, [IntPtr]2, $l); [void][TryApp]::PostMessage($at, 0x205, [IntPtr]0, $l)
            }
            'key' { [void][TryApp]::PostMessage($at, 0x100, [IntPtr][int]$what, [IntPtr]1); [void][TryApp]::PostMessage($at, 0x101, [IntPtr][int]$what, [IntPtr]0xC0000001L) }
            'button' { $win.FindFirst($All, (New-Object Windows.Automation.AndCondition (New-Object Windows.Automation.PropertyCondition $A::AutomationIdProperty, $what), (New-Object Windows.Automation.PropertyCondition $A::ControlTypeProperty, ([Windows.Automation.ControlType]::Button)))).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
            'press' {
                $e = Find $what; $way = $null
                if ($e.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$way)) { $way.Invoke() }
                elseif ($e.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$way)) { $way.Expand() }
                elseif ($e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$way)) { $way.Toggle() }
                else { $e.GetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern).Select() }
            }
            'type' { Set-Value ($win.FindFirst($All, (New-Object Windows.Automation.PropertyCondition $A::ControlTypeProperty, ([Windows.Automation.ControlType]::Edit)))) $what }
            'set' { $id, $text = $what -split '=', 2; Set-Value (Find $id) $text }
            'read' { "$what = $((Find $what).Current.Name)" }
            'run' { Start-Process $start.FilePath -ArgumentList $what -Wait }
            'wait' { Start-Sleep -Milliseconds ([int]$what) }
            'shot' { Save-Shot $what }
            'list' { foreach ($e in $win.FindAll($All, [Windows.Automation.Condition]::TrueCondition)) { '{0,-14} {1,-26} {2}' -f $e.Current.ControlType.ProgrammaticName.Replace('ControlType.', ''), $e.Current.AutomationId, $e.Current.Name } }
            default { throw "unknown step $step" }
        }
        Start-Sleep -Milliseconds 120
    }
    if ($Out) { Start-Sleep -Milliseconds 300; Save-Shot $Out }
    if ($p.HasExited) { throw "it ended with $($p.ExitCode)" }
} finally {
    if (-not $p.HasExited) { [void]$p.CloseMainWindow(); if (-not $p.WaitForExit(3000)) { $p.Kill(); 'it did not close by itself' } }
    if ($own) { Remove-Item -Recurse -Force $Data }
}
