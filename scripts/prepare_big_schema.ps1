#Requires -Version 7.0
<#
.SYNOPSIS
스키마 트리 측정용 큰 스키마를 테스트 컨테이너에 만든다(#24).

.DESCRIPTION
컨테이너 안의 psql로 빈 스키마 bulk_001~bulk_{Schemas-1}과 스키마 big을 만들고, big에 테이블 t00001~t{Tables}를 만든다.
테이블마다 int 열 c01~c{Columns}가 있다. -Functions를 주면 big에 함수 f00001~f{Functions}도 만든다(#68, 함수 폴더 측정).
이미 있으면 지우고 다시 만든다. 걸린 시간을 출력한다.

테이블을 한 트랜잭션에서 수천 개 만들거나 지우면 잠금 테이블(max_locks_per_transaction)이 넘친다. 그래서 문장을 psql의
\gexec로 하나씩 보내 문장마다 커밋한다.

측정(대기 메모리, 10만 행 스크롤)은 이 DB에 측정 모드로 연결해 -Expand big으로 big을 펼친 채 잰다
(mydocs/manual/perf_measurement.md). 테스트 컨테이너에만 쓴다.

.EXAMPLE
pwsh scripts/prepare_big_schema.ps1 -Container dadb-measure
pwsh scripts/prepare_big_schema.ps1 -Container dadb-measure -Functions 1000
#>
param(
  [Parameter(Mandatory)] [string]$Container,
  [string]$Database = 'postgres',
  [string]$User = 'postgres',
  # big을 넣은 스키마 수. 나머지는 빈 bulk_ 스키마다.
  [ValidateRange(1, 999)] [int]$Schemas = 500,
  [ValidateRange(1, 99999)] [int]$Tables = 10000,
  [ValidateRange(1, 99)] [int]$Columns = 20,
  # big에 만들 함수 수(int 인자 하나를 받는 SQL 함수). 0이면 만들지 않는다.
  [ValidateRange(0, 99999)] [int]$Functions = 0
)
$ErrorActionPreference = 'Stop'

$script = @'
\set ON_ERROR_STOP on
SELECT format('DROP TABLE IF EXISTS big.%I', c.relname)
  FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
 WHERE n.nspname = 'big' AND c.relkind = 'r' \gexec
DROP SCHEMA IF EXISTS big CASCADE;
SELECT format('DROP SCHEMA IF EXISTS %I CASCADE', nspname)
  FROM pg_catalog.pg_namespace WHERE nspname LIKE 'bulk\_%' \gexec
SELECT format('CREATE SCHEMA %I', 'bulk_' || lpad(i::text, 3, '0'))
  FROM generate_series(1, :schemas - 1) AS i \gexec
CREATE SCHEMA big;
SELECT format('CREATE TABLE big.%I (%s)', 't' || lpad(i::text, 5, '0'),
              (SELECT string_agg(format('c%s int', lpad(n::text, 2, '0')), ', ')
                 FROM generate_series(1, :columns) AS n))
  FROM generate_series(1, :tables) AS i \gexec
SELECT format('CREATE FUNCTION big.%I(a int) RETURNS int LANGUAGE sql IMMUTABLE AS %L',
              'f' || lpad(i::text, 5, '0'), 'SELECT a + ' || i)
  FROM generate_series(1, :functions) AS i \gexec
SELECT (SELECT count(*) FROM pg_catalog.pg_namespace WHERE nspname = 'big' OR nspname LIKE 'bulk\_%') AS schemas,
       (SELECT count(*) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = 'big' AND c.relkind = 'r') AS tables,
       (SELECT count(*) FROM pg_catalog.pg_proc p JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace
         WHERE n.nspname = 'big') AS functions;
'@

$watch = [Diagnostics.Stopwatch]::StartNew()
$output = $script | docker exec -i $Container psql -U $User -d $Database -q -At `
  -v schemas=$Schemas -v tables=$Tables -v columns=$Columns -v functions=$Functions 2>&1
if ($LASTEXITCODE -ne 0) {
  $output | Select-Object -Last 5 | ForEach-Object { Write-Output $_ }
  throw "큰 스키마를 만들지 못했다(psql 종료 코드 $LASTEXITCODE)"
}
$watch.Stop()
$counts = ($output | Select-Object -Last 1) -split '\|'
Write-Output ('스키마 {0}개, big의 테이블 {1}개(열 {2}개씩)와 함수 {3}개를 만들었다: {4:N1}초' -f $counts[0], $counts[1], $Columns, $counts[2],
  $watch.Elapsed.TotalSeconds)
