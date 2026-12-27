# Installs on this PC what build-local.ps1 built. Nothing of Windows changes, and the data of the user stays.
param([string]$From = "$PSScriptRoot\dist", [string]$To = "$env:LOCALAPPDATA\Programs\Reelioz")
$ErrorActionPreference = 'Stop'
if (-not (Test-Path "$From\Reelioz.exe")) { throw "run build-local.ps1 first: there is no Reelioz.exe in $From" }
if (Get-Process Reelioz -ErrorAction SilentlyContinue | Where-Object Path -eq "$To\Reelioz.exe") { throw 'Reelioz is open: close it and run this again' }
New-Item -ItemType Directory -Force $To | Out-Null
Copy-Item "$From\*" $To -Recurse -Force
$link = (New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Programs'))\Reelioz.lnk")
$link.TargetPath = "$To\Reelioz.exe"; $link.WorkingDirectory = $To; $link.Save()
"installed in $To"
