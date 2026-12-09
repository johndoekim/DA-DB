# Task #81 1단계 보고서: UTF-16·CP949 파일

| 항목 | 값 |
|---|---|
| 이슈 | #81 |
| 브랜치 | `task/81-editor-file-conveniences` |
| 마일스톤 | P2 |
| 수행계획서 | [task_81.md](../plans/task_81.md) |
| 구현계획서 | [task_81_impl.md](../plans/task_81_impl.md) |
| 작성일 | 2026-12-09 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-08, "여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

- **`sql_file.rs`**
  - `FileFormat`에 `encoding: Encoding { Utf8, Utf16Le, Utf16Be, Cp949 }`를 더했다.
  - **판정 순서**(`decode`)
    1. UTF-8 BOM: 그 뒤가 UTF-8이 아니면 거절한다.
    2. UTF-16 BOM(LE `FF FE`, BE `FE FF`): 잘못된 단위가 있으면 거절한다.
    3. UTF-8: ASCII만 든 파일도 여기서 끝난다.
    4. CP949(`encoding_rs::EUC_KR`, windows-949): 오류 없이 풀릴 때만이다.
    5. 그 밖은 `OpenError::UnknownEncoding` "UTF-8, UTF-16(BOM), CP949 파일만 열 수 있다"다. 전에는 `NotUtf8`이었다.
  - **쓰기**(`encode`)
    - 연 인코딩으로 쓴다. 이제 `Result`를 돌려준다.
    - UTF-16은 `encoding_rs`가 쓰지 못해 BOM과 코드 단위를 직접 쓴다.
    - CP949로 쓸 수 없는 글자(이모지 등)가 있으면 `EncodeError::Unmappable`이다. 문구는 "CP949로 쓸 수 없는 글자('😀')가 있다. 그 글자를 지우거나 다른 파일에 저장한다"이다.
    - `write_sql_file`은 이 에러를 `InvalidData`로 돌려준다. 그래서 탭 위 줄에 "저장하지 못했다(파일): …"로 보이고 파일은 그대로다.
- **알림과 표시**
  - 작업 공간: UTF-8이 아닌 파일을 열면(되살릴 때 포함) 탭 위 줄에 "korean.sql을 CP949로 열었다. 저장도 CP949로 한다"를 알린다(`open_notice`). 줄바꿈이 섞였으면 그 알림을 이어 붙인다.
  - 에디터 위 줄: 파일 이름 옆에 인코딩(`editor-encoding`, 작은 회색 글자)을 보인다. UTF-8이면 보이지 않는다.
- **의존성**: `encoding_rs` 0.8(워크스페이스와 app).

## 2. 계획과 달라진 점

- 예전 화면 테스트 하나(`non_utf8_file_is_refused`)를 바꿨다(3절).

## 3. 테스트와 확인 결과

- `sql_file.rs` 단위 테스트
  - `cp949_is_detected_and_unknown_is_refused`
  - `utf16_round_trips`: LE·BE, CRLF, 왕복 바이트가 같다
  - `cp949_round_trips_and_refuses_unmappable`
  - `ascii_is_utf8`
  - `unmappable_write_keeps_file`
- 작업 공간 테스트 `cp949_file_opens_and_saves_in_cp949`: 열면 알림과 인코딩이 보이고, 고쳐 저장하면 CP949 바이트로 쓴다.
- **실행 파일 크기**(release, 같은 도구 사슬): main(`ca38a4b`) 53,181,952 B → 이 단계 53,423,616 B, +241,664 B(+0.45%). 수행계획서 3.2의 기준(500 KB) 안이라 `encoding_rs`를 그대로 쓴다.
  - 쓰는 표는 CP949(EUC-KR)뿐이다. 다른 인코딩 표는 링크에서 빠졌다.
  - 표는 정적 데이터라 시작할 때 하는 일은 없다.
- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test -j 4 --workspace --no-fail-fast`(Docker 켬): 통과 1,431, 실패 1, 제외 19
  - 실패한 하나는 예전 화면 테스트 `non_utf8_file_is_refused`다. 그 테스트가 쓰던 바이트(CP949의 "가")가 이제 CP949로 열리기 때문이다.
  - 이 테스트를 `unknown_encoding_file_is_refused`로 바꿨다. 어느 인코딩으로도 풀리지 않는 바이트(`80 FF FF`)를 열면 "UTF-8, UTF-16(BOM), CP949 파일만 열 수 있다"를 알린다.
  - 그 바이트는 통과한 단위 테스트 `cp949_is_detected_and_unknown_is_refused`와 같다. 바꾼 화면 테스트는 2단계 전체 테스트에서 함께 돈다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 2단계(최근 파일)와 4단계(변경 알림)의 다시 읽기는 같은 `read_sql_file`로 인코딩을 다시 판정한다.
