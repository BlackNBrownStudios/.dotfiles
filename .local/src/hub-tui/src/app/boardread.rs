//! The boards' two reads: the whole boards (day records, rundowns and the watch) and the fleet
//! watch alone, which a session, fleet state or ask change asks for at most once per
//! `WATCH_GAP` (`Read::paced`).

use super::*;

/// The boards read, the watch read and whether a board change waits for a page that draws it.
#[derive(Default)]
pub(crate) struct BoardReads {
    /// `Boards::read`: day records, rundowns and the watch.
    pub(crate) full: Read,
    /// The fleet watch read alone, for a session, state or ask change (`read_watch`).
    pub(crate) watch: Read,
    /// A board file changed while no page shown draws it (`boards_shown`): read it when one shows.
    pub(crate) stale: bool,
}

impl Read {
    /// A read file events ask for, at most one per `gap`: true when the caller may start it now
    /// (`want` still says whether one runs). Inside the gap it arms one `wake` for the gap's end,
    /// and every request until then rides on it; the woken read clears `armed` and asks again.
    pub(crate) fn paced(&mut self, gap: Duration, tx: &Sender<Msg>, wake: Msg) -> bool {
        if self.armed {
            return false;
        }
        let left = self
            .last
            .map_or(Duration::ZERO, |t| gap.saturating_sub(t.elapsed()));
        if left.is_zero() {
            self.last = Some(std::time::Instant::now());
            return true;
        }
        self.armed = true;
        let tx = tx.clone();
        // A deadline, not a poll: nothing signals the gap ending, so one timer per burst.
        std::thread::spawn(move || {
            std::thread::sleep(left);
            let _ = tx.send(wake);
        });
        false
    }
}

impl App {
    /// The fleet state, watch.log or an ask changed: read the watch now when the page shown draws
    /// the boards, else the whole boards once one does.
    pub(super) fn fleet_changed(&mut self) {
        if self.boards_shown() {
            self.read_watch();
        } else {
            self.board_reads.stale = true;
        }
    }

    /// The fleet watch alone, for a change that moves only it (`Msg::FleetFiles`,
    /// `Msg::SessionFiles`): at most one per `WATCH_GAP`, and never the day records, which
    /// such a change leaves as they were. Before the first boards read, that read covers it.
    pub(super) fn read_watch(&mut self) {
        if self.boards.is_none() {
            self.read_boards();
            return;
        }
        if !self
            .board_reads
            .watch
            .paced(WATCH_GAP, &self.tx, Msg::WatchDue)
        {
            return;
        }
        if self.board_reads.watch.want() {
            let tx = self.tx.clone();
            let f = self.files.clone();
            std::thread::spawn(move || {
                let w = boards::watch(&f.state, &f.watch_log(), &actions::System);
                let _ = tx.send(Msg::Watch(Box::new(w)));
            });
        }
    }
}
