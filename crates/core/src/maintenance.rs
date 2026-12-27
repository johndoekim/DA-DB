//! 테이블 유지보수 작업(#177). 드라이버가 그 서버에서 되는 작업과 문장을 정하고, app은 받은 대로 메뉴와 창을 그린다.

use std::sync::Arc;

use crate::catalog::RelationKind;
use crate::lang::Text;

/// 유지보수할 관계.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationTarget {
    /// 스키마 이름.
    pub schema: Arc<str>,
    /// 관계 이름.
    pub name: Arc<str>,
    /// 관계의 종류.
    pub kind: RelationKind,
}

/// 유지보수할 객체.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MaintenanceTarget {
    /// 스키마. `SQLite`에서는 DB 파일 하나다.
    Schema(Arc<str>),
    /// 테이블이나 뷰.
    Relation(RelationTarget),
    /// 관계에 딸린 인덱스.
    Index {
        /// 인덱스가 있는 관계.
        relation: RelationTarget,
        /// 인덱스 이름.
        name: Arc<str>,
    },
    /// 관계에 딸린 트리거.
    Trigger {
        /// 트리거가 있는 관계.
        relation: RelationTarget,
        /// 트리거 이름.
        name: Arc<str>,
    },
}

/// 작업에서 켜고 끌 수 있는 것.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaintenanceOption {
    /// 문장에 들어가는 낱말(`FULL`). 한 작업 안에서 겹치지 않는다.
    pub word: &'static str,
    /// 화면의 이름. 낱말은 app이 뒤에 붙인다.
    pub label: Text,
    /// 켰을 때 알릴 것.
    pub note: Option<Text>,
}

/// 작업이 테이블의 행에 하는 일.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceEffect {
    /// 행은 그대로다.
    KeepsRows,
    /// 행을 지운다.
    DeletesRows,
}

/// 문장을 만드는 함수. 켠 선택의 낱말([`MaintenanceOption::word`])을 받는다. 할 수 없는 대상이면 `None`이다.
pub type MaintenanceSql = fn(&MaintenanceTarget, &[&'static str]) -> Option<String>;

/// 유지보수 작업 하나.
#[derive(Debug, Clone, Copy)]
pub struct MaintenanceTool {
    /// 메뉴와 창에 보일 이름.
    pub label: Text,
    /// 무슨 일이 일어나는지.
    pub about: Text,
    /// 고를 수 있는 것.
    pub options: &'static [MaintenanceOption],
    /// 행에 하는 일.
    pub effect: MaintenanceEffect,
    /// 문장을 만든다. 문장은 늘 하나다.
    pub sql: MaintenanceSql,
}

/// 이름이 같으면 같은 작업이다. 한 드라이버의 작업은 이름이 겹치지 않고, 함수의 주소는 견줄 수 있는 값이 아니다.
impl PartialEq for MaintenanceTool {
    fn eq(&self, other: &Self) -> bool {
        self.label == other.label
    }
}

impl Eq for MaintenanceTool {}

impl MaintenanceTool {
    /// `target`에 할 수 있는 작업인지.
    #[must_use]
    pub fn applies(&self, target: &MaintenanceTarget) -> bool {
        (self.sql)(target, &[]).is_some()
    }
}
