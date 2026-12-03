# Task #29 5단계 보고서: 연결 대화상자의 SSH 탭

| 항목 | 값 |
|---|---|
| 이슈 | #29 |
| 브랜치 | `task/29-ssh-tunnel` |
| 마일스톤 | P1 MVP |
| 수행계획서 | [task_29.md](../plans/task_29.md) |
| 구현계획서 | [task_29_impl.md](../plans/task_29_impl.md) |
| 작성일 | 2026-12-03 |
| 승인 | 작업지시자 지시 "승인 후 추천대로 쭉 진행"(2026-12-03)에 따라 멈추지 않고 진행(작업 절차 1절 예외) |

## 1. 한 일

- **`connection_dialog/ssh.rs`**(새 파일): SSH 탭의 칸(터널로 연결, 호스트, 포트, 사용자, 인증, 키 파일과 찾아보기, 비밀번호나 키 암호, 키체인에 저장). 터널을 껐다 켜거나 인증 방식을 바꿔도 친 값이 남는다. 편집에서 같은 방식의 비밀값은 비워 두면 바꾸지 않는다.
- **`connection_dialog.rs`**: 네트워크 DB 폼에 "연결"·"SSH 터널" 탭. 검증 오류가 난 칸의 탭을 연다. 파일 DB에는 탭이 없다. 이름표 칸을 70 → 88 px로 넓혔다("SSH 사용자"가 들어간다). 비밀값 묻기는 108 px다("SSH 비밀번호").
- **`driver_choice.rs`**: 연결 행의 둘째 줄 앞에 `SSH · `를 붙인다(`읽기 전용 · SSH · PostgreSQL · …`).
- **시험**: `main_view/tests/ssh_form.rs`(8개).

## 2. 계획과 달라진 점

없음.

## 3. 테스트와 확인 결과

구현 전 `cargo check -p dadb-app --all-targets`: `no variant ... named SshHost found for enum FormField` 등 25개 오류.

**화면**: 자식 세션에서 release 빌드의 두 탭을 찍어 보았다(`run_in_child.ps1 scripts/capture_app.ps1 -Invoke '+ 새 연결|SSH 터널|SSH 터널로 연결'`). 이름표와 칸의 자리가 맞고, "연결" 탭의 내용은 탭 줄과 이름표 폭을 빼면 전과 같다. 묻기 대화상자와 호스트 키 확인 창은 6단계에서 실제 SSH 서버로 본다.

```
cargo fmt --all -- --check        # 종료 코드 0
cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile

cargo test --workspace --no-fail-fast   # 종료 코드 0, Docker 통합 테스트 포함
45 실행 파일 1025 passed 0 failed 17 ignored
```

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

없음.
