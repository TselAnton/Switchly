$ErrorActionPreference='Stop'
$exe=Resolve-Path target/release/switchly.exe
$trace=[IO.Path]::ChangeExtension($exe.Path, 'smoke')
$previous=if (Test-Path -LiteralPath $trace) { (Get-Item -LiteralPath $trace).Length } else { 0 }
$p=Start-Process -FilePath $exe.Path -ArgumentList '--smoke' -WindowStyle Hidden -PassThru
if (-not $p.WaitForExit(22000)) {
    $p.Kill()
    throw 'No response from native window'
}
if ($p.ExitCode -ne 0) { throw "Native smoke failed: $($p.ExitCode)" }
$steps=[IO.File]::ReadAllText($trace).Substring($previous).Trim()
if ($steps -notmatch '^opening\s+web\s+ready\s+sync\s+painted\s+show\s+shown\s+restored$') {
    throw 'The native window did not complete the restore cycle'
}
Write-Output 'WebView ready, hidden and restored'
