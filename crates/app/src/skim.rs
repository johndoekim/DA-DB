//! 결과 표를 읽을 수 없을 만큼 빨리 넘기는지 가린다(#30). 스크롤 막대를 끄는 동안이 그렇다.
//!
//! 빨리 넘기는 동안에는 프레임마다 모든 셀의 글자가 새것이라 글자 모양 만들기가 작업의 가장 큰 몫이 된다. 그 글자는
//! 한 프레임 만에 지나가 읽을 수 없으므로, 표는 글자 대신 자리만 그린다.

use std::ops::Range;
use std::time::Duration;

/// 마지막으로 크게 움직인 뒤 이만큼 지나면 멈춘 것으로 본다. 스크롤 막대를 잡은 채 멈추면 글자가 이만큼 뒤에 돌아온다.
pub const SKIM_SETTLE: Duration = Duration::from_millis(100);

/// 표를 어떻게 넘기고 있는지.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkimState {
    /// 읽을 수 있다. 글자를 그린다.
    Reading,
    /// 읽을 수 없을 만큼 빠르다. 자리만 그린다.
    Skimming,
}

/// 지금까지의 움직임.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Pace {
    /// 멈췄거나 천천히 움직인다.
    #[default]
    Slow,
    /// 한 번 뛰었다. 표 끝으로 가기처럼 한 번만 뛰는 동작일 수 있어 아직 글자를 그린다.
    JumpedOnce,
    /// 연달아 뛴다.
    Jumping,
}

/// 보이는 행 범위가 바뀔 때마다 받아 빨리 넘기는지 가린다.
///
/// 시각은 보지 않는다. 부르는 쪽이 마지막 [`Self::observe`] 뒤 [`SKIM_SETTLE`]이 지나면 [`Self::settle`]을 부른다.
#[derive(Debug, Default)]
pub struct SkimDetector {
    /// 지난번 보이던 첫 행.
    first: Option<usize>,
    pace: Pace,
}

impl SkimDetector {
    /// 보이는 행 범위가 `visible`로 바뀌었다.
    ///
    /// 한 화면 이상 움직이면 뛴 것이고, 연달아 두 번 뛰면 빨리 넘기는 것으로 본다. 그 뒤에는 반 화면보다 적게 움직여야
    /// 천천히 움직이는 것으로 본다. 한 화면 안팎으로 끌 때 글자와 자리가 번갈아 보이지 않게 하려는 것이다.
    pub fn observe(&mut self, visible: &Range<usize>) {
        let page = visible.len();
        // 목록은 행 높이를 잴 때 첫 행만 그린다. 움직인 것이 아니다.
        if page <= 1 {
            return;
        }
        let Some(before) = self.first.replace(visible.start) else {
            return;
        };
        let moved = before.abs_diff(visible.start);
        self.pace = match self.pace {
            Pace::Slow if moved >= page => Pace::JumpedOnce,
            Pace::JumpedOnce if moved >= page => Pace::Jumping,
            Pace::Jumping if moved >= page.div_ceil(2) => Pace::Jumping,
            Pace::Slow | Pace::JumpedOnce | Pace::Jumping => Pace::Slow,
        };
    }

    /// 마지막으로 움직인 뒤 [`SKIM_SETTLE`]이 지났다. 자리만 그리고 있었으면 `true`이고, 글자를 다시 그려야 한다.
    pub fn settle(&mut self) -> bool {
        std::mem::take(&mut self.pace) == Pace::Jumping
    }

    /// 표를 어떻게 넘기고 있는지.
    pub fn state(&self) -> SkimState {
        match self.pace {
            Pace::Slow | Pace::JumpedOnce => SkimState::Reading,
            Pace::Jumping => SkimState::Skimming,
        }
    }

    /// 뛴 뒤 아직 멈추지 않았는지. 부르는 쪽이 [`Self::settle`]을 부를 때를 잰다.
    pub fn is_moving(&self) -> bool {
        self.pace != Pace::Slow
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::{SkimDetector, SkimState};

    /// `ranges`를 차례로 본 감지기.
    fn after(ranges: &[Range<usize>]) -> SkimDetector {
        let mut skim = SkimDetector::default();
        for range in ranges {
            skim.observe(range);
        }
        skim
    }

    #[test]
    fn one_big_jump_keeps_reading() {
        let skim = after(&[0..25, 99_975..100_000]);

        assert_eq!(skim.state(), SkimState::Reading);
    }

    #[test]
    fn second_consecutive_jump_starts_skimming() {
        assert_eq!(
            after(&[0..25, 125..150, 250..275]).state(),
            SkimState::Skimming
        );
        // 위로 끌어도 같다. 정확히 한 화면씩 움직여도 앞 글자가 하나도 남지 않으므로 뛴 것이다.
        assert_eq!(
            after(&[500..525, 475..500, 450..475]).state(),
            SkimState::Skimming
        );
    }

    #[test]
    fn jump_after_a_small_move_counts_anew() {
        let skim = after(&[0..25, 125..150, 128..153, 250..275]);

        assert_eq!(skim.state(), SkimState::Reading);
    }

    #[test]
    fn wheel_steps_never_skim() {
        let steps: Vec<_> = (0..40).map(|step| step * 3..step * 3 + 25).collect();

        let skim = after(&steps);

        assert_eq!(skim.state(), SkimState::Reading);
        assert!(!skim.is_moving());
    }

    #[test]
    fn drag_near_one_page_per_frame_does_not_flicker() {
        let mut skim = after(&[0..25, 125..150, 250..275]);

        for first in [270, 295, 315, 340] {
            skim.observe(&(first..first + 25));
            assert_eq!(skim.state(), SkimState::Skimming, "first row {first}");
        }
    }

    #[test]
    fn small_move_returns_to_reading() {
        let mut skim = after(&[0..25, 125..150, 250..275]);

        skim.observe(&(253..278));

        assert_eq!(skim.state(), SkimState::Reading);
        assert!(!skim.settle(), "글자가 이미 보여 다시 그리지 않는다");
    }

    #[test]
    fn single_row_range_is_ignored() {
        let mut skim = after(&[0..25, 125..150]);

        // 목록이 행 높이를 재느라 첫 행만 그리는 때가 있다.
        skim.observe(&(0..1));
        skim.observe(&(0..0));
        assert_eq!(skim.state(), SkimState::Reading);

        skim.observe(&(250..275));
        assert_eq!(skim.state(), SkimState::Skimming);
    }

    #[test]
    fn settle_after_skimming_asks_for_redraw() {
        let mut skim = after(&[0..25, 125..150, 250..275]);

        assert!(skim.settle());
        assert_eq!(skim.state(), SkimState::Reading);
        assert!(!skim.settle());
    }

    #[test]
    fn pauses_between_jumps_keep_reading() {
        let mut skim = after(&[0..25, 125..150]);

        // Page Down을 한 번씩 누르며 읽는다.
        assert!(!skim.settle());
        skim.observe(&(250..275));

        assert_eq!(skim.state(), SkimState::Reading);
        assert!(skim.is_moving());
    }
}
