//! placed: a session that filed work, or whose plan behind that work changed its phases, since its last Stop has
//! it checked as `kblab item where` checks it. A row whose goal its plan line no longer says is rewritten
//! here (`agent-queue plan-refresh`); each fault left blocks once. The mark `<state>/placed/<sid>` holds
//! what was checked and told, so a Stop with nothing new reads no board: a row edited by hand later is read
//! again only with the session's next filing or a changed phase.

use super::{prune, Stop, Verdict, DAY};
use crate::queue::whereis::{self, plan_digest, Check};
use std::fs;
use std::process::{Command, Stdio};

/// How long one plan's `plan-refresh` may run; cut, its old goal is told as a fault instead.
const REFRESH_SECS: &str = "60"; // limit(fact): no p99 yet; one plan took 1.0s on an idle machine, 2027-01-01

/// What the last check saw: how many tasks were filed, each plan behind them with its digest, and the
/// faults that stood, each already told.
#[derive(Debug, Default, PartialEq)]
struct Mark {
    filed: usize,
    plans: Vec<(String, String)>,
    told: Vec<String>,
}

impl Mark {
    fn parse(text: &str) -> Mark {
        let mut m = Mark::default();
        for l in text.lines() {
            match l.split_once(' ') {
                Some(("filed", n)) => m.filed = n.parse().unwrap_or(0),
                Some(("plan", p)) => {
                    if let Some((at, path)) = p.split_once(' ') {
                        m.plans.push((path.to_string(), at.to_string()));
                    }
                }
                Some(("told", f)) => m.told.push(f.to_string()),
                _ => {}
            }
        }
        m
    }

    fn text(&self) -> String {
        let mut o = format!("filed {}\n", self.filed);
        for (path, at) in &self.plans {
            o.push_str(&format!("plan {at} {path}\n"));
        }
        for f in &self.told {
            o.push_str(&format!("told {f}\n"));
        }
        o
    }
}

// gate: hook-stop-placed
pub(super) fn run(stop: &mut Stop) -> Verdict {
    step(stop, &whereis::check_filed)
}

/// The step, with `check` the read of the board and the queue.
fn step(stop: &mut Stop, check: &dyn Fn(&[String]) -> Result<Check, String>) -> Verdict {
    let sid = stop.safe_sid()?.to_string();
    if !stop.attended || stop.held || stop.p.str_at("permission_mode") == "plan" {
        return None;
    }
    let log = match fs::read(&stop.at.events) {
        Ok(b) => b,
        Err(e) => {
            stop.note(&format!("placed: {}: {e}", stop.at.events.display()));
            return None;
        }
    };
    let names = whereis::filed_by(&String::from_utf8_lossy(&log), &sid);
    if names.is_empty() {
        return None;
    }
    let file = stop.at.placed.join(&sid);
    let was = Mark::parse(&fs::read_to_string(&file).unwrap_or_default());
    if was.filed == names.len() && was.plans.iter().all(|(p, at)| plan_digest(p) == *at) {
        return None;
    }
    let got = match mended(stop, &names, check) {
        Ok(got) => got,
        Err(e) => {
            // No mark, so the next Stop reads it again.
            stop.note(&format!("placed: not checked: {e}"));
            return None;
        }
    };
    let fresh: Vec<&String> = got.wrong.iter().filter(|f| !was.told.contains(f)).collect();
    let verdict = (!fresh.is_empty()).then(|| {
        let list: String = fresh.iter().map(|f| format!("\n- {f}")).collect();
        format!("placed: work this session filed, or another phase of a plan behind it, is not filed right, so it may never start or may start on the wrong words:{list}\nFix each one (agent-queue add --plan <plan> files a phase with no row and sets a row's gates), then run `kblab item where`, which exits 0 when nothing is wrong. If one is right as it stands, say so in one line with its row id and stop: each is told once.")
    });
    let mark = Mark {
        filed: names.len(),
        plans: got
            .plans
            .iter()
            .map(|p| (p.clone(), plan_digest(p)))
            .collect(),
        told: got.wrong.clone(),
    };
    let wrote = fs::create_dir_all(&stop.at.placed).and_then(|()| fs::write(&file, mark.text()));
    if let Err(e) = wrote {
        // Untold, since a block with no mark would come back on every Stop.
        stop.note(&format!("placed: cannot write {}: {e}", file.display()));
        return None;
    }
    prune(&stop.at.placed, |_| true, DAY * 30);
    verdict
}

/// The check, read again once `plan-refresh` rewrote the rows whose goal is an old plan line.
fn mended(
    stop: &mut Stop,
    names: &[String],
    check: &dyn Fn(&[String]) -> Result<Check, String>,
) -> Result<Check, String> {
    let got = check(names)?;
    if got.stale.is_empty() {
        return Ok(got);
    }
    for p in &got.stale {
        // A program of its own: its report goes to stdout, where this hook prints only its verdict.
        let mut c = Command::new("timeout");
        c.args([REFRESH_SECS, "agent-queue", "plan-refresh", p]);
        match fleet_base::output(c.stdin(Stdio::null())) {
            Ok(o) => {
                if o.status.code() == Some(124) {
                    stop.note(&format!(
                        "placed: plan-refresh {p}: cut after {REFRESH_SECS}s"
                    ));
                }
                for s in [&o.stdout, &o.stderr] {
                    let said = String::from_utf8_lossy(s);
                    if !said.trim().is_empty() {
                        stop.note(&format!("placed: {}", said.trim_end()));
                    }
                }
            }
            Err(e) => stop.note(&format!("placed: agent-queue plan-refresh: {e}")),
        }
    }
    check(names)
}

#[cfg(test)]
#[path = "placed_tests.rs"]
mod tests;
