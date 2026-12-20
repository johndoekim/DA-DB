#Requires -Version 7.0
<#
.SYNOPSIS
자식 세션 스크립트(child_session.ps1, run_in_child.ps1, screen_agent.ps1)의 시험. 자식 세션 없이 돈다. Windows에서만 돈다.

.DESCRIPTION
run_in_child.ps1을 가짜 도우미(fake_agent.ps1)에게 붙인다. 작업을 돌리는 코드는 진짜 도우미의 것이다. 폴더는 LOCALAPPDATA를
임시 폴더로 바꿔 나누므로, 떠 있는 연결기와 도우미를 건드리지 않는다.

.EXAMPLE
pwsh scripts/tests/test_child.ps1
#>
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'assert.ps1')
if (-not $IsWindows) { '자식 세션은 Windows에만 있다'; exit 0 }
$scripts = Split-Path $PSScriptRoot -Parent
$pwsh = (Get-Process -Id $PID).Path
$work = Join-Path ([IO.Path]::GetTempPath()) "dadb test $([guid]::NewGuid().ToString('N'))"
$root = Join-Path $work 'DA-DB\child-session'
$queue = Join-Path $root 'queue'
New-Item -ItemType Directory -Force $queue | Out-Null
$localAppData = $env:LOCALAPPDATA
$agent = $null

function Start-Agent([string]$mode) {
  Stop-Agent
  Get-ChildItem $queue | Remove-Item -Force
  $script:agent = Start-Process $pwsh -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile', '-File', "`"$(Join-Path $PSScriptRoot 'fake_agent.ps1')`"", '-Root', "`"$root`"", '-Mode', $mode
  $deadline = (Get-Date).AddSeconds(30)
  while (-not (Test-Path (Join-Path $queue 'agent.alive'))) {
    if ((Get-Date) -gt $deadline) { throw '가짜 도우미가 뜨지 않았다' }
    Start-Sleep -Milliseconds 100
  }
}

function Stop-Agent { if ($script:agent -and -not $script:agent.HasExited) { $script:agent.Kill(); $script:agent.WaitForExit() } }

# run_in_child.ps1을 돌려 출력과 종료 코드를 돌려준다.
function Invoke-InChild([string[]]$arguments) {
  $text = & $pwsh -NoProfile -NonInteractive -File (Join-Path $scripts 'run_in_child.ps1') @arguments 2>&1 | Out-String -Width 4000
  [pscustomobject]@{ Text = $text; Code = $LASTEXITCODE }
}

# job_wait.ps1이 쓴 pid 가운데 아직 도는 것의 수
function Get-LeftCount([string]$pidFile) {
  @((Get-Content $pidFile -Raw).Trim() -split ' ' | Where-Object { Get-Process -Id $_ -ErrorAction SilentlyContinue }).Count
}

try {
  # ---- 설치 기록과 되돌리기
  . ([scriptblock]::Create((Get-ScriptFunction (Join-Path $scripts 'child_session.ps1') @('New-SetupRecord', 'Get-RestorePlan', 'Stop-ChildSession', 'Read-Json', 'Invoke-Remove', 'Get-SignInState'))))
  # 순서: 연결됨, 세션 번호, 세션 상태(0 = 활성), 사용자, 잠김
  Assert-Equal (Get-SignInState 1 3 0 'user' $false) 'signedIn' '로그인된 세션에 붙으면 쓸 수 있다'
  Assert-Equal (Get-SignInState 1 3 0 'user' $true) 'locked' '다시 붙은 세션이 잠겨 있으면 풀리기를 기다린다'
  Assert-Equal (Get-SignInState 1 3 -1 '' $false) 'waiting' '로그인 화면에서는 기다린다'
  Assert-Equal (Get-SignInState 1 3 4 'user' $false) 'waiting' '끊긴 세션이 살아나기를 기다린다'
  Assert-Equal (Get-SignInState 2 3 0 'user' $false) 'waiting' '연결이 끝나기를 기다린다'

  # 파일에 쓰고 다시 읽은 기록으로 되돌릴 일을 정한다.
  function Get-PlanAfter([bool]$installed, [bool]$enabled, [bool]$denyExisted, $suppress) {
    $plan = Get-RestorePlan (New-SetupRecord $installed $enabled $denyExisted $suppress | ConvertTo-Json | ConvertFrom-Json) $true
    @($plan.Values)
  }
  Assert-Equal (Get-PlanAfter $false $false $false $null) @($true, $true, $null) '처음 설치: 켠 것을 끄고 만든 값을 지운다'
  Assert-Equal (Get-PlanAfter $false $true $true 1) @($false, $false, 1) '이미 쓰던 설정은 그대로 둔다'
  Assert-Equal (Get-PlanAfter $true $true $true 2) @($true, $true, $null) '기록 없이 다시 설치하면 지금 값을 설치 전 값으로 보지 않는다'
  Assert-Equal @((Get-RestorePlan $null $true).Values) @($true, $true, $null) '기록이 없으면 Windows 기본값으로 되돌린다'

  # -Remove 전체를 가짜 명령으로 돌린다. 시스템을 바꾸는 명령은 모두 같은 이름의 함수로 가리고 부른 것만 적는다.
  if ('DadbChildWts' -as [type]) { throw '진짜 DadbChildWts가 이미 있다' }
  Add-Type -TypeDefinition @'
public static class DadbChildWts {
    public static bool LogoffFails;
    public static System.Collections.Generic.List<string> Calls = new System.Collections.Generic.List<string>();
    public static int ChildId() { return 5; }
    public static void Logoff(int id, bool wait) { if (LogoffFails) throw new System.ComponentModel.Win32Exception(2); Calls.Add("logoff"); }
    public static void Enable(bool enable) { Calls.Add("enable " + enable); }
}
'@
  # Invoke-Remove는 부른 쪽의 함수와 변수를 먼저 찾으므로 여기 둔 것이 진짜를 가린다.
  function Invoke-FakeRemove([bool]$installed, $record, [bool]$logoffFails) {
    $calls = [DadbChildWts]::Calls
    $calls.Clear()
    [DadbChildWts]::LogoffFails = $logoffFails
    function Assert-Admin { }
    function Get-ConnectorProcess { }
    function Get-ScheduledTask { if ($installed) { 'task' } }
    function Unregister-ScheduledTask { $calls.Add('unregister') }
    function New-Object { throw '작업 폴더' }
    function Remove-ItemProperty { param($Path, $Name) $calls.Add("remove $Name") }
    function New-ItemProperty { param($Path, $Name, $PropertyType, $Value, [switch]$Force) $calls.Add("set $Name $Value") }
    function Write-Host { }
    $TaskPath, $TaskName, $TsKey, $ClientKey = '\DA-DB-TEST\', 'none', 'Env:\', 'Env:\'
    $Root = Join-Path $work 'remove'
    New-Item -ItemType Directory -Force $Root | Out-Null
    $SetupFile = Join-Path $Root 'setup.json'
    if ($record) { $record | ConvertTo-Json | Set-Content $SetupFile }
    Invoke-Remove
    @($calls) + $(if (Test-Path $Root) { '폴더 남음' })
  }
  $record = New-SetupRecord $false $true $true 1
  Assert-Equal @(Invoke-FakeRemove $true $record $false) @('logoff', 'unregister', 'set RemoteDesktop_SuppressWhenMinimized 1') '되돌리기는 로그아웃하고 설치 전 값으로 되돌린다'
  Assert-Equal @(Invoke-FakeRemove $true $record $true) @('unregister', 'set RemoteDesktop_SuppressWhenMinimized 1') '로그인하지 않은 세션이 남아 로그아웃이 실패해도 나머지를 되돌린다'
  Assert-Equal @(Invoke-FakeRemove $false $null $true) @() '설치하지 않았으면 사용자의 설정을 건드리지 않는다'

  # ---- 보내기와 도우미
  $env:LOCALAPPDATA = $work
  Set-Content (Join-Path $root 'setup.json') '{}'
  @{ sessionId = 999999; connectedAt = (Get-Date).ToUniversalTime().ToString('o') } | ConvertTo-Json | Set-Content (Join-Path $root 'child.json')
  $echo = Join-Path $PSScriptRoot 'job_echo.ps1'
  $wait = Join-Path $PSScriptRoot 'job_wait.ps1'

  Start-Agent 'normal'
  $result = Invoke-InChild @($echo, 'a b', '2026-12-20T00:00:00', '-Debug', '한글 "따옴표"', 'a,b', '-JobTimeoutSeconds', '')
  Assert-Equal $result.Code 7 '스크립트의 종료 코드로 끝난다'
  Assert-Equal @([regex]::Matches($result.Text, '(?m)^인자\[(.*)\]\r?$') | ForEach-Object { $_.Groups[1].Value }) `
    @('a b', '2026-12-20T00:00:00', '-Debug', '한글 "따옴표"', 'a,b', '-JobTimeoutSeconds', '') '인자를 글 그대로 넘긴다'
  Assert-Match $result.Text ([regex]::Escape("폴더[$((Get-Location).ProviderPath)]")) '부른 폴더에서 돈다'
  Assert-Match $result.Text '표준 에러' '표준 에러도 보인다'
  Assert-Equal (Invoke-InChild @((Join-Path $work 'none.ps1'))).Code 125 '없는 스크립트는 125다'

  $pids = Join-Path $work 'leave.txt'
  $started = Get-Date
  $result = Invoke-InChild @($wait, $pids, 'leave')
  Assert-Equal @($result.Code, (Get-LeftCount $pids)) @(0, 0) '작업이 끝나면 띄워 둔 프로세스도 끝난다'
  Assert-Equal (((Get-Date) - $started).TotalSeconds -lt 10) $true '남은 프로세스가 출력을 잡고 있어도 기다리지 않는다'

  $pids = Join-Path $work 'timeout.txt'
  $result = Invoke-InChild @('-JobTimeoutSeconds', '10', $wait, $pids, 'stay')
  Assert-Equal @($result.Code, (Get-LeftCount $pids)) @(124, 0) '제한 시간을 넘기면 124이고 모두 끝난다'

  # 콘솔이 있는 새 창(숨김)에서 돌리고 그 콘솔에 Ctrl+C 글쇠를 넣는다.
  $pids = Join-Path $work 'cancel.txt'
  $runner = Start-Process $pwsh -WindowStyle Hidden -PassThru -ArgumentList '-NoProfile', '-File', "`"$(Join-Path $scripts 'run_in_child.ps1')`"", "`"$wait`"", "`"$pids`"", 'stay'
  $null = $runner.Handle
  $deadline = (Get-Date).AddSeconds(30)
  while (-not (Test-Path $pids) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
  & $pwsh -NoProfile -File (Join-Path $PSScriptRoot 'send_ctrl_c.ps1') -TargetPid $runner.Id
  if (-not $runner.WaitForExit(20000)) { $runner.Kill() }
  Assert-Equal @($runner.ExitCode, (Get-LeftCount $pids)) @(130, 0) 'Ctrl+C는 작업을 끝내고 130이다'
  Assert-Equal @(Get-ChildItem $queue -Exclude 'agent.alive').Count 0 '끝난 작업의 파일을 남기지 않는다'

  Start-Agent 'lose'
  $result = Invoke-InChild @($echo)
  Assert-Equal $result.Code 2 '도우미가 작업을 잃으면 2다'
  Assert-Match $result.Text '결과를 남기지 않았다' '작업을 잃은 것을 알린다'
  Start-Agent 'vanish'
  $result = Invoke-InChild @($echo)
  Assert-Equal $result.Code 2 '도우미가 죽으면 2다'
  Assert-Match $result.Text '30초 넘게 응답하지 않는다' '도우미가 죽은 것을 알린다'

  # ---- 화면 찍기의 결과 폴더
  . ([scriptblock]::Create((Get-ScriptFunction (Join-Path $scripts 'capture_app.ps1') @('New-OutputDirectory'))))
  $out = Join-Path $work 'screen\20261220-000000'
  Assert-Equal @(1..3 | ForEach-Object { Split-Path (New-OutputDirectory $out) -Leaf }) @('20261220-000000', '20261220-000000-2', '20261220-000000-3') '같은 초에 찍어도 폴더가 겹치지 않는다'
}
finally {
  $env:LOCALAPPDATA = $localAppData
  Stop-Agent
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
Complete-Test
