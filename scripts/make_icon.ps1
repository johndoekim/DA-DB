#Requires -Version 7.0
<#
.SYNOPSIS
앱 아이콘(crates/app/resources/windows/dadb.ico)을 SVG 원본에서 다시 만든다. SVG를 고쳤을 때만 돌린다.

.DESCRIPTION
ImageMagick(magick)이 필요하다. 16~24px은 dadb-small.svg에서, 32px부터는 dadb.svg에서 만든다.

  pwsh scripts/make_icon.ps1
#>
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$dir = Join-Path $PSScriptRoot '../crates/app/resources/windows' | Resolve-Path
if (-not (Get-Command magick -ErrorAction SilentlyContinue)) { throw 'ImageMagick(magick)이 필요하다: https://imagemagick.org' }

$work = Join-Path ([IO.Path]::GetTempPath()) "dadb-icon-$PID"
New-Item -ItemType Directory $work | Out-Null
try {
  $images = foreach ($size in 16, 20, 24, 32, 40, 48, 64, 256) {
    $small = $size -lt 32
    $svg = Join-Path $dir ($small ? 'dadb-small.svg' : 'dadb.svg')
    $view = $small ? 16 : 256
    $png = Join-Path $work "$size.png"
    # 네 배로 그린 뒤 줄여 가장자리를 부드럽게 한다.
    magick -background none -density ($size * 96 * 4 / $view) $svg -resize "${size}x${size}" "PNG32:$png"
    if ($LASTEXITCODE -ne 0) { throw "$size px을 만들지 못했다" }
    $png
  }
  # 작은 크기는 magick이 비트맵으로 묶는다. 256px은 비트맵이면 270 KB라 PNG 그대로 붙인다.
  $rest = Join-Path $work 'rest.ico'
  magick @($images[0..($images.Count - 2)]) $rest
  if ($LASTEXITCODE -ne 0) { throw '아이콘을 묶지 못했다' }
  $old = [IO.File]::ReadAllBytes($rest)
  $png = [IO.File]::ReadAllBytes($images[-1])
  $count = [BitConverter]::ToUInt16($old, 4)
  $tableEnd = 6 + 16 * $count
  $out = [IO.MemoryStream]::new()
  $writer = [IO.BinaryWriter]::new($out)
  $writer.Write([uint16]0); $writer.Write([uint16]1); $writer.Write([uint16]($count + 1))
  for ($i = 0; $i -lt $count; $i++) {
    # 항목 하나가 늘어 그림의 자리가 16바이트씩 밀린다.
    $at = 6 + 16 * $i
    $writer.Write($old, $at, 12)
    $writer.Write([uint32]([BitConverter]::ToUInt32($old, $at + 12) + 16))
  }
  # 너비와 높이 0은 256이다.
  $writer.Write([byte[]](0, 0, 0, 0)); $writer.Write([uint16]1); $writer.Write([uint16]32)
  $writer.Write([uint32]$png.Length); $writer.Write([uint32]($old.Length + 16))
  $writer.Write($old, $tableEnd, $old.Length - $tableEnd)
  $writer.Write($png)
  $icon = Join-Path $dir 'dadb.ico'
  [IO.File]::WriteAllBytes($icon, $out.ToArray())
  Get-Item $icon | Select-Object FullName, Length
} finally {
  Remove-Item -Recurse -Force $work
}
