param([string]$Root, [string]$Originals, [string]$Name)
# Puts our own name and logo on everything people see. It always starts from the originals kept in
# $Originals, so it can run again with another name. $Name is the suite; the app is "$Name Files".
$ErrorActionPreference = 'Stop'
$utf8 = New-Object Text.UTF8Encoding($false)
if ($Name -notmatch '^[\p{L}\p{N} ]{2,16}$') { throw 'invalid name' }
$App = "$Name Files"; $AppPt = "$Name Arquivos"; $Exe = "$Name.exe"

function Get-Original([string]$rel) {
    $kept = Join-Path $Originals $rel
    if (-not (Test-Path $kept)) {
        New-Item -ItemType Directory -Force (Split-Path $kept) | Out-Null
        Copy-Item (Join-Path $Root $rel) $kept
    }
    [IO.File]::ReadAllText($kept)
}
function Set-Text([string]$rel, [string]$text) {
    $target = Join-Path $Root $rel
    if ([IO.File]::ReadAllText($target) -cne $text) { [IO.File]::WriteAllText($target, $text, $utf8) }
}

# 1. Translations (keys are numbers, so only the texts change)
$features = [ordered]@{ HyperGlass = 'Vidro'; HyperSearch = 'Busca'; DirectLook = 'Espiar'; HyperTask = 'Tarefas'; HyperIsland = 'Ilha'; HyperMouse = 'Mouse'; Ferry = 'Travessia' }
# Names written straight in the code: a plain English key, with its Portuguese text added to the pt files
$keys = [ordered]@{ 'Peek' = 'Espiar'; 'Quick find' = 'Busca'; 'Nearby share' = 'Travessia'; 'Glass' = 'Vidro' }
function Get-KeyId([string]$key) {
    # FNV-1a 32, as `key_id` in rf-i18n
    [uint64]$h = 0x811C9DC5L
    foreach ($b in [Text.Encoding]::UTF8.GetBytes($key)) { $h = (($h -bxor $b) * 16777619) % 4294967296 }
    $h.ToString('x8')
}
$total = 0
foreach ($f in Get-ChildItem "$Root\crates\rf-app\locales" -Filter *.json) {
    if ($f.Name.StartsWith('_')) { continue }
    $rel = "crates\rf-app\locales\$($f.Name)"
    $t = Get-Original $rel
    $total += ([regex]::Matches($t, '(?i)suitefiles')).Count
    $t = [regex]::Replace([regex]::Replace($t, '(?i)suitefiles\.exe', $Exe), '(?i)suitefiles', $(if ($f.Name -like 'pt-*') { $AppPt } else { $App }))
    if ($f.Name -like 'pt-*') { foreach ($k in $features.Keys) { $t = $t.Replace($k, $features[$k]) }
        $extra = ($keys.Keys | ForEach-Object { "`"$(Get-KeyId $_)`": `"$($keys[$_])`"," }) -join "`n"
        $t = ([regex]'\{').Replace($t, "{`n$extra", 1)
    }
    Set-Text $rel $t
}
"translations: $total replacements"

# 2. English table: only the second half of each pair (the first is the key)
$rel = 'crates\rf-app\src\i18n_en.rs'
$t = Get-Original $rel
$script:n = 0
$t = [regex]::Replace($t, '(?m)^(\s*\("(?:[^"\\]|\\.)*",\s*")((?:[^"\\]|\\.)*)("\))', {
        param($m)
        $new = [regex]::Replace([regex]::Replace($m.Groups[2].Value, '(?i)suitefiles\.exe', $Exe), '(?i)suitefiles', $App)
        if ($new -cne $m.Groups[2].Value) { $script:n++ }
        $m.Groups[1].Value + $new + $m.Groups[3].Value
    })
Set-Text $rel $t
"english: $script:n texts"

# 3. Texts written straight in the code
$loose = @(
    'crates\rf-app\src\workspace.rs', '{label} - suitefiles', "{label} - $App",
    'crates\rf-app\src\workspace.rs', 'test1 - suitefiles', "test1 - $App",
    'crates\rf-app\src\workspace.rs', 'Downloads - suitefiles', "Downloads - $App",
    'crates\rf-app\src\lib.rs', "`"suitefiles`",", "`"$App`",",
    'crates\rf-app\src\settings_nav.rs', '(Cat::Look, L::Eye, "DirectLook")', '(Cat::Look, L::Eye, "Peek")',
    'crates\rf-app\src\settings_nav.rs', 'L::Search, "HyperSearch",', 'L::Search, "Quick find",',
    'crates\rf-app\src\settings_view.rs', '(Page::Look, L::Eye, "DirectLook")', '(Page::Look, L::Eye, "Peek")',
    'crates\rf-app\src\settings_view.rs', '(Page::Search, L::Search, "HyperSearch")', '(Page::Search, L::Search, "Quick find")',
    'crates\rf-app\src\settings_view.rs', '(Page::Ferry, L::Send, "Ferry")', '(Page::Ferry, L::Send, "Nearby share")',
    'crates\rf-app\src\settings_view.rs', '            "HyperSearch",', '            crate::i18n::t("Quick find"),',
    'crates\rf-app\src\settings_view.rs', '            "suitefiles",', "            `"$App`",",
    'crates\rf-app\src\settings_view.rs', 'format!("suitefiles {ver}")', "format!(`"$App {ver}`")",
    'crates\rf-app\src\addons_page.rs', 'Some(L::BadgeCheck), "suitefiles", true', "Some(L::BadgeCheck), `"$Name`", true",
    'crates\rf-win\src\portable.rs', 'PROPVARIANT::from("suitefiles")', "PROPVARIANT::from(`"$App`")",
    'crates\rf-win\src\default_fm.rs', 'set_string("ApplicationName", "suitefiles")', "set_string(`"ApplicationName`", `"$App`")",
    'crates\rf-win\src\default_fm.rs', 'set_string("ApplicationCompany", "suitefiles")', "set_string(`"ApplicationCompany`", `"$Name`")",
    # the exe has our name, so its registrations are recognised by that name too, or they could not be undone
    'crates\rf-win\src\default_fm.rs', 'command.to_lowercase().contains("suitefiles")', 'crate::default_fm_undo::is_ours(&command)',
    'crates\rf-win\src\default_fm.rs', 'exe.to_lowercase().contains("suitefiles")', 'crate::default_fm_undo::is_ours(exe)',
    'crates\rf-win\src\default_fm.rs', 'c.to_lowercase().contains("suitefiles")', 'crate::default_fm_undo::is_ours(&c)',
    'crates\rf-win\src\default_fm_undo.rs', 'v.to_lowercase().contains("suitefiles")', 'is_ours(&v)',
    'crates\rf-win\src\default_fm_undo.rs', 'pub fn ours(classes_root', ("/// Whether a command starts this program, under its present file name or an earlier one.`npub fn is_ours(command: &str) -> bool {`n    let command = command.to_lowercase();`n    command.contains(`"suitefiles`") || command.contains(FIRST_NAME) || command.contains(r`"\$($Exe.ToLower())`")`n}`n`npub fn ours(classes_root"),
    'crates\rf-app\src\background.rs', 'tooltip: "suitefiles".into()', "tooltip: `"$App`".into()",
    'crates\rf-app\src\look\app.rs', 'tooltip: "DirectLook".into()', "tooltip: `"$App`".into()",
    'crates\rf-app\src\look\app.rs', 'with_file_name("suitefiles.exe")', "with_file_name(`"$Exe`")",
    'crates\rf-app\src\look\viewers\archive.rs', 'with_file_name("suitefiles.exe")', "with_file_name(`"$Exe`")",
    'crates\rf-app\src\quick_search.rs', '"suitefiles HyperSearch"', "`"$App`"",
    'crates\rf-app\src\ferry.rs', '.child("Ferry")', '.child("Travessia")',
    'crates\rf-app\src\bookmarks_bar.rs', 'default_name: "suitefiles-bookmarks.html"', 'default_name: "bookmarks.html"',
    'crates\rf-app\src\settings_view.rs', 'default_name: "suitefiles-ayarlar.toml"', 'default_name: "settings.toml"',
    'crates\rf-app\src\taskbar_preview.rs', '"suitefiles bar (preview)"', "`"$App`"",
    'crates\rf-elevate\build.rs', '"suitefiles helper for administrator jobs"', "`"$App, administrator helper`"",
    'crates\rf-elevate\build.rs', 'VALUE \"CompanyName\", \"Gelen Medya\"', 'VALUE \"CompanyName\", \"\"',
    'crates\rf-elevate\build.rs', 'VALUE \"ProductName\", \"suitefiles\"', "VALUE \`"ProductName\`", \`"$App\`"",
    'crates\rf-shellguard\build.rs', '"suitefiles shell guard"', "`"$Name shell guard`"",
    'crates\rf-shellguard\build.rs', 'VALUE \"CompanyName\", \"Gelen Medya\"', 'VALUE \"CompanyName\", \"\"',
    'crates\rf-shellguard\build.rs', 'VALUE \"ProductName\", \"suitefiles\"', "VALUE \`"ProductName\`", \`"$App\`"",
    'crates\rf-app\src\bench_view.rs', 'AppKind::Suitefiles => "suitefiles"', "AppKind::Suitefiles => `"$App`"",
    'crates\rf-app\src\bench_view.rs', '"bench-app-rf", "suitefiles"', "`"bench-app-rf`", `"$App`""
)
$open = @{}
for ($i = 0; $i -lt $loose.Count; $i += 3) {
    $rel = $loose[$i]
    if (-not $open.ContainsKey($rel)) { $open[$rel] = Get-Original $rel }
    if (-not $open[$rel].Contains($loose[$i + 1])) { throw "not found in ${rel}: $($loose[$i + 1])" }
    $open[$rel] = $open[$rel].Replace($loose[$i + 1], $loose[$i + 2])
}
foreach ($rel in $open.Keys) { Set-Text $rel $open[$rel] }
"loose texts: $($loose.Count / 3)"

# 4. File properties
$rel = 'crates\rf-app\suitefiles.rc'
$t = Get-Original $rel
foreach ($c in 'FileDescription', 'ProductName', 'InternalName') { $t = $t.Replace("VALUE `"$c`", `"suitefiles`"", "VALUE `"$c`", `"$App`"") }
$t = $t.Replace('VALUE "OriginalFilename", "suitefiles.exe"', "VALUE `"OriginalFilename`", `"$Exe`"").Replace('VALUE "CompanyName", "Gelen Medya"', 'VALUE "CompanyName", ""')
$t = $t.Replace('"041F04B0"', '"041604B0"').Replace('0x041F, 0x04B0', '0x0416, 0x04B0')
# (the resource compiler reads ANSI: keep the name ASCII)
$target = Join-Path $Root $rel
[IO.File]::WriteAllText($target, $t, (New-Object Text.UTF8Encoding($false)))

# 5. Our logo: two overlapping sheets in greys
Add-Type -AssemblyName System.Drawing
$mark = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1000 1000"><defs><linearGradient id="a" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#F4F4F5"/><stop offset="1" stop-color="#A1A1AA"/></linearGradient></defs><rect x="60" y="60" width="880" height="880" rx="230" fill="#242426"/><rect x="250" y="235" width="380" height="430" rx="90" fill="#5A5A60"/><rect x="370" y="335" width="380" height="430" rx="90" fill="url(#a)"/></svg>'
$rel = 'crates\rf-app\assets\suitefiles-small.svg'; [void](Get-Original $rel); Set-Text $rel $mark
$inv = [Globalization.CultureInfo]::InvariantCulture
$gp = New-Object Drawing.Drawing2D.GraphicsPath
$fam = New-Object Drawing.FontFamily 'Segoe UI Semibold'
$gp.AddString($Name, $fam, 0, 900, (New-Object Drawing.PointF 0, 0), [Drawing.StringFormat]::GenericTypographic)
$box = $gp.GetBounds()
$dx = 1120 - $box.X; $dy = 500 - $box.Y - $box.Height / 2
$sb = New-Object Text.StringBuilder
$pts = $gp.PathPoints; $tps = $gp.PathTypes
for ($i = 0; $i -lt $pts.Count; $i++) {
    $p = { param($q) [string]::Format($inv, '{0:0.#} {1:0.#}', ($q.X + $dx), ($q.Y + $dy)) }
    $tp = $tps[$i] -band 7
    if ($tp -eq 0) { [void]$sb.Append('M' + (& $p $pts[$i])); $last = $tps[$i] }
    elseif ($tp -eq 1) { [void]$sb.Append('L' + (& $p $pts[$i])); $last = $tps[$i] }
    else { [void]$sb.Append('C' + (& $p $pts[$i]) + ' ' + (& $p $pts[$i + 1]) + ' ' + (& $p $pts[$i + 2])); $last = $tps[$i + 2]; $i += 2 }
    if ($last -band 128) { [void]$sb.Append('Z') }
}
# (the About page expects a ratio between 3 and 4.5)
$width = [Math]::Min(4400, [Math]::Max(3100, 1160 + $box.Width))
$scale = [Math]::Min(1, ($width - 1160) / $box.Width)
$letters = "<g transform=`"translate($([string]::Format($inv,'{0:0.#} {1:0.#}', 1120*(1-$scale), 500*(1-$scale)))) scale($([string]::Format($inv,'{0:0.####}',$scale)))`"><path fill=`"#f2f0ec`" d=`"$sb`"/></g>"
$wordmark = "<svg xmlns=`"http://www.w3.org/2000/svg`" viewBox=`"0 0 $([string]::Format($inv,'{0:0}',$width)) 1000`">" + ($mark -replace '^<svg ', '<svg x="0" y="0" width="1000" height="1000" ') + $letters + '</svg>'
$rel = 'crates\rf-app\assets\suitefiles-wordmark.svg'; [void](Get-Original $rel); Set-Text $rel $wordmark

function New-Rounded([single]$x, [single]$y, [single]$w, [single]$h, [single]$r) {
    $g = New-Object Drawing.Drawing2D.GraphicsPath; $d = 2 * $r
    $g.AddArc($x, $y, $d, $d, 180, 90); $g.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $g.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90); $g.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $g.CloseFigure(); $g
}
function Get-Png([int]$side) {
    $b = New-Object Drawing.Bitmap $side, $side; $g = [Drawing.Graphics]::FromImage($b)
    $g.SmoothingMode = 'AntiAlias'; $g.PixelOffsetMode = 'HighQuality'; $k = $side / 1000; $g.ScaleTransform($k, $k)
    $g.FillPath((New-Object Drawing.SolidBrush ([Drawing.ColorTranslator]::FromHtml('#242426'))), (New-Rounded 30 30 940 940 240))
    $g.FillPath((New-Object Drawing.SolidBrush ([Drawing.ColorTranslator]::FromHtml('#5A5A60'))), (New-Rounded 225 205 410 470 95))
    $lg = New-Object Drawing.Drawing2D.LinearGradientBrush (New-Object Drawing.PointF 360, 315), (New-Object Drawing.PointF 780, 800), ([Drawing.ColorTranslator]::FromHtml('#F4F4F5')), ([Drawing.ColorTranslator]::FromHtml('#A1A1AA'))
    $g.FillPath($lg, (New-Rounded 365 320 410 470 95)); $g.Dispose()
    $m = New-Object IO.MemoryStream; $b.Save($m, [Drawing.Imaging.ImageFormat]::Png); $b.Dispose(); , $m.ToArray()
}
$sides = 16, 20, 24, 32, 40, 48, 64, 256
$pngs = @{}; foreach ($l in $sides) { $pngs[$l] = Get-Png $l }
$ms = New-Object IO.MemoryStream; $w = New-Object IO.BinaryWriter $ms
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sides.Count); $pos = 6 + 16 * $sides.Count
foreach ($l in $sides) {
    $w.Write([byte]($l % 256)); $w.Write([byte]($l % 256)); $w.Write([byte]0); $w.Write([byte]0); $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$pngs[$l].Length); $w.Write([uint32]$pos); $pos += $pngs[$l].Length
}
foreach ($l in $sides) { $w.Write([byte[]]$pngs[$l]) }
$w.Flush()
foreach ($ico in 'suitefiles.ico', 'directlook.ico') {
    $rel = "crates\rf-app\assets\$ico"; [void](Get-Original $rel); [IO.File]::WriteAllBytes((Join-Path $Root $rel), $ms.ToArray())
}
[IO.File]::WriteAllBytes((Join-Path (Split-Path $Originals) 'logo.png'), $pngs[256])
"logo: $($ms.Length) bytes, ratio $([string]::Format($inv,'{0:0.00}',$width/1000))"

# The suite's own apps read the name from one constant.
foreach ($kit in @('crates','reelioz\crates')) {
    $lib = Join-Path $Root "$kit\kit\src\files.rs"
    $t = [IO.File]::ReadAllText($lib)
    $new = [regex]::Replace($t, 'pub const SUITE: &str = "[^"]*";', "pub const SUITE: &str = `"$Name`";")
    if ($new -notmatch 'pub const SUITE') { throw 'no SUITE in crates\kit' }
    [IO.File]::WriteAllText($lib, $new, (New-Object Text.UTF8Encoding($false)))
}

# The name the file manager's notices carry on Linux.
$lib = Join-Path $Root 'crates\rf-linux\src\platform.rs'
$t = [IO.File]::ReadAllText($lib)
$new = [regex]::Replace($t, 'const FILES: &str = "[^"]*";', "const FILES: &str = `"$App`";")
if ($new -notmatch 'const FILES: &str') { throw 'no FILES in crates\rf-linux' }
[IO.File]::WriteAllText($lib, $new, (New-Object Text.UTF8Encoding($false)))
