#Requires -Version 7.0
<#
.SYNOPSIS
사용자가 보낸 오류 기록(crash-….txt)의 호출 스택에서 함수 이름을 찾는다(mydocs/manual/windows_package.md).

.DESCRIPTION
배포한 실행 파일에는 함수 이름이 없어 기록에 주소만 남는다. 같은 빌드의 심볼 묶음(package.ps1이 만든
DA-DB-<버전>-windows-x64-symbols.zip)으로 이름을 찾는다. 다른 빌드의 묶음을 주면 엉뚱한 이름이 나오므로, 기록에 적힌 버전과
커밋이 묶음의 실행 파일과 다르면 멈춘다. 기록을 바꾸거나 바깥에 보내지 않는다.

.EXAMPLE
pwsh scripts/resolve_crash.ps1 -Record crash-20261225-041915017-65476.txt -Symbols DA-DB-0.1.0-beta.1-windows-x64-symbols.zip
#>
param(
  [Parameter(Mandatory)] [string]$Record,
  # 심볼 묶음. 푼 폴더여도 된다.
  [Parameter(Mandatory)] [string]$Symbols
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# 오류 기록에서 버전, 커밋, 실행 파일이 놓인 주소, 스택의 주소를 읽는다. 커밋을 모르는 빌드면 Commit이 빈다.
function Read-CrashRecord([string]$text) {
  $build = [regex]::Match($text, '(?m)^버전: (?<version>\S+) \((?<commit>[^)]*)\)')
  $base = [regex]::Match($text, '실행 파일의 주소 0x(?<at>[0-9a-f]+)')
  if (-not $build.Success -or -not $base.Success) { throw 'DA-DB의 오류 기록이 아니다' }
  $frames = [regex]::Matches($text, '(?m)^\s*\d+:\s+0x(?<at>[0-9a-f]+) - ') | ForEach-Object { [Convert]::ToUInt64($_.Groups['at'].Value, 16) }
  if (-not $frames) { throw '기록에 호출 스택이 없다' }
  $commit = $build.Groups['commit'].Value
  [pscustomobject]@{
    Version = $build.Groups['version'].Value
    Commit = $commit -match '^[0-9a-f]{7,40}(-dirty)?$' ? $commit : ''
    Base = [Convert]::ToUInt64($base.Groups['at'].Value, 16)
    Frames = @($frames)
  }
}

# 이 실행 파일이 기록을 남긴 빌드가 아니면 그 까닭. 맞으면 빈 글.
function Get-BuildMismatch([string]$exe, [string]$exeVersion, $crash) {
  if ($exeVersion -cne $crash.Version) { return "기록의 버전은 $($crash.Version), 심볼 묶음의 버전은 $exeVersion" }
  # 커밋은 빌드할 때 실행 파일에 글자 그대로 들어간다.
  $bytes = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($exe))
  if ($crash.Commit -and -not $bytes.Contains($crash.Commit, [StringComparison]::Ordinal)) { return "심볼 묶음이 커밋 $($crash.Commit)의 빌드가 아니다" }
  ''
}

Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
namespace Dadb {
  // 실행 파일 하나의 심볼. 이름은 같은 폴더의 .pdb에서 읽는다.
  public sealed class SymbolFile : IDisposable {
    const uint UndecoratedNames = 0x2, FailCriticalErrors = 0x200, ExactSymbols = 0x400;
    const int HeaderSize = 88, MaxName = 1000, NameLengthAt = 76, MaxNameAt = 80, NameAt = 84;
    [DllImport("dbghelp.dll")] static extern uint SymSetOptions(uint options);
    [DllImport("dbghelp.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool SymInitializeW(IntPtr id, string path, bool invade);
    [DllImport("dbghelp.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern ulong SymLoadModuleExW(IntPtr id, IntPtr file, string image, string module, ulong at, uint size, IntPtr data, uint flags);
    [DllImport("dbghelp.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool SymFromAddrW(IntPtr id, ulong address, out ulong offset, IntPtr symbol);
    [DllImport("dbghelp.dll")] static extern bool SymCleanup(IntPtr id);
    readonly IntPtr id = new IntPtr(0x0DADB);
    readonly IntPtr symbol = Marshal.AllocHGlobal(HeaderSize + 2 * MaxName);
    public SymbolFile(string exe, string folder, ulong at) {
      SymSetOptions(UndecoratedNames | FailCriticalErrors | ExactSymbols);
      if (!SymInitializeW(id, folder, false)) throw new Win32Exception();
      if (SymLoadModuleExW(id, IntPtr.Zero, exe, null, at, 0, IntPtr.Zero, 0) == 0) throw new Win32Exception();
    }
    // 이름이 없으면 null.
    public string Name(ulong address) {
      for (int i = 0; i < HeaderSize; i += 4) Marshal.WriteInt32(symbol, i, 0);
      Marshal.WriteInt32(symbol, 0, HeaderSize);
      Marshal.WriteInt32(symbol, MaxNameAt, MaxName - 1);
      ulong offset;
      if (!SymFromAddrW(id, address, out offset, symbol)) return null;
      return Marshal.PtrToStringUni(symbol + NameAt, Math.Min(Marshal.ReadInt32(symbol, NameLengthAt), MaxName - 1)).TrimEnd('\0');
    }
    public void Dispose() { SymCleanup(id); Marshal.FreeHGlobal(symbol); }
  }
}
'@

$crash = Read-CrashRecord ([IO.File]::ReadAllText((Resolve-Path $Record).Path))
$Symbols = (Resolve-Path $Symbols).Path
$unpacked = ''
try {
  if (Test-Path $Symbols -PathType Leaf) {
    $unpacked = Join-Path ([IO.Path]::GetTempPath()) "dadb-symbols-$([guid]::NewGuid().ToString('N'))"
    Expand-Archive $Symbols $unpacked
    $Symbols = $unpacked
  }
  $exe = Join-Path $Symbols 'DA-DB.exe'
  foreach ($file in $exe, (Join-Path $Symbols 'dadb_app.pdb')) { if (-not (Test-Path $file -PathType Leaf)) { throw "심볼 묶음에 $(Split-Path $file -Leaf)이(가) 없다" } }
  $mismatch = Get-BuildMismatch $exe (Get-Item $exe).VersionInfo.ProductVersion $crash
  if ($mismatch) { throw $mismatch }

  $file = [Dadb.SymbolFile]::new($exe, $Symbols, $crash.Base)
  try {
    "버전 $($crash.Version) ($($crash.Commit))"
    for ($i = 0; $i -lt $crash.Frames.Count; $i++) {
      # 스택에는 돌아갈 주소가 남는다. 부른 자리는 그 바로 앞이다.
      $name = $file.Name($crash.Frames[$i] - 1)
      '{0,4}: {1}' -f $i, ($name ? $name : '(실행 파일 밖)')
    }
  } finally { $file.Dispose() }
} finally {
  if ($unpacked -and (Test-Path $unpacked)) { Remove-Item -Recurse -Force $unpacked }
}
