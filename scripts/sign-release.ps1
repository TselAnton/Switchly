# Run from the checkout root with PowerShell 7. Only the publisher account can sign.
param([Parameter(Mandatory)][string]$Directory, [Parameter(Mandatory)][string]$Notes)
$ErrorActionPreference = 'Stop'
$version = (Select-String -LiteralPath app/Cargo.toml -Pattern '^version = "([0-9]+\.[0-9]+\.[0-9]+)"$').Matches.Groups[1].Value
if (!$version) { throw 'Expected a stable app version' }
if (!$Directory -or !(Test-Path -LiteralPath $Directory -PathType Container)) { throw 'Missing release folder' }
$text = (Get-Content -LiteralPath $Notes -Raw -Encoding utf8).Trim()
if (!$text -or $text -match '(?m)^Switchly-win-x64 ') { throw 'Provide unsigned release notes' }
& "$PSScriptRoot/test-package.ps1" -Directory $Directory -Version $version
$files = @('Switchly-win-Setup.exe', "Switchly-$version-full.nupkg")
$hashes = foreach ($file in $files) {
    $hash = (Get-FileHash -LiteralPath (Join-Path $Directory $file) -Algorithm SHA256).Hash
    "$hash  $file"
}
cargo build --locked --release -p switchly --example publisher
if ($LASTEXITCODE) { throw 'Publisher build failed' }
$tool = 'target/release/examples/publisher.exe'
$signature = & $tool sign $Directory
if ($LASTEXITCODE -or !$signature) { throw 'Could not sign package' }
$description = Join-Path $Directory 'release.md'
Set-Content -LiteralPath $description -Value "$text`n`n``````text`n$signature`n``````" -Encoding utf8NoBOM
& $tool verify $Directory
if ($LASTEXITCODE) { throw 'The application rejected this package' }
Set-Content -LiteralPath (Join-Path $Directory 'SHA256SUMS.txt') -Value $hashes -Encoding ascii
Write-Output "Verified Switchly v$version"
