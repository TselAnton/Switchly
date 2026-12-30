param([string]$Profile='release')
$ErrorActionPreference='Stop'
$source=Get-ChildItem -LiteralPath "target/$Profile/build" -Recurse -Filter WebView2Loader.dll |
    Where-Object { $_.Directory.Name -eq 'x64' -and $_.FullName -match 'webview2-com-sys' } |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (!$source) { throw 'WebView2 x64 loader was not built' }
Copy-Item -LiteralPath $source.FullName -Destination "target/$Profile" -Force
