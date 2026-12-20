# test_child.ps1이 작업으로 돌린다. 받은 인자를 한 줄에 하나씩 쓰고 7로 끝난다.
foreach ($arg in $args) { "인자[$arg]" }
"폴더[$((Get-Location).ProviderPath)]"
[Console]::Error.WriteLine('표준 에러')
exit 7
