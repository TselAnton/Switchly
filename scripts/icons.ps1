param([string]$Directory='dist')
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Drawing
$svg=Get-Content -LiteralPath design/14-accent/Switchly.svg -Raw
if (!$svg.Contains('stroke="#89D0E8"')) { throw 'Unexpected SVG accent' }
$ico=[IO.File]::ReadAllBytes((Resolve-Path app/assets/Switchly.ico).Path)
$exe=(Resolve-Path target/release/switchly.exe).Path
$setup=(Resolve-Path (Join-Path $Directory 'Switchly-win-Setup.exe')).Path
$raw=[IO.File]::ReadAllBytes($exe)
$size=@(16,20,24,32,40,48,64,96,128,256)
if ([BitConverter]::ToUInt16($ico,4) -ne $size.Count) { throw 'Missing icon sizes' }
$enc=[Text.Encoding]::GetEncoding(28591)
$binary=$enc.GetString($raw)
for($i=0;$i -lt $size.Count;$i++){
 $pos=6+16*$i
 $n=[BitConverter]::ToInt32($ico,$pos+8)
 $start=[BitConverter]::ToInt32($ico,$pos+12)
 $png=$enc.GetString($ico,$start,$n)
 if ($ico[$pos] -ne $size[$i]%256 -or !$binary.Contains($png)) {throw "Missing icon $($size[$i])"}
 if ($size[$i] -eq 128 -and $png -cne $enc.GetString([IO.File]::ReadAllBytes((Resolve-Path app/assets/Switchly.png).Path))) {throw 'Wrong window icon'}
}
foreach($path in @($exe,$setup)){
 $icon=[Drawing.Icon]::ExtractAssociatedIcon($path)
 $bitmap=$icon.ToBitmap()
 $source=[Drawing.Icon]::new((Resolve-Path app/assets/Switchly.ico).Path,$bitmap.Width,$bitmap.Height)
 $expected=$source.ToBitmap()
 try {
  $blue=0
  for($y=0;$y -lt $bitmap.Height;$y++){
   for($x=0;$x -lt $bitmap.Width;$x++){
    $c=$bitmap.GetPixel($x,$y)
    if ($c.ToArgb() -ne $expected.GetPixel($x,$y).ToArgb()) {throw "Icon mismatch at $x,$y in $path"}
    if ($c.R -eq 137 -and $c.G -eq 208 -and $c.B -eq 232) {$blue++}
   }
  }
  if (!$blue){throw "Wrong arrow color in $path"}
  Write-Output "$path - $blue accent pixels"
 } finally { $expected.Dispose();$source.Dispose();$bitmap.Dispose();$icon.Dispose() }
}
Write-Output 'Checked 10 embedded icon sizes, window PNG, release EXE and Setup'
