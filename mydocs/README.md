---
kind: guide
status: active
canonical: mydocs/README.md
last_verified: 2026-11-20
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
```

plans, working, report의 파일 이름 규칙은 [작업 절차 5절](manual/hyper_waterfall.md#5-문서-구조와-이름-규칙)에 있다.

## 메타 규칙

이 문서와 `manual`, `tech`, `troubleshootings` 아래 문서는 맨 위에 front matter(`kind`, `status`, `canonical`, `last_verified`)를 둔다. 필드의 뜻과 허용 값은 [작업 절차의 front matter 규칙](manual/hyper_waterfall.md#front-matter-규칙)을 따른다.

front matter가 있는 문서를 새로 만들면 아래 문서 목록에 한 줄을 추가한다.

## 문서 목록

| 경로 | kind | status | canonical | last_verified |
|---|---|---|---|---|
| [문서 지도](README.md) | guide | active | `mydocs/README.md` | 2026-11-20 |
| [Hyper-Waterfall 작업 절차](manual/hyper_waterfall.md) | canonical | active | `mydocs/manual/hyper_waterfall.md` | 2026-11-20 |
