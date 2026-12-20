#Requires -Version 7.0
<#
.SYNOPSIS
자식 세션 안에서 도는 도우미(mydocs/manual/child_session.md). 직접 실행하지 않는다.

.DESCRIPTION
child_session.ps1 -Setup이 이 파일을 %LOCALAPPDATA%\DA-DB\child-session\에 복사하고, 작업 스케줄러의 로그온 트리거로
띄운다. 로그온 트리거는 사용자가 평소에 로그인할 때도 실행되므로, 원래 세션에서 뜨면 아무것도 하지 않고 끝난다.
원래 세션에서 하트비트를 쓰면 보내기(run_in_child.ps1)가 작업을 사용자의 화면에서 돌리게 되기 때문이다.

자식 세션인지는 다음 셋으로 가린다.
- 원격 세션이다(GetSystemMetrics(SM_REMOTESESSION) = 1). 원래 세션은 0이다(#43 1단계).
- 콘솔 세션(WTSGetActiveConsoleSessionId)이 아니다.
- 연결기가 쓴 child.json의 sessionId가 자기 세션이고, 그 연결기 프로세스가 살아 있으며 다른 세션에서 돈다.
  연결기는 로그인을 확인한 뒤 child.json을 쓰므로 최대 60초 기다린다.

도는 동안 2초마다 queue\agent.alive에 세션, pid, 자기 파일의 SHA-256, 시각, 실행 중인 작업 id, 화면이 그려지는지(display)를
쓴다.

작업(run_in_child.ps1이 넣는다)
- queue\<id>.job: { "script": "<.ps1 절대 경로>", "argsBase64": [...], "cwd": "<폴더>", "timeoutSeconds": 10~7200,
  "senderPid": <보낸 pid>, "senderStartTicks": <보낸 프로세스 시작 시각> }
  이름이 가장 앞선 것부터 하나씩 .running으로 이름을 바꿔 가져오고, 읽은 즉시 지운다(인자에 테스트 비밀번호가 들어갈 수 있다).
- 보낸 쪽(run_in_child.ps1)이 이미 없으면 실행하지 않고 버린다. 실행 중에 사라지면 작업을 끝낸다.
- cwd에서 pwsh -NoProfile -NonInteractive -File <script> <args...>로 실행한다. 표준 입력은 닫는다. 표준 출력과 표준 에러는
  줄마다 바로 queue\<id>.log에 쓴다(UTF-8).
- 끝나면 queue\<id>.exit에 종료 코드를 쓴다. 124 제한 시간 초과, 125 작업 파일 오류, 130 취소(queue\<id>.cancel), 1 도우미 오류.
- 작업이 어떻게 끝나든 그 작업이 띄운 프로세스는 함께 끝난다(Job Object). 스크립트가 띄우고 잊은 앱이 자식 세션에 남으면
  다음 측정에 섞인다.
- 인자는 출력하거나 기록하지 않는다.
#>
$ErrorActionPreference = 'Stop'
# 저장소의 원본을 직접 실행해도 작업 트리에 기록을 남기지 않게 위치를 고정한다.
$Root = Join-Path $env:LOCALAPPDATA 'DA-DB\child-session'
$QueueDir = Join-Path $Root 'queue'
$ChildFile = Join-Path $Root 'child.json'
$Heartbeat = Join-Path $QueueDir 'agent.alive'
$AgentLog = Join-Path $Root 'agent.log'

Add-Type -Name AgentNative -Namespace Dadb -MemberDefinition @'
[DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
[DllImport("kernel32.dll")] public static extern uint WTSGetActiveConsoleSessionId();
[DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hwnd);
[DllImport("user32.dll")] static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
[DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleDC(IntPtr dc);
[DllImport("gdi32.dll")] static extern IntPtr CreateCompatibleBitmap(IntPtr dc, int width, int height);
[DllImport("gdi32.dll")] static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
[DllImport("gdi32.dll")] static extern bool BitBlt(IntPtr dest, int x, int y, int w, int h, IntPtr src, int sx, int sy, uint rop);
[DllImport("gdi32.dll")] static extern bool DeleteDC(IntPtr dc);
[DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr obj);
// 화면에서 한 점을 복사해 본다. 연결 창이 화면을 받지 않으면(잠금, 숨김 등) 실패한다. CopyFromScreen이 "핸들이 잘못되었습니다"로
// 실패하는 상태와 같다(#43 1단계).
public static bool DisplayOk() {
    IntPtr screen = GetDC(IntPtr.Zero);
    if (screen == IntPtr.Zero) return false;
    IntPtr mem = CreateCompatibleDC(screen);
    IntPtr bmp = CreateCompatibleBitmap(screen, 1, 1);
    IntPtr old = SelectObject(mem, bmp);
    bool ok = BitBlt(mem, 0, 0, 1, 1, screen, 0, 0, 0x00CC0020);
    SelectObject(mem, old); DeleteObject(bmp); DeleteDC(mem); ReleaseDC(IntPtr.Zero, screen);
    return ok;
}
'@

# 작업 하나를 실행한다. 출력은 줄마다 로그 파일에 바로 쓴다. 기다리는 동안 하트비트를 써야 하므로 끝나기를 막고 기다리지 않는다.
# 작업의 프로세스들은 Job Object 하나에 든다. 프로세스 트리를 훑어 끝내면 부모가 먼저 끝난 자손을 놓친다.
Add-Type -TypeDefinition @'
using System;
using System.Diagnostics;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
public sealed class DadbJob : IDisposable {
    [StructLayout(LayoutKind.Sequential)] struct BasicLimits {
        public long PerProcessUserTimeLimit, PerJobUserTimeLimit; public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize, MaximumWorkingSetSize; public uint ActiveProcessLimit;
        public UIntPtr Affinity; public uint PriorityClass, SchedulingClass;
    }
    [StructLayout(LayoutKind.Sequential)] struct ExtendedLimits {
        public BasicLimits Basic; public ulong Io0, Io1, Io2, Io3, Io4, Io5;
        public UIntPtr ProcessMemoryLimit, JobMemoryLimit, PeakProcessMemoryUsed, PeakJobMemoryUsed;
    }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr CreateJobObjectW(IntPtr security, string name);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetInformationJobObject(IntPtr job, int infoClass, ref ExtendedLimits info, int length);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError = true)] static extern bool TerminateJobObject(IntPtr job, uint exitCode);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    // 마지막 핸들이 닫히면(도우미가 죽어도) 안의 프로세스를 끝내는 Job Object(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE).
    static IntPtr NewJob() {
        IntPtr job = CreateJobObjectW(IntPtr.Zero, null);
        if (job == IntPtr.Zero) throw new Win32Exception();
        var limits = new ExtendedLimits();
        limits.Basic.LimitFlags = 0x2000;
        if (!SetInformationJobObject(job, 9, ref limits, Marshal.SizeOf(limits))) {
            var error = new Win32Exception(); CloseHandle(job); throw error;
        }
        return job;
    }
    readonly IntPtr job = NewJob();
    readonly Process process;
    readonly StreamWriter log;
    readonly object gate = new object();
    public DadbJob(string pwsh, string script, string[] args, string cwd, string logPath) {
        log = new StreamWriter(new FileStream(logPath, FileMode.Append, FileAccess.Write, FileShare.ReadWrite | FileShare.Delete), new UTF8Encoding(false));
        log.AutoFlush = true;
        var psi = new ProcessStartInfo(pwsh) {
            UseShellExecute = false, WorkingDirectory = cwd,
            RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8, StandardErrorEncoding = Encoding.UTF8,
        };
        psi.ArgumentList.Add("-NoProfile");
        // 아무도 답할 수 없으므로 입력을 묻지 않게 한다(빠진 필수 인자, Read-Host 등은 바로 실패한다).
        psi.ArgumentList.Add("-NonInteractive");
        psi.ArgumentList.Add("-File");
        psi.ArgumentList.Add(script);
        foreach (var a in args) psi.ArgumentList.Add(a);
        process = new Process { StartInfo = psi };
        process.OutputDataReceived += (s, e) => { if (e.Data != null) WriteLine(e.Data); };
        process.ErrorDataReceived += (s, e) => { if (e.Data != null) WriteLine(e.Data); };
        process.Start();
        // pwsh가 뜨는 동안(수백 ms) 넣으므로 스크립트가 띄우는 프로세스는 모두 이 Job Object 안에서 태어난다.
        if (!AssignProcessToJobObject(job, process.Handle)) {
            var error = new Win32Exception(); process.Kill(); throw error;
        }
        process.StandardInput.Close();
        process.BeginOutputReadLine();
        process.BeginErrorReadLine();
    }
    bool closed;
    public void WriteLine(string line) { lock (gate) { if (!closed) log.WriteLine(line); } }
    public bool HasExited { get { return process.HasExited; } }
    // 남은 프로세스를 모두 끝내고 남은 출력을 받는다. 출력 파이프를 잡은 프로세스가 없으니 바로 끝난다. 10초는 만약을 위한 것이다.
    public void KillAll() {
        TerminateJobObject(job, 1);
        System.Threading.Tasks.Task.Run(() => process.WaitForExit()).Wait(10000);
    }
    // 스크립트가 끝난 뒤에 부른다.
    public int Finish() { KillAll(); return process.ExitCode; }
    public void Dispose() { lock (gate) { closed = true; log.Dispose(); } process.Dispose(); CloseHandle(job); }
}
'@

# 기록이 실패해도(파일 잠김 등) 도우미는 계속 돈다.
function Write-AgentLog([string]$text) {
  try { "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss.fff') [$PID] $text" | Add-Content $AgentLog -Encoding utf8 } catch { }
}
if ((Test-Path $AgentLog) -and (Get-Item $AgentLog).Length -gt 1MB) { Remove-Item $AgentLog -ErrorAction SilentlyContinue }

function Read-Json([string]$path) {
  if (-not (Test-Path $path)) { return $null }
  try { Get-Content $path -Raw -Encoding utf8 | ConvertFrom-Json } catch { $null }
}

# 이 세션이 연결기가 연 자식 세션인가
function Test-ChildSession([int]$me) {
  $child = Read-Json $ChildFile
  if (-not $child -or $child.sessionId -ne $me) { return $false }
  $connector = Get-Process -Id $child.connectorPid -ErrorAction SilentlyContinue
  return [bool]($connector -and $connector.SessionId -ne $me)
}

$me = (Get-Process -Id $PID).SessionId
$remote = [Dadb.AgentNative]::GetSystemMetrics(0x1000)
$console = [Dadb.AgentNative]::WTSGetActiveConsoleSessionId()
if ($remote -eq 0 -or $me -eq $console) {
  Write-AgentLog "원래 세션(세션 $me, 원격 $remote, 콘솔 $console)이라 끝낸다"
  exit 0
}
$deadline = (Get-Date).AddSeconds(60)
while (-not (Test-ChildSession $me)) {
  if ((Get-Date) -gt $deadline) { Write-AgentLog "세션 $me 은(는) 연결기가 연 자식 세션이 아니라 끝낸다"; exit 0 }
  Start-Sleep -Seconds 1
}
$created = $false
$mutex = [Threading.Mutex]::new($true, 'Local\DA-DB-screen-agent', [ref]$created)
if (-not $created) { Write-AgentLog '이미 도는 도우미가 있어 끝낸다'; exit 0 }

New-Item -ItemType Directory -Force $QueueDir | Out-Null
$sha = (Get-FileHash $PSCommandPath -Algorithm SHA256).Hash
Write-AgentLog "시작: 세션 $me, 해시 $sha"

function Write-Heartbeat($job) {
  $tmp = "$Heartbeat.tmp"
  [ordered]@{
    sessionId = $me; pid = $PID; agentSha256 = $sha; time = (Get-Date).ToUniversalTime().ToString('o'); job = $job
    display = [Dadb.AgentNative]::DisplayOk()
  } |
    ConvertTo-Json -Compress | Set-Content $tmp -Encoding utf8
  Move-Item $tmp $Heartbeat -Force
}

# 이름을 바꾼 뒤 쓴다. 읽는 쪽이 반쯤 쓴 파일을 보지 않게 한다.
function Set-ExitCode([string]$id, [int]$code) {
  Set-Content (Join-Path $QueueDir "$id.exit.tmp") $code -Encoding utf8
  Move-Item (Join-Path $QueueDir "$id.exit.tmp") (Join-Path $QueueDir "$id.exit") -Force
}

# 작업 파일을 읽고 확인한다. 틀리면 이유를 돌려준다.
function Read-Job([string]$path) {
  try { $job = Get-Content $path -Raw -Encoding utf8 | ConvertFrom-Json }
  catch { return @{ error = '작업 파일을 읽지 못했다' } }
  finally { Remove-Item $path -Force -ErrorAction SilentlyContinue }
  if (-not $job.script -or -not $job.script.EndsWith('.ps1', [StringComparison]::OrdinalIgnoreCase)) { return @{ error = ".ps1 파일만 실행한다: $($job.script)" } }
  if (-not (Test-Path -LiteralPath $job.script -PathType Leaf)) { return @{ error = "스크립트가 없다: $($job.script)" } }
  if (-not $job.cwd -or -not (Test-Path -LiteralPath $job.cwd -PathType Container)) { return @{ error = "실행할 폴더가 없다: $($job.cwd)" } }
  $timeout = [int]$job.timeoutSeconds
  if ($timeout -lt 10 -or $timeout -gt 7200) { return @{ error = "제한 시간은 10~7200초다: $timeout" } }
  # 인자는 base64(UTF-8)로 온다. JSON을 그대로 거치면 ConvertFrom-Json이 날짜처럼 생긴 문자열을 DateTime으로 바꾼다.
  try { $argv = [string[]]@($job.argsBase64 | ForEach-Object { [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($_)) }) }
  catch { return @{ error = '인자를 읽지 못했다' } }
  @{ script = [string]$job.script; args = $argv; cwd = [string]$job.cwd; timeout = $timeout
    senderPid = [int]$job.senderPid; senderStartTicks = [long]$job.senderStartTicks }
}

# 작업을 보낸 run_in_child.ps1이 아직 기다리는가. pid가 다시 쓰였을 때를 가리려고 시작 시각까지 비교한다.
function Test-Sender($job) {
  $sender = Get-Process -Id $job.senderPid -ErrorAction SilentlyContinue
  if (-not $sender) { return $false }
  try { return $sender.StartTime.ToUniversalTime().Ticks -eq $job.senderStartTicks } catch { return $false }
}

# 작업을 실행하고 종료 코드를 돌려준다. 보낸 쪽이 중간에 사라지면(터미널 닫힘, 강제 종료) 작업을 끝내고 $null을 돌려준다.
function Invoke-Job([string]$id, $job) {
  $logPath = Join-Path $QueueDir "$id.log"
  $cancelPath = Join-Path $QueueDir "$id.cancel"
  $name = Split-Path $job.script -Leaf
  Write-AgentLog "작업 $id 시작: $name"
  try {
    $run = [DadbJob]::new((Get-Process -Id $PID).Path, $job.script, $job.args, $job.cwd, $logPath)
  }
  catch {
    Add-Content $logPath "작업을 시작하지 못했다: $($_.Exception.Message)" -Encoding utf8
    return 125
  }
  $deadline = (Get-Date).AddSeconds($job.timeout)
  $nextBeat = Get-Date
  $code = $null
  $senderGone = $false
  try {
    while (-not $run.HasExited) {
      if (Test-Path $cancelPath) {
        $run.KillAll(); $run.WriteLine('[도우미] 취소했다'); $code = 130; break
      }
      if ((Get-Date) -gt $deadline) {
        $run.KillAll(); $run.WriteLine("[도우미] 제한 시간 $($job.timeout)초를 넘겨 끝냈다"); $code = 124; break
      }
      if ((Get-Date) -ge $nextBeat) {
        try { Write-Heartbeat $id } catch { Write-AgentLog "하트비트 오류: $($_.Exception.Message)" }
        if (-not (Test-Sender $job)) { $run.KillAll(); $senderGone = $true; break }
        $nextBeat = (Get-Date).AddSeconds(2)
      }
      Start-Sleep -Milliseconds 200
    }
    if (-not $senderGone -and $null -eq $code) { $code = $run.Finish() }
  }
  finally { $run.Dispose() }
  Remove-Item $cancelPath -ErrorAction SilentlyContinue
  if ($senderGone) {
    Remove-Item $logPath -ErrorAction SilentlyContinue
    Write-AgentLog "작업 $id 끝: 보낸 쪽이 사라져 끝냈다"
    return $null
  }
  Write-AgentLog "작업 $id 끝: 종료 코드 $code"
  $code
}

# 자식 pwsh는 이 콘솔을 함께 쓴다. 출력 코드 페이지를 UTF-8로 두어 한글이 깨지지 않게 한다(#43 1단계).
[Console]::OutputEncoding = [Text.Encoding]::UTF8
# 앞서 돌던 도우미가 남긴 것: 끝나지 못한 작업은 버리고, 하루 넘은 결과는 지운다.
Get-ChildItem $QueueDir -Filter '*.running' -ErrorAction SilentlyContinue | Remove-Item -Force -ErrorAction SilentlyContinue
Get-ChildItem $QueueDir -ErrorAction SilentlyContinue | Where-Object { $_.Extension -in '.log', '.exit', '.cancel' -and $_.LastWriteTime -lt (Get-Date).AddDays(-1) } |
  Remove-Item -Force -ErrorAction SilentlyContinue

$nextBeat = Get-Date
while ($true) {
  try {
    if ((Get-Date) -ge $nextBeat) { Write-Heartbeat $null; $nextBeat = (Get-Date).AddSeconds(2) }
    $next = Get-ChildItem $QueueDir -Filter '*.job' | Sort-Object Name | Select-Object -First 1
    if ($next) {
      $id = $next.BaseName
      $running = Join-Path $QueueDir "$id.running"
      $taken = $true
      try { Move-Item $next.FullName $running -ErrorAction Stop } catch { $taken = $false }
      if ($taken) {
        # 가져간 작업은 어떤 경우에도 .exit를 남긴다. 남기지 않으면 보낸 쪽이 끝없이 기다린다.
        try {
          $job = Read-Job $running
          if ($job.error) {
            Add-Content (Join-Path $QueueDir "$id.log") $job.error -Encoding utf8
            Set-ExitCode $id 125
            Write-AgentLog "작업 $id 오류: $($job.error)"
          }
          elseif (-not (Test-Sender $job)) {
            # 보낸 쪽이 기다리지 않는 작업(터미널을 닫았거나 강제로 끝냄)은 실행하지 않는다. 지켜보는 사람이 없다.
            Write-AgentLog "작업 $id 버림: 보낸 쪽이 없다"
          }
          else {
            $code = Invoke-Job $id $job
            if ($null -ne $code) { Set-ExitCode $id $code }
          }
        }
        catch {
          Write-AgentLog "작업 $id 오류: $($_.Exception.Message)"
          try {
            Add-Content (Join-Path $QueueDir "$id.log") "[도우미] 작업을 처리하다 오류가 났다: $($_.Exception.Message)" -Encoding utf8
            Set-ExitCode $id 1
          }
          catch { Write-AgentLog "작업 $id 결과를 쓰지 못했다: $($_.Exception.Message)" }
        }
        $nextBeat = Get-Date
      }
    }
  }
  catch { Write-AgentLog "오류: $($_.Exception.Message)" }
  Start-Sleep -Milliseconds 500
}
