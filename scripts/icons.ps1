# Draws the program icons of the suite's apps: a Lucide glyph on the neutral tile that the logo also uses.
# Run it after changing a glyph or the tile. The results are kept in crates\apps\assets. With -Only, just the icon of that program.
param([string]$Only)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationCore, WindowsBase
$Root = Split-Path $PSScriptRoot
$Glyphs = Join-Path $Root 'crates\rf-ui\assets\icons'
$Out = Join-Path $Root 'crates\apps\assets'
$Apps = [ordered]@{}
foreach ($line in [IO.File]::ReadAllLines((Join-Path $Root 'crates\apps\programs.txt')) -notmatch '^#') {
    $cells = $line.Split('|').Trim(); if ($cells.Count -eq 5 -and (-not $Only -or $cells[0] -eq $Only)) { $Apps[$cells[0]] = $cells[3] }
}
if ($Only -and -not $Apps.Count) { throw "no program $Only in programs.txt" }
$Sides = 16, 20, 24, 32, 40, 48, 64, 256
$inv = [Globalization.CultureInfo]::InvariantCulture

function Get-Brush([string]$hex) { New-Object Windows.Media.SolidColorBrush ([Windows.Media.ColorConverter]::ConvertFromString($hex)) }
function Get-Number($node, [string]$name, [double]$default = 0) {
    $v = $node.GetAttribute($name); if ($v) { [double]::Parse($v, $inv) } else { $default }
}

# The shapes that Lucide uses. Anything else stops the script instead of leaving a hole in an icon.
function Get-Shapes([string]$name) {
    $svg = [xml][IO.File]::ReadAllText("$Glyphs\$name.svg")
    foreach ($n in $svg.DocumentElement.ChildNodes | Where-Object NodeType -eq 'Element') {
        switch ($n.LocalName) {
            'path' { [Windows.Media.Geometry]::Parse($n.GetAttribute('d')) }
            'circle' {
                $r = Get-Number $n 'r'
                New-Object Windows.Media.EllipseGeometry (New-Object Windows.Point (Get-Number $n 'cx'), (Get-Number $n 'cy')), $r, $r
            }
            'rect' {
                $r = Get-Number $n 'rx'
                $box = New-Object Windows.Rect (Get-Number $n 'x'), (Get-Number $n 'y'), (Get-Number $n 'width'), (Get-Number $n 'height')
                New-Object Windows.Media.RectangleGeometry $box, $r, $r
            }
            'line' {
                New-Object Windows.Media.LineGeometry (New-Object Windows.Point (Get-Number $n 'x1'), (Get-Number $n 'y1')), (New-Object Windows.Point (Get-Number $n 'x2'), (Get-Number $n 'y2'))
            }
            default { throw "$name.svg has a <$($n.LocalName)>" }
        }
    }
}

function Get-Png($shapes, [int]$side) {
    $visual = New-Object Windows.Media.DrawingVisual
    $dc = $visual.RenderOpen()
    $edge = $side * 0.03; $box = New-Object Windows.Rect $edge, $edge, ($side - 2 * $edge), ($side - 2 * $edge)
    $dc.DrawRoundedRectangle((Get-Brush '#242426'), $null, $box, $side * 0.24, $side * 0.24)
    # The glyph takes more of a small tile, and its line never gets thinner than a pixel and a quarter.
    $share = if ($side -le 24) { 0.72 } else { 0.58 }
    $k = $side * $share / 24; $at = $side * (1 - $share) / 2
    $pen = New-Object Windows.Media.Pen (Get-Brush '#F4F4F5'), ([Math]::Max(1.75, 1.25 / $k))
    $pen.StartLineCap = 'Round'; $pen.EndLineCap = 'Round'; $pen.LineJoin = 'Round'
    $dc.PushTransform((New-Object Windows.Media.MatrixTransform $k, 0, 0, $k, $at, $at))
    foreach ($s in $shapes) { $dc.DrawGeometry($null, $pen, $s) }
    $dc.Pop(); $dc.Close()
    $picture = New-Object Windows.Media.Imaging.RenderTargetBitmap $side, $side, 96, 96, ([Windows.Media.PixelFormats]::Pbgra32)
    $picture.Render($visual)
    $png = New-Object Windows.Media.Imaging.PngBitmapEncoder; $png.Frames.Add([Windows.Media.Imaging.BitmapFrame]::Create($picture))
    $m = New-Object IO.MemoryStream; $png.Save($m); , $m.ToArray()
}

New-Item -ItemType Directory -Force $Out | Out-Null
foreach ($app in $Apps.Keys) {
    $shapes = @(Get-Shapes $Apps[$app])
    $pngs = @(foreach ($side in $Sides) { , (Get-Png $shapes $side) })
    $m = New-Object IO.MemoryStream; $w = New-Object IO.BinaryWriter $m
    $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$Sides.Count); $pos = 6 + 16 * $Sides.Count
    for ($i = 0; $i -lt $Sides.Count; $i++) {
        $s = [byte]($Sides[$i] % 256)
        $w.Write($s); $w.Write($s); $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]32)
        $w.Write([uint32]$pngs[$i].Length); $w.Write([uint32]$pos); $pos += $pngs[$i].Length
    }
    foreach ($p in $pngs) { $w.Write([byte[]]$p) }
    $w.Flush(); [IO.File]::WriteAllBytes("$Out\$app.ico", $m.ToArray())
    "$app.ico: $($m.Length) bytes"
}
