#Requires -Version 7.0
<#
.SYNOPSIS
측정 스크립트(measure_*.ps1, analyze_scroll.ps1)의 시험. 앱을 띄우지 않는다.

.DESCRIPTION
판정하는 함수는 대상 스크립트에서 꺼내 부르고, 전체 흐름은 가짜 앱(fake_app.rs, rustc로 빌드)으로 돌린다.
성능 카운터를 쓰는 전체 흐름은 Windows에서만 돌린다. Linux(CI)에서는 나머지만 돈다.

.EXAMPLE
pwsh scripts/tests/test_measure.ps1
#>
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'assert.ps1')
$work = Join-Path ([IO.Path]::GetTempPath()) "dadb_test_$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory $work | Out-Null
# 측정 스크립트는 결과를 저장소의 target/measure에 둔다. 가짜 결과가 진짜 사이에 섞이지 않게 임시 폴더에 복사한 것을 돌린다.
$scripts = Join-Path $work 'repo/scripts'
Copy-Item (Split-Path $PSScriptRoot -Parent) $scripts -Recurse
$scroll = Join-Path $scripts 'measure_scroll.ps1'
$analyze = Join-Path $scripts 'analyze_scroll.ps1'

# 스크립트를 새 pwsh로 돌리고 출력(에러 포함)을 글 하나로 돌려준다. 종료 코드는 $LASTEXITCODE에 남는다.
function Invoke-Script([string]$path, [string[]]$arguments) {
  (& (Get-Process -Id $PID).Path -NoProfile -NonInteractive -File $path @arguments 2>&1 | Out-String -Width 4000)
}

try {
  # ---- 무효 이유와 다시 재기
  . ([scriptblock]::Create((Get-ScriptFunction $scroll @('New-InvalidReason', 'Get-RetryDecision', 'Get-InvalidReasons', 'Get-OtherCpuPercent', 'Test-SessionLocked'))))
  $Checked = @('S0', 'S1', 'S1b', 'S2', 'T2')
  $OtherCpuLimit = 150
  $SettleMs = 1900
  $expected = [pscustomobject]@{ Scenarios = 'S1,S2'; Throttle = 'default/default'; Sql = 'default'; Panel = '-'; Skim = 'on'; Mmcss = 'off'; Priority = 'Normal'; Affinity = $null; Tolerant = $false }
  function New-Run([hashtable]$change = @{}, [hashtable]$fields = @{}) {
    $run = @{
      Failure = $null; Done = $true; Locked = $false; OtherCpu = 10; SampledAfterMs = 300
      Fields = @{ active = 'true'; scenarios = 'S1,S2'; throttle = 'default/default'; sql = 'default'; panel = '-' }
      Condition = [pscustomobject]@{ Priority = 'Normal'; Affinity = 0xFF }
      Stats = @([pscustomobject]@{ Scenario = 'S1'; Frames = 10; Unmeasured = 0 }, [pscustomobject]@{ Scenario = 'S2'; Frames = 10; Unmeasured = 0 })
    }
    foreach ($key in $change.Keys) { $run[$key] = $change[$key] }
    foreach ($key in $fields.Keys) { $run.Fields[$key] = $fields[$key] }
    [pscustomobject]$run
  }
  function Get-Judged($run, $want = $expected) {
    $reasons = @(Get-InvalidReasons $run $want)
    @((Get-RetryDecision $reasons), ($reasons.Text -join '; '))
  }
  Assert-Equal (Get-Judged (New-Run)) @('valid', '') '조건을 다 지킨 회는 유효하다'
  Assert-Equal (Get-Judged (New-Run @{} @{ active = 'false' })) @('retry', '창 비활성') '창이 비활성이면 다시 잰다'
  Assert-Equal (Get-Judged (New-Run @{ OtherCpu = 200 })) @('retry', '다른 프로세스 CPU 200%(150% 넘음)') '다른 프로세스가 바쁘면 다시 잰다'
  Assert-Equal (Get-Judged (New-Run @{ SampledAfterMs = 2500; OtherCpu = $null })) @('retry', '다른 프로세스 CPU의 첫 표본이 늦음(2500 ms)') '첫 표본이 시나리오와 겹치면 다시 잰다'
  Assert-Equal (Get-Judged (New-Run @{ Failure = '앱이 실패했다(종료 코드 3)'; Done = $false })) @('stop', '앱이 실패했다(종료 코드 3)') '앱이 실패하면 그 까닭만 남기고 멈춘다'
  Assert-Equal (Get-Judged (New-Run @{} @{ throttle = '-' })) @('valid', '') '전원 제한을 다시 읽지 못해도 끄라고 하지 않았으면 유효하다'
  $noThrottle = $expected.PSObject.Copy(); $noThrottle.Throttle = 'off/off'
  Assert-Equal (Get-Judged (New-Run @{} @{ throttle = '-' }) $noThrottle)[0] 'stop' '끄라고 했는데 확인하지 못하면 무효다'
  Assert-Equal (Get-Judged (New-Run @{} @{ scenarios = 's1,S2' }))[0] 'stop' '시나리오 이름은 대소문자까지 견준다'
  Assert-Equal (Get-Judged (New-Run @{} @{ skim = 'off' })) @('stop', '자리만 그리기가 요청과 다름(요청 on, 기록 off)') '자리만 그리기가 요청과 다르면 무효다'
  $noSkim = $expected.PSObject.Copy(); $noSkim.Skim = 'off'
  Assert-Equal (Get-Judged (New-Run) $noSkim) @('valid', '') 'skim이 없는 앞 빌드는 늘 글자를 그려, 어느 쪽을 요청해도 유효하다'
  $mmcss = $expected.PSObject.Copy(); $mmcss.Mmcss = 'on'
  Assert-Equal (Get-Judged (New-Run @{} @{ mmcss = 'on' }) $mmcss) @('valid', '') '멀티미디어 작업에 넣은 회는 유효하다'
  Assert-Equal (Get-Judged (New-Run @{} @{ mmcss = '-' }) $mmcss) @('stop', '멀티미디어 작업이 요청과 다름(요청 on, 기록 -)') '멀티미디어 작업에 넣지 못하면 무효다'
  Assert-Equal (Get-Judged (New-Run) $mmcss)[0] 'stop' '멀티미디어 작업을 모르는 앞 빌드는 넣으라고 하면 무효다'
  $slow = @([pscustomobject]@{ Scenario = 'S1'; Frames = 10; Unmeasured = 2 }, [pscustomobject]@{ Scenario = 'S2'; Frames = 10; Unmeasured = 0 })
  Assert-Equal (Get-Judged (New-Run @{ Stats = $slow; OtherCpu = 200 }))[0] 'stop' '느린 회와 함께 오는 이유가 있으면 다시 재지 않는다'

  $tolerant = $expected.PSObject.Copy(); $tolerant.Tolerant = $true
  Assert-Equal (Get-Judged (New-Run @{ Stats = $slow; OtherCpu = 200; SampledAfterMs = 2500 }) $tolerant)[0] 'valid' '자식 세션에서는 부하와 못 잰 프레임으로 무효로 하지 않는다'

  # ---- 비교
  $compare = Join-Path $scripts 'compare_perf.ps1'
  . ([scriptblock]::Create((Get-ScriptFunction $compare @('Get-Median', 'Compare-Values'))))
  Assert-Equal (Compare-Values @(10, 11, 12) @(10.2, 11.4, 12)) '같다' '5% 안이면 같다'
  Assert-Equal (Compare-Values @(10, 11, 12) @(9, 11.5, 12.5)) '같다' '5%까지는 나빠진 것이 아니다'
  Assert-Equal (Compare-Values @(10, 11, 12) @(11.9, 12.5, 14)) '더 잰다' '5%를 넘지만 범위가 겹치면 정하지 않는다'
  Assert-Equal (Compare-Values @(10, 11, 12) @(12.1, 12.5, 14)) '나빠짐' '5%를 넘고 범위가 겹치지 않으면 나빠졌다'
  Assert-Equal (Compare-Values @(10, 11, 12) @(5, 6, 7)) '같다' '빨라진 것은 나빠진 것이 아니다'
  Assert-Equal (Compare-Values @(0, 0, 0) @(0, 0, 0)) '같다' '둘 다 0이면 같다'
  Assert-Equal (Compare-Values @(0, 0, 0) @(1, 2, 3)) '나빠짐' '없던 것이 생기면 나빠졌다'
  Assert-Equal (Compare-Values @(10) @()) '비교 불가' '한쪽 값이 없으면 견주지 않는다'

  # ---- 다른 프로세스 CPU
  function New-Snapshot([double]$stamp, [hashtable]$rows) {
    $cpu = @{}
    foreach ($key in $rows.Keys) { $cpu[$key] = [pscustomobject]@{ Id = [int]($key -split '/')[0]; Time = [double]$rows[$key] } }
    [pscustomobject]@{ Cpu = $cpu; Stamp = $stamp }
  }
  $before = New-Snapshot 0 @{ '10/1' = 500; '20/1' = 9000; '30/1' = 100 }
  Assert-Equal (Get-OtherCpuPercent $before (New-Snapshot 1000 @{ '10/1' = 900; '20/1' = 9100; '30/1' = 700 }) @(30)) 50.0 '측정 앱을 뺀 나머지가 쓴 CPU를 더한다'
  # 20번 프로세스가 끝나고 새 프로세스가 같은 번호를 받았다. 새 프로세스가 쓴 200은 앞 프로세스의 9000과 견주지 않는다.
  Assert-Equal (Get-OtherCpuPercent $before (New-Snapshot 1000 @{ '10/1' = 500; '20/7' = 200; '30/1' = 100 }) @(30)) 20.0 'pid가 다시 쓰이면 새 프로세스로 센다'
  Assert-Equal (Get-OtherCpuPercent $null (New-Snapshot 1000 @{}) @()) $null '첫 표본이 없으면 모른다'

  # ---- 잠김
  $locks = @([pscustomobject]@{ SessionId = 5 })
  Assert-Equal (Test-SessionLocked -SessionId 2 -LogonUi $locks) $false '다른 세션이 잠긴 것은 보지 않는다'
  Assert-Equal (Test-SessionLocked -SessionId 5 -LogonUi $locks) $true '이 세션이 잠긴 것을 안다'

  # ---- 인자
  $connect = 'u@localhost:1/db'
  foreach ($case in @(@('s1', '소문자 시나리오'), @('S1,S1', '같은 시나리오 두 번'), @('S1,S2,S1', '떨어져 있는 같은 시나리오'))) {
    $text = Invoke-Script $scroll @('-Connect', $connect, '-Scenarios', $case[0], '-Exe', 'no-such-file.exe')
    Assert-Match $text 'Scenarios' "$($case[1]): 받지 않는다"
  }
  $text = Invoke-Script $scroll @('-Connect', $connect, '-Scenarios', 'S1,S1b,S0', '-Exe', 'no-such-file.exe')
  Assert-Match $text '실행 파일이 없다' 'S1과 S1b는 다른 시나리오다'

  # ---- 분석
  function New-ResultFile([string]$name, [string[]]$records, [string[]]$tail = @(), [string]$active = 'true') {
    $header = "# frame-probe v4 active=$active scenarios=S1 cycles_per_us=- cycles_per_us_end=- journal_lost=0 throttle=default/default sql=default panel=-"
    $path = Join-Path $work $name
    @('loaded 10', $header) + $records + @('done', '# condition priority=Normal affinity=0xFF') + $tail | Set-Content $path -Encoding utf8NoBOM
    $path
  }
  # 앞의 100프레임은 5 ms에 폴트 5개(1 ms에 하나). 그다음 하나는 20 ms에 폴트 20개(같은 비율), 하나는 20 ms에 폴트 200개다.
  $records = @(1..100 | ForEach-Object { "S1`t5000`t4000`t0`t1000`t1000`t1000`t4800`t5`t$($_ * 16667)`t0" })
  $records += "S1`t20000`t19000`t0`t1000`t1000`t1000`t19500`t20`t1700000`t0"
  $records += "S1`t20000`t19000`t0`t1000`t1000`t1000`t19500`t200`t1800000`t0"
  $valid = New-ResultFile 'valid.txt' $records
  $invalid = New-ResultFile 'invalid.txt' $records @('# invalid 창 비활성; 다른 프로세스 CPU 200%(150% 넘음)') 'false'
  $text = Invoke-Script $analyze @('-Path', "$valid,$invalid")
  Assert-Match $text 'invalid\.txt: 제외\(.*무효: 창 비활성; 다른 프로세스' '무효로 적힌 파일은 이유를 보이고 뺀다'
  Assert-Match $text 'S1: 회 1, 프레임 102 ' '무효인 파일은 요약에 들지 않는다'
  Assert-Match $text '튄 프레임 2 .*폴트 몰림 1,' '폴트 몰림은 프레임 길이로 나눠 본다'
  Assert-Match (Invoke-Script $analyze @('-Path', "$valid,$invalid", '-IncludeInvalid')) 'S1: 회 2, 프레임 204 ' '-IncludeInvalid는 무효인 파일도 넣는다'
  $skims = foreach ($skim in 'on', 'off') {
    $path = Join-Path $work "skim_$skim.txt"
    (Get-Content $valid) -replace '^# frame-probe v4 (.*)$', "# frame-probe v5 `$1 skim=$skim" | Set-Content $path -Encoding utf8NoBOM
    $path
  }
  $text = Invoke-Script $analyze @('-Path', (@($valid) + $skims -join ','))
  Assert-Equal ([regex]::Matches($text, 'S1: 회 1, 프레임 102 ').Count) 3 '자리만 그린 회, 글자를 그린 회, 앞 빌드로 잰 회를 합치지 않는다'

  $joined = Join-Path $work 'mmcss_on.txt'
  (Get-Content $skims[0]) -replace '^(# frame-probe v5 .*)$', '$1 mmcss=on' | Set-Content $joined -Encoding utf8NoBOM
  $left = Join-Path $work 'mmcss_off.txt'
  (Get-Content $skims[0]) -replace '^(# frame-probe v5 .*)$', '$1 mmcss=off' | Set-Content $left -Encoding utf8NoBOM
  $text = Invoke-Script $analyze @('-Path', "$($skims[0]),$left,$joined")
  Assert-Match $text 'S1: 회 2, 프레임 204 ' 'mmcss를 적지 않은 파일은 넣지 않고 잰 것이다'
  Assert-Match $text 'S1: 회 1, 프레임 102 ' '멀티미디어 작업에 넣고 잰 회는 따로 묶는다'

  if (-not $IsWindows) { Complete-Test }

  # ---- 가짜 앱으로 전체 흐름(Windows)
  $fake = Join-Path $work 'fake_app.exe'
  rustc --edition 2024 -o $fake (Join-Path $PSScriptRoot 'fake_app.rs')
  if ($LASTEXITCODE -ne 0) { throw '가짜 앱을 빌드하지 못했다' }
  $env:DADB_FAKE_COUNT = Join-Path $work 'count.txt'
  # 이 PC의 부하에 따라 결과가 달라지지 않게, 무효 이유를 보는 시험은 조사용이 아닌 시나리오에서 앱의 실패만 본다.
  function Invoke-Fake([string]$path, [string]$modes, [string[]]$arguments) {
    $env:DADB_FAKE_MODES = $modes
    Remove-Item $env:DADB_FAKE_COUNT -ErrorAction SilentlyContinue
    Invoke-Script $path (@('-Exe', $fake) + $arguments)
  }
  $text = Invoke-Fake $scroll 'ok,die' @('-Connect', $connect, '-Runs', '3', '-Scenarios', 'S0')
  Assert-Match $text '1회: .* 유효' '가짜 앱의 첫 회는 유효하다'
  Assert-Match $text '2회: .*무효\(앱이 (실패했다|도중에 끝났다)\(종료 코드 3\)\)' '앱이 죽은 회는 무효로 남는다'
  Assert-Match $text '종합 \(유효 1/3회, 시도 2회\)' '앱이 죽어도 앞에서 잰 회로 종합을 낸다'
  $text = Invoke-Fake $scroll 'ok,die_loaded' @('-Connect', $connect, '-Runs', '2')
  Assert-Match $text '종료 코드 3' '적재 뒤에 죽어도 이유를 남긴다'
  Assert-Match $text '판정 불가' '유효한 회가 모자라면 판정하지 않는다'
  $text = Invoke-Fake $scroll 'hang' @('-Connect', $connect, '-Runs', '2', '-TimeoutSeconds', '10')
  Assert-Match $text '무효\(10초 안에 끝나지 않았다\)' '시간을 넘긴 회는 무효로 남는다'
  Assert-Match $text '종합 \(유효 0/2회, 시도 1회\)' '유효한 회가 없어도 종합을 낸다'
  # 조사용 실행이라 부하로는 무효가 되지 않고, 비활성만 무효다. 비활성은 다시 잰다.
  $text = Invoke-Fake $scroll 'inactive,ok' @('-Connect', $connect, '-Runs', '1', '-Scenarios', 'S0')
  Assert-Match $text '종합 \(유효 1/1회, 시도 2회\)' '창이 비활성이던 회는 다시 잰다'
  $measureDir = [regex]::Match($text, '결과 파일: (.+)/scroll-\*-(\S+)-\*\.txt')
  $kept = Join-Path $measureDir.Groups[1].Value "scroll-default-$($measureDir.Groups[2].Value)-1.txt"
  Assert-Match ((Get-Content $kept) -join "`n") '(?m)^# invalid 창 비활성$' '무효 이유를 결과 파일에 적는다'
  Assert-Match ((Get-Content $kept) -join "`n") '(?m)^# background other_cpu_pct=\d+ sampled_after_ms=\d+$' '첫 표본이 걸린 시간을 적는다'

  $text = Invoke-Fake $scroll 'unmeasured' @('-Connect', $connect, '-Runs', '1', '-CompareOnly')
  Assert-Match $text '종합 \(유효 1/1회, 시도 1회\)' '견주기만 할 때는 못 잰 프레임이 있어도 유효하다'
  Assert-Match $text '판정 안 함' '견주기만 할 때는 목표로 판정하지 않는다'
  Assert-Match $text '(?s)^(?!.*창의 실제 크기)' '요청한 크기로 뜨면 창 크기를 알리지 않는다'
  $text = Invoke-Fake $scroll 'small' @('-Connect', $connect, '-Runs', '1', '-CompareOnly')
  Assert-Match $text '창의 실제 크기: 1000x700\(요청 1280x800\)' '창이 요청보다 작게 뜨면 알린다'

  $text = Invoke-Fake $scroll 'ok' @('-Connect', $connect, '-Runs', '1', '-NoSkim')
  Assert-Match $text 'skim=off' '-NoSkim은 자리만 그리기를 끄고 잰다'
  Assert-Match $text '종합 \(유효 1/1회' '-NoSkim으로 잰 회는 유효하다'
  Assert-Match $text '판정 안 함\(조사용' '-NoSkim은 판정하지 않는다'
  $text = Invoke-Fake $scroll 'ok' @('-Connect', $connect, '-Runs', '1', '-Mmcss')
  Assert-Match $text 'mmcss=on' '-Mmcss는 UI 스레드를 멀티미디어 작업에 넣고 잰다'
  Assert-Match $text '판정 안 함\(조사용' '-Mmcss는 판정하지 않는다'

  # ---- 번갈아 재기
  $slowFake = Join-Path $work 'fake_slow.exe'
  Copy-Item $fake $slowFake
  # 끝에 덧붙인 바이트는 실행에 영향이 없고 해시만 바꾼다.
  Add-Content -LiteralPath $slowFake -AsByteStream -Value ([byte]0)
  $lateFake = Join-Path $work 'fake_late.exe'
  Copy-Item $fake $lateFake
  function Invoke-Compare([string]$modes, [string]$base, [string]$branch, [string[]]$arguments) {
    $env:DADB_FAKE_MODES = $modes
    Remove-Item $env:DADB_FAKE_COUNT -ErrorAction SilentlyContinue
    $text = Invoke-Script $compare (@('-Base', $base, '-Branch', $branch, '-BaseProbe', $base, '-BranchProbe', $branch, '-AllowDesktop') + $arguments)
    @($text, $LASTEXITCODE)
  }
  $text, $code = Invoke-Compare 'ok' $fake $slowFake @('-Metrics', 'startup,scroll', '-Rounds', '2', '-StartupRuns', '2', '-ScrollRuns', '1', '-Windows', '1280x800', '-Connect', $connect)
  Assert-Equal @([regex]::Matches($text, '(?m)^\[(\d)묶음\] (콜드 스타트|스크롤 1280x800): (main|브랜치)') | ForEach-Object { $_.Groups[1].Value + $_.Groups[3].Value }) `
    @('1main', '1브랜치', '1main', '1브랜치', '2브랜치', '2main', '2브랜치', '2main') '묶음마다 먼저 재는 쪽을 바꾼다'
  Assert-Match $text '\| 콜드 스타트 \(ms\) \|.*\| 나빠짐 \|' '느린 시작을 안다'
  Assert-Match $text '\| S1 작업 중앙값 1280x800 \(ms\) \| 5\.09 .*\| 10\.09 .*\| 나빠짐 \|' '느린 스크롤을 안다'
  Assert-Equal $code 1 '나빠졌으면 1로 끝난다'
  $text, $code = Invoke-Compare 'ok' $fake $fake @('-Metrics', 'scroll', '-Rounds', '1', '-ScrollRuns', '2', '-Windows', '1280x800', '-Connect', $connect)
  Assert-Match $text '(?m)^측정용 빌드: .*두 파일이 같다' '같은 실행 파일임을 알린다'
  Assert-Equal $code 0 '같으면 0으로 끝난다'
  $text, $code = Invoke-Compare 'ok,die' $fake $slowFake @('-Metrics', 'startup', '-Rounds', '1', '-StartupRuns', '1')
  Assert-Match $text '(?s)\| 콜드 스타트 .*비교 불가 \|.*콜드 스타트, 브랜치, 1묶음: 재지 못했다' '한쪽이 실패하면 견주지 않는다'
  Assert-Equal $code 1 '견주지 못하면 1로 끝난다'
  # 회마다 앱을 두 번(버림 1회와 1회) 띄운다. 2묶음에서 먼저 재는 브랜치만 실패한다.
  $text, $code = Invoke-Compare 'ok,ok,ok,ok,die,ok' $fake $fake @('-Metrics', 'startup', '-Rounds', '2', '-StartupRuns', '1')
  Assert-Match $text '(?m)^\| 콜드 스타트 \(ms\) \| .*2개\) \| .*1개\) \|.*\| 비교 불가 \|\s*$' '한 묶음만 실패해도 앞 묶음의 값으로 견주지 않는다'
  # 스크롤은 앱이 죽어도 그때까지 잰 값으로 끝난다.
  $text, $code = Invoke-Compare 'ok,ok,ok,die' $fake $fake @('-Metrics', 'scroll', '-Rounds', '1', '-ScrollRuns', '2', '-Windows', '1280x800', '-Connect', $connect)
  Assert-Match $text '(?s)\| S1 작업 중앙값 [^\n]*비교 불가 \|.*스크롤 1280x800, 브랜치, 1묶음: 2회 가운데 1회만 쟀다' '앱이 도중에 죽은 쪽과는 견주지 않는다'
  Assert-Equal $code 1 '회가 모자라면 1로 끝난다'
  $text, $code = Invoke-Compare 'small' $fake $fake @('-Metrics', 'scroll', '-Rounds', '1', '-ScrollRuns', '1', '-Windows', '1280x800', '-Connect', $connect)
  Assert-Match $text '(?m)^스크롤 1280x800: 창의 실제 크기는 1000x700\.' '비교 표에도 실제 창 크기를 알린다'
  Assert-Equal $code 0 '두 쪽의 창 크기가 같으면 견준다'
  $text, $code = Invoke-Compare 'ok,small' $fake $fake @('-Metrics', 'scroll', '-Rounds', '1', '-ScrollRuns', '1', '-Windows', '1280x800', '-Connect', $connect)
  Assert-Match $text '(?s)\| S1 작업 중앙값 [^\n]*비교 불가 \|.*스크롤 1280x800: 잰 창의 크기가 서로 다르다\(1280x800, 1000x700\)' '창 크기가 다른 회끼리는 견주지 않는다'
  Assert-Equal $code 1 '창 크기가 다르면 1로 끝난다'
  $text, $code = Invoke-Compare 'v4,ok' $fake $fake @('-Metrics', 'scroll', '-Rounds', '1', '-ScrollRuns', '1', '-Windows', '1280x800', '-Connect', $connect)
  Assert-Match $text '(?s)\| S1 작업 중앙값 [^\n]*비교 불가 \|.*스크롤 1280x800: 두 빌드의 측정 형식이 다르다\(v4, v5\)' '시나리오가 다른 빌드끼리는 견주지 않는다'
  Assert-Equal $code 1 '측정 형식이 다르면 1로 끝난다'
  $env:DADB_FAKE_MODES = 'ok'
  $text = Invoke-Script $compare @('-Base', $fake, '-Branch', $fake, '-BaseProbe', $fake, '-BranchProbe', $slowFake, '-AllowDesktop', '-Metrics', 'scroll', '-Rounds', '1', '-ScrollRuns', '1', '-Windows', '1280x800', '-Connect', $connect)
  Assert-Match $text '(?s)^(?!.*두 파일이 같다).*나빠짐' '스크롤은 측정용 빌드끼리 견준다'
  Assert-Match $text '(?s)S1 16\.7 ms 초과[^\n]*\| 참고 \|.*S3 작업 중앙값[^\n]*\| 참고 \|' '흔들림이 큰 값은 보이기만 한다'
  $text, $code = Invoke-Compare 'ok' $lateFake $lateFake @('-Metrics', 'startup', '-Rounds', '1', '-StartupRuns', '1')
  Assert-Match $text '(?s)\| 같다 \|.*콜드 스타트, 브랜치, 1묶음: 목표 초과' '나빠지지 않아도 목표를 넘으면 알린다'
  Assert-Equal $code 1 '목표를 넘으면 1로 끝난다'
  Assert-Match (Invoke-Script $compare @('-Base', $fake, '-Branch', $fake)) '자식 세션에서 돌린다' '원래 세션에서는 앱을 띄우지 않는다'

  # ---- 대기 메모리
  $memory = Join-Path $scripts 'measure_memory.ps1'
  $countDirs = { @(Get-ChildItem ([IO.Path]::GetTempPath()) -Directory -Filter 'dadb_config_*').Count }
  $dirsBefore = & $countDirs
  $text = Invoke-Fake $memory 'ok' @('-Connect', 'bad-target', '-Container', 'x')
  Assert-Match $text '꼴이다' '대상의 꼴이 틀리면 멈춘다'
  Assert-Equal (& $countDirs) $dirsBefore '인자 오류로 멈추면 임시 폴더를 남기지 않는다'
  $text = Invoke-Fake $memory 'ok' @('-Runs', '1', '-WaitSeconds', '1')
  Assert-Match $text '중앙값\(MB, 유효한 1회\)' '대기 메모리를 잰다'
  Assert-Equal (& $countDirs) $dirsBefore '재고 나면 임시 폴더를 지운다'
}
finally {
  Remove-Item Env:DADB_FAKE_COUNT, Env:DADB_FAKE_MODES -ErrorAction SilentlyContinue
  Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
}
Complete-Test
