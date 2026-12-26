//! 서버 전체에서 이름 찾기(#168). 드라이버가 카탈로그에서 찾고([`Connection::find_names`](crate::Connection::find_names)),
//! 순서는 [`rank_names`]가 정한다.

use std::cmp::Ordering;

use crate::catalog::{RelationKind, RoutineKind};

/// 찾을 이름.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NameQuery<'a> {
    /// 이름에 들어 있을 글. 비어 있지 않다. 대소문자는 가리지 않고, `%`와 `_`도 글자 그대로다.
    pub text: &'a str,
    /// 받을 최대 개수. 더 많으면 더 맞는 것(정확히 같은 이름, 그 글로 시작하는 이름)부터 받는다.
    pub limit: usize,
}

/// 찾은 이름 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundName {
    /// 이름이 있는 스키마.
    pub schema: Box<str>,
    /// 찾은 이름. 열이면 열 이름이다.
    pub name: Box<str>,
    /// 무엇의 이름인지.
    pub kind: FoundKind,
}

/// 찾은 것의 종류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FoundKind {
    /// 테이블이나 뷰.
    Relation(RelationKind),
    /// 함수나 프로시저.
    Routine {
        /// 함수인지 프로시저인지.
        kind: RoutineKind,
        /// 인자 표기. 같은 이름으로 겹쳐 정의할 수 있는 DB(PostgreSQL)만 준다. 하나를 고르는 데 쓴다.
        arguments: Option<Box<str>>,
    },
    /// 테이블이나 뷰의 열.
    Column {
        /// 열이 있는 테이블이나 뷰.
        relation: Box<str>,
        /// 그 테이블이나 뷰의 종류.
        relation_kind: RelationKind,
        /// 트리와 같은 타입 표기.
        type_name: Box<str>,
    },
}

impl FoundKind {
    /// 이름이 같은 만큼 맞을 때의 순서. 테이블, 함수, 열이다.
    const fn order(&self) -> u8 {
        match self {
            Self::Relation(_) => 0,
            Self::Routine { .. } => 1,
            Self::Column { .. } => 2,
        }
    }

    /// 열이면 그 관계, 함수면 인자. 이름까지 같은 것의 순서를 정한다.
    fn owner(&self) -> &str {
        match self {
            Self::Relation(_) => "",
            Self::Routine { arguments, .. } => arguments.as_deref().unwrap_or_default(),
            Self::Column { relation, .. } => relation,
        }
    }
}

/// 이름이 찾는 글과 얼마나 맞는지. 앞의 것이 더 맞다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Closeness {
    Whole,
    Start,
    Inside,
}

fn closeness(name: &str, lower: &str) -> Closeness {
    let name = name.to_lowercase();
    if name == lower {
        Closeness::Whole
    } else if name.starts_with(lower) {
        Closeness::Start
    } else {
        Closeness::Inside
    }
}

/// 찾은 이름을 보일 순서로 놓고 `query.limit`개까지 남긴다. 정확히 같은 이름, 그 글로 시작하는 이름, 가운데 든 이름 순서다.
/// 그 안에서는 테이블, 함수, 열 순서이고 나머지는 이름과 스키마의 글자 순서다.
///
/// 드라이버가 종류마다 따로 조회해도 되게 한다. 그때는 종류마다 `limit`개까지, 맞는 정도의 순서로 받아야 한다.
pub fn rank_names(found: &mut Vec<FoundName>, query: NameQuery<'_>) {
    let lower = query.text.to_lowercase();
    found.sort_by_cached_key(|found| Ranked {
        closeness: closeness(&found.name, &lower),
        order: found.kind.order(),
        texts: [
            found.name.clone(),
            found.schema.clone(),
            found.kind.owner().into(),
        ],
    });
    found.truncate(query.limit);
}

#[derive(PartialEq, Eq)]
struct Ranked {
    closeness: Closeness,
    order: u8,
    texts: [Box<str>; 3],
}

impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.closeness, self.order)
            .cmp(&(other.closeness, other.order))
            .then_with(|| self.texts.cmp(&other.texts))
    }
}

impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::{FoundKind, FoundName, NameQuery, rank_names};
    use crate::catalog::{RelationKind, RoutineKind};

    fn table(schema: &str, name: &str) -> FoundName {
        FoundName {
            schema: schema.into(),
            name: name.into(),
            kind: FoundKind::Relation(RelationKind::Table),
        }
    }

    fn function(name: &str, arguments: &str) -> FoundName {
        FoundName {
            schema: "public".into(),
            name: name.into(),
            kind: FoundKind::Routine {
                kind: RoutineKind::Function,
                arguments: Some(arguments.into()),
            },
        }
    }

    fn column(relation: &str, name: &str) -> FoundName {
        FoundName {
            schema: "public".into(),
            name: name.into(),
            kind: FoundKind::Column {
                relation: relation.into(),
                relation_kind: RelationKind::Table,
                type_name: "int8".into(),
            },
        }
    }

    fn shown(found: &[FoundName]) -> Vec<String> {
        found
            .iter()
            .map(|found| match &found.kind {
                FoundKind::Relation(_) => format!("{}.{}", found.schema, found.name),
                FoundKind::Routine { arguments, .. } => {
                    format!("{}({})", found.name, arguments.as_deref().unwrap_or("?"))
                }
                FoundKind::Column { relation, .. } => format!("{relation}.{}", found.name),
            })
            .collect()
    }

    #[test]
    fn closer_names_come_first_then_tables_functions_columns() {
        let mut found = vec![
            column("orders", "user"),
            table("public", "app_user"),
            function("user", "text"),
            function("user", "integer"),
            column("logs", "USER"),
            table("sales", "users"),
            table("public", "users"),
            table("public", "User"),
        ];

        rank_names(
            &mut found,
            NameQuery {
                text: "user",
                limit: 100,
            },
        );

        assert_eq!(
            shown(&found),
            [
                "public.User",
                "user(integer)",
                "user(text)",
                "logs.USER",
                "orders.user",
                "public.users",
                "sales.users",
                "public.app_user",
            ]
        );
    }

    #[test]
    fn limit_keeps_the_closest() {
        let mut found = vec![table("a", "my_log"), table("a", "log"), table("a", "logs")];
        rank_names(
            &mut found,
            NameQuery {
                text: "LOG",
                limit: 2,
            },
        );
        assert_eq!(shown(&found), ["a.log", "a.logs"]);
    }
}
