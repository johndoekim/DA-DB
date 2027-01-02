---
kind: guide
status: active
canonical: mydocs/manual/windows_package.md
last_verified: 2027-01-02
---

# Windows 배포 파일 만들기

Windows 설치 파일과 무설치 압축 파일을 만드는 방법이다. 처음 만든 까닭과 고른 것은 [Task #113 수행계획서](../plans/task_113.md)에 있다.

## 1. 만들기

[Inno Setup 6](https://jrsoftware.org/isdl.php)이 필요하다.

```powershell
pwsh scripts/package.ps1                              # release 빌드부터 한다
pwsh scripts/package.ps1 -Exe <이미 만든 dadb-app.exe> -InnoSetup <ISCC.exe의 경로>
pwsh scripts/tests/test_package.ps1                   # 스크립트의 시험. 빌드하지 않는다
```

`target/package/`에 셋이 생긴다. 스크립트는 바깥에 올리지 않는다.

| 파일 | 내용 |
|---|---|
| `DA-DB-<버전>-windows-x64-setup.exe` | 설치 파일 |
| `DA-DB-<버전>-windows-x64.zip` | 무설치. `DA-DB.exe`, `duckdb.dll`(DuckDB 엔진), `LICENSE.txt`(저장소의 `LICENSE`, MIT), `THIRD-PARTY-NOTICES.txt`(제3자 고지)가 들어 있다 |
| `SHA256SUMS` | 두 파일의 SHA-256. `sha256sum -c`로도 확인할 수 있다 |

오류 기록을 읽을 때 쓸 **심볼 묶음**(`DA-DB-<버전>-windows-x64-symbols.zip`)은 `target/package-symbols/`에 따로 만든다. 배포하지 않는다([9절](#9-받은-오류-기록-읽기)). `-Exe`로 준 실행 파일 옆에 같은 빌드의 `dadb_app.pdb`가 없으면 만들지 않고 알린다.

버전은 `Cargo.toml`의 `version` 하나로 정한다. 실행 파일의 버전 정보에 들어가고, 스크립트가 그것을 읽어 파일 이름과 설치 정보에 쓴다. 번호는 유의적 버전을 따르고, 베타는 `0.1.0-beta.1`부터 끝 숫자를 올린다([#116](../plans/task_116.md)).

빌드할 때 넣는 값은 둘이다.

| 환경 변수 | 넣는 것 | 없으면 |
|---|---|---|
| `DADB_BUILD_COMMIT` | 설정 창의 `정보`와 기록에 보일 커밋. `package.ps1`이 넣는다 | `개발 빌드`로 보인다 |
| `DADB_REPOSITORY` | 배포 위치(`주인/이름`). 새 버전 확인, 내려받는 곳, 문제를 알리는 곳이 모두 여기서 정해진다 | 새 버전을 확인하지 않고 링크도 보이지 않는다 |

`DADB_REPOSITORY`는 `release.yml`이 그 워크플로가 도는 저장소로 넣는다(#243). 이 PC에서 `package.ps1`로 만든 것에는 들어가지 않는다. 배포본과 같게 만들어 보려면 환경 변수를 주고 돌린다: `$env:DADB_REPOSITORY = 'johndoekim/DA-DB'`. 누구나 볼 수 있는 저장소여야 한다.

## 2. 설치 파일이 하는 일

- 사용자마다 `%LOCALAPPDATA%\Programs\DA-DB`에 설치한다. 관리자 권한을 묻지 않는다. 64비트 Windows 10 1903부터 받는다.
- 시작 메뉴에 넣는다. 바탕 화면 바로 가기는 고를 때만 만든다.
- 설치 화면은 한국어와 영어다. Windows 표시 언어로 고르고 묻지 않는다. 한국어가 아니면 영어다(#152). 제거 화면은 설치할 때의 언어를 따른다. `/LANG=english`나 `/LANG=korean`을 주면 그 언어로 뜬다.
- 새 판은 앞 판 위에 설치된다. `packaging/windows/dadb.iss`의 `AppId`로 같은 앱인지 알아보므로 이 값은 바꾸지 않는다.
- **앱이 떠 있으면 멈추고 닫아 달라고 한다.** 대신 닫지 않는다. Windows를 거쳐 닫으면 앱이 묻지 않고 끝나 커밋하지 않은 트랜잭션을 잃는다. 앱이 떠 있는지는 뮤텍스 `DA-DB-running`으로 안다(`main.rs`의 `RUNNING_MUTEX`, 두 이름이 같은지 시험이 본다).
- **제거해도 설정 폴더(`%APPDATA%\DA-DB`)와 자격 증명 관리자의 비밀번호는 남긴다.** 지우면 되돌릴 수 없다.

## 3. 다른 PC에서도 뜨게 하는 것

- C 런타임을 실행 파일에 넣는다(`.cargo/config.toml`의 `+crt-static`). 넣지 않으면 Visual C++ 재배포 패키지가 없는 PC에서 뜨지 않는다. 환경 변수 `RUSTFLAGS`를 주면 이 설정이 무시되므로 배포 빌드에서는 쓰지 않는다.
- DuckDB 엔진(`duckdb.dll`)은 `fetch_duckdb.ps1`이 공식 릴리스에서 받아 SHA-256을 확인한 것을 실행 파일 옆에 넣는다. 처음 만들 때는 인터넷이 필요하다. 이 파일이 없어도 앱은 뜨고, DuckDB에 연결할 때만 알린다(#186).
- `package.ps1`은 실행 파일과 `duckdb.dll`이 부르는 DLL을 읽어 `$SystemDlls`에 없는 이름이 있으면 멈춘다. 의존성을 바꾼 뒤 새 이름이 나오면, Windows에 들어 있는 DLL인지 확인하고 목록에 더한다.

## 4. 아이콘

원본은 `crates/app/resources/windows/`의 `dadb.svg`(32px부터)와 `dadb-small.svg`(16~24px)이다. 고친 뒤 `pwsh scripts/make_icon.ps1`로 `dadb.ico`를 다시 만들어 함께 커밋한다(ImageMagick이 필요하다). 빌드할 때는 `dadb.ico`만 쓴다.

## 5. 제3자 고지

실행 파일에 든 크레이트의 저작권과 라이선스 글이다. `packaging/THIRD-PARTY-NOTICES.txt`에 커밋해 두고 설치 폴더와 압축 파일에 넣는다.

```powershell
pwsh scripts/third_party_notices.ps1          # 의존성을 바꾼 뒤 다시 만들고 함께 커밋한다. 약 13초
pwsh scripts/third_party_notices.ps1 -Check   # 지금 의존성과 맞는지만 본다. CI(deps.yml)와 package.ps1도 돌린다
pwsh scripts/tests/test_notices.ps1           # 스크립트의 시험
```

- 크레이트 안에 든 라이선스 파일을 고치지 않고 모은다. MIT를 고를 수 있으면 MIT의 글만 넣는다.
- **"라이선스 글이 없다"며 멈추면**: 그 프로젝트의 저장소에서 크레이트를 낸 커밋의 라이선스 파일을 가져와 `packaging/licenses/`에 두고 스크립트의 `$MissingTexts`에 적는다. 처음 보는 라이선스면 `$Phrases`에도 그 글에만 있는 구절을 더한다. 받아들일 라이선스인지는 `deny.toml`이 정한다.
- DuckDB 엔진과 그 안에 든 소프트웨어의 글은 `packaging/licenses/duckdb.txt`에 있다. 엔진의 버전을 올리면 그 태그의 `LICENSE`와 `third_party/*/LICENSE`로 다시 만들고, 스크립트의 `$DuckDb`도 고친다.
- 이 앱의 라이선스는 저장소 맨 위의 `LICENSE` 하나다(MIT, #238). 설치 폴더와 압축 파일에는 `LICENSE.txt`로 들어간다.

## 6. 설치 확인

만든 설치 파일로 설치, 실행, 덮어 설치, 제거를 해 보고 하나씩 판정한다. 약 35초 걸린다. 앱과 설치 창이 뜨므로 [자식 세션](child_session.md)에서 돌린다.

```powershell
pwsh scripts/run_in_child.ps1 scripts/check_package.ps1
```

- 한글과 빈칸이 든 임시 폴더에 설치하고, 앱은 빈 임시 설정 폴더로 띄운다. 사용자의 설정 폴더와 저장한 비밀번호는 앞뒤가 같은지만 본다.
- DA-DB가 이미 설치되어 있으면 시작하지 않는다.
- 설치 창과 "앱이 떠 있다"는 안내를 `target/screen/<시각>/`에 찍는다. 문구와 아이콘은 이 그림으로 본다.
- Visual C++ 재배포 패키지가 없는 PC에서 뜨는지는 볼 수 없다. 이 확인은 깨끗한 Windows에서 따로 한다. 마지막으로 2027-01-02에 새로 설치한 Windows 10 가상 머신에서 통과했다([#120 4단계 보고서](../working/task_120_stage4.md)).

## 7. 코드 서명

아직 서명하지 않는다. 서명이 없으면 내려받아 처음 실행할 때 Windows가 경고할 수 있다.

## 8. 릴리스

버전 태그를 올리면 GitHub의 Windows 러너가 같은 스크립트로 패키지를 만들어 **릴리스 초안**에 붙인다(`.github/workflows/release.yml`). 초안은 저장소를 고칠 수 있는 사람에게만 보인다. 공개는 작업지시자가 누른다.

1. `Cargo.toml`의 `version`을 올린 PR을 `main`에 머지한다.
2. 작업지시자의 승인을 받고 그 머지 커밋에 태그를 올린다: `git tag v<버전> <커밋>`, `git push origin v<버전>`. 태그가 `Cargo.toml`의 버전과 다르거나 `main`에 없는 커밋이면 워크플로가 멈춘다.
3. 초안에 붙은 설치 파일을 내려받아 확인한다: `pwsh scripts/run_in_child.ps1 scripts/check_package.ps1 -Setup <내려받은 설치 파일>`
4. 같은 실행 결과의 `symbols`를 내려받아 보관한다: `gh run download <실행 번호> -n symbols`. **90일 뒤에 지워지고 다시 만들 수 없다.** 없으면 그 판의 오류 기록에서 함수 이름을 찾지 못한다.
5. 작업지시자가 초안의 글을 다듬고 공개한다.

- 버전에 `-`가 있으면(`0.1.0-beta.1`) 시험판으로 표시한다.
- 태그 없이 패키지만 만들어 보려면 `gh workflow run release.yml --ref <브랜치>`로 부른다. 결과는 그 실행의 첨부 파일로 이레 동안 남는다.
- 다시 만들려면 초안을 지우고 워크플로를 다시 돌린다. 이미 공개한 태그는 옮기지 않고 버전을 올린다.

## 9. 받은 오류 기록 읽기

사용자가 보낸 `crash-….txt`의 호출 스택에는 주소만 있다. 그 판의 심볼 묶음으로 함수 이름을 찾는다.

```powershell
pwsh scripts/resolve_crash.ps1 -Record <crash-….txt> -Symbols <DA-DB-<버전>-windows-x64-symbols.zip>
```

- 기록에 적힌 버전과 커밋이 묶음과 다르면 멈춘다. 다른 빌드로 찾으면 엉뚱한 이름이 나오기 때문이다.
- `RNvCs…_8dadb_app4main`처럼 풀리지 않은 이름도 나온다. 끝부분에 크레이트와 함수 이름이 들어 있다.
- 내용이 같은 함수를 링커가 하나로 합치므로, 앱과 상관없어 보이는 이름이 한두 줄 섞일 수 있다. 위아래 줄과 함께 본다.
