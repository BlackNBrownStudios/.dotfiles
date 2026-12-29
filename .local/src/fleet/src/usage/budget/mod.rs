//! agent-usage budget: what the fleet pays this month, one line per bill, and what each fee carries.
//! (The per-call budget of an agentctl lane is another concern: `crate::budget`.)
//!
//! The ledger ($BUDGET_LEDGER, default ~/.config/agentctl/budget, private) lists every bill as
//! `name kind usd_month [ref=...]`. Each kind has exactly one reader ([`read`]), and the cap or
//! price comes from the system that bills it wherever that system says it:
//!   subscription  a flat monthly fee, the only number the ledger holds. ref is a claude-acct account
//!                 (its list-price work is the sum of the daily token-usage snapshots), `codex`, or a
//!                 gateway key source with no list-price work of its own (go, nim, ocfree). An unpriced
//!                 one (`?`) still carries its list-price work.
//!   litellm       a gateway team (ref = the claude-acct account, default the line's name) as claude-acct
//!                 publishes it to Prometheus (claude_account_usd_used, _usd_budget, _resets_timestamp_seconds),
//!                 the one reader of the gateway's spend; a stale claude-acct textfile makes the line unread,
//!                 and a budget window that does not reset on the 1st is named on the line.
//!   github        org billing (ref = the org): net month-to-date spend on every product; the cap is the
//!                 sum of the product budgets, and each capped product is kept on the line for `check`.
//!   aws           AWS Budgets through the aws CLI (ref = the CLI profile): the monthly USD cost budget the
//!                 line names (account=, budget=), its limit the cap and AWS's own forecast the projection.
//!   digitalocean  month-to-date usage from doctl; there is no cap.
//! usd_month is `-` on a metered line (its system holds the cap) and `?` on a bill whose price is not known.
//! A reader that fails makes its line `unread`, and an unknown price makes it `unpriced`: both leave the
//! total partial and are never counted as $0. Subscription fees count whole in the month they are paid.
//!
//! Options after the price: ref= (above), paid_by= (someone else pays this bill: the text lists it, and it
//! is left out of our totals, the split, `check` and the hub's Budget tab; the hub shows the Lazer pool in
//! Limits), project= and lane= (where a metered bill's cash goes in the split; by default project
//! `unattributed` and lane the kind; github splits by repo, through the project-map name index), renews=
//! (the day of the month a subscription charges, from its receipt; `renews_on` is the next such date, today
//! included, the last day of a shorter month, and the text prints `?` for a fee of ours with no day).
//!
//! The split: each subscription's fee goes to projects and lanes by its account's share of this month's
//! list-price work (the snapshots' fleet_cost.by_session: account, project, origin as the lane); a session
//! with no project, or an account with no work, goes to `unattributed`. by_project and by_lane each sum to
//! total.spent exactly. `--write` keeps the budget as $BUDGET_JSON, default budget.json in the synced agent
//! store `budget`: the fleet-budget runner runs it on the tools lease holder, the one machine with the aws
//! and doctl logins, and every machine reads the same file (the watch, the Costs tab on the fleet holder),
//! and under agentctl it declares the runner's outcome. `check` reads it and exits 1 (the
//! fleet-budget-pace watch) on a file older than 2h, or on any of [`doc::reasons`], which the file also
//! carries as `needs` for the Costs tab: a capped metered line or product over pace (spend over cap *
//! elapsed share + $15, or over 90% of the cap), a metered line whose month projection (AWS's own forecast
//! on aws) passes its cap, or a line unread for 24h (unread_since is carried over from the previous file,
//! the only record of how long a reader has failed).

mod doc;
mod ledger;
mod read;
mod show;

use std::path::PathBuf;

use crate::json::{self, Value};

const UNATTRIBUTED: &str = "unattributed";
/// hub-core fleet_cost::STALE_SECS; the fleet-budget runner writes every 30 minutes.
const FILE_STALE_SECS: i64 = 2 * 3600; // mechanism: four missed passes of the 30-minute runner
const BUDGET_USAGE: &str = "usage: agent-usage budget [-h] [--json] [--write] [{check}]";
const BUDGET_HELP: &str = "\
usage: agent-usage budget [-h] [--json] [--write] [{check}]

what the fleet pays this month, one line per bill, and what each fee carries

  check       exit 1 when $BUDGET_JSON needs a look
  --json      the budget as JSON
  --write     keep the budget as $BUDGET_JSON (the fleet-budget runner)
";

fn round_to(x: f64, places: usize) -> f64 {
    format!("{x:.places$}").parse().unwrap_or(x)
}

/// Cents, as the file keeps every dollar figure.
fn r2(x: f64) -> f64 {
    round_to(x, 2)
}

/// The budget's clock: an instant and the UTC offset its dates are read in, `$BUDGET_NOW`'s own
/// when it is set, else this machine's.
pub(super) struct Now {
    epoch: i64,
    off: i64,
}

impl Now {
    fn from_env() -> Result<Now, String> {
        match crate::var("BUDGET_NOW") {
            s if s.is_empty() => {
                let epoch = agent_core::now();
                Ok(Now {
                    epoch,
                    off: crate::clock::gmtoff(epoch),
                })
            }
            s => Now::at(&s).ok_or_else(|| {
                format!("agent-usage budget: BUDGET_NOW={s} is not YYYY-MM-DDTHH:MM:SS[+HH:MM]")
            }),
        }
    }

    fn at(s: &str) -> Option<Now> {
        let epoch = crate::clock::iso_epoch(s)?;
        let zone = s.trim().get(19..).unwrap_or("");
        let off = match zone {
            "" => crate::clock::gmtoff(epoch),
            "Z" => 0,
            z => {
                let digits: String = z[1..].chars().filter(|c| *c != ':').collect();
                let v: i64 = digits.parse().ok()?;
                let secs = (v / 100) * 3600 + (v % 100) * 60;
                if z.starts_with('-') {
                    -secs
                } else {
                    secs
                }
            }
        };
        Some(Now { epoch, off })
    }

    /// Seconds since the epoch on the wall clock of this offset.
    fn wall(&self) -> i64 {
        self.epoch + self.off
    }

    fn date(&self) -> (i64, i64, i64) {
        civil(self.wall().div_euclid(86_400))
    }

    fn days_in_month(&self) -> i64 {
        let (y, m, _) = self.date();
        month_len(y, m)
    }

    /// The month's elapsed share, from at least one day: a few hours of a new month would
    /// multiply any carried-over usage by hundreds.
    fn frac(&self) -> f64 {
        let (y, m, _) = self.date();
        let start = agent_core::days_from_civil(y, m, 1) * 86_400;
        ((self.wall() - start) as f64 / 86_400.0).max(1.0) / self.days_in_month() as f64
    }

    /// `YYYY-MM-DDTHH:MM:SS+HH:MM`.
    fn iso(&self) -> String {
        let wall = self.wall();
        let (y, m, d) = civil(wall.div_euclid(86_400));
        let s = wall.rem_euclid(86_400);
        let sign = if self.off < 0 { '-' } else { '+' };
        let o = self.off.abs();
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
            s / 3600,
            s / 60 % 60,
            s % 60,
            o / 3600,
            o / 60 % 60
        )
    }

    /// The first charge date on or after today for a plan charged on this day of the month, the
    /// last day of a shorter month.
    fn next_renewal(&self, day: u32) -> String {
        let (y, m, d) = self.date();
        let charge = |y: i64, m: i64| (y, m, i64::from(day).min(month_len(y, m)));
        let due = charge(y, m);
        let (y, m, d) = if due.2 >= d {
            due
        } else {
            charge(y + m / 12, m % 12 + 1)
        };
        format!("{y:04}-{m:02}-{d:02}")
    }
}

/// (year, month, day) of a day number.
fn civil(n: i64) -> (i64, i64, i64) {
    let s = crate::clock::day_of(n);
    let p = |r: std::ops::Range<usize>| s[r].parse().unwrap_or(0);
    (p(0..4), p(5..7), p(8..10))
}

fn month_len(y: i64, m: i64) -> i64 {
    agent_core::days_from_civil(y + m / 12, m % 12 + 1, 1) - agent_core::days_from_civil(y, m, 1)
}

/// Where `check` reads the budget and `--json` carries unread_since from.
fn budget_json() -> PathBuf {
    match crate::var("BUDGET_JSON") {
        s if s.is_empty() => agent_core::store::path("budget").join("budget.json"),
        s => PathBuf::from(s),
    }
}

/// Where `--write` keeps it: the same file, resolved as the store's writer.
fn write_path() -> Result<PathBuf, String> {
    match crate::var("BUDGET_JSON") {
        s if s.is_empty() => agent_core::store_write_dir!("budget")
            .map(|d| d.join("budget.json"))
            .map_err(|e| format!("agent-usage budget: {e:#}")),
        s => Ok(PathBuf::from(s)),
    }
}

fn ledger_path() -> PathBuf {
    match crate::var("BUDGET_LEDGER") {
        s if s.is_empty() => PathBuf::from(crate::var("HOME")).join(".config/agentctl/budget"),
        s => PathBuf::from(s),
    }
}

/// The snapshot key a claude-acct account's work is recorded under: its config dir's basename
/// without the dot, `claude` for the default account; any other ref is its own key.
fn payer_keys() -> impl Fn(&str) -> String {
    let accounts: Vec<(String, String)> = agent_core::account::load()
        .into_iter()
        .map(|a| {
            let key = match a.dir.trim_end_matches('/') {
                "" => "claude".to_string(),
                dir => dir
                    .rsplit('/')
                    .next()
                    .unwrap_or(dir)
                    .trim_start_matches('.')
                    .to_string(),
            };
            (a.name, key)
        })
        .collect();
    move |reference: &str| {
        accounts
            .iter()
            .rev()
            .find(|(name, _)| name == reference)
            .map_or_else(|| reference.to_string(), |(_, key)| key.clone())
    }
}

/// A repository's project, through the project-map name index; an unknown repo is its bare name.
fn project_names() -> impl Fn(&str) -> String {
    let path = match crate::var("PROJECT_MAP") {
        s if s.is_empty() => project_map::map_path(),
        s => PathBuf::from(s),
    };
    let registry =
        project_map::Registry::from_path(&path).or_else(|| project_map::Registry::parse("{}"));
    move |repo: &str| match &registry {
        Some(r) => r.canonical(repo),
        None => repo.trim_start_matches('.').to_string(),
    }
}

fn read_json(path: &std::path::Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    json::parse(&text).ok_or_else(|| "not JSON".to_string())
}

/// The budget document for `now`, read fresh from every bill's system.
fn budget(now: &Now) -> Result<Value, String> {
    let ledger = ledger_path();
    if !ledger.exists() {
        return Err(format!(
            "agent-usage budget: no ledger at {} (set BUDGET_LEDGER)",
            ledger.display()
        ));
    }
    let bills = ledger::read(&ledger)?;
    let work = doc::list_work(
        &agent_core::store::env_dir("TOKENS_DIR", "token-usage"),
        now,
    );
    let payer = payer_keys();
    let cx = read::Ctx {
        frac: now.frac(),
        work: &work.by,
        month: (now.date().0, now.date().1),
        prom_at: agent_core::now(),
        payer: &payer,
    };
    let mut lines: Vec<read::Line> = bills.iter().map(|b| read::read_bill(b, &cx)).collect();
    doc::carry_unread(&mut lines, read_json(&budget_json()).ok().as_ref(), now);
    let cells = doc::split(&lines, &work, &payer, &project_names());
    Ok(doc::document(&lines, &work, &cells, now))
}

/// Why the budget file needs a look; empty when it does not.
fn check(now: &Now) -> Vec<String> {
    let path = budget_json();
    let d = match read_json(&path) {
        Ok(d) => d,
        Err(e) => return vec![format!("no readable {}: {e}", path.display())],
    };
    if d.at("schema").as_f64() != Some(doc::SCHEMA) {
        return vec![format!(
            "{} is not schema 2 (written by an older agent-usage budget?)",
            path.display()
        )];
    }
    let age = now.epoch - d.at("as_of_epoch").as_f64().unwrap_or(0.0) as i64;
    if age > FILE_STALE_SECS {
        let base = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return vec![format!(
            "{base} is {:.1}h old (the fleet-budget runner, on the tools lease holder)",
            age as f64 / 3600.0
        )];
    }
    doc::reasons(&d, now)
}

/// Keep `d` through a temp file renamed over it, so a reader or a store sync never sees half a file.
fn write(d: &Value) -> Result<PathBuf, String> {
    let path = write_path()?;
    let fail = |e: std::io::Error| format!("agent-usage budget: {}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    agent_core::files::replace_mode(&path, d.to_json().as_bytes(), 0o644).map_err(fail)?;
    Ok(path)
}

#[derive(Default)]
struct Opts {
    check: bool,
    json: bool,
    write: bool,
}

/// The verb's arguments, as argparse with no abbreviations reads them: `-h` is `Ok(None)`.
fn opts(args: &[String]) -> Result<Option<Opts>, String> {
    let mut o = Opts::default();
    for a in args {
        match a.as_str() {
            "-h" | "--help" => return Ok(None),
            "--json" => o.json = true,
            "--write" => o.write = true,
            "check" if !o.check => o.check = true,
            a if a.starts_with('-') || o.check => {
                return Err(format!("unrecognized arguments: {a}"))
            }
            a => {
                return Err(format!(
                    "argument action: invalid choice: '{a}' (choose from 'check')"
                ))
            }
        }
    }
    if o.check && o.json {
        return Err("check prints its reasons as text; --json is for the budget itself".into());
    }
    if o.check && o.write {
        return Err("check reads the file; --write is for the budget itself".into());
    }
    Ok(Some(o))
}

/// `agent-usage budget [--json] [--write] | budget check`.
pub fn run(args: &[String]) -> i32 {
    // --write is the fleet-budget runner's pass: it declares its outcome, or agentctl reads the run as STALLED.
    let runner = args.iter().any(|a| a == "--write") && args.first().is_none_or(|a| a != "check");
    let o = match opts(args) {
        Ok(Some(o)) => o,
        Ok(None) => return super::put(BUDGET_HELP),
        Err(why) => {
            eprintln!("{BUDGET_USAGE}\nagent-usage budget: error: {why}");
            if runner {
                outcome("FAILED", &format!("agent-usage budget: error: {why}"));
            }
            return 2;
        }
    };
    let now = match Now::from_env() {
        Ok(now) => now,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    if o.check {
        return run_check(&now);
    }
    let made = budget(&now).and_then(|d| render(&d, &o));
    match made {
        Ok(out) => {
            if runner {
                let words = if o.json {
                    "wrote budget.json"
                } else {
                    out.trim_end()
                };
                outcome("WORKED", words);
            }
            super::put(&out)
        }
        Err(e) => {
            eprintln!("{e}");
            if runner {
                outcome("FAILED", &e);
            }
            1
        }
    }
}

/// `budget check`: each reason a line, or "budget on pace"; exit 1 on any reason.
fn run_check(now: &Now) -> i32 {
    let why = check(now);
    let text = if why.is_empty() {
        "budget on pace".to_string()
    } else {
        why.join("\n")
    };
    let rc = super::put(&format!("{text}\n"));
    if why.is_empty() {
        rc
    } else {
        1
    }
}

/// What a built budget prints: its JSON, the path `--write` kept, or the table.
fn render(d: &Value, o: &Opts) -> Result<String, String> {
    let wrote = if o.write { Some(write(d)?) } else { None };
    Ok(match (o.json, wrote) {
        (true, _) => format!("{}\n", d.to_json()),
        (false, Some(path)) => format!(
            "wrote {}: {} needs\n",
            path.display(),
            d.at("needs").items().len()
        ),
        (false, None) => show::text(d),
    })
}

/// The runner's verdict, under agentctl only ($AGENTCTL_NAME set).
fn outcome(verdict: &str, words: &str) {
    let env = crate::proof::Env::from_env();
    if !env.name.is_empty() {
        crate::proof::outcome(&env, &env.name, verdict, words, &[]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_keeps_its_offset_for_dates_and_its_iso() {
        let n = Now::at("2026-11-11T00:00:00-08:00").unwrap();
        assert_eq!(n.date(), (2026, 11, 11));
        assert_eq!(n.iso(), "2026-11-11T00:00:00-08:00");
        assert_eq!(n.days_in_month(), 30);
        assert!((n.frac() - 1.0 / 3.0).abs() < 1e-9);
        // the same instant in UTC is already the 11th at 08:00
        assert_eq!(
            Now::at("2026-11-11T08:00:00Z").unwrap().iso(),
            "2026-11-11T08:00:00+00:00"
        );
    }

    #[test]
    fn the_first_hours_of_a_month_pace_from_one_day() {
        let n = Now::at("2026-12-01T03:00:00+00:00").unwrap();
        assert!((n.frac() - 1.0 / 31.0).abs() < 1e-9);
    }

    #[test]
    fn renews_is_the_next_charge_date_today_included_and_a_short_months_last_day() {
        for (now, day, want) in [
            ("2026-11-11", 26, "2026-11-26"),
            ("2026-11-11", 11, "2026-11-11"),
            ("2026-11-11", 3, "2026-12-03"),
            ("2026-12-26", 6, "2027-01-06"),
            ("2026-11-11", 31, "2026-11-30"),
            ("2027-01-31", 30, "2027-02-28"),
        ] {
            let n = Now::at(&format!("{now}T12:00:00-08:00")).unwrap();
            assert_eq!(n.next_renewal(day), want, "{now} {day}");
        }
    }

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn check_refuses_json_and_write_and_no_flag_is_abbreviated() {
        assert!(opts(&v(&["check"])).unwrap().unwrap().check);
        assert!(opts(&v(&["--json", "--write"])).is_ok());
        for bad in [
            &["check", "--json"][..],
            &["check", "--write"],
            &["--wri"],
            &["show"],
            &["check", "check"],
        ] {
            assert!(opts(&v(bad)).is_err(), "{bad:?}");
        }
        assert!(opts(&v(&["-h"])).unwrap().is_none());
    }
}
