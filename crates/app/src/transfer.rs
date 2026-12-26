//! 테이블에 행을 넣는 창이 함께 쓰는 것. CSV 가져오기(#169)와 DB 간 복사(#170)는 받는 테이블의 열마다 보내는 칸을 잇고, 넣는
//! 동안 진행을, 끝나면 결과를 같은 모양으로 보인다.
//!
//! 넣는 일은 화면([`crate::main_view`])이 세션에 시키고, 창은 알림만 받는다. 넣는 동안에는 창을 닫을 수 없고 취소만 한다.

mod text;
mod view;

use dadb_core::{ImportTarget, TargetColumn, Text, UndoSupport};
use gpui_kit::{AnyElement, App, Context, Entity, Render, SharedString, Window};

pub use self::text::RowUnit;
use self::text::{LOST_TEXT, end_text};
pub use self::view::{
    OnStart, Tone, open_transfer, percent, place_line, render_columns, render_notes,
    render_problem, render_stage, setup_notes,
};
use crate::catalog_model::CatalogModel;
use crate::catalog_session::{LoadId, LoadTarget};
use crate::inquiry::{Answer, Inquiry};
use crate::session::{ImportError, Imported, RunId, SessionHandle};

/// 트리 연결에 물은 것.
#[derive(Default)]
pub enum Asked<T> {
    /// 묻지 않았다.
    #[default]
    Idle,
    /// 답을 기다린다.
    Loading(Inquiry),
    Failed(SharedString),
    Ready(T),
}

impl<T> Asked<T> {
    /// 트리 연결에 묻는다. 연결을 쓸 수 없으면 그 까닭이다. `closed`는 트리 연결이 없을 때의 글이다.
    pub fn ask<F: 'static>(
        catalog: Option<&Entity<CatalogModel>>,
        target: LoadTarget,
        closed: Text,
        answered: fn(&mut F, LoadId, Answer, &mut Window, &mut Context<F>),
        window: &mut Window,
        cx: &mut Context<F>,
    ) -> Self {
        let Some(model) = catalog else {
            return Self::Failed(closed.get().into());
        };
        match Inquiry::send(model, target, window, cx, answered) {
            Ok(inquiry) => Self::Loading(inquiry),
            Err(error) => Self::Failed(error.text(str::to_owned, closed).into()),
        }
    }

    /// `id`가 지금 기다리는 답의 번호인지. 아니면 거둔 조회의 답이다.
    pub fn waits_for(&self, id: LoadId) -> bool {
        matches!(self, Self::Loading(inquiry) if inquiry.id() == id)
    }

    /// 비운다. 기다리는 중이면 조회를 거둔다.
    pub fn withdraw(&mut self, cx: &mut App) {
        if let Self::Loading(inquiry) = std::mem::take(self) {
            inquiry.withdraw(cx);
        }
    }

    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            Self::Idle | Self::Loading(_) | Self::Failed(_) => None,
        }
    }
}

/// 창의 단계.
pub enum Stage {
    /// 넣을 것을 고른다.
    Setup,
    Running(Running),
    Ended(Ending),
}

/// 넣는 중.
pub struct Running {
    run: RunId,
    /// 일하는 세션. DB 간 복사는 받는 쪽과 보내는 쪽 둘이다.
    sessions: Vec<SessionHandle>,
    /// 넣은 행.
    rows: u64,
    /// 읽은 바이트. 파일이 아니면 0이다.
    read: u64,
    cancel: Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cancel {
    None,
    Sent,
}

/// 끝난 결과.
pub struct Ending {
    text: SharedString,
    result: EndResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EndResult {
    Done,
    Failed,
}

/// 행을 넣는 창의 내용.
pub trait TransferForm: Render + Sized + 'static {
    /// 창의 제목.
    const TITLE: Text;
    /// 시작하는 단추.
    const START: Text;
    /// 오류에서 자리를 세는 단위.
    const UNIT: RowUnit;
    /// 이을 칸을 고르는 자리의 머리글.
    const FIELD_HEADING: Text;
    /// 그 오른쪽 자리들의 머리글.
    const DETAIL_HEADINGS: &'static [Text];

    fn stage(&self) -> &Stage;
    fn stage_mut(&mut self) -> &mut Stage;
    /// 고르는 화면에 보일, 시작하지 못한 까닭.
    fn problem_mut(&mut self) -> &mut Option<SharedString>;
    /// 받는 테이블의 열.
    fn target(&self) -> &Asked<ImportTarget>;
    /// 받는 열마다 이은 칸. 열을 읽기 전에는 비어 있다.
    fn fields(&self) -> &[Option<usize>];
    /// 이을 수 있는 칸의 수.
    fn field_count(&self) -> usize;
    fn field_name(&self, field: usize) -> SharedString;
    /// `column`번째 열에 `field`번째 칸을 잇는다. `None`이면 넣지 않는다.
    fn choose_field(&mut self, column: usize, field: Option<usize>, cx: &mut Context<Self>);
    /// `column`번째 열의 오른쪽 자리들. [`Self::DETAIL_HEADINGS`]와 폭이 같게 나뉜다.
    fn render_details(&self, column: usize, cx: &App) -> Vec<AnyElement>;
    /// 읽은 만큼의 백분율. 모두 얼마인지 모르면 `None`이다.
    fn percent(&self, read: u64) -> Option<f32>;
    /// 지금 시작할 수 있는지.
    fn can_start(&self, cx: &App) -> bool;
    /// 실패한 뒤 고르던 화면으로 돌아간다.
    fn set_up_again(&mut self, window: &mut Window, cx: &mut Context<Self>);

    fn columns(&self) -> &[TargetColumn] {
        self.target()
            .ready()
            .map_or(&[], |target| target.columns.as_slice())
    }

    fn undo_support(&self) -> &UndoSupport {
        self.target()
            .ready()
            .map_or(&UndoSupport::Full, |target| &target.undo)
    }

    fn set_problem(&mut self, problem: impl Into<SharedString>, cx: &mut Context<Self>) {
        *self.problem_mut() = Some(problem.into());
        cx.notify();
    }

    /// 넣기 시작했다. 취소하면 `sessions`에 모두 보낸다.
    fn begin(&mut self, run: RunId, sessions: Vec<SessionHandle>, cx: &mut Context<Self>) {
        *self.problem_mut() = None;
        *self.stage_mut() = Stage::Running(Running {
            run,
            sessions,
            rows: 0,
            read: 0,
            cancel: Cancel::None,
        });
        cx.notify();
    }

    /// 여기까지 넣었다.
    fn progress(&mut self, rows: u64, read: u64, cx: &mut Context<Self>) {
        if let Stage::Running(running) = self.stage_mut() {
            (running.rows, running.read) = (rows, read);
            cx.notify();
        }
    }

    /// 끝났다.
    fn finish(&mut self, result: &Result<Imported, Box<ImportError>>, cx: &mut Context<Self>) {
        let ending = Ending {
            text: end_text(result, self.undo_support(), Self::UNIT).into(),
            result: match result {
                Ok(_) => EndResult::Done,
                Err(_) => EndResult::Failed,
            },
        };
        *self.stage_mut() = Stage::Ended(ending);
        cx.notify();
    }

    /// 넣는 중에 받는 세션이 사라졌다. 답은 오지 않는다.
    fn lose(&mut self, cx: &mut Context<Self>) {
        if self.is_running() {
            *self.stage_mut() = Stage::Ended(Ending {
                text: LOST_TEXT.get().into(),
                result: EndResult::Failed,
            });
            cx.notify();
        }
    }

    /// 넣는 중이면 취소한다. 창은 되돌린 뒤의 답을 기다린다.
    fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Stage::Running(running) = self.stage_mut()
            && running.cancel == Cancel::None
        {
            running.cancel = Cancel::Sent;
            for session in &running.sessions {
                session.cancel(running.run);
            }
            cx.notify();
        }
    }

    fn is_running(&self) -> bool {
        matches!(self.stage(), Stage::Running(_))
    }
}

/// 화면이 진행과 결과를 알릴 창. 어느 창인지는 몰라도 된다.
pub trait ShownTransfer {
    fn progress(&self, rows: u64, read: u64, cx: &mut App);
    fn finish(&self, result: &Result<Imported, Box<ImportError>>, cx: &mut App);
    fn lose(&self, cx: &mut App);
}

impl<F: TransferForm> ShownTransfer for Entity<F> {
    fn progress(&self, rows: u64, read: u64, cx: &mut App) {
        self.update(cx, |form, cx| form.progress(rows, read, cx));
    }

    fn finish(&self, result: &Result<Imported, Box<ImportError>>, cx: &mut App) {
        self.update(cx, |form, cx| form.finish(result, cx));
    }

    fn lose(&self, cx: &mut App) {
        self.update(cx, F::lose);
    }
}
