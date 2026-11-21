---
kind: investigation
status: active
canonical: mydocs/troubleshootings/datatable_large_window_scroll.md
last_verified: 2026-11-21
---

# 큰 창에서 아주 빠르게 스크롤하면 프레임이 가끔 16.7ms를 넘음

Task #7(P0-2)에서 10만 행 결과 표의 스크롤 프레임 시간을 재다가 찾았다. 측정 방법은 [성능 측정](../manual/perf_measurement.md) 6절에 있다.

## 증상

창 2560×1440에서 "한 프레임에 한 화면씩"(S1) 맨 끝까지 내리면, 5회 20,020프레임 가운데 35프레임(0.17%)의 작업 시간이 16.7ms를 넘는다. 최악은 31ms로, 화면 갱신을 한 번 놓친다.

| 창 | 시나리오 | 5회 프레임 | 16.7ms 초과 | 99퍼센타일(회별 최대) | 최대 |
|---|---|---|---|---|---|
| 1280×800 | S1 한 프레임에 한 화면 | 38,485 | 0 | 6.58 ms | 14.03 ms |
| 1280×800 | S2 한 프레임에 3행(휠 속도) | - | 0 | - | 10.01 ms |
| 2560×1440 | S1 | 20,020 | **35** | 12.44 ms | 31.02 ms |
| 2560×1440 | S2 | - | 0 | - | 15.72 ms |

- 평소 휠 속도(S2)는 두 창 크기 모두 넘지 않는다.
- S1은 스크롤 막대를 아주 빠르게 끌거나 Page Down을 초당 60번 누르는 것과 같은 극단적인 경우다.

## 환경

- Intel Core i5-1340P, Intel Iris Xe(앱이 그리는 GPU), Windows 11 25H2, 2560×1600 배율 100%, 화면 갱신 59Hz, AC 전원
- gpui-kit 0.10.0(gpui-pre 0.3.12), release 빌드(`frame-probe` 기능)
- 가짜 결과 10만 행 × 20열, 한글 이름·메모·NULL·NaN 포함

## 원인 분석

- 넘는 프레임의 작업 시간은 거의 그대로 GPUI의 그리기(`Window::draw`) 시간이다. 그리기 밖에서 늦는 일은 없다.
- 넘는 프레임은 실행 내내 흩어져 있다(예: 4,004프레임 가운데 175, 539, 600, ..., 3088번째). 처음 몇 프레임에 몰리지 않으므로 준비 단계 문제가 아니다.
- 대부분 prepaint(요소 레이아웃과 글자 모양 만들기)가 13~17ms로 길다. 일부는 layout이나 paint가 8~10ms로 튄다.
- 큰 창에서는 한 화면에 약 25행 × 15열 = 375셀이 보이고, S1에서는 매 프레임 이 셀이 모두 새 셀이다.
- 셀 하나마다 GPUI Kit가 만드는 것
  - 감싸는 요소 2~3개
  - `format!`으로 만든 셀 id 문자열
  - 접근성용 래퍼
  - 새 문자열의 글자 모양 계산

  이 비용은 GPUI Kit 안에 있어 앱에서 줄일 수 없다(`gpui-component` `table/state.rs`의 `render_fixed_cells` 등).

## 시도와 효과

모두 2560×1440, S1 기준이다. 1회씩 잰 값은 회마다 흔들림이 크다(같은 구성에서 3~17).

| 시도 | 결과 | 남김 |
|---|---|---|
| 처음(셀마다 최대 200자, 셀마다 div로 감쌈, 기본 글꼴) | 1회 345프레임 초과, 최대 45.8ms(prepaint 최대 37ms) | - |
| 셀 문자열을 40자로 줄여 봄(시험) | 1회 61프레임, 최대 31.9ms | 가설 확인용, 되돌림 |
| 셀 문자열을 열 너비에 보일 만큼만(200px → 34자), 셀을 감싸던 div 제거 | 1회 17, 11프레임, 최대 23ms | **남김** |
| + mimalloc | 1회 4프레임. 공식 5회는 40프레임(기본 35) | 효과 없음, 넣지 않음 |
| + 표 글꼴을 맑은 고딕으로(한글 대체 글꼴 찾기 비용 제거) | 1회 0프레임, paint 최대 2.7ms(전에는 9~11ms). 공식 5회는 35프레임 | **남김** |
| 공식 측정(위 남긴 것 모두, 5회) | 20,020프레임 중 35, 최대 31ms, 99% 12.4ms | - |

개선으로 99퍼센타일은 25ms에서 12ms로, 초과 프레임은 약 8.6%에서 0.17%로 줄었다. 남은 튐은 앱이 손댈 수 있는 범위(수행계획서 3.6절) 밖의 셀 비용에서 나온다.

## 결정

작업지시자가 정했다(2026-11-21): **기록하고 Task #7을 마무리한다.**
- P0-2 판정은 이렇게 남긴다: 1280×800 통과. 2560×1440은 평소 스크롤(S2) 통과, 극단적으로 빠른 스크롤(S1)에서 0.17% 초과.
- UI 프레임워크는 다시 검토하지 않는다.
- 남은 후보는 후속 일로 남긴다(아래).

## 재현

```powershell
cargo build --release -p dadb-app --features frame-probe --target-dir target/frame-probe
pwsh scripts/measure_scroll.ps1 -Window 2560x1440
```

## 남은 후보 (이번 작업 범위 밖)

- **GPUI Kit의 셀 비용 줄이기**: 셀 id 문자열을 매 프레임 만들지 않기, 접근성 래퍼를 켤 때만 만들기 등. GPUI Kit을 고치거나 업스트림에 제안해야 한다. 포크를 유지할지는 프레임워크 결정이라 작업지시자가 정한다.
- **빠르게 스크롤하는 동안 셀을 간단하게 그리기**: 일정 속도를 넘으면 글자 대신 자리만 그리다가 멈추면 다시 그린다. 새 기능이라 Phase 1 이후에 판단한다.
- **실제 데이터로 다시 재기**: P0-4(#9)에서 PostgreSQL 결과로 같은 스크립트를 돌린다.

## 업스트림 보고 초안 (올릴지는 작업지시자가 정한다)

> **DataTable: per-cell overhead causes occasional >16ms frames when every visible row is new**
>
> gpui-kit 0.10.0, Windows 11, release. A `DataTable` with 100k rows × 20 columns in a 2560×1440 window shows about 375 cells per frame. Calling `scroll_to_row` by one page every frame makes about 0.2% of frames take 17–31 ms. Nearly all of that time is in `Window::draw` prepaint. The delegate's `render_td` returns a plain string per cell, already cut to the column width. Each cell still gets a `format!`-ed element id (`table-cell:{row}:{col}`), accessibility wrappers and 2–3 wrapper divs from `render_fixed_cells`. Could the cell id be built without allocating, and the a11y wrappers be skipped when accessibility is inactive?
