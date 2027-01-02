#Requires -Version 7.0
<#
.SYNOPSIS
한글(IME) 체크리스트 1~5번을 Windows Microsoft IME로 자동 확인한다(mydocs/manual/ime_checklist.md).

.DESCRIPTION
release 앱을 띄우고, 시스템 입력(SendInput)으로 실제 키를 보내 Microsoft IME가 조합하게 한다. 결과 문자열은 UI Automation으로
입력란 값을 읽어 기대값과 비교한다. 조합 표시(1번)와 후보창 위치(5번)는 화면 캡처를 사람이(또는 AI가) 보고 판정한다.

대상 입력란(접근성 이름): SQL 에디터, 연결 패널의 이름 찾기(#85), 폴더 대화상자의 폴더 이름(#73), 그리고 새 연결 대화상자의 연결 이름, 호스트, 사용자, DB 이름, CA 파일, SSH 탭의 SSH 호스트,
SSH 사용자, 키 파일(#29), 파일 DB의 파일. 비밀번호 입력란은
한글 조합을 받지 않는 것이 정상이라 뺀다. 대화상자 입력란은 창 왼쪽 연결 패널의 "+ 새 연결" 버튼을 눌러 대화상자를 연 뒤에
확인한다. 버튼은 UI Automation(InvokePattern)으로 누르고, 그 패턴이 없으면 버튼 가운데를 마우스로 누른다.
CA 파일 칸은 검증 모드에서만 쓸 수 있으므로, 대화상자를 열면 TLS 선택 상자를 펼쳐 키보드(아래 화살표 3번, Enter)로
"인증서 검증(전체)"를 고른다. 펼친 목록의 항목은 UI Automation에 보이지 않는다. 경로에는
사용자 폴더 이름처럼 한글이 들어갈 수 있다. 파일 칸(#28)은 파일로 여는 DB에만 있으므로, DB 선택 상자에서 키보드(아래 화살표
2번, Enter)로 SQLite를 고른 뒤 맨 마지막에 확인한다. SSH 칸은 "SSH 터널" 탭을 열고 터널을 켠 뒤, 인증을 키보드(아래 화살표 1번,
Enter)로 "개인 키 파일"로 바꿔 확인한다. 기록 검색(#64)은 에디터 위 줄의 "기록" 단추로 연 실행 기록 창의 검색칸이다. 그 창의
Enter는 고른 기록을 에디터에 넣는 키라 C3는 하지 않는다. 끝나면 Esc로 창을 닫고 대화상자 입력란으로 넘어간다.
필터 값(#67)은 결과 표 필터 줄의 값 칸이다. 결과가 있어야 줄이 열리므로 -Connect를 줄 때만 확인한다. 에디터에서
SELECT 'x' AS name 을 실행하고 상태 줄의 "필터" 단추로 줄을 연다. 그 칸의 Enter는 조건을 더하고 칸을 비우므로, C3는
칸이 비고 칩 'name = "한글"'이 생겼는지 본다.
테이블 이름(#83)은 내보내기 창에서 형식을 SQL INSERT로 고르면 나오는 칸이다. 필터 값처럼 -Connect를 줄 때만 확인한다. 결과가
없으면 에디터에서 SELECT 'x' AS name 을 실행하고, 상태 줄의 "내보내기"로 창을 연 뒤 형식 선택 상자를 키보드(아래 화살표 2번,
Enter)로 SQL INSERT로 바꾼다. 그 창의 Enter는 아무것도 하지 않으므로, C3는 칸 값이 '한글'이고 창이 그대로 떠 있는지 본다.
끝나면 Esc로 창을 닫는다.
셀 값 편집(#71)은 결과 표 칸 안의 입력란, 셀 값(#71)은 값 패널의 에디터다. 고칠 수 있는 결과가 있어야 하므로 -Connect를 줄 때만
확인한다. 컨테이너의 psql로 기본 키가 있는 표 dadbime(값 'imecell' 한 행)를 만들고, 에디터에서 그 표를 읽은 뒤 셀을 눌러
고르고 F2로 입력란을 연다(처음 F2는 트리 연결로 고칠 수 있는지 판별한다). 입력란의 Enter는 글을 셀에 적용하고 입력란을 닫으므로,
C3는 입력란이 닫히고 '한글' 셀이 하나 늘었는지 본 뒤 F2로 다시 연다. 끝나면 Esc로 입력란을 닫는다. 셀 값은 같은 셀에서 F7로 값 패널을
열고, '값 편집' 단추가 있으면 누른다. 여러 줄 에디터라 C3는 SQL 에디터처럼 '한글' + 줄바꿈이다. 적용하지 않은 글과 셀 변경은
저장하지 않고 앱을 끝낸다.
새 행 값 편집(#104)은 표 끝에 더한 새 행의 칸 입력란이다. 셀 값 편집과 같은 결과(dadbime)를 쓴다. 표의 셀을 눌러 표에 포커스를
주고 Alt+Insert로 새 행을 더한다. 입력란은 첫 고칠 수 있는 열(id)에서 열리므로 Esc로 닫고 오른쪽 화살표로 name 칸을 고른 뒤 F2로
다시 연다. C3는 셀 값 편집과 같은 판정이다.
이름 찾기(#85)는 연결 패널 머리글 아래의 찾기 칸이다. 빈 목록에서도 있다. 그 칸의 Enter는 이름이 맞는 첫 행으로 포커스를
옮길 뿐 글을 바꾸지 않으므로 C3는 값이 '한글'인지 본다. 끝나면 칸을 비워 목록을 되돌린다.
폴더 이름(#73)은 연결 폴더 대화상자의 이름 칸이다. 연결 패널의 "⋯" 메뉴에서 "새 폴더…"로 연다. 그 창의 Enter는 저장이라 C3는 연결
파일에 name = "한글"이 하나 더 생겼는지 보고 다시 연다(저장한 새 폴더가 골라져 다음 폴더는 그 안에 생긴다). 끝나면 Esc로 닫는다.

앱은 빈 임시 설정 폴더(DADB_CONFIG_DIR)로 띄워 사용자의 연결 목록을 읽거나 쓰지 않는다. 대화상자를 열면 "비밀번호를 키체인에
저장"을 끈다(SSH 탭은 "키 암호를 키체인에 저장"도). C3의 Enter가 연결을 저장해도 실제 키체인에 항목이 생기지 않게 하려는 것이다. 끝난 뒤 그래도 생긴 항목이 있으면
지우고 실패로 센다.

케이스(Task #6 2단계 보고서 3.3절과 같다. C9는 Task #9에서 더했다)
  C1 gks → 캡처 → r → 캡처 → mf → 스페이스            기대: '한글 '
  C2 gksrmf 스페이스 dlqfur 스페이스                     기대: '한글 입력 '
  C3 gksrmf 엔터                                          기대: 에디터 '한글' + 줄바꿈. 대화상자 입력란은 Enter가 저장이라
                                                          저장된 칸 값이 '한글'(마지막 글자가 사라지지 않음). 다시 연다.
                                                          CA 파일·키 파일은 상대 경로를 저장하지 않아(#72) 영문 ~/를 먼저
                                                          넣고 '~/한글'을 본다
  C4~C6 gksrmf 뒤 , ; '                                  기대: '한글,' '한글;' "한글'"
  C7 영문·한글을 한/영 키로 6번 오가며                   기대: "SELECT '한글 입력 테스트', 이름 FROM 사용자;"
  C8 gks → 한자 키 → 캡처 → 1                           기대: 한자 한 글자
  C9 (에디터만) gksrmf 조합 중에 Ctrl+Enter              기대: 에디터 '한글'(마지막 글자가 사라지지 않음), 실행 요청이 가서
                                                          상태 줄이 '먼저 연결하세요'(연결하지 않은 상태)
     -Connect를 주면(Task #25) 영문 'SELECT 1 AS ' 뒤에    기대: 에디터 'SELECT 1 AS 한글', 서버의 pg_stat_activity에서 앱이
     gksrmf 조합 중에 Ctrl+Enter                           실행한 SQL도 'SELECT 1 AS 한글'(컨테이너의 psql로 읽는다)
  C10 (에디터만, Task #25) 영문 sel → 캡처 → 한/영 키 →  기대: 'sel한글' + 줄바꿈. sel로 뜬 자동완성 메뉴가 조합을 확정하며
      gksrmf 엔터                                          넘어온 Enter로 후보를 넣지 않는다

-Connect를 주면 앱을 측정 모드 연결(DADB_PROBE_CONNECT)로 띄우고, 연결 패널의 측정 연결 행에 연결됨 점('측정 연결 연결됨')이 붙을 때까지
기다린 뒤 케이스를 돌린다.
비밀번호는 앱의 환경변수에만 넣고 출력하지 않는다. 테스트 컨테이너에만 쓴다.

안전장치
- 시작 전에 사용자 입력이 3초 동안 없을 때까지 기다린다(최대 2분).
- 키를 하나 보내기 직전마다 앱 창이 맨 앞인지 확인하고, 아니면 아무 키도 보내지 않고 멈춘다.
- 앱 창을 맨 앞으로 가져올 때 Windows의 포그라운드 잠금을 피하려고 Alt 키를 한 번 보낸다(글자를 만들지 않는다).

결과와 캡처는 target/measure/ime-<시각>/에 둔다. 캡처에는 앱 창 주변이 함께 찍힐 수 있어 저장소에 넣지 않는다.

.PARAMETER Exe
실행 파일. 직접 준 상대 경로는 지금 폴더를, 기본값은 저장소 루트를 기준으로 푼다.

.EXAMPLE
cargo build --release -p dadb-app
pwsh scripts/check_ime.ps1
pwsh scripts/check_ime.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
#>
param(
  [string]$Exe = 'target/release/dadb-app.exe',
  [ValidateRange(20, 1000)] [int]$KeyDelayMs = 60,
  # 대상을 줄여 돌릴 때 쓴다. 비우면 모두.
  [string[]]$Targets = @('SQL 에디터', '기록 검색', '필터 값', '테이블 이름', '셀 값 편집', '셀 값', '새 행 값 편집', '이름 찾기', '폴더 이름', '연결 이름', '호스트', '사용자', 'DB 이름', 'CA 파일', 'SSH 호스트', 'SSH 사용자', '키 파일', '파일'),
  # 측정 모드 연결 대상(사용자@호스트:포트/DB). 비우면 연결하지 않는다.
  [ValidatePattern('^$|^[^@]+@[^:/]+:\d+/.+$')] [string]$Connect = '',
  [string]$Password = '',
  # 실행한 SQL을 서버에서 읽을 Docker 컨테이너 이름. -Connect를 주면 필요하다.
  [string]$Container = '',
  # 측정 모드 연결의 TLS 모드(DADB_PROBE_TLS).
  [ValidateSet('disable', 'prefer', 'require', 'verify-full')] [string]$Tls = 'disable'
)
# run_in_child.ps1은 배열을 쉼표로 이은 글 하나로 넘긴다(pwsh -File은 나누지 않는다). 대상 이름에는 쉼표가 없다.
$Targets = @($Targets | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
if ($Connect -and -not $Container) { throw '-Connect를 주면 -Container도 준다(C9에서 서버가 실행한 SQL을 읽는다)' }
# 새 연결 대화상자 안에 있는 입력란. 이 대상 앞에서 대화상자를 연다.
$DialogFields = @('연결 이름', '호스트', '포트', '사용자', '비밀번호', 'DB 이름', 'CA 파일', 'SSH 호스트', 'SSH 사용자', '키 파일', '파일')
# 그 가운데 "SSH 터널" 탭에 있는 입력란.
$SshFields = @('SSH 호스트', 'SSH 사용자', '키 파일')
# 절대 경로나 ~로 시작해야 저장되는 칸(#72). C3은 ~/를 앞에 넣고, 다른 칸의 C3이 저장되도록 케이스가 끝나면 ~/x로 둔다.
$PathFields = @('CA 파일', '키 파일')
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path $PSScriptRoot -Parent
$exePath = if ($PSBoundParameters.ContainsKey('Exe')) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Exe) } else { Join-Path $repoRoot $Exe }
if (-not (Test-Path $exePath)) { throw "실행 파일이 없다: $exePath (먼저 cargo build --release -p dadb-app)" }
$outDir = Join-Path $repoRoot ("target/measure/ime-" + (Get-Date -Format 'yyyyMMdd-HHmmss'))
New-Item -ItemType Directory -Force $outDir | Out-Null

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Keys {
    [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)] struct InputUnion { [FieldOffset(0)] public KEYBDINPUT ki; [FieldOffset(0)] public MOUSEINPUT mi; }
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public InputUnion u; }
    [StructLayout(LayoutKind.Sequential)] struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }
    [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern uint MapVirtualKey(uint code, uint mapType);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, uint dx, uint dy, uint data, IntPtr extra);
    // 지금 커서 자리에서 왼쪽 단추를 한 번 누른다.
    public static void LeftClick() { mouse_event(2, 0, 0, 0, IntPtr.Zero); mouse_event(4, 0, 0, 0, IntPtr.Zero); }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("imm32.dll")] static extern IntPtr ImmGetDefaultIMEWnd(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
    const uint KEYEVENTF_KEYUP = 2;
    public static void Key(ushort vk, bool up) {
        var inputs = new INPUT[1];
        inputs[0].type = 1;
        inputs[0].u.ki.wVk = vk;
        inputs[0].u.ki.wScan = (ushort)MapVirtualKey(vk, 0);
        inputs[0].u.ki.dwFlags = up ? KEYEVENTF_KEYUP : 0;
        SendInput(1, inputs, Marshal.SizeOf(typeof(INPUT)));
    }
    public static uint IdleMs() {
        var info = new LASTINPUTINFO();
        info.cbSize = (uint)Marshal.SizeOf(info);
        GetLastInputInfo(ref info);
        return (uint)Environment.TickCount - info.dwTime;
    }
    // IME 변환 모드. 1번 비트가 서면 한글 모드다. IME 창이 없으면 -1.
    public static int ImeMode(IntPtr hwnd) {
        var ime = ImmGetDefaultIMEWnd(hwnd);
        if (ime == IntPtr.Zero) return -1;
        return (int)SendMessage(ime, 0x283, (IntPtr)1, IntPtr.Zero);
    }
}
'@

$VK = @{ SHIFT = 0x10; CONTROL = 0x11; MENU = 0x12; BACK = 0x08; RETURN = 0x0D; SPACE = 0x20; HANGUL = 0x15; HANJA = 0x19; DOWN = 0x28
  A = 0x41; COMMA = 0xBC; SEMICOLON = 0xBA; QUOTE = 0xDE; DIGIT1 = 0x31; SLASH = 0xBF; TILDE = 0xC0 }

function Wait-Idle {
  $deadline = (Get-Date).AddMinutes(2)
  while ([Keys]::IdleMs() -lt 3000) {
    if ((Get-Date) -gt $deadline) { throw '2분 동안 사용자 입력이 멈추지 않았다' }
    Start-Sleep -Milliseconds 250
  }
}

function Assert-Front {
  if ([Keys]::GetForegroundWindow() -ne $script:hwnd) { throw '앱 창이 맨 앞이 아니다. 키를 보내지 않고 멈춘다' }
}

function Send-Vk([int]$vk, [int[]]$mods = @()) {
  Assert-Front
  foreach ($m in $mods) { [Keys]::Key($m, $false) }
  [Keys]::Key($vk, $false); [Keys]::Key($vk, $true)
  foreach ($m in ($mods | Sort-Object -Descending)) { [Keys]::Key($m, $true) }
  Start-Sleep -Milliseconds $KeyDelayMs
}

# 글쇠 문자열을 친다. 영문 대문자와 기호는 Shift를 함께 누른다. 지금 IME 모드(한/영)대로 들어간다.
function Send-Text([string]$text) {
  foreach ($ch in $text.ToCharArray()) {
    switch -CaseSensitive -Regex ([string]$ch) {
      '^[a-z]$' { Send-Vk ([int][char]([string]$ch).ToUpper()) ; break }
      '^[A-Z]$' { Send-Vk ([int][char]$ch) @($VK.SHIFT); break }
      '^[0-9]$' { Send-Vk ([int][char]$ch); break }
      '^ $' { Send-Vk $VK.SPACE; break }
      '^,$' { Send-Vk $VK.COMMA; break }
      '^;$' { Send-Vk $VK.SEMICOLON; break }
      "^'$" { Send-Vk $VK.QUOTE; break }
      '^/$' { Send-Vk $VK.SLASH; break }
      '^~$' { Send-Vk $VK.TILDE @($VK.SHIFT); break }
      default { throw "보낼 수 없는 글자: $ch" }
    }
  }
}

function Set-Hangul([bool]$on) {
  $mode = [Keys]::ImeMode($script:hwnd)
  if ($mode -lt 0) { throw 'IME 상태를 읽지 못했다' }
  if ((($mode -band 1) -eq 1) -ne $on) { Send-Vk $VK.HANGUL; Start-Sleep -Milliseconds 150 }
  $mode = [Keys]::ImeMode($script:hwnd)
  if ((($mode -band 1) -eq 1) -ne $on) { throw "한/영 상태를 맞추지 못했다(모드 $mode)" }
}

function Find-Named([string]$name) {
  $condition = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $name)
  $script:root.FindFirst([Windows.Automation.TreeScope]::Descendants, $condition)
}

# 연결 패널의 "+ 새 연결"을 눌러 새 연결 대화상자를 연다. 이미 열려 있으면 그대로 둔다.
function Open-ConnectionDialog {
  if (Find-Named '연결 이름') { return }
  $deadline = (Get-Date).AddSeconds(5)
  do {
    $button = Find-Named '+ 새 연결'
    if ($button -and $button.Current.IsEnabled) { break }
    if ((Get-Date) -gt $deadline) { throw "'+ 새 연결' 버튼을 찾지 못했거나 누를 수 없다" }
    Start-Sleep -Milliseconds 200
  } while ($true)
  $pattern = $null
  if ($button.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
    Assert-Front
    $pattern.Invoke()
    $script:dialogOpenedBy = 'UI Automation Invoke'
  }
  else {
    $rect = $button.Current.BoundingRectangle
    Assert-Front
    [void][Keys]::SetCursorPos([int]($rect.X + $rect.Width / 2), [int]($rect.Y + $rect.Height / 2))
    [Keys]::LeftClick()
    $script:dialogOpenedBy = '마우스 클릭'
  }
  $deadline = (Get-Date).AddSeconds(5)
  while (-not (Find-Named '연결 이름')) {
    if ((Get-Date) -gt $deadline) { throw '새 연결 대화상자가 열리지 않았다' }
    Start-Sleep -Milliseconds 200
  }
  "새 연결 대화상자를 열었다($($script:dialogOpenedBy))" | Out-Host
  $script:report += "대화상자 열기: $($script:dialogOpenedBy)"
  # C3의 Enter는 저장이다. 키체인을 끄고 저장하게 해서 사용자의 실제 키체인에 항목을 만들지 않는다.
  $checkbox = Find-Named '비밀번호를 키체인에 저장'
  $toggle = $null
  if (-not $checkbox -or -not $checkbox.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$toggle)) {
    throw "'비밀번호를 키체인에 저장' 체크 상자를 찾지 못했다"
  }
  if ($toggle.Current.ToggleState -eq [Windows.Automation.ToggleState]::On) {
    Assert-Front
    $toggle.Toggle()
    Start-Sleep -Milliseconds 200
  }
  if ($toggle.Current.ToggleState -ne [Windows.Automation.ToggleState]::Off) { throw '키체인 저장을 끄지 못했다' }
  # CA 파일 칸은 검증 모드에서만 쓸 수 있다. 선택 상자를 열고 "인증서 검증(전체)"를 고른다. 펼친 목록의 항목은
  # UI Automation에 보이지 않아서 키보드로 고른다(새 연결은 "가능하면"에서 시작: 필수 → CA만 → 전체).
  $tls = Find-Named 'TLS'
  if (-not $tls) { throw 'TLS 선택 상자를 찾지 못했다' }
  Invoke-Element $tls
  foreach ($step in 1..3) { Send-Vk $VK.DOWN }
  Send-Vk $VK.RETURN
  Start-Sleep -Milliseconds 300
  $chosen = $tls.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern).Current.Value
  if ($chosen -ne '인증서 검증(전체)') { throw "TLS 모드를 '인증서 검증(전체)'로 바꾸지 못했다: '$chosen'" }
  $deadline = (Get-Date).AddSeconds(3)
  while (-not (Find-Named 'CA 파일').Current.IsEnabled) {
    if ((Get-Date) -gt $deadline) { throw 'TLS 모드를 바꿨지만 CA 파일 칸을 쓸 수 없다' }
    Start-Sleep -Milliseconds 150
  }
}

# 체크 상자를 켜거나 끈다.
function Set-Toggle([string]$name, [bool]$on) {
  $element = Find-Named $name
  $toggle = $null
  if (-not $element -or -not $element.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern, [ref]$toggle)) {
    throw "'$name' 체크 상자를 찾지 못했다"
  }
  $wanted = if ($on) { [Windows.Automation.ToggleState]::On } else { [Windows.Automation.ToggleState]::Off }
  if ($toggle.Current.ToggleState -ne $wanted) {
    Assert-Front
    $toggle.Toggle()
    Start-Sleep -Milliseconds 200
  }
  if ($toggle.Current.ToggleState -ne $wanted) { throw "'$name'을(를) 바꾸지 못했다" }
}

# "SSH 터널" 탭을 열고 개인 키 방식으로 터널을 켠다. C3의 저장이 되도록 다른 칸도 채운다.
function Open-SshTab {
  if (Find-Named 'SSH 호스트') { return }
  Invoke-Named 'SSH 터널'
  if (-not (Find-Named 'SSH 호스트')) { throw "'SSH 터널' 탭이 열리지 않았다" }
  Set-Toggle 'SSH 터널로 연결' $true
  Invoke-Named 'SSH 인증'
  Send-Vk $VK.DOWN
  Send-Vk $VK.RETURN
  Start-Sleep -Milliseconds 300
  if (-not (Find-Named '키 파일')) { throw "인증을 '개인 키 파일'로 바꾸지 못했다" }
  # 저장할 때 사용자의 실제 키체인에 항목을 만들지 않는다.
  Set-Toggle '키 암호를 키체인에 저장' $false
  foreach ($name in $SshFields) {
    Clear-Target (Find-Named $name)
    Set-Hangul $false
    Send-Text $(if ($PathFields -contains $name) { '~/x' } else { 'x' })
  }
}

# 대상이 SSH 칸이면 그 탭을 열고, 파일 칸이면 DB 선택 상자에서 SQLite를 골라 파일 모양으로 바꾼다(PostgreSQL에서 시작:
# MySQL/MariaDB → SQLite).
function Select-DialogForm([string]$target) {
  if ($SshFields -contains $target) { Open-SshTab; return }
  if ($target -ne '파일' -or (Find-Named '파일')) { return }
  $db = Find-Named 'DB'
  if (-not $db) { throw 'DB 선택 상자를 찾지 못했다' }
  Invoke-Element $db
  foreach ($step in 1..2) { Send-Vk $VK.DOWN }
  Send-Vk $VK.RETURN
  Start-Sleep -Milliseconds 300
  if (-not (Find-Named '파일')) { throw 'DB를 SQLite로 바꿨지만 파일 칸이 없다' }
}

# 요소를 UI Automation(InvokePattern)으로 누르고, 그 패턴이 없으면 가운데를 마우스로 누른다.
function Invoke-Element($element) {
  $pattern = $null
  Assert-Front
  if ($element.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
    $pattern.Invoke()
  }
  else {
    $rect = $element.Current.BoundingRectangle
    [void][Keys]::SetCursorPos([int]($rect.X + $rect.Width / 2), [int]($rect.Y + $rect.Height / 2))
    [Keys]::LeftClick()
  }
  Start-Sleep -Milliseconds 300
}

function Invoke-Named([string]$name) {
  $element = Find-Named $name
  if (-not $element) { throw "찾지 못했다: $name" }
  Invoke-Element $element
}

# 실행 기록 창을 연다(#64). 에디터 위 줄의 "기록" 단추를 누르고 검색칸이 나타날 때까지 기다린다.
function Open-HistoryWindow {
  if (Find-Named '기록 검색') { return }
  Invoke-Named '기록'
  $deadline = (Get-Date).AddSeconds(5)
  while (-not (Find-Named '기록 검색')) {
    if ((Get-Date) -gt $deadline) { throw '실행 기록 창이 열리지 않았다' }
    Start-Sleep -Milliseconds 200
  }
  '실행 기록 창을 열었다' | Out-Host
}

# 결과 표의 필터 줄을 연다(#67). 에디터에서 글자 열 하나짜리 결과를 실행하고 상태 줄의 "필터" 단추를 누른다.
function Open-FilterBar {
  if (Find-Named '필터 값') { return }
  $editor = Find-Named 'SQL 에디터'
  if (-not $editor) { throw 'SQL 에디터를 찾지 못했다' }
  Clear-Target $editor
  Set-Hangul $false
  # 끝의 빈칸은 자동완성 메뉴를 닫는다.
  Send-Text "SELECT 'x' AS name "
  Send-Vk $VK.RETURN @($VK.CONTROL)
  $deadline = (Get-Date).AddSeconds(10)
  while (-not (Find-Named '필터')) {
    if ((Get-Date) -gt $deadline) { throw "결과가 나오지 않아 '필터' 단추가 없다" }
    Start-Sleep -Milliseconds 200
  }
  Invoke-Named '필터'
  $deadline = (Get-Date).AddSeconds(5)
  while (-not (Find-Named '필터 값')) {
    if ((Get-Date) -gt $deadline) { throw '필터 줄이 열리지 않았다' }
    Start-Sleep -Milliseconds 200
  }
  '필터 줄을 열었다' | Out-Host
}

# 내보내기 창의 테이블 이름 칸을 연다(#83). 결과가 없으면 에디터에서 글자 열 하나짜리 결과를 실행하고, 상태 줄의 "내보내기"로
# 창을 연 뒤 형식을 SQL INSERT로 고른다. 펼친 목록의 항목은 UI Automation에 보이지 않아 키보드로 고른다(CSV → JSON → SQL INSERT).
function Open-ExportTable {
  if (Find-Named '테이블 이름') { return }
  if (-not (Find-Named '내보내기')) {
    $editor = Find-Named 'SQL 에디터'
    if (-not $editor) { throw 'SQL 에디터를 찾지 못했다' }
    Clear-Target $editor
    Set-Hangul $false
    # 끝의 빈칸은 자동완성 메뉴를 닫는다.
    Send-Text "SELECT 'x' AS name "
    Send-Vk $VK.RETURN @($VK.CONTROL)
    $deadline = (Get-Date).AddSeconds(10)
    while (-not (Find-Named '내보내기')) {
      if ((Get-Date) -gt $deadline) { throw "결과가 나오지 않아 '내보내기' 단추가 없다" }
      Start-Sleep -Milliseconds 200
    }
  }
  Invoke-Named '내보내기'
  $deadline = (Get-Date).AddSeconds(5)
  while (-not ($format = Find-Named '형식')) {
    if ((Get-Date) -gt $deadline) { throw '내보내기 창이 열리지 않았다' }
    Start-Sleep -Milliseconds 200
  }
  Invoke-Element $format
  foreach ($step in 1..2) { Send-Vk $VK.DOWN }
  Send-Vk $VK.RETURN
  $deadline = (Get-Date).AddSeconds(3)
  while (-not (Find-Named '테이블 이름')) {
    if ((Get-Date) -gt $deadline) { throw '형식을 SQL INSERT로 바꿨지만 테이블 이름 칸이 없다' }
    Start-Sleep -Milliseconds 150
  }
  '내보내기 창을 열고 형식을 SQL INSERT로 골랐다' | Out-Host
}

# 셀 편집(#71)에 쓰는 표의 셀 값. 다른 요소 이름과 겹치지 않는 글이다.
$CellValue = 'imecell'
# 셀 값 편집의 결과(dadbime)를 이미 만들었는지. 새 결과를 다시 실행하면 적용한 변경을 버릴지 묻는다.
$script:cellReady = $false

# 결과 표 칸 안의 입력란을 연다(#71). 측정 컨테이너에 기본 키가 있는 표를 만들고, 에디터에서 읽은 뒤 셀을 눌러 고르고 F2를 누른다.
function Open-CellEditor {
  if (Find-Named '셀 값 편집') { return }
  $script:cellReady = $true
  $null = $Connect -match '^(?<user>[^@]+)@[^:/]+:\d+/(?<db>.+)$'
  $sql = "CREATE TABLE IF NOT EXISTS dadbime (id int PRIMARY KEY, name text); " +
    "INSERT INTO dadbime VALUES (1, '$CellValue') ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name"
  docker exec $Container psql -U $Matches.user -d $Matches.db -q -c $sql | Out-Null
  if ($LASTEXITCODE -ne 0) { throw '측정 컨테이너에 dadbime 표를 만들지 못했다' }
  $editor = Find-Named 'SQL 에디터'
  if (-not $editor) { throw 'SQL 에디터를 찾지 못했다' }
  Clear-Target $editor
  Set-Hangul $false
  # 끝의 빈칸은 자동완성 메뉴를 닫는다.
  Send-Text 'SELECT id, name FROM dadbime '
  Send-Vk $VK.RETURN @($VK.CONTROL)
  $deadline = (Get-Date).AddSeconds(10)
  while (-not ($cell = Find-Named $CellValue)) {
    if ((Get-Date) -gt $deadline) { throw "결과가 나오지 않아 셀 '$CellValue'이 없다" }
    Start-Sleep -Milliseconds 200
  }
  Invoke-Element $cell
  Open-CellEditorAgain
  '칸 입력란을 열었다' | Out-Host
}

# 골라 둔 셀에서 F2로 칸 입력란을 연다. 처음에는 고칠 수 있는지 판별한 뒤 열린다. 새 행 칸이면 이름이 '새 행 값 편집'이다.
function Open-CellEditorAgain([string]$label = '셀 값 편집') {
  Send-Vk 0x71
  $deadline = (Get-Date).AddSeconds(10)
  while (-not (Find-Named $label)) {
    if ((Get-Date) -gt $deadline) { throw "F2로 칸 입력란($label)이 열리지 않았다" }
    Start-Sleep -Milliseconds 200
  }
}

# 이름이 $name인 요소 수.
function Measure-Named([string]$name) {
  $condition = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $name)
  $script:root.FindAll([Windows.Automation.TreeScope]::Descendants, $condition).Count
}

# 새 행(#104)의 name 칸 입력란을 연다. 셀 값 편집의 결과를 쓴다(없으면 먼저 만든다). 표의 셀을 눌러 표에 포커스를 주고
# Alt+Insert로 새 행을 더한 뒤, id 칸에 열린 입력란을 닫고 오른쪽 name 칸에서 F2로 연다.
function Open-NewRowEditor {
  if (Find-Named '새 행 값 편집') { return }
  if (-not $script:cellReady) { Open-CellEditor }
  if (Find-Named '셀 값 편집') { Send-Vk 0x1B; Start-Sleep -Milliseconds 300 }
  $cell = (Find-Named '한글') ?? (Find-Named $CellValue)
  if (-not $cell) { throw '표의 셀을 찾지 못했다' }
  Invoke-Element $cell
  Start-Sleep -Milliseconds 300
  Set-Hangul $false
  Send-Vk 0x2D @($VK.MENU)
  $deadline = (Get-Date).AddSeconds(10)
  while (-not (Find-Named '새 행 값 편집')) {
    if ((Get-Date) -gt $deadline) { throw 'Alt+Insert로 새 행 입력란이 열리지 않았다' }
    Start-Sleep -Milliseconds 200
  }
  Send-Vk 0x1B; Start-Sleep -Milliseconds 300
  Send-Vk 0x27; Start-Sleep -Milliseconds 200
  Open-CellEditorAgain '새 행 값 편집'
  '새 행 입력란을 열었다' | Out-Host
}

# 연결 패널의 "⋯" 단추(이름은 "더 보기")의 메뉴에서 "새 폴더…"를 눌러 폴더 대화상자를 연다(#73, #146). 이미 열려 있으면 그대로 둔다.
function Open-FolderDialog {
  if (Find-Named '폴더 이름') { return }
  foreach ($name in '더 보기', '새 폴더…') {
    $deadline = (Get-Date).AddSeconds(5)
    do {
      $button = Find-Named $name
      if ($button -and $button.Current.IsEnabled) { break }
      if ((Get-Date) -gt $deadline) { throw "'$name'을(를) 찾지 못했거나 누를 수 없다" }
      Start-Sleep -Milliseconds 200
    } while ($true)
    Invoke-Element $button
  }
  $deadline = (Get-Date).AddSeconds(5)
  while (-not (Find-Named '폴더 이름')) {
    if ((Get-Date) -gt $deadline) { throw '폴더 대화상자가 열리지 않았다' }
    Start-Sleep -Milliseconds 200
  }
  '폴더 대화상자를 열었다' | Out-Host
}

# 폴더 이름의 C3. Enter는 저장이고 대화상자를 닫는다. 마지막 글자까지 들어갔는지는 저장된 이름으로 보고, 다시 연다.
function Invoke-FolderEnterCase {
  $before = Measure-Saved 'name' '한글'
  $element = Find-Named '폴더 이름'
  if (-not $element) { throw '입력란을 찾지 못했다: 폴더 이름' }
  Clear-Target $element
  Set-Hangul $true; Send-Text 'gksrmf'; Send-Vk $VK.RETURN
  $deadline = (Get-Date).AddSeconds(3)
  while ((Measure-Saved 'name' '한글') -le $before -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
  $ok = ((Measure-Saved 'name' '한글') -gt $before) -and -not (Find-Named '폴더 이름')
  $line = "폴더 이름 C3: {0} (Enter로 저장, name = '한글')" -f $(if ($ok) { '통과' } else { '실패' })
  $line | Out-Host
  $script:report += $line
  if (-not $ok) { $script:failed++ }
  Open-FolderDialog
}

# 칸 입력란의 C3. Enter는 글을 셀에 적용하고 입력란을 닫는다. 마지막 글자까지 들어갔는지는 '한글' 셀이 늘었는지로 보고(받은
# 행의 칸이 이미 '한글'일 수 있다), 다시 연다.
function Invoke-CellEnterCase([string]$target) {
  $element = Find-Named $target
  if (-not $element) { throw "입력란을 찾지 못했다: $target" }
  Clear-Target $element
  $before = Measure-Named '한글'
  Set-Hangul $true; Send-Text 'gksrmf'; Send-Vk $VK.RETURN
  $deadline = (Get-Date).AddSeconds(3)
  while (((Find-Named $target) -or (Measure-Named '한글') -le $before) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
  $ok = (-not (Find-Named $target)) -and ((Measure-Named '한글') -gt $before)
  $line = "{0} C3: {1} (Enter로 적용, 셀 '한글')" -f $target, $(if ($ok) { '통과' } else { '실패' })
  $line | Out-Host
  $script:report += $line
  if (-not $ok) { $script:failed++ }
  Open-CellEditorAgain $target
}

# 값 패널의 에디터를 고칠 수 있게 연다(#71). 칸 입력란을 닫고(Esc) 같은 셀에서 F7로 패널을 연 뒤, '값 편집'이 있으면 누른다.
function Open-PanelEditor {
  if (Find-Named '적용') { return }
  if (Find-Named '셀 값 편집') { Send-Vk 0x1B; Start-Sleep -Milliseconds 300 }
  if (-not (Find-Named '셀 값')) { Send-Vk 0x76 }
  $deadline = (Get-Date).AddSeconds(10)
  while (-not (Find-Named '적용')) {
    if ((Get-Date) -gt $deadline) { throw '값 패널 에디터를 고칠 수 있게 열지 못했다' }
    $ask = Find-Named '값 편집'
    if ($ask) { Invoke-Element $ask }
    Start-Sleep -Milliseconds 300
  }
  '값 패널 에디터를 열었다' | Out-Host
}

# 연결 이름 등 대화상자 입력란과 연결 파일의 칸 이름.
$FieldKeys = @{
  '연결 이름' = 'name'; '호스트' = 'host'; '사용자' = 'user'; 'DB 이름' = 'database'; 'CA 파일' = 'tls_ca_file'; '파일' = 'path'
  'SSH 호스트' = 'host'; 'SSH 사용자' = 'user'; '키 파일' = 'key_file'
}

# 임시 연결 파일에서 `key = "value"`(또는 홑따옴표) 줄 수를 센다.
function Measure-Saved([string]$key, [string]$value) {
  $path = Join-Path $configDir 'connections.toml'
  if (-not (Test-Path $path)) { return 0 }
  $text = Get-Content $path -Raw -Encoding utf8
  ([regex]::Matches($text, "(?m)^$key = [`"']$([regex]::Escape($value))[`"']$")).Count
}

# 대화상자의 C3. 대화상자에서 Enter는 저장이다(한국어 IME는 조합을 확정하면서 Enter도 넘긴다).
# 마지막 글자가 사라지지 않았는지는 저장된 값으로 본다. 대화상자가 닫히므로 다시 연다.
function Invoke-DialogEnterCase([string]$target) {
  $key = $FieldKeys[$target]
  # 경로 칸은 상대 경로를 저장하지 않는다(#72). ~/를 영문으로 먼저 넣는다.
  $prefix = if ($PathFields -contains $target) { '~/' } else { '' }
  $saved = "${prefix}한글"
  $before = Measure-Saved $key $saved
  $element = Find-Named $target
  if (-not $element) { throw "입력란을 찾지 못했다: $target" }
  Clear-Target $element
  if ($prefix) { Set-Hangul $false; Send-Text $prefix }
  Set-Hangul $true; Send-Text 'gksrmf'; Send-Vk $VK.RETURN
  $deadline = (Get-Date).AddSeconds(3)
  while ((Measure-Saved $key $saved) -le $before -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
  $ok = (Measure-Saved $key $saved) -gt $before
  # 앱은 파일에 저장한 뒤에 대화상자를 닫는다. 닫히기 전에 다시 열려고 하면 곧 사라질 대화상자를 쓰게 된다(#120).
  $deadline = (Get-Date).AddSeconds(3)
  while ($ok -and (Find-Named $target) -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100 }
  $line = "{0} C3: {1} (Enter로 저장, {2} = '{3}')" -f $target, $(if ($ok) { '통과' } else { '실패' }), $key, $saved
  $line | Out-Host
  $script:report += $line
  if (-not $ok) { $script:failed++ }
  Open-ConnectionDialog
  Select-DialogForm $target
}

function Get-Value($element) {
  $pattern = $null
  if ($element.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) { return $pattern.Current.Value }
  return $null
}

function Save-Capture([string]$name) {
  $rect = [Keys+RECT]::new()
  [void][Keys]::GetWindowRect($script:hwnd, [ref]$rect)
  # 후보창이 창 밖으로 나올 수 있어 아래쪽을 넉넉히 찍는다.
  $w = $rect.Right - $rect.Left; $h = [math]::Min($rect.Bottom - $rect.Top + 200, 3000)
  $bmp = [Drawing.Bitmap]::new($w, $h)
  $g = [Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bmp.Size)
  $path = Join-Path $outDir "$name.png"
  $bmp.Save($path, [Drawing.Imaging.ImageFormat]::Png)
  $g.Dispose(); $bmp.Dispose()
  return $path
}

function Clear-Target($element) {
  $element.SetFocus()
  Start-Sleep -Milliseconds 150
  Send-Vk $VK.A @($VK.CONTROL)
  Send-Vk $VK.BACK
  Start-Sleep -Milliseconds 150
  $value = Get-Value $element
  if ($value) { throw "입력란을 비우지 못했다: '$value'" }
}

# 앱이 서버에서 마지막으로 실행한 `SELECT 1 AS …` 글자. 컨테이너의 psql로 pg_stat_activity를 읽는다(최대 2초).
function Get-ServerQuery {
  $null = $Connect -match '^(?<user>[^@]+)@[^:/]+:\d+/(?<db>.+)$'
  $sql = "SELECT query FROM pg_stat_activity WHERE application_name = 'DA-DB' AND query LIKE 'SELECT 1 AS %'"
  $previous = [Console]::OutputEncoding
  [Console]::OutputEncoding = [Text.Encoding]::UTF8
  try {
    $deadline = (Get-Date).AddSeconds(2)
    do {
      $query = (docker exec $Container psql -U $Matches.user -d $Matches.db -Atc $sql | Select-Object -First 1)
      if ($query) { break }
      Start-Sleep -Milliseconds 100
    } while ((Get-Date) -lt $deadline)
  }
  finally { [Console]::OutputEncoding = $previous }
  $line = "서버가 실행한 SQL: '$query'"
  $line | Out-Host
  $script:report += $line
  return $query
}

# 케이스 하나를 돌리고 값을 읽어 기대값과 비교한다.
function Invoke-Case([string]$target, [string]$case, [scriptblock]$keys, [scriptblock]$check) {
  $element = Find-Named $target
  if (-not $element) { throw "입력란을 찾지 못했다: $target" }
  Clear-Target $element
  & $keys
  Start-Sleep -Milliseconds 400
  $value = Get-Value $element
  $ok = & $check $value
  $shown = ($value ?? '') -replace "`r", '\r' -replace "`n", '\n'
  $line = "{0} {1}: {2} '{3}'" -f $target, $case, $(if ($ok) { '통과' } else { '실패' }), $shown
  $line | Out-Host
  $script:report += $line
  if (-not $ok) { $script:failed++ }
}

# ---- 앱 띄우기
Wait-Idle
$psi = [Diagnostics.ProcessStartInfo]::new($exePath)
$psi.UseShellExecute = $false
foreach ($name in 'DADB_STARTUP_PROBE', 'DADB_SCROLL_PROBE', 'DADB_CANCEL_PROBE', 'DADB_PROBE_CONNECT', 'DADB_PROBE_PASSWORD',
  'DADB_PROBE_TLS', 'DADB_PROBE_DRIVER') {
  $psi.Environment.Remove($name) | Out-Null
}
if ($Connect) {
  $psi.Environment['DADB_PROBE_CONNECT'] = $Connect
  $psi.Environment['DADB_PROBE_PASSWORD'] = $Password
  $psi.Environment['DADB_PROBE_TLS'] = $Tls
}
# 사용자의 연결 목록 대신 빈 임시 폴더를 쓴다.
$configDir = Join-Path $outDir 'config'
New-Item -ItemType Directory -Force $configDir | Out-Null
$psi.Environment['DADB_CONFIG_DIR'] = $configDir
# 찾는 이름과 넣는 글이 한국어 화면의 것이라 언어를 고정한다(#152).
$psi.Environment['DADB_PROBE_LANGUAGE'] = 'ko'
# 창을 열지 못하면 메시지 상자 없이 바로 종료 코드 1로 끝나게 한다. 상자를 앱 창으로 잡지 않는다(#26).
$psi.Environment['DADB_NO_ERROR_BOX'] = '1'
$proc = [Diagnostics.Process]::Start($psi)
$script:report = @()
$script:failed = 0
try {
  $deadline = (Get-Date).AddSeconds(20)
  while ($proc.MainWindowHandle -eq [IntPtr]::Zero) {
    if ((Get-Date) -gt $deadline) { throw '앱 창이 뜨지 않았다' }
    Start-Sleep -Milliseconds 200
    $proc.Refresh()
  }
  $script:hwnd = $proc.MainWindowHandle
  [Keys]::Key($VK.MENU, $false); [Keys]::Key($VK.MENU, $true)
  [void][Keys]::SetForegroundWindow($script:hwnd)
  Start-Sleep -Milliseconds 800
  $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
  "IME 모드(시작): $([Keys]::ImeMode($script:hwnd))" | Out-Host
  if ($Connect) {
    # 연결되면 측정 연결 행의 이름 앞에 점이 붙는다(접근성 이름 '측정 연결 연결됨'). 스키마 행으로 보면 스키마가 많은 DB에서 그 행이 화면 밖이라
    # 찾지 못한다. 창을 띄운 직후 잡은 UI Automation 뿌리는 늦게 생긴 요소를 놓칠 수 있어 다시 잡는다.
    $deadline = (Get-Date).AddSeconds(20)
    while (-not (Find-Named '측정 연결 연결됨')) {
      if ((Get-Date) -gt $deadline) { throw '20초 안에 측정 연결이 연결되지 않았다' }
      Start-Sleep -Milliseconds 250
      $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
    }
    "연결됨: 측정 연결" | Out-Host
  }

  # 대화상자가 열리면 뒤의 에디터를 가리므로 에디터를 먼저 확인한다. SSH 칸은 다른 탭이고 파일 칸은 대화상자 모양을
  # 바꾸므로 그 순서로 뒤에 둔다.
  $late = $SshFields + '파일'
  $ordered = @($Targets | Where-Object { $DialogFields -notcontains $_ }) +
    @($Targets | Where-Object { $DialogFields -contains $_ -and $late -notcontains $_ }) +
    @($Targets | Where-Object { $SshFields -contains $_ }) + @($Targets | Where-Object { $_ -eq '파일' })
  foreach ($target in $ordered) {
    $isEditor = $target -eq 'SQL 에디터'
    $isHistory = $target -eq '기록 검색'
    $isFilter = $target -eq '필터 값'
    $isTable = $target -eq '테이블 이름'
    $isCell = $target -eq '셀 값 편집'
    $isNewRow = $target -eq '새 행 값 편집'
    $isPanel = $target -eq '셀 값'
    $isFolder = $target -eq '폴더 이름'
    $isSearch = $target -eq '이름 찾기'
    if (($isFilter -or $isTable -or $isCell -or $isNewRow -or $isPanel) -and -not $Connect) {
      $line = "${target}: 건너뜀(결과가 있어야 열린다. -Connect를 주면 확인한다)"
      $line | Out-Host
      $script:report += $line
      continue
    }
    if ($isHistory) { Open-HistoryWindow }
    if ($isFilter) { Open-FilterBar }
    if ($isTable) { Open-ExportTable }
    if ($isCell) { Open-CellEditor }
    if ($isNewRow) { Open-NewRowEditor }
    if ($isPanel) { Open-PanelEditor }
    if ($isFolder) { Open-FolderDialog }
    if ($DialogFields -contains $target) { Open-ConnectionDialog; Select-DialogForm $target }
    Invoke-Case $target 'C1' {
      Set-Hangul $true
      Send-Text 'gks'; [void](Save-Capture "$target-C1-gks")
      Send-Text 'r'; [void](Save-Capture "$target-C1-gksr")
      Send-Text 'mf'; Send-Vk $VK.SPACE
    } { param($v) $v -eq '한글 ' }
    Invoke-Case $target 'C2' { Set-Hangul $true; Send-Text 'gksrmf dlqfur ' } { param($v) $v -eq '한글 입력 ' }
    if ($DialogFields -contains $target) {
      Invoke-DialogEnterCase $target
    }
    elseif ($isCell -or $isNewRow) {
      Invoke-CellEnterCase $target
    }
    elseif ($isFolder) {
      Invoke-FolderEnterCase
    }
    elseif ($isHistory) {
      # 기록 창의 Enter는 고른 기록을 에디터에 넣고 창을 닫는다. 조합 확정은 C1·C2와 C4~C8이 본다.
    }
    elseif ($isFilter) {
      # 필터 값 칸의 Enter는 조건을 더하고 칸을 비운다. 마지막 글자까지 들어갔는지는 칩 글자로 본다.
      Invoke-Case $target 'C3' { Set-Hangul $true; Send-Text 'gksrmf'; Send-Vk $VK.RETURN } {
        param($v) (-not $v) -and [bool](Find-Named 'name = "한글"')
      }
    }
    elseif ($isTable) {
      # 내보내기 창의 Enter는 아무것도 하지 않는다. 조합을 확정한 Enter로 저장 창이 뜨지 않고 창이 그대로인지 본다.
      Invoke-Case $target 'C3' { Set-Hangul $true; Send-Text 'gksrmf'; Send-Vk $VK.RETURN } {
        param($v) ($v -eq '한글') -and [bool](Find-Named '저장 위치 고르기…')
      }
    }
    else {
      Invoke-Case $target 'C3' { Set-Hangul $true; Send-Text 'gksrmf'; Send-Vk $VK.RETURN } {
        param($v) if ($isEditor -or $isPanel) { $v -replace "`r", '' -eq "한글`n" } else { $v -eq '한글' }
      }
    }
    Invoke-Case $target 'C4' { Set-Hangul $true; Send-Text 'gksrmf,' } { param($v) $v -eq '한글,' }
    Invoke-Case $target 'C5' { Set-Hangul $true; Send-Text 'gksrmf;' } { param($v) $v -eq '한글;' }
    Invoke-Case $target 'C6' { Set-Hangul $true; Send-Text "gksrmf'" } { param($v) $v -eq "한글'" }
    Invoke-Case $target 'C7' {
      Set-Hangul $false; Send-Text "SELECT '"
      Send-Vk $VK.HANGUL; Send-Text 'gksrmf dlqfur xptmxm'
      Send-Vk $VK.HANGUL; Send-Text "', "
      Send-Vk $VK.HANGUL; Send-Text 'dlfma'
      Send-Vk $VK.HANGUL; Send-Text ' FROM '
      Send-Vk $VK.HANGUL; Send-Text 'tkdydwk'
      Send-Vk $VK.HANGUL; Send-Text ';'
    } { param($v) $v -eq "SELECT '한글 입력 테스트', 이름 FROM 사용자;" }
    Invoke-Case $target 'C8' {
      Set-Hangul $true; Send-Text 'gks'; Send-Vk $VK.HANJA
      Start-Sleep -Milliseconds 400; [void](Save-Capture "$target-C8-hanja")
      Send-Vk $VK.DIGIT1
    } { param($v) $v -match '^\p{IsCJKUnifiedIdeographs}$' }
    if ($PathFields -contains $target) {
      # 남은 글(C8의 한자)은 상대 경로라 다음 칸의 C3 저장을 막는다.
      Clear-Target (Find-Named $target)
      Set-Hangul $false; Send-Text '~/x'
    }
    if ($isEditor) {
      if ($Connect) {
        Invoke-Case $target 'C9' {
          Set-Hangul $false; Send-Text 'SELECT 1 AS '
          Set-Hangul $true; Send-Text 'gksrmf'; Send-Vk 0x0D @($VK.CONTROL)
        } {
          param($v) ($v -eq 'SELECT 1 AS 한글') -and ((Get-ServerQuery) -eq 'SELECT 1 AS 한글')
        }
      }
      else {
        Invoke-Case $target 'C9' { Set-Hangul $true; Send-Text 'gksrmf'; Send-Vk 0x0D @($VK.CONTROL) } {
          param($v) ($v -eq '한글') -and [bool](Find-Named '먼저 연결하세요')
        }
      }
      Invoke-Case $target 'C10' {
        Set-Hangul $false; Send-Text 'sel'
        Start-Sleep -Milliseconds 400; [void](Save-Capture "$target-C10-menu")
        Send-Vk $VK.HANGUL; Send-Text 'gksrmf'; Send-Vk $VK.RETURN
      } { param($v) ($v -replace "`r", '') -eq "sel한글`n" }
    }
    if ($isSearch) {
      # 남은 글이 목록을 거르지 않게 비운다.
      Clear-Target (Find-Named '이름 찾기')
    }
    if ($isHistory) {
      # 대화상자 입력란을 열기 전에 기록 창을 닫는다(Esc).
      Clear-Target (Find-Named '기록 검색')
      Send-Vk 0x1B
      Start-Sleep -Milliseconds 300
    }
    if ($isTable) {
      # 새 연결 대화상자를 열기 전에 내보내기 창을 닫는다(Esc).
      Send-Vk 0x1B
      Start-Sleep -Milliseconds 300
      if (Find-Named '저장 위치 고르기…') { throw '내보내기 창이 Esc로 닫히지 않았다' }
    }
    if ($isFolder) {
      # 새 연결 대화상자를 열기 전에 폴더 대화상자를 닫는다(Esc).
      Send-Vk 0x1B
      Start-Sleep -Milliseconds 300
      if (Find-Named '폴더 이름') { throw '폴더 대화상자가 Esc로 닫히지 않았다' }
    }
    if ($isCell) {
      # 값 패널을 열기 전에 칸 입력란을 닫는다(Esc는 적지 않은 글을 버린다).
      Send-Vk 0x1B
      Start-Sleep -Milliseconds 300
      if (Find-Named '셀 값 편집') { throw '칸 입력란이 Esc로 닫히지 않았다' }
    }
  }
}
finally {
  if (-not $proc.HasExited) { $proc.Kill() }
}
# C3가 저장한 연결은 키체인을 끄고 저장했다. 그래도 키체인 항목이 생겼으면 지우고 실패로 센다.
$savedPath = Join-Path $configDir 'connections.toml'
if (Test-Path $savedPath) {
  $ids = [regex]::Matches((Get-Content $savedPath -Raw -Encoding utf8), '(?m)^id = "(\d+)"$') | ForEach-Object { $_.Groups[1].Value }
  $listed = cmdkey /list | Out-String
  $entries = foreach ($id in $ids) { foreach ($kind in 'password', 'ssh-password', 'ssh-passphrase') { "connection/$id/$kind.DA-DB" } }
  foreach ($target in $entries) {
    if ($listed.Contains($target)) {
      cmdkey "/delete:$target" | Out-Null
      $line = "키체인: 실패(확인 중 만든 항목을 지웠다: $target)"
      $line | Out-Host
      $script:report += $line
      $script:failed++
    }
  }
}
$script:report | Set-Content (Join-Path $outDir 'result.txt') -Encoding utf8
''
"결과와 캡처: $outDir"
"판정(값 비교 케이스): " + $(if ($script:failed -eq 0) { '모두 통과' } else { "실패 $($script:failed)건" })
'조합 표시(체크리스트 1번)와 후보창 위치(5번)는 캡처(*-C1-*.png, *-C8-*.png)를 보고 판정한다.'
'C10 캡처(*-C10-menu.png)에는 sel로 뜬 자동완성 메뉴가 보여야 한다. 메뉴 없이 통과했으면 메뉴를 거치지 않은 것이다.'
