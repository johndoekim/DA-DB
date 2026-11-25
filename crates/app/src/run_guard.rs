//! 실행 전에 무엇을 할지 정한다: 바로 보낼지, 막을지, 확인을 받을지. 화면과 상관없는 순수 함수다.
//!
//! 판별은 core([`dadb_core::find_risks`] 등)가 하고, 여기서는 연결의 접근 방식과 실행 중인 문장을 함께 보고
//! 할 일과 화면 문구를 정한다.

use dadb_core::{
    AccessMode, Risk, RiskKind, SqlDialect, find_risks, is_read_only_sql, lifts_read_only,
};

/// 확인 창에 보이는 문장 미리 보기의 줄 수.
const PREVIEW_LINES: usize = 3;
/// 미리 보기 한 줄의 글자 수. 확인 창 너비(약 500px)에 들어가는 만큼이다.
const PREVIEW_CHARS: usize = 120;

/// 실행 요청에 할 일.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunCheck {
    /// 확인 없이 보낸다.
    Go,
    /// 읽기 전용 연결에서 읽기 전용을 푸는 문장이라 보내지 않는다.
    Blocked,
    /// 확인을 받은 뒤 보낸다. 실행 중인 쓰기 확인을 먼저, 위험한 SQL 확인을 다음에 띄운다.
    Ask {
        /// 실행 중인 쓰기 문장의 미리 보기. 없으면 묻지 않는다.
        running_write: Option<String>,
        /// 위험한 문장마다 한 줄. 비었으면 묻지 않는다.
        risks: Vec<RiskLine>,
    },
}

/// 위험한 문장 하나의 확인 창 문구.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskLine {
    /// 판정 설명(대상 이름이 있으면 함께).
    pub text: String,
    /// 그 문장의 미리 보기.
    pub preview: String,
}

/// 실행 요청에 할 일을 정한다. `statements`는 실제로 보낼 문장들이고, `running`은 지금 실행 중인(취소
/// 버튼이 보이는) 문장이다. 에디터의 다른 문장은 보지 않는다.
///
/// 읽기 전용 연결은 확인 창을 띄우지 않는다. 쓰기는 DB가 거절하고, 실행 중인 문장도 쓰기일 수 없다.
/// 읽기 전용을 푸는 문장이 하나라도 있으면 보내지 않는다.
pub fn check_run(
    statements: &[&str],
    dialect: SqlDialect,
    access: AccessMode,
    running: Option<&str>,
) -> RunCheck {
    if access == AccessMode::ReadOnly {
        return if statements.iter().any(|sql| lifts_read_only(sql, dialect)) {
            RunCheck::Blocked
        } else {
            RunCheck::Go
        };
    }
    let running_write = running_write(dialect, access, running);
    let risks: Vec<RiskLine> = statements
        .iter()
        .flat_map(|sql| {
            find_risks(sql, dialect)
                .into_iter()
                .map(move |risk| RiskLine {
                    text: risk_text(&risk),
                    preview: statement_preview(&sql[risk.statement.clone()]),
                })
        })
        .collect();
    if running_write.is_none() && risks.is_empty() {
        RunCheck::Go
    } else {
        RunCheck::Ask {
            running_write,
            risks,
        }
    }
}

/// 실행 중인 문장이 쓰기 문장이면 그 미리 보기. 다시 실행하거나 연결을 바꾸면 그 문장이 취소된다.
pub fn running_write(
    dialect: SqlDialect,
    access: AccessMode,
    running: Option<&str>,
) -> Option<String> {
    if access == AccessMode::ReadOnly {
        return None;
    }
    running
        .filter(|sql| !is_read_only_sql(sql, dialect))
        .map(statement_preview)
}

/// 판정 하나의 확인 창 문구. 대상 이름을 알면 `: {대상}`을 붙인다.
pub fn risk_text(risk: &Risk) -> String {
    let text = match risk.kind {
        RiskKind::UpdateWithoutWhere => "WHERE 없는 UPDATE라 모든 행을 바꾼다",
        RiskKind::DeleteWithoutWhere => "WHERE 없는 DELETE라 모든 행을 지운다",
        RiskKind::Drop => "DROP으로 객체를 지운다",
        RiskKind::Truncate => "TRUNCATE로 모든 행을 지운다",
        RiskKind::DropColumn => "열을 지운다. 열의 데이터도 사라진다",
        RiskKind::DoBlock => "DO 블록 안에 UPDATE·DELETE·DROP·TRUNCATE가 있다",
    };
    match &risk.target {
        Some(target) => format!("{text}: {target}"),
        None => text.to_owned(),
    }
}

/// 확인 창에 보일 문장 미리 보기: 앞 3줄, 줄마다 120글자. 넘치면 `…`를 붙이고, 제어 문자는 공백 하나로
/// 바꾼다.
pub fn statement_preview(sql: &str) -> String {
    let mut lines = sql.trim().lines();
    let mut shown: Vec<String> = lines
        .by_ref()
        .take(PREVIEW_LINES)
        .map(|line| {
            let clean: String = line
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect();
            if clean.chars().count() > PREVIEW_CHARS {
                let cut: String = clean.chars().take(PREVIEW_CHARS).collect();
                format!("{cut}…")
            } else {
                clean
            }
        })
        .collect();
    if lines.next().is_some() {
        shown.push("…".to_owned());
    }
    shown.join("\n")
}

#[cfg(test)]
mod tests {
    use dadb_core::{AccessMode, Risk, RiskKind, SqlDialect};

    use super::{RiskLine, RunCheck, check_run, risk_text, statement_preview};

    const PG: SqlDialect = SqlDialect::Postgres;

    #[test]
    fn check_run_follows_the_rules() {
        use AccessMode::{ReadOnly, ReadWrite};

        assert_eq!(check_run(&["SELECT 1"], PG, ReadWrite, None), RunCheck::Go);
        assert_eq!(
            check_run(&["DELETE FROM t"], PG, ReadWrite, None),
            RunCheck::Ask {
                running_write: None,
                risks: vec![RiskLine {
                    text: "WHERE 없는 DELETE라 모든 행을 지운다: t".into(),
                    preview: "DELETE FROM t".into(),
                }],
            }
        );
        assert_eq!(
            check_run(
                &["SELECT 1"],
                PG,
                ReadWrite,
                Some("UPDATE t SET a = 1 WHERE id = 1")
            ),
            RunCheck::Ask {
                running_write: Some("UPDATE t SET a = 1 WHERE id = 1".into()),
                risks: vec![],
            }
        );
        assert_eq!(
            check_run(&["SELECT 1"], PG, ReadWrite, Some("SELECT pg_sleep(9)")),
            RunCheck::Go
        );
        assert_eq!(
            check_run(&["DELETE FROM t"], PG, ReadOnly, None),
            RunCheck::Go
        );
        assert_eq!(
            check_run(&["BEGIN READ WRITE"], PG, ReadOnly, None),
            RunCheck::Blocked
        );
        assert_eq!(
            check_run(&["BEGIN READ WRITE"], PG, ReadWrite, None),
            RunCheck::Go
        );
        // 읽기 전용 연결에서는 쓰기 문장이 실행 중일 수 없다.
        assert_eq!(
            check_run(&["SELECT 1"], PG, ReadOnly, Some("UPDATE t SET a = 1")),
            RunCheck::Go
        );
    }

    #[test]
    fn checks_only_given_statements() {
        use AccessMode::ReadWrite;

        assert_eq!(check_run(&["SELECT 1"], PG, ReadWrite, None), RunCheck::Go);
        assert_eq!(
            check_run(&["SELECT 1", "DELETE FROM t"], PG, ReadWrite, None),
            RunCheck::Ask {
                running_write: None,
                risks: vec![RiskLine {
                    text: "WHERE 없는 DELETE라 모든 행을 지운다: t".into(),
                    preview: "DELETE FROM t".into(),
                }],
            }
        );
    }

    #[test]
    fn read_only_blocks_if_any_statement_lifts() {
        assert_eq!(
            check_run(
                &["SELECT 1", "SET transaction_read_only = off"],
                PG,
                AccessMode::ReadOnly,
                None
            ),
            RunCheck::Blocked
        );
    }

    #[test]
    fn preview_shows_only_the_risky_statement() {
        let RunCheck::Ask { risks, .. } = check_run(
            &["SELECT 1;\nDROP TABLE t;\nSELECT 2"],
            PG,
            AccessMode::ReadWrite,
            None,
        ) else {
            panic!("확인을 받아야 한다");
        };

        assert_eq!(risks.len(), 1);
        assert_eq!(risks[0].preview, "DROP TABLE t");
    }

    #[test]
    fn risk_texts() {
        let risk = |kind, target: Option<&str>| Risk {
            kind,
            statement: 0..0,
            target: target.map(str::to_owned),
        };
        let cases = [
            (
                RiskKind::UpdateWithoutWhere,
                "WHERE 없는 UPDATE라 모든 행을 바꾼다",
            ),
            (
                RiskKind::DeleteWithoutWhere,
                "WHERE 없는 DELETE라 모든 행을 지운다",
            ),
            (RiskKind::Drop, "DROP으로 객체를 지운다"),
            (RiskKind::Truncate, "TRUNCATE로 모든 행을 지운다"),
            (RiskKind::DropColumn, "열을 지운다. 열의 데이터도 사라진다"),
            (
                RiskKind::DoBlock,
                "DO 블록 안에 UPDATE·DELETE·DROP·TRUNCATE가 있다",
            ),
        ];
        for (kind, text) in cases {
            assert_eq!(risk_text(&risk(kind, None)), text);
            assert_eq!(
                risk_text(&risk(kind, Some("public.\"주문\""))),
                format!("{text}: public.\"주문\"")
            );
        }
    }

    #[test]
    fn statement_preview_limits_lines_and_width() {
        assert_eq!(
            statement_preview("a\nb\nc\nd\ne"),
            "a\nb\nc\n…",
            "넷째 줄부터는 …"
        );
        let long = "가".repeat(200);
        assert_eq!(
            statement_preview(&long),
            format!("{}…", "가".repeat(120)),
            "한글은 글자 단위로 자른다"
        );
        assert_eq!(statement_preview("a\tb\u{7}c"), "a b c");
        assert_eq!(statement_preview("  DELETE FROM t  \r\n"), "DELETE FROM t");
    }
}
