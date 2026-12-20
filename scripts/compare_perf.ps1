#Requires -Version 7.0
<#
.SYNOPSIS
두 실행 파일(main과 브랜치)의 성능을 자식 세션에서 번갈아 재고 나빠졌는지 정한다(mydocs/manual/perf_measurement.md).

.DESCRIPTION
자식 세션의 값은 원래 세션의 값과 다르고 PC의 상태에 따라 흔들린다. 그래서 기록해 둔 값이 아니라 같은 때에 번갈아 잰 main과 견준다.
묶음(-Rounds)마다 먼저 재는 쪽을 바꿔, 뒤에 잰 쪽이 늘 유리한 일(파일 캐시 등)을 막는다.

  pwsh scripts/run_in_child.ps1 -JobTimeoutSeconds 7200 scripts/compare_perf.ps1 -Base <main의 exe> -Branch <브랜치의 exe>

-Metrics(쉼표로 나눔)
  startup  콜드 스타트. 목표(1초)도 판정한다
  memory   대기 메모리. 목표(150 MB)도 판정한다. -Connect와 -Container를 주면 연결한 상태로 잰다
  cancel   쿼리 취소. 목표만 판정한다. -Connect와 -Container가 필요하다
  scroll   10만 행 스크롤. 자식 세션에서는 목표를 판정하지 않는다. -Connect와 측정용 빌드(-BaseProbe, -BranchProbe)가 필요하다

나빠졌는지는 콜드 스타트와 대기 메모리(묶음의 중앙값), 스크롤 S1·S2의 작업 중앙값(회마다의 값)으로 정한다.
  같다       브랜치의 중앙값이 main보다 5% 넘게 크지 않다
  더 잰다     5% 넘게 크지만 두 쪽의 범위가 겹친다. -Rounds를 늘려 다시 잰다
  나빠짐      5% 넘게 크고 범위가 겹치지 않는다
  비교 불가   한쪽에 재지 못한 회가 있다. 잰 회만으로 견주면 실패한 쪽이 좋아 보일 수 있다. 스크롤은 창 크기나 측정 형식이 달라도 그렇다
  참고        보이기만 한다(취소 시간, 스크롤의 S3와 16.7 ms를 넘은 비율). 같은 빌드끼리도 크게 흔들린다
모두 '같다'이고 목표를 지켰으면 0, 아니면 1로 끝난다.

.EXAMPLE
pwsh scripts/run_in_child.ps1 -JobTimeoutSeconds 7200 scripts/compare_perf.ps1 -Base target/wt-main/target/release/dadb-app.exe -Branch target/release/dadb-app.exe -Metrics startup,memory -Connect postgres@localhost:55432/postgres -Password <테스트 비밀번호> -Container dadb-measure
#>
param(
  [Parameter(Mandatory)] [string]$Base,
  [Parameter(Mandatory)] [string]$Branch,
  # 측정용 빌드(frame-probe 기능). 스크롤에만 쓴다.
  [string]$BaseProbe = '',
  [string]$BranchProbe = '',
  [ValidatePattern('^(startup|memory|scroll|cancel)(,(startup|memory|scroll|cancel))*$')] [string]$Metrics = 'startup,memory',
  [ValidateRange(1, 20)] [int]$Rounds = 4,
  [ValidateRange(1, 100)] [int]$StartupRuns = 20,
  [ValidateRange(1, 100)] [int]$MemoryRuns = 5,
  [ValidateRange(1, 100)] [int]$ScrollRuns = 3,
  [ValidateRange(1, 100)] [int]$CancelRuns = 5,
  # 스크롤을 재는 창 크기들. 크기마다 따로 견준다.
  [ValidatePattern('^\d{3,5}x\d{3,5}(,\d{3,5}x\d{3,5})*$')] [string]$Windows = '1280x800,2560x1440',
  # 대기 메모리와 스크롤에서 연결한 뒤 트리에 펼칠 스키마.
  [string]$Expand = '',
  # 테스트 컨테이너만 쓴다.
  [string]$Connect = '',
  [string]$Password = '',
  [string]$Container = '',
  [ValidateSet('postgres', 'sqlserver')] [string]$Driver = 'postgres',
  # 원래 세션에서도 잰다. 앱 창이 사용자의 화면에 뜬다.
  [switch]$AllowDesktop
)
$ErrorActionPreference = 'Stop'

function Get-Median([double[]]$values) {
  $sorted = @($values | Sort-Object)
  $mid = [int][math]::Floor($sorted.Count / 2)
  if ($sorted.Count % 2 -eq 1) { return $sorted[$mid] }
  ($sorted[$mid - 1] + $sorted[$mid]) / 2
}

function Compare-Values([double[]]$base, [double[]]$branch) {
  if (-not $base.Count -or -not $branch.Count) { return '비교 불가' }
  if ((Get-Median $branch) -le (Get-Median $base) * 1.05) { return '같다' }
  $overlaps = ($branch | Measure-Object -Minimum).Minimum -le ($base | Measure-Object -Maximum).Maximum
  if ($overlaps) { '더 잰다' } else { '나빠짐' }
}

Add-Type -Namespace Dadb -Name CompareMetrics -MemberDefinition '[DllImport("user32.dll")] public static extern int GetSystemMetrics(int index);'
if (-not $AllowDesktop -and [Dadb.CompareMetrics]::GetSystemMetrics(0x1000) -eq 0) {
  throw '앱 창이 사용자의 화면에 뜬다. 자식 세션에서 돌린다: pwsh scripts/run_in_child.ps1 scripts/compare_perf.ps1 …'
}

$metricList = @($Metrics -split ',' | Select-Object -Unique)
if (('scroll' -in $metricList -or 'cancel' -in $metricList) -and -not $Connect) { throw '스크롤과 취소를 재려면 -Connect를 준다' }
if ('cancel' -in $metricList -and -not $Container) { throw '취소를 재려면 -Container를 준다' }
function Resolve-Exe([string]$path, [string]$name) {
  if (-not $path) { throw "-$name 이(가) 없다" }
  $full = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($path)
  if (-not (Test-Path -LiteralPath $full -PathType Leaf)) { throw "실행 파일이 없다: $full" }
  $full
}
$sides = @(
  @{ Name = 'main'; Exe = Resolve-Exe $Base 'Base' }
  @{ Name = '브랜치'; Exe = Resolve-Exe $Branch 'Branch' }
)
if ('scroll' -in $metricList) {
  $sides[0].Probe = Resolve-Exe $BaseProbe 'BaseProbe'
  $sides[1].Probe = Resolve-Exe $BranchProbe 'BranchProbe'
}

$target = @('-Connect', $Connect, '-Password', $Password)
$expandArgs = if ($Expand) { @('-Expand', $Expand) } else { @() }
# 잴 것마다 스크립트, 인자, 묶음을 값 하나(중앙값)로 볼지.
$plans = foreach ($metric in $metricList) {
  switch ($metric) {
    'startup' { @{ Title = '콜드 스타트'; Suffix = ''; Script = 'measure_startup.ps1'; Args = @('-Runs', $StartupRuns); ByRound = $true } }
    'memory' {
      $connected = if ($Connect) { $target + @('-Container', $Container) + $expandArgs } else { @() }
      @{ Title = '대기 메모리'; Suffix = ''; Script = 'measure_memory.ps1'; Args = @('-Runs', $MemoryRuns) + $connected; ByRound = $true }
    }
    'cancel' { @{ Title = '쿼리 취소'; Suffix = ''; Script = 'check_cancel.ps1'; Args = @('-Runs', $CancelRuns, '-Driver', $Driver, '-Container', $Container) + $target } }
    'scroll' {
      foreach ($size in $Windows -split ',') {
        @{ Title = "스크롤 $size"; Suffix = " $size"; Script = 'measure_scroll.ps1'; Args = @('-Runs', $ScrollRuns, '-Window', $size, '-CompareOnly') + $target + $expandArgs; Probe = $true; Window = $size; Actual = @(); Formats = @() }
      }
    }
  }
}

$pwsh = (Get-Process -Id $PID).Path
$summaryFile = Join-Path ([IO.Path]::GetTempPath()) "dadb_summary_$([guid]::NewGuid().ToString('N')).json"
# 값은 '이름|쪽'마다 모은다.
$values = @{}
$units = [ordered]@{}
$misses = [Collections.Generic.List[string]]::new()
try {
  for ($round = 1; $round -le $Rounds; $round++) {
    foreach ($plan in $plans) {
      foreach ($side in $(if ($round % 2) { $sides } else { $sides[1], $sides[0] })) {
        "[${round}묶음] $($plan.Title): $($side.Name)" | Out-Host
        Remove-Item -LiteralPath $summaryFile -ErrorAction SilentlyContinue
        $exe = if ($plan.Probe) { $side.Probe } else { $side.Exe }
        & $pwsh -NoProfile -NonInteractive -File (Join-Path $PSScriptRoot $plan.Script) -Exe $exe -Summary $summaryFile @($plan.Args) 2>&1 |
          ForEach-Object { "    $_" } | Out-Host
        if (-not (Test-Path -LiteralPath $summaryFile)) {
          $misses.Add("$($plan.Title), $($side.Name), ${round}묶음: 재지 못했다")
          $plan.Failed = $true
          continue
        }
        $summary = Get-Content -LiteralPath $summaryFile -Raw | ConvertFrom-Json
        if ($summary.valid -lt $summary.runs) {
          $misses.Add("$($plan.Title), $($side.Name), ${round}묶음: $($summary.runs)회 가운데 $($summary.valid)회만 쟀다")
          $plan.Failed = $true
        }
        if ($summary.verdict -in '초과', '실패') { $misses.Add("$($plan.Title), $($side.Name), ${round}묶음: 목표 $($summary.verdict)") }
        if ($plan.Window) {
          $plan.Actual = @($plan.Actual + $summary.windows | Select-Object -Unique)
          $plan.Formats = @($plan.Formats + $summary.formats | Select-Object -Unique)
        }
        foreach ($series in $summary.series) {
          $name = "$($series.name)$($plan.Suffix)"
          $units[$name] = @{ Unit = $series.unit; Plan = $plan; Judge = $series.judge }
          $key = "$name|$($side.Name)"
          if (-not $values.ContainsKey($key)) { $values[$key] = [Collections.Generic.List[double]]::new() }
          $measured = [double[]]@($series.values)
          if ($measured.Count) { $values[$key].AddRange([double[]]@(if ($plan.ByRound) { Get-Median $measured } else { $measured })) }
        }
      }
    }
  }
}
finally { Remove-Item -LiteralPath $summaryFile -ErrorAction SilentlyContinue }

function Format-Values([double[]]$list) {
  if (-not $list.Count) { return '-' }
  $range = $list | Measure-Object -Minimum -Maximum
  '{0:N2} ({1:N2}~{2:N2}, {3}개)' -f (Get-Median $list), $range.Minimum, $range.Maximum, $list.Count
}
''
# 스크롤은 측정용 빌드로 잰다. 실제로 잰 파일끼리 견준다.
$pairs = @()
if ($plans | Where-Object { -not $_.Probe }) { $pairs += , @('실행 파일', $sides[0].Exe, $sides[1].Exe) }
if ($plans | Where-Object { $_.Probe }) { $pairs += , @('측정용 빌드', $sides[0].Probe, $sides[1].Probe) }
foreach ($pair in $pairs) {
  $alike = (Get-FileHash -LiteralPath $pair[1]).Hash -eq (Get-FileHash -LiteralPath $pair[2]).Hash
  '{0}: main {1:N0} B, 브랜치 {2:N0} B{3}' -f $pair[0], (Get-Item -LiteralPath $pair[1]).Length, (Get-Item -LiteralPath $pair[2]).Length,
    $(if ($alike) { '. 두 파일이 같다(재는 방법이 얼마나 흔들리는지 보는 측정이다)' })
}
# 측정 형식(결과 파일 머리 줄의 v4, v5)이 다르면 같은 이름의 시나리오가 다른 일을 한다. v4의 S2는 여덟 프레임에 한 번만 움직였다(#30).
foreach ($plan in $plans | Where-Object { $_.Window -and $_.Formats.Count -gt 1 }) {
  $misses.Add("$($plan.Title): 두 빌드의 측정 형식이 다르다($(($plan.Formats | Sort-Object) -join ', ')). main에도 새 scroll_probe.rs를 넣어 빌드한다")
  $plan.Failed = $true
}
# 창이 화면보다 크면 Windows가 줄인다. 두 쪽이 같은 크기로 떴으면 견줄 수 있다.
foreach ($plan in $plans | Where-Object { $_.Window }) {
  if ($plan.Actual.Count -gt 1) {
    $misses.Add("$($plan.Title): 잰 창의 크기가 서로 다르다($($plan.Actual -join ', '))")
    $plan.Failed = $true
  }
  elseif ($plan.Actual.Count -and $plan.Actual[0] -ne $plan.Window) { "$($plan.Title): 창의 실제 크기는 $($plan.Actual[0]). 화면이 더 커야 한다. 자식 세션이면 child_session.ps1 -Width 2560 -Height 1600으로 연결한다" }
}
''
'| 지표 | main 중앙값(범위) | 브랜치 중앙값(범위) | 차이 | 비교 |'
'|---|---|---|---|---|'
$same = $true
foreach ($name in $units.Keys) {
  $lists = foreach ($side in $sides) { , [double[]]@($values["$name|$($side.Name)"] ?? @()) }
  $decision = if ($units[$name].Plan.Failed) { '비교 불가' } elseif (-not $units[$name].Judge) { '참고' } else { Compare-Values $lists[0] $lists[1] }
  if ($decision -notin '같다', '참고') { $same = $false }
  $difference = if ($lists[0].Count -and $lists[1].Count -and (Get-Median $lists[0]) -ne 0) { '{0:+0.0;-0.0;0.0}%' -f (((Get-Median $lists[1]) / (Get-Median $lists[0]) - 1) * 100) } else { '-' }
  "| $name ($($units[$name].Unit)) | $(Format-Values $lists[0]) | $(Format-Values $lists[1]) | $difference | $decision |"
}
foreach ($plan in $plans | Where-Object { $_.Title -notin $units.Values.Plan.Title }) { "| $($plan.Title) | - | - | - | 비교 불가 |" }
if ($misses.Count) { ''; $misses }
exit $(if ($same -and -not $misses.Count) { 0 } else { 1 })
