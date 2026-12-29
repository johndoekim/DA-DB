#Requires -Version 7.0
<#
.SYNOPSIS
배포본에 넣는 제3자 고지(packaging/THIRD-PARTY-NOTICES.txt)를 의존성에서 만든다(mydocs/manual/windows_package.md).

.DESCRIPTION
  pwsh scripts/third_party_notices.ps1          # 다시 만든다. 의존성을 바꾼 뒤 돌리고 함께 커밋한다
  pwsh scripts/third_party_notices.ps1 -Check   # 커밋한 파일이 지금 의존성과 맞는지만 본다. 다르면 1로 끝난다

Windows 배포본에 들어가는 크레이트(빌드와 시험에만 쓰는 것은 뺀다)마다 그 안에 든 라이선스 파일을 고치지 않고 모은다. 글이 빠진
크레이트에는 packaging/licenses/에 그 프로젝트의 저장소에서 가져와 둔 글을 더한다. 그래도 라이선스 표기가 요구하는 글이 없으면
이름을 알리고 멈춘다.
Linux에서도 결과가 같다.
#>
param([switch]$Check)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$Target = 'x86_64-pc-windows-msvc'
$Output = Join-Path $root 'packaging/THIRD-PARTY-NOTICES.txt'
# 함께 배포하는 DuckDB 엔진의 버전. 올릴 때는 packaging/licenses/duckdb.txt도 그 태그의 LICENSE와 third_party/*/LICENSE로 바꾼다.
$DuckDb = 'v2.0.1'

# 라이선스 글이 빠진 크레이트와 packaging/licenses/의 글. 그 프로젝트의 저장소에서 크레이트를 낸 커밋의 파일이다.
# mac은 저장소에도 파일이 없어, 크레이트가 허락한 둘(MIT, Apache-2.0) 가운데 저작권 줄이 필요 없는 Apache-2.0을 쓴다.
$MissingTexts = @{
  'accesskit'            = 'accesskit.txt', 'accesskit-chromium.txt'
  'accesskit_consumer'   = 'accesskit.txt', 'accesskit-chromium.txt'
  'accesskit_windows'    = 'accesskit.txt', 'accesskit-chromium.txt'
  'delegate'             = , 'delegate.txt'
  'gpui-kit'             = , 'gpui-kit.txt'
  'gpui-kit-assets'      = , 'gpui-kit.txt'
  'lyon_geom'            = , 'lyon.txt'
  'lyon_path'            = , 'lyon.txt'
  'mac'                  = , 'apache-2.0.txt'
  'pageant'              = , 'apache-2.0.txt'
  'profiling'            = , 'profiling.txt'
  'profiling-procmacros' = , 'profiling.txt'
  'russh'                = , 'apache-2.0.txt'
  'russh-cryptovec'      = , 'apache-2.0.txt'
  'russh-util'           = , 'apache-2.0.txt'
  'rust-i18n-macro'      = , 'rust-i18n.txt'
  'rust-i18n-support'    = , 'rust-i18n.txt'
  'seahash'              = , 'seahash.txt'
  'svg_fmt'              = , 'svg_fmt.txt'
  'taffy'                = , 'taffy.txt'
  'tree-sitter-json'     = , 'tree-sitter-json.txt'
  'zune-inflate'         = , 'zune-inflate.txt'
}

# 글자 값의 차례로 늘어놓는다. 언어 설정에 따라 순서가 달라지면 PC마다 결과가 다르다.
function Get-Ordered([object[]]$items, [scriptblock]$key) {
  $sorted = [Collections.Generic.SortedDictionary[string, object]]::new([StringComparer]::Ordinal)
  foreach ($item in $items) { $sorted.Add((& $key $item), $item) }
  $sorted.Values
}

# 라이선스 글로 볼 파일. MIT를 골라 쓸 수 있고 그 파일이 있으면 Apache-2.0과 Unlicense의 글은 뺀다.
function Select-LicenseFile([string[]]$names, [string]$license) {
  $found = @($names | Where-Object { $_ -match '^(licen[cs]e|copying|copyright|notice|unlicense)' -and $_ -notmatch '\.(rs|html)$' })
  $choice = $license -match '\bOR\b|/' -and $license -notmatch '\bAND\b'
  if ($choice -and @($found -match 'mit').Count) { $found = @($found | Where-Object { $_ -notmatch 'apache|unlicense|zlib|bsl|boost' }) }
  Get-Ordered $found { $args[0] }
}

# 'cargo tree'의 줄('이름 v버전 (경로나 proc-macro)')에서 이름과 버전.
function Read-TreeLine([string]$line) {
  if ($line -match '^(\S+) v(\S+)') { "$($Matches[1]) $($Matches[2])" }
}

# 줄 끝과 앞뒤 빈 줄만 고른다. 글은 바꾸지 않는다.
function Format-LicenseText([string]$text) {
  (($text -replace "^\uFEFF", '' -replace "`r`n?", "`n") -split "`n" | ForEach-Object { $_.TrimEnd() }) -join "`n" -replace '^\n+|\n+$', ''
}

# 라이선스마다 그 글에만 있는 구절. 여기 없는 라이선스는 글이 없는 것으로 보아 멈춘다.
$Phrases = @{
  '0BSD'                 = 'Permission to use, copy, modify'
  'Apache-2.0'           = 'Apache License'
  'BSD-2-Clause'         = 'Redistribution and use in source and binary forms'
  'BSD-3-Clause'         = 'Redistribution and use in source and binary forms'
  'BSL-1.0'              = 'Boost Software License'
  'CC0-1.0'              = 'CC0 1.0 Universal'
  'CDLA-Permissive-2.0'  = 'Community Data License Agreement'
  'ISC'                  = 'Permission to use, copy, modify'
  'MIT'                  = 'free of charge, to any person'
  'MPL-2.0'              = 'Mozilla Public License'
  'Unicode-3.0'          = 'UNICODE LICENSE V3'
  'Unlicense'            = 'released into the public domain'
  'Zlib'                 = "provided 'as-is'"
}

# 라이선스 표기('(MIT OR Apache-2.0) AND Unicode-3.0')가 요구하는 글이 다 있는가. 아이콘 같은 덧붙은 글만 든 크레이트가 있다.
function Test-LicenseText([string]$license, [string]$text) {
  $flat = $text -replace '\s+', ' '
  foreach ($term in $license -split '\bAND\b') {
    $names = $term -replace '[()]', '' -replace '\bWITH\s+\S+', '' -split '\bOR\b|/' | ForEach-Object Trim
    if (-not ($names | Where-Object { $Phrases.ContainsKey($_) -and $flat.Contains($Phrases[$_]) })) { return $false }
  }
  $true
}

function Get-Package {
  $lines = cargo tree -p dadb-app --target $Target -e normal --locked --prefix none -f '{p}' --manifest-path (Join-Path $root 'Cargo.toml')
  if ($LASTEXITCODE -ne 0) { throw 'cargo tree가 실패했다' }
  $shipped = [Collections.Generic.HashSet[string]]::new([string[]]@($lines | ForEach-Object { Read-TreeLine $_ }))
  $metadata = cargo metadata --locked --format-version 1 --filter-platform $Target --manifest-path (Join-Path $root 'Cargo.toml')
  if ($LASTEXITCODE -ne 0) { throw 'cargo metadata가 실패했다' }
  # source가 없으면 이 저장소의 크레이트다.
  $packages = @(($metadata | ConvertFrom-Json -AsHashtable).packages |
      Where-Object { $_.source -and $shipped.Contains("$($_.name) $($_.version)") } |
      ForEach-Object { [pscustomobject]@{ Name = $_.name; Version = $_.version; License = $_.license; Folder = Split-Path $_.manifest_path -Parent } })
  Get-Ordered $packages { "$($args[0].Name) $($args[0].Version)" }
}

function New-Notice([object[]]$packages) {
  $users = [ordered]@{}
  $missing = @()
  foreach ($package in $packages) {
    $files = @(Select-LicenseFile (Get-ChildItem -LiteralPath $package.Folder -File).Name $package.License | ForEach-Object { Join-Path $package.Folder $_ })
    if ($MissingTexts.ContainsKey($package.Name)) { $files += $MissingTexts[$package.Name] | ForEach-Object { Join-Path $root "packaging/licenses/$_" } }
    $texts = @($files | ForEach-Object { Format-LicenseText (Get-Content -LiteralPath $_ -Raw) })
    if (-not (Test-LicenseText $package.License ($texts -join "`n"))) { $missing += "$($package.Name) $($package.Version) ($($package.License))"; continue }
    foreach ($text in $texts) {
      if (-not $users.Contains($text)) { $users[$text] = [Collections.Generic.List[string]]::new() }
      $users[$text].Add("$($package.Name) $($package.Version)")
    }
  }
  if ($missing.Count) { throw "라이선스 글이 없다. 그 프로젝트의 저장소에서 가져와 packaging/licenses/에 두고 `$MissingTexts에 적는다:`n$($missing -join "`n")" }

  $line = '=' * 80
  $out = [Text.StringBuilder]::new()
  [void]$out.Append(@"
DA-DB 제3자 소프트웨어 고지

DA-DB에는 아래 소프트웨어가 들어 있다. 각각의 저작권은 그 저작권자에게 있고, 뒤에 붙인 라이선스를 따른다.
고치지 않고 썼다. 소스는 https://crates.io/crates/<이름>/<버전> 에서 받을 수 있다.

DuckDB $DuckDb(duckdb.dll)은 공식 배포본을 고치지 않고 함께 넣었다. 소스는 https://github.com/duckdb/duckdb/tree/$DuckDb 에서 받을 수 있다.
SQLite(libsqlite3-sys에 들어 있다)는 저작권이 없는 공개 소프트웨어다(https://sqlite.org/copyright.html).
아이콘은 Lucide(gpui-kit-assets에 들어 있다)다.

$line
들어 있는 소프트웨어
$line

Rust 표준 라이브러리: MIT OR Apache-2.0
DuckDB ${DuckDb}: MIT(안에 든 것의 라이선스는 뒤에 함께 붙였다)

"@.Replace("`r`n", "`n"))
  foreach ($package in $packages) { [void]$out.Append("$($package.Name) $($package.Version): $($package.License)`n") }
  $rust = Format-LicenseText (Get-Content -LiteralPath (Join-Path $root 'packaging/licenses/rust.txt') -Raw)
  [void]$out.Append("`n$line`nRust 표준 라이브러리`n$line`n`n$rust`n")
  $duck = Format-LicenseText (Get-Content -LiteralPath (Join-Path $root 'packaging/licenses/duckdb.txt') -Raw)
  [void]$out.Append("`n$line`nDuckDB $DuckDb 와 그 안에 든 소프트웨어`n$line`n`n$duck`n")
  foreach ($text in $users.Keys) { [void]$out.Append("`n$line`n$($users[$text] -join ', ')`n$line`n`n$text`n") }
  $out.ToString()
}

$notice = New-Notice @(Get-Package)
if (-not $Check) {
  [IO.File]::WriteAllText($Output, $notice, [Text.UTF8Encoding]::new($false))
  "만듦: $Output ($([math]::Round((Get-Item $Output).Length / 1KB)) KB)"
  exit 0
}
$current = (Test-Path $Output) ? (Get-Content -LiteralPath $Output -Raw).Replace("`r`n", "`n") : ''
if ($current -ceq $notice) { '제3자 고지가 의존성과 맞다'; exit 0 }
'제3자 고지가 의존성과 다르다. pwsh scripts/third_party_notices.ps1을 돌리고 함께 커밋한다'
Compare-Object ($current -split "`n") ($notice -split "`n") | Select-Object -First 20 | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)" }
exit 1
