#Requires -Version 7.0
<#
.SYNOPSIS
실제 앱에서 쿼리 취소를 잰다: 취소 → 다음 프레임에 UI가 취소 상태인지, 서버에서 쿼리가 1초 안에 멈추는지, 연결이 유지되는지.

.DESCRIPTION
release 앱을 취소 측정 모드(DADB_CANCEL_PROBE)와 측정 모드 연결로 띄운다. 앱은 연결해 SELECT pg_sleep(60)을 실행하고,
실행 중이 된 지 1초 뒤 취소 버튼과 같은 처리를 부른 다음, 그 시각과 바로 다음 프레임의 시각·상태 줄, "취소됨"이 된 시각을
결과 파일에 쓴다(Unix 밀리초).

그동안 이 스크립트는 컨테이너 안의 psql로 앱 연결(application_name='DA-DB')의 pid와 state를 20ms마다 읽는다(\watch).
앱은 에디터 연결과 스키마 트리 연결 둘을 맺으므로(#24), pg_sleep을 실행한 백엔드(query에 pg_sleep이 든 것)만 본다.
취소 뒤에도 그 백엔드의 마지막 쿼리 글자는 남아 같은 pid를 계속 본다.
줄을 받은 순간의 시각을 붙여, 취소 뒤 처음으로 active가 아닌 줄이 온 시각을 서버가 멈춘 시각으로 본다. 확인 간격(20ms)과
docker exec 전달 지연만큼 늦게 잡히므로 실제보다 길게 나온다.

판정(로드맵 합격 기준): 모든 회에서
- 취소 다음 프레임의 상태 줄이 취소 상태("취소 중…" 또는 "취소됨")
- 취소 뒤 1초 안에 서버에서 그 연결이 active에서 벗어남
- 연결 유지(같은 pid가 취소 뒤에도 남아 있음)

비밀번호는 앱의 환경변수에만 넣고 출력하지 않는다. 테스트 컨테이너에만 쓴다.

-Tls로 측정 모드 연결의 TLS 모드(연결 파일의 값)를 정한다. 기본은 disable이다. TLS로 연결하면 취소 요청도 TLS로 간다.
TLS 연결의 취소는 TLS를 켠 테스트 컨테이너에 -Tls require로 붙어 잰다(mydocs/manual/perf_measurement.md 6.1절).

앱은 사용자의 연결 목록 대신 예시 연결 파일(scripts/fixtures/measure_connections.toml, 연결 10개)을 복사한 임시 설정 폴더
(DADB_CONFIG_DIR)로 띄운다. 측정값이 사용자 파일에 따라 달라지지 않고, 사용자 파일을 읽거나 쓰지 않는다.

.PARAMETER Exe
실행 파일. 직접 준 상대 경로는 지금 폴더를, 기본값은 저장소 루트를 기준으로 푼다.

.EXAMPLE
cargo build --release -p dadb-app
pwsh scripts/check_cancel.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
pwsh scripts/check_cancel.ps1 -Connect postgres@localhost:55433/postgres -Password <테스트 비밀번호> -Container dadb-measure-tls -Tls require
#>
param(
  [string]$Exe = 'target/release/dadb-app.exe',
  [ValidateRange(1, 100)] [int]$Runs = 5,
  [Parameter(Mandatory)] [ValidatePattern('^[^@]+@[^:/]+:\d+/.+$')] [string]$Connect,
  [string]$Password = '',
  [Parameter(Mandatory)] [string]$Container,
  [ValidateRange(10, 600)] [int]$TimeoutSeconds = 90,
  # 측정 모드 연결의 TLS 모드(DADB_PROBE_TLS).
  [ValidateSet('disable', 'prefer', 'require', 'verify-full')] [string]$Tls = 'disable'
)
$ErrorActionPreference = 'Stop'
$LimitMs = 1000

$repoRoot = Split-Path $PSScriptRoot -Parent
$exePath = if ($PSBoundParameters.ContainsKey('Exe')) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Exe) } else { Join-Path $repoRoot $Exe }
if (-not (Test-Path $exePath)) { throw "실행 파일이 없다: $exePath (먼저 cargo build --release -p dadb-app)" }
$null = $Connect -match '^(?<user>[^@]+)@[^:/]+:\d+/(?<db>.+)$'
$user = $Matches.user
$db = $Matches.db

# 표준 출력의 줄마다 받은 순간의 시각(Unix 밀리초)을 붙인다. PowerShell 이벤트는 늦게 돌아 따로 읽는 스레드를 둔다.
Add-Type -TypeDefinition @'
using System;
using System.Collections.Concurrent;
using System.IO;
using System.Threading;
public static class StampedLines {
    public static ConcurrentQueue<Tuple<long, string>> Start(StreamReader reader) {
        var queue = new ConcurrentQueue<Tuple<long, string>>();
        var thread = new Thread(() => {
            string line;
            while ((line = reader.ReadLine()) != null) {
                queue.Enqueue(Tuple.Create(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(), line));
            }
        });
        thread.IsBackground = true;
        thread.Start();
        return queue;
    }
}
'@

function Start-Watcher {
  $psi = [Diagnostics.ProcessStartInfo]::new('docker')
  foreach ($arg in 'exec', '-i', $Container, 'psql', '-U', $user, '-d', $db, '-At', '-q') { $psi.ArgumentList.Add($arg) }
  $psi.UseShellExecute = $false
  $psi.RedirectStandardInput = $true
  $psi.RedirectStandardOutput = $true
  $proc = [Diagnostics.Process]::Start($psi)
  $queue = [StampedLines]::Start($proc.StandardOutput)
  # 20ms마다 최대 3000번(60초) 읽는다. 앱이 끝나면 프로세스를 끝낸다.
  $proc.StandardInput.WriteLine("SELECT pid, coalesce(state, '') FROM pg_stat_activity WHERE application_name = 'DA-DB' AND query LIKE '%pg_sleep%' \watch i=0.02 c=3000")
  $proc.StandardInput.Flush()
  [pscustomobject]@{ Process = $proc; Queue = $queue }
}

function Measure-Once([int]$index) {
  $resultFile = Join-Path ([IO.Path]::GetTempPath()) "dadb_cancel_$([guid]::NewGuid()).txt"
  $watcher = Start-Watcher
  $psi = [Diagnostics.ProcessStartInfo]::new($exePath)
  $psi.UseShellExecute = $false
  foreach ($name in 'DADB_STARTUP_PROBE', 'DADB_SCROLL_PROBE') { $psi.Environment.Remove($name) | Out-Null }
  $psi.Environment['DADB_CANCEL_PROBE'] = $resultFile
  $psi.Environment['DADB_PROBE_CONNECT'] = $Connect
  $psi.Environment['DADB_PROBE_PASSWORD'] = $Password
  $psi.Environment['DADB_PROBE_TLS'] = $Tls
  # 사용자의 연결 목록 대신 예시 연결 파일(연결 10개)이 든 임시 폴더를 쓴다.
  $configDir = Join-Path ([IO.Path]::GetTempPath()) "dadb_config_$([guid]::NewGuid())"
  New-Item -ItemType Directory $configDir | Out-Null
  Copy-Item (Join-Path $PSScriptRoot 'fixtures/measure_connections.toml') (Join-Path $configDir 'connections.toml')
  $psi.Environment['DADB_CONFIG_DIR'] = $configDir
  # 창을 열지 못하면 메시지 상자 없이 바로 종료 코드 1로 끝나게 한다(#26).
  $psi.Environment['DADB_NO_ERROR_BOX'] = '1'
  $proc = [Diagnostics.Process]::Start($psi)
  try {
    if (-not $proc.WaitForExit($TimeoutSeconds * 1000)) { throw "${index}회: ${TimeoutSeconds}초 안에 끝나지 않았다" }
    if (-not (Test-Path $resultFile)) { throw "${index}회: 결과 파일이 없다(종료 코드 $($proc.ExitCode))" }
    $lines = Get-Content $resultFile -Encoding utf8
  }
  finally {
    if (-not $proc.HasExited) { $proc.Kill(); $proc.WaitForExit() }
    if (-not $watcher.Process.HasExited) { $watcher.Process.Kill() }
    if (Test-Path $resultFile) { Remove-Item $resultFile }
    Remove-Item -Recurse -Force $configDir -ErrorAction SilentlyContinue
  }

  $events = @{}
  foreach ($line in $lines) {
    $parts = $line -split "`t"
    if ($parts.Count -ge 2) { $events[$parts[0]] = [pscustomobject]@{ Ms = [long]$parts[1]; Detail = ($parts[2..($parts.Count - 1)] -join "`t") } }
  }
  if ($events.ContainsKey('error')) { throw "${index}회: 앱이 측정하지 못했다: $($events['error'].Detail)" }
  foreach ($name in 'cancel_clicked', 'first_frame_after', 'cancelled') {
    if (-not $events.ContainsKey($name)) { throw "${index}회: 결과 파일에 $name 줄이 없다" }
  }
  $clicked = $events['cancel_clicked'].Ms
  $rows = @($watcher.Queue.ToArray() | ForEach-Object {
      if ($_.Item2 -match '^(\d+)\|(.*)$') { [pscustomobject]@{ Ms = $_.Item1; Pid = [int]$Matches[1]; State = $Matches[2] } }
    })
  $before = @($rows | Where-Object { $_.Ms -lt $clicked -and $_.State -eq 'active' }) | Select-Object -Last 1
  if (-not $before) { throw "${index}회: 취소 전에 active인 앱 연결을 보지 못했다" }
  $idle = @($rows | Where-Object { $_.Ms -ge $clicked -and $_.Pid -eq $before.Pid -and $_.State -ne 'active' }) | Select-Object -First 1
  $frameText = $events['first_frame_after'].Detail
  [pscustomobject]@{
    Index = $index
    FrameMs = $events['first_frame_after'].Ms - $clicked
    FrameText = $frameText
    FrameOk = $frameText -eq '취소 중…' -or $frameText -like '취소됨*'
    UiCancelledMs = $events['cancelled'].Ms - $clicked
    ServerMs = if ($idle) { $idle.Ms - $clicked } else { $null }
    ServerState = if ($idle) { $idle.State } else { $null }
    # 서버가 멈춘 뒤에도 같은 pid가 보이면 연결이 유지된 것이다(앱은 취소 뒤 2초 더 떠 있다).
    Kept = [bool]$idle -and [bool](@($rows | Where-Object { $_.Ms -gt $idle.Ms -and $_.Pid -eq $before.Pid }).Count)
    Pid = $before.Pid
  }
}

$results = for ($i = 1; $i -le $Runs; $i++) {
  $r = Measure-Once $i
  "{0}회: 다음 프레임 {1} ms('{2}'), UI 취소됨 {3} ms, 서버 멈춤 {4} ms(state={5}), 연결 유지 {6} (pid {7})" -f $i,
    $r.FrameMs, $r.FrameText, $r.UiCancelledMs, $(if ($null -eq $r.ServerMs) { '없음' } else { $r.ServerMs }), $r.ServerState,
    $(if ($r.Kept) { '예' } else { '아니오' }), $r.Pid | Out-Host
  $r
}

$server = @($results.ServerMs | Where-Object { $null -ne $_ } | Sort-Object)
''
"요약 ({0}회)" -f $Runs
"  다음 프레임: 최대 {0} ms" -f ($results.FrameMs | Measure-Object -Maximum).Maximum
"  서버 멈춤: 최대 {0} ms, 중앙값 {1} ms (20ms 간격 확인이라 실제보다 길게 나온다)" -f $(if ($server.Count) { $server[-1] } else { '-' }),
  $(if ($server.Count) { $server[[int][math]::Floor($server.Count / 2)] } else { '-' })
$pass = @($results | Where-Object { -not $_.FrameOk -or $null -eq $_.ServerMs -or $_.ServerMs -ge $LimitMs -or -not $_.Kept }).Count -eq 0
"판정(다음 프레임에 취소 상태, 서버 1초 안, 연결 유지): " + $(if ($pass) { '통과' } else { '실패' })
