//! The web's Burn table: the top-level sources as a shared-table `Row` under their own view.

use super::{Account, Back, Burn};
use crate::display::Shown;
use crate::table::{Keys, Row, Sum, Val};

impl Burn {
    /// The top-level rows under `k`, `per` a page: the web lists no nested row (the pool's keys
    /// are Consumers rows), so `accounts` keeps only the page of the rest.
    pub fn view(&mut self, k: Keys, per: usize) {
        self.accounts.retain(|a| !a.nested);
        let (rows, table) = k.cut(&self.accounts, per);
        self.accounts = rows;
        self.table = Some(table);
    }
}

/// A source's row. Its chips are the verdicts the section turns amber on (`over`, `no room`) and
/// the states a row with no figures is in.
impl Row for Account {
    const COLUMNS: &'static [&'static str] = &[
        "source",
        "kind",
        "live",
        "bar",
        "used",
        "gone",
        "reserve",
        "room",
        "burn",
        "keeps",
        "at_burn",
        "if_idle",
        "runs_out",
        "resets",
        "five_hour",
        "five_hour_resets",
        "cost_24h",
    ];
    const STATES: &'static [&'static str] =
        &["all", "over", "no room", "unreadable", "stale", "idle"];
    const FACETS: &'static [&'static str] = &["kind"];
    const KEY: &'static [&'static str] = &["source"];
    const SUMS: &'static [(&'static str, Sum)] = &[("cost_24h", Sum::Usd)];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "source";
    const GLANCE: &'static [&'static str] = &["used", "gone", "room"];

    fn val(&self, col: &str) -> Val {
        let at = |t: Option<i64>| t.map_or(Val::None, |t| Val::Num(t as f64));
        let back = |b: &Back| {
            b.word
                .as_ref()
                .map_or_else(|| at(b.at), |w| Val::word(w.full()))
        };
        let paced = |v: Option<f64>| if self.unpaced { Val::None } else { v.into() };
        match col {
            "source" => Val::word(&self.account),
            "kind" => Val::word(&self.kind),
            "live" => Val::Num(self.live as f64),
            // The bar is the share used, its tick the week gone: it sorts as `used` does.
            "bar" | "used" => self.used.into(),
            "gone" => self.gone.into(),
            "reserve" => self.reserve.into(),
            "room" => self
                .room
                .as_ref()
                .map_or(Val::None, |r| Val::word(r.text.full())),
            "burn" => paced(Some(self.burn)),
            "keeps" => paced(self.sustain),
            "at_burn" => back(&self.burn_back),
            "if_idle" => back(&self.idle_back),
            "runs_out" => at(self.run_out),
            "resets" => at(self.resets),
            "five_hour" => self.five_hour.into(),
            "five_hour_resets" => at(self.five_hour_resets),
            "cost_24h" => self.cost_24h.into(),
            _ => Val::None,
        }
    }
    fn in_state(&self, state: &str) -> bool {
        match state {
            "over" => self.is_over,
            "no room" => self.room.as_ref().is_some_and(|r| !r.ok),
            _ => self.state == state,
        }
    }
    /// A back-on-pace cell sorts by its time, `on pace` first; `after reset` sorts last.
    fn rank(&self, col: &str) -> Val {
        let back = |b: &Back| match (b.word.as_ref().map(Shown::text), b.at) {
            (Some("on pace"), _) => Val::Num(0.0),
            (_, Some(t)) => Val::Num(t as f64),
            _ => Val::None,
        };
        match col {
            "at_burn" => back(&self.burn_back),
            "if_idle" => back(&self.idle_back),
            _ => self.val(col),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_burn_table_lists_top_level_rows_by_facet_state_and_word() {
        let acct = |name: &str, kind: &str, state: &'static str, nested: bool| Account {
            account: name.into(),
            kind: kind.into(),
            state: state.into(),
            nested,
            ..Account::default()
        };
        let names = |q: &str, s: &str| {
            let mut b = Burn {
                accounts: vec![
                    acct("main", "claude", "ok", false),
                    acct("alt", "claude", "idle", false),
                    acct("codex", "codex", "ok", false),
                    acct("pool", "litellm-team", "ok", false),
                    acct("key-a", "litellm-key", "ok", true),
                ],
                ..Burn::default()
            };
            b.view(
                Keys {
                    q,
                    s,
                    ..Default::default()
                },
                50,
            );
            crate::assert_reads_back(&b);
            assert_eq!(b.table.as_ref().unwrap().total, 4, "a nested row is no row");
            b.accounts
                .into_iter()
                .map(|a| a.account)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("", ""), ["main", "alt", "codex", "pool"]);
        assert_eq!(names("kind:claude", ""), ["main", "alt"]);
        assert_eq!(names("", "idle"), ["alt"]);
        assert_eq!(names("codex", ""), ["codex"]);
    }
}
