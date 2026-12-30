param([string]$Version='0.1.3',[string]$Directory='dist',[string]$Id='Switchly',[switch]$DebugBuild)
$ErrorActionPreference='Stop'
$profile=if ($Id -eq 'SwitchlyDev') { 'develop' } elseif ($DebugBuild) { 'debug' } else { 'release' }
$stage=Join-Path 'target' "pack-$Id"
New-Item -Path $stage -ItemType Directory -Force | Out-Null
Copy-Item -LiteralPath "target/$profile/switchly.exe" -Destination $stage -Force
if (Test-Path "target/$profile/WebView2Loader.dll") {Copy-Item -LiteralPath "target/$profile/WebView2Loader.dll" -Destination $stage -Force}
else {
    $loader=Get-ChildItem -Path "target/$profile/build/webview2-com-sys/*/out/x64/WebView2Loader.dll" | Select-Object -First 1
    if (!$loader) {throw 'Build WebView2 before packaging'}
    Copy-Item -LiteralPath $loader.FullName -Destination $stage
}
if ((Get-ChildItem -Force -LiteralPath $stage).Count -ne 2) { throw 'Unexpected files in pack directory' }
vpk pack --packId $Id --packVersion $Version --packDir $stage --outputDir $Directory --mainExe switchly.exe --icon app/assets/Switchly.ico --packTitle $Id --packAuthors 'Switchly' --runtime win-x64 --delta None --noPortable
if ($LASTEXITCODE) {throw "vpk failed $LASTEXITCODE"}
& "$PSScriptRoot/test-package.ps1" -Directory $Directory -Id $Id -Version $Version
