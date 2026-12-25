#Requires -Version 7.0
<#
.SYNOPSIS
10만 행 결과 표를 스크롤하는 동안의 프레임 작업 시간과 놓친 화면 갱신을 재고 판정한다.

.DESCRIPTION
측정용 빌드(frame-probe 기능)를 DADB_SCROLL_PROBE 환경변수와 측정 모드 연결(-Connect)로 띄운다.
앱은 PostgreSQL에서 실제 결과 10만 행 × 20열(scroll_probe.rs의 SCROLL_SQL)을 다 받은 뒤
"loaded" 줄을 쓰고 2초 기다린다. 이때 이 스크립트가 메모리를 읽는다. 그 뒤 앱은 시나리오(-Scenarios, 기본 S1·S2·S3)대로
스스로 스크롤하며 GPUI 프로파일러의 프레임 기록을 파일에 쓰고 종료한다.
판정(#17에서 정함): 유효한 회를 합쳐 놓친 화면 갱신이 S1 0.5% 이하, S2 0.1% 이하이면 통과.
무효인 회는 다른 프로세스 CPU나 창 비활성 때문일 때만 다시 잰다(유효한 회가 -Runs개가 되거나 시도가 -Runs의 2배가
될 때까지). 못 잰 프레임처럼 느린 회와 함께 오는 이유나 다시 재도 같은 이유(요청과 다른 조건)로 무효이면 더 재지 않고,
PC가 잠겨도 멈춘다. 앱이 죽거나 시간을 넘긴 회도 무효로 남기고 멈추며, 그때까지 잰 값으로 종합을 낸다. 무효인 이유는 결과 파일의
"# invalid" 줄에 적고, analyze_scroll.ps1이 그 파일을 뺀다.
판정 측정에서는 측정하는 동안 다른 프로세스가 CPU를 150%(코어 1.5개) 넘게 쓴 회도 무효다.
자식 세션(원격 세션)에서는 나빠졌는지 견주는 값만 내고 판정하지 않는다(#45). 원격 데스크톱이 화면 갱신을 약 32 Hz로 묶어, 59 Hz
화면에서 정한 놓친 갱신의 목표와 뜻이 다르다. 화면을 받아 그리는 연결기가 CPU를 늘 150% 넘게 쓰므로 부하로 무효로 하지도 않는다.
main과 번갈아 재는 것은 compare_perf.ps1이 한다. 그때는 -CompareOnly로 부르고, 원래 세션에서도 이렇게 잰다.
S1·S2를 모두 돌리지 않거나 조사용 실행(S0·S1b·T2, -NoThrottle, -Sql, -ValuePanel, -NoSkim, -Mmcss)이면 판정하지 않는다. 조사용 실행은 못 잰 프레임이나
다른 프로세스 부하로 무효로 하지 않는다.
T2(#68)는 결과 표 대신 연결 패널의 트리 목록을 한 프레임에 한 행씩 10초 내린다. 큰 스키마를 펼친 채(-Expand) 재고,
앱은 펼친 자리를 다 불러온 뒤에 시작한다. 결과 파일 머리 줄의 tree_rows는 트리 목록의 행 수, tree_top은 끝날 때
목록 맨 위 행 번호다(T2가 실제로 내렸는지 본다).
측정 조건(잠금 해제, 창 활성, AC 전원)과 결과 기록 형식은 mydocs/manual/perf_measurement.md에 있다.

앱은 사용자의 연결 목록 대신 예시 연결 파일(scripts/fixtures/measure_connections.toml, 연결 10개)을 복사한 임시 설정 폴더
(DADB_CONFIG_DIR)로 띄운다. 측정값이 사용자 파일에 따라 달라지지 않고, 사용자 파일을 읽거나 쓰지 않는다.

.PARAMETER Exe
실행 파일. 직접 준 상대 경로는 지금 폴더를, 기본값은 저장소 루트를 기준으로 푼다.

.EXAMPLE
cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호>
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440 -Scenarios S1,S1b,S0 -Priority High
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440 -Scenarios S1 -NoThrottle
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Expand big
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Expand big -Scenarios T2
pwsh scripts/measure_scroll.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Runs 1 -Window 2560x1440 -Scenarios S1,S0,S2 -ValuePanel value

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
  # 돌릴 시나리오(쉼표로 나눈 이름). S0·S1b·T2는 조사용이다. 앱이 이름을 글자 그대로 견주므로 대소문자를 가린다. 같은 이름을
  # 두 번 주면 프레임 번호가 이어져 뷰 기록이 어긋나므로 받지 않는다.
  [ValidatePattern('^(?!.*\b(\w+)\b.*,\1\b)(S0|S1|S1b|S2|S3|T2)(,(S0|S1|S1b|S2|S3|T2))*$', Options = 'None')] [string]$Scenarios = 'S1,S2,S3',
  # 측정 프로세스의 우선순위.
  [ValidateSet('Normal', 'AboveNormal', 'High')] [string]$Priority = 'Normal',
  # 측정 프로세스의 코어 마스크(0x로 시작하는 16진수). 비우면 바꾸지 않는다.
  [ValidatePattern('^(0x[0-9a-fA-F]+)?$')] [string]$Affinity = '',
  # 조사용: 측정 프로세스와 UI 스레드의 실행 속도 전원 제한(EcoQoS)을 끈다.
  [switch]$NoThrottle,
  # 조사용: 측정 쿼리를 바꾼다. 비우면 scroll_probe.rs의 SCROLL_SQL.
  [string]$Sql = '',
  # 연결한 뒤 스키마 트리에서 펼칠 스키마(DADB_PROBE_EXPAND, #24). 큰 스키마(scripts/prepare_big_schema.ps1)를 펼친 채 잴 때 쓴다.
  [string]$Expand = '',
  # 조사용: 적재 뒤 첫 셀을 고르고 값 패널을 연 채 잰다(DADB_SCROLL_PROBE_PANEL, #66). value는 `값` 탭, record는 `행` 탭.
  [ValidateSet('', 'value', 'record', IgnoreCase = $false)] [string]$ValuePanel = '',
  # 조사용: 빠르게 스크롤하는 동안에도 자리만 그리지 않고 글자를 그린다(DADB_SCROLL_PROBE_SKIM, #30). 자리만 그리기의 효과와 글자를
  # 그리는 비용을 볼 때 쓴다.
  [switch]$NoSkim,
  # 조사용: UI 스레드를 멀티미디어 작업(MMCSS "Games")에 넣고 잰다(DADB_SCROLL_PROBE_MMCSS, #30).
  [switch]$Mmcss,
  # 판정하지 않고 견줄 값만 낸다. 원격 세션이면 주지 않아도 이렇게 잰다.
  [switch]$CompareOnly,
  # 회마다의 값을 쓸 파일(JSON). compare_perf.ps1이 읽는다.
  [string]$Summary = ''
)
$ErrorActionPreference = 'Stop'

$BudgetUs = 16667
$Judged = @('S1', 'S2')
# 판정 기준: 유효한 회를 합친 놓친 화면 갱신 비율의 상한(#17 4단계).
$MissedLimit = @{ S1 = 0.005; S2 = 0.001 }
# 판정 측정에서 이보다 다른 프로세스 CPU(코어 하나 = 100)가 크면 그 회는 무효다.
$OtherCpuLimit = 150
# 앱은 "loaded" 줄을 쓰고 2초 뒤 시나리오를 시작한다(scroll_probe.rs). 이 스크립트는 그 줄을 100 ms마다 보므로 그만큼 뺀다.
# 첫 CPU 표본이 이보다 늦으면 시나리오와 겹친 것이라 믿지 않는다.
$SettleMs = 1900
# 프레임이 없거나 못 잰 프레임이 있으면 그 회를 무효로 하는 시나리오(S3는 참고라 보지 않는다).
$Checked = @('S0', 'S1', 'S1b', 'S2', 'T2')
$repoRoot = Split-Path $PSScriptRoot -Parent
$exePath = if ($PSBoundParameters.ContainsKey('Exe')) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Exe) } else { Join-Path $repoRoot $Exe }
if (-not (Test-Path $exePath)) {
  throw "실행 파일이 없다: $exePath (먼저 cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe)"
}

Add-Type -Namespace Dadb -Name Metrics -MemberDefinition '[DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);'
# 원격 세션인지(SM_REMOTESESSION). 자식 세션이면 참이다. 인자로 받으면 빠뜨렸을 때 조용히 잘못 판정한다.
$Comparing = $CompareOnly -or [Dadb.Metrics]::GetSystemMetrics(0x1000) -ne 0
$scenarioList = @($Scenarios -split ',')
# 조사용 실행(S0·S1b·T2, -NoThrottle, -Sql, -ValuePanel, -NoSkim, -Mmcss를 넣은 실행)은 못 잰 프레임이 있어도 무효로 하지 않고 판정도 하지 않는다.
# 못 잰 프레임은 대개 느린 프레임이라, 그런 회를 버리면 조사 대상이 빠진다(#17).
$Investigation = $NoThrottle -or $NoSkim -or $Mmcss -or [bool]$Sql -or [bool]$ValuePanel -or @($scenarioList | Where-Object { $_ -in 'S0', 'S1b', 'T2' }).Count -gt 0
# 결과 파일 헤더에 앱이 다시 읽어 남기는 값의 기댓값. v2·v3 파일에는 없고 늘 기본값이다.
$expectedThrottle = if ($NoThrottle) { 'off/off' } else { 'default/default' }
$expectedSql = if ($Sql) { 'custom' } else { 'default' }
$expectedPanel = if ($ValuePanel) { $ValuePanel } else { '-' }
$expectedSkim = if ($NoSkim) { 'off' } else { 'on' }
$expectedMmcss = if ($Mmcss) { 'on' } else { 'off' }
$requestedAffinity = if ($Affinity) { [Convert]::ToInt64($Affinity.Substring(2), 16) } else { $null }
$expected = [pscustomobject]@{
  Scenarios = $Scenarios; Throttle = $expectedThrottle; Sql = $expectedSql; Panel = $expectedPanel; Skim = $expectedSkim; Mmcss = $expectedMmcss
  Priority = $Priority; Affinity = $requestedAffinity; Tolerant = $Investigation -or $Comparing
}

function Get-Percentile([double[]]$sorted, [double]$p) {
  if ($sorted.Count -eq 0) { return $null }
  $index = [math]::Ceiling($p * $sorted.Count) - 1
  return $sorted[[math]::Max(0, [math]::Min($index, $sorted.Count - 1))]
}

function Format-Ms($us) { if ($null -eq $us) { '-' } else { '{0:N2}' -f ($us / 1000) } }

# 이 세션에 잠금 화면(LogonUI)이 떠 있으면 잠긴 것이다. 잠겨 있어도 앱은 창이 활성이라고 보고하므로 따로 본다.
# 다른 세션의 잠금 화면은 보지 않는다. 자식 세션에서 잴 때 원래 세션을 잠가도 측정은 그대로 돈다(#30).
# -LogonUi는 시험에서 프로세스 목록을 넣으려고 둔다.
function Test-SessionLocked(
  [int]$SessionId = (Get-Process -Id $PID).SessionId,
  [object[]]$LogonUi = @(Get-Process LogonUI -ErrorAction SilentlyContinue)
) {
  [bool]($LogonUi | Where-Object { $_.SessionId -eq $SessionId })
}

# 측정 창을 앞으로 가져온다. Windows는 뒤에서 띄운 프로세스가 창을 앞으로 가져오는 것을 막는다(전경 잠금).
# 그래서 앱이 스스로 창을 활성화해도 비활성으로 남을 수 있다(#18). Alt 키를 한 번 보내면 풀린다(글자는 만들지 않는다).
# check_ime.ps1과 같은 방식이다. 측정 중에 다른 창을 누르면 여전히 비활성이 되어 그 회는 무효다.
if (-not ('ScrollWindow' -as [type])) {
  Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ScrollWindow {
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
    public static bool Activate(IntPtr hwnd) {
        keybd_event(0x12, 0, 0, IntPtr.Zero);
        keybd_event(0x12, 0, 2, IntPtr.Zero);
        SetForegroundWindow(hwnd);
        return GetForegroundWindow() == hwnd;
    }
}
'@
}
function Invoke-ActivateWindow([Diagnostics.Process]$proc) {
  $proc.Refresh()
  if ($proc.HasExited -or $proc.MainWindowHandle -eq [IntPtr]::Zero) { return $false }
  [ScrollWindow]::Activate($proc.MainWindowHandle)
}

# 프로세스에서 다시 읽은 실행 조건.
function Get-Condition([Diagnostics.Process]$proc) {
  $proc.Refresh()
  [pscustomobject]@{
    Priority = $proc.PriorityClass.ToString()
    Affinity = $proc.ProcessorAffinity.ToInt64()
  }
}

# 무효 이유. -Retry는 같은 조건으로 다시 재면 풀릴 수 있는 환경 탓(다른 프로세스 부하, 창 비활성)에만 붙인다.
function New-InvalidReason([string]$text, [switch]$Retry) {
  [pscustomobject]@{ Text = $text; Retry = [bool]$Retry }
}

# 한 회의 무효 이유로 다음 할 일을 정한다: valid(유효), retry(다시 잰다), stop(더 재지 않는다).
# 못 잰 프레임은 대개 느린 프레임이라, 그런 회를 다시 재서 바꾸면 느린 회를 골라 버리게 된다. 시나리오처럼 요청과
# 다른 것은 다시 재도 같다. 그래서 -Retry가 아닌 이유가 하나라도 있으면 멈춘다(#17 최종 검토).
function Get-RetryDecision([object[]]$reasons) {
  if (-not $reasons -or $reasons.Count -eq 0) { return 'valid' }
  if (@($reasons | Where-Object { -not $_.Retry }).Count -gt 0) { return 'stop' }
  'retry'
}

# 한 회의 무효 이유. $run은 잰 것, $expected는 요청한 조건이다. $expected.Tolerant면 못 잰 프레임과 다른 프로세스 부하는 보지 않는다.
function Get-InvalidReasons($run, $expected) {
  if ($run.Failure) { return New-InvalidReason $run.Failure }
  if (-not $run.Done) { New-InvalidReason 'done 줄 없음' }
  if ($run.Fields['active'] -ne 'true') { New-InvalidReason '창 비활성' -Retry }
  if ($run.Locked) { New-InvalidReason 'PC 잠김' }
  # v2 파일(#17 이전 빌드)에는 scenarios·throttle·sql이, #66 이전 빌드의 파일에는 panel이 없다. 그때는 늘 기본값으로 쟀다.
  $recorded = {
    param($name, $default)
    if ($run.Fields.ContainsKey($name)) { $run.Fields[$name] } else { $default }
  }
  $scenarios = & $recorded 'scenarios' 'S1,S2,S3'
  if ($scenarios -cne $expected.Scenarios) { New-InvalidReason "시나리오가 요청과 다름(요청 $($expected.Scenarios), 기록 $scenarios)" }
  # '-'는 앱이 전원 제한을 다시 읽지 못한 것이다. 끄라고 하지 않았으면 조건을 바꾼 것이 없으므로 받아들인다.
  $throttle = & $recorded 'throttle' 'default/default'
  if ($throttle -ne $expected.Throttle -and -not ($throttle -eq '-' -and $expected.Throttle -eq 'default/default')) {
    New-InvalidReason "전원 제한이 요청과 다름(요청 $($expected.Throttle), 기록 $throttle)"
  }
  $sql = & $recorded 'sql' 'default'
  if ($sql -ne $expected.Sql) { New-InvalidReason "측정 쿼리가 요청과 다름(요청 $($expected.Sql), 기록 $sql)" }
  $panel = & $recorded 'panel' '-'
  if ($panel -ne $expected.Panel) { New-InvalidReason "값 패널이 요청과 다름(요청 $($expected.Panel), 기록 $panel)" }
  # #30 이전 빌드에는 skim이 없다. 자리만 그리는 기능이 없어 늘 글자를 그리므로 어느 쪽을 요청해도 받아들인다.
  $skim = & $recorded 'skim' $expected.Skim
  if ($skim -ne $expected.Skim) { New-InvalidReason "자리만 그리기가 요청과 다름(요청 $($expected.Skim), 기록 $skim)" }
  # '-'는 앱이 UI 스레드를 넣지 못한 것이다. 적지 않은 앞 빌드는 넣지 않고 쟀다.
  $mmcss = & $recorded 'mmcss' 'off'
  if ($mmcss -ne $expected.Mmcss) { New-InvalidReason "멀티미디어 작업이 요청과 다름(요청 $($expected.Mmcss), 기록 $mmcss)" }
  if ($run.Condition.Priority -ne $expected.Priority) {
    New-InvalidReason "우선순위가 요청과 다름(요청 $($expected.Priority), 실제 $($run.Condition.Priority))"
  }
  if ($null -ne $expected.Affinity -and $run.Condition.Affinity -ne $expected.Affinity) {
    New-InvalidReason ('코어 마스크가 요청과 다름(요청 0x{0:X}, 실제 0x{1:X})' -f $expected.Affinity, $run.Condition.Affinity)
  }
  foreach ($s in $run.Stats | Where-Object { $_.Scenario -in $Checked }) {
    if ($s.Frames -eq 0) { New-InvalidReason "$($s.Scenario) 프레임 없음" }
    if ($s.Unmeasured -gt 0 -and -not $expected.Tolerant) { New-InvalidReason "$($s.Scenario) 못 잰 프레임 $($s.Unmeasured)개" }
  }
  if (-not $expected.Tolerant -and $null -ne $run.SampledAfterMs -and $run.SampledAfterMs -ge $SettleMs) {
    New-InvalidReason "다른 프로세스 CPU의 첫 표본이 늦음($($run.SampledAfterMs) ms)" -Retry
  }
  if (-not $expected.Tolerant -and $null -ne $run.OtherCpu -and $run.OtherCpu -gt $OtherCpuLimit) {
    New-InvalidReason "다른 프로세스 CPU $($run.OtherCpu)%(${OtherCpuLimit}% 넘음)" -Retry
  }
}

# 프로세스별 누적 CPU 시간(100ns 단위)과 그 시각. 서비스도 읽히도록 성능 카운터를 쓴다. Idle과 System은 뺀다.
# 끝난 프로세스의 pid를 다른 프로세스가 다시 쓸 수 있으므로 pid와 시작 시각(ElapsedTime의 원시 값)으로 가린다.
function Get-ProcessCpuSnapshot {
  $cpu = @{}
  $stamp = $null
  foreach ($row in Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property Name, IDProcess, ElapsedTime, PercentProcessorTime, Timestamp_Sys100NS) {
    $stamp = [double]$row.Timestamp_Sys100NS
    if ($row.Name -in '_Total', 'Idle', 'System') { continue }
    $cpu["$($row.IDProcess)/$($row.ElapsedTime)"] = [pscustomobject]@{ Id = [int]$row.IDProcess; Time = [double]$row.PercentProcessorTime }
  }
  [pscustomobject]@{ Cpu = $cpu; Stamp = $stamp }
}

# 두 표본 사이에 다른 프로세스가 쓴 CPU 평균(코어 하나 = 100). $exclude의 프로세스(측정 앱, 이 스크립트)는 뺀다.
# 사이에 새로 뜬 프로세스는 다 넣고, 사이에 끝난 프로세스는 빠진다(끝난 뒤에는 쓴 시간을 읽을 수 없다).
function Get-OtherCpuPercent($start, $end, [int[]]$exclude) {
  if ($null -eq $start -or $null -eq $end -or $end.Stamp -le $start.Stamp) { return $null }
  $sum = 0.0
  foreach ($key in $end.Cpu.Keys) {
    if ($end.Cpu[$key].Id -in $exclude) { continue }
    $delta = $end.Cpu[$key].Time - $(if ($start.Cpu.ContainsKey($key)) { $start.Cpu[$key].Time } else { 0 })
    if ($delta -gt 0) { $sum += $delta }
  }
  [math]::Round($sum / ($end.Stamp - $start.Stamp) * 100)
}

function Measure-Once([int]$index) {
  $resultFile = Join-Path ([IO.Path]::GetTempPath()) "dadb_scroll_$([guid]::NewGuid()).txt"
  $psi = [Diagnostics.ProcessStartInfo]::new($exePath)
  $psi.UseShellExecute = $false
  foreach ($name in 'DADB_STARTUP_PROBE', 'DADB_CANCEL_PROBE', 'DADB_SCROLL_PROBE_WINDOW', 'DADB_SCROLL_PROBE_SCENARIOS',
    'DADB_SCROLL_PROBE_SQL', 'DADB_SCROLL_PROBE_THROTTLE', 'DADB_SCROLL_PROBE_PANEL', 'DADB_SCROLL_PROBE_SKIM', 'DADB_SCROLL_PROBE_MMCSS', 'DADB_PROBE_TLS', 'DADB_PROBE_DRIVER', 'DADB_PROBE_EXPAND') {
    $psi.Environment.Remove($name) | Out-Null
  }
  if ($Expand) { $psi.Environment['DADB_PROBE_EXPAND'] = $Expand }
  $psi.Environment['DADB_SCROLL_PROBE'] = $resultFile
  $psi.Environment['DADB_PROBE_CONNECT'] = $Connect
  $psi.Environment['DADB_PROBE_PASSWORD'] = $Password
  $psi.Environment['DADB_SCROLL_PROBE_SCENARIOS'] = $Scenarios
  if ($Window) { $psi.Environment['DADB_SCROLL_PROBE_WINDOW'] = $Window }
  if ($Sql) { $psi.Environment['DADB_SCROLL_PROBE_SQL'] = $Sql }
  if ($NoThrottle) { $psi.Environment['DADB_SCROLL_PROBE_THROTTLE'] = 'off' }
  if ($ValuePanel) { $psi.Environment['DADB_SCROLL_PROBE_PANEL'] = $ValuePanel }
  if ($NoSkim) { $psi.Environment['DADB_SCROLL_PROBE_SKIM'] = 'off' }
  if ($Mmcss) { $psi.Environment['DADB_SCROLL_PROBE_MMCSS'] = 'on' }
  # 사용자의 연결 목록 대신 예시 연결 파일(연결 10개)이 든 임시 폴더를 쓴다. 측정값이 사용자 파일에 따라 달라지지 않는다.
  $configDir = Join-Path ([IO.Path]::GetTempPath()) "dadb_config_$([guid]::NewGuid())"
  New-Item -ItemType Directory $configDir | Out-Null
  Copy-Item (Join-Path $PSScriptRoot 'fixtures/measure_connections.toml') (Join-Path $configDir 'connections.toml')
  $psi.Environment['DADB_CONFIG_DIR'] = $configDir
  # Windows 표시 언어가 다른 PC에서도 같은 화면을 잰다(#152).
  $psi.Environment['DADB_PROBE_LANGUAGE'] = 'ko'
  # 창을 열지 못하면 메시지 상자 없이 바로 종료 코드 1로 끝나게 한다(#26).
  $psi.Environment['DADB_NO_ERROR_BOX'] = '1'

  $lockedAtStart = Test-SessionLocked
  $proc = [Diagnostics.Process]::Start($psi)
  $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
  # 앱이 죽거나 시간을 넘기면 던지지 않고 이유를 남긴다. 던지면 앞에서 잰 회까지 판정을 잃는다.
  $failure = $null
  $condition = $null
  $memory = $null
  $cpuStart = $null
  $sampledAfterMs = $null
  $otherCpu = $null
  $lockedAtEnd = $false
  $lines = @()
  try {
    # 실행 조건은 띄운 직후 설정하고, 측정이 시작되기 직전("loaded")에 다시 읽는다.
    $proc.PriorityClass = [Diagnostics.ProcessPriorityClass]$Priority
    if ($null -ne $requestedAffinity) { $proc.ProcessorAffinity = [IntPtr]$requestedAffinity }
    $condition = Get-Condition $proc
    # 적재가 끝나 "loaded" 줄이 나오면 메모리를 읽는다(앱이 2초 기다린다).
    $activated = $false
    $activateTries = 0
    while (-not $proc.HasExited -and (Get-Date) -lt $deadline) {
      # 창이 뜨면 앞으로 가져온다. 다른 창에 Alt 키가 계속 가지 않게 세 번까지만 해 본다.
      if (-not $activated -and $activateTries -lt 3) {
        $proc.Refresh()
        if ($proc.MainWindowHandle -ne [IntPtr]::Zero) {
          $activateTries++
          $activated = Invoke-ActivateWindow $proc
        }
      }
      if ((Test-Path $resultFile) -and (Get-Content $resultFile -TotalCount 1) -match '^loaded (\d+)') {
        $loadedMs = [long]$Matches[1]
        $seenAt = [Diagnostics.Stopwatch]::StartNew()
        # 적재 뒤 시나리오가 시작되기 전(앱이 2초 기다린다)에 한 번 더 앞으로 가져온다.
        [void](Invoke-ActivateWindow $proc)
        $condition = Get-Condition $proc
        $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess = $($proc.Id)" -ErrorAction SilentlyContinue
        $memory = [pscustomobject]@{
          LoadedMs = $loadedMs
          PrivateBytes = $proc.PrivateMemorySize64
          WorkingSet = $proc.WorkingSet64
          PrivateWorkingSet = if ($perf) { [long]$perf.WorkingSetPrivate } else { $null }
        }
        # 다른 프로세스 부하는 여기(시나리오 시작 약 2초 전)부터 앱이 끝날 때까지 본다.
        $cpuStart = Get-ProcessCpuSnapshot
        $sampledAfterMs = $seenAt.ElapsedMilliseconds
        if ($sampledAfterMs -ge $SettleMs) { $cpuStart = $null }
        break
      }
      Start-Sleep -Milliseconds 100
    }
    $remaining = [math]::Max(0, ($deadline - (Get-Date)).TotalMilliseconds)
    if (-not $proc.WaitForExit([int]$remaining)) {
      $proc.Kill()
      $proc.WaitForExit()
      $failure = "${TimeoutSeconds}초 안에 끝나지 않았다"
    }
    $lockedAtEnd = Test-SessionLocked
    # 카운터를 읽지 못한 것은 앱의 실패가 아니다. 부하를 모르는 회가 된다.
    $cpuEnd = try { Get-ProcessCpuSnapshot } catch { $null }
    $otherCpu = Get-OtherCpuPercent $cpuStart $cpuEnd @($proc.Id, $PID)
    if (-not $failure -and $proc.ExitCode -ne 0) { $failure = "앱이 실패했다(종료 코드 $($proc.ExitCode))" }
    if (-not $failure -and -not (Test-Path $resultFile)) { $failure = '결과 파일이 없다' }
  }
  catch {
    # 앱이 도중에 끝나면 우선순위 설정이나 메모리 읽기가 실패한다. 앱이 살아 있으면 이 스크립트의 잘못이므로 그대로 던진다.
    $proc.Refresh()
    if (-not $proc.HasExited) { throw }
    $failure = "앱이 도중에 끝났다(종료 코드 $($proc.ExitCode))"
  }
  finally {
    if (-not $proc.HasExited) { $proc.Kill(); $proc.WaitForExit() }
    Remove-Item -Recurse -Force $configDir -ErrorAction SilentlyContinue
    $kept = $null
    if (Test-Path $resultFile) {
      # 결과 파일은 판정 근거라 지우지 않고 보관한다.
      $label = if ($Window) { $Window } else { 'default' }
      $kept = Join-Path $measureDir ("scroll-{0}-{1}-{2}.txt" -f $label, $stamp, $index)
      Move-Item $resultFile $kept -Force
    }
  }
  $conditionLine = if ($condition) { '# condition priority={0} affinity=0x{1:X}' -f $condition.Priority, $condition.Affinity } else { '# condition priority=- affinity=-' }
  if ($kept) {
    $dash = { param($value) if ($null -ne $value) { $value } else { '-' } }
    $background = '# background other_cpu_pct={0} sampled_after_ms={1}' -f (& $dash $otherCpu), (& $dash $sampledAfterMs)
    Add-Content -Path $kept -Value $conditionLine, $background -Encoding utf8NoBOM
    $lines = @(Get-Content $kept)
  }

  $header = $lines | Where-Object { $_ -like '# frame-probe*' } | Select-Object -First 1
  $fields = @{}
  if ($header) {
    foreach ($m in [regex]::Matches($header, '(\w+)=(\S+)')) { $fields[$m.Groups[1].Value] = $m.Groups[2].Value }
    $fields['format'] = ($header -split ' ')[2]
  }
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
  $locked = $lockedAtStart -or $lockedAtEnd
  $run = [pscustomobject]@{
    Failure = $failure; Done = $lines -contains 'done'; Fields = $fields; Locked = $locked
    Condition = $condition; Stats = $stats; OtherCpu = $otherCpu; SampledAfterMs = $sampledAfterMs
  }
  $invalidReasons = @(Get-InvalidReasons $run $expected)
  if ($kept -and $invalidReasons.Count) {
    Add-Content -Path $kept -Value "# invalid $($invalidReasons.Text -join '; ')" -Encoding utf8NoBOM
  }
  [pscustomobject]@{
    Index = $index
    Fields = $fields
    Condition = $conditionLine
    OtherCpu = $otherCpu
    Locked = $locked
    Memory = $memory
    Stats = $stats
    Valid = $invalidReasons.Count -eq 0
    InvalidReasons = @($invalidReasons | ForEach-Object Text)
    Decision = Get-RetryDecision $invalidReasons
  }
}

$measureDir = Join-Path $repoRoot 'target/measure'
New-Item -ItemType Directory -Force $measureDir | Out-Null
$stamp = Get-Date -Format 'yyyyMMdd-HHmmss'
"결과 파일: $measureDir/scroll-*-$stamp-*.txt" | Out-Host

# 성능 카운터의 첫 조회는 3~4초 걸린다. 첫 회의 시나리오와 겹치지 않게 앱을 띄우기 전에 한 번 읽는다.
[void](Get-ProcessCpuSnapshot)
[void](Get-CimInstance Win32_PerfFormattedData_PerfProc_Process -Filter "IDProcess = $PID" -ErrorAction SilentlyContinue)

# 무효인 회는 다시 잰다(Get-RetryDecision이 retry일 때만). 유효한 회가 $Runs개가 되거나 시도가 $Runs의 2배가 되면 멈추고,
# PC가 잠기거나 다시 재면 안 되는 이유(stop)로 무효이면 바로 멈춘다.
$results = [Collections.Generic.List[object]]::new()
for ($i = 1; $i -le 2 * $Runs -and @($results | Where-Object Valid).Count -lt $Runs; $i++) {
  $r = Measure-Once $i
  $results.Add($r)
  $f = $r.Fields
  "== {0}회: window={1} actual={2} physical={3} scale={4} refresh_hz={5} active={6} rows={7} {8}" -f $i, $f['window'], $f['actual'],
    $f['physical'], $f['scale'], $f['refresh_hz'], $f['active'], $f['rows'],
    $(if ($r.Valid) { '유효' } else { "무효(" + ($r.InvalidReasons -join ', ') + ")" }) | Out-Host
  "   scenarios={0} cycles_per_us={1}/{2} journal_lost={3} throttle={4} sql={5} panel={8} skim={11} mmcss={12} tree_rows={9} tree_top={10} {6} other_cpu={7}%" -f $f['scenarios'], $f['cycles_per_us'],
    $f['cycles_per_us_end'], $f['journal_lost'], $f['throttle'], $f['sql'], ($r.Condition -replace '^# condition ', ''),
    $(if ($null -ne $r.OtherCpu) { $r.OtherCpu } else { '-' }),
    $(if ($f.ContainsKey('panel')) { $f['panel'] } else { '-' }),
    $(if ($f.ContainsKey('tree_rows')) { $f['tree_rows'] } else { '-' }),
    $(if ($f.ContainsKey('tree_top')) { $f['tree_top'] } else { '-' }),
    $(if ($f.ContainsKey('skim')) { $f['skim'] } else { '-' }),
    $(if ($f.ContainsKey('mmcss')) { $f['mmcss'] } else { 'off' }) | Out-Host
  if ($r.Memory) {
    "   적재 {0:N0} ms, 적재 후 메모리: Private Bytes {1:N1} MB, 개인 작업 집합 {2:N1} MB, Working Set {3:N1} MB" -f $r.Memory.LoadedMs,
      ($r.Memory.PrivateBytes / 1MB), ($r.Memory.PrivateWorkingSet / 1MB), ($r.Memory.WorkingSet / 1MB) | Out-Host
  }
  foreach ($s in $r.Stats) {
    "   {0}: 프레임 {1}, 못 잰 {2}, 작업 중앙값 {3} / 99% {4} / 최대 {5} ms, 16.7ms 초과 {6}, 놓친 갱신 {7}, 단계 최대(layout/prepaint/paint) {8}/{9}/{10} ms" -f $s.Scenario,
      $s.Frames, $s.Unmeasured, (Format-Ms $s.MedianUs), (Format-Ms $s.P99Us), (Format-Ms $s.MaxUs), $s.OverBudget, $s.Missed,
      (Format-Ms $s.MaxLayoutUs), (Format-Ms $s.MaxPrepaintUs), (Format-Ms $s.MaxPaintUs) | Out-Host
  }
  if ($r.Locked) { 'PC가 잠겨 더 재지 않는다.' | Out-Host; break }
  if ($r.Decision -eq 'stop') {
    '다시 재도 풀리지 않거나 느린 회와 함께 오는 무효 이유라 더 재지 않는다.' | Out-Host
    break
  }
}

$valid = @($results | Where-Object Valid)
''
"종합 (유효 {0}/{1}회, 시도 {2}회)" -f $valid.Count, $Runs, $results.Count
# 화면보다 큰 창은 Windows가 줄인다. 자식 세션은 기본 1920x1080이라 2560x1440 창이 들어가지 않는다(#45).
$actualWindows = @($valid | ForEach-Object { $_.Fields['actual'] } | Select-Object -Unique)
$requested = @($valid | ForEach-Object { $_.Fields['window'] } | Select-Object -Unique)
if ($actualWindows | Where-Object { $_ -notin $requested }) {
  "  창의 실제 크기: $($actualWindows -join ', ')(요청 $($requested -join ', ')). 화면이 더 커야 한다. 자식 세션이면 child_session.ps1 -Width 2560 -Height 1600으로 연결한다"
}
# 시나리오별 놓친 갱신 비율(유효한 회 합계). 판정은 이 값으로 한다.
$missedRatio = @{}
foreach ($scenario in $scenarioList) {
  $stats = @($valid | ForEach-Object { $_.Stats | Where-Object Scenario -eq $scenario })
  $all = [double[]]@($stats | ForEach-Object { $_.WorkSorted } | Sort-Object)
  $over = ($stats | Measure-Object -Property OverBudget -Sum).Sum
  $frames = ($stats | Measure-Object -Property Frames -Sum).Sum
  $missed = ($stats | Measure-Object -Property Missed -Sum).Sum
  $missedRatio[$scenario] = if ($frames) { $missed / $frames } else { $null }
  $limit = if ($MissedLimit.ContainsKey($scenario)) { ' (기준 {0:P1})' -f $MissedLimit[$scenario] } else { '' }
  "  {0}{1}: 프레임 {2}, 작업 중앙값 {3} / 99% {4} / 최대 {5} ms, 16.7ms 초과 {6}, 놓친 갱신 {7} ({8}){9}" -f $scenario,
    $(if ($scenario -in $Judged) { '(판정)' } else { '(참고)' }), $frames, (Format-Ms (Get-Percentile $all 0.5)),
    (Format-Ms (Get-Percentile $all 0.99)), (Format-Ms $(if ($all.Count) { $all[-1] })), $over, $missed,
    $(if ($null -ne $missedRatio[$scenario]) { '{0:P3}' -f $missedRatio[$scenario] } else { '-' }), $limit
}
# 무효인 회가 있으면 그 회까지 합친 놓친 갱신도 보인다. 무효로 뺀 회가 결과를 바꿨는지 보려는 것이다.
if ($results.Count -gt $valid.Count) {
  $cells = foreach ($scenario in $scenarioList | Where-Object { $_ -in $Judged }) {
    $stats = @($results | ForEach-Object { $_.Stats | Where-Object Scenario -eq $scenario })
    $frames = ($stats | Measure-Object -Property Frames -Sum).Sum
    $missed = ($stats | Measure-Object -Property Missed -Sum).Sum
    '{0} {1}/{2} ({3})' -f $scenario, $missed, $frames, $(if ($frames) { '{0:P3}' -f ($missed / $frames) } else { '-' })
  }
  if ($cells) { "  모든 시도 합계(무효 포함) 놓친 갱신: $($cells -join ', ')" }
}
$verdict = if ($Investigation) {
  # S0·S1b·T2가 없어도 조건을 바꾸는 인자(-NoThrottle 등)를 넣었으면 판정 측정이 아니다.
  '판정 안 함(조사용 실행이다)'
}
elseif ($Comparing) {
  '판정 안 함(견주는 값만 낸다. 자식 세션은 화면 갱신이 60 Hz가 아니다)'
}
elseif (@($Judged | Where-Object { $_ -notin $scenarioList }).Count -gt 0) {
  '판정 안 함(S1·S2를 모두 돌리지 않았다)'
}
elseif ($valid.Count -lt $Runs) {
  "판정 불가(유효한 회가 $($valid.Count)회뿐이다)"
}
elseif (@($Judged | Where-Object { $null -eq $missedRatio[$_] -or $missedRatio[$_] -gt $MissedLimit[$_] }).Count -eq 0) {
  '통과'
}
else {
  '초과'
}
"판정(유효한 회 합계 놓친 갱신 S1 0.5% 이하, S2 0.1% 이하): $verdict"
if ($Summary) {
  $series = foreach ($scenario in $scenarioList) {
    $stats = @($valid | ForEach-Object { $_.Stats | Where-Object { $_.Scenario -eq $scenario -and $_.WorkSorted.Count } })
    # 나빠졌는지는 판정 시나리오의 작업 중앙값으로만 본다. 16.7 ms를 넘은 비율은 같은 빌드에서도 회마다 몇 배씩 달라진다(#45).
    @{ name = "$scenario 작업 중앙값"; unit = 'ms'; judge = $scenario -in $Judged; values = @($stats | ForEach-Object { [math]::Round($_.MedianUs / 1000, 3) }) }
    @{ name = "$scenario 16.7 ms 초과"; unit = '%'; judge = $false; values = @($stats | ForEach-Object { [math]::Round($_.OverBudget / $_.WorkSorted.Count * 100, 3) }) }
  }
  $formats = @($valid | ForEach-Object { $_.Fields['format'] } | Select-Object -Unique)
  @{ verdict = $verdict; runs = $Runs; valid = $valid.Count; windows = $actualWindows; formats = $formats; series = @($series) } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $Summary -Encoding utf8NoBOM
}
