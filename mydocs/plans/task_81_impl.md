# Task #81 구현계획서: 에디터 파일·실행 편의

| 항목 | 값 |
|---|---|
| 이슈 | #81 |
| 브랜치 | `task/81-editor-file-conveniences` |
| 마일스톤 | P2 |
| 수행계획서 | [task_81.md](task_81.md) |
| 작성일 | 2026-12-09 |
| 승인 | 2026-12-08 작업지시자의 이어서 진행 지시("여기부터 계속해서 머지까지 진행하면서 다음 P2 끝날때까지 작업을 계속 진행해줘")로 G2에서 멈추지 않고 진행 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외: 이번 작업은 이어서 진행 지시에 따라 멈추지 않는다).

**목표:** 최근 파일, 끌어다 놓아 열기, 다른 프로그램의 변경 알림, UTF-16·CP949 파일, 전체 실행 단축키를 넣는다.

## 공통 제약

- 파일 I/O는 모두 `dadb-io` 스레드에서 한다(UI 스레드에서 하지 않는다).
- 판정·변환·목록 고치기는 순수 함수로 두고 단위 테스트한다(`sql_file`, config `recent`).
- 최근 파일은 10개, `editor/recent.toml` 형식 1. 더 높은 버전이나 모르는 칸이 있으면 읽지 않고 덮어쓰지 않는다(작업 공간 호환 규칙과 같다).
- 전체 실행 키 Alt+X(macOS Option+X), `MainView` 키 문맥.
- 새 의존성은 `encoding_rs` 하나(크기 조건, 수행계획서 3.2).

## 검토 시 주의할 점

- 인코딩 왕복: 연 파일을 고치지 않고 저장하면 바이트가 같아야 한다(UTF-16 BOM, CP949, 줄바꿈)(1단계).
- CP949로 쓸 수 없는 글자(이모지 등)가 든 글은 저장하지 않고 알린다. 파일은 그대로다(1단계).
- 최근 목록에서 같은 파일은 한 번만(경로 비교는 대소문자를 가리지 않는 Windows도 고려해 정규화된 경로로)(2단계).
- 끌어다 놓기가 확인 창이 떠 있거나 복원 전이면 아무것도 하지 않는지(3단계).
- 우리가 저장한 직후의 활성화에서 "바뀌었다"고 알리지 않는지(4단계).
- 고친 내용이 있는 탭을 다시 읽지 않는지(4단계).

---

## 1단계: 파일 인코딩

**파일**
- 수정: `crates/app/src/sql_file.rs`, `crates/app/src/sql_workspace.rs`(알림·표시), `crates/app/src/main_view.rs`(에디터 위 줄), `crates/app/Cargo.toml`, `Cargo.toml`
- 테스트: `sql_file.rs` 단위 테스트, 작업 공간 테스트

- [ ] **1. 실패하는 테스트**
  - `decode`: UTF-16LE·BE(BOM) → 글과 `Encoding::Utf16Le/Be`, CP949 바이트(`"한글 SELECT"`) → `Encoding::Cp949`, UTF-8은 그대로, 풀 수 없는 바이트 → `OpenError::UnknownEncoding`
  - `encode`: 같은 인코딩으로 왕복(바이트 같음). CP949로 쓸 수 없는 글자 → `EncodeError::Unmappable`
- [ ] **2. 구현**
  - `FileFormat`에 `encoding: Encoding { Utf8, Utf16Le, Utf16Be, Cp949 }`(UTF-8 BOM은 지금처럼 `bom`)
  - `decode`: 판정 순서(수행계획서 3.2). `encode`는 `Result<Vec<u8>, EncodeError>`
  - 열 때 UTF-8이 아니면 알림("CP949로 열었다. 저장도 CP949로 한다"), 에디터 위 줄 파일 이름 옆에 인코딩
  - 저장 실패(쓸 수 없는 글자)는 탭 알림
- [ ] **3. 크기 측정**: release 실행 파일을 main과 비교한다. 500 KB를 넘으면 수행계획서 3.2 B로 바꾸고 보고서에 적는다.
- [ ] **4. 전체 확인**, **5. 보고서** `task_81_stage1.md`, **6. 커밋** `Task #81: 1단계 - UTF-16·CP949 파일`

## 2단계: 최근 파일

**파일**
- 생성: `crates/config/src/recent.rs`
- 수정: `crates/config/src/lib.rs`, `crates/app/src/sql_workspace.rs`(복원 일에서 읽기, 열기·저장 때 고치기), `crates/app/src/main_view.rs`(드롭다운)
- 테스트: config 단위, 작업 공간·화면 테스트

- [ ] **1. 실패하는 테스트**: 목록 고치기(앞에 넣기, 같은 경로는 앞으로 옮기기, 10개 넘으면 뒤를 버림, 빼기), 읽기·쓰기(형식, 더 높은 버전은 읽지 않음), 화면(파일을 열면 `최근` 메뉴에 나오고, 고르면 연다. 없는 파일은 알리고 뺀다)
- [ ] **2. 구현**: `RecentFiles { paths }`, `touch(path)`, `remove(path)`, `read_recent_files(dir)`, `write_recent_files(dir, &RecentFiles)`. 작업 공간이 목록을 들고, 바뀌면 `dadb-io`로 쓴다.
- [ ] **3. 전체 확인**, **4. 보고서** `task_81_stage2.md`, **5. 커밋** `Task #81: 2단계 - 최근 파일`

## 3단계: 끌어다 놓기와 전체 실행

**파일**
- 수정: `crates/app/src/main_view.rs`
- 테스트: 화면 테스트

- [ ] **1. 실패하는 테스트**: 파일 둘을 놓으면 탭 둘로 열린다. 폴더는 열지 않는다. Alt+X는 선택·커서와 상관없이 글 전체의 문장을 보낸다. 위험 SQL이면 확인을 거친다.
- [ ] **2. 구현**: 창 바깥 틀에 `on_drop::<ExternalPaths>`, `RunScript` 액션(Alt+X)이 `request_run(tab, source, 0..len)`
- [ ] **3. 전체 확인**, **4. 보고서** `task_81_stage3.md`, **5. 커밋** `Task #81: 3단계 - 끌어다 놓아 열기와 전체 실행`

## 4단계: 다른 프로그램의 변경

**파일**
- 수정: `crates/app/src/sql_file.rs`(시각·크기 읽기), `crates/app/src/sql_workspace.rs`, `crates/app/src/main_view.rs`(활성화 관찰, `다시 읽기` 단추)
- 테스트: 순수 판정 단위 테스트, 작업 공간 화면 테스트

- [ ] **1. 실패하는 테스트**: 고친 내용이 없는 탭은 다른 프로그램이 바꾼 뒤 활성화되면 새 내용으로 바뀌고 알린다. 고친 내용이 있는 탭은 알리고 `다시 읽기`를 누르면 바뀐다. 우리가 저장한 직후에는 알리지 않는다. 파일이 없어지면 알린다.
- [ ] **2. 구현**: `FileStamp { modified, len }`을 열기·저장 결과로 받아 탭에 둔다. `SqlWorkspace::check_files`(활성화·탭 고르기)가 `dadb-io`에서 stamp를 읽어 비교한다.
- [ ] **3. 전체 확인**, **4. 보고서** `task_81_stage4.md`, **5. 커밋** `Task #81: 4단계 - 다른 프로그램의 변경 알리기`

## 5단계: 확인과 문서

- [ ] 자식 세션 화면: CP949 파일 열기(에디터 위 줄 인코딩), `최근` 메뉴, 다른 프로그램이 바꾼 뒤 알림
- [ ] 측정: 콜드 스타트, 대기 메모리(main과 번갈아), 실행 파일 크기
- [ ] 문서: `mydocs/tech/architecture.md` 에디터 작업 공간 절과 단축키 목록
- [ ] 보고서 `task_81_stage5.md`, 커밋 `Task #81: 5단계 - 확인과 문서`

---

## 마무리: 최종 보고서와 PR

- [ ] **1. 최종 검토**(새 서브에이전트)와 반영
- [ ] **2. 최종 보고서**: `mydocs/report/task_81_report.md`
- [ ] **3. 커밋**: `Task #81: 최종 보고서`
- [ ] **4. push와 PR 생성**: PR 템플릿을 따르고 `closes #81`로 끝낸다.
- [ ] **5. CI 통과 뒤 머지**: `gh pr merge <번호> --merge --delete-branch`, `git switch main`, `git pull`
