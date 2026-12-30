param(
    [ValidateSet('None','Local','VM')][string]$Pair = 'None',
    [switch]$PrepareVM,
    [switch]$Installer,
    [switch]$GuestGraphics
)
$ErrorActionPreference = 'Stop'
if ($GuestGraphics -and !$Installer) { throw '-GuestGraphics requires -Installer' }
if (($PrepareVM -or $Installer) -and $Pair -ne 'VM') { throw '-PrepareVM and -Installer require -Pair VM' }
function Invoke-PairPython {
    python -B @args
    if ($LASTEXITCODE) { throw "Pair test failed: $args" }
}
if ($GuestGraphics) { Invoke-PairPython scripts/pair/run.py begin-graphics }
elseif ($Pair -eq 'VM') { Invoke-PairPython scripts/pair/run.py begin }
if ($Pair -ne 'None') { Invoke-PairPython -m unittest discover -s scripts/pair }
function Invoke-CargoCheckStep {
    cargo @args
    if ($LASTEXITCODE) { throw "cargo $args" }
}
Invoke-CargoCheckStep fmt --all '--' --check
Invoke-CargoCheckStep clippy --locked --workspace --all-targets '--' -D warnings
Invoke-CargoCheckStep test --locked --workspace -j 2
Invoke-CargoCheckStep build --locked --workspace --release

& "$PSScriptRoot/loader.ps1"

if ($Pair -ne 'None') {
    Invoke-CargoCheckStep test --locked --workspace --release -j 2
    Invoke-CargoCheckStep test --locked --release -p switchly --example pair_lab -j 2
    Invoke-CargoCheckStep build --locked --release -p switchly --example pair_local --example pair_lab -j 2
    Invoke-PairPython scripts/pair/run.py local
}
if ($Pair -eq 'VM') {
    if ($PrepareVM) { Invoke-PairPython scripts/pair/run.py prepare }
    if ($Installer) {
        & "$PSScriptRoot/test-package.ps1"
        if ($GuestGraphics) { Invoke-PairPython scripts/pair/run.py graphics }
        else { Invoke-PairPython scripts/pair/run.py setup }
    } else {
        Invoke-PairPython scripts/pair/run.py vm
    }
}
