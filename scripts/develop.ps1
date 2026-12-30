param(
    [Parameter(Mandatory)][ValidateRange(1,2147483647)][int]$RunNumber,
    [Parameter(Mandatory)][ValidateRange(1,2147483647)][int]$Attempt
)
$ErrorActionPreference = 'Stop'
$metadata = cargo metadata --format-version 1 --locked --no-deps | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'Cannot read Cargo metadata' }
$base = ($metadata.packages | Where-Object name -eq 'switchly').version
if ($base -notmatch '^\d+\.\d+\.\d+$') { throw 'Expected a stable base version' }
$commit = git rev-parse HEAD
if ($LASTEXITCODE) { throw 'Cannot read commit' }
$version = "$base-dev.$RunNumber.$Attempt"
$dir = "dist/develop/$version"
New-Item -ItemType Directory -Path $dir | Out-Null
$previous = $env:SWITCHLY_DEV_VERSION
try {
    $env:SWITCHLY_DEV_VERSION = $version
    cargo test --locked --profile develop -p switchly --features develop --lib
    if ($LASTEXITCODE) { throw 'Development tests failed' }
    cargo build --locked --profile develop -p switchly --features develop --bin switchly
    if ($LASTEXITCODE) { throw 'Development build failed' }
} finally {
    $env:SWITCHLY_DEV_VERSION = $previous
}
& "$PSScriptRoot/loader.ps1" -Profile develop
& "$PSScriptRoot/pack.ps1" -Directory $dir -Version $version -Id SwitchlyDev
$setup = 'SwitchlyDev-win-Setup.exe'
$hash = (Get-FileHash -LiteralPath "$dir/$setup" -Algorithm SHA256).Hash
"$hash  $setup" | Set-Content -LiteralPath "$dir/SHA256SUMS.txt" -Encoding ascii
"SwitchlyDev $version", "Commit $commit" | Set-Content -LiteralPath "$dir/BUILD.txt" -Encoding ascii
if ($env:GITHUB_OUTPUT) { "directory=$dir" | Add-Content -LiteralPath $env:GITHUB_OUTPUT -Encoding utf8 }
