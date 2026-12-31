//! How a phone card draws each table: which column is the title, the state and the facts
//! ([`Row::LEAD`], [`Row::STATUS`], [`Row::GLANCE`]), and the list of every table a page draws.

use std::borrow::Cow;

use serde::Serialize;

use super::{Row, Summary};
use crate::release_lists;

/// One table's phone layout: what the render harness draws its fixtures with.
#[derive(Serialize, Debug)]
pub struct PhoneTable {
    pub columns: &'static [&'static str],
    pub lead: &'static str,
    pub glance: &'static [&'static str],
    pub status: &'static str,
}

impl PhoneTable {
    /// A page table's columns, each carrying the phone role this layout gives its key.
    pub fn roled(&self, cols: Vec<crate::view::Col>) -> Vec<crate::view::Col> {
        cols.into_iter()
            .map(|c| crate::view::Col {
                role: role_of(c.key, self.lead, self.status, self.glance),
                ..c
            })
            .collect()
    }
}

impl Summary {
    /// The table a page draws from only some of its rows' columns: those columns, with that page's own phone roles.
    pub fn drawn_as(&mut self, t: &PhoneTable) {
        self.columns.retain(|c| t.columns.contains(&&*c.key));
        for c in &mut self.columns {
            c.role = Cow::Borrowed(role_of(&c.key, t.lead, t.status, t.glance));
        }
    }
}

/// How a phone card draws the column `key` of a table with this lead, state column and glance.
pub fn role_of(key: &str, lead: &str, status: &str, glance: &[&str]) -> &'static str {
    if key == lead {
        "lead"
    } else if key == status {
        "status"
    } else if glance.contains(&key) {
        "glance"
    } else {
        ""
    }
}

pub(crate) fn phone_table<R: Row>() -> PhoneTable {
    PhoneTable {
        columns: R::COLUMNS,
        lead: R::LEAD,
        glance: R::GLANCE,
        status: R::STATUS,
    }
}

/// The Costs tab's tables: its section tables, then each cut of the main one, whose first column leads.
fn cost_tables() -> impl Iterator<Item = PhoneTable> {
    let sections = [
        phone_table::<crate::burn::Account>(),
        phone_table::<crate::budget::Bill>(),
        phone_table::<crate::spend_history::Period>(),
        phone_table::<crate::spend_history::Tot>(),
        phone_table::<crate::tokens::Share>(),
        phone_table::<crate::tokens::LfTool>(),
    ];
    let cuts = crate::costs::CUTS.iter().map(|cut| {
        let columns = crate::costs::columns(cut);
        PhoneTable {
            columns,
            lead: columns[0],
            glance: crate::costs::CUT_GLANCE,
            status: "",
        }
    });
    sections.into_iter().chain(cuts)
}

/// Every table that names a phone layout, each Costs cut being one of its own.
pub fn phone_tables() -> Vec<PhoneTable> {
    row_tables()
        .into_iter()
        .chain(fleet_tables())
        .chain(release_lists::phone_tables())
        .chain(crate::project_lists::phone_tables())
        .chain(cost_tables())
        .collect()
}

/// The fleet's tables: Runners, a runner page's lists (an intake runner's intake steps included) and the judges' verdicts.
fn fleet_tables() -> [PhoneTable; 11] {
    use crate::fleet::{runner::Watch, who::Who, AskVerdict, Call, Cell, Outcome, Score, Verdict};
    [
        phone_table::<Watch>(),
        phone_table::<Who>(),
        phone_table::<AskVerdict>(),
        phone_table::<Verdict>(),
        phone_table::<Outcome>(),
        phone_table::<Call>(),
        phone_table::<Score>(),
        phone_table::<Cell>(),
        phone_table::<crate::outbox::Step>(),
        crate::fleet::page::RUNS,
        crate::fleet::page::STEPS,
    ]
}

/// The phone layout of every `Row` table.
fn row_tables() -> Vec<PhoneTable> {
    let mut all = vec![
        phone_table::<crate::home::Need>(),
        phone_table::<crate::briefing::NightRow>(),
        phone_table::<crate::proposals::Proposal>(),
        phone_table::<crate::proposals::StreamRow>(),
        phone_table::<crate::boards::Ask>(),
        phone_table::<crate::queue::QueueRow<'static>>(),
        phone_table::<crate::tasks::Row>(),
        crate::tasks::WORK,
        phone_table::<crate::tasks::SprintRow>(),
        phone_table::<crate::project_sprints::Past>(),
        phone_table::<crate::project_sprints::LastScore>(),
        phone_table::<crate::sprint_page::AreaLine>(),
        phone_table::<crate::sprint_page::AcrossLine>(),
        phone_table::<crate::projects::Card>(),
        phone_table::<crate::deliverables::Deliverable>(),
        phone_table::<crate::stages::Project>(),
        phone_table::<crate::stages::Requirement>(),
        phone_table::<crate::departments::Product>(),
        phone_table::<crate::session_table::SessionRow>(),
        phone_table::<crate::agent_lanes::Lane>(),
        crate::scorecard::BOTTLENECKS,
        crate::scorecard::QUEUE,
        crate::infra::page::MACHINES,
        crate::changes::CHANGES,
        phone_table::<crate::jobs::Job>(),
        phone_table::<crate::actions::Action>(),
        phone_table::<crate::alerts::Alert>(),
        phone_table::<crate::alerts::Pending>(),
        phone_table::<crate::reds::Red>(),
        phone_table::<crate::sites::DirHost>(),
        phone_table::<crate::schedules::Schedule>(),
        phone_table::<crate::flow::lanes::LaneRow>(),
        phone_table::<crate::flow::StageRow>(),
        phone_table::<crate::releases::App>(),
        phone_table::<crate::builds::Run>(),
        phone_table::<crate::pipelines::Pipeline>(),
        phone_table::<crate::pipelines::DetailRun>(),
        phone_table::<crate::run_detail::JobRow>(),
        phone_table::<crate::junit::Suite>(),
        phone_table::<crate::junit::Case>(),
        phone_table::<crate::quarantine::Entry>(),
        phone_table::<crate::flake_read::Entry>(),
        phone_table::<crate::sections::Section>(),
        phone_table::<crate::spend_history::SessRow>(),
        phone_table::<crate::log_bench::BenchSession>(),
        phone_table::<crate::reports::Row>(),
        phone_table::<crate::intake_trace::Line>(),
        phone_table::<crate::intake_dropped::Line>(),
        phone_table::<crate::workload::HostSpace>(),
        phone_table::<crate::machines::Machine>(),
        phone_table::<crate::machines::Pool>(),
        phone_table::<crate::ci::Slot>(),
        phone_table::<crate::ci::Queued>(),
        phone_table::<crate::providers::Provider>(),
    ];
    all.extend(settings_tables());
    all
}

/// The Settings tab's tables, and Flow's project switch tables served from the same read.
fn settings_tables() -> Vec<PhoneTable> {
    vec![
        phone_table::<crate::settings_rows::SettingRow>(),
        phone_table::<crate::settings_live::HoldRow>(),
        phone_table::<crate::settings_rows::IntakeSwitches>(),
        phone_table::<crate::settings_rows::DispatchSwitches>(),
        phone_table::<crate::settings_page::Event>(),
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn phone_roles_name_real_columns() {
        for t in super::phone_tables() {
            assert!(t.columns.contains(&t.lead), "lead {}", t.lead);
            assert!(t.glance.len() <= 3, "{} glances at too much", t.lead);
            for g in t.glance {
                assert!(t.columns.contains(g) && *g != t.lead, "glance {g}");
            }
            assert!(
                t.status.is_empty() || t.glance.contains(&t.status),
                "{}: status {} is not a glance column",
                t.lead,
                t.status
            );
            // A state shown as one more fact sits in a different place on each table.
            assert!(
                !t.status.is_empty() || !t.glance.iter().any(|g| ["state", "status"].contains(g)),
                "{}: names a state column and no STATUS",
                t.lead
            );
        }
    }
}
