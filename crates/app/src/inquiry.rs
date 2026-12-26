//! 트리 연결에 보낸 조회 하나를 기다린다. 답이 오거나 트리 연결을 잃으면 물은 쪽에 알린다.

use dadb_core::{QueryError, Text};
use gpui_kit::{App, Context, Entity, Subscription, WeakEntity, Window};

use crate::catalog_model::{CatalogModel, CatalogStatus, Inspected};
use crate::catalog_session::{LoadId, LoadTarget, Loaded};
use crate::query_state::query_error_text;

/// 답을 기다리는 조회. 들고 있는 동안만 알림이 온다. 더 필요 없으면 [`Self::withdraw`]로 거둔다.
pub struct Inquiry {
    id: LoadId,
    model: WeakEntity<CatalogModel>,
    _watch: [Subscription; 3],
}

/// 조회의 끝.
pub type Answer = Result<Loaded, InquiryError>;

/// 답을 얻지 못한 까닭.
pub enum InquiryError {
    /// 조회가 실패했다.
    Query(QueryError),
    /// 트리 연결을 열지 못했거나 잃었다. 그때 받은 글이다.
    Lost(String),
    /// 연결을 끊거나 지워 트리 연결이 없어졌다.
    Closed,
}

impl InquiryError {
    /// 화면에 보일 글. `failed`는 받은 글로 문장을 만들고, `closed`는 트리 연결이 없을 때의 문장이다.
    pub fn text(&self, failed: impl Fn(&str) -> String, closed: Text) -> String {
        match self {
            Self::Query(error) => failed(&query_error_text(error)),
            Self::Lost(message) => failed(message),
            Self::Closed => closed.get().to_owned(),
        }
    }

    fn of(status: CatalogStatus<'_>) -> Self {
        match status {
            CatalogStatus::Unavailable(message) | CatalogStatus::Lost(message) => {
                Self::Lost(message.to_owned())
            }
            CatalogStatus::Connecting | CatalogStatus::Open => Self::Closed,
        }
    }
}

impl Inquiry {
    /// `target`을 묻는다. 끝나면 `answered`가 이 조회의 번호와 답을 받는다. 답을 받은 뒤에는 기다림을 버려야 한다.
    ///
    /// # Errors
    ///
    /// 트리 연결을 쓸 수 없으면 보내지 않고 까닭을 돌려준다.
    pub fn send<T: 'static>(
        model: &Entity<CatalogModel>,
        target: LoadTarget,
        window: &mut Window,
        cx: &mut Context<T>,
        answered: impl Fn(&mut T, LoadId, Answer, &mut Window, &mut Context<T>) + Clone + 'static,
    ) -> Result<Self, InquiryError> {
        let Some(id) = model.update(cx, |model, cx| model.inspect(target, cx)) else {
            return Err(InquiryError::of(model.read(cx).status()));
        };
        let (arrived, lost, closed) = (answered.clone(), answered.clone(), answered);
        let watch = [
            cx.subscribe_in(
                model,
                window,
                move |view, model, event: &Inspected, window, cx| {
                    if event.0 != id {
                        return;
                    }
                    if let Some(result) = model.update(cx, |model, _| model.take_inspected(id)) {
                        arrived(view, id, result.map_err(InquiryError::Query), window, cx);
                    }
                },
            ),
            cx.observe_in(model, window, move |view, model, window, cx| {
                let status = model.read(cx).status();
                if !matches!(status, CatalogStatus::Connecting | CatalogStatus::Open) {
                    let error = InquiryError::of(status);
                    lost(view, id, Err(error), window, cx);
                }
            }),
            // 연결을 끊거나 지우면 모델이 사라진다. 기다리던 답은 오지 않는다.
            cx.observe_release_in(model, window, move |view, _, window, cx| {
                closed(view, id, Err(InquiryError::Closed), window, cx);
            }),
        ];
        Ok(Self {
            id,
            model: model.downgrade(),
            _watch: watch,
        })
    }

    pub fn id(&self) -> LoadId {
        self.id
    }

    /// 조회를 거둔다. 서버에서 돌고 있으면 취소한다.
    pub fn withdraw(self, cx: &mut App) {
        if let Some(model) = self.model.upgrade() {
            model.update(cx, |model, _| model.withdraw_inspect(self.id));
        }
    }
}
