#Requires -Version 7.0
<#
.SYNOPSIS
콜드 스타트(실행부터 에디터에 입력할 수 있을 때까지)를 잰다.

.DESCRIPTION
회마다 결과 파일 경로를 DADB_STARTUP_PROBE 환경변수에 넣고 앱을 띄운다.
앱은 에디터에 포커스를 준 뒤 첫 프레임을 그린 시각(UNIX epoch 밀리초)을 그 파일에 쓰고 종료한다.
띄우기 직전 시각과의 차이가 그 회의 콜드 스타트다. 버리는 회(Warmup) 뒤 Runs회를 재서 중앙값으로 판정한다.
측정 조건과 결과 기록 형식은 mydocs/manual/perf_measurement.md에 있다.

앱은 사용자의 연결 목록 대신 예시 연결 파일(scripts/fixtures/measure_connections.toml, 연결 10개)을 복사한 임시 설정 폴더
(DADB_CONFIG_DIR)로 띄운다. 측정값이 사용자 파일에 따라 달라지지 않고, 사용자 파일을 읽거나 쓰지 않는다.

-Seed를 주면 그 폴더의 파일(하위 폴더 포함)을 회마다 설정 폴더에 다시 넣는다. 되살릴 에디터 탭이 있는 시작을 잴 때 쓴다
(scripts/fixtures/tabs10_seed, #61).

.PARAMETER Exe
실행 파일. 직접 준 상대 경로는 지금 폴더를, 기본값은 저장소 루트를 기준으로 푼다.

.EXAMPLE
pwsh scripts/measure_startup.ps1
pwsh scripts/measure_startup.ps1 -Runs 20
#>
param(
  [string]$Exe = 'target/release/dadb-app.exe',
  [ValidateRange(1, 1000)] [int]$Runs = 10,
  [ValidateRange(0, 100)] [int]$Warmup = 1,
  [ValidateRange(1, 600)] [int]$TimeoutSeconds = 30,
  # 설정 폴더에 회마다 미리 넣을 파일이 든 폴더(예: scripts/fixtures/tabs10_seed, 되살릴 탭 10개). 비우면 넣지 않는다.
  [string]$Seed = '',
  # 회마다의 값을 쓸 파일(JSON). compare_perf.ps1이 읽는다.
  [string]$Summary = ''
)
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path $PSScriptRoot -Parent
$exePath = if ($PSBoundParameters.ContainsKey('Exe')) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Exe) } else { Join-Path $repoRoot $Exe }
if (-not (Test-Path $exePath)) { throw "실행 파일이 없다: $exePath (먼저 cargo build --release -p dadb-app)" }
$seedPath = if ($Seed) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Seed) } else { '' }
if ($seedPath -and -not (Test-Path -LiteralPath $seedPath -PathType Container)) { throw "-Seed 폴더가 없다: $seedPath" }

# 사용자의 연결 목록 대신 예시 연결 파일(연결 10개)이 든 임시 폴더를 쓴다. 측정값이 사용자 파일에 따라 달라지지 않는다.
$configDir = Join-Path ([IO.Path]::GetTempPath()) "dadb_config_$([guid]::NewGuid())"
New-Item -ItemType Directory $configDir | Out-Null
$fixture = Join-Path $PSScriptRoot 'fixtures/measure_connections.toml'

function Measure-Once([int]$index) {
  $readyFile = Join-Path ([IO.Path]::GetTempPath()) "dadb_ready_$([guid]::NewGuid()).txt"
  Copy-Item $fixture (Join-Path $configDir 'connections.toml') -Force
  # 앱이 작업 공간을 고쳐 써도 회마다 같은 상태에서 시작한다.
  if ($seedPath) { Get-ChildItem -LiteralPath $seedPath | Copy-Item -Destination $configDir -Recurse -Force }
  $psi = [Diagnostics.ProcessStartInfo]::new($exePath)
  $psi.UseShellExecute = $false
  $psi.Environment['DADB_STARTUP_PROBE'] = $readyFile
  $psi.Environment['DADB_CONFIG_DIR'] = $configDir
  # 창을 열지 못하면 메시지 상자 없이 바로 종료 코드 1로 끝나게 한다(#26).
  $psi.Environment['DADB_NO_ERROR_BOX'] = '1'

  $startMs = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
  $proc = [Diagnostics.Process]::Start($psi)
  try {
    if (-not $proc.WaitForExit($TimeoutSeconds * 1000)) {
      throw "${index}회: ${TimeoutSeconds}초 안에 끝나지 않았다"
    }
    if (-not (Test-Path $readyFile)) { throw "${index}회: 결과 파일이 없다(앱이 준비 시각을 쓰지 못함, 종료 코드 $($proc.ExitCode))" }
    $readyMs = [long](Get-Content $readyFile -Raw).Trim()
    return $readyMs - $startMs
  }
  finally {
    # 시간을 넘겼거나 결과를 읽지 못해도 앱을 남기지 않고 결과 파일을 지운다.
    if (-not $proc.HasExited) { $proc.Kill(); $proc.WaitForExit() }
    if (Test-Path $readyFile) { Remove-Item $readyFile }
  }
}

try {
  for ($i = 1; $i -le $Warmup; $i++) {
    $ms = Measure-Once $i
    "버림 {0}회: {1} ms" -f $i, $ms
  }

  $values = for ($i = 1; $i -le $Runs; $i++) {
    $ms = Measure-Once $i
    "{0,2}회: {1} ms" -f $i, $ms | Out-Host
    $ms
  }
}
finally {
  Remove-Item -Recurse -Force $configDir -ErrorAction SilentlyContinue
}

$sorted = @($values | Sort-Object)
$mid = [int][math]::Floor($sorted.Count / 2)
$median = if ($sorted.Count % 2 -eq 1) { $sorted[$mid] } else { ($sorted[$mid - 1] + $sorted[$mid]) / 2 }
$max = $sorted[-1]
$size = (Get-Item $exePath).Length

''
"중앙값: $median ms"
"최댓값: $max ms"
$verdict = if ($median -lt 1000) { '통과' } else { '초과' }
"판정(목표 1000 ms 미만, 중앙값 기준): $verdict"
"실행 파일: {0:N0} 바이트 ({1:N1} MB)" -f $size, ($size / 1MB)
if ($Summary) {
  @{ verdict = $verdict; runs = $Runs; valid = @($values).Count; series = @(@{ name = '콜드 스타트'; unit = 'ms'; judge = $true; values = @($values) }) } |
    ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $Summary -Encoding utf8NoBOM
}
