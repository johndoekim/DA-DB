# Task #74 구현계획서: DBeaver 연결 정보 가져오기

| 항목 | 값 |
|---|---|
| 이슈 | #74 |
| 브랜치 | `task/74-dbeaver-import` |
| 마일스톤 | P2 |
| 수행계획서 | [task_74.md](task_74.md) |
| 작성일 | 2026-12-13 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시로 진행한다 |

> 각 단계가 끝나면 G3 게이트에서 멈추고 작업지시자의 승인을 받는다. 승인 전에는 다음 단계를 시작하지 않는다(작업 절차 1절의 예외 제외). 이 작업은 예외(이어서 진행 지시)로 단계 보고서를 쓰고 커밋한 뒤 다음 단계로 간다.

**목표:** DBeaver 작업 공간의 연결·폴더·저장된 비밀번호를 읽어, 사용자가 고른 연결을 DA-DB 연결 목록과 키체인으로 옮긴다.

## 공통 제약

- DBeaver 파일을 읽고 바꾸는 판단은 `dadb-config`의 `dbeaver` 모듈에 둔다. 파일 읽기만 가장자리 함수이고 나머지는 순수 함수다. 앱은 이 모듈과 `ConnectionStore`를 거친다(CLAUDE.md 5절).
- DB 대응 표는 `dadb-config`에 둔다. 앱은 드라이버 이름으로 분기하지 않고, 이 빌드의 드라이버(`DriverChoice`의 `id`, `form`)를 넘긴다.
- 파일 읽기와 키체인 쓰기는 `dadb-io` 작업 스레드에서 한다(UI 스레드 I/O 없음).
- 비밀번호(DB 비밀번호, SSH 비밀번호, 키 암호)는 `Password`(버려질 때 0으로 덮는다)로만 든다. 비밀번호를 담는 형에는 `Debug`를 두지 않는다. 비밀번호 파일의 JSON 오류는 고정 문구로 바꾼다. 푼 바이트는 `Zeroizing<Vec<u8>>`에 둔다.
- 가져온 프로필은 `build_profile`(대화상자와 같은 검증)로 만든다.
- 테스트는 사용자의 실제 DBeaver 폴더를 읽지 않는다. 앱의 기본 위치는 `Storage`로 주입하고, 테스트는 임시 폴더를 준다. 실제 파일 확인은 무시 테스트로 따로 돌리고 수와 분류만 출력한다.
- 새 의존성: `dadb-config`에 `aes = "0.9"`, `cbc = "0.2"`(둘 다 `russh`를 거쳐 이미 빌드에 있다), `zeroize`(작업 공간 의존성). 잠금 파일에 새 크레이트가 생기지 않아야 한다.
- 사용자 글은 지금 말투(평서형 "…다")를 따른다.

## 검토 시 주의할 점

- **운영 연결**: `prod` 유형, 운영으로 보이는 사용자 유형, 모르는 유형이 모두 운영 표시로 들어온다(1단계 `connection_types_map_to_tag`).
- **비밀번호가 새는 길**: 비밀번호 파일이 깨졌거나 값의 형이 틀려도 오류 글에 비밀번호가 없다(1단계 `credential_errors_hide_values`). 화면 글, 상태 줄, 알림에도 없다.
- **가져오면 안 되는 연결**: 옮기지 못하는 SSH나 처리기가 있는 연결을 터널 없이 들이지 않는다(1단계 `unsupported_tunnels_are_blocked`, 2단계 고를 수 없음).
- **다시 가져오기**: 같은 작업 공간을 두 번 가져와도 연결과 폴더가 겹쳐 생기지 않는다(같은 이름은 처음에 고르지 않음, 같은 경로의 폴더는 다시 씀).
- **실제 사용자 파일**: 테스트와 화면 캡처가 `%APPDATA%\DBeaverData`를 읽지 않는다.

---

## 1단계: `dadb-config`의 `dbeaver` 모듈

**파일**
- 생성: `crates/config/src/dbeaver.rs`(모듈 머리, 찾기·읽기 가장자리), `crates/config/src/dbeaver/source.rs`(JSON 읽기), `crates/config/src/dbeaver/credentials.rs`(풀기), `crates/config/src/dbeaver/plan.rs`(대응 표, 변환, 적용)
- 수정: `crates/config/src/lib.rs`, `crates/config/src/profile.rs`(`SecretChanges`를 만드는 함수), `crates/config/Cargo.toml`, `Cargo.toml`(작업 공간 의존성)
- 테스트: 각 파일의 `tests`

**인터페이스(만드는 것)**
- 찾기
  - `dbeaver_data_dir(home: Option<&Path>, data: Option<&Path>) -> Option<PathBuf>`: OS별 `DBeaverData`(Windows·Linux는 `data/DBeaverData`, macOS는 `home/Library/DBeaverData`). 순수 함수이고, 앱이 `dirs`로 얻은 폴더를 넘긴다.
  - `find_dbeaver_dir(chosen: &Path) -> Option<PathBuf>`: `chosen`, `chosen/.dbeaver`, `chosen/General/.dbeaver`, `chosen/workspace6/General/.dbeaver` 가운데 `data-sources.json`이 있는 첫 폴더.
  - `read_dbeaver(dir: &Path) -> Result<DbeaverWorkspace, DbeaverError>`: `data-sources.json`과 `data-sources-*.json`(이름순)을 읽고, 저장소마다 `credentials-config{접미사}.json`을 푼다. 비밀번호 파일이 없거나 풀지 못하면 그 저장소는 비밀번호 없이 읽고 `DbeaverWorkspace::notices`에 남긴다.
- 형
  - `DbeaverWorkspace { pub dir: PathBuf, connections: Vec<SourceConnection>, connection_types: …, pub notices: Vec<String> }`. `SourceConnection`은 비공개이고 비밀번호를 담아 `Debug`가 없다.
  - `DbeaverError { NotFound(PathBuf), Io { path, message }, Json { path, line, column } }`. `Display`는 경로와 위치만 담는다.
  - `ImportPlan { pub dir: PathBuf, pub notices: Vec<String>, pub items: Vec<ImportItem> }`.
  - `ImportItem { pub name: String, pub folder: Vec<String>, pub db: String, pub tag: ConnectionTag, pub access: AccessMode, pub state: ItemState, pub notes: Vec<String>, … }`(프로필과 비밀번호는 비공개).
  - `ItemState { Ready, Duplicate, Blocked(String) }`: `Duplicate`는 가져올 수 있지만 처음에 고르지 않는다.
- 변환·적용(순수)
  - `plan_import(workspace: &DbeaverWorkspace, drivers: &[(&str, TargetForm)], list: &ConnectionList, keychain: bool) -> ImportPlan`
  - `apply_import(list: &mut ConnectionList, plan: ImportPlan, chosen: &[usize], now: SystemTime) -> Vec<(ConnectionId, SecretChanges)>`: 폴더를 경로로 찾거나 만들고, 새 id로 연결을 더하고, 이름이 겹치면 `이름 (2)`부터 빈 번호를 붙인다. 키체인 일을 돌려준다.
- `SecretChanges::set(password: Option<Password>, ssh_password: Option<Password>, ssh_passphrase: Option<Password>) -> SecretChanges`: 있는 것은 `Set`, 없는 것은 `Keep`.

**규칙(수행계획서 3절)**
- DB 대응: (`postgresql`, `postgres-jdbc`|`postgresql`) → `postgres`, (`mysql`, `mysql8`|`mysql5`) → `mysql`, (`sqlite`|`generic`, `sqlite_jdbc`) → `sqlite`. 표에 없으면 `지원하지 않는 DB({이름})`이고, 이름은 아는 provider면 `SQL Server`·`Oracle`·`MariaDB` 등, 모르면 `provider/driver`다. 표에 있지만 `drivers`에 없으면 `이 빌드에 {이름} 드라이버가 없다`다.
- 대상: `configurationType`이 `URL`이면 `jdbc:postgresql://호스트:포트/DB`, `jdbc:mysql://…`, `jdbc:sqlite:경로`를 읽는다. 포트가 비면 드라이버의 기본 포트(`NetworkDefaults`)다.
- 사용자와 비밀번호: 비밀번호 파일의 `#connection`이 먼저, 없으면 `configuration`의 `user`·`password`(옛 판, #6564). `save-password`가 거짓이거나 비밀번호가 없거나 `keychain`이 거짓이면 "연결할 때 묻기"다.
- 운영 표시·커밋·읽기 전용: 수행계획서 3.4절. 기본 유형이 아닌 유형은 `연결 유형 '{이름}': {근거}로 운영으로 두었다`나 `…운영이 아니다`를 알림에 넣는다.
- SSH·TLS: 수행계획서 3.6절. `remotePort`처럼 숫자가 문자열이나 실수로 와도 읽는다.
- 알림 글(행마다): 드라이버 속성 `N개`, 시작 설정, TLS, 인증 방식, 저장했다는데 없는 비밀번호, `같은 이름의 연결이 있다`. 폴더 이름이 빈 조각은 `빈 폴더 이름은 건너뛰었다`.

- [ ] **1. 실패하는 테스트 작성**
  - `source.rs`: `reads_connections_and_folders`(문서 예시 꼴, 폴더 키가 경로, `parent` 꼴), `missing_fields_block_only_that_connection`, `json_error_has_position_only`
  - `credentials.rs`: `decrypts_dbeaver_credentials`(테스트가 같은 키로 암호화한 파일), `wrong_key_or_broken_file_is_error`, `credential_errors_hide_values`(형이 틀린 값, 깨진 JSON의 오류 글에 비밀번호 글자가 없다)
  - `plan.rs`: `maps_supported_drivers`, `unsupported_and_missing_drivers_are_blocked`, `url_configuration_is_read`, `connection_types_map_to_tag`(`dev`·`test`·`prod`, 확인 실행이 켜진 사용자 유형, 이름에 `prod`, 모르는 유형), `commit_follows_bootstrap_then_type`, `read_only_is_kept`, `ssh_password_and_key_are_mapped`, `unsupported_tunnels_are_blocked`(에이전트, `keyValue`, 점프 서버, 원격 주소, 프록시 처리기), `tls_handler_sets_require_and_notes`, `passwords_follow_save_flag_and_keychain`, `duplicate_names_start_unselected`, `notes_list_unmoved_settings`, `invalid_profile_is_blocked`(빈 호스트)
  - `plan.rs`(적용): `apply_creates_and_reuses_folders`(같은 경로의 DA-DB 폴더를 다시 쓴다), `apply_numbers_duplicate_names`, `apply_returns_secrets_for_chosen_only`
  - `dbeaver.rs`: `finds_workspace_from_parent_folders`, `reads_extra_storages_with_their_credentials`, `missing_credentials_file_is_a_notice`, `real_workspace`(`#[ignore]`, 환경 변수 `DADB_DBEAVER_DIR`이나 기본 위치, 수와 분류만 출력)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-config dbeaver` — 모듈이 없어 컴파일 오류.
- [ ] **3. 구현**
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-config`
- [ ] **5. 실제 파일 확인**: `cargo test -p dadb-config real_workspace -- --ignored --nocapture`. 연결 수, 가져올 수 있는 수, 까닭별 수, 비밀번호를 읽은 수만 본다.
- [ ] **6. 전체 확인**: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `Cargo.lock`에 새 크레이트가 없음
- [ ] **7. 변이 확인**: `prod` 운영 대응, 모르는 유형의 운영, SSH 막기, 비밀번호 오류 글 숨기기, 같은 경로 폴더 다시 쓰기를 하나씩 망가뜨린다.
- [ ] **8. 단계 보고서**: `mydocs/working/task_74_stage1.md`
- [ ] **9. 커밋**: `Task #74: 1단계 - DBeaver 파일 읽기와 변환`

---

## 2단계: 가져오기 대화상자

**파일**
- 생성: `crates/app/src/import_dialog.rs`
- 수정: `crates/app/src/connection_store.rs`(일괄 가져오기, DBeaver 읽기), `crates/app/src/connection_panel.rs`(`⋯` 메뉴, 빈 목록 버튼, `PanelEvent::Import`), `crates/app/src/main_view.rs`(이벤트 잇기, `Storage.dbeaver`), `crates/app/src/main.rs`(모듈, 기본 위치)
- 테스트: `crates/app/src/main_view/tests/import.rs`(새 파일), 테스트 도우미(DBeaver 씨앗 폴더 만들기)

**인터페이스**
- `Storage.dbeaver: Option<PathBuf>`: 처음 찾아볼 `DBeaverData` 폴더. `main.rs`는 `dbeaver_data_dir(dirs::home_dir(), dirs::data_dir())`를 작업 스레드에서 구한다(설정 폴더처럼 UI 스레드에서 셸 API를 부르지 않는다, #72 18-20).
- `ConnectionStore::read_dbeaver(&self, dir: PathBuf) -> impl Future<Output = Result<DbeaverWorkspace, String>>`: `dadb-io`에서 `find_dbeaver_dir`와 `read_dbeaver`.
- `ConnectionStore::import(&mut self, plan: ImportPlan, chosen: &[usize], cx) -> usize`: `apply_import` 뒤 한 번 저장하고 키체인 일을 차례로 한다. `persist`의 키체인 일은 `Vec<SecretJob>`가 된다.
- `PanelEvent::Import`: `⋯` 메뉴(`conn-more`)의 `DBeaver에서 가져오기…`(`MENU_IMPORT`)와 빈 목록의 `DBeaver에서 가져오기`(`conn-import`) 버튼이 낸다.
- `open_import_dialog(window, cx, store, drivers: Vec<(&'static str, TargetForm)>, start: Option<PathBuf>)`:
  - 상태: 읽는 중(`불러오는 중…`), 실패(까닭과 `다른 폴더…`), 읽음(목록).
  - 읽음: 위에 읽은 곳(`import-source`)과 `다른 폴더…`(`import-pick`), 작업 공간 알림(`import-notice`), `모두 고르기`(`import-all`). 행마다 고르기 칸(`("import-check", i)`), 이름, `DB · 폴더 경로`, `운영`·`읽기 전용` 표시, 알림이나 까닭(`("import-note", i)`). `Blocked`는 칸이 꺼져 있다.
  - 아래: `취소`(`import-cancel`), `가져오기 (N)`(`import-ok`, 고른 것이 없으면 꺼짐).
  - 가져오면 닫고 알림 `DBeaver에서 연결 N개를 가져왔다`를 띄우고, 가져온 폴더를 펼친다.
  - `다른 폴더…`는 OS 폴더 고르기(`prompt_for_paths`, 폴더만)로 고른 폴더를 다시 읽는다.
  - 바깥을 눌러도 닫지 않는다.

- [ ] **1. 실패하는 테스트 작성**(`main_view/tests/import.rs`, 임시 DBeaver 폴더)
  - `import_menu_opens_dialog_with_connections`(`⋯` 메뉴, 행 글, 운영·읽기 전용 표시)
  - `empty_list_offers_import`
  - `blocked_rows_cannot_be_checked`(까닭 글, 칸 꺼짐)
  - `duplicates_start_unchecked`
  - `import_saves_connections_folders_and_passwords`(파일의 연결·폴더, 메모리 키체인의 비밀번호, 알림 글)
  - `reimport_reuses_folders`
  - `missing_workspace_shows_reason`
  - `cancel_imports_nothing`
  - `import_refused_when_list_unreadable`(목록을 읽지 못한 실행)
- [ ] **2. 테스트 실패 확인**: `cargo test -p dadb-app main_view::tests::import`
- [ ] **3. 구현**
- [ ] **4. 테스트 통과 확인**: `cargo test -p dadb-app`
- [ ] **5. 전체 확인**: fmt, clippy(작업 공간, `frame-probe`), `cargo test --workspace`
- [ ] **6. 변이 확인**: 막힌 행 고르기, 겹치는 이름 처음 고르기, 비밀번호 저장 빠뜨리기, 폴더 펼치기 빠뜨리기.
- [ ] **7. 단계 보고서**: `mydocs/working/task_74_stage2.md`
- [ ] **8. 커밋**: `Task #74: 2단계 - 가져오기 대화상자`

---

## 3단계: 측정, 화면, 문서, 최종 검토

- [ ] **1. 측정**(자식 세션, `main`과 번갈아): 실행 파일 크기, 콜드 스타트(20회 × 네 묶음), 대기 메모리(5회 × 두 묶음). 브랜치를 먼저 빌드하거나, `main` 빌드 뒤에는 `cargo clean -p dadb-app -p dadb-config --release`(#73 4단계의 함정).
- [ ] **2. 화면 캡처**(자식 세션): 테스트용 DBeaver 씨앗 폴더를 `-Invoke`로 연 대화상자(운영·읽기 전용·막힌 행·겹치는 이름), 빈 목록의 버튼, `⋯` 메뉴. 실제 사용자 폴더는 캡처하지 않는다.
- [ ] **3. 문서**: `architecture.md` "연결 저장"에 "DBeaver 가져오기"(형식과 출처, 대응 규칙, 비밀번호 다루기), `roadmap.md` 메모, `tech_stack.md`의 의존성 표(`aes`, `cbc`).
- [ ] **4. 최종 검토**: 새 검토자(서브에이전트)에게 브랜치 차이를 맡기고 찾은 것을 고친다.
- [ ] **5. 전체 확인**과 변이 확인(검토 고침).
- [ ] **6. 단계 보고서**: `mydocs/working/task_74_stage3.md`
- [ ] **7. 커밋**: `Task #74: 3단계 - 측정, 문서, 최종 검토`
