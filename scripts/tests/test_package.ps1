#Requires -Version 7.0
<#
.SYNOPSIS
패키지 스크립트(package.ps1)와 오류 기록을 읽는 스크립트(resolve_crash.ps1)의 시험. 빌드하지 않고, 설치 파일도 만들지 않는다.

.EXAMPLE
pwsh scripts/tests/test_package.ps1
#>
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'assert.ps1')
$package = Join-Path (Split-Path $PSScriptRoot -Parent) 'package.ps1'
. ([scriptblock]::Create((Get-ScriptFunction $package @('Get-ImportedDll', 'Get-UnexpectedDll', 'Find-InnoSetup', 'Test-SymbolFile'))))
$resolve = Join-Path (Split-Path $PSScriptRoot -Parent) 'resolve_crash.ps1'
. ([scriptblock]::Create((Get-ScriptFunction $resolve @('Read-CrashRecord', 'Get-BuildMismatch'))))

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

  $latin = [Text.Encoding]::Latin1
  $pdb = Join-Path $work 'dadb_app.pdb'
  $id = $latin.GetString([byte[]](0..15 | ForEach-Object { 240 + $_ - 5 * ($_ % 3) }))
  [IO.File]::WriteAllBytes($exe, $latin.GetBytes("앞 RSDS$id$([char]1)$([char]0)$([char]0)$([char]0)dadb_app.pdb$([char]0) f5262a4b4a"))
  [IO.File]::WriteAllBytes($pdb, $latin.GetBytes("Microsoft C/C++ MSF 7.00 $id"))
  Assert-Equal (Test-SymbolFile $exe $pdb) $true '같은 빌드의 심볼 파일을 알아본다'
  [IO.File]::WriteAllBytes($pdb, $latin.GetBytes("Microsoft C/C++ MSF 7.00 $(-join $id[15..0])"))
  Assert-Equal (Test-SymbolFile $exe $pdb) $false '다른 빌드의 심볼 파일은 쓰지 않는다'

  $record = @'
DA-DB 오류 기록

시각: 2026-12-25 04:19:15.017 +09:00
버전: 0.1.0-beta.1 (f5262a4b4a)
내용: start byte index 1 is not a char boundary (값이 섞일 수 있어 뺐다)

호출 스택 (실행 파일의 주소 0x7ff7401c0000)
   0:     0x7ff7421dc55f - <unknown>
  10:     0x7ff7407a88cf - tree_sitter_json
'@
  $crash = Read-CrashRecord $record
  Assert-Equal @($crash.Version, $crash.Commit, $crash.Base) @('0.1.0-beta.1', 'f5262a4b4a', 0x7ff7401c0000) '오류 기록에서 버전, 커밋, 실행 파일의 주소를 읽는다'
  Assert-Equal $crash.Frames @(0x7ff7421dc55f, 0x7ff7407a88cf) '오류 기록에서 스택의 주소를 차례로 읽는다'
  Assert-Equal (Read-CrashRecord ($record -replace 'f5262a4b4a', '개발 빌드')).Commit '' '커밋을 모르는 빌드의 기록도 읽는다'
  Assert-Match (Get-Failure { Read-CrashRecord '다른 글' }) '오류 기록이 아니다' '오류 기록이 아니면 거절한다'

  Assert-Equal (Get-BuildMismatch $exe '0.1.0-beta.1' $crash) '' '기록을 남긴 빌드의 묶음이면 받는다'
  Assert-Match (Get-BuildMismatch $exe '0.1.0-beta.2' $crash) '심볼 묶음의 버전은 0.1.0-beta.2' '버전이 다른 묶음은 거절한다'
  $crash.Commit = '0123456789'
  Assert-Match (Get-BuildMismatch $exe '0.1.0-beta.1' $crash) '커밋 0123456789의 빌드가 아니다' '커밋이 다른 묶음은 거절한다'
} finally {
  Remove-Item -Recurse -Force $work
}
Complete-Test
