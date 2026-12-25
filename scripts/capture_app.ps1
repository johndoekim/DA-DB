#Requires -Version 7.0
<#
.SYNOPSIS
앱을 띄워 이름으로 요소를 차례로 누른 뒤 앱 창을 PNG로 찍는다. UI를 고친 뒤 화면을 확인할 때 쓴다(mydocs/manual/child_session.md).

.DESCRIPTION
자식 세션에서 돌리는 것을 전제로 한다. 원래 세션에서 직접 돌리면 앱 창이 사용자 화면에 뜬다.
  cargo build --release -p dadb-app
  pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Invoke '+ 새 연결' -Name dialog

앱은 빈 임시 설정 폴더(DADB_CONFIG_DIR)로 띄워 사용자의 연결 목록을 읽거나 쓰지 않는다. -Connect를 주면 측정 모드 연결
(DADB_PROBE_CONNECT)로 띄우고 연결 패널의 측정 연결 행에 연결됨 점('측정 연결 연결됨')이 붙을 때까지 기다린다. 비밀번호는 앱의 환경변수에만 넣는다.

-Seed를 주면 그 폴더의 파일(하위 폴더 포함)을 임시 설정 폴더에 복사한 뒤 띄운다. 연결 목록과 작업 공간 SQL을 미리 넣을 때
쓴다(예: scripts/fixtures/theme_seed, tabs_seed, commit_seed, history_seed). 복사한 .toml 파일(연결 목록, 작업 공간 목록)의 {{CONFIG_DIR}}은 임시
설정 폴더 경로(백슬래시가 든 Windows 경로)로 바꾼다. 그래서 {{CONFIG_DIR}}은 TOML 작은따옴표 문자열('...') 안에만 쓴다.

-Dbeaver는 DBeaver 가져오기(#74)가 처음 읽을 폴더다(DADB_DBEAVER_DIR, 예: scripts/fixtures/dbeaver_workspace). 주지 않아도 빈 임시
폴더를 넘긴다. 자식 세션은 같은 사용자라 넘기지 않으면 사용자의 실제 DBeaver 파일을 읽는다.

-Theme light|dark는 앱을 그 테마로 고정해 띄운다(DADB_PROBE_THEME). 자식 세션은 같은 사용자의 OS 설정을 함께 써서, OS
설정을 바꾸지 않고 다른 테마를 보려고 둔다. 기본값 os는 OS 설정을 따른다.

-Language ko|en은 앱의 언어를 고정한다(DADB_PROBE_LANGUAGE, #152). 기본값은 ko다. en이면 -Invoke의 이름도 영어로 준다.

순서
1. 앱 창을 -Width x -Height로 맞추고 맨 앞으로 가져온다.
2. -Invoke의 이름(UI Automation 접근성 이름)을 차례로 누른다. InvokePattern이 있으면 그것으로, 없으면 가운데를 마우스로 누른다.
   같은 이름이 여럿이면 InvokePattern이 있고 켜진 요소를 먼저 고른다(패널 머리글 '연결'과 연결 버튼).
   요소가 5초 안에 나타나지 않으면 이름을 밝히고 실패한다. -File로는 배열 인자를 넘길 수 없어 '|'로도 나눈다('+ 새 연결|TLS').
   'key:'로 시작하는 단계는 누르지 않고 키를 보낸다. '+'로 이은 키를 차례로 누르고 거꾸로 뗀다('key:ctrl+enter',
   'key:ctrl+home'). 앱 창이 맨 앞이 아니면 키를 보내지 않고 실패한다. 쓸 수 있는 키 이름은 ctrl, shift, alt, enter, esc, tab, space, period(.), home, end, pageup, pagedown, insert, delete, up, down, left, right, f1~f12와 영문자·숫자 한 글자다.
   'wait:'로 시작하는 단계는 그 밀리초만큼 기다린다('wait:1500'). 메뉴가 늦게 채워지는 것을 기다릴 때 쓴다.
   'append:'로 시작하는 단계는 임시 설정 폴더 안의 그 파일 끝에 ASCII 주석 한 줄을 붙인다('append:files\shared.sql').
   다른 프로그램이 열린 파일을 바꾼 상황을 만들 때 쓴다(#81). 설정 폴더 밖(..)은 가리킬 수 없다.
   'rclick:'로 시작하는 단계는 그 이름의 요소 가운데를 마우스 오른쪽 단추로 누른다(오른쪽 클릭 메뉴, #68). 'dclick:'은
   왼쪽 단추로 두 번 누른다('dclick:orders'). 'sclick:'은 Shift를 누른 채 왼쪽 단추로 한 번 누른다(결과 표 범위 선택, #82).
   'click:'은 왼쪽 단추로 한 번 누른다. 단추를 사람이 마우스로 누를 때와 같게 볼 때 쓴다(#74). 넷은 InvokePattern을 쓰지 않는다.
   'last:'로 시작하는 단계는 같은 이름 중 누를 수 있고 켜진 마지막 요소를 누른다('last:저장', #104). 대화상자는 창 위에
   마지막으로 그려져, 뒤 화면에 같은 이름의 단추(툴바 [저장])가 있을 때 대화상자의 단추를 고른다.
   'clipboard' 단계는 그때 클립보드에 든 글을 출력한다. 앱이 복사한 글을 다른 프로그램이 읽는지 볼 때 쓴다(#68).
   'save:'로 시작하는 단계는 앱이 띄운 OS 저장 창에 그 경로를 넣고 [저장]을 누른다('save:C:\out\rows.csv', #83). 절대
   경로이고 아직 없는 파일이어야 한다(덮어쓰기 확인 창을 피한다). 저장 창이 10초 안에 뜨지 않으면 실패한다.
   'until:'로 시작하는 단계는 이름에 그 글이 든 요소가 나타날 때까지 최대 180초 기다린다('until:내보냈습니다', #83). 오래 걸리는
   일(파일 쓰기)이 끝나기를 기다릴 때 쓴다. 상태 줄 글은 이름이 그 글인 요소다.
3. -WaitSeconds 기다린 뒤 앱 창을 찍는다(PrintWindow, PW_RENDERFULLCONTENT). 다른 창이 끼지 않고, 창이 가려져도 찍힌다.
   서로 다른 색이 100개 미만이면(빈 화면) 화면 전체를 다시 찍고 그 사실을 출력한다.
4. 앱을 끝낸다.

결과는 target/screen/<시각>/에 둔다. <Name>.png와 elements.txt(창 안의 이름 있는 요소: 컨트롤 형식, 이름, 사각형)를 쓰고,
마지막 줄에 PNG 절대 경로를 출력한다. 캡처는 저장소에 넣지 않는다.

.PARAMETER Exe
실행 파일. 직접 준 상대 경로는 지금 폴더를, 기본값은 저장소 루트를 기준으로 푼다.

.EXAMPLE
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Invoke '+ 새 연결' -Name dialog
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Language en -Invoke '+ New' -Name dialog-en
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Name connected
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Theme dark -Seed scripts/fixtures/theme_seed -Invoke '운영 확인|연결|SQL 에디터|key:ctrl+home|key:ctrl+enter' -Name dark-run
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Seed scripts/fixtures/files_seed -Invoke 'shared.sql ●|append:files\shared.sql|other.sql|shared.sql ●' -Name external
#>
param(
  [string]$Exe = 'target/release/dadb-app.exe',
  [string[]]$Invoke = @(),
  [ValidateRange(0, 60)] [int]$WaitSeconds = 2,
  [ValidateRange(800, 3840)] [int]$Width = 1600,
  [ValidateRange(600, 2160)] [int]$Height = 1000,
  [ValidatePattern('^[\w.-]+$')] [string]$Name = 'app',
  # 측정 모드 연결 대상(사용자@호스트:포트/DB). 비우면 연결하지 않는다.
  [ValidatePattern('^$|^[^@]+@[^:/]+:\d+/.+$')] [string]$Connect = '',
  [string]$Password = '',
  [ValidateSet('disable', 'prefer', 'require', 'verify-full')] [string]$Tls = 'disable',
  # 측정 모드 연결의 드라이버 id(DADB_PROBE_DRIVER, 예: sqlserver). 비우면 PostgreSQL이다.
  [ValidatePattern('^[a-z]*$')] [string]$Driver = '',
  # 설정 폴더에 미리 넣을 파일이 든 폴더. 상대 경로는 지금 폴더를 기준으로 푼다.
  [string]$Seed = '',
  [ValidateSet('os', 'light', 'dark')] [string]$Theme = 'os',
  [ValidateSet('ko', 'en')] [string]$Language = 'ko',
  # DBeaver 가져오기가 처음 읽을 폴더(#74). 상대 경로는 지금 폴더를 기준으로 푼다. 비우면 빈 임시 폴더다.
  [string]$Dbeaver = ''
)
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path $PSScriptRoot -Parent
$exePath = if ($PSBoundParameters.ContainsKey('Exe')) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Exe) } else { Join-Path $repoRoot $Exe }
if (-not (Test-Path $exePath)) { throw "실행 파일이 없다: $exePath (먼저 cargo build --release -p dadb-app)" }
$steps = @($Invoke | ForEach-Object { $_ -split '\|' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
$seedPath = if ($Seed) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Seed) } else { '' }
if ($seedPath -and -not (Test-Path -LiteralPath $seedPath -PathType Container)) { throw "-Seed 폴더가 없다: $seedPath" }
$dbeaverPath = if ($Dbeaver) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Dbeaver) } else { '' }
if ($dbeaverPath -and -not (Test-Path -LiteralPath $dbeaverPath -PathType Container)) { throw "-Dbeaver 폴더가 없다: $dbeaverPath" }

# 'key:' 단계의 키 이름 → 가상 키 코드. 탐색 키는 확장 키로 보낸다(숫자 패드 키로 읽히지 않게).
$virtualKeys = @{ ctrl = 0x11; shift = 0x10; alt = 0x12; enter = 0x0D; esc = 0x1B; tab = 0x09; space = 0x20; period = 0xBE; home = 0x24; end = 0x23; up = 0x26; down = 0x28; left = 0x25; right = 0x27; pageup = 0x21; pagedown = 0x22; insert = 0x2D; delete = 0x2E }
$extendedKeys = @('home', 'end', 'up', 'down', 'left', 'right', 'pageup', 'pagedown', 'insert', 'delete')
function Get-KeyCodes([string]$combo) {
  foreach ($name in ($combo.ToLowerInvariant() -split '\+')) {
    if ($virtualKeys.ContainsKey($name)) { [pscustomobject]@{ Code = [byte]$virtualKeys[$name]; Extended = $extendedKeys -contains $name } }
    elseif ($name -match '^[a-z0-9]$') { [pscustomobject]@{ Code = [byte][char]$name.ToUpperInvariant(); Extended = $false } }
    elseif ($name -match '^f([1-9]|1[0-2])$') { [pscustomobject]@{ Code = [byte](0x6F + [int]$Matches[1]); Extended = $false } }
    else { throw "모르는 키 이름: $name ($combo)" }
  }
}
foreach ($step in $steps | Where-Object { $_.StartsWith('key:') }) { Get-KeyCodes $step.Substring(4) | Out-Null }
foreach ($step in $steps | Where-Object { $_.StartsWith('wait:') }) {
  $ms = 0
  if (-not [int]::TryParse($step.Substring(5), [ref]$ms) -or $ms -lt 0 -or $ms -gt 60000) { throw "wait 단계는 0~60000 밀리초다: $step" }
}
foreach ($step in $steps | Where-Object { $_.StartsWith('save:') }) {
  $target = $step.Substring(5)
  if (-not [IO.Path]::IsPathRooted($target)) { throw "save 단계는 절대 경로다: $step" }
  if (Test-Path -LiteralPath $target) { throw "save 단계의 파일이 이미 있다(덮어쓰기 확인 창을 피한다): $target" }
}
foreach ($step in $steps | Where-Object { $_.StartsWith('append:') }) {
  $relative = $step.Substring(7)
  if (-not $relative -or [IO.Path]::IsPathRooted($relative) -or $relative -match '\.\.') { throw "append 단계는 설정 폴더 안의 상대 경로다: $step" }
}
# 이름은 시작한 초다. 같은 초에 둘을 돌리면 뒤의 것에 번호를 붙인다. 섞이면 앞 화면의 설정 폴더와 그림을 덮는다.
function New-OutputDirectory([string]$path) {
  New-Item -ItemType Directory -Force (Split-Path $path -Parent) | Out-Null
  foreach ($suffix in @('') + @(2..99 | ForEach-Object { "-$_" })) {
    try { return (New-Item -ItemType Directory "$path$suffix" -ErrorAction Stop).FullName }
    catch [IO.IOException] { if (-not (Test-Path "$path$suffix")) { throw } }
  }
  throw "결과 폴더를 만들지 못했다: $path"
}
$outDir = New-OutputDirectory (Join-Path $repoRoot ("target/screen/" + (Get-Date -Format 'yyyyMMdd-HHmmss')))

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing
# .NET의 System.Drawing은 내부 어셈블리(System.Private.Windows.*)의 형식을 드러내서 컴파일할 때 함께 참조해야 한다(#43 1단계).
$drawingDir = Split-Path ([Drawing.Bitmap].Assembly.Location)
$refs = @('System.Drawing.Common', 'System.Drawing.Primitives', 'System.Runtime.InteropServices', 'System.Collections') +
  @(Get-ChildItem $drawingDir -Filter 'System.Private.Windows*.dll' | ForEach-Object FullName)
Add-Type -ReferencedAssemblies $refs -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
public static class CaptureApp {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int cx, int cy, uint flags);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, uint dx, uint dy, uint data, IntPtr extra);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr wParam, string lParam);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam);
    // 다른 프로세스의 입력란 글을 바꾼다(WM_SETTEXT). OS 저장 창의 파일 이름 칸은 UI Automation 값 패턴이 없다(#83).
    public static void SetText(IntPtr hwnd, string text) { SendMessage(hwnd, 0x000C, IntPtr.Zero, text); }
    // 단추를 누른다(BM_CLICK). 저장 창이 닫히기를 기다리지 않게 보내기만 한다.
    public static void Click(IntPtr hwnd) { PostMessage(hwnd, 0x00F5, IntPtr.Zero, IntPtr.Zero); }
    public static void LeftClick() { mouse_event(2, 0, 0, 0, IntPtr.Zero); mouse_event(4, 0, 0, 0, IntPtr.Zero); }
    public static void RightClick() { mouse_event(8, 0, 0, 0, IntPtr.Zero); mouse_event(16, 0, 0, 0, IntPtr.Zero); }
    // 키를 누르거나 뗀다. KEYEVENTF_EXTENDEDKEY(1), KEYEVENTF_KEYUP(2)
    public static void Key(byte vk, bool extended, bool up) { keybd_event(vk, 0, (extended ? 1u : 0u) | (up ? 2u : 0u), IntPtr.Zero); }
    // 포그라운드 잠금을 피하려고 Alt를 한 번 눌렀다 뗀 뒤 맨 앞으로 가져온다(check_ime.ps1과 같다).
    public static void Front(IntPtr hwnd) { keybd_event(0x12, 0, 0, IntPtr.Zero); keybd_event(0x12, 0, 2, IntPtr.Zero); SetForegroundWindow(hwnd); }
    public static Bitmap Window(IntPtr hwnd) {
        RECT r; GetWindowRect(hwnd, out r);
        var bmp = new Bitmap(r.Right - r.Left, r.Bottom - r.Top);
        using (var g = Graphics.FromImage(bmp)) {
            IntPtr hdc = g.GetHdc();
            try { PrintWindow(hwnd, hdc, 2); } finally { g.ReleaseHdc(hdc); }
        }
        return bmp;
    }
    public static Bitmap Screen(Rectangle bounds) {
        var bmp = new Bitmap(bounds.Width, bounds.Height);
        using (var g = Graphics.FromImage(bmp)) g.CopyFromScreen(bounds.X, bounds.Y, 0, 0, bmp.Size);
        return bmp;
    }
    // 서로 다른 색 수(2픽셀 간격 표본, 5000개에서 멈춘다)
    public static int Colors(Bitmap bmp) {
        var data = bmp.LockBits(new Rectangle(0, 0, bmp.Width, bmp.Height), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        try {
            var set = new HashSet<int>();
            int[] row = new int[bmp.Width];
            for (int y = 0; y < bmp.Height; y += 2) {
                Marshal.Copy(data.Scan0 + y * data.Stride, row, 0, bmp.Width);
                for (int x = 0; x < bmp.Width; x += 2) { set.Add(row[x]); if (set.Count >= 5000) return set.Count; }
            }
            return set.Count;
        } finally { bmp.UnlockBits(data); }
    }
}
'@

# 이름이 같은 요소가 여럿이면(패널 머리글 '연결'과 연결 버튼) 누를 수 있는(InvokePattern) 요소를 먼저 고른다.
# -Last면 누를 수 있는 요소 중 마지막을 고른다('last:' 단계).
function Find-Named([string]$name, [switch]$Last) {
  $condition = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $name)
  $found = @($script:root.FindAll([Windows.Automation.TreeScope]::Descendants, $condition))
  # 찾은 뒤 사라진 요소는 건너뛴다(속성을 읽으면 ElementNotAvailableException). 누를 수 있고 켜진 요소를 먼저 고른다.
  $invokable = @($found | Where-Object {
    try { [bool]$_.GetCurrentPropertyValue([Windows.Automation.AutomationElement]::IsInvokePatternAvailableProperty) -and $_.Current.IsEnabled } catch { $false }
  })
  if ($invokable.Count -gt 0) { if ($Last) { $invokable[-1] } else { $invokable[0] } } else { $found | Select-Object -First 1 }
}

# 요소가 나타날 때까지 기다린다. 늦게 생긴 요소를 놓치지 않게 UI Automation 뿌리를 다시 잡는다.
function Wait-Named([string]$name, [switch]$Last) {
  $deadline = (Get-Date).AddSeconds(5)
  while (-not ($element = Find-Named $name -Last:$Last) -or -not $element.Current.IsEnabled) {
    if ((Get-Date) -gt $deadline) { throw "찾지 못했거나 누를 수 없다: $name" }
    Start-Sleep -Milliseconds 200
    $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
  }
  $element
}

# 요소 가운데를 마우스로 누른다. 'rclick:'은 오른쪽 단추, 'dclick:'은 왼쪽 단추 두 번, 'sclick:'은 Shift를 누른 채 왼쪽 단추, 'click:'은 왼쪽 단추 한 번이다.
function Invoke-MouseOn([string]$name, [string]$how) {
  $element = Wait-Named $name
  [CaptureApp]::Front($script:hwnd)
  $rect = $element.Current.BoundingRectangle
  [void][CaptureApp]::SetCursorPos([int]($rect.X + $rect.Width / 2), [int]($rect.Y + $rect.Height / 2))
  Start-Sleep -Milliseconds 200
  if ($how -eq 'rclick') { [CaptureApp]::RightClick() }
  elseif ($how -eq 'sclick') {
    # VK_SHIFT(0x10)를 누른 채 누르고 뗀다.
    [CaptureApp]::Key(0x10, $false, $false)
    [CaptureApp]::LeftClick()
    [CaptureApp]::Key(0x10, $false, $true)
  }
  elseif ($how -eq 'click') { [CaptureApp]::LeftClick() }
  else { [CaptureApp]::LeftClick(); [CaptureApp]::LeftClick() }
  "누름($how): $name"
  Start-Sleep -Milliseconds 400
}

# 요소가 나타날 때까지 기다렸다가 누른다.
function Invoke-Named([string]$name, [switch]$Last) {
  $element = Wait-Named $name -Last:$Last
  [CaptureApp]::Front($script:hwnd)
  $pattern = $null
  if ($element.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
    $pattern.Invoke()
    "누름: $name (UI Automation Invoke)"
  }
  else {
    $rect = $element.Current.BoundingRectangle
    [void][CaptureApp]::SetCursorPos([int]($rect.X + $rect.Width / 2), [int]($rect.Y + $rect.Height / 2))
    Start-Sleep -Milliseconds 200
    [CaptureApp]::LeftClick()
    "누름: $name (마우스)"
  }
  Start-Sleep -Milliseconds 400
}

# 키를 차례로 누르고 거꾸로 뗀다. 앱 창을 맨 앞으로 가져온 뒤 보낸다.
function Send-Keys([string]$combo) {
  $keys = @(Get-KeyCodes $combo)
  [CaptureApp]::Front($script:hwnd)
  Start-Sleep -Milliseconds 100
  # 앱이 맨 앞이 아니면 키가 다른 창으로 간다. 보내지 않고 실패한다.
  if ([CaptureApp]::GetForegroundWindow() -ne $script:hwnd) { throw "앱 창이 맨 앞이 아니라 키를 보내지 않았다: $combo" }
  foreach ($key in $keys) { [CaptureApp]::Key($key.Code, $key.Extended, $false) }
  [array]::Reverse($keys)
  foreach ($key in $keys) { [CaptureApp]::Key($key.Code, $key.Extended, $true) }
  "키: $combo"
  Start-Sleep -Milliseconds 400
}

# 다른 프로그램이 파일을 바꾼 것처럼 임시 설정 폴더 안의 파일 끝에 한 줄을 붙인다(#81). 인코딩과 상관없게 ASCII만 쓴다.
function Add-ExternalLine([string]$relative) {
  $path = Join-Path $configDir $relative
  if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "append 단계의 파일이 없다: $relative" }
  [IO.File]::AppendAllText($path, "-- changed by another program`n", [Text.Encoding]::ASCII)
  "덧붙임: $relative"
  Start-Sleep -Milliseconds 200
}

# 앱이 띄운 OS 저장 창(같은 프로세스의 대화상자 #32770)을 찾는다. UI Automation은 주인 창이 있는 대화상자를 주인(앱 창)
# 아래에 두기도 해서 바탕 화면의 자식과 앱 창 아래를 모두 본다.
function Find-SaveDialog {
  $byProcess = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ProcessIdProperty, $proc.Id)
  $isDialog = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ClassNameProperty, '#32770')
  $dialog = [Windows.Automation.AutomationElement]::RootElement.FindFirst([Windows.Automation.TreeScope]::Children,
    [Windows.Automation.AndCondition]::new($byProcess, $isDialog))
  if ($dialog) { return $dialog }
  [Windows.Automation.AutomationElement]::FromHandle($script:hwnd).FindFirst([Windows.Automation.TreeScope]::Children, $isDialog)
}

# 앱이 띄운 OS 저장 창에 경로를 넣고 [저장]을 누른다(#83). 파일 이름 칸은 자동화 ID 1001인 Edit 창, [저장] 단추는 ID 1인
# Button 창이다(Windows 공용 파일 대화상자). 둘 다 UI Automation 패턴이 없어 창 메시지로 바꾸고 누른다. 저장 창이 닫힐 때까지
# 기다린다.
function Save-InDialog([string]$path) {
  $deadline = (Get-Date).AddSeconds(10)
  while (-not ($dialog = Find-SaveDialog)) {
    if ((Get-Date) -gt $deadline) { throw '저장 창이 뜨지 않았다' }
    Start-Sleep -Milliseconds 200
  }
  $control = {
    param($id, $class)
    [Windows.Automation.AndCondition]::new(
      [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::AutomationIdProperty, $id),
      [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ClassNameProperty, $class))
  }
  $deadline = (Get-Date).AddSeconds(5)
  while (-not ($box = $dialog.FindFirst([Windows.Automation.TreeScope]::Descendants, (& $control '1001' 'Edit')))) {
    if ((Get-Date) -gt $deadline) {
      foreach ($element in $dialog.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)) {
        $c = $element.Current
        "  {0}`t{1}`t{2}`t{3}" -f $c.ControlType.ProgrammaticName, $c.AutomationId, $c.Name, $c.ClassName
      }
      throw '저장 창의 파일 이름 칸(1001)을 찾지 못했다'
    }
    Start-Sleep -Milliseconds 200
  }
  [CaptureApp]::SetText([IntPtr]$box.Current.NativeWindowHandle, $path)
  $save = $dialog.FindFirst([Windows.Automation.TreeScope]::Descendants, (& $control '1' 'Button'))
  if (-not $save) { throw '저장 창의 [저장] 단추(1)를 찾지 못했다' }
  [CaptureApp]::Click([IntPtr]$save.Current.NativeWindowHandle)
  $deadline = (Get-Date).AddSeconds(10)
  while (Find-SaveDialog) {
    if ((Get-Date) -gt $deadline) { throw '저장 창이 닫히지 않았다' }
    Start-Sleep -Milliseconds 200
  }
  "저장 창: $path"
  Start-Sleep -Milliseconds 400
}

# 이름에 $text가 든 요소가 나타날 때까지 기다린다(#83). 늦게 생긴 요소를 놓치지 않게 UI Automation 뿌리를 다시 잡는다.
function Wait-Text([string]$text) {
  $deadline = (Get-Date).AddSeconds(180)
  while ($true) {
    $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
    $all = $script:root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
    $hit = $all | Where-Object { try { $_.Current.Name.Contains($text) } catch { $false } } | Select-Object -First 1
    if ($hit) { "나타남: $($hit.Current.Name)"; return }
    if ((Get-Date) -gt $deadline) { throw "180초 안에 나타나지 않았다: $text" }
    Start-Sleep -Milliseconds 500
  }
}

function Save-Elements([string]$path) {
  $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
  $all = $script:root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
  $lines = foreach ($element in $all) {
    $current = $element.Current
    if (-not $current.Name) { continue }
    $r = $current.BoundingRectangle
    # 다른 요소에 가려 잘린 요소는 사각형이 비어 있다(Rect.Empty의 위치는 무한대라 정수로 바꿀 수 없다).
    $where = if ($r.IsEmpty) { '화면 밖' } else { '{0},{1},{2},{3}' -f [int]$r.X, [int]$r.Y, [int]$r.Width, [int]$r.Height }
    "{0}`t{1}`t{2}" -f $current.ControlType.ProgrammaticName, $current.Name, $where
  }
  $lines | Set-Content $path -Encoding utf8
}

# ---- 앱 띄우기(check_ime.ps1과 같다)
$psi = [Diagnostics.ProcessStartInfo]::new($exePath)
$psi.UseShellExecute = $false
foreach ($var in 'DADB_STARTUP_PROBE', 'DADB_SCROLL_PROBE', 'DADB_CANCEL_PROBE', 'DADB_PROBE_CONNECT', 'DADB_PROBE_PASSWORD', 'DADB_PROBE_TLS', 'DADB_PROBE_DRIVER', 'DADB_PROBE_THEME') {
  $psi.Environment.Remove($var) | Out-Null
}
if ($Theme -ne 'os') { $psi.Environment['DADB_PROBE_THEME'] = $Theme }
$psi.Environment['DADB_PROBE_LANGUAGE'] = $Language
if ($Connect) {
  $psi.Environment['DADB_PROBE_CONNECT'] = $Connect
  $psi.Environment['DADB_PROBE_PASSWORD'] = $Password
  $psi.Environment['DADB_PROBE_TLS'] = $Tls
  if ($Driver) { $psi.Environment['DADB_PROBE_DRIVER'] = $Driver }
}
$configDir = Join-Path $outDir 'config'
New-Item -ItemType Directory -Force $configDir | Out-Null
if ($seedPath) {
  Get-ChildItem -LiteralPath $seedPath | Copy-Item -Destination $configDir -Recurse -Force
  foreach ($toml in Get-ChildItem -LiteralPath $configDir -Filter '*.toml' -Recurse -File) {
    $text = [IO.File]::ReadAllText($toml.FullName).Replace('{{CONFIG_DIR}}', $configDir)
    [IO.File]::WriteAllText($toml.FullName, $text, [Text.UTF8Encoding]::new($false))
  }
}
$psi.Environment['DADB_CONFIG_DIR'] = $configDir
$psi.Environment['DADB_DBEAVER_DIR'] = if ($dbeaverPath) { $dbeaverPath } else { Join-Path $outDir 'dbeaver' }
$psi.Environment['DADB_NO_ERROR_BOX'] = '1'
$proc = [Diagnostics.Process]::Start($psi)
try {
  $deadline = (Get-Date).AddSeconds(20)
  while ($proc.MainWindowHandle -eq [IntPtr]::Zero) {
    if ($proc.HasExited) { throw "앱이 창을 열지 못하고 끝났다(종료 코드 $($proc.ExitCode))" }
    if ((Get-Date) -gt $deadline) { throw '앱 창이 뜨지 않았다' }
    Start-Sleep -Milliseconds 200
    $proc.Refresh()
  }
  $script:hwnd = $proc.MainWindowHandle
  # SWP_NOZORDER(0x4) | SWP_SHOWWINDOW(0x40)
  [void][CaptureApp]::SetWindowPos($script:hwnd, [IntPtr]::Zero, 0, 0, $Width, $Height, 0x44)
  [CaptureApp]::Front($script:hwnd)
  Start-Sleep -Milliseconds 500
  $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
  if ($Connect) {
    $deadline = (Get-Date).AddSeconds(20)
    # 측정 연결의 이름과 연결됨 점의 접근성 이름(crates/app/src/connection_panel.rs)
    $connected = $Language -eq 'en' ? 'Measurement connected' : '측정 연결 연결됨'
    while (-not (Find-Named $connected)) {
      if ((Get-Date) -gt $deadline) { throw '20초 안에 측정 연결이 연결되지 않았다' }
      Start-Sleep -Milliseconds 250
      $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
    }
    '연결됨: 측정 연결'
  }
  foreach ($step in $steps) {
    if ($step.StartsWith('key:')) { Send-Keys $step.Substring(4) }
    elseif ($step.StartsWith('wait:')) { Start-Sleep -Milliseconds ([int]$step.Substring(5)) }
    elseif ($step.StartsWith('append:')) { Add-ExternalLine $step.Substring(7) }
    elseif ($step.StartsWith('rclick:')) { Invoke-MouseOn $step.Substring(7) 'rclick' }
    elseif ($step.StartsWith('dclick:')) { Invoke-MouseOn $step.Substring(7) 'dclick' }
    elseif ($step.StartsWith('sclick:')) { Invoke-MouseOn $step.Substring(7) 'sclick' }
    elseif ($step.StartsWith('click:')) { Invoke-MouseOn $step.Substring(6) 'click' }
    elseif ($step.StartsWith('last:')) { Invoke-Named $step.Substring(5) -Last }
    elseif ($step -eq 'clipboard') { "클립보드: $(Get-Clipboard -Raw)" }
    elseif ($step.StartsWith('save:')) { Save-InDialog $step.Substring(5) }
    elseif ($step.StartsWith('until:')) { Wait-Text $step.Substring(6) }
    else { Invoke-Named $step }
  }
  Start-Sleep -Seconds $WaitSeconds

  $png = Join-Path $outDir "$Name.png"
  $bmp = [CaptureApp]::Window($script:hwnd)
  $colors = [CaptureApp]::Colors($bmp)
  if ($colors -lt 100) {
    $bmp.Dispose()
    "앱 창 찍기가 비어 있어(색 $colors개) 화면 전체를 찍는다"
    Add-Type -AssemblyName System.Windows.Forms
    $bmp = [CaptureApp]::Screen([Windows.Forms.Screen]::PrimaryScreen.Bounds)
  }
  "찍음: $($bmp.Width)x$($bmp.Height), 색 $([CaptureApp]::Colors($bmp))개 이상"
  # 찍을 때의 메모리(measure_memory.ps1의 판정 값과 같은 Private Bytes). 창을 연 상태를 한 번 볼 때 쓴다(#64).
  $proc.Refresh()
  "메모리: Private Bytes {0:N1} MB" -f ($proc.PrivateMemorySize64 / 1MB)
  $bmp.Save($png, [Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  Save-Elements (Join-Path $outDir 'elements.txt')
}
finally {
  # 끝난 것을 본 뒤에 지운다. 도는 앱이 잡은 파일은 지워지지 않고 남는다.
  if (-not $proc.HasExited) { $proc.Kill() }
  if (-not $proc.WaitForExit(10000)) { '경고: 앱이 10초 안에 끝나지 않았다' }
  Remove-Item $configDir -Recurse -Force -ErrorAction SilentlyContinue
}
$png
