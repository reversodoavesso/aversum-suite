# Compiles GPUI's Direct3D 11 shaders with Windows' own d3dcompiler_47.dll, for a PC without the Windows SDK (no fxc.exe).
# fxc.exe is a front end of the same compiler, with the same profiles and optimisation level as GPUI's build script asks for.
#   scripts\gpui-shaders.ps1
# writes target\gpui-shaders (the .cso files and their digest). Build with GPUI_SHADERS_DIR set to that folder:
#   $env:GPUI_SHADERS_DIR = (Resolve-Path target\gpui-shaders).Path
# Run it again when the GPUI revision in Cargo.toml changes: the build stops with "stale" until then.
param([string]$Out, [string]$Hlsl)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (-not $Out) { $Out = Join-Path $root 'target\gpui-shaders' }
if (-not $Hlsl) {
    $rev = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern 'rf-gpui", rev = "([0-9a-f]{7})' | Select-Object -First 1).Matches[0].Groups[1].Value
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $found = Get-ChildItem (Join-Path $cargoHome "git\checkouts\rf-gpui-*\$rev\crates\gpui_renderer_d3d11\src\shaders.hlsl") -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $found) { throw "GPUI $rev is not fetched yet: run `cargo fetch` first" }
    $Hlsl = $found.FullName
}
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class GpuiShaders {
  [ComImport, Guid("8BA5FB08-5195-40e2-AC58-0D989C3A0102"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
  public interface IBlob { [PreserveSig] IntPtr GetBufferPointer(); [PreserveSig] UIntPtr GetBufferSize(); }
  [DllImport("d3dcompiler_47.dll", CharSet = CharSet.Ansi, ExactSpelling = true)]
  static extern int D3DCompile(byte[] src, UIntPtr size, string name, IntPtr defines, IntPtr include, string entry, string target, uint flags1, uint flags2, out IBlob code, out IBlob errors);
  public static byte[] Compile(byte[] src, string name, string entry, string target, uint flags, out string log) {
    IBlob code, errors;
    int hr = D3DCompile(src, (UIntPtr)src.Length, name, IntPtr.Zero, IntPtr.Zero, entry, target, flags, 0, out code, out errors);
    log = errors == null ? "" : Marshal.PtrToStringAnsi(errors.GetBufferPointer(), (int)errors.GetBufferSize());
    if (hr < 0 || code == null) return null;
    byte[] bytes = new byte[(int)code.GetBufferSize()];
    Marshal.Copy(code.GetBufferPointer(), bytes, 0, bytes.Length);
    return bytes;
  }
}
'@
$source = [IO.File]::ReadAllBytes($Hlsl)
New-Item -ItemType Directory -Force $Out | Out-Null
# The same lists as crates/gpui_renderer_d3d11/build.rs, and /O3 as in a build without debug assertions.
$modules = 'quad', 'opaque_quad', 'shadow', 'path_tile', 'underline', 'monochrome_sprite', 'subpixel_sprite', 'polychrome_sprite'
$stages = @(@('vertex', 'vs'), @('fragment', 'ps'))
$level3 = [uint32]0x8000
foreach ($module in $modules) {
    foreach ($stage in $stages) {
        $log = ''
        $code = [GpuiShaders]::Compile($source, $Hlsl, "${module}_$($stage[0])", "$($stage[1])_4_1", $level3, [ref]$log)
        if (-not $code) { throw "${module}_$($stage[0]) did not compile:`n$log" }
        [IO.File]::WriteAllBytes((Join-Path $Out "${module}_$($stage[1]).cso"), $code)
    }
}
# The digest the build script checks: SHA-256 of the source without carriage returns.
$plain = [byte[]]($source | Where-Object { $_ -ne 13 })
$digest = -join ([Security.Cryptography.SHA256]::Create().ComputeHash($plain) | ForEach-Object { $_.ToString('x2') })
[IO.File]::WriteAllText((Join-Path $Out 'shaders.sha256'), "$digest`n")
"$($modules.Count * $stages.Count) shaders in $Out"
