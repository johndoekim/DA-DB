# Task #74 수행계획서: DBeaver 연결 정보 가져오기

| 항목 | 값 |
|---|---|
| 이슈 | #74 |
| 브랜치 | `task/74-dbeaver-import` |
| 마일스톤 | P2 |
| 작성일 | 2026-12-13 |
| 승인 | 2026-12-12 작업지시자의 이어서 진행 지시("여기부터 시작해서 올라와있는 모든 이슈를 다 처리할떄까지 계속 머지를 해가면서 쭉 진행해줘")로 진행한다. 3절의 안과 7절의 확인 항목은 권고대로 정했다 |

## 1. 목적

DBeaver에서 옮겨 오는 사용자가 연결을 다시 만들지 않게 한다. DBeaver 작업 공간의 연결과 폴더, 저장된 비밀번호를 읽어 DA-DB 연결 목록(#73의 폴더 포함)과 OS 키체인으로 옮긴다. 운영 연결이 운영 표시 없이 들어오지 않게 하고(CLAUDE.md 7절), 옮기지 못하는 설정은 가져오기 전에 보인다.

### DBeaver 파일 형식(확인한 것과 출처)

출처는 DBeaver 문서와 소스(GitHub `dbeaver/dbeaver` `devel`, 2026-12-13 기준 커밋 `939a9d8`), 그리고 이 PC에 설치된 DBeaver 25.3.2의 실제 파일이다. 실제 파일은 키 이름과 정해진 값(provider, 유형 id 등)만 보고 연결 이름·주소·비밀번호는 보지 않았다.

| 무엇 | 내용 | 출처 |
|---|---|---|
| 위치 | Windows `%APPDATA%\DBeaverData\workspace6\<프로젝트>\.dbeaver\`, macOS `~/Library/DBeaverData/…`, Linux `$XDG_DATA_HOME/DBeaverData/…`(없으면 `~/.local/share`). 기본 프로젝트는 `General` | 문서 [Workspace Location](https://dbeaver.com/docs/dbeaver/Workspace-Location/), [Configuration files](https://dbeaver.com/docs/dbeaver/Configuration-files-in-DBeaver/), 실제 폴더 |
| 연결 파일 | `data-sources.json`. 추가 저장소는 `data-sources-<이름>.json`이고 그 비밀번호 파일은 `credentials-config-<이름>.json`이다(접미사 `-<이름>`이 같다) | `DBPDataSourceRegistry.java`(`MODERN_CONFIG_FILE_PREFIX`, `CREDENTIALS_CONFIG_FILE_PREFIX`), `DataSourceFileStorage.java`(`configSuffix`) |
| 맨 위 칸 | `folders`, `connections`, `connection-types`(그 밖에 `virtual-models` 등은 쓰지 않는다) | 문서 [data-sources.json reference](https://dbeaver.com/docs/dbeaver/Data-Sources-Json-Reference/), `DataSourceSerializerModern.java`, 실제 파일 |
| 폴더 | `folders`의 키가 경로(`운영/서울`, `/`로 나눈다), 값은 `description`. 읽을 때는 값의 `parent`가 있으면 `parent/키`를 경로로 본다(옛 꼴). 연결의 `folder`는 그 경로다. `folders`에 없는 경로도 연결이 가리킬 수 있다 | 문서(예 `"folder": "prod/finance"`), `DataSourceSerializerModern.java`(`saveFolder`, `getFolderPath`) |
| 연결 | 키는 연결 id. `provider`, `driver`, `name`, `folder`, `read-only`, `save-password`, `configuration`(`host`, `port`(문자열), `server`, `database`, `url`, `user`, `password`, `configurationType`(`MANUAL`·`URL`), `type`(연결 유형 id), `auth-model`, `properties`, `provider-properties`, `handlers`, `bootstrap`(`autocommit`, `txnIsolation`, `defaultCatalog`, `defaultSchema`, 시작 쿼리 `query`)) | 문서, `RegistryConstants.java`, 실제 파일 |
| SSH | `configuration.handlers.ssh_tunnel`: `type: "TUNNEL"`, `enabled`, `save-password`, `properties`(`host`, `port`(숫자), `authType`(`PASSWORD`·`PUBLIC_KEY`·`AGENT`), `keyPath`, `keyValue`(키 내용), `remoteHost`·`remotePort`, `implementation`, `jumpServer.count` 등). 사용자와 비밀번호는 비밀번호 파일의 `network/ssh_tunnel`에 있다 | `DataSourceParser.java`(`saveNetworkHandlerConfiguration`), `SSHConstants.java`(`AuthType`, `PROP_*`), 실제 파일 |
| 연결 유형 | 기본 유형 `dev`, `test`, `prod`. `prod`만 `auto-commit` 거짓, `confirm-execute` 참이다. "운영" 표시 칸은 없다. 사용자가 만든 유형은 `connection-types`에 `name`, `auto-commit`, `confirm-execute`, `confirm-data-change` 등으로 저장된다 | `DBPConnectionType.java`, 문서 [Connection Types](https://dbeaver.com/docs/dbeaver/Connection-Types-Reference/), 실제 파일 |
| 비밀번호 파일 | `credentials-config.json`: AES/CBC/PKCS5Padding, 키는 고정값 `babb4a9f774ab853c96c2d653dfe544a`, 파일 앞 16바이트가 IV. 풀면 `{"<연결 id>": {"#connection": {"user", "password"}, "network/ssh_tunnel": {"user", "password"}}}` | `DefaultValueEncryptor.java`(`CIPHER_NAME`), `BaseProjectImpl.java`(`LOCAL_KEY_CACHE`), 실제 파일을 이 방식으로 풀어 키 구조만 확인(연결 11개 모두 `#connection`에 `user`, `password`) |
| provider·driver id | PostgreSQL `postgresql`/`postgres-jdbc`(옛 `postgresql`), MySQL `mysql`/`mysql8`·`mysql5`, MariaDB `mysql`/`mariaDB`, SQLite `sqlite`/`sqlite_jdbc`(옛 판은 `generic`/`sqlite_jdbc`), SQL Server `sqlserver`/`microsoft`, Oracle `oracle`/`oracle_thin` | 설치된 DBeaver 25.3.2의 `plugins/org.jkiss.dbeaver.ext.*.jar`의 `plugin.xml`, 문서(옛 SQLite) |

### 지금 코드에서 확인한 것

| 곳 | 지금 | 이 작업에서 |
|---|---|---|
| `config/src/profile.rs` | `build_profile(id, driver, &ProfileInput)`이 대화상자 입력을 검증해 프로필을 만든다(호스트, 포트, SSH, 키 파일 절대 경로 등) | 가져온 값도 `ProfileInput`으로 만들어 같은 검증을 거친다 |
| `config/src/folder.rs` | `ConnectionList`의 `add_folder`, `upsert(profile, folder)` | DBeaver 폴더 경로를 DA-DB 폴더로 찾거나 만든다 |
| `app/src/connection_store.rs` | `upsert_in`은 연결 하나와 키체인 일 하나를 저장한다 | 여러 연결과 폴더, 키체인 일을 한 번에 저장하는 `import`를 더한다 |
| 드라이버 목록 | `dadb-drivers::drivers()`의 `Driver::id()`(`postgres`, `mysql`, `sqlite`). 앱은 드라이버 크레이트를 직접 모른다 | 이 빌드의 드라이버 id 목록으로 가져올 수 있는지 가린다 |
| 의존성 | `aes 0.9.4`, `cbc 0.2.1`이 이미 `russh`를 거쳐 Windows 빌드에 들어 있다 | `dadb-config`가 직접 쓴다. 새로 내려받는 크레이트는 없다 |

## 2. 범위

**포함**

- **찾기**: 기본 위치(OS별 `DBeaverData/workspace6/General/.dbeaver`)를 먼저 본다. 사용자가 고른 폴더는 그 폴더, `.dbeaver`, `General/.dbeaver`, `workspace6/General/.dbeaver` 순으로 `data-sources.json`을 찾는다. 같은 폴더의 `data-sources-*.json`(추가 저장소)도 읽는다.
- **읽기**(`dadb-config`, 순수 함수와 파일 가장자리)
  - 연결: 이름, 폴더 경로, DB(아래 표), 대상(호스트·포트·DB·사용자, 파일 DB 경로), `URL` 방식이면 JDBC URL에서 호스트·포트·DB를 읽는다.
  - 비밀번호 파일을 풀어 DB 비밀번호와 SSH 사용자·비밀번호를 읽는다. 풀지 못하면 비밀번호 없이(연결할 때 묻기) 읽고 알린다.
  - 연결 유형 → 운영 표시와 커밋 방식, `read-only` → 읽기 전용(3.4절).
  - SSH 터널: 비밀번호 방식과 개인 키 방식을 옮긴다.
- **DB 대응 표**(`dadb-config`): DBeaver (provider, driver) → DA-DB 드라이버 id와 기본 포트. PostgreSQL(`postgres-jdbc`, 옛 `postgresql`), MySQL(`mysql8`, `mysql5`), SQLite(`sqlite_jdbc`). 표에 있어도 이 빌드에 그 드라이버가 없으면 가져오지 못한다고 보인다.
- **가져오지 못하는 연결**(고를 수 없고 까닭을 보인다): 표에 없는 DB, 이 빌드에 없는 드라이버, DA-DB가 옮기지 못하는 SSH(에이전트 인증, 키 내용만 있는 키, 점프 서버, 원격 주소 지정), SSH가 아닌 네트워크 처리기(프록시 등, TLS 처리기는 빼고), `build_profile` 검증 실패(호스트 없음 등), 읽지 못한 URL.
- **가져오되 알리는 것**(행 아래 글): 드라이버 속성·공급자 속성, 시작 설정(기본 스키마·카탈로그, 시작 쿼리), TLS 처리기(3.6절), 사용자 정의 연결 유형을 운영으로 판단한 근거, 찾지 못한 연결 유형, 기본이 아닌 인증 방식(`auth-model`), 저장했다는데 비밀번호 파일에 없는 비밀번호, 같은 이름의 연결.
- **가져오기 대화상자**(`dadb-app`)
  - 연결 패널 머리글의 `⋯` 메뉴의 `DBeaver에서 가져오기…`와, 연결이 없을 때의 `DBeaver에서 가져오기` 버튼으로 연다.
  - 읽은 곳(경로)과 `다른 폴더…` 버튼, 목록(고르기 칸, 이름, DB, 폴더 경로, `운영`·`읽기 전용` 표시, 알림·까닭), `모두 고르기`, `취소`·`가져오기 (N)`.
  - 파일 읽기는 UI 스레드가 아닌 `dadb-io` 작업 스레드에서 한다.
  - 가져오면 폴더를 만들고(같은 경로의 DA-DB 폴더는 다시 쓴다), 연결과 비밀번호를 저장하고, 상태 줄에 `DBeaver에서 연결 N개를 가져왔다`를 보인다.
- **확인**: 단위 테스트(암호화한 비밀번호 파일을 테스트가 만들어 씀), 헤드리스 화면 테스트, 실제 DBeaver 파일로 읽기 확인(무시 테스트, 수만 출력), 화면 캡처, 실행 파일 크기와 콜드 스타트.
- **문서**: `architecture.md`에 "DBeaver 가져오기"(형식, 출처, 대응 규칙), `roadmap.md` 메모.

**범위 밖**

- DBeaver로 내보내기, 다른 도구에서 가져오기(이슈 범위 밖).
- SQL Server·Oracle 연결: 드라이버(#76·#78)가 생기면 대응 표에 줄을 더한다. 이번에는 "이 빌드에 드라이버가 없다"로 보인다.
- TLS 세부 설정(인증서 검증 모드, CA 파일)과 드라이버 속성 옮기기: DBeaver의 처리기 속성 이름을 실제 파일로 확인하지 못했다. 알리기만 한다(3.6절).
- 암호화한 DBeaver 프로젝트(프로젝트 비밀번호), EE의 보안 저장소: `data-sources.json`을 읽지 못하면 그 까닭을 보이고, 비밀번호 파일이 없으면 비밀번호 없이 읽는다.
- 옛 XML 형식(`.dbeaver-data-sources.xml`, DBeaver 6.1.3 전).
- DBeaver를 띄워 둔 채 바뀌는 파일 따라가기: 대화상자를 열 때 한 번 읽는다.

## 3. 검토한 방식

### 3.1 DBeaver 파일을 읽는 곳

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | `dadb-config`에 `dbeaver` 모듈 | 설정 파일과 키체인은 `config`를 거친다는 원칙(CLAUDE.md 5절)과 맞다. 순수 함수로 DB·GPUI 없이 테스트한다 | `config`가 조금 커진다 | **채택** |
| B | 새 크레이트 `dadb-import` | 나눠진다 | 크레이트 하나에 모듈 하나다. 저장 형식(`ConnectionList`)과 검증(`build_profile`)을 어차피 `config`에서 가져온다 | |
| C | `app`에서 읽기 | 화면과 가깝다 | 순수 로직이 화면 크레이트에 들어가고 파일 읽기 원칙을 어긴다 | |

### 3.2 DB 대응

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | `config`의 표 (provider, driver) → (DA-DB 드라이버 id, 기본 포트). 앱이 이 빌드의 드라이버 id 목록을 넘겨 가져올 수 있는지 가린다 | DB를 더할 때 `app`을 고치지 않는다(표에 한 줄). core가 DBeaver를 모른다 | 표와 드라이버 id를 맞춰야 한다(테스트로 막는다) | **채택** |
| B | `Driver` trait에 DBeaver id를 묻는 함수 | 드라이버가 스스로 안다 | core와 모든 드라이버가 DBeaver를 안다 | |

DBeaver의 PostgreSQL 계열(TimescaleDB, YugabyteDB 등)과 MariaDB는 표에 넣지 않는다. 같은 프로토콜이어도 이 드라이버로 확인하지 않았다. 표에 없는 것은 "지원하지 않는 DB"로 보인다.

### 3.3 비밀번호

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | `credentials-config.json`을 DBeaver의 고정 키로 풀어 키체인으로 옮긴다 | 다시 치지 않는다(이슈 목표) | 이미 빌드에 든 `aes`, `cbc`를 `config`가 쓴다 | **채택** |
| B | 비밀번호는 옮기지 않고 모두 "연결할 때 묻기" | 암호 해독이 없다 | 이슈 목표("저장된 자격 증명은 OS 키체인으로")를 못 한다 | |

- 푼 내용은 `Zeroizing` 버퍼에 두고 쓴 뒤 지운다. 비밀번호는 `Password`로 옮긴다.
- 비밀번호 파일의 JSON 오류는 고정 문구로 바꾼다. `serde_json`의 오류 글은 값을 담을 수 있다(CLAUDE.md 7절).
- 키체인을 쓰지 못하는 OS(macOS·Linux, #29)에서는 모두 "연결할 때 묻기"로 두고 대화상자 위에 알린다.

### 3.4 연결 유형 → 운영 표시·커밋

DBeaver에는 "운영" 칸이 없다. 기본 유형 `prod`만 이름으로 운영이다.

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | `prod`는 운영, `dev`·`test`는 없음. 사용자 유형은 `confirm-execute`나 `confirm-data-change`가 켜져 있거나, id·이름에 `prod`·`운영`이 있으면 운영. `connection-types`에도 없는 모르는 유형은 운영(안전 쪽). 기본 유형이 아닌 것은 판단 근거를 행에 보인다 | 운영 연결이 표시 없이 들어오지 않는다(7절). 근거가 보인다 | 운영이 아닌 사용자 유형이 운영으로 들어올 수 있다(편집에서 끈다) | **채택** |
| B | `prod`만 운영 | 단순하다 | 사용자 유형의 운영 DB를 놓친다 | |
| C | 유형마다 대화상자에서 묻는다 | 정확하다 | 연결이 많으면 번거롭고 화면이 커진다 | |

- 커밋 방식: 연결의 `bootstrap.autocommit`이 있으면 그 값, 없으면 연결 유형의 `auto-commit`(기본 유형은 `dev`·`test` 자동, `prod` 수동)이다. DA-DB의 수동 커밋(#63)과 같다.
- `read-only: true`는 읽기 전용이다.

### 3.5 이름 겹침과 폴더

| 안 | 내용 | 장점 | 단점 | 결정 |
|---|---|---|---|---|
| A | DA-DB에 같은 이름의 연결이 있으면 처음에 고르지 않은 채로 두고 "같은 이름의 연결이 있다"를 보인다. 골라서 가져오면 `이름 (2)`처럼 번호를 붙인다 | 같은 작업 공간을 두 번 가져와도 겹치지 않는다. 필요하면 가져올 수 있다 | 이름이 바뀐다(알린다) | **채택** |
| B | 겹치면 늘 건너뛴다 | 단순하다 | 이름만 같은 다른 연결을 가져올 수 없다 | |
| C | 겹치면 덮어쓴다 | 다시 가져오기가 갱신이다 | DA-DB에서 고친 설정과 키체인 비밀번호를 말없이 잃는다 | |

- 폴더는 DBeaver 경로를 DA-DB 맨 위부터 그대로 만든다. 같은 경로의 DA-DB 폴더가 있으면 그 폴더를 쓴다. 고른 연결이 든 폴더(와 그 위 폴더)만 만든다. 이름이 빈 경로 조각은 건너뛰고 알린다.
- 새 "DBeaver" 폴더 아래에 모으는 안은 두 번 가져올 때 폴더를 다시 쓰기 어렵고 한 단계가 더 깊어져 택하지 않았다. 가져온 뒤 옮기기(#73)로 모을 수 있다.

### 3.6 SSH와 TLS

- SSH 터널(`ssh_tunnel`, 켜짐): `PASSWORD` → 비밀번호 방식, `PUBLIC_KEY` → 개인 키 파일 방식(`keyPath`, 키 암호는 비밀번호 파일의 `network/ssh_tunnel.password`). 에이전트 인증, 키 파일 대신 키 내용(`keyValue`)을 둔 것, `jumpServer.count`가 1 이상, `remoteHost`·`remotePort`를 따로 지정한 것은 가져오지 못한다. 터널 없이 들이면 다른 길로 연결해 버리기 때문이다.
- SSH가 아닌 처리기: 이름에 `ssl`이 든 처리기가 켜져 있으면 TLS를 `필수`로 두고 "TLS 설정(인증서 검증)은 옮기지 않았다"를 알린다. 검증 모드를 낮추는 쪽으로 말없이 옮기지 않는다. 그 밖의 켜진 처리기(프록시 등)는 가져오지 못한다.
- TLS 처리기가 없으면 DA-DB 새 연결의 기본값(`가능하면`)이다.

### 3.7 여는 곳

| 안 | 내용 | 결정 |
|---|---|---|
| A | 연결 패널 머리글의 `⋯` 메뉴와 빈 목록의 버튼 | **채택**. 연결 패널의 일이고, 처음 옮겨 온 사용자가 빈 목록에서 바로 찾는다. #85(연결 패널 편의)의 일도 이 메뉴에 둘 수 있다 |
| B | 위 도구 줄 | 에디터 파일 일 옆이라 맞지 않는다 |
| C | 설정 화면 | 찾기 어렵다 |

## 4. 위험 요소

- **DBeaver 판마다 다른 형식**: 문서·소스·실제 파일 한 벌(25.3.2)로 확인했다. 모르는 칸은 무시하고, 필요한 칸이 없으면 그 연결만 가져오지 못한다(파일 전체를 버리지 않는다).
- **암호 해독 실패**: 다른 키(프로젝트 비밀번호, EE)를 쓰면 풀리지 않는다. 비밀번호 없이 가져오고 알린다.
- **비밀번호가 새는 길**: 오류 글(`serde_json`), `Debug`, 로그. 비밀번호를 담는 형에 `Debug`를 두지 않고, 비밀번호 파일 오류는 고정 문구로 바꾸고, 테스트로 오류 글에 비밀번호가 없음을 본다.
- **많은 연결의 키체인 쓰기**: 연결 수만큼 키체인을 쓴다. 작업 스레드에서 차례로 하고, 실패는 #72의 남긴 일 규칙을 따른다.
- **실제 파일 확인의 사적 정보**: 실제 작업 공간 확인은 무시 테스트가 수와 분류만 출력한다(이름·주소·비밀번호를 출력하지 않는다).

## 5. 단계 개요

1. `dadb-config` `dbeaver` 모듈: 찾기, 비밀번호 파일 풀기, 읽기, 대응 표, 변환(가져올 연결, 까닭, 알림), 단위 테스트와 실제 파일 확인.
2. `dadb-app`: 저장소의 일괄 가져오기, 가져오기 대화상자, `⋯` 메뉴와 빈 목록 버튼, 헤드리스 화면 테스트.
3. 측정(실행 파일 크기, 콜드 스타트, 대기 메모리), 화면 캡처, 문서, 최종 검토.

## 6. 성능 영향

- 콜드 스타트·대기 메모리: DBeaver 파일은 대화상자를 열 때만 작업 스레드에서 읽는다. 머리글에 메뉴 버튼 하나가 는다. 자식 세션에서 `main`과 번갈아 잰다.
- 실행 파일 크기: `aes`·`cbc`가 이미 빌드에 있어 크게 늘지 않을 것이다. 잰다.
- 스크롤·쿼리 취소: 해당 없음.

## 7. 확인 항목(권고대로 정함)

| 항목 | 정한 것 |
|---|---|
| 읽는 곳 | `dadb-config`의 `dbeaver` 모듈(3.1) |
| DB 대응 | `config`의 표, 이 빌드의 드라이버 id로 가림. PostgreSQL·MySQL·SQLite만(3.2) |
| 비밀번호 | 비밀번호 파일을 풀어 키체인으로(3.3) |
| 운영 표시 | `prod`와 운영으로 보이는 사용자 유형, 모르는 유형은 운영(3.4) |
| 이름 겹침 | 처음엔 고르지 않음, 고르면 번호(3.5) |
| 폴더 | DBeaver 경로 그대로, 같은 경로는 다시 씀(3.5) |
| 옮기지 못하는 SSH·처리기 | 가져오지 못함, TLS는 `필수`와 알림(3.6) |
| 여는 곳 | 패널 머리글 `⋯` 메뉴와 빈 목록 버튼(3.7) |
| 한글 입력 확인 | 대화상자에 글 입력 칸이 없어 해당 없음(폴더 고르기는 OS 대화상자) |
