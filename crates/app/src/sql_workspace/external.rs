//! 다른 프로그램이 바꾼 파일 알아채기(#81).
//!
//! 파일을 열거나 저장할 때 수정 시각과 크기([`FileStamp`])를 탭에 둔다. 창이 다시 활성화되거나 탭을 고르면
//! 파일 스레드에서 지금 값을 읽어 비교한다. 감시 스레드는 두지 않는다(대기 메모리와 스레드를 늘리지 않게).
//!
//! - 고친 내용이 없는 탭은 다시 읽어 바꾸고 알린다.
//! - 고친 내용이 있는 탭은 알리고 `다시 읽기`를 기다린다(누르면 고친 내용을 버리고 읽는다). 기억한 값은 바꾸지
//!   않는다. 알림을 보지 못하고 저장해도 저장이 이 값과 견주어 먼저 묻는다(#118).
//! - 파일이 없어졌으면 알리고 바뀐 것으로 둔다(닫을 때 묻고, 저장하면 다시 만든다). 기억한 값은 지켜 파일이
//!   돌아오면 다시 비교한다(Windows는 빠진 USB 드라이브나 끊긴 공유도 없는 경로로 알린다).
//!
//! 한 탭은 한 번에 하나만 본다. 막힌 네트워크 경로를 보는 일이 창을 오갈 때마다 파일 스레드에 쌓이면 그 뒤의
//! 열기·저장이 그만큼 더 늦어진다.

use std::io;
use std::path::{Path, PathBuf};

use dadb_core::tr_format;
use gpui_kit::{Context, Window};

use super::{SaveWhen, SqlWorkspace, WORKER_STOPPED, clamp_cursor, open_notice};
use crate::sql_file::{FileStamp, OPEN_LIMIT_BYTES, OpenError, SqlText, file_stamp, read_sql_file};
use crate::sql_tab::{ExternalChange, FileNote, TabBody, TabFile, TabKey, file_name};

/// 파일을 다시 보고 정한 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// 그대로다.
    Same,
    /// 다른 프로그램이 이 값으로 바꿨고 탭에 고친 내용이 없다. 다시 읽는다.
    Reload(FileStamp),
    /// 다른 프로그램이 이 값으로 바꿨는데 탭에 고친 내용이 있다. 알리고 기다린다.
    Notify(FileStamp),
    /// 파일이 없어졌다.
    Missing,
}

/// 마지막으로 읽거나 쓴 때의 값 `known`과 지금 값 `now`, 탭에 고친 내용이 있는지(`modified`)로 할 일을 정한다.
/// 이미 알린 변경(`told`)은 다시 알리지 않는다. 없는 경로(`NotFound`)가 아닌 다른 이유로 보지 못했으면(권한, 시간 초과) 그대로로 본다. 볼 때마다 알림이
/// 되풀이되지 않게 하려는 것이다.
fn verdict(
    known: FileStamp,
    told: ExternalChange,
    now: &io::Result<FileStamp>,
    modified: bool,
) -> Verdict {
    match now {
        Ok(now) if known.unchanged(*now) || told == ExternalChange::Waiting(*now) => Verdict::Same,
        Ok(now) if modified => Verdict::Notify(*now),
        Ok(now) => Verdict::Reload(*now),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Verdict::Missing,
        Err(_) => Verdict::Same,
    }
}

/// 고친 내용이 있는 탭의 파일을 다른 프로그램이 바꿨다는 알림.
pub(super) fn changed_outside(path: &Path) -> String {
    tr_format!(
        "다른 프로그램이 파일을 바꿨습니다({})",
        "Another program changed the file ({})",
        file_name(path)
    )
}

/// 탭 하나의 파일을 본 결과. 파일 스레드에서 만든다.
struct Checked {
    key: TabKey,
    path: PathBuf,
    known: FileStamp,
    now: io::Result<FileStamp>,
    /// 다시 읽을 탭이면 읽은 글.
    read: Option<Result<SqlText, OpenError>>,
}

impl SqlWorkspace {
    /// 파일에 연결된 탭(`only`면 그 탭만)의 파일을 다른 프로그램이 바꿨는지 파일 스레드에서 본다. 에디터가 없는
    /// 탭(처음 고를 때 본다)과 되살린 파일을 다시 읽는 중인 탭은 보지 않는다.
    pub fn check_files(
        &mut self,
        only: Option<TabKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(files) = self.files.clone() else {
            return;
        };
        if !self.is_settled() {
            return;
        }
        let targets: Vec<(TabKey, PathBuf, FileStamp, ExternalChange, bool)> = self
            .tabs
            .iter()
            .filter(|tab| only.is_none_or(|key| key == tab.key))
            .filter(|tab| matches!(tab.body, TabBody::Open { .. }) && tab.rereading.is_none())
            .filter(|tab| !self.checking.contains(&tab.key))
            .filter_map(|tab| {
                let (path, stamp) = (tab.file.path.clone()?, tab.file.stamp?);
                Some((tab.key, path, stamp, tab.external, tab.file.modified))
            })
            .collect();
        if targets.is_empty() {
            return;
        }
        let keys: Vec<TabKey> = targets.iter().map(|(key, ..)| *key).collect();
        self.checking.extend(keys.iter().copied());
        #[cfg(test)]
        {
            self.check_jobs += 1;
        }
        let job = files.run(move || {
            targets
                .into_iter()
                .map(|(key, path, known, told, modified)| {
                    let now = file_stamp(&path);
                    let read = matches!(verdict(known, told, &now, modified), Verdict::Reload(_))
                        .then(|| read_sql_file(&path, OPEN_LIMIT_BYTES));
                    Checked {
                        key,
                        path,
                        known,
                        now,
                        read,
                    }
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            // 작업 스레드가 멈췄으면 결과 없이 본 탭만 푼다.
            let checked = job.await.unwrap_or_default();
            this.update_in(cx, |workspace, window, cx| {
                workspace.files_checked(&keys, checked, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// `keys` 탭의 파일을 다 봤다. 그사이 탭이 다른 파일이 됐거나 저장해 기억한 값이 바뀌었으면 그 탭의 결과는
    /// 버린다.
    fn files_checked(
        &mut self,
        keys: &[TabKey],
        checked: Vec<Checked>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for key in keys {
            self.checking.remove(key);
        }
        let mut changed = false;
        for Checked {
            key,
            path,
            known,
            now,
            read,
        } in checked
        {
            let Some(tab) = self.tab_mut(key) else {
                continue;
            };
            if tab.file.path.as_deref() != Some(path.as_path())
                || tab.file.stamp != Some(known)
                || tab.rereading.is_some()
            {
                continue;
            }
            let name = file_name(&path);
            match (verdict(known, tab.external, &now, tab.file.modified), read) {
                (Verdict::Same, _) => {}
                // 이미 알렸다.
                (Verdict::Missing, _) if tab.external == ExternalChange::Missing => {}
                (Verdict::Missing, _) => {
                    tab.file.modified = true;
                    tab.external = ExternalChange::Missing;
                    tab.file_note = Some(FileNote::problem(tr_format!(
                        "파일이 없어졌습니다({name}). 저장하면 다시 만듭니다",
                        "The file no longer exists ({name}). Saving creates it again"
                    )));
                    changed = true;
                }
                (Verdict::Reload(_), Some(Ok(sql))) => {
                    let reloaded = tr_format!(
                        "다른 프로그램이 바꾼 파일을 다시 읽었습니다({name})",
                        "Reloaded the file that another program changed ({name})"
                    );
                    let warning = open_notice(&path, &sql);
                    if self.apply_reload(key, &path, &sql, window, cx) {
                        let notice = match warning {
                            Some(warning) => format!("{reloaded}. {warning}"),
                            None => reloaded,
                        };
                        if let Some(tab) = self.tab_mut(key) {
                            tab.file_note = Some(FileNote::plain(notice));
                        }
                        changed = true;
                    }
                }
                (Verdict::Reload(seen), Some(Err(err))) => {
                    tab.external = ExternalChange::Waiting(seen);
                    tab.file_note = Some(FileNote::problem(tr_format!(
                        "다른 프로그램이 바꾼 파일을 다시 읽지 못했습니다({name}): {err}",
                        "Could not reload the file that another program changed ({name}): {err}"
                    )));
                }
                // 고친 내용이 생겼다(다시 읽을 때는 없었다). 읽은 글은 버린다.
                (Verdict::Notify(seen) | Verdict::Reload(seen), _) => {
                    tab.external = ExternalChange::Waiting(seen);
                    tab.file_note = Some(FileNote::problem(changed_outside(&path)));
                }
            }
        }
        if changed {
            self.changed(SaveWhen::Later, cx);
        }
        cx.notify();
    }

    /// `key` 탭의 파일을 다시 읽는다(`다시 읽기` 단추). 고친 내용은 버린다. 에디터가 있는 탭이어야 한다.
    pub fn reload(&mut self, key: TabKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.tab(key).and_then(|tab| tab.file.path.clone()) else {
            return;
        };
        let Some(files) = self.files.clone() else {
            return;
        };
        let source = path.clone();
        let job = files.run(move || read_sql_file(&source, OPEN_LIMIT_BYTES));
        cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            this.update_in(cx, |workspace, window, cx| {
                workspace.reloaded(key, &path, read, window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// `다시 읽기`의 읽기가 끝났다. 그사이 탭이 다른 파일이 됐으면 버린다.
    fn reloaded(
        &mut self,
        key: TabKey,
        path: &Path,
        read: Option<Result<SqlText, OpenError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab(key).and_then(|tab| tab.file.path.as_deref()) != Some(path) {
            return;
        }
        let why = match read {
            Some(Ok(sql)) => {
                let warning = open_notice(path, &sql);
                self.apply_reload(key, path, &sql, window, cx);
                if let Some(tab) = self.tab_mut(key) {
                    tab.file_note = warning.map(FileNote::plain);
                }
                self.changed(SaveWhen::Later, cx);
                return;
            }
            Some(Err(err)) => err.to_string(),
            None => WORKER_STOPPED.get().to_owned(),
        };
        let text = tr_format!(
            "다시 읽지 못했습니다({}): {why}",
            "Could not reload the file ({}): {why}",
            file_name(path)
        );
        self.fail(key, text, cx);
    }

    /// `key` 탭을 다시 읽은 파일 `sql`로 바꾼다. 글이 바뀌었으면 `true`다. 글이 같으면(다른 프로그램이 시각만
    /// 바꿈) 기억한 값만 고친다.
    fn apply_reload(
        &mut self,
        key: TabKey,
        path: &Path,
        sql: &SqlText,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(tab) = self.tab_mut(key) else {
            return false;
        };
        let Some(editor) = tab.editor().cloned() else {
            return false;
        };
        tab.file = TabFile {
            path: Some(path.to_owned()),
            format: Some(sql.format),
            table: None,
            modified: false,
            stamp: sql.stamp,
        };
        tab.external = ExternalChange::None;
        if tab.text(cx).as_ref() == sql.text {
            return false;
        }
        // 글을 통째로 바꿨다. 그 전에 시작한 저장이 늦게 끝나도 이 탭의 파일 정보를 덮지 않는다.
        tab.replaced += 1;
        tab.dirty = true;
        editor.update(cx, |editor, cx| {
            let cursor = clamp_cursor(&sql.text, editor.cursor_offset(cx));
            editor.restore(&sql.text, cursor, window, cx);
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::time::{Duration, SystemTime};

    use super::{Verdict, verdict};
    use crate::sql_file::FileStamp;
    use crate::sql_tab::ExternalChange;

    fn stamp(seconds: u64, len: u64) -> FileStamp {
        FileStamp {
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)),
            len,
        }
    }

    #[test]
    fn same_stamp_is_left_alone() {
        assert_eq!(
            verdict(stamp(1, 10), ExternalChange::None, &Ok(stamp(1, 10)), false),
            Verdict::Same
        );
        assert_eq!(
            verdict(stamp(1, 10), ExternalChange::None, &Ok(stamp(1, 10)), true),
            Verdict::Same
        );
    }

    /// 시각이나 크기 어느 하나만 바뀌어도 바뀐 것이다(시각을 주지 않는 파일 시스템이 있다).
    #[test]
    fn changed_stamp_reloads_clean_tab_and_notifies_modified_tab() {
        for now in [stamp(2, 10), stamp(1, 11)] {
            assert_eq!(
                verdict(stamp(1, 10), ExternalChange::None, &Ok(now), false),
                Verdict::Reload(now)
            );
            assert_eq!(
                verdict(stamp(1, 10), ExternalChange::None, &Ok(now), true),
                Verdict::Notify(now)
            );
        }
    }

    /// 알린 변경은 다시 알리지 않지만, 그 뒤에 또 바뀌면 다시 알린다.
    #[test]
    fn told_change_is_reported_once() {
        let told = ExternalChange::Waiting(stamp(2, 10));

        assert_eq!(
            verdict(stamp(1, 10), told, &Ok(stamp(2, 10)), true),
            Verdict::Same
        );
        assert_eq!(
            verdict(stamp(1, 10), told, &Ok(stamp(3, 10)), true),
            Verdict::Notify(stamp(3, 10))
        );
    }

    #[test]
    fn missing_file_is_reported_and_other_errors_are_ignored() {
        let missing = Err(io::Error::from(io::ErrorKind::NotFound));
        assert_eq!(
            verdict(stamp(1, 10), ExternalChange::None, &missing, false),
            Verdict::Missing
        );
        let denied = Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert_eq!(
            verdict(stamp(1, 10), ExternalChange::None, &denied, true),
            Verdict::Same
        );
    }
}
