//! 화면 글에 두 언어가 모두 있는지 소스에서 확인한다(#152).
//!
//! 한국어가 든 문자열은 `tr!`, `tr_format!`, `Text::new`의 첫 인자여야 한다. 둘째 인자(영어)에는 한국어가 없고, 끼워 넣는
//! 값의 이름은 두 언어가 같다(한 언어에만 있는 이름은 `_ko`·`_en`으로 끝낸다). 개수는 컴파일러가 본다.
//!
//! 보지 않는 것: 주석, 테스트와 측정용 빌드의 코드, 개발자용 메시지(`expect`, `panic!`, lint의 `reason`), [`NOT_SHOWN`].

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// 화면에 보이지 않아 한국어만 두는 파일. 크래시 기록은 개발자가 읽고 `scripts/resolve_crash.ps1`이 한국어 이름표로 찾는다.
const NOT_SHOWN: [&str; 2] = [
    "app/src/diagnostics/crash.rs",
    "app/src/diagnostics/redact.rs",
];

/// 두 언어에 모두 한국어를 적는 글. 언어를 잘못 골라 화면을 읽지 못하는 사람이 되돌릴 자리를 찾게 한다.
const BILINGUAL: [&str; 2] = ["한국어", "Language (언어)"];

/// 아직 옮기지 않은 파일. 다 옮기면 지운다.
const PENDING: &[&str] = &[
    "app/src/build_info.rs",
    "app/src/cancel_probe.rs",
    "app/src/cell_edit.rs",
    "app/src/completion_items.rs",
    "app/src/confirm_dialog.rs",
    "app/src/conflict_dialog.rs",
    "app/src/connection_dialog.rs",
    "app/src/connection_dialog/connection_test.rs",
    "app/src/connection_dialog/ssh.rs",
    "app/src/connection_panel.rs",
    "app/src/connection_store.rs",
    "app/src/diagnostics/os_version.rs",
    "app/src/driver_choice.rs",
    "app/src/export.rs",
    "app/src/export/format.rs",
    "app/src/export/text.rs",
    "app/src/export/xlsx.rs",
    "app/src/export/zip.rs",
    "app/src/export_dialog.rs",
    "app/src/folder_dialog.rs",
    "app/src/history_recorder.rs",
    "app/src/history_view.rs",
    "app/src/history_writer.rs",
    "app/src/host_key_dialog.rs",
    "app/src/import_dialog.rs",
    "app/src/main_view.rs",
    "app/src/main_view/crash_note.rs",
    "app/src/main_view/update_note.rs",
    "app/src/object_panel.rs",
    "app/src/panel_layout.rs",
    "app/src/panel_rows.rs",
    "app/src/query_state.rs",
    "app/src/result_budget.rs",
    "app/src/result_filter.rs",
    "app/src/result_panel.rs",
    "app/src/result_panel/edit.rs",
    "app/src/run_guard.rs",
    "app/src/session.rs",
    "app/src/sql_editor.rs",
    "app/src/sql_file.rs",
    "app/src/sql_tab.rs",
    "app/src/sql_workspace.rs",
    "app/src/sql_workspace/external.rs",
    "app/src/tunnel.rs",
    "app/src/update.rs",
    "app/src/update/http.rs",
    "app/src/value_panel.rs",
    "config/src/dbeaver.rs",
    "config/src/dbeaver/credentials.rs",
    "config/src/dbeaver/plan.rs",
    "config/src/file.rs",
    "config/src/folder.rs",
    "config/src/history.rs",
    "config/src/keychain.rs",
    "config/src/known_hosts.rs",
    "config/src/path.rs",
    "config/src/profile.rs",
    "config/src/ssh.rs",
    "config/src/workspace.rs",
    "core/src/edit.rs",
    "core/src/edit/sql.rs",
    "core/src/edit/value.rs",
    "core/src/error.rs",
    "core/src/export.rs",
    "core/src/filter.rs",
    "core/src/result.rs",
    "core/src/tunnel.rs",
    "drivers/mysql/src/cancel.rs",
    "drivers/mysql/src/catalog.rs",
    "drivers/mysql/src/columns.rs",
    "drivers/mysql/src/command.rs",
    "drivers/mysql/src/connection.rs",
    "drivers/mysql/src/decode.rs",
    "drivers/mysql/src/handshake.rs",
    "drivers/mysql/src/lib.rs",
    "drivers/mysql/src/packet.rs",
    "drivers/net/src/dial.rs",
    "drivers/net/src/tcp.rs",
    "drivers/net/src/tls.rs",
    "drivers/postgres/src/cancel.rs",
    "drivers/postgres/src/catalog.rs",
    "drivers/postgres/src/connection.rs",
    "drivers/postgres/src/copy_out.rs",
    "drivers/postgres/src/decode.rs",
    "drivers/sqlite/src/error.rs",
    "drivers/sqlite/src/lib.rs",
    "drivers/sqlite/src/worker.rs",
    "drivers/sqlserver/src/cancel.rs",
    "drivers/sqlserver/src/catalog.rs",
    "drivers/sqlserver/src/connection.rs",
    "drivers/sqlserver/src/ddl.rs",
    "drivers/sqlserver/src/decode.rs",
    "drivers/sqlserver/src/error.rs",
    "drivers/sqlserver/src/handshake.rs",
    "drivers/sqlserver/src/lib.rs",
    "drivers/sqlserver/src/login.rs",
    "drivers/sqlserver/src/packet.rs",
    "drivers/sqlserver/src/prelogin.rs",
    "drivers/sqlserver/src/read_only.rs",
    "drivers/sqlserver/src/rows.rs",
    "drivers/sqlserver/src/script.rs",
    "drivers/sqlserver/src/stream.rs",
    "drivers/sqlserver/src/token.rs",
    "drivers/sqlserver/src/types.rs",
    "ssh/src/lib.rs",
    "ssh/src/link.rs",
    "ssh/src/login.rs",
];

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Mark(char),
}

struct Lexed {
    token: Token,
    line: usize,
}

/// 소스를 단어, 문자열, 기호로 나눈다. 주석과 빈칸, 글자 리터럴, 수명은 버린다.
fn lex(source: &str) -> Vec<Lexed> {
    let chars: Vec<char> = source.chars().collect();
    let at = |index: usize| chars.get(index).copied().unwrap_or('\0');
    let mut found = Vec::new();
    let (mut i, mut line) = (0, 1);
    while i < chars.len() {
        let start = (i, line);
        let c = chars[i];
        let mut token = None;
        if c == '/' && at(i + 1) == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && at(i + 1) == '*' {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && at(i + 1) == '/') {
                i += 1;
            }
            i += 2;
        } else if let Some((text, end)) = raw_text(&chars, i) {
            token = Some(Token::Text(text));
            i = end;
        } else if c == '"' {
            let (text, end) = quoted(&chars, i + 1);
            token = Some(Token::Text(text));
            i = end;
        } else if c == '\'' {
            i = after_quote(&chars, i);
        } else if c.is_alphanumeric() || c == '_' {
            while at(i).is_alphanumeric() || at(i) == '_' {
                i += 1;
            }
            token = Some(Token::Word(chars[start.0..i].iter().collect()));
        } else {
            i += 1;
            if !c.is_whitespace() {
                token = Some(Token::Mark(c));
            }
        }
        i = i.min(chars.len());
        line += chars[start.0..i].iter().filter(|c| **c == '\n').count();
        found.extend(token.map(|token| Lexed {
            token,
            line: start.1,
        }));
    }
    found
}

/// `r"…"`, `r#"…"#`(앞에 `b`가 올 수 있다)면 그 글과 끝난 자리.
fn raw_text(chars: &[char], start: usize) -> Option<(String, usize)> {
    let follows_word = start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_');
    let mut i = start + usize::from(chars[start] == 'b');
    if follows_word || chars.get(i) != Some(&'r') {
        return None;
    }
    i += 1;
    let hashes = chars[i..].iter().take_while(|c| **c == '#').count();
    i += hashes;
    if chars.get(i) != Some(&'"') {
        return None;
    }
    let body = i + 1;
    let mut end = body;
    while end < chars.len() {
        let closes = chars[end] == '"'
            && chars[end + 1..].iter().take_while(|c| **c == '#').count() >= hashes;
        if closes {
            return Some((chars[body..end].iter().collect(), end + 1 + hashes));
        }
        end += 1;
    }
    None
}

/// 여는 따옴표 뒤(`start`)부터 닫는 따옴표까지의 글. 이스케이프는 그대로 두고, 줄을 잇는 `\`는 뒤의 빈칸과 함께 버린다.
fn quoted(chars: &[char], start: usize) -> (String, usize) {
    let mut text = String::new();
    let mut i = start;
    while i < chars.len() && chars[i] != '"' {
        if chars[i] == '\\' && chars.get(i + 1) == Some(&'\n') {
            i += 1;
            while chars.get(i).is_some_and(|c| c.is_whitespace()) {
                i += 1;
            }
        } else if chars[i] == '\\' {
            text.extend(&chars[i..(i + 2).min(chars.len())]);
            i += 2;
        } else {
            text.push(chars[i]);
            i += 1;
        }
    }
    (text, i + 1)
}

/// 글자 리터럴이면 그 뒤, 수명이면 `'` 뒤.
fn after_quote(chars: &[char], start: usize) -> usize {
    if chars.get(start + 1) == Some(&'\\') {
        let mut i = start + 3;
        while i < chars.len() && chars[i] != '\'' {
            i += 1;
        }
        i + 1
    } else if chars.get(start + 2) == Some(&'\'') {
        start + 3
    } else {
        start + 1
    }
}

fn is_word(token: Option<&Lexed>, word: &str) -> bool {
    matches!(token, Some(Lexed { token: Token::Word(found), .. }) if found == word)
}

fn is_mark(token: Option<&Lexed>, mark: char) -> bool {
    matches!(token, Some(Lexed { token: Token::Mark(found), .. }) if *found == mark)
}

/// 여는 괄호 `open`과 짝이 맞는 닫는 괄호의 자리.
fn closing(tokens: &[Lexed], open: usize) -> usize {
    let mut depth = 0usize;
    for (index, lexed) in tokens.iter().enumerate().skip(open) {
        match lexed.token {
            Token::Mark('(' | '[' | '{') => depth += 1,
            Token::Mark(')' | ']' | '}') => {
                depth -= 1;
                if depth == 0 {
                    return index;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

/// 테스트나 측정용 빌드에서만 쓰는 코드의 자리들과, 그런 `mod 이름;`의 이름들.
fn hidden_parts(tokens: &[Lexed]) -> (Vec<std::ops::Range<usize>>, Vec<String>) {
    let (mut ranges, mut modules) = (Vec::new(), Vec::new());
    let mut i = 0;
    while i < tokens.len() {
        let is_cfg = is_mark(tokens.get(i), '#')
            && is_mark(tokens.get(i + 1), '[')
            && is_word(tokens.get(i + 2), "cfg");
        if !is_cfg {
            i += 1;
            continue;
        }
        let close = closing(tokens, i + 1);
        let words = &tokens[i + 3..close];
        let hides = words.iter().any(|lexed| {
            matches!(&lexed.token, Token::Word(word) if word == "test")
                || matches!(&lexed.token, Token::Text(text) if text == "frame-probe" || text == "test-support")
        }) && !words.iter().any(|lexed| matches!(&lexed.token, Token::Word(word) if word == "not"));
        if !hides {
            i = close + 1;
            continue;
        }
        let mut item = close + 1;
        while is_mark(tokens.get(item), '#') {
            item = closing(tokens, item + 1) + 1;
        }
        let mut end = item;
        while end < tokens.len() {
            match tokens[end].token {
                Token::Mark(';' | ',') => break,
                Token::Mark('{') => {
                    end = closing(tokens, end);
                    break;
                }
                Token::Mark('(' | '[') => end = closing(tokens, end) + 1,
                _ => end += 1,
            }
        }
        let name = item + usize::from(is_word(tokens.get(item), "pub")) + 1;
        if is_word(tokens.get(name - 1), "mod")
            && is_mark(tokens.get(name + 1), ';')
            && let Some(Token::Word(module)) = tokens.get(name).map(|lexed| &lexed.token)
        {
            modules.push(module.clone());
        }
        ranges.push(i..end + 1);
        i = end + 1;
    }
    (ranges, modules)
}

fn has_korean(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '가'..='힣' | 'ㄱ'..='ㅣ'))
}

/// `{이름}`, `{이름:형식}`의 이름들. 번호와 빈 자리는 뺀다.
fn names(text: &str) -> BTreeSet<String> {
    let text = text.replace("{{", "").replace("}}", "");
    text.split('{')
        .skip(1)
        .filter_map(|rest| rest.split(['}', ':']).next())
        .filter(|name| !name.is_empty() && !name.chars().all(|c| c.is_ascii_digit()))
        .map(ToOwned::to_owned)
        .collect()
}

/// 괄호를 연 것이 무엇인지.
#[derive(Clone, Copy, PartialEq)]
enum Opened {
    Translated,
    Developer,
    Other,
}

fn opened_by(tokens: &[Lexed], open: usize) -> Opened {
    let before = |back: usize| open.checked_sub(back).and_then(|index| tokens.get(index));
    let word = |back| match before(back) {
        Some(Lexed {
            token: Token::Word(word),
            ..
        }) => word.as_str(),
        _ => "",
    };
    if is_mark(before(1), '!') {
        return match word(2) {
            "tr" | "tr_format" => Opened::Translated,
            "panic" | "unreachable" | "assert" | "assert_eq" | "debug_assert"
            | "debug_assert_eq" => Opened::Developer,
            _ => Opened::Other,
        };
    }
    match word(1) {
        "new" if word(4) == "Text" => Opened::Translated,
        "expect" if is_mark(before(2), '.') => Opened::Developer,
        _ => Opened::Other,
    }
}

/// 두 언어 글의 짝에서 틀린 것.
fn check_pair(korean: &str, english: &str) -> Option<String> {
    if has_korean(english) && !BILINGUAL.contains(&english) {
        return Some(format!("영어에 한국어가 있다: {english}"));
    }
    let (ko, en) = (names(korean), names(english));
    ko.difference(&en)
        .find(|name| !name.ends_with("_ko"))
        .or_else(|| en.difference(&ko).find(|name| !name.ends_with("_en")))
        .map(|name| format!("한 언어에만 있는 값 {{{name}}}: {korean} / {english}"))
}

/// 파일 하나에서 찾은 것(줄, 이유)과, 테스트에서만 쓰는 모듈 이름들.
fn check(source: &str) -> (Vec<(usize, String)>, Vec<String>) {
    let tokens = lex(source);
    let (hidden, modules) = hidden_parts(&tokens);
    let mut problems = Vec::new();
    let mut stack = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if let Some(range) = hidden.iter().find(|range| range.contains(&i)) {
            i = range.end;
            continue;
        }
        match &tokens[i].token {
            Token::Mark('(' | '[' | '{') => {
                let opened = opened_by(&tokens, i);
                stack.push(opened);
                if opened == Opened::Translated {
                    let text = |index: usize| match tokens.get(index).map(|lexed| &lexed.token) {
                        Some(Token::Text(text)) => Some(text.as_str()),
                        _ => None,
                    };
                    let line = tokens[i].line;
                    match (text(i + 1), text(i + 3)) {
                        (Some(korean), Some(english)) => {
                            problems.extend(check_pair(korean, english).map(|why| (line, why)));
                            i += 3;
                        }
                        _ => problems.push((line, "두 언어의 글을 나란히 적지 않았다".to_owned())),
                    }
                }
            }
            Token::Mark(')' | ']' | '}') => {
                stack.pop();
            }
            Token::Text(text) if has_korean(text) => {
                let reason = i >= 2
                    && is_mark(tokens.get(i - 1), '=')
                    && is_word(tokens.get(i - 2), "reason");
                if !reason && !stack.contains(&Opened::Developer) {
                    problems.push((tokens[i].line, format!("영어가 없다: {text}")));
                }
            }
            _ => {}
        }
        i += 1;
    }
    (problems, modules)
}

/// 폴더 아래의 `.rs` 파일. 테스트 폴더와 이름이 `tests.rs`로 끝나는 파일은 뺀다.
fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .expect("소스 폴더를 읽는다")
        .map(|entry| entry.expect("소스 폴더의 항목을 읽는다").path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if name == "tests" || name.ends_with("tests.rs") {
            continue;
        }
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

#[test]
fn every_shown_text_has_both_languages() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("크레이트는 crates 폴더에 있다");
    let mut files = Vec::new();
    for dir in ["app", "config", "core", "ssh"] {
        sources(&crates.join(dir).join("src"), &mut files);
    }
    for dir in [
        "mysql",
        "net",
        "postgres",
        "registry",
        "sqlite",
        "sqlserver",
    ] {
        sources(&crates.join("drivers").join(dir).join("src"), &mut files);
    }
    assert!(files.len() > 100, "소스를 찾지 못했다: {}개", files.len());

    let mut hidden = Vec::new();
    let mut checked = Vec::new();
    for path in &files {
        let source = fs::read_to_string(path).expect("소스는 UTF-8 글이다");
        let (problems, modules) = check(&source);
        // 폴더 이름이 모듈 이름과 같은 하위 모듈(`a.rs`의 `mod b;` → `a/b.rs`)과 크레이트 뿌리의 모듈.
        let root = matches!(
            path.file_name().and_then(|name| name.to_str()),
            Some("main.rs" | "lib.rs")
        );
        let dir = if root {
            path.parent().unwrap_or(path).to_owned()
        } else {
            path.with_extension("")
        };
        hidden.extend(modules.iter().map(|module| dir.join(module)));
        checked.push((path, problems));
    }

    let mut report = Vec::new();
    for (path, problems) in checked {
        let name = path
            .strip_prefix(crates)
            .expect("소스는 crates 폴더 아래에 있다")
            .to_string_lossy()
            .replace('\\', "/");
        let skipped = NOT_SHOWN.contains(&name.as_str())
            || hidden
                .iter()
                .any(|module| path.starts_with(module) || path.with_extension("") == *module);
        if skipped {
            continue;
        }
        if PENDING.contains(&name.as_str()) {
            if problems.is_empty() {
                report.push(format!("{name}: 다 옮겼다. PENDING에서 지운다"));
            }
            continue;
        }
        report.extend(
            problems
                .iter()
                .map(|(line, why)| format!("{name}:{line}: {why}")),
        );
    }
    assert!(
        report.is_empty(),
        "{}건\n{}",
        report.len(),
        report.join("\n")
    );
}

/// 찾는 것과 넘기는 것.
#[test]
fn checker_finds_missing_text() {
    let reasons =
        |source: &str| -> Vec<String> { check(source).0.into_iter().map(|(_, why)| why).collect() };
    let clean = r#"
        // "주석"
        const A: Text = Text::new("저장", "Save");
        #[expect(lint, reason = "이유")]
        fn f(n: u64, c: char) -> String {
            let rows_en = 1;
            assert!(c != '"', "개발자용");
            value.expect("불변식");
            tr_format!("{n:>3}행 {}", "{n} {rows_en} {}", tr!("끝", "end"))
        }
        #[cfg(test)]
        mod tests { const B: &str = "시험"; }
        #[cfg(feature = "frame-probe")]
        mod probe;
    "#;
    assert_eq!(reasons(clean), [] as [String; 0]);
    assert_eq!(check(clean).1, ["probe"]);

    for (source, why) in [
        (r#"let a = "저장";"#, "영어가 없다"),
        (r##"let a = r#"저장"#;"##, "영어가 없다"),
        (r#"tr!("저장", "저장하기")"#, "영어에 한국어가 있다"),
        (
            r#"tr_format!("{a}행", "{b} rows")"#,
            "한 언어에만 있는 값 {a}",
        ),
        (
            r#"tr_format!("{a}행", "{a} {b}")"#,
            "한 언어에만 있는 값 {b}",
        ),
        (r#"tr_format!("{}", "{}", "조각")"#, "영어가 없다"),
        ("tr!(KOREAN, ENGLISH)", "두 언어의 글을 나란히 적지 않았다"),
    ] {
        let found = reasons(source);
        assert!(
            found.len() == 1 && found[0].starts_with(why),
            "{source}: {found:?}"
        );
    }
}
