//! The glance's words, each built once from its counts: the head, the one-row line agent-web
//! draws, the drain ETA, and the line of pods waiting for a node.

use super::*;

impl Glance {
    /// Fills the worded fields from the counts, last in `glance`.
    pub(super) fn word(&mut self) {
        let dur = |s: i64| agent_core::fmt::dur_secs(s as f64);
        self.head = Shown::note(&self.head(dur));
        self.line = Shown::note(&self.line(dur));
        self.drain_line = self.drain_line(dur).map(|l| Shown::note(&l));
        self.pending_line = self.pending_line().map(|l| Shown::note(&l));
    }

    /// `waiting for a tree: arc-unity-test (10/10 trees taken); waiting for room: arc-org-light x3
    /// (1.69 cpu 1.2G each)`, each clause only when a pod waits that way; None when every pod
    /// has a node.
    pub fn pending_line(&self) -> Option<String> {
        let (tree, room): (Vec<&Pending>, Vec<&Pending>) =
            self.pending.iter().partition(|p| p.trees.is_some());
        let clause = |head: &str, rows: Vec<&Pending>| {
            (!rows.is_empty()).then(|| {
                let p: Vec<String> = rows.iter().map(|p| p.line()).collect();
                format!("{head}: {}", p.join(", "))
            })
        };
        let clauses: Vec<String> = [
            clause("waiting for a tree", tree),
            clause("waiting for room", room),
        ]
        .into_iter()
        .flatten()
        .collect();
        (!clauses.is_empty()).then(|| clauses.join("; "))
    }

    /// `12/12`: runners up of the roster, `-/-` with no runner read (never a zero standing in).
    pub fn up_line(&self) -> String {
        if self.expected == 0 {
            return "-/-".into();
        }
        format!("{}/{}", self.up, self.expected)
    }

    /// `73 running, 145 waiting (oldest 3m), 19/19 runners up`: jobs and runners, what agent-web
    /// draws over the CI POOL block and the tables that hold the rest of `head`.
    pub fn line(&self, dur: impl Fn(i64) -> String) -> String {
        format!(
            "{} running, {} waiting{}, {} runners up",
            self.busy,
            self.queued,
            self.oldest_clause(&dur),
            self.up_line()
        )
    }

    /// ` (oldest 3m)` while a job waits, else nothing.
    fn oldest_clause(&self, dur: impl Fn(i64) -> String) -> String {
        self.oldest
            .filter(|_| self.queued > 0)
            .map_or(String::new(), |o| format!(" (oldest {})", dur(o as i64)))
    }

    /// `drains in ~17m at 37 jobs/h (light last)`, or `drain - (why)` with no pace; None with
    /// nothing waiting.
    fn drain_line(&self, dur: impl Fn(i64) -> String) -> Option<String> {
        self.drain.as_ref().map(|d| match (d.secs, &d.why) {
            (Some(t), _) => format!(
                "drains in ~{} at {} jobs/h ({} last)",
                dur(t),
                d.per_hour,
                d.pool
            ),
            (None, why) => format!("drain - ({})", why.as_ref().map_or("no pace", Shown::full)),
        })
    }

    /// `4 running, 23 queued (oldest 21m), taken 72.4/108 units (67%), 12/12 runners up, 6 done 1h, 80 done 5h,
    /// 759 done 24h, 91% passed`: jobs running and waiting, the pool's units taken (`Units`),
    /// then runner liveness.
    pub fn head(&self, dur: impl Fn(i64) -> String) -> String {
        let mut s = match self.runs {
            Some(r) => format!(
                "{} jobs running, {} runs ({} jobs) waiting",
                self.busy, r.waiting, self.queued
            ),
            None => format!("{} running, {} queued", self.busy, self.queued),
        };
        s += &self.oldest_clause(&dur);
        if let Some(d) = self.drain_line(&dur) {
            s += &format!(", {d}");
        }
        if let Some(c) = &self.cpu {
            s += &format!(", CPU used {}", c.line());
        }
        if let Some(u) = &self.units {
            s += &format!(", {}", u.brief);
        }
        s += &format!(", {} runners up", self.up_line());
        for (n, p, w) in [
            (self.done_1h, self.pass_1h, "1h"),
            (self.done_5h, self.pass_5h, "5h"),
        ] {
            if let Some(n) = n {
                s += &format!(", {n} done {w}");
                if let Some(p) = p {
                    s += &format!(" ({:.0}% passed)", p * 100.0);
                }
            }
        }
        if self.done > 0 {
            s += &format!(", {} done 24h", self.done);
            if let Some(p) = self.pass {
                s += &format!(", {:.0}% passed", p * 100.0);
            }
        }
        s
    }
}
