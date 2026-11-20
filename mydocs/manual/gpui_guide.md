---
kind: guide
status: active
canonical: mydocs/manual/gpui_guide.md
last_verified: 2026-11-20
---

# GPUI 작업 시 주의

GPUI나 gpui-component 코드를 작성하거나 고치기 전에 읽는다.

- **의존성 고정**: GPUI와 gpui-component는 아직 개발 중이라 git 의존성으로 쓴다. `Cargo.toml`에서 `rev`로 고정하고, 버전 올리기는 별도 커밋으로 분리해 깨진 곳만 고친다.
- **문서가 부족하다**: API를 추측해서 쓰지 말 것. gpui-component의 `crates/story`(예제 모음)와 Zed 소스를 먼저 확인한다.
- **대용량 표는 `DataTable`을 쓴다**: 2026년 2월에 `Table`이 `DataTable`로 이름이 바뀌고, `Table`은 단순 표 요소가 됐다.
- **tokio 연동**: GPUI는 자체 executor를 쓴다. sqlx처럼 tokio 기반인 크레이트는 별도 tokio 런타임에서 돌리고, 결과를 채널로 GPUI 쪽에 넘긴다. Zed 저장소의 `gpui_tokio` 크레이트를 참고한다.
- 같은 스택을 쓰는 DBDelve의 구현을 참고하는 건 괜찮다. 다만 라이선스를 확인하기 전에는 코드를 복사하지 않는다.

입력 컴포넌트나 에디터를 바꿨다면 [한글(IME) 체크리스트](ime_checklist.md)로 확인한다.
