//! The project Changelog tab's read.

use super::*;

impl App {
    /// The opened project's inner tabs that read once per opening: Sprint and Changelog.
    pub(super) fn read_inner_due(&mut self) {
        self.read_sprint_due();
        self.read_proj_changelog();
    }

    /// The opened project's Changelog tab reads the version it asks for once: when the tab shows,
    /// on `[`/`]` and on `r`. Named by project and version, so a late answer to an earlier ask is
    /// dropped (`PaneRead::answer`).
    pub(super) fn read_proj_changelog(&mut self) {
        let Some((_, project)) = self.tv.project.clone() else {
            return;
        };
        let shown = self.tab == Tab::Projects && self.pv.open;
        if !shown || self.pv.inner != projtab::CHANGELOG {
            return;
        }
        if self.pv.cl.busy || self.pv.cl.read.is_some() {
            return;
        }
        let tag = self.pv.cl_tag.clone();
        let want = format!("{project} {}", tag.as_deref().unwrap_or_default());
        self.pv.cl.busy = true;
        self.pv.cl.project = want.clone();
        let (tx, runner) = (self.tx.clone(), self.runner.clone());
        std::thread::spawn(move || {
            let r = hub_core::releases::changelog(runner.as_ref(), &project, tag.as_deref());
            let _ = tx.send(Msg::ProjChangelog(want, r));
        });
    }
}
