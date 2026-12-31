# DA-DB

Windows용 데이터베이스 클라이언트입니다. PostgreSQL, MySQL, MariaDB, SQL Server, SQLite, ClickHouse, DuckDB를 지원합니다.

웹뷰 없이 네이티브로 만들어서 0.3초면 켜지고, PostgreSQL에 연결해 둔 상태에서 메모리를 73 MB 씁니다. 10만 행짜리 결과도 끊김 없이 스크롤됩니다. ([측정 조건](mydocs/user/guide.md#성능-측정값))

![DA-DB의 창. 왼쪽에 연결과 테이블 목록, 위에 SQL 에디터, 아래에 조회 결과가 있다](mydocs/images/readme-main.png)

## 설치

[Releases](https://github.com/johndoekim/DA-DB/releases)에서 받으세요. 64비트 Windows 10 1903 이상이나 Windows 11이 필요합니다.

- 설치 파일 `DA-DB-<버전>-windows-x64-setup.exe`: 관리자 권한 없이 내 계정에만 설치됩니다.
- 압축 파일 `DA-DB-<버전>-windows-x64.zip`: 원하는 폴더에 풀고 `DA-DB.exe`를 실행하세요. 함께 들어 있는 `duckdb.dll`은 DuckDB 파일을 열 때 쓰니 같은 폴더에 두세요.

아직 코드 서명이 없어서 처음 실행할 때 Windows의 "PC를 보호했습니다" 창이 뜰 수 있습니다. 받은 파일의 해시가 `SHA256SUMS`에 적힌 값과 같으면 `추가 정보` → `실행`을 누르세요.

```powershell
Get-FileHash .\DA-DB-<버전>-windows-x64-setup.exe
```

새 버전은 앱을 닫고 덮어서 설치하면 됩니다.

## 지원하는 데이터베이스

| 데이터베이스 | 시험한 버전 |
|---|---|
| PostgreSQL | 18 |
| MySQL | 8.4, 9.7 |
| MariaDB | 11.8, 12.3 |
| SQL Server | 2017, 2019, 2022, 2025 |
| ClickHouse | 25.8, 26.12 (HTTP 포트로 연결) |
| SQLite | 엔진이 앱에 들어 있음 |
| DuckDB | 엔진 2.0.1이 함께 설치됨 |

다른 버전에도 연결될 수 있지만 시험해 보지는 않았습니다. 앱 화면은 한국어와 영어를 지원합니다.

## 기능

SQL 에디터에는 탭, 자동완성, SQL 정리, 템플릿이 있습니다. 앱을 껐다 켜도 쓰던 내용이 그대로 남아 있고 실행한 SQL은 기록에서 다시 찾을 수 있습니다.

조회 결과는 한꺼번에 받지 않고 스크롤하는 만큼 이어서 받아 옵니다. 오래 걸리는 쿼리는 언제든 취소할 수 있습니다. 셀은 결과 표에서 바로 편집하고, 엑셀에서 복사한 표도 붙여넣을 수 있습니다. 외래 키로 이어진 행을 따라가 볼 수도 있습니다.

결과는 CSV, JSON, SQL, 엑셀 파일로 내보냅니다. CSV 파일을 테이블로 가져오거나, 조회 결과를 다른 연결의 테이블로 바로 복사할 수도 있습니다. DB 종류는 달라도 됩니다.

`DROP`, `TRUNCATE`와 `WHERE` 없는 `UPDATE`, `DELETE`는 실행하기 전에 한 번 더 묻습니다. 연결마다 읽기 전용이나 수동 커밋을 켤 수 있고, 운영 DB로 표시한 연결은 목록에서 바로 눈에 띕니다.

SSH 터널, SOCKS5 프록시, TLS 클라이언트 인증서를 쓰는 연결도 지원합니다. DBeaver에서 쓰던 연결도 가져올 수 있습니다.

이 밖에 테이블 생성과 수정, ER 다이어그램, 스키마 비교, 세션과 락 조회, 서버 상태 그래프, 백업과 복원 기능이 있습니다. DB마다 되는 기능이 조금씩 다르니 자세한 내용은 [사용법](mydocs/user/guide.md)을 보세요.

## 처음 연결하기

1. 왼쪽 패널의 `+ 새 연결`을 누르고 DB를 고르세요.
2. 호스트, 포트, 사용자, 비밀번호, DB 이름을 입력하세요. SQLite와 DuckDB는 파일만 고르면 됩니다. `연결 테스트`로 미리 확인할 수 있습니다.
3. `저장`한 뒤 목록에서 연결을 더블클릭하세요.
4. 에디터에 SQL을 쓰고 `Ctrl+Enter`를 누르면 커서가 있는 문장이 실행됩니다. `Alt+X`는 탭 전체를 실행합니다.

![새 연결 창. DB, 연결 이름, 호스트, 사용자, 비밀번호와 운영 DB, 읽기 전용, 수동 커밋, TLS를 정한다](mydocs/images/readme-dialog.png)

DBeaver의 연결을 가져오려면 패널에서 `⋯` → `DBeaver에서 가져오기…`를 누르세요. 단축키는 [사용법](mydocs/user/guide.md#단축키)에 있고 설정(`Ctrl+,`)에서 바꿀 수 있습니다.

## 아직 안 되는 것

- Oracle 연결
- SQL Server의 Microsoft Entra ID 로그인 (SQL 로그인과 Windows 계정은 됩니다)
- SOCKS4와 HTTP 프록시, `~/.ssh/config` 읽기
- 함수, 프로시저, 트리거 안에서 일어나는 쓰기와 `MERGE`의 실행 전 확인
- macOS와 Linux 배포본

DB별, 기능별 자세한 목록은 [알려진 한계](mydocs/user/limits.md)에 있습니다.

## 저장하는 것과 보내는 것

비밀번호는 Windows 자격 증명 관리자에 저장합니다. 연결 목록, 실행 기록, 설정은 `%APPDATA%\DA-DB`에 두고 조회 결과는 저장하지 않습니다. 앱을 제거해도 이 폴더와 비밀번호는 남습니다.

사용 통계나 오류 기록은 보내지 않습니다. 연결한 서버 말고 다른 곳에 접속하는 경우는 새 버전을 확인할 때(GitHub)와 Windows가 TLS 인증서의 폐기 여부를 확인할 때(발급 기관)뿐입니다. [항목별 저장 위치와 지우는 방법](mydocs/user/guide.md#앱이-저장하는-것)은 따로 적어 두었습니다.

## 문제 알리기

[GitHub Issues](https://github.com/johndoekim/DA-DB/issues)에 남겨 주세요. 다음 내용을 함께 적어 주시면 원인을 빨리 찾을 수 있습니다.

- 앱 버전: 설정 → `정보` → `복사`
- 데이터베이스의 종류와 버전
- 무엇을 했을 때 어떤 결과를 기대했고 실제로는 어떻게 되었는지
- 앱이 갑자기 꺼졌다면 `%APPDATA%\DA-DB\logs`의 `crash-….txt`와 `dadb.log`

이슈는 누구나 볼 수 있으니 화면을 찍어 올릴 때는 실제 데이터와 서버 주소를 가려 주세요.

## 라이선스

[MIT](LICENSE) 라이선스를 따릅니다. 함께 배포하는 다른 소프트웨어의 라이선스는 [제3자 소프트웨어 고지](packaging/THIRD-PARTY-NOTICES.txt)에 있습니다.

개발 문서는 [mydocs](mydocs/README.md)에 있습니다.
