//! 결과를 다른 연결로 복사(#170)해 달라고 청한다. 화면의 행이 아니라 결과를 낸 문장을 다시 실행해 모든 행을 옮긴다.

use std::sync::Arc;

use dadb_core::SqlDialect;
use gpui_kit::Context;

use super::ResultPanel;
use crate::copy_dialog::{Arranged, QuerySource};

/// 보이는 결과를 다른 연결로 복사해 달라고 했다.
#[derive(Debug, Clone)]
pub struct CopyResultRequested {
    /// 결과를 받은 연결의 방언. 탭의 연결을 바꿨는지 가린다.
    pub dialect: SqlDialect,
    pub query: QuerySource,
}

impl ResultPanel {
    /// 복사할 수 있는 것은 다시 실행해 내보낼 수 있는 결과([`Self::can_rerun`])와 같다.
    pub(super) fn copy_to_requested(&mut self, cx: &mut Context<Self>) {
        if !self.can_rerun() {
            return;
        }
        let (Some(base), Some(sql)) = (&self.result_base, self.run_statements.last()) else {
            return;
        };
        let delegate = self.live.read(cx).delegate();
        let arranged = delegate.sort.is_some()
            || !delegate.filters().is_empty()
            || delegate.hidden_columns() > 0;
        let request = CopyResultRequested {
            dialect: base.dialect,
            query: QuerySource {
                sql: sql.clone(),
                recorded: base.run.recorded.clone(),
                columns: Arc::from(delegate.rows.columns()),
                relation: self
                    .live_source()
                    .and_then(|source| source.relation)
                    .map(|relation| last_part(&relation)),
                arranged: if arranged {
                    Arranged::InApp
                } else {
                    Arranged::AsReceived
                },
            },
        };
        cx.emit(request);
    }
}

/// `스키마.테이블`의 테이블 이름. 따옴표로 감싼 이름은 벗긴다.
fn last_part(relation: &str) -> String {
    let quoted = |open: char, close: char| {
        let inner = relation.strip_suffix(close)?;
        inner.rfind(open).map(|at| &inner[at + open.len_utf8()..])
    };
    quoted('"', '"')
        .or_else(|| quoted('`', '`'))
        .or_else(|| quoted('[', ']'))
        .unwrap_or_else(|| relation.rsplit('.').next().unwrap_or(relation))
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::last_part;

    #[test]
    fn table_name_is_the_last_part() {
        for (relation, name) in [
            ("items", "items"),
            ("public.items", "items"),
            ("app.\"My.Items\"", "My.Items"),
            ("`shop`.`Order Items`", "Order Items"),
            ("[dbo].[Items]", "Items"),
        ] {
            assert_eq!(last_part(relation), name);
        }
    }
}
