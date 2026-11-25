# Task #21 2단계 보고서: `"char"` 상위 비트, numeric 할당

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

- **`Decoder::Char`**(`decode.rs`): `Type::CHAR`를 text 디코더에서 뺐다. 1바이트를 읽어 `Value::Text`로 둔다.
  - `0x00` → 빈 문자열
  - `0x01..=0x7F` → 그 글자
  - `0x80..=0xFF` → `\` + 8진수 세 자리(`\200`)
  - 길이가 1바이트가 아니면 `BadLength { type_name: "char" }`
- **numeric**(`numeric_text`): 10000진수 자리를 `Vec<u16>`에 모으지 않는다. 자리 값을 한 번 훑어 검증(0~9999)하고, `digit_at`이 바이트에서 바로 읽는다. 셀마다 남는 할당은 결과 문자열 하나다.

## 2. 계획과 달라진 점

없음

## 3. 테스트와 확인 결과

**새 테스트**
- 단위 `char_high_bit_is_octal`: `a`, 빈 문자열, `\200`, `\377`, 길이 0과 2의 `BadLength`
- 통합 `char_values_display_like_postgres`: `'\200'::"char"`, `'a'::"char"`, `''::"char"`의 값이 기대값이고 서버 `::text`와 같다.
- `null_is_null_for_every_decoder`에 `Decoder::Char`를 더했다.

**RED 확인**
- 단위: `no variant … named Char found for enum Decoder`(컴파일 에러)
- 통합: 고치기 전에는 결과 전체가 실패했다. 1단계의 열 이름 에러가 그대로 보였다.

  ```
  결과를 받아야 한다: Decode { column: "char", source: InvalidUtf8 }
  ```

**numeric**: 동작이 바뀌지 않는 변경이다. 지금 테스트(`numeric_binary_becomes_decimal_text`, `numeric_special_values`, 통합 `::text` 비교 13건)가 그대로 통과한다.

**10만 행 받는 시간**(release, `measure_receive_time`, 5회. 측정 쿼리 20열 중 numeric 1열)

| | 5회 | 중앙값 | 서버 실행 |
|---|---|---|---|
| 변경 전 | 463.4, 450.5, 462.0, 469.1, 472.1 ms | 463.4 ms | 223.0 ms |
| 변경 후 | 405.6, 421.3, 426.6, 446.8, 448.4 ms | 426.6 ms | 225.9 ms |

- 중앙값이 8% 줄었다. 서버 실행 시간을 빼면 받는 몫은 240 → 201 ms다. 측정 사이의 흔들림이 몇십 ms라서, 줄어든 크기 전부를 numeric 덕으로 보지는 않는다.

**전체 확인**

```
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings → 통과
cargo test --workspace                                → 모두 통과, 실패 0
  app 138, config 52, core 35(+1 무시), 드라이버 단위 20, 드라이버 목록 1
  드라이버 통합: 취소 6, 연결 6, 쿼리 12, 읽기 전용 4, 스트리밍 4(+1 무시), TLS 16, 타입 3
```

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 5단계의 받는 시간 비교 기준은 이 단계의 변경 후 중앙값 426.6 ms다(구현계획서 5단계 "2단계 값보다 20% 넘게 늘면 멈춘다").
