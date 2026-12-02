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

도는 동안 2초마다 queue\agent.alive에 세션, pid, 자기 파일의 SHA-256, 시각, 화면이 그려지는지(display)를 쓴다.
#>
$ErrorActionPreference = 'Stop'
$Root = $PSScriptRoot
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

function Write-AgentLog([string]$text) { "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss.fff') [$PID] $text" | Add-Content $AgentLog -Encoding utf8 }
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

while ($true) {
  try { Write-Heartbeat $null }
  catch { Write-AgentLog "하트비트 오류: $($_.Exception.Message)" }
  Start-Sleep -Seconds 2
}
