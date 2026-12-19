#Requires -Version 7.0
# 스크립트 시험의 공통 도우미. 시험 스크립트가 점(.)으로 불러온다.
$script:TestFailures = 0
$script:TestCount = 0

# 대상 스크립트를 실행하지 않고 함수 정의만 꺼낸다. 부르는 쪽에서 `. ([scriptblock]::Create((Get-ScriptFunction …)))`로 넣는다.
function Get-ScriptFunction([string]$path, [string[]]$names) {
  $errors = $null
  $ast = [Management.Automation.Language.Parser]::ParseFile($path, [ref]$null, [ref]$errors)
  if ($errors) { throw "읽을 수 없는 스크립트: $path ($($errors[0].Message))" }
  $found = $ast.FindAll({ param($node) $node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in $names }, $true)
  $missing = @($names | Where-Object { $_ -notin $found.Name })
  if ($missing) { throw "$(Split-Path $path -Leaf)에 없는 함수: $($missing -join ', ')" }
  ($found | ForEach-Object { $_.Extent.Text }) -join "`n"
}

function Assert-Equal($actual, $expected, [string]$name) {
  $script:TestCount++
  $a = ConvertTo-Json $actual -Compress -Depth 5
  $e = ConvertTo-Json $expected -Compress -Depth 5
  if ($a -ceq $e) { "ok   $name" | Out-Host; return }
  $script:TestFailures++
  "FAIL $name`n     나온 값: $a`n     기대한 값: $e" | Out-Host
}

function Assert-Match([string]$actual, [string]$pattern, [string]$name) {
  $script:TestCount++
  if ($actual -match $pattern) { "ok   $name" | Out-Host; return }
  $script:TestFailures++
  "FAIL $name`n     찾는 글: $pattern`n     나온 글:`n$actual" | Out-Host
}

function Complete-Test {
  "시험 $($script:TestCount)개, 실패 $($script:TestFailures)개" | Out-Host
  exit $(if ($script:TestFailures) { 1 } else { 0 })
}
