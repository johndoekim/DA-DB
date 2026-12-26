//! 매개변수(#165)가 든 SQL은 실행하기 전에 값을 묻는다. 넣은 값으로 만든 글이 실행 전 확인을 처음부터 거친다.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::rc::Rc;

use dadb_core::{
    Parameter, ParameterScope, ParameterValue, SqlDialect, find_parameters, tr_format,
};
use gpui_kit::{Context, Window};

use super::MainView;
use crate::live::{LiveKey, RunOrigin};
use crate::parameter_dialog::{MAX_PARAMETERS, OnRun, ParameterRequest, open_parameter_dialog};
use crate::run_text::RunText;
use crate::sql_tab::TabKey;

/// 매개변수에 마지막으로 넣은 값. 파일에 남기지 않는다.
#[derive(Default)]
pub(super) struct RememberedValues {
    named: HashMap<String, ParameterValue>,
    /// 번호(`$1`, `?`)는 문장마다 뜻이 달라 같은 문장에서만 쓴다. 문장 글의 해시와 번호로 찾는다.
    numbered: HashMap<(u64, String), ParameterValue>,
    /// 마지막으로 연 창.
    #[cfg(test)]
    pub(super) form: Option<gpui_kit::WeakEntity<crate::parameter_dialog::ParameterForm>>,
}

impl RememberedValues {
    fn get(&self, source: &str, parameter: &Parameter) -> ParameterValue {
        let known = match &parameter.scope {
            ParameterScope::Shared => self.named.get(&parameter.name),
            ParameterScope::Statement(range) => {
                let statement = source.get(range.clone()).map(hash_of);
                statement.and_then(|hash| self.numbered.get(&(hash, parameter.name.clone())))
            }
        };
        known.cloned().unwrap_or_default()
    }

    /// 이름이 비밀번호를 뜻하면 기억하지 않는다.
    fn remember(&mut self, source: &str, parameter: &Parameter, value: ParameterValue) {
        if parameter.is_secret() {
            return;
        }
        let name = parameter.name.clone();
        match &parameter.scope {
            ParameterScope::Shared => {
                self.named.insert(name, value);
            }
            ParameterScope::Statement(range) => {
                if let Some(statement) = source.get(range.clone()) {
                    self.numbered.insert((hash_of(statement), name), value);
                }
            }
        }
    }
}

fn hash_of(statement: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    statement.hash(&mut hasher);
    hasher.finish()
}

impl MainView {
    /// `text`에 매개변수가 있으면 값을 묻고, 넣은 값으로 실행한다. 없으면 바로 실행한다.
    pub(super) fn ask_values(
        &mut self,
        (tab, key): (TabKey, LiveKey),
        dialect: SqlDialect,
        text: RunText,
        origin: RunOrigin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parameters = find_parameters(text.source(), text.ranges(), dialect);
        if parameters.is_empty() {
            self.check_and_run((tab, key), text, origin, window, cx);
            return;
        }
        let count = parameters.list().len();
        if count > MAX_PARAMETERS {
            if let Some(results) = self.results_of(tab, cx) {
                results.update(cx, |results, cx| {
                    results.set_problem(too_many_text(count), cx);
                });
            }
            return;
        }
        let values = parameters
            .list()
            .iter()
            .map(|parameter| self.parameters.get(text.source(), parameter))
            .collect();
        let view = cx.entity().downgrade();
        let request = ParameterRequest {
            text: text.clone(),
            parameters,
            values,
            dialect,
            estimates: origin.only_estimates(),
        };
        let on_run: OnRun = Rc::new(move |entered, bound, window, cx| {
            view.update(cx, |view, cx| {
                for (parameter, value) in entered {
                    view.parameters.remember(text.source(), &parameter, value);
                }
                // 창이 떠 있는 동안 연결이 끊겼거나 바뀌었을 수 있다.
                let same = view.connected_tab(tab, cx) == Some((key, dialect));
                if same && view.free_to_run(tab, key, cx) {
                    let text = text.clone().with_values(bound);
                    view.check_and_run((tab, key), text, origin.clone(), window, cx);
                }
            })
            .ok();
        });
        let form = open_parameter_dialog(window, cx, request, on_run);
        #[cfg(test)]
        {
            self.parameters.form = Some(form.downgrade());
        }
        #[cfg(not(test))]
        drop(form);
    }
}

fn too_many_text(count: usize) -> String {
    tr_format!(
        "매개변수가 {count}개라 실행하지 않았습니다. 한 번에 {MAX_PARAMETERS}개까지 값을 넣을 수 있습니다. 문장을 나누어 실행하세요",
        "Not run: the SQL has {count} parameters, and up to {MAX_PARAMETERS} can be filled in at once. Run fewer statements at a time"
    )
}

#[cfg(test)]
mod tests {
    use dadb_core::{
        ParameterKind, ParameterValue, Parameters, SqlDialect, find_parameters, split_statements,
    };

    use super::RememberedValues;

    fn entered(text: &str) -> ParameterValue {
        ParameterValue {
            kind: ParameterKind::Text,
            text: text.to_owned(),
        }
    }

    fn found(sql: &str) -> Parameters {
        find_parameters(
            sql,
            &split_statements(sql, SqlDialect::MySql),
            SqlDialect::MySql,
        )
    }

    /// `sql`의 모든 매개변수에 `text`를 넣는다.
    fn fill(memory: &mut RememberedValues, sql: &str, text: &str) {
        for parameter in found(sql).list() {
            memory.remember(sql, parameter, entered(text));
        }
    }

    fn known(memory: &RememberedValues, sql: &str) -> Vec<String> {
        found(sql)
            .list()
            .iter()
            .map(|parameter| memory.get(sql, parameter).text)
            .collect()
    }

    #[test]
    fn names_are_remembered_across_statements_and_numbers_are_not() {
        let mut memory = RememberedValues::default();
        fill(&mut memory, "SELECT :id, ?", "7");
        assert_eq!(known(&memory, "SELECT :id, ?"), ["7", "7"]);
        assert_eq!(
            known(&memory, "DELETE FROM t WHERE a = :id AND b = ?"),
            ["7", ""]
        );
        fill(&mut memory, "SELECT :id", "8");
        assert_eq!(known(&memory, "SELECT :id, ?"), ["8", "7"]);
    }

    #[test]
    fn secrets_are_not_remembered() {
        let mut memory = RememberedValues::default();
        fill(&mut memory, "SELECT :password, :id", "x");
        assert_eq!(known(&memory, "SELECT :password, :id"), ["", "x"]);
    }
}
