# Task #6 2단계 보고서: SQL 에디터와 한글 입력 확인

| 항목 | 값 |
|---|---|
| 이슈 | #6 |
| 브랜치 | `task/6-workspace-sql-editor` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_6.md](../plans/task_6.md) |
| 구현계획서 | [task_6_impl.md](../plans/task_6_impl.md) |
| 작성일 | 2026-11-21 |
| 승인 | 작업지시자 지시 "pr 전까지 쭉 진행"(2026-11-20)으로 G3에서 멈추지 않음 |

## 1. 한 일

- **`crates/app/src/sql_editor.rs`** (새 파일): `SqlEditor` 뷰.
  - 상태: `EditorState::new(window, cx).language("sql").line_number(true).placeholder("여기에 SQL을 입력한다")`
  - `Render`: `Editor::new(&self.state).size_full()`
  - 메서드: `new`, `focus`, 테스트 전용 `is_focused`, `text`
  - 한글 조합 단위 테스트 `hangul_composition_commits_every_syllable`
- **`crates/app/src/main_view.rs`**: `MainView`가 `editor: Entity<SqlEditor>`를 갖는다. 만들 때 에디터에 포커스를 준다. 테스트 `editor_is_focused_on_start`, `typed_text_goes_into_editor`.
- **`crates/app/src/main.rs`**: `mod sql_editor;`
- **`Cargo.toml`**: `gpui-kit` 기능에 `tree-sitter-sql`을 더했다.
- **`crates/app/Cargo.toml`**: `[dev-dependencies]`에 `gpui-kit = { workspace = true, features = ["test-support"] }`.
- **`Cargo.lock`**: `test-support` 의존성이 들어갔고, `wgpu`를 30.0.1로 맞췄다(2절).

## 2. 계획과 달라진 점

- **한글 입력 확인을 AI가 자동으로 했다.** 계획(수행계획서 2절, 구현계획서 2단계 8번)은 작업지시자가 직접 입력해 확인하는 것이었다. 작업지시자가 AI가 대신할 수 없는지 물었고(4절), 그에 따라 아래 방식으로 바꿨다.
  - 키 입력은 `SendInput`(시스템 입력)으로 보낸다. 그래서 실제 Microsoft IME가 키를 받아 조합한다. GPUI는 IMM32(`WM_IME_COMPOSITION`)로 조합 문자열을 받는다.
  - 2~4번 항목은 결과 문자열을 UI Automation으로 읽어 기대값과 비교한다. 1번(조합 표시)과 5번(후보창 위치)은 화면 캡처를 보고 판정한다.
  - 안전장치: 키를 하나 누르기 직전마다 앱 창이 맨 앞인지 확인하고, 아니면 아무 키도 보내지 않고 멈춘다. 사용자 입력이 일정 시간 없을 때만 시작한다.
  - 앱 창을 맨 앞으로 가져올 때 Windows의 포그라운드 잠금을 피하려고 Alt 키를 한 번 보낸다. Alt는 글자를 만들지 않는다.
  - 한계: 사람이 칠 때 느끼는 지연이나 깜빡임은 이 방식으로 판정하지 못한다.
  - 스크립트는 작업 공간 밖 임시 폴더에 두었다. 저장소에 넣을지는 5절에 적었다.
- **한글 조합 테스트를 `sql_editor.rs`에 두었다.** 계획은 `main_view.rs`의 테스트 모듈이었다. 조합 테스트는 `EditorState`를 직접 다뤄야 하는데, `MainView`에서 다루려면 `SqlEditor`의 상태를 공개해야 한다. 상태를 비공개로 두려고 테스트를 `SqlEditor` 쪽으로 옮겼다.
- **`is_focused`, `text`를 `#[cfg(test)]`로 두었다.** 지금은 테스트에서만 쓰여 `dead_code` 경고가 난다. `is_focused`는 3단계 준비 시각 기록에서 쓰므로 그때 `cfg`를 푼다.
- **`wgpu`를 30.0.1로 고정했다.** `test-support`를 켜자 잠금 파일이 `gpui-fast` 쪽 선택 의존성까지 풀면서 `wgpu =30.0.1` 요구와 기존 30.0.2가 부딪혔다. `cargo update -p wgpu --precise 30.0.1`로 두 요구(`=30.0.1`, `^30.0.1`)를 함께 맞췄다. 3단계 측정은 이 잠금 파일을 기준으로 한다.
- **pedantic에서 끌 lint가 없다.** 2단계 코드에서 걸린 pedantic lint가 0개라 결정 표가 비었다. 후보 3개(`must_use_candidate`, `missing_errors_doc`, `missing_panics_doc`)는 라이브러리 공개 API가 생기는 #7, #8에서 다시 판단한다.

| lint | 걸린 위치 수 | 처리 | 이유 |
|---|---|---|---|
| (없음) | 0 | - | 바이너리 크레이트의 비공개 항목만 있어 후보 lint가 대상이 아니다 |

## 3. 테스트와 확인 결과

### 3.1 cargo 명령

```
$ cargo fmt --all --check
(변경 없음)

$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 8.76s

$ cargo test --workspace
     Running unittests src\main.rs (target\debug\deps\dadb_app-dd85b5203a1df9b2.exe)

running 3 tests
test main_view::tests::editor_is_focused_on_start ... ok
test sql_editor::tests::hangul_composition_commits_every_syllable ... ok
test main_view::tests::typed_text_goes_into_editor ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.09s
(dadb_core, dadb_driver_postgres, doctest는 0개 통과)
```

- 테스트를 먼저 쓰고 `SqlEditor`가 없어 컴파일이 실패하는 것을 확인한 뒤 구현했다.
- 헤드리스 테스트(`#[gpui_kit::test]`)는 Windows에서 창 없이 돈다. `#[ignore]`로 둔 테스트는 없다.
- 변이 확인: `MainView::new`에서 `focus` 호출을 지우면 `editor_is_focused_on_start`와 `typed_text_goes_into_editor`가 실패한다. 확인 뒤 되돌렸다.
- 로컬 cargo 인덱스 캐시가 오래돼 `proptest ^1.12.0`을 찾지 못한 일이 한 번 있었다. 해당 캐시 파일만 지우고 다시 받아 해결했다. 저장소 내용과는 상관없다.

### 3.2 실행과 글꼴

`cargo run --release -p dadb-app`으로 띄워 화면을 캡처해 봤다.

- 빈 에디터의 안내 문구 "여기에 SQL을 입력한다"의 한글이 네모나 빈칸 없이 보인다. 글꼴을 따로 지정하지 않았다.
- `SELECT 1 FROM users`를 넣으면 `SELECT`, `FROM`은 파란색, `users`는 보라색으로 강조된다.
- 줄 번호가 보인다.
- release 실행 파일 크기: 38,477,312바이트(약 36.7MB). 1단계(19,041,280바이트)보다 커진 것은 에디터 컴포넌트와 `tree-sitter-sql` 때문이다. 3단계에서 구성별로 다시 잰다.

### 3.3 한글 입력 확인

**환경**

| 항목 | 값 |
|---|---|
| OS | Windows 11 25H2 (빌드 26200.9711) |
| 입력기 | Microsoft IME 한국어, 두벌식. `imkrtip.dll`, `IMETIP.DLL` 파일 버전 10.0.26100.9549 |
| 대상 | release 빌드 `dadb-app.exe` |
| 확인한 사람 | AI(자동 확인). 작업지시자 지시로 대신했다(2절) |
| 확인 날짜 | 2026-11-21 |

**판정**

| 체크리스트 항목 | 근거 케이스 | 새 버전 | 이전 버전 |
|---|---|---|---|
| 1. 조합 중인 글자가 제대로 보인다 | C1 캡처 | 통과 | 통과 |
| 2. 스페이스, 엔터, 문장부호로 확정할 때 마지막 글자가 사라지지 않는다 | C2~C6 | 통과 | 통과 |
| 3. 스페이스가 두 번 들어가지 않는다 | C1, C2 | 통과 | 통과 |
| 4. 한/영 전환이 즉시 반영된다 | C7 | 통과 | 통과 |
| 5. 후보창이 커서 위치에 뜬다 | C8 캡처 | 통과 | 통과 |

두 버전 모두 1~5번을 통과했으므로 수행계획서 3.5절 기준으로 합격이다.

**케이스** (각 케이스 앞에서 Ctrl+A, Backspace로 지우고 값이 빈 것을 확인한다. 한/영 상태는 한/영 키로 맞춘다)

| 케이스 | 친 키(두벌식 글쇠) | 기대 결과 |
|---|---|---|
| C1 | `gks` → 캡처 → `r` → 캡처 → `mf` → 스페이스 | `한글 ` |
| C2 | `gksrmf` 스페이스 `dlqfur` 스페이스 | `한글 입력 ` |
| C3 | `gksrmf` 엔터 | `한글` + 줄바꿈 |
| C4 | `gksrmf` `,` | `한글,` |
| C5 | `gksrmf` `;` | `한글;` |
| C6 | `gksrmf` `'` | `한글'` |
| C7 | 영문 `SELECT '` → 한/영 → `한글 입력 테스트` → 한/영 → `', ` → 한/영 → `이름` → 한/영 → ` FROM ` → 한/영 → `사용자` → 한/영 → `;` | `SELECT '한글 입력 테스트', 이름 FROM 사용자;` |
| C8 | `gks` → 한자 키 → 캡처 → `1` | 한자 한 글자 |

C7에서 한/영 전환 6번 중 3번은 글자를 조합하는 중에 눌렀다(`트`, `름`, `자`). 조합 중이던 글자가 확정되고 바로 다음 키부터 바뀐 모드로 들어갔다.

**캡처로 본 것**

- C1 (두 버전 같음): `gks` 뒤에는 첫 줄 커서 자리에 `한`이 밑줄과 함께 보인다. `r` 뒤에는 `한ㄱ`이 보이고 조합 중인 `ㄱ`에만 밑줄이 있다. 별도의 조합 창은 뜨지 않았다.
- C8 새 버전: 후보창이 조합 중인 `한` 바로 아래에 뜨고, 왼쪽 끝이 `한`과 맞는다. 후보는 1 韓, 2 漢, 3 限 순이다.
- C8 이전 버전: 후보창(`mscandui40.candidate`, 앱 프로세스 안의 창)이 `한` 바로 아래 줄에 뜬다. 후보 한자 열이 `한` 바로 아래에 오고, 번호 열은 그 왼쪽으로 나간다. 이전 버전 후보창의 원래 모양이다.
- 두 버전 모두 `1`로 고르면 `韓`이 들어갔다.
- 캡처 파일은 저장소에 넣지 않았다. 앱 창 밖의 다른 창 내용이 함께 찍힐 수 있어서다.

**IME 버전 전환과 확인**

- 이전 버전은 설정 앱의 "이전 버전의 Microsoft IME" 스위치를 UI Automation으로 켜서 바꿨다. 설정 앱은 `HKCU\Software\Microsoft\Input\TSF\Tsf3Override\{A028AE76-01B1-46C2-99C4-ACD9858AE02F}`에 `NoTsf3Override5=1`을 쓴다.
- 같은 값을 레지스트리에 직접 쓰면 새로 띄운 앱에도 적용되지 않았다(`NoTsf3Override5`, `2`, `4`, `1`을 차례로 시험). 설정 앱이 값을 쓰면서 따로 알리는 것으로 보인다. 직접 쓴 값은 시험마다 지웠다.
- 어느 버전이 동작하는지는 앱 프로세스에 올라온 IME 모듈로 확인했다.
  - 새 버전: 없음. 앱 밖의 프로세스에서 돈다.
  - 이전 버전: `imkrtip.dll`, `imetip.dll`, `imkrapi.dll`. 한자 후보창을 연 뒤에는 `imkrhjd.dll`, `mscand20.dll`이 더해진다.
- 끝난 뒤 같은 스위치를 꺼서 새 버전으로 되돌렸다. 레지스트리는 `NoTsf3Override5=0`(설정 앱이 끌 때 쓰는 값)이고, 다시 띄운 앱에 이전 버전 모듈이 없는 것을 확인했다. 시험하는 동안 VS Code 창의 한/영 상태(열림 1, 모드 1)는 바뀌지 않았다.

**실행 출력** (새 버전)

```
VS Code IME 전(열림,모드): 1,1
앱 pid=46904 창=13046412 처음 모드=0
C1 [1 조합 표시] PASS  기대=[한글 ] 실제=[한글 ]
    시작 모드=1
    지운 뒤 값=[]
    c1_han: 값=[한] 창=529,179,2081,1313
    c1_han_g: 값=[한ㄱ] 창=529,179,2081,1313
C2 [2,3 스페이스 확정] PASS  기대=[한글 입력 ] 실제=[한글 입력 ]
C3 [2 엔터 확정] PASS  기대=[한글\n] 실제=[한글\n]
C4 [2 쉼표 확정] PASS  기대=[한글,] 실제=[한글,]
C5 [2 세미콜론 확정] PASS  기대=[한글;] 실제=[한글;]
C6 [2 작은따옴표 확정] PASS  기대=[한글'] 실제=[한글']
C7 [4 한/영 전환] PASS  기대=[SELECT '한글 입력 테스트', 이름 FROM 사용자;] 실제=[SELECT '한글 입력 테스트', 이름 FROM 사용자;]
    시작 모드=0
    전환 후 모드=1 / 0 / 1 / 0 / 1 / 0
C8 [5 한자 후보창] PASS  기대=[HANJA1] 실제=[韓]
    후보창 뒤 새로 보이는 창: (없음)
앱에 올라온 IME 모듈: 없음
VS Code IME 후(열림,모드): 1,1
```

**실행 출력** (이전 버전)

```
VS Code IME 전(열림,모드): 1,1
앱 pid=18480 창=22482032 처음 모드=0
C1 [1 조합 표시] PASS  기대=[한글 ] 실제=[한글 ]
    시작 모드=1
    지운 뒤 값=[]
    c1_han: 값=[한] 창=529,179,2081,1313
    c1_han_g: 값=[한ㄱ] 창=529,179,2081,1313
C2 [2,3 스페이스 확정] PASS  기대=[한글 입력 ] 실제=[한글 입력 ]
C3 [2 엔터 확정] PASS  기대=[한글\n] 실제=[한글\n]
C4 [2 쉼표 확정] PASS  기대=[한글,] 실제=[한글,]
C5 [2 세미콜론 확정] PASS  기대=[한글;] 실제=[한글;]
C6 [2 작은따옴표 확정] PASS  기대=[한글'] 실제=[한글']
C7 [4 한/영 전환] PASS  기대=[SELECT '한글 입력 테스트', 이름 FROM 사용자;] 실제=[SELECT '한글 입력 테스트', 이름 FROM 사용자;]
    시작 모드=0
    전환 후 모드=1 / 0 / 1 / 0 / 1 / 0
C8 [5 한자 후보창] PASS  기대=[HANJA1] 실제=[韓]
    후보창 뒤 새로 보이는 창: [18480|mscandui40.candidate|547,245,735,501]
    앱 창=529,179,2081,1313
앱에 올라온 IME 모듈: imkrtip.dll, imetip.dll, imkrapi.dll, imkrhjd.dll, mscand20.dll
VS Code IME 후(열림,모드): 1,1
```

C2~C6, C8의 "시작 모드=1, 지운 뒤 값=[]" 줄은 줄였다. 모든 케이스가 같다.

**자동 확인을 만들며 겪은 일** (에디터 문제가 아니다)

- 처음 두 번은 PC가 잠금 화면이라 앱 창을 맨 앞으로 가져오지 못하고 멈췄다. 키는 하나도 보내지 않았다.
- 새 버전 첫 실행에서 C1~C6이 영문(`gksrmf ` 등)으로 들어갔다. 스크립트가 한/영 상태를 `WM_IME_CONTROL`(`IMC_SETCONVERSIONMODE`)로 바꿨는데, 새 버전 IME는 읽히는 모드 값만 바뀌고 실제 입력은 영문 그대로였다. 한/영 키로 바꾸게 고친 뒤 모두 통과했다. 같은 실행에서 한/영 키로 전환한 C7은 처음부터 통과했다.
- 2단계 초반에 `SendKeys`로 문장을 넣었을 때 글자가 섞였다(`ussers lWHERE`). `SendKeys`는 시스템 입력 흐름에 섞여 들어가 그때 맨 앞 창과 다른 입력의 영향을 받는다. 앱 창에 `WM_CHAR`를 직접 보내면 글자 사이 간격 0~20ms에서 15번 모두 정확했다. 값이 빈 문자열로 읽힌 경우는 UI Automation 트리가 늦게 만들어진 탓이고, 다시 읽으면 정상이었다.

## 4. 피드백과 반영

- 작업지시자가 한글 입력 확인을 AI가 대신할 수 없는지 물었다(2026-11-20). AI가 실제 IME를 거치는 자동 확인으로 대신하고, 방식과 한계를 2절과 3.3절에 적었다.

## 5. 다음 단계에 미치는 영향

- 3단계에서 `SqlEditor::is_focused`의 `#[cfg(test)]`를 푼다.
- 3단계 측정은 `wgpu` 30.0.1이 들어간 지금의 잠금 파일을 기준으로 한다.
- 바이너리가 약 36.7MB로 커졌다. 3단계에서 `tree-sitter-sql`을 뺀 구성과 비교한다.
- 제안: 한글 입력 자동 확인 스크립트를 저장소(`scripts/`)에 두면 [IME 체크리스트](../manual/ime_checklist.md)를 GPUI를 올릴 때마다 같은 방식으로 다시 돌릴 수 있다. 이번 범위 밖이므로 넣을지는 작업지시자가 정한다.
