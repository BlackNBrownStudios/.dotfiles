//! The queue read a held memo defers (ar-9437): a write under the queue dir lists the queue only
//! once the memo's kept list lapses, and the hub's own writes show at once (`Memo::hold`).

use super::*;

impl App {
    /// A write under the queue dir: read the queue now, unless the runner's memo is held (`tui`)
    /// and keeps a list that has not lapsed. Then one `Msg::QueueDue` comes when that list
    /// lapses, however many writes arrive meanwhile, and reads it then: the hub lists the queue
    /// at most once per memo TTL, where it listed on every write.
    pub(super) fn queue_files(&mut self) {
        if self.queue_read.armed {
            return;
        }
        let Some(left) = self.runner.memo().and_then(hub_core::queue::Memo::lapse_in) else {
            self.read_queue();
            return;
        };
        self.queue_read.armed = true;
        let tx = self.tx.clone();
        // A deadline, not a poll: nothing signals the memo's TTL lapsing, and the 60 s tick
        // would show a write up to twice the TTL late, so one timer per lapse.
        std::thread::spawn(move || {
            std::thread::sleep(left);
            let _ = tx.send(Msg::QueueDue);
        });
    }
}

/// After a write of the hub's own or the human's refresh: the held memo's next read lists the
/// store, so what they did shows at once (`Memo::forget`).
pub(super) fn forget_memo(runner: &dyn Runner) {
    if let Some(memo) = runner.memo() {
        memo.forget();
    }
}
