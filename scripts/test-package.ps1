param([string]$Directory='dist',[string]$Version='0.1.3',[string]$Id='Switchly')
$ErrorActionPreference='Stop'
$setup=Get-Item -LiteralPath (Join-Path $Directory "$Id-win-Setup.exe")
if ($setup.Length -lt 100000) { throw 'Setup is empty' }
$full=Get-Item -LiteralPath (Join-Path $Directory "$Id-$Version-full.nupkg")
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip=[IO.Compression.ZipFile]::OpenRead($full.FullName)
try {
 if (-not ($zip.Entries | Where-Object Name -eq 'switchly.exe')) { throw 'Missing switchly.exe' }
 if (-not ($zip.Entries | Where-Object Name -eq 'WebView2Loader.dll')) { throw 'Missing WebView2Loader.dll' }
 $app=$zip.Entries | Where-Object Name -eq 'switchly.exe'
 $stream=$app.Open()
 try { $hash=(Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
 finally { $stream.Dispose() }
 if ($hash -ne (Get-FileHash -LiteralPath "target/pack-$Id/switchly.exe").Hash) {throw 'Unexpected packaged executable'}
 if ($zip.Entries | Where-Object Name -like '*.log') {throw 'Log packaged'}
 if ($zip.Entries | Where-Object Name -in 'identity.dat','trust.dat','presets.json','settings.json') { throw 'Private data found' }
} finally { $zip.Dispose() }
Get-FileHash -LiteralPath $setup.FullName
