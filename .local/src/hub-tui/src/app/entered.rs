//! What a tab reads as it comes into view: at start, on every later visit, and once the first queue lands.

use super::*;

impl App {
    /// The reads of the tab hub opened on: the ones `go` makes for a tab it enters.
    pub fn read_first_tab(&mut self) {
        self.read_entered(self.tab);
    }

    /// What tab `t` reads as it comes into view, at start and on every later visit.
    pub(super) fn read_entered(&mut self, t: Tab) {
        match t {
            Tab::Log => self.read_log_tab(),
            Tab::Sessions => self.read_sessions_shown(),
            Tab::Alerts => {
                self.read_reds();
                self.read_alerts();
            }
            Tab::Schedules => self.read_schedules(),
            Tab::Releases => self.read_releases(),
            Tab::Costs => self.read_costs(),
            // `--tab outbox` read the outbox in `open_query`.
            Tab::Daily if !self.daily_outbox => self.read_focus(),
            Tab::Reports => self.read_reports(),
            Tab::Flow => {
                self.read_folds();
                self.read_rail();
            }
            Tab::Projects | Tab::Tasks => self.read_projects(),
            _ => {}
        }
        if reads_runs(t) {
            self.read_builds();
        }
        self.read_polled(t, false);
        self.read_deliverables_due();
        self.read_ladder_due();
        self.read_coverage_due();
        self.read_home_and_cards(t);
    }

    /// The first queue has landed: a read that joins its items and started at launch had none, and
    /// a project named at launch waited for it to open.
    pub(super) fn read_queue_joins(&mut self) {
        self.open_wanted();
        self.want_proj_page();
        // The Overview's cards read the releases too, and the Releases tab opens on that read.
        if self.tab == Tab::Releases || self.tab.cards() {
            self.read_releases();
        }
        if reads_runs(self.tab) {
            self.read_builds();
        }
    }
}
