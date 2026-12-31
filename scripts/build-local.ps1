#requires -Version 7.0
# Local Windows x64 gate. Does not publish, sign or install anything on the host.
param([string]$Directory, [switch]$PrepareVM, [string]$VerifyPublishedDirectory)
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path $PSScriptRoot)
. "$PSScriptRoot/local-report.ps1"
$oldVerify = $env:SWITCHLY_VERIFY_DIRECTORY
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
    $report = New-LocalReport $Directory $version
    function Invoke-PairStage([string]$Name, [scriptblock]$Run) {
        Invoke-LocalStage "pair-$Name" {
            $after = [datetime]::UtcNow
            $source = "artifacts/pair-$Name.json"
            try { & $Run } catch {
                if ((Test-Path -LiteralPath $source) -and (Get-Item -LiteralPath $source).LastWriteTimeUtc -ge $after) {
                    Copy-Item -LiteralPath $source -Destination $Directory
                }
                throw
            }
            Save-PairResult $Name $source $after
        }
    }
    Invoke-LocalStage 'pipeline-tests' {
        foreach ($test in (Get-ChildItem -LiteralPath ./scripts -Filter '*.spec.ps1' -File | Sort-Object Name)) {
            & $test.FullName
        }
    }
    Invoke-PairStage 'local' { & ./scripts/check.ps1 -Pair Local }
    foreach ($test in (Get-ChildItem -LiteralPath ./scripts -Filter '*.spec.cjs' -File | Sort-Object Name)) {
        Invoke-LocalStage $test.Name { Invoke-LocalStep node $test.FullName }
    }
    Invoke-LocalStage 'package' {
        & ./scripts/pack.ps1 -Directory $Directory -Version $version
        & ./scripts/icons.ps1 -Directory $Directory
        & ./scripts/kit.ps1 -Directory $Directory
    }
    if ($PrepareVM) {
        Invoke-LocalStage 'prepare-vm' { Invoke-LocalStep python -B scripts/pair/run.py prepare }
    }
    Invoke-PairStage 'graphics' { Invoke-LocalStep python -B scripts/pair/run.py full --package-dir $Directory }
    Invoke-PairStage 'lock' { Invoke-LocalStep python -B scripts/pair/host_lock.py }
    if ($VerifyPublishedDirectory) {
        Invoke-LocalStage 'published' {
            $env:SWITCHLY_VERIFY_DIRECTORY = (Resolve-Path -LiteralPath $VerifyPublishedDirectory).Path
            Invoke-LocalStep cargo test --locked --release -p switchly --test published '--' --ignored
        }
    } else {
        $report.stages.Add([ordered]@{name='published';status='skipped';reason='Requires a published release and its signed directory'})
    }
    $report.status = 'passed'
    Write-LocalReport $report
    Write-Host "Build and tests passed: $Directory"
} finally {
    $env:SWITCHLY_VERIFY_DIRECTORY = $oldVerify
    $env:PATH = $oldPath
    $env:CARGO_HOME = $oldCargo
    $env:RUSTUP_HOME = $oldRustup
    Pop-Location
}
