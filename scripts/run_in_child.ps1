#Requires -Version 7.0
<#
.SYNOPSIS
PowerShell 스크립트를 자식 세션에서 실행하고 출력과 종료 코드를 그대로 돌려준다(mydocs/manual/child_session.md).

.DESCRIPTION
UI를 조작하는 확인 스크립트(check_ime.ps1 등)를 자식 세션 안의 도우미(screen_agent.ps1)에게 맡긴다. 그동안 원래 세션의 키보드,
마우스, 화면은 사용자가 그대로 쓴다. 사용법은 스크립트를 직접 돌릴 때와 같다.
  pwsh scripts/check_ime.ps1 -Targets 'SQL 에디터'
  pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1 -Targets 'SQL 에디터'

  run_in_child.ps1 [-JobTimeoutSeconds <10~7200, 기본 1800>] [-LoginWaitSeconds <10~1800, 기본 300>] <스크립트.ps1> [인자...]

이 스크립트의 옵션은 스크립트 경로 앞에만 둔다. 경로 뒤의 인자는 하나도 해석하지 않고 문자열 그대로 넘긴다(env, sudo와 같다).
그래서 대상 스크립트의 어떤 인자(-Debug, -Verbose, -TimeoutSeconds 등)도 가로채지 않는다. 배열 인자(-Targets 'a','b')는 한
문자열('a,b')로 넘어간다. 대상 스크립트를 pwsh -File로 직접 돌릴 때와 같다.

순서
1. 도우미를 확인한다. 하트비트(queue\agent.alive)가 10초 안에 쓰였고, 그 세션이 연결기가 연 자식 세션(child.json)이어야 한다.
   연결기가 없으면 띄우고, 로그인(또는 Windows 보안 창 입력)을 -LoginWaitSeconds까지 기다린다. 연결이 끊긴 채 멈춰 있거나
   연결기가 끝나 버리면 기다리지 않고 알린다.
2. 저장소의 screen_agent.ps1과 도는 도우미가 다르면 알린다(child_session.ps1 -Setup 뒤 연결기 메뉴의 다시 시작).
3. 자식 세션 화면이 그려질 때까지(하트비트의 display) 최대 30초 기다린다.
4. 작업 파일을 넣고, 스크립트 출력을 따라 출력하고, 스크립트의 종료 코드로 끝난다.
   도우미가 정하는 코드: 124 제한 시간 초과, 125 작업 파일 오류(.ps1이 아니거나 없음), 130 취소, 1 도우미 오류.
   이 스크립트가 정하는 코드: 2 쓸 수 없음(사용법 오류, 설치 안 됨, 연결 끊김, 로그인 시간 초과, 도우미 응답 없음,
   도우미가 작업을 잃음, 자식 세션 안에서 실행).
   대상 스크립트는 -NonInteractive로 돈다. 입력을 물으면(빠진 필수 인자 등) 기다리지 않고 실패한다.

이 스크립트가 중간에 끝나면 작업도 끝난다.
- Ctrl+C: 시작하지 않은 작업은 지우고, 도는 작업은 도우미가 끝낸다. 종료 코드는 130이다. 작업을 기다리는 동안 Ctrl+C를 신호가
  아니라 글쇠로 받는다. 신호로 멈춘 스크립트의 finally에서는 exit가 듣지 않아 0으로 끝나기 때문이다. 그동안 친 다른 글쇠는 버린다.
  입력이 콘솔이 아니면(파이프, CI) 글쇠를 읽을 수 없어 신호로 받고, 종료 코드는 PowerShell이 정한다.
- 터미널을 닫거나 강제로 끝냄: 도우미가 보낸 쪽이 사라진 것을 보고 작업을 버리거나 끝낸다.
작업 파일에는 인자가 들어가므로(테스트 컨테이너 비밀번호 등) 도우미가 읽는 즉시 지운다. 이 스크립트는 인자를 출력하지 않는다.

.EXAMPLE
pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1
pwsh scripts/run_in_child.ps1 -JobTimeoutSeconds 600 scripts/check_cancel.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
#>
# 인자는 손으로 읽는다. param 블록을 두면 공통 매개변수(-Debug 등)와 이름 앞부분 맞추기(-Job → -JobTimeoutSeconds)가 대상
# 스크립트의 인자를 가로챈다(#43 최종 검토).
$ErrorActionPreference = 'Stop'
$Root = Join-Path $env:LOCALAPPDATA 'DA-DB\child-session'
$QueueDir = Join-Path $Root 'queue'
$ChildFile = Join-Path $Root 'child.json'
$Heartbeat = Join-Path $QueueDir 'agent.alive'
$StateFile = Join-Path $Root 'connector.state'
$UnavailableCode = 2
$Usage = '사용법: run_in_child.ps1 [-JobTimeoutSeconds <10~7200>] [-LoginWaitSeconds <10~1800>] <스크립트.ps1> [인자...]'

function Stop-Unavailable([string]$message) {
  Write-Host "[자식 세션] $message"
  exit $UnavailableCode
}

# ---- 인자
$JobTimeoutSeconds = 1800
$LoginWaitSeconds = 300
$Script = $null
$ScriptArgs = [Collections.Generic.List[string]]::new()
$i = 0
while ($i -lt $args.Count) {
  $arg = $args[$i]
  if ($null -ne $Script) {
    # 같은 프로세스에서 불렀을 때 배열이 오면 -File처럼 쉼표로 잇는다.
    $ScriptArgs.Add($(if ($arg -is [array]) { $arg -join ',' } else { [string]$arg }))
    $i++
    continue
  }
  $text = [string]$arg
  if ($text -in '-JobTimeoutSeconds', '-LoginWaitSeconds') {
    $value = 0
    if ($i + 1 -ge $args.Count -or -not [int]::TryParse([string]$args[$i + 1], [ref]$value)) { Stop-Unavailable "$text 뒤에 초를 준다. $Usage" }
    if ($text -eq '-JobTimeoutSeconds') {
      if ($value -lt 10 -or $value -gt 7200) { Stop-Unavailable "-JobTimeoutSeconds는 10~7200초다: $value" }
      $JobTimeoutSeconds = $value
    }
    else {
      if ($value -lt 10 -or $value -gt 1800) { Stop-Unavailable "-LoginWaitSeconds는 10~1800초다: $value" }
      $LoginWaitSeconds = $value
    }
    $i += 2
    continue
  }
  if ($text.StartsWith('-')) { Stop-Unavailable "모르는 옵션: $text. 이 스크립트의 옵션은 스크립트 경로 앞에 둔다. $Usage" }
  $Script = $text
  $i++
}
if (-not $Script) { Stop-Unavailable $Usage }

function Read-Json([string]$path) {
  if (-not (Test-Path $path)) { return $null }
  try { Get-Content $path -Raw -Encoding utf8 | ConvertFrom-Json } catch { $null }
}

function ConvertTo-Utc($value) {
  if ($value -is [datetime]) { return $value.ToUniversalTime() }
  [datetime]::Parse($value, [Globalization.CultureInfo]::InvariantCulture, 'RoundtripKind').ToUniversalTime()
}

function Get-HeartbeatAge($beat) {
  if (-not $beat -or -not $beat.time) { return [double]::PositiveInfinity }
  ((Get-Date).ToUniversalTime() - (ConvertTo-Utc $beat.time)).TotalSeconds
}

# 쓸 수 있는 도우미의 하트비트. 없으면 $null.
function Get-LiveAgent {
  $child = Read-Json $ChildFile
  $beat = Read-Json $Heartbeat
  if (-not $child -or -not $beat) { return $null }
  if ($beat.sessionId -ne $child.sessionId -or $beat.sessionId -eq $mySession) { return $null }
  if ((Get-HeartbeatAge $beat) -ge 10) { return $null }
  $beat
}

function Test-ConnectorRunning {
  $mutex = $null
  if ([Threading.Mutex]::TryOpenExisting('Local\DA-DB-child-session', [ref]$mutex)) { $mutex.Dispose(); return $true }
  $false
}

function Get-ConnectorPhase { if (Test-Path $StateFile) { (Get-Content $StateFile -Raw -ErrorAction SilentlyContinue).Trim() } else { '' } }

# 연결기가 떠 있는데 도우미를 기다려도 소용없는 상태인지. 이유를 돌려주고, 기다릴 만하면 $null.
function Get-HopelessReason {
  if ((Get-ConnectorPhase) -eq 'disconnected') {
    return '자식 세션 연결이 끊겨 있다. 알림 영역의 DA-DB 자식 세션 메뉴에서 다시 시작을 누르거나, 끝내기 뒤 다시 실행한다'
  }
  $child = Read-Json $ChildFile
  if (-not $child) { return $null }
  $beat = Read-Json $Heartbeat
  if ($beat -and $beat.sessionId -eq $child.sessionId) {
    if ((Get-HeartbeatAge $beat) -gt 30) { return '자식 세션은 연결되어 있지만 도우미가 응답하지 않는다. 알림 영역의 DA-DB 자식 세션 메뉴에서 다시 시작을 누른다' }
    return $null
  }
  # 다시 로그인한 직후에는 새 도우미가 아직 하트비트를 쓰지 않았다. 로그인 확인 뒤 90초까지는 기다린다.
  $since = ((Get-Date).ToUniversalTime() - (ConvertTo-Utc $child.connectedAt)).TotalSeconds
  if ($since -gt 90) { return '자식 세션에 도우미가 뜨지 않았다. child_session.ps1 -Setup을 확인하고 연결기 메뉴의 다시 시작을 누른다' }
  $null
}

$mySession = (Get-Process -Id $PID).SessionId
$scriptPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Script)
$name = Split-Path $scriptPath -Leaf
if (-not (Test-Path (Join-Path $Root 'setup.json'))) { Stop-Unavailable '설치되어 있지 않다. 먼저 관리자 PowerShell에서 pwsh scripts/child_session.ps1 -Setup' }
$child = Read-Json $ChildFile
if ($child -and $child.sessionId -eq $mySession) { Stop-Unavailable '자식 세션 안에서는 쓸 수 없다' }

# 1. 도우미
$agent = Get-LiveAgent
if (-not $agent) {
  if (Test-ConnectorRunning) {
    $reason = Get-HopelessReason
    if ($reason) { Stop-Unavailable $reason }
  }
  else {
    $global:LASTEXITCODE = 0
    & (Join-Path $PSScriptRoot 'child_session.ps1')
    if ($LASTEXITCODE -ne 0) { exit $UnavailableCode }
  }
  Write-Host "[자식 세션] 연결을 기다린다. 주 모니터의 연결 창이나 Windows 보안 창이 뜨면 Windows 비밀번호로 로그인한다(최대 ${LoginWaitSeconds}초)."
  $deadline = (Get-Date).AddSeconds($LoginWaitSeconds)
  $startedAt = Get-Date
  $told = ''
  while (-not ($agent = Get-LiveAgent)) {
    $phase = if (Test-ConnectorRunning) { Get-ConnectorPhase } else { '' }
    if ($phase -ne $told) {
      switch ($phase) {
        'loginExpired' { Write-Host '[자식 세션] 로그인하지 않은 채 연결이 닫혔다. 연결 창을 누르면 다시 연결한다' }
        'locked' { Write-Host '[자식 세션] 자식 세션이 잠겨 있다. 연결 창에서 Windows 비밀번호로 푼다' }
      }
      $told = $phase
    }
    if ((Get-Date) -gt $deadline) { Stop-Unavailable "${LoginWaitSeconds}초 안에 자식 세션의 도우미가 준비되지 않았다" }
    # 연결기가 시작에 실패해 끝났으면 기다려도 소용없다(뮤텍스는 연결기가 뜬 뒤 1~2초 안에 생긴다).
    if (((Get-Date) - $startedAt).TotalSeconds -gt 15 -and -not (Test-ConnectorRunning)) {
      Stop-Unavailable "연결기가 끝났다. $Root\connector.log를 본다"
    }
    if (Test-ConnectorRunning) {
      $reason = Get-HopelessReason
      if ($reason) { Stop-Unavailable $reason }
    }
    Start-Sleep -Seconds 1
  }
}

# 2. 도우미 버전
$repoAgent = Join-Path $PSScriptRoot 'screen_agent.ps1'
if ((Test-Path $repoAgent) -and (Get-FileHash $repoAgent -Algorithm SHA256).Hash -ne $agent.agentSha256) {
  Write-Host '[자식 세션] 경고: 도는 도우미가 저장소의 screen_agent.ps1과 다르다. child_session.ps1 -Setup을 다시 돌리고 연결기 메뉴의 다시 시작을 누른다'
}

# 3. 화면
$deadline = (Get-Date).AddSeconds(30)
while (-not $agent.display -and (Get-Date) -lt $deadline) {
  Start-Sleep -Seconds 1
  $agent = Get-LiveAgent
  if (-not $agent) { Stop-Unavailable '도우미가 응답하지 않는다' }
}
if (-not $agent.display) { Write-Host '[자식 세션] 경고: 자식 세션 화면이 그려지지 않는다. 화면 캡처와 키 입력이 실패할 수 있다' }

# 4. 작업
$id = '{0}-{1}' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'), ([guid]::NewGuid().ToString('N').Substring(0, 8))
$jobPath = Join-Path $QueueDir "$id.job"
$logPath = Join-Path $QueueDir "$id.log"
$exitPath = Join-Path $QueueDir "$id.exit"
$cancelPath = Join-Path $QueueDir "$id.cancel"
# 도는 작업은 파일로 남지 않는다(도우미가 읽자마자 지운다). 하트비트의 job으로 센다.
$ahead = @(Get-ChildItem $QueueDir -File -Filter '*.job').Count + $(if ((Read-Json $Heartbeat).job) { 1 } else { 0 })
$me = Get-Process -Id $PID
[ordered]@{
  script = $scriptPath
  # 날짜처럼 생긴 인자를 ConvertFrom-Json이 DateTime으로 바꾸지 않게 base64로 넘긴다.
  argsBase64 = @($ScriptArgs | ForEach-Object { [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($_)) })
  cwd = (Get-Location).ProviderPath
  timeoutSeconds = $JobTimeoutSeconds
  # 이 스크립트가 사라지면(터미널을 닫음 등) 도우미가 작업을 버리거나 끝낸다.
  senderPid = $PID
  senderStartTicks = $me.StartTime.ToUniversalTime().Ticks
} | ConvertTo-Json | Set-Content "$jobPath.tmp" -Encoding utf8
Move-Item "$jobPath.tmp" $jobPath
if ($ahead -gt 0) { Write-Host "[자식 세션] 앞 작업 ${ahead}개를 기다린다" }
Write-Host "[자식 세션 $($agent.sessionId)] $name 실행"

# 작업을 넣은 뒤에는 그 세션의 도우미만 본다. 연결기를 끝내 연결이 끊겨도(child.json이 지워져도) 도우미는 끊긴 세션에서 작업을 마저 돌린다.
$session = $agent.sessionId
$finished = $false
$code = $UnavailableCode
$reader = $null

function Read-NewLines {
  if (-not $script:reader -and (Test-Path $logPath)) {
    $script:reader = [IO.StreamReader]::new([IO.FileStream]::new($logPath, 'Open', 'Read', 'ReadWrite, Delete'), [Text.Encoding]::UTF8)
  }
  if ($script:reader) { while ($null -ne ($line = $script:reader.ReadLine())) { Write-Output $line } }
}

# 기다리기를 포기할 때 작업을 남기지 않는다. 남기면 다음 도우미가 아무도 보지 않는 작업(인자에 비밀번호)을 실행한다.
function Remove-OwnJob {
  if (Test-Path $jobPath) { Remove-Item $jobPath -Force -ErrorAction SilentlyContinue }
  else { Set-Content $cancelPath '' -Encoding utf8 -ErrorAction SilentlyContinue }
}

# Ctrl+C를 글쇠로 받는 콘솔인지. 입력이 콘솔이 아니면 설정할 때 예외가 난다.
$keys = $false
if (-not [Console]::IsInputRedirected) { try { [Console]::TreatControlCAsInput = $true; $keys = $true } catch { } }

function Test-CancelKey {
  while ([Console]::KeyAvailable) {
    $key = [Console]::ReadKey($true)
    if ($key.Key -eq 'C' -and $key.Modifiers -eq 'Control') { return $true }
  }
  $false
}

try {
  $lastBeat = Get-Date
  $lastTick = Get-Date
  $lostSince = $null
  $warnedDisplay = $false
  while ($true) {
    if ($keys -and (Test-CancelKey)) { $code = 130; break }
    Read-NewLines
    if (Test-Path $exitPath) {
      Start-Sleep -Milliseconds 200
      Read-NewLines
      $code = [int](Get-Content $exitPath -Raw).Trim()
      $finished = $true
      break
    }
    $now = Get-Date
    # PC가 잠들었다 깨면 이 루프도 멈췄다. 그 사이를 도우미의 침묵으로 세지 않는다.
    if (($now - $lastTick).TotalSeconds -gt 10) { $lastBeat = $now; $lostSince = $null }
    $lastTick = $now
    $beat = Read-Json $Heartbeat
    $fresh = $beat -and (Get-HeartbeatAge $beat) -lt 10 -and ($beat.sessionId -eq $session -or $beat.job -eq $id)
    if ($fresh) {
      $lastBeat = $now
      if (-not $beat.display -and $beat.job -eq $id -and -not $warnedDisplay) {
        Write-Host '[자식 세션] 경고: 자식 세션 화면이 그려지지 않는다(연결이 끊겼다). 화면이 필요한 작업은 실패할 수 있다'
        $warnedDisplay = $true
      }
      # 도우미가 작업을 가져갔는데(.job 없음) 그 작업을 돌리고 있지도 않고 결과도 없으면 잃은 것이다.
      if (-not (Test-Path $jobPath) -and $beat.job -ne $id) {
        if (-not $lostSince) { $lostSince = $now }
        elseif (($now - $lostSince).TotalSeconds -gt 10 -and -not (Test-Path $exitPath)) {
          Write-Host '[자식 세션] 도우미가 작업을 가져간 뒤 결과를 남기지 않았다. 도우미 기록(agent.log)을 본다'
          $finished = $true
          break
        }
      }
      else { $lostSince = $null }
    }
    elseif (($now - $lastBeat).TotalSeconds -gt 30) {
      Write-Host '[자식 세션] 도우미가 30초 넘게 응답하지 않는다. 연결기 메뉴의 다시 시작을 누른 뒤 다시 실행한다'
      Remove-OwnJob
      $finished = $true
      break
    }
    Start-Sleep -Milliseconds 300
  }
}
finally {
  if ($keys) { [Console]::TreatControlCAsInput = $false }
  if ($reader) { $reader.Dispose() }
  if (-not $finished) {
    # Ctrl+C. 시작하지 않은 작업은 지우고, 도는 작업은 도우미에게 끝내게 한 뒤 결과 파일을 치운다.
    if (Test-Path $jobPath) { Remove-Item $jobPath -Force -ErrorAction SilentlyContinue; Write-Host '[자식 세션] 시작하지 않은 작업을 지웠다' }
    else {
      Set-Content $cancelPath '' -Encoding utf8
      $deadline = (Get-Date).AddSeconds(10)
      while (-not (Test-Path $exitPath) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 200 }
      Remove-Item $logPath, $exitPath -Force -ErrorAction SilentlyContinue
      Write-Host '[자식 세션] 작업을 취소했다'
    }
  }
}
if (Test-Path $exitPath) { Remove-Item $logPath, $exitPath -Force -ErrorAction SilentlyContinue }
Write-Host "[자식 세션] 종료 코드 $code"
exit $code
