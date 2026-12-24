#Requires -Version 7.0
<#
.SYNOPSIS
제3자 고지 스크립트(third_party_notices.ps1)의 시험. cargo를 부르지 않는다.

.EXAMPLE
pwsh scripts/tests/test_notices.ps1
#>
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'assert.ps1')
$notices = Join-Path (Split-Path $PSScriptRoot -Parent) 'third_party_notices.ps1'
. ([scriptblock]::Create((Get-ScriptFunction $notices @('Get-Ordered', 'Select-LicenseFile', 'Read-TreeLine', 'Format-LicenseText', 'Test-LicenseText'))))

$both = 'Cargo.toml', 'LICENSE-MIT', 'LICENSE-APACHE', 'README.md'
Assert-Equal @(Select-LicenseFile $both 'MIT OR Apache-2.0') @('LICENSE-MIT') '하나를 고를 수 있으면 MIT만 쓴다'
Assert-Equal @(Select-LicenseFile $both 'MIT/Apache-2.0') @('LICENSE-MIT') '옛 표기(/)도 고르기다'
Assert-Equal @(Select-LicenseFile $both 'MIT AND Apache-2.0') @('LICENSE-APACHE', 'LICENSE-MIT') '둘 다 지켜야 하면 모두 쓴다'
Assert-Equal @(Select-LicenseFile @('LICENSE-APACHE') 'MIT OR Apache-2.0') @('LICENSE-APACHE') 'MIT의 글이 없으면 있는 것을 쓴다'
Assert-Equal @(Select-LicenseFile @('LICENSE-MIT', 'NOTICE', 'COPYRIGHT') 'MIT OR Apache-2.0') @('COPYRIGHT', 'LICENSE-MIT', 'NOTICE') '저작권과 알림 글은 빼지 않는다'
Assert-Equal @(Select-LicenseFile @('LICENSE', 'LICENSE-BoringSSL') 'Apache-2.0 AND ISC') @('LICENSE', 'LICENSE-BoringSSL') '덧붙은 라이선스도 모두 쓴다'
Assert-Equal @(Select-LicenseFile @('license.rs', 'src') 'MIT') @() '소스 파일은 라이선스 글이 아니다'
Assert-Equal (Read-TreeLine 'serde_derive v1.0.228 (proc-macro) (*)') 'serde_derive 1.0.228' '이름과 버전을 읽는다'
Assert-Equal @(Read-TreeLine '') @() '빈 줄은 건너뛴다'
Assert-Equal (Format-LicenseText "`u{FEFF}`r`n  MIT  `r`n`r`n끝`r`n`r`n") "  MIT`n`n끝" '줄 끝만 맞추고 글은 그대로 둔다'

$Phrases = @{ 'MIT' = 'free of charge, to any person'; 'Apache-2.0' = 'Apache License'; 'ISC' = 'Permission to use, copy, modify'; 'Unicode-3.0' = 'UNICODE LICENSE V3' }
$mit = "free of charge,`n  to any person"
Assert-Equal (Test-LicenseText 'MIT OR Apache-2.0' $mit) $true '고를 수 있으면 하나의 글이면 된다(줄이 나뉘어도 찾는다)'
Assert-Equal (Test-LicenseText '(MIT OR Apache-2.0) AND Unicode-3.0' $mit) $false '함께 지켜야 하는 글이 빠지면 안다'
Assert-Equal (Test-LicenseText '(MIT OR Apache-2.0) AND Unicode-3.0' "$mit UNICODE LICENSE V3") $true '함께 지켜야 하는 글이 다 있으면 된다'
Assert-Equal (Test-LicenseText 'Apache-2.0' 'Permission to use, copy, modify') $false '아이콘의 글만 든 크레이트를 안다'
Assert-Equal (Test-LicenseText 'Apache-2.0 WITH LLVM-exception' 'Apache License') $true '예외 표기는 보지 않는다'
Assert-Equal (Test-LicenseText 'WTFPL' 'WTFPL') $false '모르는 라이선스면 멈춘다'
Assert-Equal (Test-LicenseText '' $mit) $false '표기가 없으면 멈춘다'

Complete-Test
