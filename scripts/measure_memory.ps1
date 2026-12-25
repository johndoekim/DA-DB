#Requires -Version 7.0
<#
.SYNOPSIS
대기 메모리(앱을 띄우고 아무것도 하지 않을 때)를 잰다.

.DESCRIPTION
앱을 띄우고 WaitSeconds초 기다린 뒤 메모리 값을 읽고 앱을 끝낸다. Runs회 반복해 항목마다 중앙값을 낸다.
판정은 Private Bytes로 한다. 나머지는 참고값이다.
성능 카운터 이름은 Windows 언어에 따라 바뀌므로 Get-Counter 대신 지역화되지 않는 CIM 클래스를 쓴다.
측정 조건과 결과 기록 형식은 mydocs/manual/perf_measurement.md에 있다.

-Connect를 주면 측정 모드 연결로 앱이 PostgreSQL에 연결한 상태에서 잰다(로드맵 합격 기준: 연결하고 결과가 없는 상태).
-Connect에 ;로 여러 대상을 주면 대상마다 연결한다(#62, 연결 수에 따른 메모리). 대상은 모두 -Container의 서버여야 한다.
값을 읽은 뒤 -Container의 pg_stat_activity에 앱 연결이 대상마다 둘(에디터 연결 application_name='DA-DB'와 스키마 트리
연결 'DA-DB tree', #24·#62) 있는지 확인한다. 그 수가 아니면 그 회는 무효다. 비밀번호는 앱의 환경변수에만 넣고 출력하지 않는다. 테스트 컨테이너에만 쓴다.
-Tls로 측정 모드 연결의 TLS 모드(연결 파일의 값)를 정한다. 기본은 disable이다. TLS로 연결한 상태의 메모리를 잴 때는
TLS를 켠 테스트 컨테이너에 -Tls require로 붙는다(mydocs/manual/perf_measurement.md 4절).

앱은 사용자의 연결 목록 대신 예시 연결 파일(scripts/fixtures/measure_connections.toml, 연결 10개)을 복사한 임시 설정 폴더
(DADB_CONFIG_DIR)로 띄운다. 측정값이 사용자 파일에 따라 달라지지 않고, 사용자 파일을 읽거나 쓰지 않는다.

-Seed를 주면 그 폴더의 파일(하위 폴더 포함)을 회마다 설정 폴더에 다시 넣는다. 되살릴 에디터 탭이 있는 상태를 잴 때 쓴다
(scripts/fixtures/tabs10_seed, #61).

.PARAMETER Exe
실행 파일. 직접 준 상대 경로는 지금 폴더를, 기본값은 저장소 루트를 기준으로 푼다.

.EXAMPLE
pwsh scripts/measure_memory.ps1
pwsh scripts/measure_memory.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
pwsh scripts/measure_memory.ps1 -Connect postgres@localhost:55433/postgres -Password <테스트 비밀번호> -Container dadb-measure-tls -Tls require
pwsh scripts/measure_memory.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure -Expand big
pwsh scripts/measure_memory.ps1 -Connect 'postgres@localhost:55432/postgres;postgres@localhost:55432/postgres;postgres@localhost:55432/postgres' -Password <테스트 비밀번호> -Container dadb-measure
#>
param(
  [string]$Exe = 'target/release/dadb-app.exe',
  [ValidateRange(1, 100)] [int]$Runs = 5,
  [ValidateRange(1, 600)] [int]$WaitSeconds = 10,
  # 측정 모드 연결 대상(사용자@호스트:포트/DB). ;로 여러 대상을 준다. 비우면 연결하지 않는다.
  [string]$Connect = '',
  [string]$Password = '',
  # 연결을 확인할 Docker 컨테이너 이름. -Connect를 주면 필요하다.
  [string]$Container = '',
  # 측정 모드 연결의 TLS 모드(DADB_PROBE_TLS).
  [ValidateSet('disable', 'prefer', 'require', 'verify-full')] [string]$Tls = 'disable',
  # 연결한 뒤 스키마 트리에서 펼칠 스키마(DADB_PROBE_EXPAND, #24). 큰 스키마(scripts/prepare_big_schema.ps1)를 펼친 채 잴 때 쓴다.
  [string]$Expand = '',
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

$fixture = Join-Path $PSScriptRoot 'fixtures/measure_connections.toml'
$targets = @($Connect -split ';' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
foreach ($target in $targets) {
  if (-not ($target -match '^[^@]+@[^:/]+:\d+/.+$')) { throw "-Connect의 대상은 사용자@호스트:포트/DB 꼴이다: $target" }
}
if ($Connect -and -not $Container) { throw '-Connect를 주면 -Container도 준다(연결 확인용)' }
# 연결 수는 첫 대상의 사용자와 DB로 센다(pg_stat_activity는 서버의 모든 DB를 보인다).
$null = $Connect -and ($targets[0] -match '^(?<user>[^@]+)@[^:/]+:\d+/(?<db>.+)$')
$probeUser = if ($Connect) { $Matches.user } else { '' }
$probeDb = if ($Connect) { $Matches.db } else { '' }
# 대상마다 에디터 연결과 트리 연결이다.
$expectedConnections = 2 * $targets.Count

# 컨테이너의 pg_stat_activity에서 앱 연결 수를 센다.
function Get-AppConnectionCount {
  $count = docker exec $Container psql -U $probeUser -d $probeDb -Atc "select count(*) from pg_stat_activity where application_name in ('DA-DB', 'DA-DB tree')" 2>$null
  if ($LASTEXITCODE -ne 0) { return -1 }
  return [int]($count | Select-Object -First 1)
}

# GPU 전용 메모리와 공유 메모리(바이트). 내장 GPU는 전용 메모리가 없어 전용은 0이고 공유 쪽에 잡힌다.
function Get-GpuBytes([int]$procId) {
  $none = [pscustomobject]@{ Dedicated = $null; Shared = $null }
  try {
    $items = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory
  }
  catch {
    return $none
  }
  # 인스턴스 이름은 pid_{PID}_luid_... 꼴이다. WQL LIKE의 _는 와일드카드라 PowerShell에서 거른다.
  $mine = @($items | Where-Object { $_.Name -like "pid_$($procId)_*" })
  if ($mine.Count -eq 0) { return $none }
  [pscustomobject]@{
    Dedicated = ($mine | Measure-Object -Property DedicatedUsage -Sum).Sum
    Shared = ($mine | Measure-Object -Property SharedUsage -Sum).Sum
  }
}

# 개인 작업 집합(바이트). 성능 카운터를 읽지 못하면 없음으로 두고, 판정 값(Private Bytes)은 그대로 낸다.
function Get-PrivateWorkingSet([int]$procId) {
  try {
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess = $procId"
  }
  catch {
    return $null
  }
  if ($perf) { [long]$perf.WorkingSetPrivate } else { $null }
}

function Measure-Once {
  $psi = [Diagnostics.ProcessStartInfo]::new($exePath)
  $psi.UseShellExecute = $false
  # 측정 모드로 뜨면 바로 종료하거나 측정을 돌리므로 물려받은 값이 있어도 지운다.
  foreach ($name in 'DADB_STARTUP_PROBE', 'DADB_SCROLL_PROBE', 'DADB_CANCEL_PROBE', 'DADB_PROBE_CONNECT', 'DADB_PROBE_PASSWORD',
    'DADB_PROBE_TLS', 'DADB_PROBE_DRIVER', 'DADB_PROBE_EXPAND') {
    $psi.Environment.Remove($name) | Out-Null
  }
  if ($Connect) {
    $psi.Environment['DADB_PROBE_CONNECT'] = $Connect
    $psi.Environment['DADB_PROBE_PASSWORD'] = $Password
    $psi.Environment['DADB_PROBE_TLS'] = $Tls
    if ($Expand) { $psi.Environment['DADB_PROBE_EXPAND'] = $Expand }
  }
  Copy-Item $fixture (Join-Path $configDir 'connections.toml') -Force
  # 앱이 작업 공간을 고쳐 써도 회마다 같은 상태에서 시작한다.
  if ($seedPath) { Get-ChildItem -LiteralPath $seedPath | Copy-Item -Destination $configDir -Recurse -Force }
  $psi.Environment['DADB_CONFIG_DIR'] = $configDir
  # Windows 표시 언어가 다른 PC에서도 같은 화면을 잰다(#152).
  $psi.Environment['DADB_PROBE_LANGUAGE'] = 'ko'
  # 창을 열지 못하면 메시지 상자 없이 바로 종료 코드 1로 끝나게 한다. 상자가 앱을 붙잡으면 실패한 앱을 잰다(#26).
  $psi.Environment['DADB_NO_ERROR_BOX'] = '1'
  $proc = [Diagnostics.Process]::Start($psi)
  try {
    Start-Sleep -Seconds $WaitSeconds
    if ($proc.HasExited) { throw "앱이 ${WaitSeconds}초 안에 종료됐다(종료 코드 $($proc.ExitCode))" }
    $proc.Refresh()
    $privateWorkingSet = Get-PrivateWorkingSet $proc.Id
    $gpu = Get-GpuBytes $proc.Id
    $connections = if ($Connect) { Get-AppConnectionCount } else { $null }
    [pscustomobject]@{
      PrivateBytes = $proc.PrivateMemorySize64
      WorkingSet = $proc.WorkingSet64
      PrivateWorkingSet = $privateWorkingSet
      GpuDedicated = $gpu.Dedicated
      GpuShared = $gpu.Shared
      # 연결 측정에서 앱 연결이 대상마다 정확히 둘(에디터와 트리)이 아니면 무효다.
      Valid = (-not $Connect) -or ($connections -eq $expectedConnections)
      Connections = $connections
    }
  }
  finally {
    if (-not $proc.HasExited) { $proc.Kill(); $proc.WaitForExit() }
  }
}

function Format-MB($bytes) { if ($null -eq $bytes) { '없음' } else { '{0:N1}' -f ($bytes / 1MB) } }

function Get-Median($values) {
  $sorted = @($values | Where-Object { $null -ne $_ } | Sort-Object)
  if ($sorted.Count -eq 0) { return $null }
  $mid = [int][math]::Floor($sorted.Count / 2)
  if ($sorted.Count % 2 -eq 1) { return $sorted[$mid] }
  return ($sorted[$mid - 1] + $sorted[$mid]) / 2
}

# 사용자의 연결 목록 대신 예시 연결 파일(연결 10개)이 든 임시 폴더를 쓴다. 측정값이 사용자 파일에 따라 달라지지 않는다.
# 인자를 다 본 뒤에 만든다. 인자 오류로 멈출 때 폴더가 남지 않는다.
$configDir = Join-Path ([IO.Path]::GetTempPath()) "dadb_config_$([guid]::NewGuid())"
$condition = if ($Connect) { "연결함(대상 $($targets.Count)개: $Connect, TLS 모드 $Tls)" } else { '연결 안 함' }
"조건: $condition" | Out-Host
try {
  New-Item -ItemType Directory $configDir | Out-Null
  $all = for ($i = 1; $i -le $Runs; $i++) {
    $r = Measure-Once
    $mark = if ($Connect) { if ($r.Valid) { ', 연결 확인' } else { ", 무효(앱 연결 수 $($r.Connections))" } } else { '' }
    "{0}회: Private Bytes {1} MB, 개인 작업 집합 {2} MB, Working Set {3} MB, GPU 전용 {4} MB, GPU 공유 {5} MB{6}" -f $i,
      (Format-MB $r.PrivateBytes), (Format-MB $r.PrivateWorkingSet), (Format-MB $r.WorkingSet),
      (Format-MB $r.GpuDedicated), (Format-MB $r.GpuShared), $mark | Out-Host
    $r
  }
}
finally {
  Remove-Item -Recurse -Force $configDir -ErrorAction SilentlyContinue
}
$results = @($all | Where-Object Valid)
if ($results.Count -eq 0) { throw '유효한 회가 없다' }

$privateMedian = Get-Median $results.PrivateBytes
''
"중앙값(MB, 유효한 $($results.Count)회)"
"  Private Bytes:  $(Format-MB $privateMedian)"
"  개인 작업 집합: $(Format-MB (Get-Median $results.PrivateWorkingSet))"
"  Working Set:    $(Format-MB (Get-Median $results.WorkingSet))"
"  GPU 전용 메모리: $(Format-MB (Get-Median $results.GpuDedicated))"
"  GPU 공유 메모리: $(Format-MB (Get-Median $results.GpuShared))"
$verdict = if ($privateMedian -lt 150MB) { '통과' } else { '초과' }
"판정(목표 150 MB 미만, Private Bytes 중앙값 기준): $verdict"
if ($Summary) {
  $values = @($results | ForEach-Object { [math]::Round($_.PrivateBytes / 1MB, 2) })
  @{ verdict = $verdict; runs = $Runs; valid = $results.Count; series = @(@{ name = '대기 메모리'; unit = 'MB'; judge = $true; values = $values }) } |
    ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $Summary -Encoding utf8NoBOM
}
