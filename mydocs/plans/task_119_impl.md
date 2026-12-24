# Task #119 구현계획서: 공개 문서와 라이선스

| 항목 | 값 |
|---|---|
| 이슈 | #119 |
| 수행계획서 | [task_119.md](task_119.md) |
| 작성일 | 2026-12-25 |
| 승인 | 작업지시자의 Phase 3 연속 진행 지시(2026-12-22, 2026-12-24)로 진행 |

## 1. 파일

| 파일 | 하는 일 |
|---|---|
| `scripts/third_party_notices.ps1` | 의존성에서 `packaging/THIRD-PARTY-NOTICES.txt`를 만든다. `-Check`는 커밋한 파일과 견주어 다르면 1로 끝난다 |
| `packaging/licenses/` | 크레이트에 빠진 라이선스 글. 그 프로젝트의 저장소에서 가져온 원문 |
| `packaging/LICENSE.txt` | 이용 조건(임시) |
| `scripts/package.ps1`, `packaging/windows/dadb.iss`, `scripts/check_package.ps1` | 두 글을 압축 파일과 설치 폴더에 넣고, 설치되는지 본다 |
| `.github/workflows/deps.yml` | 의존성이 바뀌면 `-Check`를 돌린다 |
| `README.md`, `mydocs/images/` | 사용자 문서와 화면 |

## 2. 1단계: 제3자 고지

- [x] `scripts/tests/test_notices.ps1`: 파일 고르기(하나를 고를 수 있으면 MIT만, 함께 지켜야 하면 모두), 저작권·알림 글을 빼지 않기, 표기가 요구하는 글이 빠지면 알기, 글을 고치지 않기
- [x] 라이선스 글이 표기와 맞는지 크레이트 전체를 대조한다. 빠졌으면 이름을 알리고 멈춘다
- [x] 결과가 PC와 OS에 따라 달라지지 않는다: 글자 값의 차례로 늘어놓고, Linux에서 `-Check`가 통과하는지 본다
- [x] `package.ps1`로 만든 압축 파일과 설치 파일에 두 글이 들어 있다(`check_package.ps1`)
- [x] `windows_package.md`에 다시 만드는 때와 방법

## 3. 2단계: README와 이용 조건

- [x] 저장 위치, 한도, 단추 이름, 한계를 코드와 `architecture.md`에서 확인해 쓴다
- [x] 화면: 테스트 컨테이너의 예제 데이터로 찍는다. 서버 주소와 사용자 이름은 테스트용이다
- [x] 성능 수치는 쓰지 않는다. #120에서 잰 뒤 넣는다
- [x] README의 링크가 모두 있는 파일을 가리킨다

## 4. 확인

실행 파일의 코드는 바뀌지 않으므로 Rust 시험과 성능 측정은 다시 하지 않는다. `test_notices.ps1`, `test_package.ps1`, `check_package.ps1`, actionlint를 돌린다.
