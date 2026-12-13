# Task #72 5단계 보고서: 측정, 화면 확인, 문서, 최종 검토

| 항목 | 값 |
|---|---|
| 이슈 | #72 |
| 브랜치 | `task/72-connection-polish` |
| 마일스톤 | P2 |
| 수행계획서 | [task_72.md](../plans/task_72.md) |
| 구현계획서 | [task_72_impl.md](../plans/task_72_impl.md) |
| 작성일 | 2026-12-13 |
| 승인 | 작업지시자의 이어서 진행 지시(2026-12-12)로 G3에서 멈추지 않고 진행 |

## 1. 측정(자식 세션, `main`과 번갈아)

`main`(`dc757b6`)은 `git worktree add --detach target/wt-main main`으로 꺼내 같은 빌드 폴더에서 release로 빌드했다. 실행 파일은 `target/measure-main/`, `target/measure-branch/`에 복사해 `-Exe`로 넘겼다. 측정 전 원래 세션의 전체 CPU는 약 5.7%였다(16 논리 프로세서, 5초 동안 프로세스 CPU 시간 합). 자식 세션 값은 원래 세션 기준값과 견주지 않는다.

### 실행 파일 크기

| `main` | 브랜치 | 차이 |
|---|---|---|
| 56,068,096 B | 56,141,312 B | +73,216 B(+0.13%) |

키링 저장소의 `search` 기능을 끈 몫(1단계에서 -15,360 B)보다 새 코드(경로 규칙, 충돌 검사, 남긴 키체인 일, `@revoked`, 대화상자 칸)와 `zeroize` 호출이 늘린 몫이 크다.

### 콜드 스타트(`measure_startup.ps1 -Runs 20`, 중앙값 ms)

| 묶음 | 순서 | `main` | 브랜치 |
|---|---|---|---|
| 1 | `main` 먼저 | 305 | 308 |
| 2 | `main` 먼저 | 301 | 309 |
| 3 | 브랜치 먼저 | 308 | 306 |
| 4 | 브랜치 먼저 | 306.5 | 314 |

같다. 앞 두 묶음에서 브랜치가 조금 높아 순서를 바꿔 두 묶음을 더 쟀다. 묶음 사이의 흔들림(301~314 ms) 안이고 3묶음은 브랜치가 낮다. 측정 스크립트는 설정 폴더를 환경 변수(`DADB_CONFIG_DIR`)로 주므로 18-20의 스레드 길은 지나지 않는다(수행계획서 3.2절). 그 길에서 UI 스레드가 기다리지 않게 된 셸 API 호출은 1단계에서 첫 호출 3.0~4.6 ms로 쟀다.

### 대기 메모리(`measure_memory.ps1 -Runs 5 -Connect`, 중앙값)

| 묶음 | `main` Private Bytes | 브랜치 Private Bytes |
|---|---|---|
| 1 | 100.4 MB | 100.4 MB |
| 2 | 100.3 MB | 100.4 MB |

같다. 연결 파일 내용(몇 KB)을 기억하는 것 말고 늘어난 상태가 없다.

## 2. 한글 입력(Windows Microsoft IME, 자식 세션, release)

```
& ./scripts/run_in_child.ps1 -JobTimeoutSeconds 1200 scripts/check_ime.ps1 -Exe <브랜치 실행 파일> `
  -Targets '연결 이름,호스트,사용자,DB 이름,CA 파일,SSH 호스트,SSH 사용자,키 파일,파일'
```

새 연결 대화상자의 칸 아홉 개 모두 C1~C8 통과(`판정(값 비교 케이스): 모두 통과`). 3단계에서 고친 경로 칸 케이스가 처음 실제로 돌았다.

| 칸 | C3(Enter로 저장) |
|---|---|
| CA 파일 | `tls_ca_file = '~/한글'` |
| 키 파일 | `key_file = '~/한글'` |
| 그 밖 | `name`·`host`·`user`·`database`·SSH `host`·SSH `user`·`path` = `한글` |

조합 표시(1번)는 `키 파일-C1-gksr.png`에서 `한ㄱ`가 조합 중으로 보이고, 후보창(5번)은 `CA 파일-C8-hanja.png`에서 칸 바로 아래에 뜬다. SSH 탭에는 `키 파일` 아래에 `키 암호` 칸이 따로 보인다(29-7).

## 3. 화면 캡처(자식 세션, `capture_app.ps1 -Seed`)

스크래치 폴더의 예시 연결 파일(긴 SQLite 경로, 키체인 PG, SSH 키 방식, 상대 CA 경로)로 띄웠다. 캡처는 저장소에 넣지 않는다.

| 캡처 | 본 것 |
|---|---|
| `panel-long-path` | 파일 DB 행이 `SQLite · C:\Users\사용자\Docu…이스_최종본.db`로 가운데를 줄여 파일 이름 끝이 보인다(28-7). 네트워크 행은 지금처럼 끝을 줄인다 |
| `edit-keychain` | 키체인 연결의 편집 대화상자에 `빈 비밀번호로 바꾸기` 확인란이 `비밀번호를 키체인에 저장` 옆에 보이고, 비밀번호 칸 자리 글은 `비워 두면 바꾸지 않는다`다 |
| `edit-clear-password` | 확인란을 켜면 비밀번호 칸의 자리 글이 사라지고 칸이 비어 있다(18-24). 막힌 칸의 모양은 GPUI Kit 기본값이라 다른 칸과 거의 같다 |
| `edit-ssh-key` | SSH 탭에 `키 파일 ~/.ssh/id_ed25519`와 `키 암호` 칸(`암호 없는 키면 비운다`)이 따로 있다(29-6, 29-7) |
| `relative-ca` | 상대 CA 경로 연결을 누르면 연결 행과 상태 줄에 `연결 실패: CA 파일 경로가 상대 경로라 연결하지 않았다: certs\ca.pem. 연결을 편집해 절대 경로로 고친다`(19-4). 비밀번호를 묻지 않는다 |

## 4. 문서

- 아키텍처(`mydocs/tech/architecture.md`)
  - TLS: CA 묶음 규칙(읽을 수 있는 인증서만, 하나도 없으면 실패, 일부 건너뜀은 알리지 않음).
  - 연결 저장: 설정 폴더 찾기 스레드, 저장 예시의 경로 주석, "나중에 저장한 쪽이 이긴다"를 다른 곳에서 바뀐 파일을 덮어쓰지 않는 규칙으로, 경로 규칙(따옴표, `~`, 상대 경로 거절, 빈 값).
  - 키체인: 빈 비밀번호로 바꾸기, SSH 비밀번호와 키 암호 칸, 저장이 실패한 변경의 키체인 일, 키체인 쓰기 실패, 메모리의 비밀값과 한계.
  - 대화상자: 바깥을 눌러도 닫히지 않음, 파일 DB 대상의 가운데 줄임.
  - SSH 터널: 대화상자 비밀값의 수명, 로그인 상태, 여는 작업의 약한 참조, `@revoked`(범위와 `OpenSSH`와의 차이, 철회된 키만 있는 호스트).
- 기술 스택(`tech_stack.md`): 키링 저장소 기능, `zeroize` 행.
- 로드맵(`roadmap.md`): #72 메모(#73이 이 충돌 검사와 경로 규칙 위에서 파일을 고친다).
- 한글 입력 체크리스트(`ime_checklist.md`): 경로 칸의 `~/` 앞부분.

## 5. 최종 검토

새 검토자 서브에이전트에게 `git diff main...HEAD`, 고치던 문서, 수행계획서·구현계획서·단계 보고서를 주었다(측정 중이라 cargo 없이 읽기만). 막는 결함은 없고, 21개 결함 모두 코드에 반영됐다고 했다. 찾은 것을 코드로 확인하고 다음처럼 했다.

| 찾은 것 | 확인 | 한 일 |
|---|---|---|
| 철회된 키만 저장된 호스트가 다른 키를 내밀면 처음 보는 키로 묻는다. `main`은 바뀐 키로 거절했다. 키가 털린 호스트에서 중간자가 확인 창을 띄울 수 있다 | 맞다. 4단계가 구현계획서의 "known에서 철회된 키는 뺀다"를 판단에도 썼다. 수행계획서 2절은 알고리즘 선호에서만 빼라고 했다 | 철회된 키의 보통 줄은 저장된 키로 센다(`OpenSSH`와 같다). 알고리즘 선호에서만 뺀다. `revoked_algorithm_is_not_preferred`가 `Changed`를 본다 |
| 손으로 비운 `key_file = ""`(키 방식)이 파일 전체를 읽지 못하게 한다. `main`은 읽고 연결할 때 실패했다 | 맞다(3단계의 빈 값 거르기). 수행계획서 3.4절 A("파일이 통째로 읽히지 않는 일이 없다")와 어긋난다 | 키 파일은 빈 값을 거르지 않는다. 연결할 때 `with_home`이 `KeyFile` 상대 경로로 거절한다. 테스트 `empty_key_file_keeps_file_readable` |
| 인증 직후 끊김을 `Unreachable`로 알려 "SSH 호스트와 포트를 확인한다"가 붙는다 | 맞다. 서버에는 닿았다 | `SshFailure::Other`(`SSH 연결에 실패했다: 인증 직후 SSH 서버가 연결을 끊었다`) |
| `StoredConnections`의 `Debug`가 파일 내용을 그대로 보인다 | 지금 출력하는 곳은 없다. 사용자가 `password` 칸에 비밀번호를 직접 쓴 파일일 수 있다 | `Debug`를 직접 써서 폴더와 바이트 수만 보인다 |
| `main.rs`의 "환경 변수만 읽는다" 주석 | Windows는 `USERPROFILE`이 없으면 Win32 API를 부른다 | 주석을 고쳤다 |
| `target_line(.., file: bool, ..)` | CLAUDE.md 8절(상태는 enum) | `&ProfileTarget`를 받는다 |
| 아키텍처 "경로"의 빈 값, 거절을 알리는 곳 | 맞다(빈 값은 CA 파일만, 열린 연결이면 탭 알림) | 문서를 고쳤다 |
| 잠금 독을 그대로 쓰는 것이 계획(저장하지 않고 알림)과 다르다 | 맞다. 1단계 보고서는 적었지만 "달라진 점"에 넣지 않았다. `dadb-io`는 패닉을 잡지 않아 실제로는 스레드가 끝난다 | 아래 7절에 적었다 |
| 28-7, 18-18, 18-20, 18-29에 자동 테스트가 없다 | 28-7은 캡처, 18-18은 1단계의 `cargo tree`와 크기, 18-20은 시작 측정과 1단계 시간, 18-29는 계획대로(구현계획서 2단계) | 그대로 둔다 |
| `~`는 `std::env::home_dir`(`USERPROFILE`), 사용자 `known_hosts`는 `dirs::home_dir`(셸 API)로 찾아 `USERPROFILE`을 바꾼 환경에서 다를 수 있다 | 맞다. 보통은 같다 | 한계로 적는다(최종 보고서) |

고친 뒤 확인한 변이(하나씩 바꾸고 되돌림, `cmp`로 확인). 4개 모두 잡혔다.

| | 바꾼 것 | 잡은 테스트 |
|---|---|---|
| R1 | 판단에서 철회된 키 줄을 빼기(검토 전 동작) | `revoked_algorithm_is_not_preferred` |
| R1b | 알고리즘 선호에 철회된 키를 셈 | `revoked_algorithm_is_not_preferred` |
| R2 | 빈 `key_file`을 없는 것으로 봄(검토 전 동작) | `empty_key_file_keeps_file_readable` |
| R3 | 인증 직후 끊김을 `Unreachable`로 | `drop_right_after_auth_is_a_failure` |

한글 입력과 캡처는 검토 전 실행 파일로 했다. 검토 뒤 바꾼 화면 코드는 `target_line`의 인자 모양뿐이라 그리는 것이 같다.

## 6. 전체 확인

```text
$ cargo fmt --all --check
(출력 없음)
$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 25.95s
$ cargo clippy -p dadb-app --all-targets --features frame-probe --target-dir target/frame-probe -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 15.73s
$ cargo test --workspace --no-fail-fast -- --test-threads=4
58 suites, 2013 passed, 0 failed, 21 ignored
```

## 7. 계획과 달라진 점

- **`@revoked`와 저장된 키**: 구현계획서는 철회된 키를 `known`에서 빼라고 했다. 4단계는 그대로 했고, 최종 검토에서 판단에는 남기고 알고리즘 선호에서만 빼도록 바꿨다(위 5절). 수행계획서 2절의 범위와 같다.
- **빈 키 파일 경로**: 3단계는 빈 `key_file`도 없는 것으로 읽었다. 최종 검토에서 `main`처럼 그대로 읽도록 되돌렸다.
- **인증 직후 끊김의 오류 갈래**: 구현계획서는 `Unreachable`이었다. `Other`로 바꿨다.
- **잠금 독**: 수행계획서 3.1절과 구현계획서 1단계는 `DiskState` 잠금이 독이 들면 저장하지 않고 알린다고 했다. 1단계는 독이 든 값을 그대로 쓴다(`lock_disk`, 파일 내용과 할 일 목록이라 반쯤 바뀐 값이 없다). `dadb-io` 스레드는 패닉을 잡지 않아 독이 든 뒤에는 그 스레드가 이미 끝나 있다.
- **콜드 스타트 묶음**: 두 묶음을 계획했지만 브랜치가 조금 높게 나와 순서를 바꿔 두 묶음을 더 쟀다.

## 8. 다음 단계에 미치는 영향

- 최종 보고서와 PR.
