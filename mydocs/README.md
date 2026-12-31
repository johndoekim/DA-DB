---
kind: guide
status: active
canonical: mydocs/README.md
last_verified: 2026-12-31
---

# DA-DB 문서 지도

## 시작 순서

1. 저장소 루트의 `CLAUDE.md`: 매 세션 필요한 규칙과 작업별 진입점
2. 이 문서: 폴더 역할과 문서 목록
3. 작업에 맞는 문서: 아래 문서 목록에서 찾는다. 새 작업을 시작할 때는 [작업 절차](manual/hyper_waterfall.md)를 먼저 읽는다.

## 폴더 역할

```
mydocs/
  README.md         문서 지도와 문서 목록 (이 문서)
  plans/            수행계획서, 구현계획서
  working/          단계 보고서
  report/           최종 보고서
  feedback/         작업지시자의 피드백 문서
  troubleshootings/ 다시 겪을 수 있는 문제의 원인과 해결 기록 (IME, GPUI API 변경 등)
  tech/             기술 조사, 스펙 메모
  manual/           작업 방식 안내서, 문서 템플릿(templates/)
  images/           사용자 README의 화면 그림
  user/             앱을 쓰는 사람이 읽는 문서: 사용법(guide.md), 알려진 한계(limits.md)
```

plans, working, report의 파일 이름 규칙은 [작업 절차 5절](manual/hyper_waterfall.md#5-문서-구조와-이름-규칙)에 있다.

## 메타 규칙

이 문서와 `manual`, `tech`, `troubleshootings` 아래 문서는 맨 위에 front matter(`kind`, `status`, `canonical`, `last_verified`)를 둔다. 필드의 뜻과 허용 값은 [작업 절차의 front matter 규칙](manual/hyper_waterfall.md#front-matter-규칙)을 따른다.

front matter가 있는 문서를 새로 만들면 아래 문서 목록에 한 줄을 추가한다.

## 문서 목록

| 경로 | kind | status | canonical | last_verified |
|---|---|---|---|---|
| [문서 지도](README.md) | guide | active | `mydocs/README.md` | 2026-12-31 |
| [Hyper-Waterfall 작업 절차](manual/hyper_waterfall.md) | canonical | active | `mydocs/manual/hyper_waterfall.md` | 2026-12-31 |
| [GPUI 작업 시 주의](manual/gpui_guide.md) | guide | active | `mydocs/manual/gpui_guide.md` | 2026-12-25 |
| [화면 문구 쓰기](manual/ui_copy.md) | guide | active | `mydocs/manual/ui_copy.md` | 2026-12-31 |
| [한글(IME) 체크리스트](manual/ime_checklist.md) | guide | active | `mydocs/manual/ime_checklist.md` | 2026-12-03 |
| [Rust 코딩 지침](manual/rust_style.md) | guide | active | `mydocs/manual/rust_style.md` | 2026-11-25 |
| [성능 측정](manual/perf_measurement.md) | guide | active | `mydocs/manual/perf_measurement.md` | 2026-12-21 |
| [자식 세션에서 UI 확인 돌리기](manual/child_session.md) | guide | active | `mydocs/manual/child_session.md` | 2026-12-21 |
| [Windows 배포 파일 만들기](manual/windows_package.md) | guide | active | `mydocs/manual/windows_package.md` | 2026-12-31 |
| [기술 스택](tech/tech_stack.md) | decision | active | `mydocs/tech/tech_stack.md` | 2026-12-23 |
| [아키텍처](tech/architecture.md) | canonical | active | `mydocs/tech/architecture.md` | 2026-12-21 |
| [단계별 범위](tech/roadmap.md) | canonical | active | `mydocs/tech/roadmap.md` | 2026-12-31 |
| [Phase 0 판정 (2026-11-22)](tech/phase0_verdict.md) | snapshot | active | `mydocs/tech/phase0_verdict.md` | 2026-11-23 |
| [배경 조사 요약 (2026-11 기준)](tech/background_research.md) | snapshot | active | `mydocs/tech/background_research.md` | 2026-11-23 |
| [DBeaver 대비 기능 차이 (2026-12 기준)](tech/dbeaver_gap.md) | snapshot | active | `mydocs/tech/dbeaver_gap.md` | 2026-12-24 |
| [다음에 지원할 DB (2026-12 기준)](tech/next_databases.md) | snapshot | active | `mydocs/tech/next_databases.md` | 2026-12-30 |
| [GitHub 이슈 템플릿이 인식되지 않음](troubleshootings/github_issue_template_name.md) | investigation | active | `mydocs/troubleshootings/github_issue_template_name.md` | 2026-11-20 |
| [Docker Desktop의 포트 중계가 한 방향이 막히거나 양방향으로 크게 주고받을 때 멈춤](troubleshootings/docker_desktop_relay.md) | investigation | active | `mydocs/troubleshootings/docker_desktop_relay.md` | 2026-12-03 |
| [큰 창에서 매 프레임 새 행이 보이게 스크롤하면 프레임이 가끔 16.7ms를 넘음](troubleshootings/datatable_large_window_scroll.md) | investigation | active | `mydocs/troubleshootings/datatable_large_window_scroll.md` | 2026-12-21 |
