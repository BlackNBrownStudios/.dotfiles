//! The web's Spend tables: the period rows and the day's groups as shared-table `Row`s, each
//! under its own view.

use super::{DayView, History, Period, Tot};
use crate::table::{Keys, Row, Sum, Val};

impl History {
    /// The period rows under `k`, `per` a page.
    pub fn view(&mut self, k: Keys, per: usize) {
        if self.why.is_some() {
            return;
        }
        let (rows, table) = k.cut(&self.rows, per);
        self.rows = rows;
        self.table = Some(table);
    }
}

/// A period's state is its kind: the chips narrow the rows to the years, months or days.
impl Row for Period {
    const COLUMNS: &'static [&'static str] = &[
        "period",
        "total",
        "days",
        "per_day",
        "per_session",
        "vs_prev",
        "est",
        "landed",
        "per_pr",
        "fleet",
    ];
    const STATES: &'static [&'static str] = &["all", "year", "month", "day"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["period"];
    const SUMS: &'static [(&'static str, Sum)] = &[("days", Sum::Count)];
    const LEAD: &'static str = "period";
    const GLANCE: &'static [&'static str] = &["per_day", "per_session", "vs_prev"];

    fn val(&self, col: &str) -> Val {
        match col {
            "period" => Val::word(&self.when),
            "total" => Val::word(&self.total),
            "days" => Val::Num(self.days as f64),
            "per_day" => Val::word(self.per_day.text()),
            "per_session" => Val::word(self.per_session.text()),
            "vs_prev" => Val::word(self.vs_prev.text()),
            "est" => Val::word(self.est.text()),
            "landed" => Val::word(self.landed.text()),
            "per_pr" => Val::word(self.per_pr.text()),
            "fleet" => Val::word(self.fleet.text()),
            _ => Val::None,
        }
    }
    fn in_state(&self, state: &str) -> bool {
        self.kind == state
    }
    /// The figures sort by their numbers, not their words.
    fn rank(&self, col: &str) -> Val {
        match col {
            "period" | "days" => self.val(col),
            _ => self.val(col).shown().map_or(Val::None, |t| Val::figure(&t)),
        }
    }
}

/// A group's row of the spend table; the day's total and the opened group are drawn above the
/// table, not in its view.
impl Row for Tot {
    const COLUMNS: &'static [&'static str] =
        &["name", "sessions", "cost", "share", "per_session", "est"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["name"];
    const SUMS: &'static [(&'static str, Sum)] = &[
        ("sessions", Sum::Count),
        ("cost", Sum::Usd),
        ("est", Sum::Usd),
    ];
    const LEAD: &'static str = "name";
    const GLANCE: &'static [&'static str] = &["cost", "share", "per_session"];

    fn val(&self, col: &str) -> Val {
        match col {
            "name" => Val::word(&self.cut_value),
            "sessions" => Val::Num(self.sessions as f64),
            "cost" => Val::Num(self.cost),
            "share" => Val::Num(self.share),
            "per_session" => Val::Num(self.per_session),
            "est" => Val::Num(self.est),
            _ => Val::None,
        }
    }
    fn in_state(&self, _: &str) -> bool {
        true
    }
}

impl DayView {
    /// The group rows under `k`, `per` a page; a day with no rows has no table.
    pub fn view_groups(&mut self, k: Keys, per: usize) {
        if self.total.is_none() {
            return;
        }
        let (rows, table) = k.cut(&self.groups, per);
        self.groups = rows;
        self.group_table = Some(table);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{day, spend_days};
    use super::super::{build, day_view, Day, Pick};
    use super::*;

    #[test]
    fn the_period_table_narrows_by_kind_and_word_and_sorts_by_dollars() {
        let d: Vec<Day> = (1..=3)
            .map(|i| day(&format!("2026-11-{i:02}"), 10.0 * i as f64, 0.0))
            .collect();
        let periods = |k: Keys| {
            let mut h = build(&d, "2026-11-04");
            h.view(k, 50);
            assert!(h.table.is_some());
            h.rows.into_iter().map(|r| r.when).collect::<Vec<_>>()
        };
        assert_eq!(
            periods(Keys {
                s: "day",
                ..Keys::default()
            }),
            ["11-03", "11-02", "11-01"]
        );
        assert_eq!(
            periods(Keys {
                q: "11-02",
                ..Keys::default()
            }),
            ["11-02"]
        );
        assert_eq!(
            periods(Keys {
                s: "day",
                sort: "total",
                dir: "asc",
                ..Keys::default()
            }),
            ["11-01", "11-02", "11-03"]
        );
    }

    #[test]
    fn the_group_table_filters_its_groups_and_keeps_its_columns_while_sessions_show() {
        let all = spend_days();
        let by_project = Pick {
            group: "project",
            ..Pick::default()
        };
        let mut v = day_view(&all, None, &by_project);
        assert_eq!(v.groups.len(), 2);
        v.view_groups(
            Keys {
                q: "name:playground",
                ..Keys::default()
            },
            50,
        );
        let t = v.group_table.as_ref().unwrap();
        assert_eq!((t.total, t.shown), (2, 1));
        assert_eq!(v.groups[0].cut_value, "playground");
        let mut s = day_view(
            &all,
            None,
            &Pick {
                group: "sessions",
                ..Pick::default()
            },
        );
        s.view_groups(Keys::default(), 50);
        assert!(s.groups.is_empty());
        assert_eq!(s.group_table.unwrap().columns.len(), Tot::COLUMNS.len());
    }
}
