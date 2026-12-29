#Requires -Version 7.0
<#
.SYNOPSIS
DuckDB 엔진의 공식 라이브러리를 받아 target/duckdb/<버전>/에 둔다(#186).

.DESCRIPTION
라이브러리는 저장소와 실행 파일에 넣지 않는다. 개발 빌드와 시험은 여기 둔 것을 부르고, 배포본에는 package.ps1이 실행 파일 옆에 넣는다.
받은 파일의 SHA-256이 아래에 고정한 값과 다르면 쓰지 않는다. 이미 받았으면 다시 받지 않는다.

버전을 올릴 때는 crates/drivers/duckdb/src/engine.rs의 ENGINE_VERSION과 아래의 값을 함께 고친다.

.EXAMPLE
pwsh scripts/fetch_duckdb.ps1
#>
param(
  # 받을 라이브러리. 주지 않으면 이 컴퓨터의 것이다.
  [ValidateSet('', 'windows-amd64', 'linux-amd64')]
  [string]$Platform = ''
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$Version = 'v2.0.1'
$Files = @{
  'windows-amd64' = @{
    Name    = 'duckdb.dll'
    Archive = 'd51f23831423b82418ee1d5bae324484f9fbe4a2c2424fa5b6be3392453c62ce'
    Library = 'b20c708edfa245f313701d2a97be5c04d4c8fa1a12ae685d0db5f354fcff665d'
  }
  'linux-amd64'   = @{
    Name    = 'libduckdb.so'
    Archive = 'e25502612fed533a243b61f23a2a574daad030e7e88906222a5f0ab30d06769e'
    Library = '8c21ed8e6016bda56658332f00cc3c36c9fe37950a18ce5fd25d963d848e2b8b'
  }
}

if (-not $Platform) { $Platform = $IsWindows ? 'windows-amd64' : 'linux-amd64' }
$file = $Files[$Platform]
$folder = Join-Path (Split-Path $PSScriptRoot -Parent) "target/duckdb/$Version"
$library = Join-Path $folder $file.Name

function Test-Hash([string]$path, [string]$expected) {
  (Test-Path $path) -and (Get-FileHash -Algorithm SHA256 $path).Hash -eq $expected
}

if (Test-Hash $library $file.Library) {
  Write-Output $library
  return
}

$work = Join-Path ([IO.Path]::GetTempPath()) "dadb-duckdb-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $work | Out-Null
try {
  $archive = Join-Path $work 'library.tar.gz'
  $url = "https://github.com/duckdb/duckdb/releases/download/$Version/duckdb-shared-libs-$Platform.tar.gz"
  Invoke-WebRequest -Uri $url -OutFile $archive -MaximumRetryCount 3 -RetryIntervalSec 5
  if (-not (Test-Hash $archive $file.Archive)) { throw "받은 파일의 SHA-256이 다르다: $url" }
  # Git Bash에서 부르면 잡히는 GNU tar는 `C:`를 다른 컴퓨터의 이름으로 읽는다. 드라이브가 든 경로를 넘기지 않는다.
  Push-Location $work
  try { tar -xzf 'library.tar.gz' $file.Name } finally { Pop-Location }
  if ($LASTEXITCODE) { throw "압축을 풀지 못했다: $archive" }
  $unpacked = Join-Path $work $file.Name
  if (-not (Test-Hash $unpacked $file.Library)) { throw "라이브러리의 SHA-256이 다르다: $unpacked" }
  New-Item -ItemType Directory -Force $folder | Out-Null
  Move-Item -Force $unpacked $library
}
finally {
  Remove-Item -Recurse -Force $work
}
Write-Output $library
