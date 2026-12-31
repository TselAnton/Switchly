param([string]$Directory='dist')
$ErrorActionPreference='Stop'
$version='0.2.0'
if (!(Select-String -LiteralPath app/Cargo.toml -SimpleMatch ('version = "'+$version+'"'))) {throw 'Unexpected app version'}
$kit=Join-Path $Directory "Switchly-$version-test-x64.zip"
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive=[IO.Compression.ZipFile]::OpenRead((Resolve-Path -LiteralPath $kit).Path)
try {
    $files=@('Switchly-win-Setup.exe','bench.exe','TESTING.md','SHA256.txt')
    if ($archive.Entries.Count -ne $files.Count) {throw 'Unexpected kit contents'}
    foreach ($file in $files) {
        $entry=$archive.GetEntry($file)
        $stream=$entry.Open()
        try { $hash=(Get-FileHash -InputStream $stream -Algorithm SHA256).Hash }
        finally { $stream.Dispose() }
        if ($hash -ne (Get-FileHash -LiteralPath (Join-Path $Directory $file)).Hash) {throw "Invalid entry $file"}
    }
    $guide=Get-Content -LiteralPath (Join-Path $Directory 'TESTING.md') -Raw -Encoding UTF8
    if (!$guide.Contains($version)) {throw 'Wrong guide version'}
    if ($guide -match 'dist|\]\(wiki/' -or $guide -notmatch 'bench.exe') {throw 'Guide must be standalone'}
    foreach ($file in $files[0..1]) {
        $hash=(Get-FileHash -LiteralPath (Join-Path $Directory $file)).Hash
        if ((Get-Content -LiteralPath (Join-Path $Directory 'SHA256.txt')) -notcontains "$hash  $file") {throw 'Hash missing'}
        if ($file -like '*Setup.exe' -and !$guide.Contains($hash)) {throw 'Installer hash differs from instructions'}
    }
    Write-Output 'Verified test kit'
} finally { $archive.Dispose() }
