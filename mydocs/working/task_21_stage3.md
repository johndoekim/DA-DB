# Task #21 3단계 보고서: `timestamptz`를 PC 시간대로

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
  - 새 모듈 `value/zone.rs`
    - `UtcOffsetSource`: UTC 시각 → 그때의 UTC 오프셋(초, 동쪽이 +)
    - `FixedOffset`(`UTC`, `from_seconds`)
    - `write_offset`: `+09`, `+05:30`, `+00:19:32`
  - `Value::display_text(max_chars, zone)`: `TimestampTz`는 그 시각의 오프셋을 물어 로컬 시각으로 쓰고 끝에 오프셋을 붙인다. 기원전 표시는 맨 끝이다(`0044-03-15 17:30:00+05:30 BC`).
  - `TimestampTz`의 `Display`는 지금처럼 UTC(`+00`)다.
  - `lib.rs`에서 `FixedOffset`, `UtcOffsetSource`를 내보낸다.
- **app**
  - 새 모듈 `local_zone.rs`
    - `OffsetCache<F>`: 한 시간 단위로 오프셋을 기억한다. 그 시간의 처음과 끝이 같을 때만 기억하고, 전환이 든 시간은 시각마다 조회한다. 4,096시간이 차면 비운다.
    - `PcTimeZone`, `pc_time_zone()`: chrono `Local`로 조회한다. chrono 범위 밖이면 UTC
  - `ResultTableDelegate`: `zone` 칸. `set_rows`에서 새로 만들고, `cell_text`가 넘긴다.
  - `fake_result.rs` 테스트: `FixedOffset::UTC`로 표시한다.
- **의존성**: 워크스페이스 `chrono = { version = "0.4.45", default-features = false, features = ["clock"] }`, app `chrono.workspace = true`
- **드라이버 통합 테스트**(`tests/types.rs`): 서버 `SET TimeZone = 'Asia/Kolkata'`, 우리 표시 `FixedOffset::from_seconds(19_800)`. `timestamptz` 식 둘을 더했다.

## 2. 계획과 달라진 점

- **PC 시간대를 바꾸면 다음 실행 결과부터 반영된다.** 수행계획서 3.2절은 "앱을 다시 시작해야 반영"이었다. 구현계획서대로 결과마다 캐시를 새로 만들어서 더 낫게 되었다.

## 3. 테스트와 확인 결과

**새 테스트**
- core
  - `offsets_display_like_postgres`, `fixed_offset_is_the_same_everywhere`
  - `timestamptz_displays_in_given_zone`: `+09`, `-05`, 기원전 `+05:30 BC`
  - `timestamptz_zone_follows_each_instant`: 서머타임 전환 앞뒤 `-05`·`-04`
- app
  - `cached_offset_matches_lookup`: 같은 시간의 100개 시각에 조회 2번
  - `hour_with_transition_is_not_cached`: 06:59:59.999에 전환하는 조회. 전환이 든 06시대는 기억하지 않고, 05·07시대는 기억한다.
  - `pc_zone_matches_chrono_local`: 1960·2000·2026년 1월·7월
  - `pc_zone_lookup_cost`(측정용, 무시)
- 드라이버 통합: `values_display_like_postgres_text`가 Kolkata 시간대로 통과한다. `'1990-07-01 00:00:00+00'`, `'2026-11-21 23:59:59.5-05'`도 함께 확인한다.

**RED 확인**
- core: `unresolved imports super::FixedOffset, super::UtcOffsetSource, super::write_offset`
- app: `unresolved imports super::OffsetCache, super::pc_time_zone`, `cannot find function chrono_local_offset`

**의존성 확인**
- `Cargo.lock`의 변경은 `dadb-app`의 의존성 목록에 `chrono`가 한 줄 더해진 것뿐이다. `chrono` 패키지는 0.4.45 하나 그대로다.
- `cargo tree -p dadb-app -e features -i chrono`로 본 기능 13개(alloc, clock, default, iana-time-zone, js-sys, now, oldtime, serde, std, wasm-bindgen, wasmbind, winapi, windows-link)는 더하기 전과 같다.

**조회 비용**(release, `pc_zone_lookup_cost`)

```
캐시 조회 100만 번: 10.0673ms, chrono 조회 1만 번: 2.1893ms
```

- 캐시 조회는 한 번에 약 10 ns, chrono 조회는 약 220 ns다. 보이는 셀이 1,000개여도 캐시를 거치면 프레임마다 약 0.01 ms다.

**전체 확인**

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings                      → 통과
cargo clippy -p dadb-app --all-targets --features frame-probe -- -D warnings → 통과
cargo test --workspace                                                     → 모두 통과, 실패 0
  app 141(+1 무시), config 52, core 39(+1 무시), 드라이버 단위 20, 드라이버 목록 1
  드라이버 통합: 취소 6, 연결 6, 쿼리 12, 읽기 전용 4, 스트리밍 4(+1 무시), TLS 16, 타입 3
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 4단계 `TimeTz`와 5단계 중첩 표시는 `write_offset`과 `TimestampTz::display_in`을 쓴다.
- 통합 테스트의 `timestamptz` 값은 1945-10-15 이후 날짜만 쓴다(Kolkata가 고정 오프셋인 기간).
