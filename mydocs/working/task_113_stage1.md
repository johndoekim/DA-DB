# Task #113 1단계 보고서: 실행 파일

| 항목 | 값 |
|---|---|
| 이슈 | #113 |
| 브랜치 | `task/113-windows-package` |
| 마일스톤 | P3 |
| 수행계획서 | [task_113.md](../plans/task_113.md) |
| 구현계획서 | [task_113_impl.md](../plans/task_113_impl.md) |
| 작성일 | 2026-12-24 |
| 승인 | 작업지시자의 Phase 3 연속 진행 지시(2026-12-22, 2026-12-24)로 진행 |

## 1. 한 일

- **C 런타임을 실행 파일에 넣었다**(`.cargo/config.toml`의 `+crt-static`). Visual C++ 재배포 패키지가 없는 PC에서도 실행 파일 하나로 뜬다.
- **아이콘**: 데이터베이스 표 모양을 새로 그렸다. 16~24px은 줄을 줄인 원본을 따로 둔다. `scripts/make_icon.ps1`이 여덟 크기를 담은 `dadb.ico`(58 KB)를 만든다.
- **버전 정보**: 탐색기의 속성에 제품 이름과 버전이 보인다. 버전은 `Cargo.toml`에서 읽는다. `build.rs`는 Windows가 아니면 아무 일도 하지 않는다.

빌드할 때 쓰는 `embed-resource`는 GPUI가 이미 쓰던 판이라 새 패키지가 아니다.

## 2. 계획과 달라진 점

없음

## 3. 테스트와 확인 결과

| 확인 | 결과 |
|---|---|
| 부르는 DLL | `VCRUNTIME140.dll`과 `api-ms-win-crt-*` 여덟이 없어졌다. 새로 부르는 DLL은 없다 |
| 리소스 | 아이콘 8크기, 버전 정보, GPUI의 매니페스트(고해상도, 공용 컨트롤)가 함께 있다 |
| `cargo fmt`, `cargo clippy`(일반, 측정용) | Windows, Linux 통과 |
| 전체 시험(Windows, 정적 C 런타임) | 2,633 passed, 0 failed, 42 ignored |
| 전체 시험(Linux) | 2,629 passed, 0 failed, 42 ignored |

시험은 2단계의 코드(떠 있음을 알리는 뮤텍스)까지 넣고 한 번에 돌렸다.

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- C 런타임의 메모리 할당 함수가 바뀌었으므로 3단계에서 스크롤도 견준다.
