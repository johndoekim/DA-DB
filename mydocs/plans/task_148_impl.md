# Task #148 구현계획서: 화면 문구 다듬기

| 항목 | 값 |
|---|---|
| 이슈 | #148 |
| 브랜치 | `task/148-interface-copy` |
| 수행계획서 | [task_148.md](task_148.md) |
| 작성일 | 2026-12-25 |
| 승인 | 2026-12-25 작업지시자가 머지까지 이어서 진행하라고 지시했다 |

모든 단계는 커밋 전에 `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`를 통과해야 한다.

## 1단계: 용어와 말투 안내, 앱 크레이트의 문구

**바꿀 파일**

- `mydocs/manual/ui_copy.md`(새 파일): 말투, 용어, 오류 문구의 틀, 예. CLAUDE.md 10절과 `mydocs/README.md`에 더한다.
- `crates/app/src/`: 화면 문구와 그것을 견주는 시험.

**방법**

1. 코드에서 문구를 뽑아 화면별로 나눈다.
2. `humanize-korean` fast 모드로 다듬는다.
3. 자리 표시자의 수와 순서, 단축키, 숫자가 같은지 스크립트로 본다. 뜻은 한 줄씩 읽어 본다.
4. 코드에 넣고 시험의 기대 문구를 맞춘다.

## 2단계: 라이브러리 크레이트의 문구, 스크립트, README

- `crates/core`, `config`, `ssh`, `drivers/*`의 오류 문구.
- `scripts/check_ime.ps1`, `scripts/capture_app.ps1`: 바뀐 접근성 이름.
- `README.md`: 바뀐 화면 이름.

## 3단계: 실제 앱 확인, README 그림, 문서

- 두 테마에서 화면과 대화상자를 찍어 잘린 글이 없는지 본다.
- `check_ime.ps1`, 콜드 스타트·대기 메모리의 `main` 비교.
- README 그림 둘을 다시 찍는다(#146과 #147의 화면도 함께 담긴다).
- 단계 보고서, 최종 보고서, 로드맵.
