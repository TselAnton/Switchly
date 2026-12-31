# Dedicated clean Windows test profile only. The guard forbids replacing existing data.
param([switch]$Guest)
$ErrorActionPreference='Stop'
if ($Guest -and ($env:COMPUTERNAME -notin 'SWPAIR10','SWPAIR11' -or
    !(Test-Path -LiteralPath 'C:\pair.cmd') -or $env:SW_TEST_SETUP -notmatch '^[D-J]:\\SWSETUP\.EXE$' -or
    $env:SW_TEST_HASH -notmatch '^[0-9a-f]{64}$')) {throw 'Disposable pair guest required'}
$root=Join-Path $env:LOCALAPPDATA Switchly
$data=Join-Path $env:LOCALAPPDATA SwitchlyData
$key='HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall/Switchly'
if (!$Guest) {
foreach ($folder in 'DesktopDirectory','Programs') {
 if (Test-Path -LiteralPath (Join-Path ([Environment]::GetFolderPath($folder)) 'Switchly.lnk')) {throw 'Existing shortcut'}
}
$run=(Get-Item -LiteralPath 'HKCU:/Software/Microsoft/Windows/CurrentVersion/Run').GetValueNames() -contains 'Switchly'
if ($run -or (Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath $data) -or (Test-Path -LiteralPath $key) -or (Get-Process -Name switchly -ErrorAction SilentlyContinue)) {throw 'Requires a clean test profile'}
$setup=(Resolve-Path -LiteralPath 'dist/Switchly-win-Setup.exe').Path
$hash=(Get-FileHash -LiteralPath target/release/switchly.exe).Hash
} else {
 # The guest has just run the first installation and the eight-step window smoke.
 if ((Test-Path -LiteralPath $data) -or (Get-Process -Name switchly -ErrorAction SilentlyContinue)) {throw 'Unexpected profile'}
 $setup=$env:SW_TEST_SETUP
 $hash=$env:SW_TEST_HASH
}
$exe=Join-Path $root 'current/switchly.exe'
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class SwitchlyTestDialog {
 [DllImport("user32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)] public static extern IntPtr FindWindowW(string className,string windowName);
 [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
'@
function Invoke-InstallerTestProcess([string]$Path,[string[]]$Options) {
 $process=Start-Process -FilePath $Path -ArgumentList $Options -WindowStyle Hidden -PassThru
 if (!$process.WaitForExit(100000) -or $process.ExitCode) {throw "Failed $Path $($process.ExitCode)"}
}
function Invoke-SwitchlyTestChoice([int]$Button) {
 if ((Get-ItemPropertyValue -LiteralPath $key -Name UninstallString) -ne ('"'+$exe+'" --remove')) {throw 'Unexpected uninstall command'}
 if ((Get-FileHash -LiteralPath $exe).Hash -ne $hash) {throw 'Unexpected binary'}
 $dialog=Start-Process -FilePath $exe -ArgumentList '--remove' -PassThru -WindowStyle Hidden
 for($i=0;$i -lt 300;$i++){
    Start-Sleep -Milliseconds 80
    $handle=[SwitchlyTestDialog]::FindWindowW('#32770','Удалить Switchly')
    if ($handle -ne [IntPtr]::Zero) {break}
 }
 $owner=[uint32]0
 $null=[SwitchlyTestDialog]::GetWindowThreadProcessId($handle,[ref]$owner)
 if ($owner -ne $dialog.Id) {throw 'Uninstall dialog not found'}
 $null=[SwitchlyTestDialog]::PostMessageW($handle,273,$Button,0)
 if (!$dialog.WaitForExit(15000) -or $dialog.ExitCode) {throw "Choice failed $Button"}
}
function Install-SwitchlyTestCopy {
 Invoke-InstallerTestProcess $setup @('--silent')
 if ($Guest -and $env:SW_TEST_MESA -eq 'yes') {
    $cd=Split-Path $setup
    Copy-Item -LiteralPath (Join-Path $cd MESA.DLL) -Destination "$root/current/opengl32.dll"
    Copy-Item -LiteralPath (Join-Path $cd GALLIUM.DLL) -Destination "$root/current/libgallium_wgl.dll"
 }
}
foreach($button in 6,7) {
 if (!$Guest -or $button -eq 7) { Install-SwitchlyTestCopy }
 if ((Get-FileHash -LiteralPath $exe).Hash -ne $hash) {throw 'Unexpected binary'}
 if (!$Guest -or $button -eq 7) { Invoke-InstallerTestProcess $exe @('--smoke') }
 if ((Get-Content -LiteralPath "$root/current/switchly.smoke" -Tail 1) -ne 'restored') {throw 'WebView smoke incomplete'}
 if (!(Test-Path -LiteralPath "$root/Update.exe")) {throw 'Missing updater after installation'}
 if ($button -eq 7 -and (!(Test-Path -LiteralPath "$data/settings.json") -or (Test-Path -LiteralPath "$root/data/trust.dat"))) {throw 'Incorrect retained state after reinstall'}
 $null=New-Item -ItemType Directory -Path $data -Force
 $null=New-Item -ItemType Directory -Path "$root/data" -Force
 Set-Content -LiteralPath "$data/settings.json" -Value '{"name":"Test"}'
 Set-Content -LiteralPath "$root/data/trust.dat" -Value 'synthetic'
 Invoke-SwitchlyTestChoice 2
 if (!(Test-Path -LiteralPath "$root/data/trust.dat") -or !(Test-Path -LiteralPath "$data/settings.json")) {throw 'Cancel changed data'}
 Invoke-SwitchlyTestChoice $button
 for ($i=0;$i -lt 250 -and ((Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $exe));$i++){ Start-Sleep -Milliseconds 100 }
 if ((Test-Path -LiteralPath $key) -or (Test-Path -LiteralPath $exe) -or (Test-Path -LiteralPath "$root/data/trust.dat")) {throw 'Incomplete uninstall'}
 if ((Test-Path -LiteralPath "$data/settings.json") -ne ($button -eq 6)) {throw 'Wrong settings retention'}
 Write-Output "Installed native smoke, Cancel, uninstall choice $button OK"
 # Velopack cleans up its updater after the registry key is removed.
 for ($i=0;$i -lt 300 -and (Test-Path -LiteralPath $root);$i++){ Start-Sleep -Milliseconds 100 }
 if (Test-Path -LiteralPath $root) {throw 'Installer cleanup still pending'}
}

if ($Guest) {
 # Leave the same verified executable for the subsequent drag checks.
 Install-SwitchlyTestCopy
 if ((Get-FileHash -LiteralPath $exe).Hash -ne $hash -or !(Test-Path -LiteralPath "$root/Update.exe")) {throw 'Reinstall mismatch'}
}
