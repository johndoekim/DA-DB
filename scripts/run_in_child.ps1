#Requires -Version 7.0
<#
.SYNOPSIS
PowerShell 스크립트를 자식 세션에서 실행하고 출력과 종료 코드를 그대로 돌려준다(mydocs/manual/child_session.md).

.DESCRIPTION
UI를 조작하는 확인 스크립트(check_ime.ps1 등)를 자식 세션 안의 도우미(screen_agent.ps1)에게 맡긴다. 그동안 원래 세션의 키보드,
마우스, 화면은 사용자가 그대로 쓴다. 사용법은 스크립트를 직접 돌릴 때와 같다. 스크립트 뒤의 인자는 문자열 그대로 넘어간다.
  pwsh scripts/check_ime.ps1 -Targets 'SQL 에디터'
  pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1 -Targets 'SQL 에디터'

순서
1. 도우미를 확인한다. 하트비트(queue\agent.alive)가 10초 안에 쓰였고, 그 세션이 연결기가 연 자식 세션(child.json)이어야 한다.
   연결기가 없으면 띄우고, 로그인(또는 Windows 보안 창 입력)을 -LoginWaitSeconds까지 기다린다.
2. 저장소의 screen_agent.ps1과 도는 도우미가 다르면 알린다(child_session.ps1 -Setup 뒤 연결기 메뉴의 다시 시작).
3. 자식 세션 화면이 그려질 때까지(하트비트의 display) 최대 30초 기다린다.
4. 작업 파일을 넣고, 스크립트 출력을 따라 출력하고, 스크립트의 종료 코드로 끝난다.
   도우미가 정하는 코드: 124 제한 시간 초과, 125 작업 파일 오류(.ps1이 아니거나 없음), 130 취소.
   이 스크립트가 정하는 코드: 2 도우미를 쓸 수 없음(설치 안 됨, 로그인 시간 초과, 도우미 응답 없음, 자식 세션 안에서 실행).
Ctrl+C로 끝내면 아직 시작하지 않은 작업은 지우고, 도는 작업은 도우미가 끝낸다. 이때 종료 코드는 PowerShell이 정한다(0으로 나온다).
멈춘 스크립트의 finally에서는 exit가 듣지 않고, 프로세스를 강제로 끝내면 이 스크립트를 부른 대화형 셸까지 닫히기 때문이다.

이 스크립트의 인자 이름은 대상 스크립트와 겹치지 않게 정했다(check_cancel.ps1에 -TimeoutSeconds가 있다).
-File로 실행하면 배열 인자(-Targets 'a','b')는 한 문자열로 넘어간다. 대상 스크립트를 직접 -File로 돌릴 때와 같다.
작업 파일에는 인자가 들어가므로(테스트 컨테이너 비밀번호 등) 도우미가 읽는 즉시 지운다. 이 스크립트는 인자를 출력하지 않는다.

.EXAMPLE
pwsh scripts/run_in_child.ps1 scripts/check_ime.ps1
pwsh scripts/run_in_child.ps1 scripts/check_cancel.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
#>
param(
  [Parameter(Mandatory, Position = 0)] [string]$Script,
  [ValidateRange(10, 7200)] [int]$JobTimeoutSeconds = 1800,
  [ValidateRange(10, 1800)] [int]$LoginWaitSeconds = 300,
  [Parameter(ValueFromRemainingArguments)] [string[]]$ScriptArgs = @()
)
$ErrorActionPreference = 'Stop'
$Root = Join-Path $env:LOCALAPPDATA 'DA-DB\child-session'
$QueueDir = Join-Path $Root 'queue'
$ChildFile = Join-Path $Root 'child.json'
$Heartbeat = Join-Path $QueueDir 'agent.alive'
$UnavailableCode = 2

function Read-Json([string]$path) {
  if (-not (Test-Path $path)) { return $null }
  try { Get-Content $path -Raw -Encoding utf8 | ConvertFrom-Json } catch { $null }
}

function Get-HeartbeatAge($beat) {
  if (-not $beat -or -not $beat.time) { return [double]::PositiveInfinity }
  $time = if ($beat.time -is [datetime]) { $beat.time } else { [datetime]::Parse($beat.time, [Globalization.CultureInfo]::InvariantCulture, 'RoundtripKind') }
  ((Get-Date).ToUniversalTime() - $time.ToUniversalTime()).TotalSeconds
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

function Stop-Unavailable([string]$message) {
  Write-Host "[자식 세션] $message"
  exit $UnavailableCode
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
  $stale = Read-Json $Heartbeat
  if ((Test-ConnectorRunning) -and $child -and (Get-HeartbeatAge $stale) -gt 30) {
    Stop-Unavailable '자식 세션은 연결되어 있지만 도우미가 응답하지 않는다. 알림 영역의 DA-DB 자식 세션 메뉴에서 다시 시작을 누른다'
  }
  if (-not (Test-ConnectorRunning)) {
    & (Join-Path $PSScriptRoot 'child_session.ps1') | Out-Null
  }
  Write-Host "[자식 세션] 연결을 기다린다. 주 모니터의 연결 창이나 Windows 보안 창이 뜨면 Windows 비밀번호로 로그인한다(최대 ${LoginWaitSeconds}초)."
  $deadline = (Get-Date).AddSeconds($LoginWaitSeconds)
  while (-not ($agent = Get-LiveAgent)) {
    if ((Get-Date) -gt $deadline) { Stop-Unavailable "${LoginWaitSeconds}초 안에 자식 세션의 도우미가 준비되지 않았다" }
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
# 도는 작업은 파일로 남지 않는다(도우미가 읽자마자 지운다). 하트비트의 job으로 센다.
$ahead = @(Get-ChildItem $QueueDir -File -Filter '*.job').Count + $(if ((Read-Json $Heartbeat).job) { 1 } else { 0 })
[ordered]@{ script = $scriptPath; args = @($ScriptArgs); cwd = (Get-Location).ProviderPath; timeoutSeconds = $JobTimeoutSeconds } |
  ConvertTo-Json | Set-Content "$jobPath.tmp" -Encoding utf8
Move-Item "$jobPath.tmp" $jobPath
if ($ahead -gt 0) { Write-Host "[자식 세션] 앞 작업 ${ahead}개를 기다린다" }
Write-Host "[자식 세션 $($agent.sessionId)] $name 실행"

$finished = $false
$reader = $null
# 작업을 넣은 뒤에는 그 세션의 도우미만 본다. 연결기를 끝내 연결이 끊겨도(child.json이 지워져도) 도우미는 끊긴 세션에서 작업을 마저 돌린다.
$session = $agent.sessionId
$warnedDisplay = $false
try {
  $lastBeat = Get-Date
  while ($true) {
    if (-not $reader -and (Test-Path $logPath)) {
      $reader = [IO.StreamReader]::new([IO.FileStream]::new($logPath, 'Open', 'Read', 'ReadWrite, Delete'), [Text.Encoding]::UTF8)
    }
    if ($reader) { while ($null -ne ($line = $reader.ReadLine())) { Write-Output $line } }
    if (Test-Path $exitPath) {
      Start-Sleep -Milliseconds 200
      if ($reader) { while ($null -ne ($line = $reader.ReadLine())) { Write-Output $line } }
      $code = [int](Get-Content $exitPath -Raw).Trim()
      $finished = $true
      break
    }
    $beat = Read-Json $Heartbeat
    if ($beat -and $beat.sessionId -eq $session -and (Get-HeartbeatAge $beat) -lt 10) {
      $lastBeat = Get-Date
      if (-not $beat.display -and -not $warnedDisplay) {
        Write-Host '[자식 세션] 경고: 자식 세션 화면이 그려지지 않는다(연결이 끊겼다). 화면이 필요한 작업은 실패할 수 있다'
        $warnedDisplay = $true
      }
    }
    elseif (((Get-Date) - $lastBeat).TotalSeconds -gt 30) {
      Write-Host '[자식 세션] 도우미가 30초 넘게 응답하지 않는다. 연결기 메뉴의 다시 시작을 누른 뒤 다시 실행한다'
      $code = $UnavailableCode
      $finished = $true
      break
    }
    Start-Sleep -Milliseconds 300
  }
}
finally {
  if ($reader) { $reader.Dispose() }
  if (-not $finished) {
    # Ctrl+C. 시작하지 않은 작업은 지우고, 도는 작업은 도우미에게 끝내게 한 뒤 결과 파일을 치운다.
    if (Test-Path $jobPath) { Remove-Item $jobPath -Force -ErrorAction SilentlyContinue; Write-Host '[자식 세션] 시작하지 않은 작업을 지웠다' }
    else {
      Set-Content (Join-Path $QueueDir "$id.cancel") '' -Encoding utf8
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
