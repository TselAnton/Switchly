#requires -Version 7.0
# Local Windows x64 gate. Does not publish, sign or install anything on the host.
param([string]$Directory, [switch]$PrepareVM)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot)
$oldPath = $env:PATH
$oldCargo = $env:CARGO_HOME
$oldRustup = $env:RUSTUP_HOME
try {
    if (Test-Path .tools/cargo/bin/cargo.exe) {
        $env:CARGO_HOME = "$PWD\.tools\cargo"
        $env:RUSTUP_HOME = "$PWD\.tools\rustup"
    }
    $env:PATH = "$PWD\.tools\cargo\bin;$PWD\.tools\mingw64\bin;$PWD\.tools\vpk;$oldPath"
    foreach ($tool in 'cargo','python','node','vpk') { Get-Command $tool -ErrorAction Stop | Out-Null }
    if (!(Test-Path .tools/ui/node_modules/playwright-core)) { throw 'Install playwright-core into .tools/ui first' }
    if (!$PrepareVM) {
        foreach ($n in 10,11) {
            if (!(Test-Path ".tools/pair/base$n.qcow2")) { throw "Missing Windows $n guest. See wiki/pair-lab.md and -PrepareVM." }
        }
    }
    $meta = cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json
    if ($LASTEXITCODE) { throw 'Cannot read locked Cargo metadata' }
    $version = ($meta.packages | Where-Object name -eq 'switchly').version
    if ($version -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable version' }
    if (!$Directory) { $Directory = "dist/local-$version-$(Get-Date -Format yyyyMMdd-HHmmss)" }
    if (Test-Path -LiteralPath $Directory) { throw "Use a new output folder: $Directory" }
    $Directory = (New-Item -ItemType Directory -Path $Directory).FullName
    Write-Host "Switchly $version -> $Directory"
    function Invoke-LocalStep([string]$Program) {
        & $Program @args
        if ($LASTEXITCODE) { throw "$Program $args failed ($LASTEXITCODE)" }
    }

    # check.ps1 runs formatting, clippy, debug/release tests, controller tests and loopback.
    & ./scripts/check.ps1 -Pair Local
    Invoke-LocalStep node scripts/ui.spec.cjs
    Invoke-LocalStep node scripts/design.spec.cjs
    & ./scripts/pack.ps1 -Directory $Directory -Version $version
    & ./scripts/icons.ps1 -Directory $Directory
    & ./scripts/kit.ps1 -Directory $Directory
    if ($PrepareVM) { Invoke-LocalStep python -B scripts/pair/run.py prepare }
    Invoke-LocalStep python -B scripts/pair/run.py full --package-dir $Directory
    Invoke-LocalStep python -B scripts/pair/host_lock.py
    foreach ($name in 'local','graphics','lock') {
        $file = "artifacts/pair-$name.json"
        $result = Get-Content -LiteralPath $file -Raw | ConvertFrom-Json
        if ($result.status -ne 'passed' -or $result.version -ne $version -or !$result.tests.Count) {
            throw "Invalid report: $file"
        }
        if ($name -eq 'graphics') {
            $hash = (Get-FileHash -LiteralPath (Join-Path $Directory 'Switchly-win-Setup.exe')).Hash
            if ($result.installer_sha256 -ne $hash) { throw 'Installer changed during tests' }
        }
        Copy-Item -LiteralPath $file -Destination $Directory
        Write-Host "$name passed: $($result.tests.Count)"
    }
    Write-Host "Build and tests passed: $Directory"
} finally {
    $env:PATH = $oldPath
    $env:CARGO_HOME = $oldCargo
    $env:RUSTUP_HOME = $oldRustup
    Pop-Location
}
