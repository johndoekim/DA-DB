//! 에디터 탭 하나(#61): 글(에디터 또는 아직 열지 않은 글), 연결된 파일, 결과 패널, 쓰는 연결(#62).
//!
//! 탭 목록과 보존은 [`crate::sql_workspace::SqlWorkspace`]가 든다. 여기에는 탭 하나의 상태와 이름을 정하는
//! 순수 함수를 둔다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use dadb_config::{SavedTab, TabId};
use dadb_core::{Text, display_label};
use gpui_kit::{App, Entity, SharedString, Subscription, Task};

use crate::live::LiveKey;
use crate::result_panel::{ResultPanel, Tone};
use crate::sql_editor::SqlEditor;
use crate::sql_file::{FileFormat, FileStamp};

/// 파일에 연결되지 않은 탭 이름의 앞부분. 뒤에 번호가 붙는다(`새 SQL 1`).
pub const UNTITLED: Text = Text::new("새 SQL", "New SQL");
/// 탭 이름에 보일 테이블 이름의 최대 글자 묶음 수. 트리의 이름과 같다. 탭 너비를 넘으면 화면이 말줄임표로 줄인다.
const TABLE_NAME_CHARS: usize = 128;
/// 바뀐 파일 표시.
pub const MODIFIED_MARK: &str = " ●";

/// 화면의 탭 하나를 가리키는 값. 앱이 도는 동안만 쓴다. 내용 파일 번호([`TabId`])는 열기로 새 내용을 넣으면
/// 바뀌지만 이 값은 탭이 닫힐 때까지 같다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabKey(pub u64);

/// 탭의 글이 온 곳: 연결된 파일이나, 트리에서 연 테이블(#154). 둘 다 없으면 `새 SQL` 탭이다.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabFile {
    /// 연결된 SQL 파일. 파일에 저장한 적이 없으면 `None`이다.
    pub path: Option<PathBuf>,
    /// 파일을 다시 쓸 때 지킬 줄바꿈, BOM, 인코딩. 이번 실행에서 아직 읽지도 쓰지도 못했으면 모른다(`None`). 그때는
    /// 쓰기 전에 그 파일에서 얻는다.
    pub format: Option<FileFormat>,
    /// 트리에서 데이터를 연 테이블의 이름(#154). 파일에 저장하면 파일 탭이 되어 없어진다.
    pub table: Option<String>,
    /// 내용이 파일과 다르다. 테이블 탭이면 앱이 넣은 문장과 다르다. 둘 다 아니면 `false`다.
    pub modified: bool,
    /// 마지막으로 읽거나 쓴 때의 파일 수정 시각과 크기(#81). 되살린 탭은 앞 실행이 남긴 값이다(#118). 모르면
    /// `None`이다. 다른 프로그램의 변경을 알려도 바꾸지 않는다. 저장할 때 이 값과 견주어 묻기 때문이다.
    pub stamp: Option<FileStamp>,
}

/// 다른 프로그램이 탭의 파일을 바꾸거나 지웠다고 알린 상태(#81).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExternalChange {
    #[default]
    None,
    /// 고친 내용이 있어 다시 읽지 않았다. 에디터 위 줄에 `다시 읽기` 단추를 보인다. 알릴 때 본 값을 두어 같은
    /// 변경을 되풀이해 알리지 않는다.
    Waiting(FileStamp),
    /// 파일이 없어졌다고 알렸다. 볼 때마다 되풀이하지 않는다. 파일이 돌아오면 다시 비교한다.
    Missing,
}

/// 탭의 글.
pub enum TabBody {
    /// 되살렸지만 아직 고르지 않은 탭. 처음 고를 때 에디터와 결과 패널을 만든다(콜드 스타트와 대기 메모리).
    /// `reread`면 연결된 파일을 아직 다시 읽지 않았다. 처음 고를 때 읽는다(줄바꿈·BOM도 그때 안다).
    Waiting {
        text: String,
        cursor: usize,
        reread: bool,
    },
    /// 에디터와 결과 패널이 있는 탭.
    Open {
        editor: Entity<SqlEditor>,
        results: Entity<ResultPanel>,
        _subscriptions: Vec<Subscription>,
    },
}

/// 에디터 위 줄에 보이는 파일의 알림.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNote {
    pub text: String,
    /// 열거나 저장하지 못했거나 파일이 바뀌어 사용자가 정해야 하면 문제다. 인코딩과 줄바꿈 안내는 보통이다(#147).
    pub tone: Tone,
}

impl FileNote {
    pub fn plain(text: String) -> Self {
        Self {
            text,
            tone: Tone::Plain,
        }
    }

    pub fn problem(text: String) -> Self {
        Self {
            text,
            tone: Tone::Problem,
        }
    }
}

/// 탭 하나.
pub struct SqlTab {
    pub key: TabKey,
    /// 내용 파일 번호(`tab-{id}.sql`). 새 내용을 넣으면 새 번호를 받는다.
    pub id: TabId,
    /// 파일에 연결되지 않은 탭의 이름 번호(`새 SQL {n}`). 파일 탭과 테이블 탭은 `None`이다.
    pub number: Option<u32>,
    pub body: TabBody,
    pub file: TabFile,
    /// 사용자가 글을 바꾼 횟수. 파일을 쓰는 사이에 바뀌었으면 쓴 뒤에도 바뀐 것으로 둔다.
    pub edits: u64,
    /// 글을 통째로 바꾼 횟수(열기). 파일을 쓰는 사이에 바뀌었으면 쓴 결과를 탭에 얹지 않는다.
    pub replaced: u64,
    /// 마지막 열기·저장의 알림. 다음에 열기·저장이 성공하면 지운다.
    pub file_note: Option<FileNote>,
    /// 내용 파일에 아직 쓰지 않은 글이 있다.
    pub dirty: bool,
    /// 처음 고를 때 연결된 파일을 다시 읽는 중이면 그 보존한 글. 끝나면(또는 한도가 지나면) 비운다.
    pub rereading: Option<String>,
    /// 다시 읽기와 그 한도를 기다리는 작업. 들고만 있다(탭을 닫으면 함께 멈춘다).
    pub jobs: Vec<Task<()>>,
    /// 이 탭이 쓰는 연결(#62). 작업 공간 파일에 쓰지 않는다(앱을 다시 열면 연결이 없다).
    pub connection: Option<LiveKey>,
    /// 다른 프로그램의 변경(#81).
    pub external: ExternalChange,
    /// 파일 스레드가 이 탭의 글을 마지막으로 쓴 뒤의 값(#118). 저장을 잇달아 하면 뒤 저장이 파일을 볼 때 앞 저장의
    /// 결과가 아직 `file.stamp`에 없다. 그것을 다른 프로그램의 변경으로 보지 않게 한다.
    pub last_write: Arc<Mutex<Option<FileStamp>>>,
    /// 연결된 행 열기(#158)로 이 탭을 연 탭. 이 탭을 고른 채로 닫으면 그 탭으로 돌아간다. 작업 공간 파일에 쓰지 않는다.
    pub opened_from: Option<TabKey>,
}

impl SqlTab {
    /// 탭 줄에 보일 이름(바뀐 파일은 ●).
    pub fn label(&self) -> String {
        tab_label(&self.file, self.number)
    }

    /// 묻는 창과 알림에 보일 이름(●를 붙이지 않는다).
    pub fn name(&self) -> String {
        tab_name(&self.file, self.number)
    }

    pub fn editor(&self) -> Option<&Entity<SqlEditor>> {
        match &self.body {
            TabBody::Open { editor, .. } => Some(editor),
            TabBody::Waiting { .. } => None,
        }
    }

    pub fn results(&self) -> Option<&Entity<ResultPanel>> {
        match &self.body {
            TabBody::Open { results, .. } => Some(results),
            TabBody::Waiting { .. } => None,
        }
    }

    /// 글 전체. 에디터가 있으면 에디터의 글이다(복사하지 않는 공유 문자열).
    pub fn text(&self, cx: &App) -> SharedString {
        match &self.body {
            TabBody::Open { editor, .. } => editor.read(cx).text(cx),
            TabBody::Waiting { text, .. } => SharedString::from(text.clone()),
        }
    }

    /// 커서의 바이트 위치.
    pub fn cursor(&self, cx: &App) -> usize {
        match &self.body {
            TabBody::Open { editor, .. } => editor.read(cx).cursor_offset(cx),
            TabBody::Waiting { cursor, .. } => *cursor,
        }
    }

    /// 작업 공간 목록에 쓸 모양.
    pub fn saved(&self, cx: &App) -> SavedTab {
        let (file_time, file_len) = self.file.stamp.map(FileStamp::to_saved).unzip();
        SavedTab {
            id: self.id,
            file: self.file.path.clone(),
            modified: self.file.modified,
            cursor: self.cursor(cx),
            number: self.number,
            file_time: file_time.flatten(),
            file_len,
            connection: self.connection.and_then(LiveKey::saved),
            database: self
                .connection
                .and_then(LiveKey::database)
                .map(|database| database.name().to_string()),
            table: self.file.table.clone(),
        }
    }

    /// 글이 `other`와 같은지.
    pub fn text_is(&self, other: &str, cx: &App) -> bool {
        match &self.body {
            TabBody::Open { editor, .. } => editor.read(cx).text(cx) == other,
            TabBody::Waiting { text, .. } => text == other,
        }
    }

    /// 글이 비었는지. 공백만 있으면 빈 글로 본다.
    pub fn text_is_empty(&self, cx: &App) -> bool {
        match &self.body {
            TabBody::Open { editor, .. } => editor.read(cx).text(cx).trim().is_empty(),
            TabBody::Waiting { text, .. } => text.trim().is_empty(),
        }
    }
}

/// 탭 줄의 이름: [`tab_name`]에 바뀐 파일이면 ●를 붙인다.
pub fn tab_label(file: &TabFile, number: Option<u32>) -> String {
    let name = tab_name(file, number);
    if file.path.is_some() && file.modified {
        format!("{name}{MODIFIED_MARK}")
    } else {
        name
    }
}

/// 묻는 창과 알림에 쓰는 이름: 파일 이름, 트리에서 연 테이블 이름, 둘 다 없으면 `새 SQL {n}`. 테이블 이름은 트리처럼
/// 줄을 바꾸거나 보이는 순서를 바꾸는 글자를 그대로 그리지 않는다.
pub fn tab_name(file: &TabFile, number: Option<u32>) -> String {
    match (&file.path, &file.table) {
        (Some(path), _) => file_name(path),
        (None, Some(table)) => display_label(table, TABLE_NAME_CHARS),
        (None, None) => format!("{UNTITLED} {}", number.unwrap_or(1)),
    }
}

/// 새 `새 SQL` 탭의 번호: 다른 탭이 쓰지 않는 가장 작은 수(1부터).
pub fn next_number(used: impl IntoIterator<Item = u32>) -> u32 {
    let mut used: Vec<u32> = used.into_iter().collect();
    used.sort_unstable();
    used.dedup();
    let mut next = 1;
    for number in used {
        if number == next {
            next += 1;
        } else if number > next {
            break;
        }
    }
    next
}

/// 새 내용 파일 번호: 지금까지 본 번호(되살린 탭, 열린 탭, 지울 탭)보다 큰 수. 늘기만 해서, 내용과 목록을
/// 쓰는 사이에 앱이 죽어도 옛 목록이 새 내용을 가리키지 않는다.
pub fn next_tab_id(seen: impl IntoIterator<Item = TabId>) -> TabId {
    TabId(
        seen.into_iter()
            .map(|id| id.0)
            .max()
            .map_or(1, |max| max.saturating_add(1)),
    )
}

/// 경로의 파일 이름. 이름이 없는 경로(드라이브 루트 등)면 경로 전체다.
pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use dadb_config::TabId;

    use super::{TabFile, next_number, next_tab_id, tab_label, tab_name};

    /// `q` 폴더의 `name` 파일. 경로 구분자는 OS를 따른다(CI는 Linux다).
    fn file(name: &str, modified: bool) -> TabFile {
        TabFile {
            path: Some(PathBuf::from("q").join(name)),
            modified,
            ..TabFile::default()
        }
    }

    #[test]
    fn label_shows_file_name_mark_or_number() {
        assert_eq!(tab_label(&file("a.sql", false), None), "a.sql");
        assert_eq!(tab_label(&file("a.sql", true), Some(3)), "a.sql ●");
        assert_eq!(tab_label(&TabFile::default(), Some(2)), "새 SQL 2");
        assert_eq!(tab_label(&TabFile::default(), None), "새 SQL 1");
        assert_eq!(tab_name(&file("a.sql", true), None), "a.sql");
    }

    /// 테이블 탭은 테이블 이름을 보이고, 글을 고쳐도 ●를 붙이지 않는다(저장할 파일이 없다). 파일이 있으면 파일
    /// 이름이다(#154).
    #[test]
    fn label_shows_table_name() {
        let table = |name: &str, path: Option<PathBuf>| TabFile {
            path,
            table: Some(name.to_owned()),
            modified: true,
            ..TabFile::default()
        };

        assert_eq!(tab_label(&table("orders", None), None), "orders");
        assert_eq!(tab_name(&table("a\u{202E}b\nc", None), None), "ab c");
        assert_eq!(
            tab_name(&table("orders", Some("a.sql".into())), None),
            "a.sql"
        );
    }

    #[test]
    fn next_number_fills_the_smallest_gap() {
        assert_eq!(next_number([]), 1);
        assert_eq!(next_number([1, 2, 3]), 4);
        assert_eq!(next_number([2, 3]), 1);
        assert_eq!(next_number([1, 3, 3, 4]), 2);
        assert_eq!(next_number([5, 1, 2]), 3);
    }

    #[test]
    fn next_tab_id_is_larger_than_any_seen() {
        assert_eq!(next_tab_id([]), TabId(1));
        assert_eq!(next_tab_id([TabId(3), TabId(9), TabId(2)]), TabId(10));
        assert_eq!(next_tab_id([TabId(u32::MAX)]), TabId(u32::MAX));
    }
}
