# Task #19 5단계 보고서: 확인·측정·문서

| 항목 | 값 |
|---|---|
| 이슈 | #19 |
| 브랜치 | `task/19-tls-connection` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_19.md](../plans/task_19.md) |
| 구현계획서 | [task_19_impl.md](../plans/task_19_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 작업지시자의 "쭉 진행" 지시(2026-11-24)로 멈추지 않고 진행. 한글 입력 확인은 PC 잠금으로 미뤘다가 작업지시자가 잠금을 푼 뒤(2026-11-25) 마쳤다(3.5) |

## 1. 한 일

- **측정 모드 TLS**
  - `DADB_PROBE_TLS`: 값은 연결 파일과 같다(`disable`, `prefer`, `require`, `verify-full`). 없으면 `disable`이다. 모르는 값이면 측정 연결을 하지 않는다.
  - `parse_probe_tls`와 단위 테스트, `main.rs` 연결
- **스크립트**
  - `measure_memory.ps1`, `check_cancel.ps1`: `-Tls`(측정 모드 연결의 TLS 모드)
  - `measure_scroll.ps1`, `check_ime.ps1`: 물려받은 `DADB_PROBE_TLS`를 지운다.
  - `check_ime.ps1`: 대상에 `CA 파일`을 더했다.
    - 대화상자를 열면 TLS 선택 상자를 펼쳐 키보드(아래 화살표 3번, Enter)로 "인증서 검증(전체)"를 고른다. 펼친 목록의 항목은 UI Automation에 보이지 않는다. 고른 값은 선택 상자의 값(ValuePattern)으로 확인한다.
    - C3(Enter 저장)는 `tls_ca_file` 줄로 센다. 홑따옴표 값도 센다.
- **문서**
  - [아키텍처](../tech/architecture.md)
    - Driver trait 절: `Connection::transport`, TLS 모드 표, `ConnectError::Tls`
    - 연결 저장 절: 형식 2와 이전 규칙
  - [성능 측정](../manual/perf_measurement.md): `DADB_PROBE_TLS`·`-Tls`, TLS 측정 컨테이너(Debian 이미지의 자체 서명 인증서), Git Bash 경로 바뀜 주의
  - [IME 체크리스트](../manual/ime_checklist.md): CA 파일 칸
  - [GPUI 작업 시 주의](../manual/gpui_guide.md): `Input`을 쓸 수 없게 할 때는 요소에 넘긴다(4단계에서 찾음).
- **#29 이슈 댓글**: 터널로 붙으면 "전체"가 이름 검증에 실패하므로 "CA만"과 CA 파일을 쓴다는 점, 취소 요청도 같은 터널로 가야 한다는 점을 적었다([댓글](https://github.com/johndoekim/DA-DB/issues/29#issuecomment-7146061482)).

## 2. 계획과 달라진 점

- **실제 앱 확인**(4단계에서 옮겨 옴)
  - PC가 잠금 화면이라 화면 캡처 대신 UI Automation으로 상태 줄 문구를 읽었다(3.3).
  - 실제 드라이버로 TLS 컨테이너에 측정 모드 연결을 했고, 서버 쪽 `pg_stat_ssl`과 견줬다.
  - 대화상자 화면은 잠금이 풀린 뒤 캡처해 확인했다(3.6).
- **한글 입력 확인을 미뤘다가 마쳤다.**
  - `check_ime.ps1`은 앱 창이 맨 앞이 아니면 키를 보내지 않고 멈춘다. 잠금 화면에서는 앱 창이 맨 앞이 될 수 없어서 미뤘다.
  - 작업지시자가 잠금을 푼 뒤 돌렸다(3.5).
  - 첫 실행은 TLS 선택 상자의 항목을 이름으로 찾지 못해 멈췄다. 펼친 목록의 항목이 UI Automation에 보이지 않아서다. 키보드로 고르게 고친 뒤 다시 돌렸다.
- **측정 컨테이너 이름과 포트**: 문서의 `dadb-measure`, `dadb-measure-tls` 대신 `dadb-measure19`(55442), `dadb-measure19-tls`(55443)로 띄웠다. 이미 떠 있던 `dadb-measure`의 비밀번호를 몰라서 새로 띄웠다.

## 3. 테스트와 확인 결과

### 3.1 테스트

```
cargo test -p dadb-app probe_connect
test probe_connect::tests::parse_probe_tls_reads_file_values ... ok   (구현 전: error[E0432]: unresolved import `super::parse_probe_tls`)

cargo test --workspace
test result: ok 15개, 통과 합계 240, 실패 0
```

- `cargo fmt --all --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 경고 없음
- `cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings`: 경고 없음
- PowerShell 스크립트 문법 확인(`Parser::ParseFile`): `check_ime.ps1`, `measure_memory.ps1`, `check_cancel.ps1`, `measure_scroll.ps1` 오류 0
- 문서 확인 C1~C4: C2~C4 출력 없음. C1은 템플릿 자리표시 링크 5개(1단계와 같다)

### 3.2 기기

- CPU: 13th Gen Intel(R) Core(TM) i5-1340P (12코어 16스레드)
- RAM: 31.7 GB
- GPU: NVIDIA GeForce RTX 3050 4GB Laptop GPU (드라이버 32.0.15.7602), Intel(R) Iris(R) Xe Graphics (드라이버 31.0.101.3688)
- OS: Windows 25H2 (빌드 26200.9711), 디스플레이 배율 100%
- 저장장치: SAMSUNG MZVL21T0HCLR-00B00 (SSD)

### 3.3 실제 앱 확인(release, 실제 드라이버)

측정 모드 연결로 앱을 띄우고, 상태 줄 문구는 UI Automation으로 읽었다. 서버 쪽 TLS 여부는 컨테이너의 `pg_stat_ssl`(앱 연결 `application_name='DA-DB'`)로 확인했다.

| 서버 | `DADB_PROBE_TLS` | 상태 줄 | 서버 `ssl` |
|---|---|---|---|
| TLS(자체 서명) | `disable` | 연결됨: postgres@localhost:55443/postgres · 암호화 안 됨 | f |
| TLS(자체 서명) | `prefer` | 연결됨: postgres@localhost:55443/postgres · TLS | t |
| TLS(자체 서명) | `require` | 연결됨: postgres@localhost:55443/postgres · TLS | t |
| TLS(자체 서명) | `verify-full` | 연결 실패: 서버 인증서를 발급한 기관을 믿을 수 없다. 그 서버의 CA 파일을 지정하거나, 암호화만 하려면 TLS 모드를 "필수"로 바꾼다 | – |
| TLS 없음 | `prefer` | 연결됨: postgres@localhost:55442/postgres · 암호화 안 됨 | f |
| TLS 없음 | `require` | 연결 실패: 서버가 TLS를 지원하지 않는다. 서버에서 TLS를 켜거나 TLS 모드를 "가능하면"으로 바꾼다 | – |

- 상태 줄의 암호화 표시가 서버 쪽 값과 모두 맞는다.
- `verify-full`(CA 파일 없음)은 OS 검증기(Windows) 경로다. 공인 CA 서버에서 성공하는 경로는 확인하지 못했다. 그런 서버가 없다(최종 보고 때 작업지시자에게 묻는다).

### 3.4 측정(release)

| 지표 | 변경 전(1단계 처음, 같은 날) | 변경 후 | 목표·기준 | 판정 |
|---|---|---|---|---|
| 콜드 스타트 중앙값(10회) | 181 ms | 185.5 ms(최대 199 ms) | 1초 미만 | 통과 |
| 대기 메모리, 평문 연결(Private Bytes 5회 중앙값) | #18 105.6 MB | 105.7 MB | 150 MB 미만 | 통과 |
| 대기 메모리, TLS 연결(`-Tls require`) | – | 105.7 MB | 150 MB 미만 | 통과 |
| 쿼리 취소, 평문(5회) | #18 다음 프레임 16 ms, 서버 13 ms | 다음 프레임 최대 17 ms, 서버 멈춤 최대 31 ms·중앙값 24 ms, 연결 유지 | 다음 프레임, 1초 안, 연결 유지 | 통과 |
| 쿼리 취소, TLS(`-Tls require`, 5회) | – | 다음 프레임 최대 17 ms, 서버 멈춤 최대 27 ms·중앙값 10 ms, 연결 유지 | 같음 | 통과 |
| 실행 파일 | 41,354,240 B | 43,421,696 B(+2,067,456 B, +5.0%) | 기록 | – |

- **실행 파일**
  - 1단계(TLS 크레이트) 몫은 +1,586,688 B다.
  - 나머지 +480,768 B는 4단계 화면이 GPUI Kit `Select`를 처음 쓰면서 링크된 코드로 본다. 그전까지 `Select`를 쓰는 화면이 없었다.
- **대기 메모리**: TLS 연결과 평문 연결의 차이는 0.0 MB(Private Bytes 중앙값)다. rustls 설정과 세션 상태가 측정 단위 아래다.
- **쿼리 취소**
  - TLS로 연결해도 취소 요청이 TLS로 나가고 1초 기준 안에서 멈춘다. 로컬 컨테이너라 핸드셰이크 왕복이 측정 간격(20 ms)보다 작다.
  - 평문과 TLS의 서버 멈춤 중앙값 차이(24 ms, 10 ms)는 확인 간격 편차다.
- **10만 행 스크롤**: 재지 않았다. 결과 표를 그리는 경로가 바뀌지 않았다([성능 측정](../manual/perf_measurement.md) 1절). 복호화는 tokio 작업 스레드에서 하고, 화면에서 바뀐 것은 상태 줄 문구뿐이다.

### 3.5 한글 입력(Windows, Microsoft IME)

PC 잠금 중에는 스크립트의 안전장치대로 키를 하나도 보내지 않고 멈췄다("앱 창이 맨 앞이 아니다"). 잠금을 푼 뒤 release 빌드(최종 검토 반영 포함)로 돌렸다.

```
pwsh scripts/check_ime.ps1
SQL 에디터 C1~C9: 모두 통과
연결 이름, 호스트, 사용자, DB C1~C8: 모두 통과(C3는 Enter로 저장, 각 칸 = '한글')
CA 파일 C1: 통과 '한글 '
CA 파일 C2: 통과 '한글 입력 '
CA 파일 C3: 통과 (Enter로 저장, tls_ca_file = '한글')
CA 파일 C4: 통과 '한글,'
CA 파일 C5: 통과 '한글;'
CA 파일 C6: 통과 '한글''
CA 파일 C7: 통과 'SELECT '한글 입력 테스트', 이름 FROM 사용자;'
CA 파일 C8: 통과 '韓'
판정(값 비교 케이스): 모두 통과
```

- 캡처(`target/measure/ime-20261125-080837/`)를 보고 판정했다.
  - 체크리스트 1번(조합 표시): `CA 파일-C1-gksr.png`에서 조합 중인 "한ㄱ"이 밑줄과 함께 보인다.
  - 5번(후보창 위치): `CA 파일-C8-hanja.png`에서 한자 후보창이 CA 파일 칸의 커서 바로 아래에 뜬다.
- 키체인 확인: 확인 중 만든 키체인 항목이 없다(스크립트가 "키체인: 실패"를 내지 않았다).

### 3.6 대화상자 화면

release 빌드로 새 연결 대화상자를 열어 캡처했다(작업용 스크립트, 저장소에 넣지 않음).

- **새 연결(가능하면)**: TLS 줄에 "가능하면"과 설명 "서버가 받으면 암호화한다. 인증서는 검증하지 않는다"가 보인다. CA 파일 칸과 "찾아보기…"는 흐리게 막혀 있다.
- **선택 상자를 펼침**: 다섯 모드가 화면 순서대로 보이고 지금 값에 체크 표시가 있다.
- **인증서 검증(전체)로 바꿈**
  - 설명이 "인증서와 호스트 이름을 검증한다"로 바뀐다.
  - CA 파일 칸과 "찾아보기…"를 쓸 수 있다. 칸 안내는 "비우면 OS 인증서 저장소로 검증한다"다.
- **비밀번호 칸**: 한글 입력 캡처에서 "비밀번호를 키체인에 저장"을 끈 상태의 비밀번호 칸이 흐리게 막혀 있다(4단계에서 고친 #18 문제).

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 측정 컨테이너 `dadb-measure19`, `dadb-measure19-tls`는 측정을 마친 뒤 지웠다.
- OS 검증기가 공인 CA 서버에서 성공하는 경로는 확인하지 못했다. 최종 보고서의 남은 일에 적는다.
