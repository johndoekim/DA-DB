# Task #1 2단계 보고서: CLAUDE.md 상세 섹션을 mydocs로 옮기기

| 항목 | 값 |
|---|---|
| 이슈 | #1 |
| 브랜치 | `task/1-adopt-hyper-waterfall` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_1.md](../plans/task_1.md) |
| 구현계획서 | [task_1_impl.md](../plans/task_1_impl.md) |
| 작성일 | 2026-11-20 |
| 승인 | 2026-11-20 (1단계 승인 때 "계속 쭉 진행"으로 2·3단계 연속 진행 지시, G4에서 사후 확인) |

## 1. 한 일

원본은 초기 커밋 `fa753bf`의 CLAUDE.md다. CLAUDE.md는 이 단계에서 고치지 않았다.

| 새 문서 | kind | 옮긴 내용 |
|---|---|---|
| `mydocs/tech/tech_stack.md` | decision | 원본 §4 기술 스택 표 |
| `mydocs/tech/architecture.md` | canonical | 원본 §5 크레이트 구조 트리, Driver trait 초안, `Value` 설명. 원칙은 CLAUDE.md 5절에만 두고 링크 |
| `mydocs/tech/roadmap.md` | canonical | 원본 §6 Phase 0~3 목록 + GitHub 마일스톤 대응 표(새로 씀) |
| `mydocs/tech/background_research.md` | snapshot | 원본 머리말 4행(조사 기준일), §3 표 전체(DBeaver 열 포함), 부록 A 전체 |
| `mydocs/manual/ime_checklist.md` | guide | 원본 §8 |
| `mydocs/manual/gpui_guide.md` | guide | 원본 §9 |

`mydocs/README.md` 문서 목록에 6줄을 추가했다.

각 문서 맨 위에 "언제 이 문서를 보는지" 한 줄과 관련 문서 링크를 새로 넣었다. 옮긴 본문은 고치지 않았다.

## 2. 계획과 달라진 점

1. **`background_research.md`의 "성능 목표 비교" 절에 원본 §3 표를 세 열 그대로 옮겼다.** 구현계획서는 "지표·목표·DBeaver 세 열 표"라고만 했는데, 원본 표가 바로 그 세 열이라 문장을 바꾸지 않고 그대로 두었다. 덕분에 3단계 원본 줄 대조에서 §3 표의 줄은 누락으로 나오지 않는다. 대조에서 예상되는 누락은 tokio 행 하나로 줄어든다.
2. `ime_checklist.md` 끝에 "확인 결과는 단계 보고서에 OS별로 적는다"는 한 줄을, `gpui_guide.md` 끝에 IME 체크리스트 링크를 새로 넣었다. 둘 다 새 작업 절차와 연결하는 문장이다.
3. `roadmap.md`에는 원본 §6 마지막 문장("현재 단계 범위를 벗어나는…")을 넣지 않았다. 이 문장은 3단계에서 CLAUDE.md 6절에 남으므로, 규칙이 두 곳에 생기지 않게 CLAUDE.md 6절로 링크만 걸었다.

## 3. 테스트와 확인 결과

**작성 전 (실패 확인)**: C1에서 허용 예외 없이 실행하면 `roadmap.md`가 없어 실패했다.
```
--- C1 깨진 상대 링크
D:\BAK\Source\DA-DB\mydocs\manual\hyper_waterfall.md: ../tech/roadmap.md
--- C2 front matter 누락
--- C3 문서 목록 누락
--- C4 BOM
RESULT: FAIL
```

**작성 후**: 허용 예외 없이 모두 통과했다.
```
--- C1 깨진 상대 링크
--- C2 front matter 누락
--- C3 문서 목록 누락
--- C4 BOM
RESULT: PASS
```

**옮긴 본문 대조**: 원본의 내용 줄 가운데 `mydocs/manual`, `mydocs/tech`에 없는 줄을 뽑았다. 나온 줄은 3단계에서 CLAUDE.md에 남길 줄(§1, §2, §3 아래 문장, §5 원칙, §6 마지막 문장, §7, §10, §11, 머리말 3행)과, 참조를 링크로 바꾼 §4 tokio 행뿐이다. 옮긴 섹션에서 빠진 줄은 없다.
```
> Rust + GPUI로 만드는 경량 DB 클라이언트 프로젝트의 개발 지침.
**UI까지 네이티브인 Rust DB 클라이언트.** DBeaver처럼 주요 DB를 한 곳에서 다루되, 바로 뜨고 가벼워야 한다.
- **약속하는 것**: …        (§2 네 줄)
성능에 영향을 줄 수 있는 변경(…)을 했다면 PR 설명에 측정값을 남긴다.
| 비동기 | GPUI executor + 드라이버용 tokio 런타임 | 아래 "GPUI 작업 시 주의" 참고 |
- **UI 스레드에서 DB I/O를 하지 않는다.** …   (§5 원칙 다섯 줄)
현재 단계 범위를 벗어나는 기능은 먼저 제안만 하고, 승인받은 뒤 구현한다.
- 연결별 **읽기 전용 모드**를 둔다. …   (§7 세 줄)
- Rust stable, edition 2024. …   (§10 여섯 줄)
> 프로젝트를 셋업한 뒤 실제 명령으로 바꿀 것.
cargo run -p app
```
(§11의 cargo 명령 세 줄은 `hyper_waterfall.md`에도 있어 목록에 나오지 않는다. 3단계에서 CLAUDE.md 9절에 그대로 남긴다.)

## 4. 피드백과 반영

없음

## 5. 다음 단계에 미치는 영향

- 3단계 원본 줄 대조에서 예상되는 누락은 §4 tokio 행 하나다(구현계획서의 예상 6줄에서 줄어듦).
- `tech_stack.md`가 "CLAUDE.md 8절(코딩 규칙)"을 가리키므로, 3단계 CLAUDE.md에서 코딩 규칙은 8절이어야 한다(구현계획서 구성표와 같음).
