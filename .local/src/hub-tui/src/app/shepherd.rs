//! Sessions' Shepherd inner tab: `fleet-shepherd`'s ledger, a file read on every refresh while it
//! shows, and its pass card, the shepherd's stats (`Seams::stats`, in process), read at most every
//! `SHEPHERD_STATS_REFRESH` from the end of the last run, a failed one too, as agent-web keeps it.
use super::*;

type Stats = fn(&Path) -> Result<serde_json::Value, String>;

/// The ledger, and the pass card when `stats` is given (None keeps the last card). Blocking, so a
/// caller on the draw thread (`--once` aside) reads it in a thread.
fn shepherd_read(dir: &Path, stats: Option<Stats>) -> ShepherdRead {
    let pass = stats.map(|read| read(dir).map(|v| hub_core::shepherd::Card::of(&v)));
    (boards::due(dir), pass)
}

impl App {
    /// Shepherd reads only while it is shown (dashboards rule 10).
    pub fn read_shepherd(&mut self) {
        let stats = self.shepherd_pass.due(SHEPHERD_STATS_REFRESH);
        if self.shepherd_pass.read.want() {
            let (tx, read) = (self.tx.clone(), self.seams.stats);
            let dir = self.files.shepherd.clone();
            std::thread::spawn(move || {
                let stats = stats.then_some(read);
                let _ = tx.send(Msg::Shepherd(Box::new(shepherd_read(&dir, stats))));
            });
        }
    }

    pub(super) fn took_shepherd(&mut self, (due, pass): ShepherdRead) {
        self.shepherd = Some(due);
        if let Some(pass) = pass {
            self.shepherd_pass.got(pass);
        }
        if self.shepherd_pass.read.done() {
            self.read_shepherd();
        }
    }

    /// `--once`: both read now.
    pub(super) fn shepherd_once(&mut self) {
        let read = shepherd_read(&self.files.shepherd, Some(self.seams.stats));
        self.took_shepherd(read);
    }

    /// `r`: the shown Sessions inner tab reads now, Shepherd's stats too, whatever their window.
    pub(super) fn reread_sessions_shown(&mut self) {
        self.shepherd_pass.at = None;
        self.read_sessions_shown();
    }
}
