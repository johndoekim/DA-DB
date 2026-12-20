# Task #30 2단계 보고서: GPUI Kit 셀 비용(업스트림 패치)

| 항목 | 값 |
|---|---|
| 이슈 | #30 |
| 브랜치 | `task/30-table-draw-cost` |
| 마일스톤 | P2 |
| 수행계획서 | [task_30.md](../plans/task_30.md) |
| 구현계획서 | [task_30_impl.md](../plans/task_30_impl.md) |
| 작성일 | 2026-12-20 |
| 승인 | 2026-12-20 작업지시자의 이어서 진행 지시("응 그대로 하고 계속 진행해")로 G3에서 멈추지 않고 진행 |

## 1. 한 일

1단계 G3에서 GPUI Kit은 포크하지 않고 업스트림에 제안하기로 정했다. 그래서 이 단계는 **앱 코드를 바꾸지 않고** 제안할 패치와 설명을 만들었다.

- 고친 것은 열 감싸기 하나다(1단계에서 S0·S1·S2 모두 0.7~0.8 ms). 표의 본문 셀은 고른 열의 배경을 칠하려고 모든 셀을 `h_flex` 하나로 더 감쌌다. 감싸는 요소를 없애고 셀이 배경을 직접 칠하게 했다.
- 패치는 업스트림 최신(`longbridge/gpui-kit` `3b9a649b`, 2026-12-20)에 만들었다. 1.0 앞뒤로 셀 id 할당(#4203)과 행마다 있던 가로 목록(#4204)은 이미 사라졌지만 열 감싸기는 남아 있었다.
- 고른 열이 전처럼 칠해지는지 보는 시험을 하나 더했다. 고정 열과 스크롤하는 열에서, 고른 열의 셀만 행마다 한 번씩 열 너비만큼 칠해지는지 본다.

**PR은 보내지 않았다.** 밖으로 나가는 일이라 작업지시자에게 따로 확인받는다.

## 2. 계획과 달라진 점

- 구현계획서는 "포크 + git rev 고정"을 먼저 적어 두었다. 1단계에서 얻을 수 있는 몫이 포크의 문턱(1.5 ms)에 못 미쳐 업스트림 제안만 한다.
- 셀 리스너(0.3~0.4 ms)와 셀 id(효과 없음)는 하지 않는다.
- 최신 업스트림에서 효과를 다시 재지는 않았다. 효과의 근거는 1단계에서 0.10.0 사본으로 잰 값이다. 우리 앱을 1.0에 올려야 잴 수 있고, 올리는 일은 이 작업의 범위 밖이다.

## 3. 테스트와 확인 결과

```text
$ cargo test -p gpui-component --lib table      (패치한 업스트림)
56 passed; 0 failed
$ cargo clippy -p gpui-component --all-targets
오류 없음(원래 있던 매니페스트 경고 1개)
$ cargo test -p gpui-component --lib a_selected_column_fills_its_body_cells
1 passed      (패치 앞뒤 모두. 칠한 모습이 바뀌지 않았다)
```

1단계에서 잰 효과(자식 세션 2560×1440, 작업 중앙값): S1 −0.7 ms, S0 −0.8 ms, S2 −0.7 ms.

> S2 값은 3단계에서 찾은 측정 결함(휠 시나리오가 여덟 프레임에 한 번만 움직임) 앞에 잰 것이다. 감싸는 요소는 글자와 상관없이 셀마다 하나라서 결론은 같다.

## 4. 업스트림 PR 초안

제목: `table: Drop the per-cell column wrapper`

```markdown
## Description

Every body cell of a `DataTable` is wrapped in an extra `h_flex` (`render_col_wrap`) whose only job is to
paint the column selection background. The wrapper is laid out and prepainted for every visible cell on every
frame, even when no column is selected.

This paints that background on the cell itself and removes the wrapper, so each visible cell is one element
lighter. Nothing changes on screen.

In an app that shows about 25 rows × 15 columns (2560×1440), this took 0.7–0.8 ms off a 9–13 ms frame, both
while scrolling and when redrawing the same rows (release build, Windows, measured on 0.10.0).

This change was written with the help of an AI assistant and reviewed by me.

## Screenshot

No visual change.

## How to Test

- `cargo test -p gpui-component --lib table`. The new test `a_selected_column_fills_its_body_cells` checks that a
  selected column fills each of its body cells once, across the full column width, for fixed and scrolling
  columns. It passes before and after this change.
- In the story app, open the DataTable story, turn on column selection and click a column header.

## Checklist

- [ ] I have read the CONTRIBUTING document and followed the guidelines.
- [ ] Reviewed the changes in this PR and confirmed AI generated code (If any) is accurate.
- [ ] Passed `cargo run` for story tests related to the changes.
- [ ] Tested macOS, Windows and Linux platforms performance (if the change is platform-specific)
```

확인란은 작업지시자가 실제로 확인한 뒤 채운다. 스토리 앱은 아직 띄워 보지 않았다.

## 5. 패치

`crates/component/src/table/state.rs`(들여쓰기만 바뀐 줄은 뺐다. 시험은 길어 빼고 설명만 1절에 적었다).

```diff
     fn render_cell(
         &self,
-        _row_ix: Option<usize>,
+        row_ix: Option<usize>,
@@
             .table_cell_size(self.options.size)
+            .when(
+                row_ix.is_some() && self.is_col_highlighted(col_ix),
+                |this| this.bg(cx.theme().tokens.table_active),
+            )
@@
-    fn render_col_wrap(
-        &self,
-        _row_ix: Option<usize>,
-        col_ix: usize,
-        _: &mut Window,
-        cx: &mut Context<Self>,
-    ) -> Div {
-        let el = h_flex().h_full().flex_shrink_0();
-        let selectable = self.col_selectable
-            && self
-                .col_groups
-                .get(col_ix)
-                .map(|col_group| col_group.column.selectable)
-                .unwrap_or(false);
-
-        // `selected_col()` is `None` outside column mode, so a selected cell
-        // never leaves its column highlighted.
-        if selectable && self.selected_col() == Some(col_ix) {
-            el.bg(cx.theme().tokens.table_active)
-        } else {
-            el
-        }
+    /// Whether the body cells of column `col_ix` show the column selection style.
+    ///
+    /// `selected_col()` is `None` outside column mode, so a selected cell
+    /// never leaves its column highlighted.
+    fn is_col_highlighted(&self, col_ix: usize) -> bool {
+        self.col_selectable && self.selected_col() == Some(col_ix) && self.is_col_selectable(col_ix)
     }
@@ (고정 열과 스크롤하는 열의 셀을 그리는 두 곳)
-        self.render_col_wrap(Some(row_ix), col_ix, window, cx)
-            .child(
         self.a11y_cell(
@@
-                }),
-            )
+        })
```

## 6. 피드백과 반영

1단계 G3에서 "GPUI Kit은 포크하지 않고 업스트림 PR 제안만"을 승인받았다.

## 7. 다음 단계에 미치는 영향

- 이 단계는 앱의 속도를 바꾸지 않는다. 목표는 3단계의 자리만 그리기로 본다.
- GPUI Kit 1.0으로 올리면 이 패치와 상관없이 셀 비용이 줄 수 있다(#4203, #4204). 올리는 일은 새 이슈로 제안한다.
