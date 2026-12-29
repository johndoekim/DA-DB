//! `DuckDB`의 토큰에서 `PostgreSQL`과 다른 것.

/// `text`의 첫 글자가 `DuckDB`의 공백이면 그 길이, 아니면 0.
///
/// 엔진은 유니코드의 공백도 공백으로 읽는다. `DROP`과 `TABLE` 사이가 `U+00A0`이어도 테이블을 지우므로, 단어로 붙여 읽으면 위험한
/// 문장을 놓친다. 2.0.1에 `U+0001`부터 `U+FFFF`까지 하나씩 `SELECT`와 `1` 사이에 넣어 보았다(2026-12-29).
pub(super) fn blank(text: &[u8]) -> usize {
    match text {
        [b'\t'..=b'\r' | b' ', ..] => 1,
        // U+00A0
        [0xC2, 0xA0, ..] => 2,
        // U+2000~U+200B, U+202F
        [0xE2, 0x80, 0x80..=0x8B | 0xAF, ..]
        // U+205F, U+2060
        | [0xE2, 0x81, 0x9F | 0xA0, ..]
        // U+3000
        | [0xE3, 0x80, 0x80, ..]
        // U+FEFF
        | [0xEF, 0xBB, 0xBF, ..] => 3,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{TokenKind, identifier_name, lex};
    use crate::sql_check::SqlDialect::DuckDb;

    fn texts(sql: &str) -> Vec<&str> {
        lex(sql, DuckDb)
            .tokens
            .iter()
            .map(|token| &sql[token.span.clone()])
            .collect()
    }

    #[test]
    fn unicode_spaces_separate_words() {
        for space in [
            '\u{b}', '\u{a0}', '\u{2000}', '\u{200b}', '\u{202f}', '\u{205f}', '\u{2060}',
            '\u{3000}', '\u{feff}',
        ] {
            let sql = format!("{space}DROP{space}TABLE{space}주문{space}");
            assert_eq!(texts(&sql), ["DROP", "TABLE", "주문"], "{space:?}");
        }
        // 공백이 아닌 글자는 이름의 글자다.
        assert_eq!(texts("a\u{2028}b\u{85}c"), ["a\u{2028}b\u{85}c"]);
        assert_eq!(texts("'a\u{a0}b'"), ["'a\u{a0}b'"]);
    }

    #[test]
    fn names_take_double_quotes_and_backticks() {
        let sql = r#"`a``b` "c""d" `한 글`"#;
        let lexed = lex(sql, DuckDb);
        let names: Vec<_> = lexed
            .tokens
            .iter()
            .map(|token| {
                assert_eq!(token.kind, TokenKind::QuotedIdent);
                identifier_name(sql, token, DuckDb).into_string()
            })
            .collect();
        assert_eq!(names, ["a`b", "c\"d", "한 글"]);
    }

    #[test]
    fn parameters_are_one_token() {
        assert_eq!(texts("$1 + $이름_2, ?"), ["$1", "+", "$이름_2", ",", "?"]);
        assert_eq!(texts("$$a;b$$ $x$;$x$"), ["$$a;b$$", "$x$;$x$"]);
        assert_eq!(texts("a$b"), ["a$b"]);
    }

    #[test]
    fn block_comments_nest() {
        assert_eq!(texts("SELECT /* a /* b */ c */ 1"), ["SELECT", "1"]);
        assert!(lex("SELECT 1 /* a /* b */", DuckDb).open_comment);
    }
}
