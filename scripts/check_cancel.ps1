#Requires -Version 7.0
<#
.SYNOPSIS
실제 앱에서 쿼리 취소를 잰다: 취소 → 다음 프레임에 UI가 취소 상태인지, 서버에서 쿼리가 1초 안에 멈추는지, 연결이 유지되는지.

.DESCRIPTION
release 앱을 취소 측정 모드(DADB_CANCEL_PROBE)와 측정 모드 연결로 띄운다. 앱은 연결해 60초 걸리는 문장을 실행하고,
실행 중이 된 지 1초 뒤 취소 버튼과 같은 처리를 부른 다음, 그 시각과 바로 다음 프레임의 시각·상태 줄, "취소됨"이 된 시각을
결과 파일에 쓴다(Unix 밀리초).

그동안 이 스크립트는 앱 연결의 번호와 상태를 서버에서 20ms마다 읽는다.
- PostgreSQL(기본): SELECT pg_sleep(60)을 실행하고 컨테이너 안의 psql로 본다(\watch). 앱은 에디터 연결과 스키마 트리 연결 둘을
  맺으므로(#24), application_name이 'DA-DB'이고 query에 pg_sleep이 든 백엔드만 본다. 취소 뒤에도 그 백엔드의 마지막
  쿼리 글자는 남아 같은 pid를 계속 본다.
- SQL Server(-Driver sqlserver): WAITFOR DELAY '00:01:00'을 실행하고 PowerShell에 든 SqlClient로 본다. 실행 중인 요청이
  있으면 active, 없으면 idle이다. 트리 연결은 앱 이름이 달라('DA-DB tree') 보지 않는다. 컨테이너 안의 sqlcmd는 출력을 수십 KB씩
  모았다가 내보내 쓸 수 없다.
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

.PARAMETER Driver
드라이버 id. postgres(기본)나 sqlserver.

.PARAMETER Container
psql을 돌릴 컨테이너. postgres에만 필요하다.

.EXAMPLE
cargo build --release -p dadb-app
pwsh scripts/check_cancel.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
pwsh scripts/check_cancel.ps1 -Connect postgres@localhost:55433/postgres -Password <테스트 비밀번호> -Container dadb-measure-tls -Tls require
pwsh scripts/check_cancel.ps1 -Driver sqlserver -Connect sa@localhost:51433/master -Password <테스트 비밀번호>
#>
param(
  [string]$Exe = 'target/release/dadb-app.exe',
  [ValidateRange(1, 100)] [int]$Runs = 5,
  [Parameter(Mandatory)] [ValidatePattern('^[^@]+@[^:/]+:\d+/.+$')] [string]$Connect,
  [string]$Password = '',
  [string]$Container = '',
  [ValidateSet('postgres', 'sqlserver')] [string]$Driver = 'postgres',
  [ValidateRange(10, 600)] [int]$TimeoutSeconds = 90,
  # 측정 모드 연결의 TLS 모드(DADB_PROBE_TLS).
  [ValidateSet('disable', 'prefer', 'require', 'verify-full')] [string]$Tls = 'disable',
  # 회마다의 값을 쓸 파일(JSON). compare_perf.ps1이 읽는다.
  [string]$Summary = ''
)
$ErrorActionPreference = 'Stop'
$LimitMs = 1000

if ($Driver -eq 'postgres' -and -not $Container) { throw '-Container가 필요하다(psql을 돌릴 컨테이너)' }
$repoRoot = Split-Path $PSScriptRoot -Parent
$exePath = if ($PSBoundParameters.ContainsKey('Exe')) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Exe) } else { Join-Path $repoRoot $Exe }
if (-not (Test-Path $exePath)) { throw "실행 파일이 없다: $exePath (먼저 cargo build --release -p dadb-app)" }
$null = $Connect -match '^(?<user>[^@]+)@(?<host>[^:/]+):(?<port>\d+)/(?<db>.+)$'
$user = $Matches.user
$db = $Matches.db
$server = "$($Matches.host),$($Matches.port)"

# 서버가 준 줄마다 받은 순간의 시각(Unix 밀리초)을 붙인다. PowerShell 이벤트는 늦게 돌아 따로 읽는 스레드를 둔다.
Add-Type -TypeDefinition @'
using System;
using System.Collections.Concurrent;
using System.Data.Common;
using System.IO;
using System.Threading;
public static class StampedLines {
    static ConcurrentQueue<Tuple<long, string>> Collect(Action<Action<string>> read) {
        var queue = new ConcurrentQueue<Tuple<long, string>>();
        var thread = new Thread(() => read(line => queue.Enqueue(Tuple.Create(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds(), line))));
        thread.IsBackground = true;
        thread.Start();
        return queue;
    }
    public static ConcurrentQueue<Tuple<long, string>> Start(StreamReader reader) {
        return Collect(add => {
            string line;
            while ((line = reader.ReadLine()) != null) add(line);
        });
    }
    // 연결을 닫으면 끝난다.
    public static ConcurrentQueue<Tuple<long, string>> Poll(DbCommand command, int intervalMs) {
        return Collect(add => {
            try {
                while (true) {
                    var line = command.ExecuteScalar() as string;
                    if (line != null) add(line);
                    Thread.Sleep(intervalMs);
                }
            }
            catch (InvalidOperationException) { }
            catch (DbException) { }
        });
    }
}
'@

# 취소할 문장과, 앱 연결의 '번호|상태' 줄을 20ms마다 주는 문장.
$probe = switch ($Driver) {
  'postgres' {
    @{
      Sql = 'SELECT pg_sleep(60)'
      Watch = "SELECT pid, coalesce(state, '') FROM pg_stat_activity WHERE application_name = 'DA-DB' AND query LIKE '%pg_sleep%' \watch i=0.02 c=3000"
    }
  }
  'sqlserver' {
    @{
      Sql = "WAITFOR DELAY '00:01:00'"
      Watch = @'
SELECT CONCAT(s.session_id, '|', IIF(r.session_id IS NULL, 'idle', 'active'))
FROM sys.dm_exec_sessions AS s LEFT JOIN sys.dm_exec_requests AS r ON r.session_id = s.session_id
WHERE s.program_name = 'DA-DB'
'@
    }
  }
}

# 줄이 쌓이는 Queue와, 그만 보게 하는 Stop을 준다.
function Start-Watcher {
  if ($Driver -eq 'sqlserver') {
    $settings = [Data.SqlClient.SqlConnectionStringBuilder]::new()
    # SqlClient는 localhost를 IPv6로 먼저 시도하고, 127.0.0.1에만 연 컨테이너에는 붙지 못한다.
    $settings['Data Source'] = $server -replace '^localhost,', '127.0.0.1,'
    $settings['Initial Catalog'] = $db
    $settings['User ID'] = $user
    $settings['Password'] = $Password
    $settings['Application Name'] = 'DA-DB check_cancel'
    $settings['TrustServerCertificate'] = $true
    $connection = [Data.SqlClient.SqlConnection]::new($settings.ConnectionString)
    $connection.Open()
    $command = $connection.CreateCommand()
    $command.CommandText = $probe.Watch
    return [pscustomobject]@{ Queue = [StampedLines]::Poll($command, 20); Stop = { $connection.Dispose() }.GetNewClosure() }
  }
  $psi = [Diagnostics.ProcessStartInfo]::new('docker')
  foreach ($arg in 'exec', '-i', $Container, 'psql', '-U', $user, '-d', $db, '-At', '-q') { $psi.ArgumentList.Add($arg) }
  $psi.UseShellExecute = $false
  $psi.RedirectStandardInput = $true
  $psi.RedirectStandardOutput = $true
  $proc = [Diagnostics.Process]::Start($psi)
  $queue = [StampedLines]::Start($proc.StandardOutput)
  $proc.StandardInput.WriteLine($probe.Watch)
  $proc.StandardInput.Flush()
  [pscustomobject]@{ Queue = $queue; Stop = { if (-not $proc.HasExited) { $proc.Kill() } }.GetNewClosure() }
}

function Measure-Once([int]$index) {
  $resultFile = Join-Path ([IO.Path]::GetTempPath()) "dadb_cancel_$([guid]::NewGuid()).txt"
  $watcher = Start-Watcher
  $psi = [Diagnostics.ProcessStartInfo]::new($exePath)
  $psi.UseShellExecute = $false
  foreach ($name in 'DADB_STARTUP_PROBE', 'DADB_SCROLL_PROBE') { $psi.Environment.Remove($name) | Out-Null }
  $psi.Environment['DADB_CANCEL_PROBE'] = $resultFile
  $psi.Environment['DADB_CANCEL_PROBE_SQL'] = $probe.Sql
  $psi.Environment['DADB_PROBE_DRIVER'] = $Driver
  $psi.Environment['DADB_PROBE_CONNECT'] = $Connect
  $psi.Environment['DADB_PROBE_PASSWORD'] = $Password
  $psi.Environment['DADB_PROBE_TLS'] = $Tls
  # 사용자의 연결 목록 대신 예시 연결 파일(연결 10개)이 든 임시 폴더를 쓴다.
  $configDir = Join-Path ([IO.Path]::GetTempPath()) "dadb_config_$([guid]::NewGuid())"
  New-Item -ItemType Directory $configDir | Out-Null
  Copy-Item (Join-Path $PSScriptRoot 'fixtures/measure_connections.toml') (Join-Path $configDir 'connections.toml')
  $psi.Environment['DADB_CONFIG_DIR'] = $configDir
  # Windows 표시 언어가 다른 PC에서도 같은 화면을 잰다(#152).
  $psi.Environment['DADB_PROBE_LANGUAGE'] = 'ko'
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
    & $watcher.Stop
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
$verdict = if ($pass) { '통과' } else { '실패' }
"판정(다음 프레임에 취소 상태, 서버 1초 안, 연결 유지): $verdict"
if ($Summary) {
  # 한 프레임(자식 세션은 약 31 ms)과 확인 간격(20 ms) 안에서 흔들리는 값이라 비율로 견주지 않는다. 목표로만 판정한다.
  $series = @(
    @{ name = '취소 뒤 다음 프레임'; unit = 'ms'; judge = $false; values = @($results.FrameMs) }
    @{ name = '취소 뒤 서버 멈춤'; unit = 'ms'; judge = $false; values = @($server) }
  )
  @{ verdict = $verdict; runs = $Runs; valid = @($results).Count; series = $series } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $Summary -Encoding utf8NoBOM
}
