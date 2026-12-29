//! One reader per kind: each line's cap, spend and month projection from the system that bills it.
//! A reader that fails leaves the line `unread` with its reason as the note, never at $0.

use std::collections::BTreeMap;
use std::process::{Command, Stdio};

use super::ledger::{Bill, Fee};
use super::{r2, UNATTRIBUTED};
use crate::json::{self, Value};

/// Seconds per reader; each is one HTTP call or two.
const READ_TIMEOUT: &str = "30";
/// The textfile claude-acct writes goes stale after this; hub-core burn::STALE_AFTER_SECS reads the same file.
const CLAUDE_ACCT_STALE_SECS: f64 = 3600.0; // mechanism: hub-core burn::STALE_AFTER_SECS for the same file
/// A guard on a hung store, not a tuning; measured: 0.7s max over two 7d-window VictoriaMetrics reads (2026-12-15).
const PROM_TIMEOUT: &str = "40";

/// A bill as read: the ledger line plus what its system said.
#[derive(Debug, Clone)]
pub(super) struct Line {
    pub bill: Bill,
    pub cap: Option<f64>,
    pub spent: Option<f64>,
    pub projected: Option<f64>,
    pub list_usd: Option<f64>,
    pub status: &'static str,
    pub note: String,
    /// A budget window that does not reset on the 1st: its pace is not the calendar's.
    pub off_calendar: bool,
    /// Each capped product of a github line: (product, cap, spent).
    pub products: Vec<(String, f64, f64)>,
    /// A github line's spend per repository, in the order the bill lists them.
    pub by_repo: Vec<(String, f64)>,
    pub unread_since: Option<String>,
}

impl Line {
    /// A line in our cash: read, priced, and paid by us.
    pub fn counted(&self) -> bool {
        self.spent.is_some() && self.bill.paid_by.is_none()
    }
}

/// What a reader needs beyond the bill: the month's elapsed share, the list-price work per payer
/// key, the month, and the real time a Prometheus query is asked at.
pub(super) struct Ctx<'a> {
    pub frac: f64,
    pub work: &'a [(String, f64)],
    pub month: (i64, i64),
    pub prom_at: i64,
    pub payer: &'a dyn Fn(&str) -> String,
}

fn pace(spent: f64, frac: f64) -> f64 {
    if frac > 0.0 {
        spent / frac
    } else {
        spent
    }
}

/// The month ends at the higher of cap and spend once the system refuses calls past its cap.
fn capped(p: f64, cap: f64, spent: f64) -> f64 {
    p.min(cap.max(spent))
}

pub(super) fn read_bill(b: &Bill, cx: &Ctx) -> Line {
    let mut line = Line {
        bill: b.clone(),
        cap: None,
        spent: None,
        projected: None,
        list_usd: None,
        status: "ok",
        note: String::new(),
        off_calendar: false,
        products: Vec::new(),
        by_repo: Vec::new(),
        unread_since: None,
    };
    let got = match b.kind.as_str() {
        "subscription" => {
            let key = (cx.payer)(&b.reference);
            line.list_usd = cx.work.iter().find(|(k, _)| *k == key).map(|(_, v)| r2(*v));
            match b.fee {
                Fee::Usd(fee) => {
                    (line.cap, line.spent, line.projected) = (Some(fee), Some(fee), Some(fee));
                    Ok(())
                }
                Fee::Metered | Fee::Unknown => {
                    line.status = "unpriced";
                    return line;
                }
            }
        }
        "litellm" => litellm(&mut line, cx),
        "github" => github(&mut line, cx),
        "aws" => aws(&mut line, cx),
        "digitalocean" => digitalocean(&mut line, cx),
        _ => Ok(()),
    };
    if let Err(note) = got {
        line.status = "unread";
        line.note = note;
        (line.cap, line.spent, line.projected) = (None, None, None);
        line.products.clear();
        line.by_repo.clear();
        line.off_calendar = false;
        return line;
    }
    if let (Some(cap), Some(spent)) = (line.cap, line.spent) {
        if spent > cap {
            line.status = "over";
            let past = format!("past its {} cap", super::show::money(Some(cap)));
            line.note = if line.note.is_empty() {
                past
            } else {
                format!("{past}; {}", line.note)
            };
        }
    }
    line.cap = line.cap.map(r2);
    line.spent = line.spent.map(r2);
    line.projected = line.projected.map(r2);
    line
}

/// A gateway team's spend, budget and reset as claude-acct publishes them, in one query; the
/// textfile's age rides along, so a stopped claude-acct timer is unread, not a frozen number.
fn litellm(line: &mut Line, cx: &Ctx) -> Result<(), String> {
    let reference = &line.bill.reference;
    let q = format!(
        "{{__name__=~\"claude_account_(usd_used|usd_budget|resets_timestamp_seconds)\",account=\"{reference}\"}} or label_replace(max(time() - node_textfile_mtime_seconds{{file=~\".*claude_acct.prom\"}}), \"__name__\", \"claude_account_textfile_age_seconds\", \"\", \"\")"
    );
    let unanswered = || format!("Prometheus did not answer: {}", json::head(&q, 60));
    let body = agent_core::prom::q_for(&q, Some(&cx.prom_at.to_string()), PROM_TIMEOUT)
        .map_err(|_| unanswered())?;
    let doc = json::parse(&body).ok_or_else(unanswered)?;
    let result = doc.at("data").get("result").ok_or_else(unanswered)?;
    let mut t: Vec<(String, f64)> = Vec::new();
    for r in result.items() {
        let name = r.at("metric").str_at("__name__");
        let value = number(r.at("value").items().get(1).unwrap_or(&Value::Null))?;
        t.push((
            name.strip_prefix("claude_account_")
                .unwrap_or(name)
                .to_string(),
            value,
        ));
    }
    let get = |k: &str| t.iter().rev().find(|(n, _)| n == k).map(|(_, v)| *v);
    let spent = get("usd_used").ok_or_else(|| {
        format!("claude-acct publishes no claude_account_usd_used{{account={reference}}}")
    })?;
    let age = get("textfile_age_seconds").ok_or(
        "no claude-acct textfile age in Prometheus, so its numbers may be frozen".to_string(),
    )?;
    if age > CLAUDE_ACCT_STALE_SECS {
        return Err(format!(
            "claude-acct's textfile is {:.1}h old (timer claude-acct-usage)",
            age / 3600.0
        ));
    }
    let cap = get("usd_budget");
    let p = pace(spent, cx.frac);
    (line.cap, line.spent) = (cap, Some(spent));
    line.projected = Some(cap.map_or(p, |c| capped(p, c, spent)));
    if let Some(reset) = get("resets_timestamp_seconds").filter(|t| *t != 0.0) {
        let reset = crate::clock::day_of((reset / 86400.0).floor() as i64);
        let (y, m) = cx.month;
        let next = format!("{:04}-{:02}-01", y + m / 12, m % 12 + 1);
        if reset != next {
            line.note = format!("its budget window resets {reset}, not on the 1st");
            line.off_calendar = true;
        }
    }
    Ok(())
}

/// Org billing: net month-to-date spend on every product; the cap is the sum of the product
/// budgets, and each capped product stays on the line for `check`.
fn github(line: &mut Line, cx: &Ctx) -> Result<(), String> {
    let org = &line.bill.reference;
    let budgets = run_json(&[
        "gh",
        "api",
        &format!("/organizations/{org}/settings/billing/budgets"),
    ])?;
    let (y, m) = cx.month;
    let usage = run_json(&[
        "gh",
        "api",
        &format!("/organizations/{org}/settings/billing/usage?year={y}&month={m}"),
    ])?;
    let mut caps = BTreeMap::new();
    for x in budgets.at("budgets").items() {
        caps.insert(
            lower(x.at("budget_product_sku")),
            number_or_zero(x.at("budget_amount"))?,
        );
    }
    caps.retain(|_, v| *v > 0.0);
    let (mut spent, mut by_sku) = (0.0, BTreeMap::<String, f64>::new());
    for u in usage.at("usageItems").items() {
        let n = number_or_zero(u.at("netAmount"))?;
        spent += n;
        *by_sku.entry(lower(u.at("product"))).or_default() += n;
        let repo = Some(u.str_at("repositoryName"))
            .filter(|r| !r.is_empty())
            .unwrap_or(UNATTRIBUTED);
        match line.by_repo.iter_mut().find(|(r, _)| r == repo) {
            Some(slot) => slot.1 += n,
            None => line.by_repo.push((repo.to_string(), n)),
        }
    }
    let total: f64 = caps.values().sum();
    let cap = (total != 0.0).then_some(total);
    let p = pace(spent, cx.frac);
    (line.cap, line.spent) = (cap, Some(spent));
    line.projected = Some(cap.map_or(p, |c| capped(p, c, spent)));
    line.note = caps
        .iter()
        .map(|(k, v)| format!("{k} {}", super::show::money(Some(*v))))
        .collect::<Vec<_>>()
        .join(", ");
    line.products = caps
        .iter()
        .map(|(k, v)| (k.clone(), *v, r2(by_sku.get(k).copied().unwrap_or(0.0))))
        .collect();
    Ok(())
}

/// AWS Budgets: the monthly USD cost budget the line names, its limit the cap and AWS's own
/// forecast the projection. One call, so one credential fetch: the profile's key comes through rbw.
fn aws(line: &mut Line, cx: &Ctx) -> Result<(), String> {
    let b = &line.bill;
    let (Some(account), Some(budget)) = (&b.account, &b.budget) else {
        return Err("an aws line names its account= and budget=".into());
    };
    let answer = run_json(&[
        "aws",
        "budgets",
        "describe-budget",
        "--account-id",
        account,
        "--budget-name",
        budget,
        "--profile",
        &b.reference,
        "--output",
        "json",
    ])?;
    let got = key(&answer, "Budget")?;
    if got.get("BudgetType").and_then(Value::as_str) != Some("COST")
        || got.get("TimeUnit").and_then(Value::as_str) != Some("MONTHLY")
    {
        return Err(format!("aws budget {budget} is not a monthly cost budget"));
    }
    let limit = key(got, "BudgetLimit")?;
    let spend = key(got, "CalculatedSpend")?;
    let actual = key(spend, "ActualSpend")?;
    let fc = spend.get("ForecastedSpend").filter(|f| f.truthy());
    for x in [Some(limit), Some(actual), fc].into_iter().flatten() {
        if key(x, "Unit")?.as_str() != Some("USD") {
            return Err(format!("aws budget {budget} is not in USD"));
        }
    }
    let spent = number(key(actual, "Amount")?)?;
    // AWS forecasts from history; early in a month it can sit below what is already spent.
    let fc = match fc {
        Some(f) => Some(number(key(f, "Amount")?)?).filter(|a| *a >= spent),
        None => None,
    };
    (line.cap, line.spent) = (Some(number(key(limit, "Amount")?)?), Some(spent));
    line.projected = Some(fc.unwrap_or_else(|| pace(spent, cx.frac)));
    if fc.is_some() {
        line.note = "projected by AWS's forecast".into();
    }
    Ok(())
}

/// Month-to-date usage from doctl; there is no cap.
fn digitalocean(line: &mut Line, cx: &Ctx) -> Result<(), String> {
    let got = run_json(&["doctl", "balance", "get", "-o", "json"])?;
    let spent = number(key(&got, "month_to_date_usage")?)?;
    (line.spent, line.projected) = (Some(spent), Some(pace(spent, cx.frac)));
    Ok(())
}

/// A reader's command, bounded by READ_TIMEOUT, its stdout as JSON.
fn run_json(argv: &[&str]) -> Result<Value, String> {
    let cmd0 = argv[0];
    let mut cmd = Command::new("timeout");
    cmd.arg(READ_TIMEOUT).args(argv).stdin(Stdio::null());
    let out = crate::output(&mut cmd).map_err(|e| format!("{cmd0} did not run: {e}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    match out.status.code() {
        Some(0) => json::parse(&stdout).ok_or_else(|| format!("{cmd0} returned no JSON")),
        Some(124) => Err(format!(
            "{cmd0} did not run: timed out after {READ_TIMEOUT} seconds"
        )),
        Some(126 | 127) => Err(format!("{cmd0} did not run: {}", stderr.trim())),
        _ => {
            let why = if stderr.is_empty() { &stdout } else { &stderr };
            let why: String = why.trim().chars().take(120).collect();
            Err(format!("{cmd0} failed: {why}"))
        }
    }
}

/// `v[k]`, or the missing key as the note an unexpected answer gets.
fn key<'a>(v: &'a Value, k: &str) -> Result<&'a Value, String> {
    v.get(k).ok_or_else(|| format!("unexpected answer: '{k}'"))
}

/// A number the system sent as a number or a numeric string.
fn number(v: &Value) -> Result<f64, String> {
    match v {
        Value::Str(s) => s.trim().parse().ok(),
        v => v.as_f64(),
    }
    .ok_or_else(|| format!("unexpected answer: {} is not a number", v.to_json()))
}

/// `number`, with a missing, null, false, zero or empty value read as 0.
fn number_or_zero(v: &Value) -> Result<f64, String> {
    if v.truthy() && v.as_str() != Some("") {
        number(v)
    } else {
        Ok(0.0)
    }
}

/// A product or SKU name lower-cased; a missing one reads `none`.
fn lower(v: &Value) -> String {
    match v {
        Value::Null => "none".into(),
        Value::Str(s) => s.to_lowercase(),
        v => v.text().to_lowercase(),
    }
}
