//! 결과 표 전체의 메모리 상한(22-10, #62). 모든 결과 패널이 받은 묶음의 대략 크기를 한곳에서 센다.
//!
//! 결과 패널은 묶음을 받을 때 그 크기([`dadb_core::ResultChunk::approx_bytes`])를 더하고, 결과를 비우거나 버릴
//! 때 뺀다([`BudgetShare`]). 다음 묶음을 요청하기 전에 한도를 넘었으면 요청하지 않는다. 탭과 연결이 늘어도
//! 앱 전체가 쓰는 결과 메모리를 지킨다. 값의 크기는 어림이다(문자열 길이, 값 자리). 앞 문장 탭(첫 묶음 하나씩, 결과
//! 패널마다 많아야 `EARLIER_TABS`개)은 세지 않는다.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{App, Global};

/// 결과 표 전체가 쓸 수 있는 메모리(대략). 넘으면 다음 묶음을 받지 않는다.
pub const RESULT_BUDGET_BYTES: usize = 1 << 30;

/// 한도에 닿아 다음 묶음을 받지 않았을 때 상태 줄에 붙는 문구.
pub const BUDGET_HELD_TEXT: &str =
    "결과 메모리 한도(1 GiB)에 닿아 더 받지 않는다. 다른 탭을 닫으면 이어 받는다";

/// 결과 표 전체가 받은 묶음의 크기와 한도. 앱에 하나다(GPUI 전역).
#[derive(Debug)]
pub struct ResultBudget {
    used: Cell<usize>,
    limit: Cell<usize>,
}

impl ResultBudget {
    pub fn new(limit: usize) -> Self {
        Self {
            used: Cell::new(0),
            limit: Cell::new(limit),
        }
    }

    /// 앱의 셈. 처음 부르면 [`RESULT_BUDGET_BYTES`] 한도로 만든다.
    pub fn global(cx: &mut App) -> Rc<Self> {
        Rc::clone(&cx.default_global::<GlobalBudget>().0)
    }

    /// 한도에 닿았다. 다음 묶음을 요청하지 않는다.
    pub fn exhausted(&self) -> bool {
        self.used.get() >= self.limit.get()
    }

    /// 지금 센 크기.
    #[cfg(test)]
    pub fn used(&self) -> usize {
        self.used.get()
    }

    /// 한도를 바꾼다. 화면 테스트가 작은 한도로 본다.
    #[cfg(test)]
    pub fn set_limit(&self, limit: usize) {
        self.limit.set(limit);
    }

    fn add(&self, bytes: usize) {
        self.used.set(self.used.get().saturating_add(bytes));
    }

    fn release(&self, bytes: usize) {
        self.used.set(self.used.get().saturating_sub(bytes));
    }
}

/// 앱 전역의 셈.
struct GlobalBudget(Rc<ResultBudget>);

impl Default for GlobalBudget {
    fn default() -> Self {
        Self(Rc::new(ResultBudget::new(RESULT_BUDGET_BYTES)))
    }
}

impl Global for GlobalBudget {}

/// 결과 하나가 셈에 더한 몫. 결과를 비우면 [`Self::clear`], 결과를 버리면(탭을 닫음) 함께 버려 셈에서 뺀다.
#[derive(Debug)]
pub struct BudgetShare {
    budget: Rc<ResultBudget>,
    held: usize,
}

impl BudgetShare {
    pub fn new(budget: Rc<ResultBudget>) -> Self {
        Self { budget, held: 0 }
    }

    /// 받은 묶음의 크기를 더한다.
    pub fn add(&mut self, bytes: usize) {
        self.held = self.held.saturating_add(bytes);
        self.budget.add(bytes);
    }

    /// 결과를 비웠다. 더한 몫을 모두 뺀다.
    pub fn clear(&mut self) {
        self.budget.release(std::mem::take(&mut self.held));
    }

    /// 한도에 닿았다.
    pub fn exhausted(&self) -> bool {
        self.budget.exhausted()
    }
}

impl Drop for BudgetShare {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::{BudgetShare, ResultBudget};

    #[test]
    fn shares_add_up_and_release_on_clear_and_drop() {
        let budget = Rc::new(ResultBudget::new(100));
        let mut first = BudgetShare::new(Rc::clone(&budget));
        let mut second = BudgetShare::new(Rc::clone(&budget));

        first.add(60);
        assert!(!budget.exhausted());
        second.add(40);
        assert!(budget.exhausted());
        assert!(first.exhausted());

        first.clear();
        assert_eq!(budget.used(), 40);
        assert!(!budget.exhausted());

        drop(second);
        assert_eq!(budget.used(), 0);
        // 비운 몫은 다시 빼지 않는다.
        first.clear();
        assert_eq!(budget.used(), 0);
    }
}
