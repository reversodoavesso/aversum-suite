# Drives one program of the suite the way a screen reader does, with no mouse and without taking the screen, and photographs it.
#   scripts\try-app.ps1 -Exe target\fast\calculator.exe -Out shot.png -Do 'type:12*12','press:keys-23','wait:500'
# Steps: key:<code> (a virtual key code, such as 13 for Enter), in:<id> (go on in the window that has it), right:<id> (the right button), press:<id>, button:<id> (one whose id something else has too, as in a file dialog), type:<text> (into the first field), set:<id>=<text>, read:<id>, wait:<ms>, shot:<file>, run:<arguments> (start it a second time, to tell the first something), list.
# The pointer, by window messages and never the real mouse: click:<x>,<y>, dblclick:<x>,<y>, move:<x>,<y>, drag:<x1>,<y1>><x2>,<y2> (the left button, with moves on the way), mdrag:<x1>,<y1>><x2>,<y2> (the middle button), wheel:<x>,<y>,<notches> (up is positive; a notch is spread over some frames, so wait:300 before looking), down:<x>,<y> and up:<x>,<y> (the left button stays held through the move: and shot: steps between them, to photograph a drag half way). Points are pixels of the window's client area; after @<id>: they count from the top-left corner of that control, as in drag:@canvas:40,40>200,160.
# keydown:<code> and keyup:<code> hold a key between other steps, such as 32 for Space.
# Ctrl, Shift and Alt cannot be held this way: for every message the program asks the real keyboard which of them are down. A step that needs one needs a person.
# A control is found by its id, a field by its name too.
# The program keeps its data in a new empty folder, or in -Data, and is closed at the end.
param([Parameter(Mandatory)][string]$Exe, [string]$Out, [string[]]$Do = @(), [string[]]$With = @(), [string]$Data, [switch]$ConfirmDraftClose)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class TryApp {
  delegate bool Visit(IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Visit v, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr w, Visit v, IntPtr l);
  [DllImport("user32.dll")] static extern int GetWindowThreadProcessId(IntPtr w, out int pid);
  [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr w);
  [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr w);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr w, uint m, IntPtr wp, System.Text.StringBuilder text);
  [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr w, int id);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr w, System.Text.StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr w, uint m, IntPtr wp, string text);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr w, uint m, IntPtr wp, IntPtr lp);
  static string Class(IntPtr w) {
    var b = new System.Text.StringBuilder(128);
    GetClassName(w,b,128);
    return b.ToString();
  }
  public static string Seen="";
  public static bool Choose(int pid, string path) {
    bool done=false; Seen="";
    EnumWindows((dialog,l) => {
      int process;
      GetWindowThreadProcessId(dialog,out process);
      if (process != pid || Class(dialog)!="#32770" || !IsWindowVisible(dialog)) return true;
      IntPtr ok=GetDlgItem(dialog,1);
      if (ok==IntPtr.Zero) return true;
      int edits=0;
      EnumChildWindows(dialog,(w,unused) => {
        if (Class(w)=="Edit" && IsWindowVisible(w)) edits++;
        return true;
      }, IntPtr.Zero);
      EnumChildWindows(dialog,(w,unused) => {
        if (Class(w)=="Edit" || Class(w)=="ComboBox" || Class(w)=="ComboBoxEx32") Seen+=Class(w)+":"+GetDlgCtrlID(w)+":"+IsWindowVisible(w)+" ";
        // Modern pickers sometimes expose the combo as ID 0. Reject ambiguous edits.
        if (Class(w)=="Edit" && IsWindowVisible(w) &&
            (GetDlgCtrlID(w)==1148 || GetDlgCtrlID(GetParent(w))==1148 ||
             (edits==1 && GetDlgCtrlID(w)==1001 && Class(GetParent(w))=="ComboBox"))) {
          System.Threading.Thread.Sleep(400);
          // Replacing the selection notifies the picker of the edit. WM_SETTEXT alone
          // can leave the picker's internal file name at the original suggestion.
          SendMessage(w,0xB1,IntPtr.Zero,new IntPtr(-1));
          SendMessage(w,0xC2,new IntPtr(1),path);
          System.Threading.Thread.Sleep(200);
          var actual = new System.Text.StringBuilder(path.Length + 2);
          SendMessage(w,13,new IntPtr(actual.Capacity),actual);
          if (actual.ToString()==path)
            done=PostMessage(ok,0xF5,IntPtr.Zero,IntPtr.Zero);
        }
        return !done;
      }, IntPtr.Zero);
      return !done;
    },IntPtr.Zero);
    return done;
  }
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Rr, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint how);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern bool ScreenToClient(IntPtr h, ref P p);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref P p);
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
    # The points of "x,y>x,y" in client pixels, each with the numbers that follow its two. "@id:" counts them from that control's corner.
    function Spots([string]$text) {
        $from = New-Object TryApp+P
        if ($text.StartsWith('@')) {
            $id, $text = $text.Substring(1) -split ':', 2
            $b = (Find $id).Current.BoundingRectangle; $from.X = $b.X; $from.Y = $b.Y; [void][TryApp]::ScreenToClient($at, [ref]$from)
        }
        foreach ($one in $text -split '>') {
            $n = @($one -split ',' | ForEach-Object { [int]$_ }); if ($n.Count -lt 2) { throw "no point in $one" }
            [pscustomobject]@{ X = $from.X + $n[0]; Y = $from.Y + $n[1]; More = @($n | Select-Object -Skip 2) }
        }
    }
    function Spot-Word($q) { [IntPtr](((([int64]$q.Y) -band 0xFFFF) -shl 16) -bor (([int64]$q.X) -band 0xFFFF)) }
    function Mouse([uint32]$message, [int]$held, $q) { [void][TryApp]::PostMessage($at, $message, [IntPtr]$held, (Spot-Word $q)) }
    # $down is the message of the button going down, the one after it is its release, and $held is its flag in the moves between.
    function Drag([string]$what, [uint32]$down, [int]$held) {
        $ends = @(Spots $what); if ($ends.Count -ne 2) { throw "a drag goes from one point to another: $what" }
        $a, $b = $ends; Mouse 0x200 0 $a; Mouse $down $held $a
        $n = [Math]::Max(4, [Math]::Min(40, [int]([Math]::Max([Math]::Abs($b.X - $a.X), [Math]::Abs($b.Y - $a.Y)) / 12)))
        for ($i = 1; $i -le $n; $i++) {
            Mouse 0x200 $held ([pscustomobject]@{ X = [int]($a.X + ($b.X - $a.X) * $i / $n); Y = [int]($a.Y + ($b.Y - $a.Y) * $i / $n) })
            Start-Sleep -Milliseconds 12
        }
        Mouse ($down + 1) 0 $b
    }
    $held = 0
    foreach ($step in $Do) {
        $verb, $what = $step -split ':', 2
        switch ($verb) {
            'click' { $q = @(Spots $what)[0]; Mouse 0x200 0 $q; Mouse 0x201 1 $q; Mouse 0x202 0 $q }
            'dblclick' { $q = @(Spots $what)[0]; Mouse 0x200 0 $q; foreach ($n in 1, 2) { Mouse 0x201 1 $q; Mouse 0x202 0 $q } }
            'move' { Mouse 0x200 $held @(Spots $what)[0] }
            'down' { $q = @(Spots $what)[0]; Mouse 0x200 0 $q; Mouse 0x201 1 $q; $held = 1 }
            'up' { Mouse 0x202 0 @(Spots $what)[0]; $held = 0 }
            'drag' { Drag $what 0x201 1 }
            'mdrag' { Drag $what 0x207 0x10 }
            'wheel' {
                $q = @(Spots $what)[0]; if ($q.More.Count -ne 1) { throw "wheel takes x,y,notches: $what" }
                # This one message carries the place in pixels of the screen.
                $s = New-Object TryApp+P; $s.X = $q.X; $s.Y = $q.Y; [void][TryApp]::ClientToScreen($at, [ref]$s)
                [void][TryApp]::PostMessage($at, 0x20A, [IntPtr]([int64]$q.More[0] * 120 * 65536), (Spot-Word $s))
            }
            'keydown' { [void][TryApp]::PostMessage($at, 0x100, [IntPtr][int]$what, [IntPtr]1) }
            'keyup' { [void][TryApp]::PostMessage($at, 0x101, [IntPtr][int]$what, [IntPtr]0xC0000001L) }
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
            'choose' {
                $path = [IO.Path]::GetFullPath($what)
                $base = (Resolve-Path $Data).Path.TrimEnd('\') + '\'
                if (!$path.StartsWith($base,[StringComparison]::OrdinalIgnoreCase)) { throw 'choose requires a path in the isolated test directory' }
                for ($n = 0; $n -lt 50; $n++) {
                    if ([TryApp]::Choose($p.Id,$path)) { break }
                    Start-Sleep -Milliseconds 100
                }
                if ($n -ge 50) { throw "No active file dialog in the test process $([TryApp]::Seen)" }
            }
            'button' { $win.FindFirst($All, (New-Object Windows.Automation.AndCondition (New-Object Windows.Automation.PropertyCondition $A::AutomationIdProperty, $what), (New-Object Windows.Automation.PropertyCondition $A::ControlTypeProperty, ([Windows.Automation.ControlType]::Button)))).GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke() }
            'press' {
                $e = Find $what; $way = $null
                # File commands stay disabled until the previous background operation settles.
                for ($attempt = 0; $attempt -lt 40 -and !$e.Current.IsEnabled; $attempt++) {
                    Start-Sleep -Milliseconds 100
                    $e = Find $what
                }
                if (!$e.Current.IsEnabled) { throw "$what is still disabled" }
                if ($e.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$way)) { $way.Invoke() }
                elseif ($e.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$way)) { $way.Expand() }
                elseif ($e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$way)) { $way.Toggle() }
                elseif ($e.TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern, [ref]$way)) { $way.Select() }
                else { throw "$what has no press action ($($e.Current.ControlType.ProgrammaticName))" }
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
    if (-not $p.HasExited) {
        [void]$p.CloseMainWindow()
        if ($ConfirmDraftClose) {
            for ($attempt = 0; $attempt -lt 3 -and -not $p.WaitForExit(1200); $attempt++) {
                $p.Refresh()
                if ($p.MainWindowHandle -eq [IntPtr]::Zero) { continue }
                $win = $A::FromHandle($p.MainWindowHandle)
                try {
                    # Explicitly discard the unsaved native file in this isolated draft test.
                    $button = Find 'doc-unsaved-confirm'
                    $button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
                    if ($p.WaitForExit(2000)) { break }
                } catch {
                    if ($attempt -eq 2) { Write-Warning $_ }
                }
            }
        }
        if (-not $p.WaitForExit(5000)) { $p.Kill(); 'it did not close by itself' }
    }
    if ($own) { Remove-Item -Recurse -Force $Data }
}
