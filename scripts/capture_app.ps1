#Requires -Version 7.0
<#
.SYNOPSIS
앱을 띄워 이름으로 요소를 차례로 누른 뒤 앱 창을 PNG로 찍는다. UI를 고친 뒤 화면을 확인할 때 쓴다(mydocs/manual/child_session.md).

.DESCRIPTION
자식 세션에서 돌리는 것을 전제로 한다. 원래 세션에서 직접 돌리면 앱 창이 사용자 화면에 뜬다.
  cargo build --release -p dadb-app
  pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Invoke '+ 새 연결' -Name dialog

앱은 빈 임시 설정 폴더(DADB_CONFIG_DIR)로 띄워 사용자의 연결 목록을 읽거나 쓰지 않는다. -Connect를 주면 측정 모드 연결
(DADB_PROBE_CONNECT)로 띄우고 연결 패널의 측정 연결 행이 '● 측정 연결'이 될 때까지 기다린다. 비밀번호는 앱의 환경변수에만 넣는다.

순서
1. 앱 창을 -Width x -Height로 맞추고 맨 앞으로 가져온다.
2. -Invoke의 이름(UI Automation 접근성 이름)을 차례로 누른다. InvokePattern이 있으면 그것으로, 없으면 가운데를 마우스로 누른다.
   요소가 5초 안에 나타나지 않으면 이름을 밝히고 실패한다. -File로는 배열 인자를 넘길 수 없어 '|'로도 나눈다('+ 새 연결|TLS').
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
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Name connected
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
  [ValidateSet('disable', 'prefer', 'require', 'verify-full')] [string]$Tls = 'disable'
)
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path $PSScriptRoot -Parent
$exePath = if ($PSBoundParameters.ContainsKey('Exe')) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Exe) } else { Join-Path $repoRoot $Exe }
if (-not (Test-Path $exePath)) { throw "실행 파일이 없다: $exePath (먼저 cargo build --release -p dadb-app)" }
$steps = @($Invoke | ForEach-Object { $_ -split '\|' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
$outDir = Join-Path $repoRoot ("target/screen/" + (Get-Date -Format 'yyyyMMdd-HHmmss'))
New-Item -ItemType Directory -Force $outDir | Out-Null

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
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, uint dx, uint dy, uint data, IntPtr extra);
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
    public static void LeftClick() { mouse_event(2, 0, 0, 0, IntPtr.Zero); mouse_event(4, 0, 0, 0, IntPtr.Zero); }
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

function Find-Named([string]$name) {
  $condition = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $name)
  $script:root.FindFirst([Windows.Automation.TreeScope]::Descendants, $condition)
}

# 요소가 나타날 때까지 기다렸다가 누른다. 늦게 생긴 요소를 놓치지 않게 UI Automation 뿌리를 다시 잡는다.
function Invoke-Named([string]$name) {
  $deadline = (Get-Date).AddSeconds(5)
  while (-not ($element = Find-Named $name) -or -not $element.Current.IsEnabled) {
    if ((Get-Date) -gt $deadline) { throw "찾지 못했거나 누를 수 없다: $name" }
    Start-Sleep -Milliseconds 200
    $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
  }
  [CaptureApp]::Front($script:hwnd)
  $pattern = $null
  if ($element.TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
    $pattern.Invoke()
    "누름: $name (UI Automation Invoke)"
  }
  else {
    $rect = $element.Current.BoundingRectangle
    [void][CaptureApp]::SetCursorPos([int]($rect.X + $rect.Width / 2), [int]($rect.Y + $rect.Height / 2))
    [CaptureApp]::LeftClick()
    "누름: $name (마우스)"
  }
  Start-Sleep -Milliseconds 400
}

function Save-Elements([string]$path) {
  $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
  $all = $script:root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
  $lines = foreach ($element in $all) {
    $current = $element.Current
    if (-not $current.Name) { continue }
    $r = $current.BoundingRectangle
    "{0}`t{1}`t{2},{3},{4},{5}" -f $current.ControlType.ProgrammaticName, $current.Name, [int]$r.X, [int]$r.Y, [int]$r.Width, [int]$r.Height
  }
  $lines | Set-Content $path -Encoding utf8
}

# ---- 앱 띄우기(check_ime.ps1과 같다)
$psi = [Diagnostics.ProcessStartInfo]::new($exePath)
$psi.UseShellExecute = $false
foreach ($var in 'DADB_STARTUP_PROBE', 'DADB_SCROLL_PROBE', 'DADB_CANCEL_PROBE', 'DADB_PROBE_CONNECT', 'DADB_PROBE_PASSWORD', 'DADB_PROBE_TLS') {
  $psi.Environment.Remove($var) | Out-Null
}
if ($Connect) {
  $psi.Environment['DADB_PROBE_CONNECT'] = $Connect
  $psi.Environment['DADB_PROBE_PASSWORD'] = $Password
  $psi.Environment['DADB_PROBE_TLS'] = $Tls
}
$configDir = Join-Path $outDir 'config'
New-Item -ItemType Directory -Force $configDir | Out-Null
$psi.Environment['DADB_CONFIG_DIR'] = $configDir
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
    while (-not (Find-Named '● 측정 연결')) {
      if ((Get-Date) -gt $deadline) { throw '20초 안에 측정 연결이 연결되지 않았다' }
      Start-Sleep -Milliseconds 250
      $script:root = [Windows.Automation.AutomationElement]::FromHandle($script:hwnd)
    }
    '연결됨: 측정 연결'
  }
  foreach ($step in $steps) { Invoke-Named $step }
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
  $bmp.Save($png, [Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  Save-Elements (Join-Path $outDir 'elements.txt')
}
finally {
  if (-not $proc.HasExited) { $proc.Kill() }
  Remove-Item $configDir -Recurse -Force -ErrorAction SilentlyContinue
}
$png
