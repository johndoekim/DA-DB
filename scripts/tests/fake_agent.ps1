#Requires -Version 7.0
# test_child.ps1의 가짜 도우미. 자식 세션이 아니라 이 세션에서 돌지만, 작업을 읽고 돌리는 코드는 screen_agent.ps1의 것이다.
#   normal  작업을 돌린다
#   vanish  작업을 가져간 뒤 끝난다(도우미가 죽음)
#   lose    작업을 가져간 뒤 잊는다(하트비트는 이어진다)
param([string]$Root, [ValidateSet('normal', 'vanish', 'lose')] [string]$Mode)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'assert.ps1')
$agent = Join-Path (Split-Path $PSScriptRoot -Parent) 'screen_agent.ps1'
. ([scriptblock]::Create((Get-ScriptFunction $agent @('Read-Job', 'Test-Sender', 'Invoke-Job', 'Set-ExitCode'))))
Add-Type -TypeDefinition (Get-ScriptText $agent 'public sealed class DadbJob')
$QueueDir = Join-Path $Root 'queue'
$Heartbeat = Join-Path $QueueDir 'agent.alive'
function Write-AgentLog([string]$text) { }
function Write-Heartbeat($job) {
  [ordered]@{
    sessionId = 999999; pid = $PID; agentSha256 = (Get-FileHash $agent -Algorithm SHA256).Hash
    time = (Get-Date).ToUniversalTime().ToString('o'); job = $job; display = $true
  } | ConvertTo-Json -Compress | Set-Content "$Heartbeat.tmp" -Encoding utf8
  Move-Item "$Heartbeat.tmp" $Heartbeat -Force
}
[Console]::OutputEncoding = [Text.Encoding]::UTF8
while ($true) {
  Write-Heartbeat $null
  $next = Get-ChildItem $QueueDir -Filter '*.job' | Sort-Object Name | Select-Object -First 1
  if ($next) {
    $job = Read-Job $next.FullName
    if ($Mode -eq 'vanish') { exit 0 }
    if ($Mode -eq 'normal') {
      $id = $next.BaseName
      if ($job.error) { Add-Content (Join-Path $QueueDir "$id.log") $job.error -Encoding utf8; Set-ExitCode $id 125 }
      else { Set-ExitCode $id (Invoke-Job $id $job) }
    }
  }
  Start-Sleep -Milliseconds 200
}
