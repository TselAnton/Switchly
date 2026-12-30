$ErrorActionPreference='Stop'
$root=Join-Path $env:LOCALAPPDATA 'SwitchlyLab'
$key='HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall/SwitchlyLab'
if ((Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath $key)) { throw 'Existing installation, aborted' }
function Invoke-TestPackage([string]$Path,[string[]]$Options) {
    $p=Start-Process -FilePath (Resolve-Path -LiteralPath $Path).Path -ArgumentList $Options -WindowStyle Hidden -PassThru
    if (-not $p.WaitForExit(60000) -or $p.ExitCode -ne 0) {throw "Failed: $Path $($p.ExitCode)"}
}
try {
    foreach ($sample in 'lab-old','lab') {
        Invoke-TestPackage "target/$sample/SwitchlyLab-win-Setup.exe" @('--silent')
        Get-ItemProperty -LiteralPath $key | Select-Object DisplayVersion,UninstallString,QuietUninstallString
        if (!(Test-Path -LiteralPath "$root/current/switchly.exe")) {throw 'No executable'}
    }
} finally {
    if ((Test-Path -LiteralPath "$root/Update.exe") -and ((Get-ItemProperty -LiteralPath $key).DisplayName -eq 'SwitchlyLab')) {
        Invoke-TestPackage "$root/Update.exe" @('uninstall','--silent')
    }
}
if (Test-Path -LiteralPath $key) {throw 'Lab is still registered'}
