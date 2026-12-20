# Task #76 구현계획서: SQL Server 드라이버 1 (연결·실행·취소)

| 항목 | 값 |
|---|---|
| 이슈 | #76 |
| 브랜치 | `task/76-sqlserver-driver` |
| 마일스톤 | P2 |
| 수행계획서 | [task_76.md](task_76.md) |
| 작성일 | 2026-12-19 |
| 승인 | 2026-12-19 작업지시자의 이어서 진행 지시("Phase2 남은 이슈들을 머지까지 계속 해 가면서 쭉 진행해줘")로 진행한다 |

> 각 단계가 끝나면 단계 보고서를 쓰고 커밋한다. 이어서 진행하는 지시가 있어 G3에서 멈추지 않는다. 판정에 실패하거나 범위를 바꿔야 하면 멈춘다.

**목표:** SQL Server 2017~2025에 연결해 T-SQL을 실행하고, 결과 집합 여럿을 묶음으로 받고, 취소하고, 읽기 전용을 지킨다.

## 공통 제약

- 새 외부 의존성을 넣지 않는다. 드라이버는 `dadb-core`, `dadb-driver-net`, 이미 쓰는 크레이트(`tokio`, `tokio-rustls`, `encoding_rs`, `async-trait`, `thiserror`)만 쓴다.
- `app`은 결과 집합 여럿(2단계) 말고는 고치지 않는다. 고쳐야 하면 보고서에 적는다.
- `ResultStream::next_result`의 기본 구현은 "없음"이다. PostgreSQL·SQLite 드라이버와 그 테스트는 고치지 않는다.
- `Value`는 24바이트를 넘지 않는다.
- 비밀번호는 로그인 패킷을 만들 때만 꺼내고, 보낸 뒤 버퍼를 0으로 덮는다. 에러와 `Debug`에 넣지 않는다.
- 서버가 보낸 길이로 메모리를 미리 잡을 때는 상한을 둔다.
- 단계마다: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`(Docker), 단계 보고서, 커밋. 바꾼 코드를 되돌려 테스트가 잡는지(변이 확인) 중요한 것마다 본다.

## 검토 시 주의할 점

| 입력이나 상황 | 확인하는 단계 |
|---|---|
| `GO`가 문자열, 주석, 별칭 안에 있을 때. 줄 앞 공백, `go 3`, `GO;`, `GO -- 주석` | 1 |
| `;` 없는 스크립트에서 `WHERE`를 빌려 오는 판별(앞 `DELETE`에 뒤 `SELECT`의 `WHERE`) | 1 |
| `DROP TABLE IF EXISTS`, `GRANT SELECT, UPDATE`, `ON DELETE CASCADE`, `OFFSET … FETCH`처럼 예약어가 문장 시작이 아닌 자리 | 1 |
| 나누기가 글 끝에서 잘렸을 때(자동완성의 `StatementIndex`) | 1 |
| 첫 결과가 행 0개, 둘째 결과가 행 여럿, 셋째가 에러 | 2, 4 |
| 다음 결과를 여는 사이의 취소, 유휴 닫기, 내보내기 | 2 |
| 토큰이 패킷 경계에서 잘릴 때, 행 중간에서 future를 버릴 때 | 4 |
| Attention이 응답이 끝난 뒤 닿을 때, 요청이 없을 때 | 5 |
| 읽기 전용 연결에서 서버가 보내는 3998과 트랜잭션 상태 알림 | 5 |

---

## 1단계: core 방언

**파일**
- 생성: `crates/core/src/sql_check/lexer/sqlserver.rs`, `crates/core/src/sql_check/tsql.rs`(문장 나누기와 판별), `crates/core/src/sql_check/sqlserver_tests.rs`
- 수정: `sql_check/{mod,lexer,secrets,sort,source}.rs`, `lexer/mysql.rs`(`DELIMITER`), `complete.rs`·`complete/{site,statement_index,keywords,builtins}.rs`, `ident.rs`·`ident/keywords.rs`, `edit/{sql,value}.rs`, `export/sql.rs`, `clippy.toml`

**설계**
- `TokenKind::Separator`: 클라이언트만 아는 줄(`GO [숫자]`, MySQL `DELIMITER x`). 어느 문장에도 들어가지 않고 늘 문장을 끝낸다. `GO 숫자`의 수는 글자에서 읽는다.
- MySQL `DELIMITER`: 문장이 시작할 자리의 줄 처음에서만 본다. 그 뒤로 구분 글자가 나오면 `Semicolon`, `;`는 `Other`다. `DELIMITER ;`로 돌아온다. 구분 글자는 문자열과 주석 안에서는 보지 않는다.
- `StatementIndex`는 `Separator`도 경계로 본다. 구분 글자가 `;`가 아닌 동안에는 검사점을 남기지 않는다. 잘린 조각 끝에 닿은 경계는 믿지 않는다.
- `tsql::leads(sql, tokens)`: 괄호 밖에서 문장을 시작하는 예약어의 위치와 블록 깊이. 앞 문장이 삼키는 예약어(`INSERT … SELECT`, `UPDATE … SET`, `ALTER … DROP`, `GRANT … ON`)와 이어지는 자리(`UNION`, `AS`, `FOR`, `THEN`, `ON`, `,` 뒤)는 뺀다. 문장 나누기와 판별이 이것 하나를 쓴다.
- `statements_to_run`은 고른 영역에서 `GO 숫자`만큼 되풀이한 범위를 돌려준다(상한 10,000).
- 판별: `UPDATE`·`DELETE`의 `WHERE`는 다음 문장 시작 앞까지만 찾는다. `EXEC ('…')`·`sp_executesql N'…'`은 문자열 안을 본다. `CREATE PROCEDURE` 등의 본문은 보지 않는다.
- 이름 따옴표 `[이름]`(`]`는 `]]`). 리터럴: 글자 `N'…'`, 불린 `1`/`0`, 바이트열 `0x…`, 시각은 `T`로 잇는 ISO 8601(서버의 `DATEFORMAT`과 상관없다).
- 미리 보기 `SELECT TOP (200) * FROM …`.

**테스트**(`sqlserver_tests.rs`, `lexer`, `mysql_tests.rs`, `statement_index.rs`)
- [ ] 낱말: `[a]]b]`, `"a""b"`, `N'it''s'`, 겹친 주석, `@x`·`@@x`·`#t`, `0xFF`
- [ ] `GO`: 줄 전체일 때만, 공백·숫자·주석, 문자열·주석 안, 별칭 자리
- [ ] 나누기 규칙 6개와 합친 실제 스크립트(저장 프로시저 배포, 보호 장치, 변수, 커서, `TRY…CATCH`)
- [ ] 이어지는 자리마다 나누지 않음(표로)
- [ ] 위험·읽기·읽기 전용: 수행계획서 1절과 3.3의 표를 그대로
- [ ] `DELIMITER //` 스크립트(mysqldump의 루틴 모양), `$$`, 문자열 안 구분 글자
- [ ] `StatementIndex`: 무작위 편집이 글 전체를 나눈 결과와 같음(SQL Server, MySQL `DELIMITER`)

## 2단계: 결과 집합 여럿과 시각 정밀도

**파일**
- 수정: `core/src/driver.rs`, `core/src/value.rs`와 `value/{order,view}.rs`, `core/src/export/xlsx.rs`, `core/src/edit/value.rs`, `app/src/{session,result_panel,query_state,history_recorder,fake_driver,fake_result}.rs`, `drivers/mysql/src/connection.rs`, `drivers/mysql/tests/query.rs`

**설계**
- `ResultStream::next_result(&mut self) -> Result<bool, QueryError>`(기본 `Ok(false)`). 지금 결과의 남은 행을 버리고 다음 결과로 넘어간다. `true`면 `columns()`가 다음 결과의 열이다. 이것도 어느 await에서 버려도 연결이 어긋나지 않는다. 결과가 없는 문장의 완료는 건너뛴다.
- 세션:
  - 마지막 문장: 결과를 다 받으면(`End`를 보낼 자리) `next_result`를 본다. 있으면 `SessionEvent::ResultEnd`(이 결과는 끝, 실행은 이어진다) 뒤 `Columns`·`Chunk`를 다시 보낸다.
  - 마지막이 아닌 문장: 결과 집합마다 `Earlier`를 보낸다. `index`에 결과 순번을 더한다.
  - 첫 묶음 한도에 걸린 결과는 스크롤을 기다린다.
- 결과 탭: `ResultEnd`를 받으면 `live` 표를 앞 결과 탭으로 옮기고 새 `live` 표를 만든다. 탭 이름은 결과가 둘 이상일 때만 `n-m`이다. 고정, 내보내기, 정렬, 값 패널이 옮긴 탭에서 그대로 되는지 본다.
- 이력: 문장 하나의 행 수는 결과 집합의 합이다.
- MySQL: 응답의 `SERVER_MORE_RESULTS_EXISTS`가 있으면 다음 결과를 이어 준다. 지금은 `CALL`의 둘째 결과부터 버린다.
- `Time`·`Timestamp`·`TimestampTz`에 100나노초 한 자리를 더한다. `TimestampTz`에는 값에 든 오프셋(분)도 더한다. 있으면 PC 시간대 대신 그 오프셋으로 보인다.

**테스트**
- [ ] 세션: 결과 0/1/3개, 행 0개인 결과, 둘째 결과에서 에러, 둘째를 여는 사이 취소, 첫 묶음 한도, 앞 문장의 결과 여럿, 탭 상한
- [ ] 화면: 탭 이름과 순서, 옮긴 탭의 복사·내보내기·고정, 다시 실행하면 비움
- [ ] MySQL: `CALL`의 결과 둘(9.x·8.0·MariaDB), 둘째에서 에러, 첫 결과를 받다 만 뒤 다음 문장
- [ ] 시각: 7자리 표시, 정렬, 오프셋 표시, `size_of::<Value>() == 24`
- [ ] 지금 테스트가 고침 없이 통과

## 3단계: 드라이버 연결

**파일**
- 생성: `crates/drivers/sqlserver/{Cargo.toml,src/{lib,packet,stream,prelogin,login,token,error,read_only,connection}.rs,tests/{common/mod,connect,tls,tunnel,read_only}.rs}`
- 수정: `Cargo.toml`, `crates/drivers/registry/{Cargo.toml,src/lib.rs}`, `clippy.toml`

**설계**
- `packet.rs`: 8바이트 머리글(종류, 상태, 길이, SPID, 번호). 읽기는 소켓에서 받은 만큼 버퍼에 넣고 머리글을 벗긴다. 쓰기는 보내던 자리를 안에 둔다. 둘 다 중간에 버려도 된다.
- `stream.rs`: `PreloginIo`(핸드셰이크 동안 TLS 레코드를 PRELOGIN 패킷에 감싸고, 끝나면 그대로 통과)와 `Stream::{Plain, Tls}`.
- `prelogin.rs`·`login.rs`: 버전, 암호화, LOGIN7(호스트 이름은 보내지 않는다. 앱 이름, DB, 언어는 서버 기본). 비밀번호 뒤섞기. 보낸 뒤 0으로 덮는다.
- 로그인 응답: `LOGINACK`, `ENVCHANGE`(DB, 패킷 크기, collation, 라우팅), `ERROR`. 18456은 `Rejected`, 4060도 `Rejected`.
- 연결 뒤 설정: `SET TEXTSIZE 2147483647`, ANSI 설정은 LOGIN7의 ODBC 옵션으로 켠다(`QUOTED_IDENTIFIER`, `ANSI_NULLS` 등. 인덱싱된 뷰와 계산 열 때문에 필요하다).
- 읽기 전용: 머리글을 실행하고 `XACT_STATE()`가 -1인지 본다.

**테스트**: 로그인 성공·비밀번호 틀림·DB 없음·닿지 않음·시간 초과, `TlsMode` 다섯 가지와 인증서 실패 갈래(자체 서명, 이름 다름, CA 파일 없음), 터널, 앱 이름, 읽기 전용 확인, 비밀번호가 에러에 없음. 버전 2017·2019·2022·2025(CI는 2022).

## 4단계: 실행

**파일**
- 생성: `src/{types,decode,collation,rows}.rs`, `tests/{query,types,streaming,results}.rs`
- 수정: `src/{connection,token,error}.rs`

**설계**
- 토큰 읽기는 "모자라면 되돌아가 더 받는" 커서다. 행은 열 하나씩 이어 읽고, PLP 값은 조각마다 쌓는다.
- 타입 대응은 아키텍처 문서에 표로 적는다. 정수·실수·`bit`, `decimal`·`money`(글자), 날짜·시각, `uniqueidentifier`(바이트 순서 바꿈), 글자(collation의 코드 페이지), `varbinary`·`rowversion`·UDT(바이트열), `xml`(글자), `sql_variant`(안의 타입).
- `rows_affected`: `DONE`의 수를 더한다. 하나도 없으면 프로시저 안(`DONEINPROC`)의 수를 더한다(ADO.NET과 같다).
- 에러: 첫 에러를 앞세우고, 뒤 에러와 함께 온 메시지는 `detail`에 잇는다. 응답은 끝까지 읽은 뒤 돌려준다. 배치 안의 줄 번호는 그 줄 첫 글자의 위치로 바꾼다. 프로시저 안의 줄이면 위치 대신 `detail`에 프로시저 이름과 줄을 적는다.

**테스트**: 타입마다 경계값과 NULL, 8000바이트를 넘는 값, 한글과 이모지(`varchar` 한국어·UTF-8 collation, `nvarchar`), 결과 집합 여럿, 결과와 행 수가 섞인 프로시저, 에러 뒤 이어지는 결과, 묶음 한도, 행 중간에 버린 뒤 이어 받기, 4096열. 한 바이트씩 먹이는 단위 테스트.

## 5단계: 취소, 트랜잭션, 읽기 전용

**파일**: `src/{cancel,connection,read_only}.rs`, `tests/{cancel,transaction,read_only}.rs`

**설계**
- 쓰기 쪽 잠금 안의 상태: 기다리는 요청 여부, Attention을 보냈는지. 취소는 요청이 있을 때만 보낸다.
- `DONE_ATTN`까지 읽은 뒤 `QueryError::Cancelled`. 응답이 먼저 끝났으면 따로 오는 확인 응답을 다음 요청 앞에서 읽는다.
- core `CancelHandle::cancel`의 계약 글에, 같은 연결의 순서로 막는 프로토콜은 보낸 뒤 돌아와도 된다고 적는다.
- 트랜잭션 상태: `ENVCHANGE` 8·9·10·17의 설명자. 읽기 전용 연결은 늘 `Idle`이다.
- `read_cancel_keeps_transaction`: Attention은 `XACT_ABORT`가 꺼져 있으면 트랜잭션을 남긴다. 통합 테스트로 확인한 값으로 정한다.
- 읽기 전용: 배치마다 머리글을 같은 줄에 붙인다. 에러 위치를 머리글만큼 당긴다. 3998은 삼킨다. `lifts_read_only`면 보내지 않는다.

**테스트**: 실행 중·받는 중·받지 않는 동안·끝난 뒤 취소, 취소 뒤 다음 문장, 트랜잭션 안의 취소, 늦은 취소 200회, `BEGIN`·`COMMIT`·`ROLLBACK`·저장점·끊김의 상태, 커밋 방식, 수행계획서 1절 표의 쓰기와 우회.

## 6단계: 마무리

- [ ] DBeaver 가져오기: `sqlserver` 계열 드라이버 ID를 대응한다.
- [ ] CI: 2022 컨테이너로 통합 테스트. 시간과 남은 디스크를 본다.
- [ ] `scripts/check_cancel.ps1`에 SQL Server. 앱에서 연결, 결과 탭 여럿, 취소를 자식 세션에서 확인하고 화면을 찍는다.
- [ ] 측정: 실행 파일 크기, 콜드 스타트, 대기 메모리(자식 세션에서 `main`과 번갈아).
- [ ] 문서: `architecture.md`(드라이버 절, 타입 표, 읽기 전용, 결과 집합 여럿), `tech_stack.md`(SQL Server 행), `roadmap.md`(순서안 메모), `README`의 지원 DB.
- [ ] 최종 검토: 서브에이전트 하나에 변경 전체를 보이고 고친다.

---

## 마무리: 최종 보고서와 PR

- [ ] 최종 보고서 `mydocs/report/task_76_report.md`, 커밋 `Task #76: 최종 보고서`
- [ ] push와 PR(`closes #76`), CI 통과 확인
- [ ] 머지: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
