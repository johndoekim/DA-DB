#Requires -Version 7.0
<#
.SYNOPSIS
UI 자동 확인을 돌릴 자식 세션(child session)을 설치하고 연결한다(mydocs/manual/child_session.md).

.DESCRIPTION
자식 세션은 지금 로그인한 사용자로 하나 더 여는 루프백 원격 데스크톱 세션이다. 원래 세션을 끊지 않고 키보드, 마우스,
포커스, 화면을 따로 쓴다. 확인 스크립트는 자식 세션 안의 도우미(screen_agent.ps1)가 실행하고, 보내기(run_in_child.ps1)가
작업을 넣는다.

  -Setup    (관리자, 처음 한 번) 자식 세션을 켜고, 연결 창을 최소화해도 자식 세션 화면이 계속 그려지게 하고
            (HKCU\Software\Microsoft\Terminal Server Client의 RemoteDesktop_SuppressWhenMinimized = 2), 도우미를
            사용자 폴더(%LOCALAPPDATA%\DA-DB\child-session)에 복사해 작업 스케줄러(\DA-DB\screen-agent, 로그온 트리거)에
            등록한다. 바꾸기 전 값은 setup.json에 적는다. 다시 돌리면 도우미 복사본과 작업만 새로 덮는다. 설치되어 있는데
            기록이 없으면 바꾸기 전 값을 알 수 없어 Windows 기본값이었다고 적는다.
  -Remove   (관리자) -Setup이 바꾼 것을 되돌린다. 기록이 없으면 Windows 기본값으로 되돌린다. 자식 세션이 있으면 로그아웃한다.
  인자 없음  연결기를 따로 띄우고 바로 끝난다. 연결 창 안의 Windows 로그인 화면에서 로그인하면 창이 최소화되고 알림 영역
            아이콘이 남는다. 이미 연결되어 있으면 그대로 둔다.
  -Action   떠 있는 연결기에 알림 영역 메뉴와 같은 동작을 시킨다.
            Show(보기), Hide(숨기기), Restart(다시 시작: 로그아웃 뒤 새로 로그인), Logoff(자식 세션 로그아웃),
            Disconnect(끝내기: 연결만 끊는다). 연결기가 없어도 Logoff는 끊긴 자식 세션을 로그아웃한다.

끝내기는 연결만 끊는다. 자식 세션과 도우미는 남고, 다시 연결하면 그 세션에 붙는다. 자식 세션은 사용자의 시작 프로그램까지
한 번 더 띄워 메모리를 약 1.5GB 더 쓴다(#43 1단계). 돌려받으려면 Logoff를 쓴다.
연결 창은 숨길 때 최소화한다. 레지스트리 값 없이 최소화하거나, 창을 감추거나, 다른 창에 가려지면 원격 데스크톱이 자식 세션
화면을 그리지 않는다. 화면 밖으로 옮기는 것은 한 번 멈춘 일이 있어 쓰지 않는다(#43 1단계).
연결기는 상태(connecting, loginExpired, waitAgent, ready, restarting, disconnected)를 connector.state에 쓴다. run_in_child.ps1이 읽는다.
Windows는 로그인하지 않은 로그인 화면을 약 37초 뒤 닫는다. 그러면 연결 창에 안내를 보이고, 누르면 다시 연결한다(loginExpired, #45).
연결 창은 주 모니터 가운데에 뜬다. 처음 로그인은 연결 창 안의 Windows 로그인 화면에서 하고, 다시 붙을 때는 Windows가 자격 증명
창("Windows 보안")을 띄울 때가 있다. 그 창에 입력할 때까지 연결이 기다리고, 그동안 끝내기도 기다린다(#43 2단계).
비밀번호는 받거나 저장하지 않는다. 외부에서 들어오는 원격 데스크톱(fDenyTSConnections)은 건드리지 않는다.

.EXAMPLE
pwsh scripts/child_session.ps1 -Setup      # 관리자 PowerShell에서 한 번
pwsh scripts/child_session.ps1             # 연결하고 로그인한다
pwsh scripts/child_session.ps1 -Action Logoff
#>
[CmdletBinding(DefaultParameterSetName = 'Connect')]
param(
  [Parameter(ParameterSetName = 'Setup', Mandatory)] [switch]$Setup,
  [Parameter(ParameterSetName = 'Remove', Mandatory)] [switch]$Remove,
  [Parameter(ParameterSetName = 'Action', Mandatory)] [ValidateSet('Show', 'Hide', 'Restart', 'Logoff', 'Disconnect')] [string]$Action,
  # 내부용: 연결기 창과 메시지 루프. 인자 없이 실행하면 이것을 따로 띄운다.
  [Parameter(ParameterSetName = 'Run', Mandatory)] [switch]$Run,
  [Parameter(ParameterSetName = 'Connect')] [Parameter(ParameterSetName = 'Run')] [ValidateRange(800, 3840)] [int]$Width = 1920,
  [Parameter(ParameterSetName = 'Connect')] [Parameter(ParameterSetName = 'Run')] [ValidateRange(600, 2160)] [int]$Height = 1080
)
$ErrorActionPreference = 'Stop'

$Root = Join-Path $env:LOCALAPPDATA 'DA-DB\child-session'
$QueueDir = Join-Path $Root 'queue'
$SetupFile = Join-Path $Root 'setup.json'
$ChildFile = Join-Path $Root 'child.json'
$CommandFile = Join-Path $Root 'connector.cmd'
$ConnectorLog = Join-Path $Root 'connector.log'
$StateFile = Join-Path $Root 'connector.state'
$AgentCopy = Join-Path $Root 'screen_agent.ps1'
$Heartbeat = Join-Path $QueueDir 'agent.alive'
$TsKey = 'HKLM:\SYSTEM\CurrentControlSet\Control\Terminal Server'
$ClientKey = 'HKCU:\Software\Microsoft\Terminal Server Client'
$TaskPath = '\DA-DB\'
$TaskName = 'screen-agent'
$MutexName = 'Local\DA-DB-child-session'

if (-not ('DadbChildWts' -as [type])) {
  Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class DadbChildWts {
    [DllImport("wtsapi32.dll", SetLastError = true)] static extern bool WTSIsChildSessionsEnabled(out bool enabled);
    [DllImport("wtsapi32.dll", SetLastError = true)] static extern bool WTSEnableChildSessions(bool enable);
    [DllImport("wtsapi32.dll", SetLastError = true)] static extern bool WTSGetChildSessionId(out uint sessionId);
    [DllImport("wtsapi32.dll", SetLastError = true)] static extern bool WTSQuerySessionInformationW(IntPtr server, int sessionId, int infoClass, out IntPtr buffer, out int bytes);
    [DllImport("wtsapi32.dll")] static extern void WTSFreeMemory(IntPtr memory);
    [DllImport("wtsapi32.dll", SetLastError = true)] static extern bool WTSLogoffSession(IntPtr server, int sessionId, bool wait);
    public static bool Enabled() { bool e; if (!WTSIsChildSessionsEnabled(out e)) throw new Win32Exception(); return e; }
    public static void Enable(bool enable) { if (!WTSEnableChildSessions(enable)) throw new Win32Exception(); }
    // 자식 세션이 없으면 -1
    public static int ChildId() { uint id; return WTSGetChildSessionId(out id) && id != 0 ? (int)id : -1; }
    // WTSConnectState: 0 Active, 4 Disconnected … 읽지 못하면 -1
    public static int State(int sessionId) {
        IntPtr buf; int bytes;
        if (!WTSQuerySessionInformationW(IntPtr.Zero, sessionId, 8, out buf, out bytes)) return -1;
        int state = Marshal.ReadInt32(buf); WTSFreeMemory(buf); return state;
    }
    public static string User(int sessionId) {
        IntPtr buf; int bytes;
        if (!WTSQuerySessionInformationW(IntPtr.Zero, sessionId, 5, out buf, out bytes)) return "";
        string name = Marshal.PtrToStringUni(buf); WTSFreeMemory(buf); return name ?? "";
    }
    // WTSINFOEXW(25): 앞의 네 정수가 단계, 세션 번호, 상태, 잠김(0 = 잠김, 1 = 풀림)이다. 안쪽 구조가 8바이트로 맞춰져 8부터 시작한다.
    // 읽지 못하면 잠기지 않은 것으로 본다.
    public static bool Locked(int sessionId) {
        IntPtr buf; int bytes;
        if (!WTSQuerySessionInformationW(IntPtr.Zero, sessionId, 25, out buf, out bytes)) return false;
        bool locked = bytes >= 20 && Marshal.ReadInt32(buf, 0) == 1 && Marshal.ReadInt32(buf, 16) == 0;
        WTSFreeMemory(buf); return locked;
    }
    public static void Logoff(int sessionId, bool wait) { if (!WTSLogoffSession(IntPtr.Zero, sessionId, wait)) throw new Win32Exception(); }
}
'@
}

# 자식 세션을 쓸 수 있는지. 다시 붙은 세션은 사용자가 있어도 잠겨 있을 수 있다. 그대로 쓰면 화면이 필요한 작업이 모두 실패한다(#45).
function Get-SignInState([int]$connected, [int]$childId, [int]$sessionState, [string]$user, [bool]$locked) {
  if ($connected -ne 1 -or $childId -le 0 -or $sessionState -ne 0 -or -not $user) { return 'waiting' }
  $locked ? 'locked' : 'signedIn'
}

function Assert-Admin {
  $principal = [Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
  if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    Write-Host '관리자 PowerShell에서 다시 실행한다'
    exit 1
  }
}

function Read-Json([string]$path) {
  if (-not (Test-Path $path)) { return $null }
  try { Get-Content $path -Raw -Encoding utf8 | ConvertFrom-Json } catch { $null }
}

function Write-Log([string]$text) { "$(Get-Date -Format 'yyyy-MM-dd HH:mm:ss.fff') $text" | Add-Content $ConnectorLog -Encoding utf8 }

# 하트비트가 몇 초 전에 쓰였는지. 읽지 못하면 무한대.
function Get-HeartbeatAge($beat) {
  if (-not $beat -or -not $beat.time) { return [double]::PositiveInfinity }
  # ConvertFrom-Json은 ISO 시각을 DateTime으로 바꿔 준다. 문자열로 남은 경우만 직접 읽는다.
  $time = if ($beat.time -is [datetime]) { $beat.time } else { [datetime]::Parse($beat.time, [Globalization.CultureInfo]::InvariantCulture, 'RoundtripKind') }
  ((Get-Date).ToUniversalTime() - $time.ToUniversalTime()).TotalSeconds
}

function Get-ConnectorProcess {
  Get-CimInstance Win32_Process -Filter "Name = 'pwsh.exe'" | Where-Object { $_.CommandLine -match 'child_session\.ps1"?\s.*-Run' }
}

function Test-ConnectorRunning {
  $mutex = $null
  if ([Threading.Mutex]::TryOpenExisting($MutexName, [ref]$mutex)) { $mutex.Dispose(); return $true }
  return $false
}

# 되돌릴 값의 기록(setup.json). $installed는 이 스크립트가 이미 설치한 흔적(작업 스케줄러)이 있는지다. 그때 지금 값은 우리가 바꾼
# 값이라, 그대로 적으면 -Remove가 아무것도 되돌리지 않는다. Windows 기본값이었다고 본다.
function New-SetupRecord([bool]$installed, [bool]$enabled, [bool]$denyExisted, $suppress) {
  [ordered]@{
    childSessionsWereEnabled    = $enabled -and -not $installed
    denyChildConnectionsExisted = $denyExisted -and -not $installed
    suppressWhenMinimizedBefore = if ($installed) { $null } else { $suppress }
  }
}

# -Remove가 되돌릴 일. 설치한 흔적($installed, 작업 스케줄러)은 있는데 기록이 없으면 Windows 기본값(자식 세션 끔, 두 레지스트리 값
# 없음)으로 되돌린다. 둘 다 없으면 설치하지 않은 것이라 $null이다. 그때의 값은 사용자가 정한 것이다.
function Get-RestorePlan($record, [bool]$installed) {
  if (-not $record -and -not $installed) { return $null }
  [ordered]@{
    disableChildSessions = -not ($record -and $record.childSessionsWereEnabled)
    removeDenyValue      = -not ($record -and $record.denyChildConnectionsExisted)
    suppress             = if ($record) { $record.suppressWhenMinimizedBefore } else { $null }
  }
}

# 자식 세션을 로그아웃한다. 로그인하지 않고 닫힌 세션은 번호만 남아 로그아웃이 실패한다. 그때는 까닭을 돌려준다.
function Stop-ChildSession([int]$childId) {
  try { [DadbChildWts]::Logoff($childId, $true) } catch { "자식 세션 $childId 을(를) 로그아웃하지 못했다: $($_.Exception.InnerException.Message ?? $_.Exception.Message)" }
}

function Invoke-Setup {
  Assert-Admin
  New-Item -ItemType Directory -Force $QueueDir | Out-Null
  if (-not (Test-Path $SetupFile)) {
    $ts = Get-ItemProperty $TsKey
    $client = Get-ItemProperty $ClientKey -ErrorAction SilentlyContinue
    $installed = [bool](Get-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName -ErrorAction SilentlyContinue)
    $before = New-SetupRecord $installed ([DadbChildWts]::Enabled()) ($null -ne $ts.PSObject.Properties['fDenyChildConnections']) $client.RemoteDesktop_SuppressWhenMinimized
    $before + [ordered]@{
      pwsh                        = (Get-Process -Id $PID).Path
      setupAt                     = (Get-Date).ToUniversalTime().ToString('o')
    } | ConvertTo-Json | Set-Content $SetupFile -Encoding utf8
  }
  [DadbChildWts]::Enable($true)
  if (-not (Test-Path $ClientKey)) { New-Item $ClientKey -Force | Out-Null }
  New-ItemProperty $ClientKey -Name RemoteDesktop_SuppressWhenMinimized -PropertyType DWord -Value 2 -Force | Out-Null
  Copy-Item (Join-Path $PSScriptRoot 'screen_agent.ps1') $AgentCopy -Force

  $user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
  $pwsh = (Get-Process -Id $PID).Path
  $taskAction = New-ScheduledTaskAction -Execute $pwsh -Argument "-NoProfile -WindowStyle Hidden -File `"$AgentCopy`""
  $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
  $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Limited
  $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances Parallel -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries
  Register-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName -Action $taskAction -Trigger $trigger -Principal $principal -Settings $settings -Force | Out-Null

  Write-Host "자식 세션: 켬"
  Write-Host "RemoteDesktop_SuppressWhenMinimized: 2"
  Write-Host "도우미: $AgentCopy"
  Write-Host "작업 스케줄러: $TaskPath$TaskName (로그온 트리거, $user)"
  Write-Host "다음: 일반 PowerShell에서 pwsh scripts/child_session.ps1"
}

function Invoke-Remove {
  Assert-Admin
  foreach ($connector in @(Get-ConnectorProcess)) {
    Stop-Process -Id $connector.ProcessId -Force -ErrorAction SilentlyContinue
    Write-Host "연결기 pid $($connector.ProcessId) 끝냄"
  }
  $childId = [DadbChildWts]::ChildId()
  if ($childId -gt 0) {
    $failure = Stop-ChildSession $childId
    Write-Host ($failure ? $failure : "자식 세션 $childId 로그아웃")
  }
  $installed = [bool](Get-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName -ErrorAction SilentlyContinue)
  if ($installed) {
    Unregister-ScheduledTask -TaskPath $TaskPath -TaskName $TaskName -Confirm:$false
    Write-Host "작업 스케줄러: $TaskPath$TaskName 지움"
  }
  # 비지 않은 폴더는 Windows가 지우지 않는다.
  try {
    $scheduler = New-Object -ComObject Schedule.Service
    $scheduler.Connect()
    $scheduler.GetFolder('\').DeleteFolder($TaskPath.Trim('\'), 0)
  }
  catch { }
  $setupRecord = Read-Json $SetupFile
  $plan = Get-RestorePlan $setupRecord $installed
  if ($plan) {
    if ($plan.disableChildSessions) { [DadbChildWts]::Enable($false); Write-Host '자식 세션: 끔' }
    if ($plan.removeDenyValue) { Remove-ItemProperty $TsKey -Name fDenyChildConnections -ErrorAction SilentlyContinue }
    if ($null -eq $plan.suppress) { Remove-ItemProperty $ClientKey -Name RemoteDesktop_SuppressWhenMinimized -ErrorAction SilentlyContinue }
    else { New-ItemProperty $ClientKey -Name RemoteDesktop_SuppressWhenMinimized -PropertyType DWord -Value ([int]$plan.suppress) -Force | Out-Null }
    Write-Host $(if ($setupRecord) { '레지스트리: 설치 전 값으로 되돌림' } else { '설치 기록(setup.json)이 없어 Windows 기본값으로 되돌렸다' })
  }
  else { Write-Host '설치되어 있지 않다. 자식 세션과 레지스트리 설정은 그대로 둔다' }
  if (Test-Path $Root) { Remove-Item $Root -Recurse -Force; Write-Host "도우미 폴더: $Root 지움" }
}

function Start-Connector {
  $client = Get-ItemProperty $ClientKey -ErrorAction SilentlyContinue
  if (-not (Test-Path $SetupFile) -or -not [DadbChildWts]::Enabled() -or -not $client -or $client.RemoteDesktop_SuppressWhenMinimized -ne 2) {
    Write-Host '먼저 관리자 PowerShell에서 pwsh scripts/child_session.ps1 -Setup을 실행한다'
    exit 1
  }
  if (Test-ConnectorRunning) { Write-Host '이미 연결되어 있다'; exit 0 }
  $pwsh = (Get-Process -Id $PID).Path
  Start-Process $pwsh -WindowStyle Hidden -ArgumentList @('-NoProfile', '-File', "`"$PSCommandPath`"", '-Run', '-Width', $Width, '-Height', $Height) | Out-Null
  Write-Host '자식 세션 연결 창이 주 모니터에 뜬다. 창 안의 로그인 화면이나 Windows 보안 창이 나오면 Windows 비밀번호로 로그인한다.'
  Write-Host '로그인하면 창이 최소화되고 알림 영역 아이콘이 남는다.'
  exit 0
}

function Send-Action([string]$name) {
  if (-not (Test-ConnectorRunning)) {
    # 끝내기로 연결만 끊은 뒤에도 메모리를 돌려받을 수 있게, 로그아웃은 연결기 없이도 한다.
    if ($name -eq 'Logoff') {
      $childId = [DadbChildWts]::ChildId()
      if ($childId -gt 0) {
        $failure = Stop-ChildSession $childId
        Write-Host ($failure ? $failure : "자식 세션 $childId 을(를) 로그아웃했다")
        exit ($failure ? 1 : 0)
      }
      Write-Host '자식 세션이 없다'
      exit 0
    }
    Write-Host '연결기가 떠 있지 않다'
    exit 1
  }
  Set-Content $CommandFile $name -Encoding utf8
  $deadline = (Get-Date).AddSeconds(5)
  while (Test-Path $CommandFile) {
    if ((Get-Date) -gt $deadline) {
      # 남겨 두면 다음에 뜨는 연결기가 이 명령을 읽는다.
      Remove-Item $CommandFile -ErrorAction SilentlyContinue
      Write-Host '연결기가 응답하지 않는다(자격 증명 창이 떠 있으면 먼저 입력하거나 취소한다)'
      exit 1
    }
    Start-Sleep -Milliseconds 200
  }
  Write-Host "$name 을(를) 보냈다"
}

function Start-ConnectorLoop {
  $created = $false
  $mutex = [Threading.Mutex]::new($true, $MutexName, [ref]$created)
  if (-not $created) { exit 0 }
  New-Item -ItemType Directory -Force $Root | Out-Null
  # 앞의 연결기가 치우지 못하고 끝났으면 옛 상태가 남는다. run_in_child.ps1이 지금 상태로 읽는다.
  Remove-Item $ChildFile, $StateFile -ErrorAction SilentlyContinue
  # 숨은 프로세스라 실패가 화면에 보이지 않는다. 기록에 남기고 끝낸다.
  try { Invoke-ConnectorLoop }
  catch { Write-Log "연결기 오류: $($_.Exception.Message)"; exit 1 }
  finally {
    Remove-Item $ChildFile, $StateFile -ErrorAction SilentlyContinue
    $mutex.ReleaseMutex()
  }
  Write-Log '연결기 종료'
}

function Invoke-ConnectorLoop {
  # 앞의 연결기에 보냈다가 처리되지 않은 명령은 버린다.
  Remove-Item $CommandFile -ErrorAction SilentlyContinue
  if ((Test-Path $ConnectorLog) -and (Get-Item $ConnectorLog).Length -gt 1MB) { Remove-Item $ConnectorLog }

  Add-Type -AssemblyName System.Windows.Forms, System.Drawing
  $refs = @('System.Windows.Forms', 'System.Windows.Forms.Primitives', 'System.ComponentModel.Primitives', 'System.Drawing.Primitives',
    'System.Runtime.InteropServices')
  if (-not ('DadbRdpHost' -as [type])) {
    Add-Type -ReferencedAssemblies $refs -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Windows.Forms;
[ComImport, Guid("302D8188-0052-4807-806A-362B628F9AC5"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IDadbRdpExtendedSettings {
    void PutProperty([MarshalAs(UnmanagedType.BStr)] string name, [In] ref object value);
    object GetProperty([MarshalAs(UnmanagedType.BStr)] string name);
}
public class DadbRdpHost : AxHost {
    public DadbRdpHost(string clsid) : base(clsid) { }
    public object Ocx { get { return GetOcx(); } }
    public static void SetExtended(object ocx, string name, object value) { ((IDadbRdpExtendedSettings)ocx).PutProperty(name, ref value); }
}
public static class DadbWindow {
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr hwnd, int cmd);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    // 항상 위를 켜거나 끈다. 위치, 크기, 활성 창은 바꾸지 않는다(SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE).
    public static void TopMost(IntPtr hwnd, bool on) { SetWindowPos(hwnd, new IntPtr(on ? -1 : -2), 0, 0, 0, 0, 0x0013); }
    // 최소화한 창은 Windows 기본 설정(MINIMIZEDMETRICS의 ARW_HIDE)에서 화면에 그려지지 않는다. 작업 표시줄 단추도 없으므로
    // 알림 영역 아이콘으로만 남는다. 활성 창은 바꾸지 않는다(SW_SHOWMINNOACTIVE).
    public static void Minimize(IntPtr hwnd) { TopMost(hwnd, false); ShowWindow(hwnd, 7); }
    // 백그라운드 프로세스의 SetForegroundWindow는 Windows가 막을 수 있어서, 항상 위를 잠깐 켰다 꺼서 맨 앞으로 올린다.
    public static void Restore(IntPtr hwnd) { ShowWindow(hwnd, 9); TopMost(hwnd, true); TopMost(hwnd, false); SetForegroundWindow(hwnd); }
}
'@
  }

  # 레지스트리에 있어도 만들 수 없는 버전이 있다(Windows 11 26100의 .13: CLASS_E_CLASSNOTAVAILABLE). 만들어지는 가장 높은 것을 쓴다.
  $clsid = $null
  $progIds = Get-ChildItem 'Registry::HKEY_CLASSES_ROOT' | Where-Object { $_.PSChildName -match '^MsTscAx\.MsTscAx\.(\d+)$' } |
    Sort-Object { [int]($_.PSChildName -replace '^.*\.', '') } -Descending
  foreach ($candidate in $progIds) {
    $id = (Get-ItemProperty "Registry::HKEY_CLASSES_ROOT\$($candidate.PSChildName)\CLSID").'(default)'
    try { [void][Runtime.InteropServices.Marshal]::ReleaseComObject([Activator]::CreateInstance([Type]::GetTypeFromCLSID([guid]$id))) }
    catch { continue }
    $clsid = $id.Trim('{', '}')
    Write-Log "시작 pid=$PID $($candidate.PSChildName) {$clsid} ${Width}x$Height"
    break
  }
  if (-not $clsid) { Write-Log '만들 수 있는 원격 데스크톱 ActiveX가 없다'; exit 1 }

  $form = [Windows.Forms.Form]::new()
  $form.Text = 'DA-DB 자식 세션'
  $form.ShowInTaskbar = $false
  $form.ClientSize = [Drawing.Size]::new([int]($Width / 2), [int]($Height / 2))
  # 주 모니터 가운데에 둔다. 다시 붙을 때 Windows가 묻는 자격 증명 창("Windows 보안")이 이 창 가운데에 뜨므로, 사용자가 보는 화면에
  # 나와야 한다(#43 2단계: 모니터가 여럿일 때 다른 모니터에 떠서 연결이 멈춘 채로 기다렸다).
  $work = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
  $form.StartPosition = 'Manual'
  $form.Location = [Drawing.Point]::new($work.X + [int](($work.Width - $form.Width) / 2), $work.Y + [int](($work.Height - $form.Height) / 2))
  $ax = [DadbRdpHost]::new($clsid)
  ([ComponentModel.ISupportInitialize]$ax).BeginInit()
  $ax.Dock = 'Fill'
  $form.Controls.Add($ax)
  # 로그인하지 않은 채 연결이 닫혔을 때만 원격 화면 위에 보인다. 누르면 다시 연결한다.
  $retry = [Windows.Forms.Button]::new()
  $retry.Dock = 'Fill'
  $retry.Visible = $false
  $retry.Font = [Drawing.Font]::new($form.Font.FontFamily, 14)
  $retry.Text = "로그인하지 않은 채 연결이 닫혔다.`n`n여기를 누르면 다시 연결한다.`n로그인 화면이 나오면 35초 안에 Windows 비밀번호로 로그인한다."
  $form.Controls.Add($retry)
  ([ComponentModel.ISupportInitialize]$ax).EndInit()
  $form.Show()
  $ocx = $ax.Ocx
  $ocx.Server = 'localhost'
  $ocx.DesktopWidth = $Width
  $ocx.DesktopHeight = $Height
  $ocx.ColorDepth = 32
  $adv = $ocx.AdvancedSettings9
  $adv.EnableCredSspSupport = $true
  $adv.SmartSizing = $true
  $adv.RedirectClipboard = $false
  $adv.AudioRedirectionMode = 2
  $ocx.SecuredSettings3.KeyboardHookMode = 0
  [DadbRdpHost]::SetExtended($ocx, 'ConnectToChildSession', $true)
  foreach ($name in 'DesktopScaleFactor', 'DeviceScaleFactor') { [DadbRdpHost]::SetExtended($ocx, $name, [uint32]100) }

  $notify = [Windows.Forms.NotifyIcon]::new()
  $notify.Icon = [Drawing.SystemIcons]::Application
  $notify.Text = 'DA-DB 자식 세션'
  $menu = [Windows.Forms.ContextMenuStrip]::new()
  $notify.ContextMenuStrip = $menu
  $notify.Visible = $true

  # phase: connecting → waitAgent → ready, 또는 connecting → loginExpired → connecting, connecting → locked → waitAgent,
  # restarting → connecting, disconnected.
  # run_in_child.ps1이 읽도록 파일에도 쓴다. attached는 이번 연결 시도가 시작됐는지다(연결 중 2, 연결됨 1).
  $state = @{ phase = ''; childId = -1; until = $null; last = ''; closing = $false; attached = $false }
  $setPhase = { param($phase) $state.phase = $phase; Set-Content $StateFile $phase -Encoding utf8 }
  & $setPhase 'connecting'
  $hwnd = $form.Handle

  $balloon = { param($text) $notify.ShowBalloonTip(5000, 'DA-DB 자식 세션', $text, [Windows.Forms.ToolTipIcon]::Info) }
  $show = { [DadbWindow]::Restore($hwnd) }
  $connect = {
    $retry.Visible = $false
    $state.attached = $false
    & $setPhase 'connecting'
    $ocx.Connect()
  }
  $retry.add_Click({ try { Write-Log '창을 눌러 다시 연결'; & $connect } catch { Write-Log "다시 연결 오류: $($_.Exception.Message)" } })
  $hide = { [DadbWindow]::Minimize($hwnd) }
  $finish = {
    param($reason)
    if ($state.closing) { return }
    $state.closing = $true
    Write-Log "끝: $reason"
    Remove-Item $ChildFile -ErrorAction SilentlyContinue
    try { if ($ocx.Connected -ne 0) { $ocx.Disconnect() } } catch { }
    $notify.Visible = $false
    $form.Close()
  }
  $actions = @{
    Show       = { & $show }
    Hide       = { & $hide }
    Disconnect = { & $finish '끝내기' }
    # 로그인을 확인하기 전(로그인 화면, 끊긴 세션에 다시 붙는 중)에도 있는 자식 세션을 대상으로 한다.
    Logoff     = {
      $childId = [DadbChildWts]::ChildId()
      if ($childId -gt 0) { Write-Log "로그아웃 $childId"; Stop-ChildSession $childId | ForEach-Object { Write-Log $_ } }
      & $finish '로그아웃'
    }
    Restart    = {
      Remove-Item $ChildFile -ErrorAction SilentlyContinue
      & $setPhase 'restarting'
      # 연결 중이면 먼저 끊는다. 끊긴 뒤(Connected = 0)에야 다시 연결한다.
      try { if ($ocx.Connected -ne 0) { $ocx.Disconnect() } } catch { Write-Log "끊기 오류: $($_.Exception.Message)" }
      $childId = [DadbChildWts]::ChildId()
      if ($childId -gt 0) {
        Write-Log "다시 시작: 로그아웃 $childId"
        Stop-ChildSession $childId | ForEach-Object { Write-Log $_ }
      }
      & $show
    }
  }
  # 메뉴 항목의 Tag에 동작 이름을 두고 처리기 하나로 받는다. 처리기는 Application.Run 안에서 불리므로 이 함수의 변수가 보인다.
  $onMenu = { param($sender, $e) try { Write-Log "메뉴: $($sender.Tag)"; & $actions[$sender.Tag] } catch { Write-Log "메뉴 오류: $($_.Exception.Message)" } }
  foreach ($item in @(@('보기', 'Show'), @('숨기기', 'Hide'), @('다시 시작(로그아웃 뒤 새로 로그인)', 'Restart'),
      @('자식 세션 로그아웃', 'Logoff'), @('끝내기(연결만 끊기)', 'Disconnect'))) {
    $menuItem = $menu.Items.Add($item[0])
    $menuItem.Tag = $item[1]
    $menuItem.add_Click($onMenu)
  }
  $notify.add_DoubleClick({ & $show })
  # 창의 닫기 단추는 숨기기로 둔다. 끝내기는 알림 영역 메뉴로 한다.
  $form.add_FormClosing({
      param($sender, $e)
      if (-not $state.closing -and $e.CloseReason -eq [Windows.Forms.CloseReason]::UserClosing) { $e.Cancel = $true; & $hide }
    })

  $timer = [Windows.Forms.Timer]::new()
  $timer.Interval = 1000
  $timer.add_Tick({
      try {
        if (Test-Path $CommandFile) {
          $command = (Get-Content $CommandFile -Raw).Trim()
          Remove-Item $CommandFile
          Write-Log "명령: $command"
          if ($actions.ContainsKey($command)) { & $actions[$command] }
          if ($state.closing) { return }
        }
        $connected = $ocx.Connected
        $childId = [DadbChildWts]::ChildId()
        $sessionState = if ($childId -gt 0) { [DadbChildWts]::State($childId) } else { -1 }
        $user = if ($childId -gt 0) { [DadbChildWts]::User($childId) } else { '' }
        $locked = $childId -gt 0 -and [DadbChildWts]::Locked($childId)
        $line = "phase=$($state.phase) connected=$connected child=$childId state=$sessionState user=$([bool]$user) locked=$locked"
        if ($line -ne $state.last) { Write-Log $line; $state.last = $line }

        switch ($state.phase) {
          'restarting' {
            if ($connected -eq 0) { Write-Log '다시 연결'; & $connect }
            # 연결 중에 누른 다시 시작은 끊기가 듣지 않아 연결이 그대로 이어진다. 있던 자식 세션은 다시 시작할 때 로그아웃했으므로,
            # 이렇게 붙은 세션은 새로 로그인한 세션이다. 로그인 확인부터 이어간다.
            elseif ($connected -eq 1 -and $childId -gt 0) { Write-Log '다시 시작 중에 연결됨'; & $setPhase 'connecting' }
          }
          { $_ -in 'connecting', 'locked' } {
            # 로그인 화면이 시간이 지나 닫혔거나, 자격 증명 창을 취소했거나, 연결하지 못했다.
            if ($connected -ne 0) { $state.attached = $true }
            elseif ($state.attached) {
              Write-Log '로그인하지 않은 채 연결이 닫혔다'
              & $setPhase 'loginExpired'
              $retry.Visible = $true
              $retry.BringToFront()
              & $balloon '로그인하지 않은 채 연결이 닫혔다. 연결 창을 누르면 다시 연결한다'
            }
            $signIn = Get-SignInState $connected $childId $sessionState $user $locked
            if ($signIn -eq 'locked' -and $state.phase -ne 'locked') {
              Write-Log "자식 세션 $childId 이(가) 잠겨 있다"
              & $setPhase 'locked'
              & $show
              & $balloon '자식 세션이 잠겨 있다. 연결 창에서 Windows 비밀번호로 푼다'
            }
            if ($signIn -eq 'signedIn') {
              $state.childId = $childId
              [ordered]@{
                sessionId = $childId; parentSessionId = (Get-Process -Id $PID).SessionId; connectorPid = $PID
                width = $Width; height = $Height; connectedAt = (Get-Date).ToUniversalTime().ToString('o')
              } | ConvertTo-Json -Compress | Set-Content $ChildFile -Encoding utf8
              Write-Log "로그인 확인: 자식 세션 $childId"
              & $setPhase 'waitAgent'
              $state.until = (Get-Date).AddSeconds(120)
            }
          }
          'waitAgent' {
            $beat = Read-Json $Heartbeat
            $fresh = $beat -and $beat.sessionId -eq $state.childId -and (Get-HeartbeatAge $beat) -lt 10
            if ($fresh) { Write-Log "도우미 확인 pid=$($beat.pid)"; & $hide; & $setPhase 'ready' }
            elseif ((Get-Date) -gt $state.until) {
              Write-Log '도우미가 120초 안에 시작되지 않았다'
              & $balloon '도우미가 시작되지 않았다. child_session.ps1 -Setup을 다시 실행하고 메뉴의 다시 시작을 누른다'
              & $setPhase 'ready'
            }
          }
        }
        if (($state.phase -in 'waitAgent', 'ready') -and $connected -eq 0) {
          Write-Log '연결이 끊겼다'
          Remove-Item $ChildFile -ErrorAction SilentlyContinue
          & $setPhase 'disconnected'
          & $show
          & $balloon '자식 세션 연결이 끊겼다. 메뉴의 다시 시작이나 끝내기를 쓴다'
        }
      }
      catch { Write-Log "오류: $($_.Exception.Message)" }
    })
  $form.add_FormClosed({ $timer.Stop(); $notify.Dispose() })

  Remove-Item $ChildFile -ErrorAction SilentlyContinue
  # 맨 앞으로 한 번 올린다. 항상 위로 두지는 않는다. 자격 증명 창을 가리기 때문이다.
  & $show
  $ocx.Connect()
  Write-Log '연결 요청'
  $timer.Start()
  [Windows.Forms.Application]::Run($form)
}

switch ($PSCmdlet.ParameterSetName) {
  'Setup' { Invoke-Setup }
  'Remove' { Invoke-Remove }
  'Action' { Send-Action $Action }
  'Run' { Start-ConnectorLoop }
  default { Start-Connector }
}
