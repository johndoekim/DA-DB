# Task #21 4단계 보고서: interval, timetz, inet, money

| 항목 | 값 |
|---|---|
| 이슈 | #21 |
| 브랜치 | `task/21-pg-values-messages` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_21.md](../plans/task_21.md) |
| 구현계획서 | [task_21_impl.md](../plans/task_21_impl.md) |
| 작성일 | 2026-11-25 |
| 승인 | 작업지시자의 "승인받지 말고 pr 전까지 쭉 진행" 지시(2026-11-25)로 멈추지 않고 진행 |

## 1. 한 일

- **core**
  - `value/interval.rs`: `Interval { months, days, micros }`
    - PostgreSQL 기본 형식(`IntervalStyle = postgres`)으로 표시한다. 부호 규칙과 `infinity`·`-infinity`(PostgreSQL 17+)를 포함한다.
  - `value/network.rs`: `Inet`, `InetKind::{Inet, Cidr}`
    - IPv6는 PostgreSQL `inet_net_ntop_ipv6` 규칙으로 쓴다. 0 단어 2개 이상의 가장 긴 구간을 `::`로 줄이고, IPv4를 담은 주소는 점 표기로 쓴다.
    - 접두사 `/n`은 cidr이거나 주소 길이가 아닐 때 붙인다.
  - `value.rs`: `TimeTz { time, offset_seconds }`. 표시는 값의 오프셋 그대로다(`12:00:00+09`). ±16시간 이상의 오프셋은 `None`이다.
  - `Value::{TimeTz, Interval, Inet}`, `ColumnKind::{TimeTz, Interval, Inet}`. `lib.rs`에서 내보낸다.
- **PostgreSQL 드라이버**
  - `decode.rs`
    - `Decoder::{Interval, TimeTz, Inet, Money(u8)}`
    - `decoder_for(ty, money_scale)`: money인데 소수 자리를 모르면 `(money)`
    - `needs_money_scale`: 배열·범위·다중 범위·도메인의 안 타입과 복합 필드를 따라간다.
    - `money_text`, `DecodeError::Malformed`
    - timetz의 바이너리 시간대는 UTC 서쪽이 +라서 부호를 바꾼다.
  - `connection.rs`: 매개변수 검사 다음, money가 든 열이 있으면 `SELECT scale(1::money::numeric)`으로 소수 자리를 묻는다. 결과 스트림을 열기 전이다.
- **app** `result_panel.rs`: `TimeTz` 너비 130, `Interval`·`Inet` 200. 셋 다 숫자 정렬(오른쪽)이 아니다.

## 2. 계획과 달라진 점

- **inet은 서버 `::text`가 아니라 출력 함수와 비교한다.** 서버의 `inet → text` 변환(`network_show`)은 접두사가 주소 길이여도 `/32`를 붙인다(`127.0.0.1/32`). 출력 함수 `inet_out`이 보이는 것은 `127.0.0.1`이다. psql과 배열 안의 원소(5단계)도 출력 함수를 따르므로 그쪽에 맞췄다.
  - 통합 테스트에 `SAME_AS_OUTPUT` 목록을 따로 두고 `format('%s', …)`(출력 함수)와 비교한다.
  - 수행계획서 3.1절의 "서버 `::text`와 같게"는 대부분 출력 함수와 같다. 다른 것은 불린(`::text`는 `true`, 출력 함수는 `t`)과 inet이다. 최상위 불린은 지금처럼 `true`, inet은 출력 함수로 둔다. 6단계에 아키텍처 문서에 적는다.
- **지금 테스트 하나의 예를 바꿨다.** `columns_report_name_type_and_kind`는 interval을 "해석하지 않는 타입"의 예로 썼다. 이제 interval을 해석하므로 macaddr로 바꿨다.
- **`unknown_type_shows_its_name`**: 같은 이유로 interval 대신 macaddr로 바꿨다.
- **통합 테스트는 구현 뒤에 처음 돌렸다.** 단위 테스트는 구현 전에 실패(컴파일 에러)를 봤다. 통합 테스트가 실제로 잡는지는 변이 확인으로 대신 봤다(3절).

## 3. 테스트와 확인 결과

**새 테스트**
- core
  - `interval_displays_like_postgres`(11건), `interval_keeps_its_parts`
  - `inet_displays_like_postgres`(12건), `prefix_must_fit_the_address`
  - `timetz_displays_its_own_offset`
- 드라이버 단위
  - `interval_parts_are_read`, `timetz_zone_is_west_of_utc`
  - `inet_and_cidr_are_read`: 잘못된 접두사·길이·주소족은 `Malformed`
  - `money_uses_given_scale`, `money_scale_is_needed_anywhere_inside`
- 드라이버 통합
  - `SAME_AS_TEXT`에 interval 9건, timetz 3건. `SAME_AS_OUTPUT`에 inet·cidr 12건
  - `money_uses_server_scale`: `'1234.5'`, `'-0.01'`, `'0'`이 서버 `::numeric::text`와 같고 열 종류가 `Decimal`
  - `values_without_text_equality_decode_as_expected`: interval·timetz·inet 열의 종류와 값
  - 스트리밍 `expected_row`의 interval 열이 `Interval::new(0, 0, g × 1,000,000)`

**RED 확인**
- core: `unresolved import interval::Interval`, `network::Inet`, `super::TimeTz` 등(컴파일 에러)
- 드라이버 단위: `no variant … Interval/TimeTz/Inet/Money found for enum Decoder`, `no variant named Malformed`, `unresolved imports super::money_text, super::needs_money_scale`

**변이 확인**: `decoder_for`에서 interval과 inet 줄을 빼고 `--no-fail-fast`로 돌렸다.

```
test hundred_thousand_rows_arrive_in_chunks ... FAILED
test values_without_text_equality_decode_as_expected ... FAILED
test values_display_like_postgres_text ... FAILED
```

되돌린 뒤 전체 확인:

```
cargo fmt --all --check                                                    → 통과
cargo clippy --workspace --all-targets -- -D warnings                      → 통과
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 통과
cargo test --workspace --no-fail-fast                                      → 모두 통과, 실패 0
  app 141(+1 무시), config 52, core 44(+1 무시), 드라이버 단위 25, 드라이버 목록 1
  드라이버 통합: 취소 6, 연결 6, 쿼리 12, 읽기 전용 4, 스트리밍 4(+1 무시), TLS 16, 타입 4
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계 중첩 표시의 원소 글자는 출력 함수를 따른다. 불린은 `t`/`f`, inet은 이 단계의 표시와 같다.
- 5단계 `decoder_for`는 `money_scale`을 안 타입에 그대로 넘긴다. 익명 `record`는 `None`이다.
