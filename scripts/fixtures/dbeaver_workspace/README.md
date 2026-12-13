# DBeaver 작업 공간 예시(#74)

DBeaver 가져오기 대화상자를 화면으로 확인할 때 쓰는 가짜 DBeaver 작업 공간이다.

```
pwsh scripts/run_in_child.ps1 scripts/capture_app.ps1 -Dbeaver scripts/fixtures/dbeaver_workspace -Seed scripts/fixtures/dbeaver_seed -Invoke '⋯|DBeaver에서 가져오기…|wait:1500' -Name import-dialog
```

- `workspace6/General/.dbeaver/data-sources.json`: 연결 7개. 운영 폴더의 `prod` 유형 연결, 확인이 켜진 사용자 유형의 읽기 전용 연결, SSH 키 터널이 있는 MySQL, SQLite 파일, 같은 이름이 `dbeaver_seed`에 있는 연결, 막히는 연결 둘(SSH 에이전트, SQL Server)이다. 호스트는 모두 가짜 이름이다.
- `workspace6/General/.dbeaver/credentials-config.json`: DBeaver 앱과 같은 방식(공개된 고정 키의 AES-128-CBC)으로 암호화한 계정 파일이다. 가짜 사용자 이름만 들었고 비밀번호는 없다. 연결은 모두 `save-password`가 꺼져 있어 가져와도 키체인에 아무것도 쓰지 않는다.
