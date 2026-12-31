#Requires -Version 7.0
<#
.SYNOPSIS
Windows 배포 파일(설치 파일, 압축 파일, SHA-256 목록)을 만든다(mydocs/manual/windows_package.md).

.DESCRIPTION
release 빌드를 만들고, 실행 파일과 DuckDB 엔진이 Windows에 든 DLL만 부르는지 확인한 뒤 묶는다. Inno Setup 6이 필요하다.
DuckDB 엔진(duckdb.dll)은 fetch_duckdb.ps1이 공식 릴리스에서 받아 해시를 확인한 것이다. 실행 파일 옆에 넣는다.
만든 파일은 target/package/에 둔다. 바깥에 올리지 않는다.

오류 기록에서 함수 이름을 찾을 때 쓸 심볼 묶음은 배포하지 않으므로 target/package-symbols/에 따로 둔다(resolve_crash.ps1).

.EXAMPLE
pwsh scripts/package.ps1
pwsh scripts/package.ps1 -Exe <이미 만든 dadb-app.exe> -InnoSetup <ISCC.exe의 경로>
#>
param(
  # 이미 만든 실행 파일. 주지 않으면 빌드한다.
  [string]$Exe = '',
  [string]$InnoSetup = '',
  [string]$OutDir = ''
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent

# 실행 파일이 부르는 DLL의 이름(소문자). 64비트 PE의 가져오기 표와 늦은 가져오기 표를 읽는다.
function Get-ImportedDll([string]$path) {
  $bytes = [IO.File]::ReadAllBytes($path)
  $u16 = { param($at) [BitConverter]::ToUInt16($bytes, $at) }
  $u32 = { param($at) [BitConverter]::ToUInt32($bytes, $at) }
  if ($bytes.Length -lt 64 -or (& $u16 0) -ne 0x5A4D) { throw "실행 파일이 아니다: $path" }
  $pe = & $u32 0x3C
  $optional = $pe + 24
  if ((& $u16 $optional) -ne 0x20B) { throw "64비트 실행 파일이 아니다: $path" }
  $table = $optional + (& $u16 ($pe + 20))
  $sections = foreach ($i in 0..((& $u16 ($pe + 6)) - 1)) {
    $at = $table + 40 * $i
    [pscustomobject]@{ Start = & $u32 ($at + 12); Size = [Math]::Max((& $u32 ($at + 8)), (& $u32 ($at + 16))); File = & $u32 ($at + 20) }
  }
  $toFile = {
    param($rva)
    $s = $sections | Where-Object { $rva -ge $_.Start -and $rva -lt $_.Start + $_.Size } | Select-Object -First 1
    if (-not $s) { throw "가져오기 표를 읽을 수 없다: $path" }
    $rva - $s.Start + $s.File
  }
  # 표의 번호, 항목 크기, 이름의 자리
  foreach ($kind in @(1, 20, 12), @(13, 32, 4)) {
    $rva = & $u32 ($optional + 112 + 8 * $kind[0])
    if (-not $rva) { continue }
    for ($at = & $toFile $rva; ($name = & $u32 ($at + $kind[2])); $at += $kind[1]) {
      $start = & $toFile $name
      $end = [Array]::IndexOf($bytes, [byte]0, [int]$start)
      [Text.Encoding]::ASCII.GetString($bytes, $start, $end - $start).ToLowerInvariant()
    }
  }
}

# Windows 10 1903부터 모든 PC에 있는 DLL. 새 이름이 나오면 Windows에 든 것인지 확인하고 더한다.
# api-ms-win-crt-*(C 런타임)는 일부러 뺐다. 실행 파일에 넣어 두므로 나오면 설정(.cargo/config.toml)이 빠진 것이다.
$SystemDlls = @(
  'advapi32', 'bcrypt', 'bcryptprimitives', 'combase', 'comctl32', 'crypt32', 'd3d11', 'dcomp', 'dwmapi', 'dwrite', 'dxgi',
  'gdi32', 'gdiplus', 'icuuc', 'imm32', 'kernel32', 'ntdll', 'ole32', 'oleaut32', 'rstrtmgr', 'secur32', 'shell32', 'uiautomationcore', 'user32',
  'userenv', 'winhttp', 'winmm', 'ws2_32'
)

function Get-UnexpectedDll([string[]]$names, [string[]]$allowed) {
  @($names | Sort-Object -Unique | Where-Object {
      $base = $_ -replace '\.dll$', ''
      $base -notin $allowed -and $base -notmatch '^api-ms-win-(core|shcore)-'
    })
}

function Find-InnoSetup([string]$given) {
  if ($given) {
    if (-not (Test-Path $given -PathType Leaf)) { throw "Inno Setup이 없다: $given" }
    return $given
  }
  $command = Get-Command ISCC.exe -ErrorAction SilentlyContinue
  $places = @(
    if ($command) { $command.Source }
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
  )
  $found = $places | Where-Object { Test-Path $_ -PathType Leaf } | Select-Object -First 1
  if (-not $found) { throw 'Inno Setup 6이 없다. https://jrsoftware.org/isdl.php 에서 설치하거나 -InnoSetup으로 ISCC.exe를 준다' }
  $found
}

# .pdb가 이 실행 파일과 한 빌드에서 나왔는지. 링커가 둘에 같은 번호(16바이트)를 적는다.
function Test-SymbolFile([string]$exe, [string]$pdb) {
  $latin = [Text.Encoding]::Latin1
  $id = [regex]::Match($latin.GetString([IO.File]::ReadAllBytes($exe)), '(?s)RSDS(?<id>.{16}).{4}dadb_app\.pdb\0')
  $id.Success -and $latin.GetString([IO.File]::ReadAllBytes($pdb)).Contains($id.Groups['id'].Value, [StringComparison]::Ordinal)
}

$iscc = Find-InnoSetup $InnoSetup
# 배포본에 함께 넣는 글. 고지가 지금 의존성과 다르면 만들지 않는다.
$license = Join-Path $root 'LICENSE'
$notices = Join-Path $root 'packaging/THIRD-PARTY-NOTICES.txt'
& (Join-Path $PSScriptRoot 'third_party_notices.ps1') -Check
if ($LASTEXITCODE -ne 0) { throw '제3자 고지가 의존성과 다르다' }
$built = -not $Exe
if ($built) {
  # 설정 창의 `정보`와 기록에 넣을 커밋. 커밋하지 않은 것이 있으면 그렇다고 적는다.
  $commit = git -C $root rev-parse --short=10 HEAD
  if ($LASTEXITCODE -ne 0) { throw '커밋을 알 수 없다' }
  if (git -C $root status --porcelain) { $commit += '-dirty' }
  $before = $env:DADB_BUILD_COMMIT
  $env:DADB_BUILD_COMMIT = $commit
  try { cargo build --release --locked -p dadb-app --manifest-path (Join-Path $root 'Cargo.toml') }
  finally { $env:DADB_BUILD_COMMIT = $before }
  if ($LASTEXITCODE -ne 0) { throw '빌드가 실패했다' }
  $target = $env:CARGO_TARGET_DIR ? $env:CARGO_TARGET_DIR : (Join-Path $root 'target')
  $Exe = Join-Path $target 'release/dadb-app.exe'
}
$Exe = (Resolve-Path $Exe).Path

$duckdb = & (Join-Path $PSScriptRoot 'fetch_duckdb.ps1') -Platform windows-amd64
if (-not $duckdb -or -not (Test-Path $duckdb -PathType Leaf)) { throw 'DuckDB 엔진을 받지 못했다' }

foreach ($file in $Exe, $duckdb) {
  $unexpected = Get-UnexpectedDll (Get-ImportedDll $file) $SystemDlls
  if ($unexpected) { throw "$(Split-Path $file -Leaf)이(가) Windows에 들어 있지 않을 수 있는 DLL을 부른다: $($unexpected -join ', ')" }
}

$info = (Get-Item $Exe).VersionInfo
$version = $info.ProductVersion
if ($info.ProductName -ne 'DA-DB' -or -not $version) { throw "실행 파일에 버전 정보가 없다: $Exe" }
$numbers = '{0}.{1}.{2}.{3}' -f $info.FileMajorPart, $info.FileMinorPart, $info.FileBuildPart, $info.FilePrivatePart

if (-not $OutDir) { $OutDir = Join-Path $root 'target/package' }
New-Item -ItemType Directory -Force $OutDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$setup = "DA-DB-$version-windows-x64-setup"
$zip = Join-Path $OutDir "DA-DB-$version-windows-x64.zip"

& $iscc /Qp "/DAppVersion=$version" "/DAppVersionNumbers=$numbers" "/DExeFile=$Exe" "/DDuckDbFile=$duckdb" "/DOutDir=$OutDir" "/DOutName=$setup" `
  "/DIconFile=$(Join-Path $root 'crates/app/resources/windows/dadb.ico')" "/DLicenseFile=$license" "/DNoticesFile=$notices" (Join-Path $root 'packaging/windows/dadb.iss')
if ($LASTEXITCODE -ne 0) { throw '설치 파일을 만들지 못했다' }

$stage = Join-Path ([IO.Path]::GetTempPath()) "dadb-package-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $stage | Out-Null
try {
  Copy-Item $Exe (Join-Path $stage 'DA-DB.exe')
  Copy-Item $duckdb $stage
  # 저장소의 LICENSE는 확장자가 없다. Windows에서 두 번 눌러 열리게 .txt를 붙인다.
  Copy-Item $license (Join-Path $stage 'LICENSE.txt')
  Copy-Item $notices $stage
  Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip -CompressionLevel Optimal -Force
} finally {
  Remove-Item -Recurse -Force $stage
}

$files = Get-Item (Join-Path $OutDir "$setup.exe"), $zip
# sha256sum -c로도 확인할 수 있는 형식(LF).
$sums = $files | ForEach-Object { "$((Get-FileHash $_ -Algorithm SHA256).Hash.ToLowerInvariant())  $($_.Name)`n" }
[IO.File]::WriteAllText((Join-Path $OutDir 'SHA256SUMS'), -join $sums)

# 심볼 묶음. 받은 사람의 오류 기록은 이것이 있어야 읽을 수 있다. 이미 만든 실행 파일을 받았으면 옆에 .pdb가 없을 수 있다.
$pdb = Join-Path (Split-Path $Exe -Parent) 'dadb_app.pdb'
if ((Test-Path $pdb -PathType Leaf) -and (Test-SymbolFile $Exe $pdb)) {
  $symbolDir = "$OutDir-symbols"
  New-Item -ItemType Directory -Force $symbolDir | Out-Null
  $stage = Join-Path ([IO.Path]::GetTempPath()) "dadb-symbols-$([guid]::NewGuid().ToString('N'))"
  New-Item -ItemType Directory $stage | Out-Null
  try {
    Copy-Item $Exe (Join-Path $stage 'DA-DB.exe')
    Copy-Item $pdb $stage
    Compress-Archive -Path (Join-Path $stage '*') -DestinationPath (Join-Path $symbolDir "DA-DB-$version-windows-x64-symbols.zip") -CompressionLevel Optimal -Force
  } finally {
    Remove-Item -Recurse -Force $stage
  }
} elseif ($built) {
  throw "이 빌드의 심볼 파일이 없다: $pdb"
} else {
  Write-Warning '실행 파일 옆에 같은 빌드의 dadb_app.pdb가 없어 심볼 묶음을 만들지 않았다'
}

"DA-DB $version"
foreach ($file in $files) { '{0}  {1:N1} MB' -f $file.Name, ($file.Length / 1MB) }
"둔 곳: $OutDir"
