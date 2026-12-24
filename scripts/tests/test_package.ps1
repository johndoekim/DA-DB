#Requires -Version 7.0
<#
.SYNOPSIS
패키지 스크립트(package.ps1)의 시험. 빌드하지 않고, 설치 파일도 만들지 않는다.

.EXAMPLE
pwsh scripts/tests/test_package.ps1
#>
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'assert.ps1')
$package = Join-Path (Split-Path $PSScriptRoot -Parent) 'package.ps1'
. ([scriptblock]::Create((Get-ScriptFunction $package @('Get-ImportedDll', 'Get-UnexpectedDll', 'Find-InnoSetup'))))

# 부르는 DLL의 이름만 든 가장 작은 64비트 실행 파일. 구역 하나가 파일의 0x200부터 주소 0x1000에 놓인다.
function New-FakeExe([string]$path, [string[]]$imports, [string[]]$delayed = @(), [int]$magic = 0x20B) {
  $bytes = [byte[]]::new(0x1000)
  $put16 = { param($at, $value) [BitConverter]::GetBytes([uint16]$value).CopyTo($bytes, $at) }
  $put32 = { param($at, $value) [BitConverter]::GetBytes([uint32]$value).CopyTo($bytes, $at) }
  & $put16 0 0x5A4D; & $put32 0x3C 0x40
  & $put16 0x46 1; & $put16 0x54 240          # 구역 수, 선택 머리글 크기
  & $put16 0x58 $magic
  $section = 0x58 + 240
  & $put32 ($section + 8) 0xE00; & $put32 ($section + 12) 0x1000; & $put32 ($section + 16) 0xE00; & $put32 ($section + 20) 0x200
  $text = 0x800
  foreach ($kind in @(1, 0x200, 20, 12, $imports), @(13, 0x500, 32, 4, $delayed)) {
    if (-not $kind[4]) { continue }
    & $put32 (0x58 + 112 + 8 * $kind[0]) ($kind[1] - 0x200 + 0x1000)
    $at = $kind[1]
    foreach ($name in $kind[4]) {
      & $put32 ($at + $kind[3]) ($text - 0x200 + 0x1000)
      [Text.Encoding]::ASCII.GetBytes($name).CopyTo($bytes, $text)
      $text += $name.Length + 1; $at += $kind[2]
    }
  }
  [IO.File]::WriteAllBytes($path, $bytes)
}

function Get-Failure([scriptblock]$run) { try { & $run | Out-Null; '' } catch { "$_" } }

$work = Join-Path ([IO.Path]::GetTempPath()) "dadb_test_$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $work | Out-Null
try {
  $exe = Join-Path $work 'fake.exe'
  New-FakeExe $exe @('KERNEL32.dll', 'VCRUNTIME140.dll') @('late.dll')
  Assert-Equal @(Get-ImportedDll $exe) @('kernel32.dll', 'vcruntime140.dll', 'late.dll') '가져오기 표와 늦은 가져오기 표의 이름을 읽는다'
  New-FakeExe $exe @('user32.dll')
  Assert-Equal @(Get-ImportedDll $exe) @('user32.dll') '늦은 가져오기 표가 없어도 된다'

  New-FakeExe $exe @('user32.dll') @() 0x10B
  Assert-Match (Get-Failure { Get-ImportedDll $exe }) '64비트 실행 파일이 아니다' '32비트는 거절한다'
  Set-Content $exe 'not an exe'
  Assert-Match (Get-Failure { Get-ImportedDll $exe }) '실행 파일이 아니다' '실행 파일이 아니면 거절한다'

  $allowed = 'kernel32', 'user32'
  Assert-Equal @(Get-UnexpectedDll @('kernel32.dll', 'user32.dll', 'api-ms-win-core-synch-l1-2-0.dll') $allowed) @() 'Windows에 든 DLL만 부르면 비어 있다'
  Assert-Equal @(Get-UnexpectedDll @('kernel32.dll', 'vcruntime140.dll', 'api-ms-win-crt-heap-l1-1-0.dll') $allowed) @('api-ms-win-crt-heap-l1-1-0.dll', 'vcruntime140.dll') 'C 런타임 DLL을 부르면 알린다'

  Assert-Match (Get-Failure { Find-InnoSetup (Join-Path $work 'none.exe') }) 'Inno Setup이 없다' '준 경로에 Inno Setup이 없으면 멈춘다'
} finally {
  Remove-Item -Recurse -Force $work
}
Complete-Test
