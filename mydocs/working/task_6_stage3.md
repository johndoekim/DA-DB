# Task #6 3단계 보고서: 측정 방법과 기준값

| 항목 | 값 |
|---|---|
| 이슈 | #6 |
| 브랜치 | `task/6-workspace-sql-editor` |
| 마일스톤 | P0 스파이크 |
| 수행계획서 | [task_6.md](../plans/task_6.md) |
| 구현계획서 | [task_6_impl.md](../plans/task_6_impl.md) |
| 작성일 | 2026-11-21 |
| 승인 | 2026-11-21 (G3, 작업지시자 "응 진행": mimalloc은 권고대로 넣지 않음, 재부팅 직후 1회는 미측정, 한글 입력 자동 확인 스크립트를 저장소에 둘지는 G4에서 정함) |

## 1. 한 일

- **`crates/app/src/startup_probe.rs`** (새 파일): 콜드 스타트 측정용 준비 시각 기록.
  - `STARTUP_PROBE_ENV`(`"DADB_STARTUP_PROBE"`)
  - `probe_path(value) -> Option<PathBuf>`: 값이 없거나 비면 `None`
  - `ready_stamp(now) -> String`: epoch 밀리초 문자열, epoch 이전이면 `"0"`
  - `record_ready(path, now)`: 결과 파일에 쓴다
  - 단위 테스트 4개
- **`crates/app/src/main_view.rs`**
  - `MainView`가 만들 때 `startup_probe: Option<PathBuf>`를 환경변수에서 읽는다.
  - 첫 `render`에서 `take()`로 꺼내 `schedule_ready_record`를 한 번 건다.
  - `schedule_ready_record`는 `window.on_next_frame`으로 프레임을 그린 직후에 에디터 포커스를 확인한다.
    - 포커스가 있으면 시각을 쓰고 `cx.quit()`한다. 쓰기에 실패해도 종료한다.
    - 포커스가 없으면 다음 프레임으로 미룬다.
- **`crates/app/src/sql_editor.rs`**: `is_focused`의 `#[cfg(test)]`를 풀었다.
- **`crates/app/src/main.rs`**: `mod startup_probe;`
- **`scripts/measure_startup.ps1`**, **`scripts/measure_memory.ps1`** (새 파일): 측정 스크립트. 사용법은 [성능 측정](../manual/perf_measurement.md)에 있다.
- **`mydocs/manual/perf_measurement.md`** (새 문서), **`mydocs/README.md`**: 문서 목록에 한 줄 추가, `last_verified` 갱신.

## 2. 계획과 달라진 점

- **메모리 스크립트에 GPU 공유 메모리를 더했다.** 이 기기에서 앱은 내장 GPU(Intel Iris Xe)로 그린다. 내장 GPU는 전용 메모리가 없어 계획의 "GPU 전용 메모리"가 늘 0으로 나온다. 실제 GPU 메모리는 공유 메모리(`SharedUsage`)로 잡혀서 참고값으로 함께 출력한다. 판정에는 쓰지 않는다.
- **스크립트가 목표 대비 판정 줄도 출력한다.** 계획의 출력 항목(회별 값, 중앙값, 최댓값, 크기)에 "판정(목표 … 미만): 통과/초과" 한 줄을 더했다.
- **스크립트는 PowerShell 7 전용이다(`#Requires -Version 7.0`).** 파일이 BOM 없는 UTF-8이라 Windows PowerShell 5.1은 한글 문자열을 잘못 읽는다. 계획의 실행 명령도 `pwsh`다.
- **`mydocs/README.md`의 `last_verified`를 이 단계에서 갱신했다.** 계획에는 4단계에 있지만 이 단계에서 README를 고쳤기 때문이다.

## 3. 테스트와 확인 결과

### 3.1 테스트와 cargo 명령

테스트 4개를 먼저 쓰고 컴파일 실패를 확인한 뒤 구현했다.

```
$ cargo test -p dadb-app startup_probe     (구현 전)
error[E0432]: unresolved imports `super::probe_path`, `super::ready_stamp`, `super::record_ready`
```

```
$ cargo fmt --all --check
(변경 없음)

$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.05s

$ cargo test --workspace
running 7 tests
test startup_probe::tests::probe_path_is_none_without_value ... ok
test startup_probe::tests::probe_path_keeps_given_path ... ok
test startup_probe::tests::ready_stamp_is_epoch_millis ... ok
test main_view::tests::editor_is_focused_on_start ... ok
test startup_probe::tests::record_ready_writes_stamp ... ok
test sql_editor::tests::hangul_composition_commits_every_syllable ... ok
test main_view::tests::typed_text_goes_into_editor ... ok
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
(dadb_core, dadb_driver_postgres, doctest는 0개 통과)
```

### 3.2 스크립트 확인

- 콜드 스타트: 10회 모두 값이 나왔고 모두 0보다 크고 30초보다 작다(아래 3.4절).
- 일반 실행: 환경변수 없이 띄우면 5초 뒤에도 살아 있다. 측정 모드가 아닐 때 앱이 꺼지지 않는다.

```
환경변수 없이 5초 뒤 HasExited=False
```

### 3.3 기기 사양

| 항목 | 값 |
|---|---|
| CPU | 13th Gen Intel Core i5-1340P (12코어 16스레드) |
| RAM | 31.7 GB |
| GPU | NVIDIA GeForce RTX 3050 4GB Laptop GPU (드라이버 32.0.15.7602), Intel Iris Xe Graphics (드라이버 31.0.101.3688). **앱은 Intel Iris Xe로 그린다** |
| OS | Windows 11 25H2 (빌드 26200.9711) |
| 디스플레이 | 2560×1600, 배율 100% |
| 전원 | AC 연결 |
| 저장장치 | SAMSUNG MZVL21T0HCLR-00B00 (SSD) |
| 코드 | `f1fc747` + 이 단계의 작업 트리 |

### 3.4 세 구성 결과

| 항목 | 기준(문법 강조 포함) | 문법 강조 제외 | 기준 + mimalloc 0.1.52 |
|---|---|---|---|
| 콜드 스타트 중앙값 | **197 ms** | 204.5 ms | 189 ms |
| 콜드 스타트 최댓값 | 209 ms | 229 ms | 198 ms |
| Private Bytes 중앙값 | **102.0 MB** | 102.0 MB | 113.8 MB |
| 개인 작업 집합 | 40.2 MB | 40.2 MB | 40.9 MB |
| Working Set | 79.0 MB | 79.0 MB | 79.9 MB |
| GPU 전용 메모리 | 0.0 MB | 0.0 MB | 0.0 MB |
| GPU 공유 메모리 | 44.3 MB | 44.3 MB | 44.3 MB |
| 실행 파일 크기 | 38,484,480바이트 (36.7 MB) | 24,573,952바이트 (23.4 MB) | 38,671,872바이트 (36.9 MB) |
| 재부팅 직후 1회 | 미측정 | - | - |

**목표 대비 판정 (기준 구성)**
- 콜드 스타트: 중앙값 197 ms로 목표(1초 미만)를 통과한다.
- 대기 메모리: Private Bytes 중앙값 102.0 MB로 목표(150 MB 미만)를 통과한다.

**읽을 때 참고할 점**
- `tree-sitter-sql`은 실행 파일을 13.3 MB 키운다. 시작 시간과 대기 메모리에는 차이가 없다. 빈 에디터에서는 문법을 해석하지 않기 때문이다. 콜드 스타트 7.5 ms 차이는 회별 편차(188~229 ms) 안이다.
- mimalloc은 콜드 스타트를 8 ms(약 4%) 줄였다. 반면 판정 지표인 Private Bytes를 11.8 MB(약 12%) 늘렸다. 실제로 쓰는 메모리(개인 작업 집합)는 0.7 MB만 늘었으므로, mimalloc이 미리 확보해 두는 영역이 커밋으로 잡힌 것으로 보인다.
- **빌드 직후 첫 실행은 1.3초 안팎이었다.** 세 구성의 버린 회와 스크립트 첫 확인 때 값이 각각 1,278 / 1,297 / 1,350 ms였다. 같은 실행 파일을 다시 띄운 기준 구성 측정의 버린 회는 227 ms였다. 새 실행 파일을 처음 띄울 때 백신 검사와 파일 캐시가 겹친 것으로 보인다. 판정은 캐시가 데워진 상태의 중앙값으로 하기로 했으므로(수행계획서 3.3절) 판정에는 영향이 없다. 다만 설치나 업데이트 직후 첫 실행은 1초를 넘을 수 있다.

**측정 출력: 기준**

```
=== 기준: 콜드 스타트
버림 1회: 227 ms
 1회: 193 ms
 2회: 199 ms
 3회: 196 ms
 4회: 198 ms
 5회: 208 ms
 6회: 194 ms
 7회: 195 ms
 8회: 188 ms
 9회: 198 ms
10회: 209 ms

중앙값: 197 ms
최댓값: 209 ms
판정(목표 1000 ms 미만, 중앙값 기준): 통과
실행 파일: 38,484,480 바이트 (36.7 MB)
=== 기준: 대기 메모리
1회: Private Bytes 102.0 MB, 개인 작업 집합 40.2 MB, Working Set 79.0 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
2회: Private Bytes 102.1 MB, 개인 작업 집합 40.3 MB, Working Set 79.1 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
3회: Private Bytes 101.9 MB, 개인 작업 집합 40.2 MB, Working Set 79.0 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
4회: Private Bytes 102.0 MB, 개인 작업 집합 40.2 MB, Working Set 79.0 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
5회: Private Bytes 102.0 MB, 개인 작업 집합 40.2 MB, Working Set 79.0 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB

중앙값(MB)
  Private Bytes:  102.0
  개인 작업 집합: 40.2
  Working Set:    79.0
  GPU 전용 메모리: 0.0
  GPU 공유 메모리: 44.3
판정(목표 150 MB 미만, Private Bytes 중앙값 기준): 통과
```

**측정 출력: 문법 강조 제외** (`Cargo.toml`에서 `features = ["tree-sitter-sql"]`만 빼고 release 빌드)

```
=== 강조 제외: 콜드 스타트
버림 1회: 1297 ms
 1회: 193 ms
 2회: 202 ms
 3회: 228 ms
 4회: 194 ms
 5회: 206 ms
 6회: 203 ms
 7회: 196 ms
 8회: 208 ms
 9회: 229 ms
10회: 216 ms

중앙값: 204.5 ms
최댓값: 229 ms
판정(목표 1000 ms 미만, 중앙값 기준): 통과
실행 파일: 24,573,952 바이트 (23.4 MB)
=== 강조 제외: 대기 메모리
1회: Private Bytes 102.0 MB, 개인 작업 집합 40.2 MB, Working Set 79.0 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
2회: Private Bytes 102.0 MB, 개인 작업 집합 40.2 MB, Working Set 79.0 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
3회: Private Bytes 102.0 MB, 개인 작업 집합 40.2 MB, Working Set 79.1 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
4회: Private Bytes 101.9 MB, 개인 작업 집합 40.2 MB, Working Set 79.1 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
5회: Private Bytes 101.9 MB, 개인 작업 집합 40.1 MB, Working Set 79.0 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB

중앙값(MB)
  Private Bytes:  102.0
  개인 작업 집합: 40.2
  Working Set:    79.0
  GPU 전용 메모리: 0.0
  GPU 공유 메모리: 44.3
판정(목표 150 MB 미만, Private Bytes 중앙값 기준): 통과
```

**측정 출력: 기준 + mimalloc** (`cargo add -p dadb-app mimalloc`으로 0.1.52를 넣고 `main.rs`에 `#[global_allocator] static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;`)

```
=== mimalloc: 콜드 스타트
버림 1회: 1350 ms
 1회: 184 ms
 2회: 190 ms
 3회: 185 ms
 4회: 196 ms
 5회: 185 ms
 6회: 182 ms
 7회: 188 ms
 8회: 198 ms
 9회: 195 ms
10회: 192 ms

중앙값: 189 ms
최댓값: 198 ms
판정(목표 1000 ms 미만, 중앙값 기준): 통과
실행 파일: 38,671,872 바이트 (36.9 MB)
=== mimalloc: 대기 메모리
1회: Private Bytes 113.8 MB, 개인 작업 집합 40.8 MB, Working Set 79.9 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
2회: Private Bytes 113.7 MB, 개인 작업 집합 40.9 MB, Working Set 79.9 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
3회: Private Bytes 113.8 MB, 개인 작업 집합 40.9 MB, Working Set 79.9 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
4회: Private Bytes 113.8 MB, 개인 작업 집합 40.9 MB, Working Set 79.9 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB
5회: Private Bytes 113.8 MB, 개인 작업 집합 40.9 MB, Working Set 79.9 MB, GPU 전용 0.0 MB, GPU 공유 44.3 MB

중앙값(MB)
  Private Bytes:  113.8
  개인 작업 집합: 40.9
  Working Set:    79.9
  GPU 전용 메모리: 0.0
  GPU 공유 메모리: 44.3
판정(목표 150 MB 미만, Private Bytes 중앙값 기준): 통과
```

### 3.5 임시 변경이 남지 않았는지 확인

문법 강조 제외는 `git checkout -- Cargo.toml Cargo.lock`, mimalloc은 `git checkout -- crates/app/Cargo.toml Cargo.lock`과 `main.rs`의 두 줄 삭제로 되돌렸다. 두 파일 모두 이 단계에서 따로 고친 적이 없어 `checkout`이 이 단계의 작업을 지우지 않는다. 되돌린 뒤의 출력:

```
=== git status --short
 M crates/app/src/main.rs
 M crates/app/src/main_view.rs
 M crates/app/src/sql_editor.rs
?? crates/app/src/startup_probe.rs
?? scripts/
=== git diff --stat
 crates/app/src/main.rs       |  1 +
 crates/app/src/main_view.rs  | 30 ++++++++++++++++++++++++++++--
 crates/app/src/sql_editor.rs |  1 -
 3 files changed, 29 insertions(+), 3 deletions(-)
=== mimalloc 흔적
없음
```

`main.rs`의 한 줄은 `mod startup_probe;`다. 되돌린 뒤 다시 release 빌드한 실행 파일 크기는 38,484,480바이트로 기준 구성과 같다.

### 3.6 문서 확인 (C1~C4)

```
== C1
D:\BAK\Source\DA-DB\mydocs\manual\templates\impl.md: task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\report.md: ../plans/task_{이슈}_impl.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}.md
D:\BAK\Source\DA-DB\mydocs\manual\templates\stage.md: ../plans/task_{이슈}_impl.md
== C2
== C3
== C4
```

- C1: 템플릿의 자리표시자 링크 5건뿐이다. Task #5와 같은 기준으로 판정에서 뺀다([Task #5 1단계 보고서](task_5_stage1.md) 2절). 이번 작업에서 템플릿은 바꾸지 않았다(`git diff --stat main -- mydocs/manual/templates` 출력 없음).
- C2~C4: 출력 없음.
- 스크립트 두 개도 BOM 없는 UTF-8이다.

## 4. 피드백과 반영

없음.

## 5. 다음 단계에 미치는 영향

**작업지시자 결정이 필요한 것**

- **mimalloc**: 권고는 **지금은 넣지 않는다**이다.
  - 넣으면 판정 지표인 대기 메모리(Private Bytes)가 12% 늘고, 얻는 것은 콜드 스타트 8 ms다.
  - mimalloc이 이득을 주는 곳은 작은 할당이 많은 작업(결과 스트리밍, 결과 표)인데 아직 그런 코드가 없어 잴 수 없다.
  - 결과 표를 만드는 #7에서 10만 행 스크롤과 함께 다시 재서 정하는 것을 권한다.
  - 넣기로 하면 4단계에서 위 두 줄을 다시 넣고, rust_style.md 9절 M-MIMALLOC-APPS에 결정을 적는다.
- **재부팅 직후 1회**: 지금은 미측정이다. 재부팅해 주시면 로그인 직후 `pwsh scripts/measure_startup.ps1 -Warmup 0 -Runs 1`로 잰다. 어려우면 미측정으로 둔다.

**4단계가 알아야 할 것**

- CLAUDE.md 9절 명령어에 두 측정 스크립트를 넣고, 10절에 [성능 측정](../manual/perf_measurement.md) 행을 더한다.
- 빌드 직후 첫 실행이 1.3초 안팎이었던 점을 최종 보고서의 위험 요소로 옮긴다.
