//! `fleet-node drill lease-page [--lease NAME] [--dry-run]`: prove the holder-down page live. A holder that
//! stops renewing a pinned lease is paged urgent from this machine within the budget (7 min), and its next
//! renew clears the page. It was the bash program `fleet-lease-page-drill`.
//!
//! It never touches the fleet or tools lease, so any peer runs it, an agent session included. It drills a
//! scratch pinned lease (default `drill`: the branch lease/drill on both store remotes, through
//! FLEET_LEASE_NAMES and FLEET_LEASE_PINNED) held by a scratch holder, drill-holder, whose renews run here
//! from a scratch store dir, so its lock and records stay out of the real store. This machine's renews of
//! the scratch lease run against the real store, as its fleet-lease.timer would run them.
//!   1. A heads-up page says the urgent drill page follows, so it never reaches the phone as a surprise.
//!   2. drill-holder takes the scratch lease once, then stops renewing.
//!   3. This machine renews the scratch lease on the timer's cadence until fleet-lease pages urgent. PASS
//!      when the page is in agent-notify's ledger within the budget of drill-holder's renew.
//!   4. drill-holder renews once more, and this machine's next renew must clear the page.
//!
//! Any exit after the scratch dir exists runs the clear path (the guard's Drop): the holder and this
//! machine renew once more if a page is up, the heads-up card is cleared and the scratch dir removed.
//! Design: the plan pasted-content-id-6936-still-missing-golden-lecun, P2; runbook
//! docs/operations/fleet-failover.md.

use super::{secs, sleep_s};
use crate::ask::sys::{run as sh, Opt, Ran};
use crate::node::Ctx;
use fleet_base::json::{self, Value};
use std::path::PathBuf;

const USAGE: &str = "usage: fleet-node drill lease-page [--lease NAME] [--dry-run]";

const HELP: &str = include_str!("lease_page.txt");

const HOLDER: &str = "drill-holder";
/// The target: fleet-lease's TTL 300 s, its 60 s grace, and one renew (its LAPSE_PAGE_S comment).
const BUDGET_S: i64 = 420; // mechanism: the sum of fleet-lease's TTL_S, LAPSE_PAGE_S and the timer's cadence, the 7 min the page promises
/// No timer renews the scratch lease and no event says it lapsed, so one loop renews it at
/// fleet-lease.timer's cadence, bounded by the budget.
const RENEW_S: i64 = 60; // mechanism: fleet-lease.timer's OnUnitActiveSec, which the drill stands in for
/// Each run names only the scratch lease; the tools textfile list names none, so unpublish (which removes a
/// non-fleet lease's textfiles off its holder) never removes a real one here.
const NO_TEXTFILES: &str = "fleet-lease-page-drill.none";

/// fleet-lease reads a lease name as [a-z-] (lease_of).
fn lease_name_ok(l: &str) -> bool {
    !l.is_empty() && l.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
}

/// The scratch lease and the two machines that renew it, and what an exit must undo.
struct Run {
    lease: String,
    lease_bin: String,
    notify: String,
    scratch: PathBuf,
    /// False while a page is up: an exit then runs the real clear path once more.
    cleared: bool,
}

impl Run {
    fn lease_run(&self, args: &[&str], holder: bool) -> Ran {
        let scratch = self.scratch.display().to_string();
        let mut env: Vec<(&str, &str)> = vec![
            ("FLEET_LEASE_NAMES", self.lease.as_str()),
            ("FLEET_LEASE_PINNED", self.lease.as_str()),
            ("FLEET_LEASE_TOOLS_TEXTFILES", NO_TEXTFILES),
        ];
        if holder {
            env.push(("AGENT_STORE_DIR", scratch.as_str()));
            env.push(("FLEET_HOST", HOLDER));
        }
        let mut w = vec![self.lease_bin.as_str()];
        w.extend_from_slice(args);
        let mut o = Opt::quiet();
        (o.capture_err, o.env) = (true, &env);
        sh(&w, &o)
    }

    /// fleet-lease run as the scratch holder, from the scratch store.
    fn on_holder(&self, args: &[&str]) -> Ran {
        self.lease_run(args, true)
    }

    /// This machine's renew of the scratch lease, everything it said (`2>&1`).
    fn on_me_renew(&self) -> String {
        let r = self.lease_run(&["renew"], false);
        format!("{}{}", r.out, r.err)
            .trim_end_matches('\n')
            .to_string()
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.cleared {
            self.on_holder(&["renew"]);
            self.on_me_renew();
        }
        let key = format!("fleet-lease-drill:{}", self.lease);
        sh(&[&self.notify, "clear", "-d", &key], &Opt::silent());
        let _ = std::fs::remove_dir_all(&self.scratch);
    }
}

/// One result line; a FAIL is the drill's exit 1.
fn fail(msg: &str) -> i32 {
    crate::out_line(&format!("FAIL: {msg}"));
    1
}

/// (holder, expires) the first reached remote of `status --json` names: `-` for no holder, 0 for no expiry.
fn holder_expiry(v: &Value) -> (String, i64) {
    let items = v.at("remotes").items();
    let Some(r) = items.iter().find(|r| r.at("reached").truthy()) else {
        return ("-".to_string(), 0);
    };
    let h = r.at("holder");
    let holder = if h.truthy() {
        h.text()
    } else {
        "-".to_string()
    };
    (holder, r.at("expires").as_f64().map_or(0, |n| n as i64))
}

/// The last ledger line (`agent-notify list`) that is an urgent page titled `title`, cut to its first
/// three fields.
fn ledger_line(list: &str, title: &str) -> Option<String> {
    list.lines()
        .rev()
        .find(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            f.get(1) == Some(&"urgent") && f.get(2) == Some(&title)
        })
        .map(|l| l.split('\t').take(3).collect::<Vec<_>>().join("\t"))
}

/// `command -v <prog>`: a path names itself when executable, a bare name is looked up on PATH.
fn found(prog: &str) -> bool {
    if prog.contains('/') {
        agent_core::paths::executable(std::path::Path::new(prog))
    } else {
        crate::which(prog).is_some()
    }
}

/// STORE_PRIMARY_URL and STORE_BACKUP_URL joined, as store-remote.sh's load_conf reads them: empty
/// when the conf cannot be read.
fn store_urls(conf: &str) -> String {
    let text = std::fs::read_to_string(conf).unwrap_or_default();
    let get = |k| agent_core::forge::remote::conf_value(&text, k).unwrap_or_default();
    get("STORE_PRIMARY_URL") + &get("STORE_BACKUP_URL")
}

/// A fresh scratch dir under TMPDIR, made a peer clone so the holder's renew reads as one.
fn scratch_dir() -> Option<PathBuf> {
    let base = crate::env_set("TMPDIR").unwrap_or_else(|| "/tmp".to_string());
    let d = PathBuf::from(base).join(format!(
        "fleet-lease-page-drill.{}.{}",
        std::process::id(),
        fleet_base::clock::nanos()
    ));
    std::fs::create_dir(&d).ok()?;
    std::fs::create_dir_all(d.join(".sync")).ok()?;
    std::fs::write(d.join(".sync/peer"), "joined\n").ok()?;
    Some(d)
}

/// The drill's exit code: 0 when the page fired and cleared (or the dry run's preconditions held), 1 on a
/// FAIL, 2 on a usage error.
pub(super) fn run(c: &Ctx, args: &[String]) -> i32 {
    let (val, dry) = match super::flags(args, "--lease", HELP, USAGE) {
        Ok(f) => f,
        Err(code) => return code,
    };
    let lease = val.unwrap_or_else(|| "drill".to_string());
    let me = c.me.clone();
    // The sibling fleet-lease, so a run from a worktree drills the worktree's code (tests point it at a stub).
    let lease_bin = crate::var_or("FLEET_LEASE_BIN", &c.bin("fleet-lease"));
    // fleet-lease's own notifier variable, so the drill reads the ledger of the notifier that paged.
    let notify = crate::var_or("FLEET_LEASE_NOTIFY", "agent-notify");
    if let Err(code) = preconditions(c, &lease, &lease_bin, &notify) {
        return code;
    }
    crate::out_line(&format!(
        "PASS: preconditions: {me} renews the scratch pinned lease {lease} against drill-holder"
    ));
    if dry {
        crate::out_line("DONE: dry run, nothing paged or written");
        return 0;
    }
    let Some(scratch) = scratch_dir() else {
        return fail("no scratch dir");
    };
    let mut r = Run {
        lease,
        lease_bin,
        notify,
        scratch,
        cleared: true,
    };
    drill(&mut r, &me).err().unwrap_or(0)
}

/// Err(1) when the drill cannot run here: a real or bad lease name, no fleet-lease or notifier, no
/// peer clone, or no store remote for the scratch holder.
fn preconditions(c: &Ctx, lease: &str, lease_bin: &str, notify: &str) -> Result<(), i32> {
    let me = c.me.as_str();
    if !lease_name_ok(lease) {
        return Err(fail(&format!(
            "a lease name is lower-case letters and dashes: {lease}"
        )));
    }
    if lease == "fleet" || lease == "tools" {
        return Err(fail(&format!(
            "the drill never touches the {lease} lease: name a scratch one"
        )));
    }
    if me == HOLDER {
        return Err(fail(&format!(
            "this machine is named {HOLDER}, the scratch holder's name"
        )));
    }
    if !agent_core::paths::executable(std::path::Path::new(lease_bin)) {
        return Err(fail(&format!("no fleet-lease at {lease_bin}")));
    }
    if !found(notify) {
        return Err(fail(&format!(
            "no agent-notify at {notify}: the page has nowhere to go"
        )));
    }
    // renew pages only on a peer clone of the store; any other machine runs none of it.
    let root = agent_core::store::root();
    if !root.join(".sync/peer").is_file() {
        return Err(fail(&format!(
            "{} is not a peer clone of the store (store-sync join), so its renew never pages",
            root.display()
        )));
    }
    // The scratch holder has no store clone, so fleet-lease finds the remotes only in store.env (url_of).
    let conf = std::env::var("CONF").unwrap_or_else(|_| {
        crate::var_or(
            "STORE_SYNC_CONF",
            &c.under_home(".config/agentctl/store.env"),
        )
    });
    if store_urls(&conf).is_empty() {
        return Err(fail(&format!(
            "{conf} names no store remote, so the scratch holder, which has no store clone to read one from, cannot take the lease"
        )));
    }
    Ok(())
}

/// The page fires on the scratch lease within budget and clears when the holder comes back.
fn drill(r: &mut Run, me: &str) -> Result<(), i32> {
    let (lease, notify) = (r.lease.clone(), r.notify.clone());
    let title = format!("Fleet lease holder down: {HOLDER}");
    let body = format!(
        "Drill from {me}, no action needed. An urgent page '{title}' follows within {} min and clears itself; it drills the scratch lease {lease} and leaves the fleet lease alone.",
        BUDGET_S / 60
    );
    let card = format!("fleet-lease-drill:{lease}");
    let head = "Drill: an urgent lease page follows";
    sh(
        &[&notify, "-p", "high", "-d", &card, "-t", head, &body],
        &Opt::silent(),
    );
    let start = agent_core::now();
    let renewed = holder_takes(r, start)?;
    let took = wait_page(r, renewed)?;
    let since = format!("@{}", start - 1);
    let list = sh(&[&notify, "list", "--since", &since], &Opt::quiet()).out;
    let Some(line) = ledger_line(&list, &title) else {
        return Err(fail(&format!(
            "fleet-lease said it paged, but agent-notify's ledger has no urgent '{title}' since the drill began"
        )));
    };
    crate::out_line(&format!(
        "PASS: {me} paged urgent {took} s after {HOLDER}'s last renew (budget {BUDGET_S} s): {line}"
    ));
    // 4. The holder comes back; the next renew here clears the page.
    r.on_holder(&["renew"]);
    let out = r.on_me_renew();
    if !out.contains(&format!("cleared the holder-down page: {HOLDER}")) {
        let said = crate::text::or_none(&out);
        return Err(fail(&format!(
            "{HOLDER} renewed, but the next renew did not clear the page: {said}"
        )));
    }
    r.cleared = true;
    crate::out_line(&format!(
        "PASS: {HOLDER} renewed and {me}'s next renew cleared the page (fleet-lease-lapsed:{lease})"
    ));
    crate::out_line(&format!(
        "DONE: the holder-down page fired and cleared on the scratch lease {lease}"
    ));
    Ok(())
}

/// 2. The holder takes the lease, and origin must name it live before anything waits on its lapse;
/// Ok is when it renewed.
fn holder_takes(r: &Run, start: i64) -> Result<i64, i32> {
    let lease = &r.lease;
    r.on_holder(&["renew"]);
    let st = r.on_holder(&["status", "--json", "--lease", lease]);
    let (h, e) = json::parse(&st.out).map_or((String::new(), 0), |v| holder_expiry(&v));
    if h != HOLDER || e <= start {
        let shown = if h.is_empty() { "none" } else { h.as_str() };
        return Err(fail(&format!(
            "{HOLDER} did not take the {lease} lease (the store reads holder {shown}): FLEET_LEASE_NAMES={lease} fleet-lease status --lease {lease}"
        )));
    }
    crate::out_line(&format!(
        "PASS: {HOLDER} holds the {lease} lease until {} and stops renewing it",
        fleet_base::clock::local_clock_s(e)
    ));
    Ok(agent_core::now())
}

/// 3. This machine renews on the timer's cadence until it pages; Ok is the seconds that took.
fn wait_page(r: &mut Run, renewed: i64) -> Result<i64, i32> {
    let renew_s = secs("DRILL_RENEW_S", RENEW_S);
    let max_renews = secs("DRILL_MAX_RENEWS", BUDGET_S / renew_s.max(1));
    let (mut paged, mut out) = (0, String::new());
    for k in 1..=max_renews {
        sleep_s(renewed + k * renew_s - agent_core::now());
        out = r.on_me_renew();
        if out.contains(&format!("paged urgent: {HOLDER}")) {
            paged = agent_core::now();
            r.cleared = false;
            break;
        }
    }
    if paged == 0 {
        let said = crate::text::or_none(&out);
        return Err(fail(&format!(
            "no page after {max_renews} renews ({} s); the last renew said: {said}",
            max_renews * renew_s
        )));
    }
    let took = paged - renewed;
    if took > BUDGET_S {
        return Err(fail(&format!(
            "paged {took} s after {HOLDER}'s renew, past the {BUDGET_S} s budget"
        )));
    }
    Ok(took)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lease_names_are_lower_case_and_dashes() {
        assert!(lease_name_ok("drill"));
        assert!(lease_name_ok("my-drill"));
        assert!(!lease_name_ok(""));
        assert!(!lease_name_ok("Drill"));
        assert!(!lease_name_ok("drill2"));
    }

    #[test]
    fn holder_expiry_reads_the_first_reached_remote() {
        let v = json::parse(r#"{"remotes":[{"reached":false,"holder":"x","expires":9},{"reached":true,"holder":"drill-holder","expires":1800000000}]}"#).unwrap();
        assert_eq!(
            holder_expiry(&v),
            ("drill-holder".to_string(), 1_800_000_000)
        );
        let none = json::parse(r#"{"remotes":[{"reached":true,"holder":null}]}"#).unwrap();
        assert_eq!(holder_expiry(&none), ("-".to_string(), 0));
    }

    #[test]
    fn ledger_line_is_the_last_urgent_page_of_that_title() {
        let t = "Fleet lease holder down: drill-holder";
        let list = format!("a\thigh\t{t}\tb\nb\turgent\tother\tb\nc\turgent\t{t}\tbody\n");
        assert_eq!(ledger_line(&list, t), Some(format!("c\turgent\t{t}")));
        assert_eq!(ledger_line("x\turgent\tother\n", t), None);
    }
}
