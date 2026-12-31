#Requires -Version 7.0
<#
.SYNOPSIS
설치 파일로 설치, 실행, 덮어 설치, 제거를 해 보고 하나씩 판정한다(mydocs/manual/windows_package.md).

.DESCRIPTION
자식 세션에서 돌린다. 원래 세션에서 직접 돌리면 앱과 설치 창이 사용자 화면에 뜬다.
  pwsh scripts/package.ps1
  pwsh scripts/run_in_child.ps1 scripts/check_package.ps1

임시 폴더(한글과 빈칸이 든 이름)에 설치하고, 앱은 빈 임시 설정 폴더(DADB_CONFIG_DIR)로 띄운다. 사용자의 설정 폴더와 저장한 비밀번호는
읽어서 그대로인지만 견준다. DA-DB가 이미 설치되어 있으면 그 설치를 건드리게 되므로 시작하지 않는다.

설치 창과 "앱이 떠 있다"는 안내는 target/screen/<시각>/에 찍는다. 모두 통과하면 0으로 끝난다.
#>
param(
  # 비우면 target/package/에서 찾는다.
  [string]$Setup = ''
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
Add-Type -AssemblyName System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type -Namespace Dadb -Name PackageCheck -MemberDefinition '[DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);
[DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out System.Drawing.Rectangle edges);' -ReferencedAssemblies System.Drawing.Primitives
if ([Dadb.PackageCheck]::GetSystemMetrics(0x1000) -eq 0) { throw '자식 세션에서 돌린다: pwsh scripts/run_in_child.ps1 scripts/check_package.ps1' }
[void][Dadb.PackageCheck]::SetProcessDPIAware()

if (-not $Setup) {
  $found = @(Get-ChildItem (Join-Path $root 'target/package') -Filter 'DA-DB-*-setup.exe' -ErrorAction SilentlyContinue)
  if ($found.Count -ne 1) { throw "target/package에 설치 파일이 하나 있어야 한다($($found.Count)개). 먼저 pwsh scripts/package.ps1" }
  $Setup = $found[0].FullName
}
$Setup = (Resolve-Path $Setup).Path

$UninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{7C2E1B5A-3F0D-4B8E-9A54-D1C6A8E0F273}_is1'
$Shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) 'DA-DB.lnk'
$DesktopShortcut = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'DA-DB.lnk'
# 앱이 떠 있을 때의 안내. 설치 프로그램은 Windows 표시 언어로 뜬다(#152).
$CloseFirstEnglish = '(?s)DA-DB.*close all instances'
$Korean = (Get-UICulture).Name -like 'ko*'
$CloseFirst = $Korean ? '(?s)DA-DB.*모든 인스턴스를 닫' : $CloseFirstEnglish
foreach ($path in $UninstallKey, $Shortcut, $DesktopShortcut) { if (Test-Path $path) { throw "이미 설치된 DA-DB가 있다: $path" } }

$failed = 0
function Assert-That([bool]$ok, [string]$name, [string]$detail = '') {
  if (-not $ok) { $script:failed++ }
  '{0} {1}{2}' -f ($ok ? '통과' : '실패'), $name, ($ok -or -not $detail ? '' : ": $detail")
}

# 사용자의 설정 폴더와 저장한 비밀번호의 지문. 이름과 내용은 출력하지 않는다.
function Get-UserState {
  $files = Get-ChildItem (Join-Path $env:APPDATA 'DA-DB') -Recurse -File -Force -ErrorAction SilentlyContinue |
    ForEach-Object { "$($_.FullName)|$($_.Length)|$($_.LastWriteTimeUtc.Ticks)" } | Sort-Object
  $keys = cmdkey /list | Select-String -Pattern 'da-?db' | ForEach-Object { $_.Line.Trim() } | Sort-Object
  (@($files) + @($keys)) -join "`n"
}

function Invoke-Program([string]$path, [string[]]$arguments, [int]$seconds = 60) {
  $process = Start-Process $path -ArgumentList $arguments -PassThru
  if (-not $process.WaitForExit($seconds * 1000)) { $process.Kill($true); throw "$(Split-Path $path -Leaf)이(가) ${seconds}초 안에 끝나지 않았다" }
  $process.ExitCode
}

function Wait-Until([scriptblock]$test, [int]$seconds = 30) {
  for ($i = 0; $i -lt $seconds * 10; $i++) { if (& $test) { return $true }; Start-Sleep -Milliseconds 100 }
  $false
}

$shots = Join-Path $root "target/screen/$(Get-Date -Format 'yyyyMMdd-HHmmss')"
# 그 창만 찍는다. 자식 세션에는 다른 프로그램의 창이 위에 떠 있을 수 있다.
function Save-Shot([IntPtr]$window, [string]$name) {
  New-Item -ItemType Directory -Force $shots | Out-Null
  # GetWindowRect는 왼쪽, 위, 오른쪽, 아래를 준다. Rectangle의 너비와 높이 자리에 오른쪽과 아래가 들어온다.
  $edges = [Drawing.Rectangle]::Empty
  [void][Dadb.PackageCheck]::GetWindowRect($window, [ref]$edges)
  $bitmap = [Drawing.Bitmap]::new($edges.Width - $edges.X, $edges.Height - $edges.Y)
  $graphics = [Drawing.Graphics]::FromImage($bitmap)
  $dc = $graphics.GetHdc()
  try { [void][Dadb.PackageCheck]::PrintWindow($window, $dc, 2) } finally { $graphics.ReleaseHdc($dc); $graphics.Dispose() }
  $bitmap.Save((Join-Path $shots "$name.png"))
  $bitmap.Dispose()
}

# 창이 보이게 띄우고, 뜬 창의 글을 돌려준다. 찍은 뒤 아무 단추도 누르지 않고 끝낸다.
function Save-Window([string]$path, [string[]]$arguments, [string]$name) {
  $before = @(Get-Process | ForEach-Object Id)
  Start-Process $path -ArgumentList $arguments | Out-Null
  $mine = { Get-Process | Where-Object { $_.Id -notin $before -and $_.SessionId -eq (Get-Process -Id $PID).SessionId -and ($_.ProcessName -like 'DA-DB-*' -or $_.ProcessName -like '*unins*' -or $_.ProcessName -like '_iu*') } }
  $windows = { & $mine | ForEach-Object MainWindowHandle | Where-Object { $_ -ne 0 } }
  try {
    [void](Wait-Until { @(& $windows).Count -gt 0 } 20)
    Start-Sleep -Milliseconds 700
    $texts = foreach ($handle in & $windows) {
      Save-Shot $handle $name
      [Windows.Automation.AutomationElement]::FromHandle($handle).FindAll('Subtree', [Windows.Automation.Condition]::TrueCondition) | ForEach-Object { $_.Current.Name }
    }
  } finally { & $mine | Stop-Process -Force -ErrorAction SilentlyContinue }
  $texts -join ' '
}

$work = Join-Path ([IO.Path]::GetTempPath()) "dadb 설치 시험 $([guid]::NewGuid().ToString('N').Substring(0, 8))"
$dir = Join-Path $work '설치한 곳'
$config = Join-Path $work '설정'
New-Item -ItemType Directory $config | Out-Null
$exe = Join-Path $dir 'DA-DB.exe'
$uninstaller = Join-Path $dir 'unins000.exe'
$quiet = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'
$install = $quiet + "/DIR=`"$dir`""
$userState = Get-UserState
$app = $null
try {
  $text = Save-Window $Setup @("/DIR=`"$dir`"") 'setup'
  Assert-That ($text -match ($Korean ? '설치' : 'Setup') -and $text.Contains($dir)) '설치 창이 Windows 표시 언어로 뜬다' $text
  Assert-That (-not (Test-Path $exe)) '창만 띄우고 끝내면 아무것도 설치하지 않는다'

  $code = Invoke-Program $Setup $install
  Assert-That ($code -eq 0 -and (Test-Path $exe)) '설치한다(관리자 권한 없이, 한글과 빈칸이 든 폴더)' "종료 코드 $code"
  foreach ($text in @('LICENSE.txt', 'LICENSE', '라이선스'), @('THIRD-PARTY-NOTICES.txt', 'packaging/THIRD-PARTY-NOTICES.txt', '제3자 고지')) {
    $installed = Get-FileHash (Join-Path $dir $text[0]) -ErrorAction SilentlyContinue
    Assert-That (${installed}?.Hash -eq (Get-FileHash (Join-Path $root $text[1])).Hash) "$($text[2])가 저장소의 것과 같게 설치된다"
  }
  $duckdb = & (Join-Path $PSScriptRoot 'fetch_duckdb.ps1') -Platform windows-amd64
  Assert-That ((Get-FileHash (Join-Path $dir 'duckdb.dll') -ErrorAction SilentlyContinue)?.Hash -eq (Get-FileHash $duckdb).Hash) 'DuckDB 엔진이 실행 파일 옆에 설치된다'
  $entry = Get-ItemProperty $UninstallKey -ErrorAction SilentlyContinue
  $version = (Get-Item $exe).VersionInfo.ProductVersion
  Assert-That ($entry -and $entry.DisplayName -eq 'DA-DB' -and $entry.DisplayVersion -eq $version) '설치된 앱 목록에 이름과 버전이 있다'
  $target = (Test-Path $Shortcut) ? (New-Object -ComObject WScript.Shell).CreateShortcut($Shortcut).TargetPath : ''
  Assert-That ($target -eq $exe) '시작 메뉴 바로 가기가 설치한 앱을 가리킨다' $target
  Assert-That (-not (Test-Path $DesktopShortcut)) '바탕 화면 바로 가기는 고르지 않으면 만들지 않는다'

  $start = [Diagnostics.ProcessStartInfo]::new($exe)
  $start.Environment['DADB_CONFIG_DIR'] = $config
  $watch = [Diagnostics.Stopwatch]::StartNew()
  $app = [Diagnostics.Process]::Start($start)
  $shown = Wait-Until { $app.Refresh(); $app.MainWindowHandle -ne 0 } 30
  Assert-That $shown '설치한 앱이 뜬다'
  "참고 설치한 뒤 처음 실행에서 창이 뜰 때까지: $($watch.ElapsedMilliseconds) ms"
  Start-Sleep -Seconds 2

  $stamp = (Get-Item $exe).LastWriteTimeUtc
  $code = Invoke-Program $Setup $install
  $app.Refresh()
  Assert-That ($code -ne 0 -and -not $app.HasExited -and (Get-Item $exe).LastWriteTimeUtc -eq $stamp) '앱이 떠 있으면 덮어 설치하지 않고, 앱을 끝내지도 않는다' "종료 코드 $code"
  [void](Invoke-Program $uninstaller $quiet)
  Start-Sleep -Seconds 2
  $app.Refresh()
  Assert-That (-not $app.HasExited -and (Test-Path $exe) -and (Test-Path $UninstallKey)) '앱이 떠 있으면 제거하지 않는다'
  $text = Save-Window $Setup @("/DIR=`"$dir`"") 'setup-running'
  Assert-That ($text -match $CloseFirst) '앱이 떠 있을 때 설치하면 닫아 달라고 한다' $text
  $text = Save-Window $Setup @("/DIR=`"$dir`"", '/LANG=english') 'setup-running-en'
  Assert-That ($text -match $CloseFirstEnglish) '영어 설치 화면도 같은 안내를 한다' $text
  # /SILENT는 "제거하시겠습니까"만 건너뛴다. 사용자는 [예]를 누른 뒤에 이 안내를 본다.
  $text = Save-Window $uninstaller @('/SILENT') 'uninstall-running'
  Assert-That ($text -match $CloseFirst) '앱이 떠 있을 때 제거하면 닫아 달라고 한다' $text

  [void]$app.CloseMainWindow()
  Assert-That ($app.WaitForExit(10000)) '앱을 닫는다'
  $code = Invoke-Program $Setup $install
  $entries = @(Get-ChildItem (Split-Path $UninstallKey) | Where-Object { ($_ | Get-ItemProperty).PSObject.Properties['DisplayName']?.Value -eq 'DA-DB' })
  Assert-That ($code -eq 0 -and $entries.Count -eq 1 -and -not (Test-Path (Join-Path $dir 'unins001.exe'))) '앱을 닫으면 덮어 설치하고, 목록에 하나만 있다' "종료 코드 $code, 목록 $($entries.Count)개"

  $kept = @(Get-ChildItem $config -Recurse -File).Count
  [void](Invoke-Program $uninstaller $quiet)
  $gone = Wait-Until { -not (Test-Path $dir) -and -not (Test-Path $UninstallKey) -and -not (Test-Path $Shortcut) }
  Assert-That $gone '제거하면 설치 폴더, 앱 목록, 바로 가기가 없어진다'
  Assert-That (@(Get-ChildItem $config -Recurse -File).Count -eq $kept) '제거해도 앱의 설정 폴더는 남는다'
  Assert-That ((Get-UserState) -ceq $userState) '사용자의 설정 폴더와 저장한 비밀번호는 그대로다'
} finally {
  if ($app -and -not $app.HasExited) { $app.Kill(); [void]$app.WaitForExit(5000) }
  # 중간에 멈췄으면 이 시험이 설치한 것을 치운다.
  if (Test-Path $uninstaller) { [void](Invoke-Program $uninstaller $quiet); [void](Wait-Until { -not (Test-Path $uninstaller) }) }
  Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
"화면: $shots"
"실패 ${failed}개"
exit ($failed ? 1 : 0)
