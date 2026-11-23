#Requires -Version 7.0
<#
.SYNOPSIS
10만 행 결과 표를 스크롤하는 동안의 프레임 작업 시간을 재고 16.7ms 기준으로 판정한다.

.DESCRIPTION
측정용 빌드(frame-probe 기능)를 DADB_SCROLL_PROBE 환경변수와 측정 모드 연결(-Connect)로 띄운다.
앱은 PostgreSQL에서 실제 결과 10만 행 × 20열(scroll_probe.rs의 SCROLL_SQL)을 다 받은 뒤
"loaded" 줄을 쓰고 2초 기다린다. 이때 이 스크립트가 메모리를 읽는다. 그 뒤 앱은 시나리오(-Scenarios, 기본 S1·S2·S3)대로
스스로 스크롤하며 GPUI 프로파일러의 프레임 기록을 파일에 쓰고 종료한다.
판정: 유효한 회 모두에서 S1·S2의 모든 프레임 작업 시간이 16.7ms 이하이면 통과. S1·S2를 모두 돌리지 않거나
조사용 실행(S0·S1b, -NoThrottle, -Sql)이면 판정하지 않는다. 조사용 실행은 못 잰 프레임이 있어도 무효로 하지 않는다.
측정 조건(잠금 해제, 창 활성, AC 전원)과 결과 기록 형식은 mydocs/manual/perf_measurement.md에 있다.

.EXAMPLE
cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호>
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440 -Scenarios S1,S1b,S0 -Priority High
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440 -Scenarios S1 -NoThrottle

결과 파일은 target/measure/scroll-<창>-<시각>-<회>.txt로 보관한다. 분석은 scripts/analyze_scroll.ps1로 한다.
#>
param(
  [string]$Exe = 'target/frame-probe/release/dadb-app.exe',
  [ValidateRange(1, 1000)] [int]$Runs = 5,
  [ValidateRange(10, 7200)] [int]$TimeoutSeconds = 600,
  # 측정 창 크기(가로x세로, 논리 픽셀). 비우면 앱 기본값 1280x800.
  [ValidatePattern('^(\d{3,5}x\d{3,5})?$')] [string]$Window = '',
  # 측정 모드 연결 대상(사용자@호스트:포트/DB). 테스트 컨테이너만 쓴다.
  [Parameter(Mandatory)] [ValidatePattern('^[^@]+@[^:/]+:\d+/.+$')] [string]$Connect,
  [string]$Password = '',
  # 돌릴 시나리오(쉼표로 나눈 이름). S0·S1b는 조사용이다.
  [ValidatePattern('^(S0|S1|S1b|S2|S3)(,(S0|S1|S1b|S2|S3))*$')] [string]$Scenarios = 'S1,S2,S3',
  # 측정 프로세스의 우선순위.
  [ValidateSet('Normal', 'AboveNormal', 'High')] [string]$Priority = 'Normal',
  # 측정 프로세스의 코어 마스크(0x로 시작하는 16진수). 비우면 바꾸지 않는다.
  [ValidatePattern('^(0x[0-9a-fA-F]+)?$')] [string]$Affinity = '',
  # 조사용: 측정 프로세스와 UI 스레드의 실행 속도 전원 제한(EcoQoS)을 끈다.
  [switch]$NoThrottle,
  # 조사용: 측정 쿼리를 바꾼다. 비우면 scroll_probe.rs의 SCROLL_SQL.
  [string]$Sql = ''
)
$ErrorActionPreference = 'Stop'

$BudgetUs = 16667
$Judged = @('S1', 'S2')
# 프레임이 없거나 못 잰 프레임이 있으면 그 회를 무효로 하는 시나리오(S3는 참고라 보지 않는다).
$Checked = @('S0', 'S1', 'S1b', 'S2')
$scenarioList = @($Scenarios -split ',')
# 조사용 실행(S0·S1b, -NoThrottle, -Sql을 넣은 실행)은 못 잰 프레임이 있어도 무효로 하지 않고 판정도 하지 않는다.
# 못 잰 프레임은 대개 느린 프레임이라, 그런 회를 버리면 조사 대상이 빠진다(#17).
$Investigation = $NoThrottle -or [bool]$Sql -or @($scenarioList | Where-Object { $_ -in 'S0', 'S1b' }).Count -gt 0
# 결과 파일 헤더에 앱이 다시 읽어 남기는 값의 기댓값. v2·v3 파일에는 없고 늘 기본값이다.
$expectedThrottle = if ($NoThrottle) { 'off/off' } else { 'default/default' }
$expectedSql = if ($Sql) { 'custom' } else { 'default' }
$requestedAffinity = if ($Affinity) { [Convert]::ToInt64($Affinity.Substring(2), 16) } else { $null }

$repoRoot = Split-Path $PSScriptRoot -Parent
$exePath = if ([IO.Path]::IsPathRooted($Exe)) { $Exe } else { Join-Path $repoRoot $Exe }
if (-not (Test-Path $exePath)) {
  throw "실행 파일이 없다: $exePath (먼저 cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe)"
}

function Get-Percentile([double[]]$sorted, [double]$p) {
  if ($sorted.Count -eq 0) { return $null }
  $index = [math]::Ceiling($p * $sorted.Count) - 1
  return $sorted[[math]::Max(0, [math]::Min($index, $sorted.Count - 1))]
}

function Format-Ms($us) { if ($null -eq $us) { '-' } else { '{0:N2}' -f ($us / 1000) } }

# 잠금 화면(LogonUI)이 떠 있으면 잠긴 것이다. 잠겨 있어도 앱은 창이 활성이라고 보고하므로 따로 본다.
function Test-SessionLocked { [bool](Get-Process LogonUI -ErrorAction SilentlyContinue) }

# 프로세스에서 다시 읽은 실행 조건.
function Get-Condition([Diagnostics.Process]$proc) {
  $proc.Refresh()
  [pscustomobject]@{
    Priority = $proc.PriorityClass.ToString()
    Affinity = $proc.ProcessorAffinity.ToInt64()
  }
}

function Measure-Once([int]$index) {
  $resultFile = Join-Path ([IO.Path]::GetTempPath()) "dadb_scroll_$([guid]::NewGuid()).txt"
  $psi = [Diagnostics.ProcessStartInfo]::new($exePath)
  $psi.UseShellExecute = $false
  foreach ($name in 'DADB_STARTUP_PROBE', 'DADB_CANCEL_PROBE', 'DADB_SCROLL_PROBE_WINDOW', 'DADB_SCROLL_PROBE_SCENARIOS',
    'DADB_SCROLL_PROBE_SQL', 'DADB_SCROLL_PROBE_THROTTLE') {
    $psi.Environment.Remove($name) | Out-Null
  }
  $psi.Environment['DADB_SCROLL_PROBE'] = $resultFile
  $psi.Environment['DADB_PROBE_CONNECT'] = $Connect
  $psi.Environment['DADB_PROBE_PASSWORD'] = $Password
  $psi.Environment['DADB_SCROLL_PROBE_SCENARIOS'] = $Scenarios
  if ($Window) { $psi.Environment['DADB_SCROLL_PROBE_WINDOW'] = $Window }
  if ($Sql) { $psi.Environment['DADB_SCROLL_PROBE_SQL'] = $Sql }
  if ($NoThrottle) { $psi.Environment['DADB_SCROLL_PROBE_THROTTLE'] = 'off' }

  $lockedAtStart = Test-SessionLocked
  $proc = [Diagnostics.Process]::Start($psi)
  $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
  try {
    # 실행 조건은 띄운 직후 설정하고, 측정이 시작되기 직전("loaded")에 다시 읽는다.
    $proc.PriorityClass = [Diagnostics.ProcessPriorityClass]$Priority
    if ($null -ne $requestedAffinity) { $proc.ProcessorAffinity = [IntPtr]$requestedAffinity }
    $condition = Get-Condition $proc
    # 적재가 끝나 "loaded" 줄이 나오면 메모리를 읽는다(앱이 2초 기다린다).
    $memory = $null
    while (-not $proc.HasExited -and (Get-Date) -lt $deadline) {
      if ((Test-Path $resultFile) -and (Get-Content $resultFile -TotalCount 1) -match '^loaded (\d+)') {
        $loadedMs = [long]$Matches[1]
        $condition = Get-Condition $proc
        $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess = $($proc.Id)" -ErrorAction SilentlyContinue
        $memory = [pscustomobject]@{
          LoadedMs = $loadedMs
          PrivateBytes = $proc.PrivateMemorySize64
          WorkingSet = $proc.WorkingSet64
          PrivateWorkingSet = if ($perf) { [long]$perf.WorkingSetPrivate } else { $null }
        }
        break
      }
      Start-Sleep -Milliseconds 100
    }
    $remaining = [math]::Max(0, ($deadline - (Get-Date)).TotalMilliseconds)
    if (-not $proc.WaitForExit([int]$remaining)) {
      $proc.Kill()
      throw "${index}회: ${TimeoutSeconds}초 안에 끝나지 않았다"
    }
    $lockedAtEnd = Test-SessionLocked
    if (-not (Test-Path $resultFile)) { throw "${index}회: 결과 파일이 없다(종료 코드 $($proc.ExitCode))" }
    $conditionLine = '# condition priority={0} affinity=0x{1:X}' -f $condition.Priority, $condition.Affinity
    Add-Content -Path $resultFile -Value $conditionLine -Encoding utf8NoBOM
    $lines = Get-Content $resultFile
  }
  finally {
    if (-not $proc.HasExited) { $proc.Kill() }
    if (Test-Path $resultFile) {
      # 결과 파일은 판정 근거라 지우지 않고 보관한다.
      $label = if ($Window) { $Window } else { 'default' }
      $kept = Join-Path $measureDir ("scroll-{0}-{1}-{2}.txt" -f $label, $stamp, $index)
      Move-Item $resultFile $kept -Force
    }
  }

  $header = $lines | Where-Object { $_ -like '# frame-probe*' } | Select-Object -First 1
  $fields = @{}
  if ($header) { foreach ($m in [regex]::Matches($header, '(\w+)=(\S+)')) { $fields[$m.Groups[1].Value] = $m.Groups[2].Value } }
  $records = foreach ($line in $lines) {
    $parts = $line -split "`t"
    if ($parts.Count -ge 7 -and $parts[0] -in $scenarioList) {
      $optional = { param($i) if ($parts.Count -le $i -or $parts[$i] -eq '-') { $null } else { [double]$parts[$i] } }
      [pscustomobject]@{
        Scenario = $parts[0]
        WorkUs = & $optional 1
        DrawUs = [double]$parts[2]
        Missed = if ($parts[3] -eq '-') { $null } else { [long]$parts[3] }
        LayoutUs = [double]$parts[4]; PrepaintUs = [double]$parts[5]; PaintUs = [double]$parts[6]
        CpuUs = & $optional 7
        Faults = & $optional 8
        AtUs = & $optional 9
      }
    }
  }
  $stats = foreach ($scenario in $scenarioList) {
    $frames = @($records | Where-Object Scenario -eq $scenario)
    $measured = @($frames | Where-Object { $null -ne $_.WorkUs })
    $work = [double[]]@($measured.WorkUs | Sort-Object)
    [pscustomobject]@{
      Scenario = $scenario
      Frames = $frames.Count
      Unmeasured = $frames.Count - $measured.Count
      MedianUs = Get-Percentile $work 0.5
      P99Us = Get-Percentile $work 0.99
      MaxUs = if ($work.Count) { $work[-1] } else { $null }
      OverBudget = @($measured | Where-Object { $_.WorkUs -gt $BudgetUs }).Count
      Missed = ($measured | Measure-Object -Property Missed -Sum).Sum
      MaxLayoutUs = ($frames | Measure-Object -Property LayoutUs -Maximum).Maximum
      MaxPrepaintUs = ($frames | Measure-Object -Property PrepaintUs -Maximum).Maximum
      MaxPaintUs = ($frames | Measure-Object -Property PaintUs -Maximum).Maximum
      WorkSorted = $work
    }
  }
  $done = $lines -contains 'done'
  $active = $fields['active'] -eq 'true'
  $invalidReasons = @()
  if (-not $done) { $invalidReasons += 'done 줄 없음' }
  if (-not $active) { $invalidReasons += '창 비활성' }
  if ($lockedAtStart -or $lockedAtEnd) { $invalidReasons += 'PC 잠김' }
  # v2 파일(#17 이전 빌드)에는 scenarios가 없고 늘 기본 시나리오를 돈다.
  $recordedScenarios = if ($fields.ContainsKey('scenarios')) { $fields['scenarios'] } else { 'S1,S2,S3' }
  if ($recordedScenarios -ne $Scenarios) { $invalidReasons += "시나리오가 요청과 다름(요청 $Scenarios, 기록 $recordedScenarios)" }
  $recordedThrottle = if ($fields.ContainsKey('throttle')) { $fields['throttle'] } else { 'default/default' }
  if ($recordedThrottle -ne $expectedThrottle) { $invalidReasons += "전원 제한이 요청과 다름(요청 $expectedThrottle, 기록 $recordedThrottle)" }
  $recordedSql = if ($fields.ContainsKey('sql')) { $fields['sql'] } else { 'default' }
  if ($recordedSql -ne $expectedSql) { $invalidReasons += "측정 쿼리가 요청과 다름(요청 $expectedSql, 기록 $recordedSql)" }
  if ($condition.Priority -ne $Priority) { $invalidReasons += "우선순위가 요청과 다름(요청 $Priority, 실제 $($condition.Priority))" }
  if ($null -ne $requestedAffinity -and $condition.Affinity -ne $requestedAffinity) {
    $invalidReasons += "코어 마스크가 요청과 다름(요청 $Affinity, 실제 0x{0:X})" -f $condition.Affinity
  }
  foreach ($s in $stats | Where-Object { $_.Scenario -in $Checked }) {
    if ($s.Frames -eq 0) { $invalidReasons += "$($s.Scenario) 프레임 없음" }
    if ($s.Unmeasured -gt 0 -and -not $Investigation) { $invalidReasons += "$($s.Scenario) 못 잰 프레임 $($s.Unmeasured)개" }
  }
  [pscustomobject]@{
    Index = $index
    Fields = $fields
    Condition = $conditionLine
    Memory = $memory
    Stats = $stats
    Valid = $invalidReasons.Count -eq 0
    InvalidReasons = $invalidReasons
  }
}

$measureDir = Join-Path $repoRoot 'target/measure'
New-Item -ItemType Directory -Force $measureDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
"결과 파일: $measureDir/scroll-*-$stamp-*.txt" | Out-Host

$results = for ($i = 1; $i -le $Runs; $i++) {
  $r = Measure-Once $i
  $f = $r.Fields
  "== {0}회: window={1} actual={2} physical={3} scale={4} refresh_hz={5} active={6} rows={7} {8}" -f $i, $f['window'], $f['actual'],
    $f['physical'], $f['scale'], $f['refresh_hz'], $f['active'], $f['rows'],
    $(if ($r.Valid) { '유효' } else { "무효(" + ($r.InvalidReasons -join ', ') + ")" }) | Out-Host
  "   scenarios={0} cycles_per_us={1}/{2} journal_lost={3} throttle={4} sql={5} {6}" -f $f['scenarios'], $f['cycles_per_us'],
    $f['cycles_per_us_end'], $f['journal_lost'], $f['throttle'], $f['sql'], ($r.Condition -replace '^# condition ', '') | Out-Host
  if ($r.Memory) {
    "   적재 {0:N0} ms, 적재 후 메모리: Private Bytes {1:N1} MB, 개인 작업 집합 {2:N1} MB, Working Set {3:N1} MB" -f $r.Memory.LoadedMs,
      ($r.Memory.PrivateBytes / 1MB), ($r.Memory.PrivateWorkingSet / 1MB), ($r.Memory.WorkingSet / 1MB) | Out-Host
  }
  foreach ($s in $r.Stats) {
    "   {0}: 프레임 {1}, 못 잰 {2}, 작업 중앙값 {3} / 99% {4} / 최대 {5} ms, 16.7ms 초과 {6}, 놓친 갱신 {7}, 단계 최대(layout/prepaint/paint) {8}/{9}/{10} ms" -f $s.Scenario,
      $s.Frames, $s.Unmeasured, (Format-Ms $s.MedianUs), (Format-Ms $s.P99Us), (Format-Ms $s.MaxUs), $s.OverBudget, $s.Missed,
      (Format-Ms $s.MaxLayoutUs), (Format-Ms $s.MaxPrepaintUs), (Format-Ms $s.MaxPaintUs) | Out-Host
  }
  $r
}

$valid = @($results | Where-Object Valid)
''
"종합 (유효 {0}/{1}회)" -f $valid.Count, $Runs
foreach ($scenario in $scenarioList) {
  $all = [double[]]@($valid | ForEach-Object { ($_.Stats | Where-Object Scenario -eq $scenario).WorkSorted } | Sort-Object)
  $over = ($valid | ForEach-Object { ($_.Stats | Where-Object Scenario -eq $scenario).OverBudget } | Measure-Object -Sum).Sum
  "  {0}{1}: 프레임 {2}, 작업 중앙값 {3} / 99% {4} / 최대 {5} ms, 16.7ms 초과 {6}" -f $scenario, $(if ($scenario -in $Judged) { '(판정)' } else { '(참고)' }),
    $all.Count, (Format-Ms (Get-Percentile $all 0.5)), (Format-Ms (Get-Percentile $all 0.99)), (Format-Ms $(if ($all.Count) { $all[-1] })), $over
}
$verdict = if ($Investigation) {
  # S0·S1b가 없어도 -NoThrottle이나 -Sql을 넣었으면 판정 측정이 아니다.
  '판정 안 함(조사용 실행이다)'
}
elseif (@($Judged | Where-Object { $_ -notin $scenarioList }).Count -gt 0) {
  '판정 안 함(S1·S2를 모두 돌리지 않았다)'
}
elseif ($valid.Count -lt $Runs) {
  '판정 불가(무효인 회가 있다)'
}
elseif (@($valid | ForEach-Object { $_.Stats | Where-Object { $_.Scenario -in $Judged -and $_.OverBudget -gt 0 } }).Count -eq 0) {
  '통과'
}
else {
  '초과'
}
"판정(S1·S2 모든 프레임 작업 시간 16.7ms 이하): $verdict"
