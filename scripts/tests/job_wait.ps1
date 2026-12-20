# test_child.ps1이 작업으로 돌린다. 출력 파이프를 함께 잡는 프로세스를 띄우고 그 pid를 파일에 쓴다.
#   job_wait.ps1 <pid 파일> leave   띄운 것을 남기고 바로 끝난다
#   job_wait.ps1 <pid 파일> stay    끝나지 않는다
param([string]$PidFile, [string]$Mode)
$child = Start-Process (Get-Process -Id $PID).Path -ArgumentList '-NoProfile', '-Command', 'Start-Sleep 300' -NoNewWindow -PassThru
Set-Content "$PidFile.tmp" "$PID $($child.Id)"
Move-Item "$PidFile.tmp" $PidFile
'기다린다'
if ($Mode -eq 'stay') { Start-Sleep 300 }
