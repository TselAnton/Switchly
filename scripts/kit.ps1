param([string]$Directory='dist')
$ErrorActionPreference='Stop'
& "$PSScriptRoot/test-package.ps1" -Directory $Directory
$files=@('Switchly-win-Setup.exe','bench.exe','TESTING.md','SHA256.txt')
$paths=foreach ($file in $files) { Join-Path $Directory $file }
Copy-Item -LiteralPath 'target/release/bench.exe' -Destination $paths[1] -Force
$lines=foreach ($path in $paths[0..1]) {
    (Get-FileHash -LiteralPath $path).Hash+'  '+[IO.Path]::GetFileName($path)
}
Set-Content -LiteralPath $paths[3] -Value $lines -Encoding ascii
$guide=Get-Content -LiteralPath 'TESTING.md' -Encoding UTF8 -Raw
$guide=$guide -replace '(?m)^.*\]\(wiki/[^\n]+\r?\n',''
# The locally rebuilt installer has its own hash. Never change the published guide.
$guide=$guide -replace '(?<=SHA-256 установщика равен `)[0-9A-Fa-f]{64}(?=`)',($lines[0].Split(' ')[0])
Set-Content -LiteralPath $paths[2] -Value $guide -Encoding utf8
$kit=Join-Path $Directory 'Switchly-0.1.3-test-x64.zip'
Compress-Archive -LiteralPath $paths -DestinationPath $kit -Force
& "$PSScriptRoot/test-kit.ps1" -Directory $Directory
