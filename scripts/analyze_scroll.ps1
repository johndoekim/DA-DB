#Requires -Version 7.0
<#
.SYNOPSIS
스크롤 측정 결과 파일에서 튄 프레임을 뽑아 UI 스레드 CPU 비율, 페이지 폴트, 뷰 기록과 함께 보인다.

.DESCRIPTION
measure_scroll.ps1이 남긴 결과 파일(형식은 mydocs/manual/perf_measurement.md 6절)을 읽는다.
- 튄 프레임: 같은 파일·시나리오의 작업 시간 중앙값보다 -SpikeUs(기본 5 ms) 넘게 긴 프레임
- 분류(튄 프레임마다, CPU 비율 = cpu_us / work_us): 0.7 미만은 "실행 못 함", 0.9 이상은 "계산", 그 사이는 "섞임".
  CPU 시간이 없으면(v2 파일 등) "모름"
- 못 잰 프레임(작업 시간이 "-"): 튄 프레임으로 세고 "모름"으로 분류한다. 대개 draw만으로 한 화면 갱신 주기에 가까운
  느린 프레임이어서다. 중앙값과 분포에는 넣지 않는다.
- CPU>경과: cpu_us가 다음 프레임까지의 경과 시간(at_us 간격 × 1.02 + 0.2 ms)을 넘는 프레임 수. 한 스레드의 CPU 시간은
  경과 시간을 넘을 수 없으므로, 사이클을 시간으로 바꾸는 보정이 맞는지 본다(0.1% 이하여야 한다).
- 페이지 폴트 몰림: 그 프레임의 작업 시간 1 ms당 폴트 수가 같은 파일·시나리오에서 튀지 않은 프레임의 99퍼센타일보다 크다.
  프레임이 길면 폴트도 그만큼 많으므로 수를 그대로 견주면 긴 프레임이 모두 몰림이 된다.
- E코어 비율(-PCores를 주었을 때, v4 파일): draw 직전 표본 때 UI 스레드가 P코어 밖(E코어)에 있던 프레임의 비율을
  튀지 않은 프레임과 튄 프레임으로 나눠 보인다.
실행 조건은 파일 끝의 "# condition" 줄로 묶는다. 없으면(v2 파일) "priority=- affinity=-"로 본다. v4 파일은 헤더의
throttle=, sql=, panel=(#66), skim=(#30, 빠르게 스크롤하는 동안 자리만 그리는지), mmcss=(#30, UI 스레드를 멀티미디어 작업에 넣었는지)도 조건에 넣는다. mmcss=이 없는 파일은 넣지 않고 잰 것이다. panel=이 없는 파일(#66 앞)은
panel=-로, skim=이 없는 파일(#30 앞)은 skim=-로 본다. skim=-인 파일의 S2는 여덟 프레임에 한 번만 움직여, v5의 S2와 견줄 수 없다.
done 줄이 없거나 active=true가 아닌 파일, measure_scroll.ps1이 무효로 적은 파일("# invalid" 줄, #45)은 이유를 보이고 뺀다.
-IncludeInvalid를 주면 무효로 적은 파일과 active=true가 아닌 파일도 넣는다(무효 이유를 조사할 때). #45 앞의 파일에는 이 줄이 없어 무효였는지 알 수 없다.

.EXAMPLE
pwsh scripts/analyze_scroll.ps1 -Path target/measure/scroll-2560x1440-20261122-180000-1.txt
pwsh scripts/analyze_scroll.ps1 -Path 'target/measure/scroll-2560x1440-20261122-18*.txt'
pwsh scripts/analyze_scroll.ps1 -Path target/measure/a.txt,target/measure/b.txt
pwsh scripts/analyze_scroll.ps1 -Path 'target/measure/scroll-2560x1440-20261124-*.txt' -PCores 0-7
#>
param(
  [Parameter(Mandatory)] [string[]]$Path,
  [ValidateRange(1, 10000000)] [int]$BudgetUs = 16667,
  [ValidateRange(1, 10000000)] [int]$SpikeUs = 5000,
  # P코어 논리 프로세서 번호(예: 0-7 또는 0-3,8,9). 비우면 E코어 비율을 보이지 않는다.
  [ValidatePattern('^(\d+(-\d+)?(,\d+(-\d+)?)*)?$')] [string]$PCores = '',
  # 측정 스크립트가 무효로 적은 파일도 넣는다.
  [switch]$IncludeInvalid
)
$ErrorActionPreference = 'Stop'

$pCoreSet = [Collections.Generic.HashSet[int]]::new()
foreach ($range in ($PCores -split ',' | Where-Object { $_ })) {
  $from, $to = $range -split '-'
  if (-not $to) { $to = $from }
  foreach ($n in [int]$from..[int]$to) { $pCoreSet.Add($n) | Out-Null }
}

$StalledBelow = 0.7
$ComputeFrom = 0.9
$ScenarioNames = @('S0', 'S1', 'S1b', 'S2', 'S3', 'T2')
$Classes = @('실행 못 함', '섞임', '계산', '모름')
$Buckets = 15
$CpuSlack = 1.02
$CpuSlackUs = 200

function Get-Percentile([double[]]$sorted, [double]$p) {
  if ($sorted.Count -eq 0) { return $null }
  $index = [math]::Ceiling($p * $sorted.Count) - 1
  return $sorted[[math]::Max(0, [math]::Min($index, $sorted.Count - 1))]
}

function Format-Ms($us) { if ($null -eq $us) { '-' } else { '{0:N2}' -f ($us / 1000) } }
function Format-Ratio($r) { if ($null -eq $r) { '-' } else { '{0:N2}' -f $r } }

function Get-Class($ratio) {
  if ($null -eq $ratio) { '모름' }
  elseif ($ratio -lt $StalledBelow) { '실행 못 함' }
  elseif ($ratio -ge $ComputeFrom) { '계산' }
  else { '섞임' }
}

function Get-OptionalNumber([string[]]$parts, [int]$i) {
  if ($parts.Count -le $i -or $parts[$i] -eq '-') { $null } else { [double]$parts[$i] }
}

# 작업 시간 1 ms당 페이지 폴트 수. 어느 쪽이든 모르면 $null.
function Get-FaultRate($record) {
  if ($null -eq $record.Faults -or $null -eq $record.WorkUs -or $record.WorkUs -le 0) { return $null }
  $record.Faults / ($record.WorkUs / 1000)
}

# 결과 파일 하나를 읽는다. 기록 줄에는 시나리오 안의 프레임 번호(0부터)를 붙인다.
function Read-ResultFile([string]$file, [int]$number) {
  $lines = Get-Content -LiteralPath $file -Encoding utf8
  $header = $lines | Where-Object { $_ -like '# frame-probe*' } | Select-Object -First 1
  $fields = @{}
  if ($header) { foreach ($m in [regex]::Matches($header, '(\w+)=(\S+)')) { $fields[$m.Groups[1].Value] = $m.Groups[2].Value } }
  $reasons = @()
  if ($lines -notcontains 'done') { $reasons += 'done 줄 없음' }
  if ($fields['active'] -ne 'true' -and -not $IncludeInvalid) { $reasons += 'active=true 아님' }
  $invalid = $lines | Where-Object { $_ -like '# invalid *' } | Select-Object -Last 1
  if ($invalid -and -not $IncludeInvalid) { $reasons += '무효: ' + ($invalid -replace '^# invalid ', '') }
  $conditionLine = $lines | Where-Object { $_ -like '# condition *' } | Select-Object -Last 1
  $condition = if ($conditionLine) { $conditionLine -replace '^# condition ', '' } else { 'priority=- affinity=-' }
  foreach ($name in 'throttle', 'sql') {
    if ($fields.ContainsKey($name)) { $condition += " $name=$($fields[$name])" }
  }
  # panel은 #66부터 적는다. 그 앞 파일은 패널 없이 잰 것이라 '-'로 본다(같은 조건끼리 묶이게).
  $condition += " panel=$(if ($fields.ContainsKey('panel')) { $fields['panel'] } else { '-' })"
  # skim은 #30(v5)부터 적는다. 그 앞 빌드는 글자를 그리지만 S2가 움직이는 방식이 달라 'off'와 합치지 않는다.
  $condition += " skim=$(if ($fields.ContainsKey('skim')) { $fields['skim'] } else { '-' })"
  $condition += " mmcss=$(if ($fields.ContainsKey('mmcss')) { $fields['mmcss'] } else { 'off' })"

  $records = [Collections.Generic.List[object]]::new()
  $frameCounts = @{}
  $viewNames = @{}
  # "시나리오/프레임" → 그 프레임에서 자기 시간이 가장 긴 뷰
  $topViews = @{}
  foreach ($line in $lines) {
    if ($line -match '^# view (\d+) (.+)$') { $viewNames[$Matches[1]] = $Matches[2]; continue }
    $parts = $line -split "`t"
    if ($parts[0] -eq 'V' -and $parts.Count -eq 6) {
      $key = "$($parts[1])/$($parts[2])"
      $selfUs = [double]$parts[4]
      if (-not $topViews.ContainsKey($key) -or $topViews[$key].SelfUs -lt $selfUs) {
        $topViews[$key] = [pscustomobject]@{ Phase = $parts[3]; SelfUs = $selfUs; Id = $parts[5] }
      }
      continue
    }
    if ($parts.Count -ge 7 -and $parts[0] -in $ScenarioNames) {
      $scenario = $parts[0]
      $frame = [int]$frameCounts[$scenario]
      $frameCounts[$scenario] = $frame + 1
      $records.Add([pscustomobject]@{
          File = $number
          Scenario = $scenario
          Frame = $frame
          WorkUs = Get-OptionalNumber $parts 1
          LayoutUs = [double]$parts[4]
          PrepaintUs = [double]$parts[5]
          PaintUs = [double]$parts[6]
          CpuUs = Get-OptionalNumber $parts 7
          Faults = Get-OptionalNumber $parts 8
          AtUs = Get-OptionalNumber $parts 9
          Processor = Get-OptionalNumber $parts 10
        })
    }
  }
  [pscustomobject]@{
    Number = $number
    Name = Split-Path $file -Leaf
    Fields = $fields
    Condition = $condition
    Reasons = $reasons
    Records = $records
    TopViews = $topViews
    ViewNames = $viewNames
  }
}

# 파일 하나의 시나리오 하나: 중앙값, 튄 프레임, 튀지 않은 프레임의 CPU 비율과 폴트 99퍼센타일.
function Measure-Scenario($result, [string]$scenario) {
  $measured = @($result.Records | Where-Object { $_.Scenario -eq $scenario -and $null -ne $_.WorkUs })
  if ($measured.Count -eq 0) { return $null }
  $unmeasured = @($result.Records | Where-Object { $_.Scenario -eq $scenario -and $null -eq $_.WorkUs })
  $median = Get-Percentile ([double[]]@($measured.WorkUs | Sort-Object)) 0.5
  $spikes = @($measured | Where-Object { $_.WorkUs -gt $median + $SpikeUs }) + $unmeasured | Sort-Object Frame
  $calm = @($measured | Where-Object { $_.WorkUs -le $median + $SpikeUs })
  $calmRatios = [double[]]@($calm | Where-Object { $null -ne $_.CpuUs -and $_.WorkUs -gt 0 } | ForEach-Object { $_.CpuUs / $_.WorkUs })
  $calmFaults = [double[]]@($calm | ForEach-Object { Get-FaultRate $_ } | Where-Object { $null -ne $_ } | Sort-Object)
  $faultP99 = Get-Percentile $calmFaults 0.99
  # 기록 줄은 파일 순서(프레임 순서)로 쌓인다. 시나리오의 마지막 프레임은 다음 시각이 없어 보지 않는다.
  $ordered = @($result.Records | Where-Object Scenario -eq $scenario)
  $cpuChecked = 0
  $cpuOver = 0
  for ($i = 0; $i -lt $ordered.Count - 1; $i++) {
    $cur = $ordered[$i]
    $next = $ordered[$i + 1]
    if ($null -eq $cur.CpuUs -or $null -eq $cur.AtUs -or $null -eq $next.AtUs) { continue }
    $cpuChecked++
    if ($cur.CpuUs -gt ($next.AtUs - $cur.AtUs) * $CpuSlack + $CpuSlackUs) { $cpuOver++ }
  }
  # 프로세서 번호가 있는 프레임 가운데 P코어 밖(E코어)에 있던 수.
  $eCoreCount = {
    param($rows)
    $known = @($rows | Where-Object { $null -ne $_.Processor })
    [pscustomobject]@{ Known = $known.Count; ECore = @($known | Where-Object { -not $pCoreSet.Contains([int]$_.Processor) }).Count }
  }
  $calmECore = & $eCoreCount $calm
  $spikeECore = & $eCoreCount $spikes
  $spikeRows = foreach ($s in $spikes) {
    $ratio = if ($null -ne $s.CpuUs -and $null -ne $s.WorkUs -and $s.WorkUs -gt 0) { $s.CpuUs / $s.WorkUs } else { $null }
    $faultRate = Get-FaultRate $s
    $view = $result.TopViews["$scenario/$($s.Frame)"]
    [pscustomobject]@{
      Record = $s
      Ratio = $ratio
      Class = Get-Class $ratio
      FaultRate = $faultRate
      FaultP99 = $faultP99
      FaultSpike = $null -ne $faultRate -and $null -ne $faultP99 -and $faultRate -gt $faultP99
      View = if ($view) { '{0} {1} {2} ms' -f $view.Phase, $result.ViewNames[$view.Id], (Format-Ms $view.SelfUs) } else { '-' }
    }
  }
  [pscustomobject]@{
    File = $result.Number
    Condition = $result.Condition
    Scenario = $scenario
    Frames = $measured.Count + $unmeasured.Count
    Unmeasured = $unmeasured.Count
    CpuChecked = $cpuChecked
    CpuOver = $cpuOver
    CalmECore = $calmECore
    SpikeECore = $spikeECore
    OverBudget = @($measured | Where-Object { $_.WorkUs -gt $BudgetUs }).Count
    MedianUs = $median
    Work = [double[]]@($measured.WorkUs)
    CalmRatios = $calmRatios
    Spikes = @($spikeRows)
  }
}

# pwsh -File로 부르면 배열이 문자열 하나로 들어오므로 쉼표로도 나눈다. 와일드카드를 쓸 수 있다.
$files = @($Path | ForEach-Object { $_ -split ',' } | Where-Object { $_.Trim() } |
  ForEach-Object { Get-Item -Path $_.Trim() } | Sort-Object FullName -Unique | ForEach-Object FullName)
if ($files.Count -eq 0) { throw "결과 파일이 없다: $($Path -join ', ')" }
$results = for ($i = 0; $i -lt $files.Count; $i++) { Read-ResultFile $files[$i] ($i + 1) }

'파일'
foreach ($r in $results) {
  $f = $r.Fields
  $start = $f['cycles_per_us']; $end = $f['cycles_per_us_end']
  $drift = if ($start -and $end -and $start -ne '-' -and $end -ne '-') { '{0:N1}%' -f ([math]::Abs([double]$end - [double]$start) / [double]$start * 100) } else { '-' }
  $state = if ($r.Reasons.Count) { '제외(' + ($r.Reasons -join ', ') + ')' } else { '사용' }
  "  [{0}] {1}: {2}, {3}, scenarios={4}, cycles_per_us {5}/{6} (차이 {7}), journal_lost={8}" -f $r.Number, $r.Name, $state,
    $r.Condition, $f['scenarios'], $start, $end, $drift, $f['journal_lost']
}
$used = @($results | Where-Object { $_.Reasons.Count -eq 0 })
$perScenario = @(foreach ($r in $used) { foreach ($s in $ScenarioNames) { Measure-Scenario $r $s } }) | Where-Object { $null -ne $_ }

$groups = $perScenario | Group-Object Condition, Scenario | Sort-Object { $_.Group[0].Condition }, { [array]::IndexOf($ScenarioNames, $_.Group[0].Scenario) }

''
"요약 (조건 × 시나리오, 튄 프레임 = 작업 > 중앙값 + $(Format-Ms $SpikeUs) ms)"
foreach ($g in $groups) {
  $first = $g.Group[0]
  $frames = ($g.Group | Measure-Object Frames -Sum).Sum
  $spikes = @($g.Group | ForEach-Object { $_.Spikes })
  $work = [double[]]@($g.Group | ForEach-Object { $_.Work } | Sort-Object)
  $ratios = [double[]]@($g.Group | ForEach-Object { $_.CalmRatios } | Sort-Object)
  $classCounts = ($Classes | ForEach-Object { $c = $_; '{0} {1}' -f $c, @($spikes | Where-Object Class -eq $c).Count }) -join ' / '
  "  {0} {1}: 회 {2}, 프레임 {3} (못 잰 {4}), 16.7ms 초과 {5}, 튄 프레임 {6} (1,000프레임당 {7:N2}), 작업 중앙값 {8} ms, 튀지 않은 프레임 CPU 비율 중앙값 {9}, 분류 {10}, 폴트 몰림 {11}, CPU>경과 {12}/{13}" -f `
    $first.Condition, $first.Scenario, $g.Count, $frames, ($g.Group | Measure-Object Unmeasured -Sum).Sum,
    ($g.Group | Measure-Object OverBudget -Sum).Sum, $spikes.Count,
    ($(if ($frames) { $spikes.Count / $frames * 1000 } else { 0 })), (Format-Ms (Get-Percentile $work 0.5)),
    (Format-Ratio (Get-Percentile $ratios 0.5)), $classCounts, @($spikes | Where-Object FaultSpike).Count,
    ($g.Group | Measure-Object CpuOver -Sum).Sum, ($g.Group | Measure-Object CpuChecked -Sum).Sum
  if ($pCoreSet.Count) {
    $share = {
      param($parts)
      $known = ($parts | Measure-Object Known -Sum).Sum
      $eCore = ($parts | Measure-Object ECore -Sum).Sum
      if ($known) { '{0:N1}% ({1}/{2})' -f ($eCore / $known * 100), $eCore, $known } else { '-' }
    }
    "    E코어 비율(P코어 $PCores 밖): 튀지 않은 프레임 {0}, 튄 프레임 {1}" -f (& $share @($g.Group.CalmECore)), (& $share @($g.Group.SpikeECore))
  }
}

''
'튄 프레임'
foreach ($s in $perScenario) {
  foreach ($row in $s.Spikes) {
    $rec = $row.Record
    $at = if ($null -ne $rec.AtUs) { '{0:N3} s' -f ($rec.AtUs / 1e6) } else { '-' }
    $faults = if ($null -ne $row.FaultRate) {
      '{0} (ms당 {1}, p99 {2}){3}' -f $rec.Faults, (Format-Ratio $row.FaultRate), (Format-Ratio $row.FaultP99), $(if ($row.FaultSpike) { ' 몰림' } else { '' })
    }
    elseif ($null -ne $rec.Faults) { $rec.Faults } else { '-' }
    $processor = if ($null -ne $rec.Processor) { ", 프로세서 $($rec.Processor)" } else { '' }
    "  [{0}] {1} #{2} at {3}: 작업 {4} ms (layout/prepaint/paint {5}/{6}/{7}), CPU 비율 {8} ({9}), 폴트 {10}, 가장 긴 뷰 {11}{12}" -f `
      $s.File, $s.Scenario, $rec.Frame, $at, (Format-Ms $rec.WorkUs), (Format-Ms $rec.LayoutUs), (Format-Ms $rec.PrepaintUs),
      (Format-Ms $rec.PaintUs), (Format-Ratio $row.Ratio), $row.Class, $faults, $row.View, $processor
  }
}

''
"분포 (작업 − 중앙값, 1 ms 구간 0~$Buckets ms, 마지막은 $Buckets ms 이상)"
foreach ($g in $groups) {
  $counts = [long[]]::new($Buckets + 1)
  foreach ($s in $g.Group) {
    foreach ($w in $s.Work) {
      $d = $w - $s.MedianUs
      if ($d -lt 0) { continue }
      $counts[[int][math]::Min($Buckets, [math]::Floor($d / 1000))]++
    }
  }
  $cells = for ($b = 0; $b -le $Buckets; $b++) { '{0}{1}:{2}' -f $b, $(if ($b -eq $Buckets) { '+' } else { '' }), $counts[$b] }
  "  {0} {1}: {2}" -f $g.Group[0].Condition, $g.Group[0].Scenario, ($cells -join ' ')
}
