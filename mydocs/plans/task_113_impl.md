# Task #113 구현계획서: Windows 배포 패키지

| 항목 | 값 |
|---|---|
| 이슈 | #113 |
| 브랜치 | `task/113-windows-package` |
| 수행계획서 | [task_113.md](task_113.md) |
| 작성일 | 2026-12-24 |
| 승인 | 작업지시자의 Phase 3 연속 진행 지시로 진행 |

## 공통 제약

- 새 크레이트를 실행 파일에 넣지 않는다. 빌드 때만 쓰는 `embed-resource`는 GPUI가 이미 같은 판을 쓴다.
- Linux 빌드는 그대로 된다(CI가 Linux에서 돈다).
- 앱은 원래 세션에서 띄우지 않는다. 띄우는 확인은 자식 세션에서 한다.
- 설치 시험은 이 PC의 실제 설정 폴더와 키체인을 건드리지 않는다.

## 놓치기 쉬운 것

1. 리소스가 둘이다: GPUI의 매니페스트(고해상도, 공용 컨트롤)와 앱의 아이콘·버전. 앱 것을 더한 뒤에도 매니페스트가 남아 있어야 한다 → 1단계에서 실행 파일의 리소스를 읽어 본다
2. 정적 런타임에서 실행 파일이 새 DLL을 부르게 될 수 있다 → 2단계의 DLL 확인이 허용 목록에 없는 것을 막는다
3. 앱이 떠 있는데 덮어 설치한다 → 3단계
4. 경로에 한글이나 빈칸이 있는 사용자 폴더에 설치한다 → 3단계
5. 제거가 설정 폴더를 지운다 → 3단계에서 앞뒤를 견준다

## 1단계: 실행 파일

**파일**: `.cargo/config.toml`(생성), `crates/app/build.rs`(생성), `crates/app/resources/windows/`(생성: `dadb.svg`, `dadb.ico`, `dadb.rc`), `crates/app/Cargo.toml`, `Cargo.toml`

- [x] **1. 정적 C 런타임**: `[target.x86_64-pc-windows-msvc] rustflags = ["-C", "target-feature=+crt-static"]`. 실행 파일이 부르는 DLL에서 `VCRUNTIME140.dll`과 `api-ms-win-crt-*`가 없어진다
- [x] **2. 아이콘**: SVG 원본에서 16·20·24·32·40·48·64·256px를 담은 `.ico`를 만든다. 밝은·어두운 작업 표시줄에서 알아볼 수 있는지 본다
- [x] **3. 버전 정보**: 리소스 번호 1의 아이콘(GPUI가 창 아이콘으로 읽는다)과 `VERSIONINFO`(제품 이름 `DA-DB`, 버전은 `Cargo.toml`의 값). Windows가 아니면 `build.rs`가 아무 일도 하지 않는다
- [x] **4. 확인과 커밋**: fmt, clippy, 전체 시험, 실행 파일의 리소스 → `Task #113: 1단계 - 실행 파일`

## 2단계: 패키지

**파일**: `packaging/windows/dadb.iss`(생성), `scripts/package.ps1`(생성), `scripts/tests/test_package.ps1`(생성)

- [x] **1. DLL 확인**: 실행 파일이 부르는 DLL이 허용 목록(Windows에 든 것)에 있는지 본다. 없으면 이름을 보이고 멈춘다. 옛 실행 파일(`VCRUNTIME140.dll`)로 막히는지 시험한다
- [x] **2. 설치 파일**: 관리자 권한 없음, 한국어, 시작 메뉴, 바탕 화면 바로 가기(고르기, 기본 끔), 64비트만, 최소 Windows 10 1903
- [x] **3. 압축 파일과 SHA-256 목록**: `target/package/`에 `DA-DB-<버전>-windows-x64-setup.exe`, `DA-DB-<버전>-windows-x64.zip`, `SHA256SUMS`
- [x] **4. 확인과 커밋**: 스크립트 시험 → `Task #113: 2단계 - 설치 파일과 압축 파일`

## 3단계: 확인

- [x] **1. 설치와 제거**: 조용한 설치로 시험 폴더(한글과 빈칸이 든 경로)에 설치 → 실행 → 덮어 설치 → 제거. 설정 폴더와 키체인이 그대로인지 본다
- [x] **2. 성능**: `main`과 견준다. 설치 직후 첫 실행을 잰다
- [x] **3. 문서**: `mydocs/manual/`에 패키지 만들기, `CLAUDE.md` 9절에 명령 한 줄. 단계 보고서 → `Task #113: 3단계 - 설치 확인`

## 마무리

- [x] 최종 보고서 → PR(`closes #113`) → 머지
