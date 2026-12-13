//! The gateway and route probes `claude-acct room` and the source readers ask (the store ops
//! `source-host`, `read-remote`, `gateway-get`, `gateway-refused`, `route-refused`, `route-paced`,
//! `route-rpd`; cli.rs). The pure parts (which host reads a row, what a refusal says, how long it
//! holds, how many runs a window took) are functions of text; `Probe` does the IO: the gateway by
//! curl with the key on stdin, Prometheus through prom.sh's `prom_q`, another host through
//! fleet-hosts.sh's `fleet_host_run`, and the verdict caches under `--cache`.

use super::accounts::{env_set, stdout_of};
use super::park::sys::{bridge_out, bridge_rc_out};
use super::token::run_with_stdin;
use crate::clock;
use crate::ere::Ere;
use crate::json::{self, Value};
use agent_core::names::basename;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A plain decimal number, the same pattern as the entry's `NUM_RE`; here it gates a route's max_budget.
const NUM_RE: &str = r"^[0-9]*\.?[0-9]+$";

/// The host that reads source `name`, when its row's `host=` names hosts other than `me`: the
/// first it names (empty when `host=` is). `None` when `me` reads it or the row names no host. A
/// row is its name, kind and ref, then options; a row without `host=` leaves the later rows asked.
pub fn source_host(conf: &str, me: &str, name: &str) -> Option<String> {
    for line in conf.lines() {
        if line.trim_start_matches([' ', '\t']).starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split([' ', '\t']).filter(|w| !w.is_empty()).collect();
        if f.len() < 3 || f[0] != name {
            continue;
        }
        if let Some(h) = f[3.min(f.len())..]
            .iter()
            .find_map(|w| w.strip_prefix("host="))
        {
            return (!format!(",{h},").contains(&format!(",{me},")))
                .then(|| h.split(',').next().unwrap_or("").to_string());
        }
    }
    None
}

/// The spend a budget refusal names (`Current cost: N,`), the team's when `team`; `None` when the
/// body is no refusal of that budget.
pub fn refused_spend(body: &str, team: bool) -> Option<String> {
    let re = format!(
        "Budget has been exceeded! {}Current cost: ([0-9]+(\\.[0-9]+)?([eE][+-]?[0-9]+)?),",
        if team { "Team=[^ ]+ " } else { "" }
    );
    let re = Ere::new(&re);
    re.is_match(body).then(|| re.group(body, 1))
}

/// Whether a budget probe's answer says nothing: no refusal and no count, so the recorded spend
/// stands.
pub fn budget_probe_unclear(body: &str) -> bool {
    !body.contains("Budget has been exceeded") && (body.is_empty() || body.contains("\"error\""))
}

/// What a route probe's answer says.
#[derive(Debug, PartialEq)]
pub struct Refusal {
    /// Why the route refuses, empty while it admits.
    pub why: String,
    /// Seconds a plan's window refusal holds (0: the cache's TTL only).
    pub held: i64,
    /// A plan refusal's reset that could not be read, for stderr.
    pub unread: Option<String>,
}

/// The completion probe's answer read: a deployment budget spent (the router's "crossed budget"),
/// a plan's window spent (its "usage limit reached (<window>, resets in <when>)", held until the
/// reset), or, on a shed route (`info` none), the upstream's 429. `None` when the answer is neither
/// a refusal nor a completion.
pub fn classify(body: &str, model: &str, info: Option<&Value>) -> Option<Refusal> {
    let plain = |why: String| {
        Some(Refusal {
            why,
            held: 0,
            unread: None,
        })
    };
    let budget = Ere::new(r"crossed budget.*: ([0-9]+(\.[0-9]+)?) >= ([0-9]+[smhdw])");
    if budget.is_match(body) {
        let qm = Value::Str("?".into());
        let max = info.map_or("?".into(), |i| i.or("max_budget", &qm).text());
        let spent: f64 = budget.group(body, 1).parse().unwrap_or(0.0);
        return plain(format!(
            "the gateway refuses {model}: its deployment budget of ${max} per {} is spent (${spent:.2})",
            budget.group(body, 3)
        ));
    }
    if body.contains("crossed budget") {
        return plain(format!(
            "the gateway refuses {model}: its deployment budget is spent"
        ));
    }
    let plan = Ere::new(r"[Uu]sage limit reached \(([^,)]+), resets in ([^)]+)\)");
    if plan.is_match(body) {
        let reset = plan.group(body, 2);
        let held = reset_hold(&reset);
        return Some(Refusal {
            why: format!(
                "the upstream refuses {model}: its {} usage limit is spent, resets in {reset}",
                plan.group(body, 1)
            ),
            held,
            unread: (held <= 0).then_some(reset),
        });
    }
    // Only on a shed route: on a budgeted one a 429 that Prometheus does not show may be a passing one.
    if info.is_none() && body.contains("RateLimitError") {
        return plain(format!(
            "the upstream refuses {model}: it answers 429, a rate limit or a spent quota"
        ));
    }
    if body.is_empty() || !body.contains("\"choices\"") {
        return None;
    }
    plain(String::new())
}

/// The count and its unit's seconds in a word like "5d"; None for anything else. The unit is the
/// last char, so a multibyte one splits on its boundary.
fn count_unit(t: &str) -> Option<(i64, i64)> {
    let (n, u) = t.split_at(t.len() - t.chars().last()?.len_utf8());
    digits(n).zip(unit_secs(u))
}

/// The seconds a reset like "13d 5h" is away, one smallest unit past it since the minutes are
/// dropped; 0 for a word that is not a count and a unit (w d h m s).
pub fn reset_hold(reset: &str) -> i64 {
    let (mut held, mut last) = (0i64, 0i64);
    for t in reset.split([' ', '\t', '\n']).filter(|t| !t.is_empty()) {
        match count_unit(t) {
            Some((n, unit)) => {
                last = unit;
                held = held.saturating_add(n.saturating_mul(unit));
            }
            None => return 0,
        }
    }
    held.saturating_add(last)
}

/// The route's `/v1/model/info` entry as `{params: its litellm_params, id: its model_info.id}`;
/// `None` when the answer lists no route `model`.
pub fn model_entry(info: &Value, model: &str) -> Option<Value> {
    let rows: Vec<&Value> = match info.at("data") {
        Value::Arr(a) => a.iter().collect(),
        Value::Obj(kv) => kv.iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    };
    let r = rows
        .into_iter()
        .find(|r| r.at("model_name").as_str() == Some(model))?;
    let id = r.at("model_info").at("id");
    Some(Value::obj(vec![
        (
            "params",
            r.or("litellm_params", &Value::Obj(Vec::new())).clone(),
        ),
        ("id", if id.truthy() { id.clone() } else { Value::Null }),
    ]))
}

/// The entry's litellm_params when the route has a deployment budget (a budget_duration).
pub fn budget_params(entry: &Value) -> Option<Value> {
    let p = entry.at("params");
    (!matches!(p.at("budget_duration"), Value::Null)).then(|| p.clone())
}

/// The requests a Prometheus `sum(increase(...))` answer counts, rounded down: 0 for no series,
/// `None` for an answer that is not one.
pub fn rpd_count(out: &str) -> Option<u64> {
    let v = json::parse(out)?;
    let first = match v.at("data").at("result") {
        Value::Arr(a) => a.first().unwrap_or(&Value::Null),
        Value::Null => &Value::Null,
        _ => return None,
    };
    let val = match first.at("value") {
        Value::Arr(a) => a.get(1).unwrap_or(&Value::Null),
        Value::Null => &Value::Null,
        _ => return None,
    };
    let n = match val {
        Value::Null | Value::Bool(false) => 0.0,
        Value::Str(s) => json::parse(s)?.as_f64()?,
        v => v.as_f64()?,
    };
    let f = n.floor();
    (0.0..1e17).contains(&f).then_some(f as u64)
}

/// The runs in an `agent-queue list --json` stream that started at `cut` or later on the route:
/// a harness (harnesses.json `harnesses`) spending `source` that maps its model to `model` (an
/// opencode id less its provider), each slug once: a shared active snapshot joined to a later done
/// listing can carry an item that finished in between twice (ar-9442). `None` when the stream is
/// not one of items.
pub fn paced_count(
    stream: &str,
    harnesses: &Value,
    source: &str,
    model: &str,
    cut: i64,
) -> Option<usize> {
    let (empty, none) = (Value::Str(String::new()), Value::Obj(Vec::new()));
    let (mut n, mut seen) = (0, std::collections::HashSet::new());
    for v in json::stream(stream) {
        let item = v.ok()?.0;
        match &item {
            Value::Obj(_) => {}
            Value::Null => continue,
            _ => return None,
        }
        if let Value::Str(slug) = item.at("slug") {
            if !seen.insert(slug.clone()) {
                continue;
            }
        }
        let started = match item.at("started") {
            Value::Null => continue,
            s => s.as_str()?,
        };
        if clock::from_utc_iso(&drop_fraction(started)).unwrap_or(0) < cut {
            continue;
        }
        let Value::Str(agent) = item.or("agent", &empty) else {
            continue;
        };
        let h = Some(harnesses.at("harnesses").at(agent))
            .filter(|h| h.truthy())
            .unwrap_or(&none);
        if h.at("source").as_str() != Some(source) {
            continue;
        }
        let Value::Str(key) = item.or("model", &empty) else {
            continue;
        };
        let Some(mm) = h.or("models", &none).or(key, &empty).as_str() else {
            continue;
        };
        let mm = match h.at("launcher").as_str() {
            Some("opencode") => mm.split_once('/').map_or(mm, |(_, r)| r),
            _ => mm,
        };
        n += usize::from(mm == model);
    }
    Some(n)
}

/// `s` less its first `.<digits>`, jq's `sub("\\.[0-9]+"; "")`: a fraction of a second dropped.
fn drop_fraction(s: &str) -> String {
    let b = s.as_bytes();
    match (0..b.len()).find(|&i| b[i] == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_digit)) {
        Some(i) => {
            let end = (i + 1..b.len())
                .find(|&j| !b[j].is_ascii_digit())
                .unwrap_or(b.len());
            format!("{}{}", &s[..i], &s[end..])
        }
        None => s.to_string(),
    }
}

/// A model as a cache file names it: anything outside `[A-Za-z0-9._-]` made `_`.
fn safe(model: &str) -> String {
    model
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Seconds since `p` was written; `None` when it is not there.
fn written_ago(p: &Path) -> Option<i64> {
    let m = fs::metadata(p).ok()?.modified().ok()?;
    let at = m
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    Some(clock::now() - at)
}

/// A duration unit's seconds (w d h m s), the one table a reset and a budget_duration read.
fn unit_secs(u: &str) -> Option<i64> {
    Some(match u {
        "w" => 604800,
        "d" => 86400,
        "h" => 3600,
        "m" => 60,
        "s" => 1,
        _ => return None,
    })
}

/// `s` as a count when it is all ASCII digits, none when empty or anything else.
fn digits(s: &str) -> Option<i64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse().ok())
        .flatten()
}

/// Writes `body` to `p` through a temp file beside it, so a concurrent reader sees the old file or
/// the new one, never a half-written one; a failed write leaves `p` as it was.
fn write_atomic(p: &Path, body: &str) {
    let tmp = with_suffix(p, &format!(".{}", std::process::id()));
    if fs::write(&tmp, body).is_ok() {
        let _ = fs::rename(&tmp, p);
    }
}

fn with_suffix(p: &Path, s: &str) -> PathBuf {
    let mut o = p.as_os_str().to_owned();
    o.push(s);
    PathBuf::from(o)
}

/// Where the probes read and write: the verdict caches, their lifetime, harnesses.json (the
/// gateway's url, the harness map), the bash libs (prom.sh, fleet-hosts.sh) and the clock
/// (`--now`) the pacing and rpd windows end at, and the caller's shared queue listing
/// (`CLAUDE_ACCT_QUEUE`, `queue_since`).
pub struct Probe {
    pub cache: PathBuf,
    pub ttl: i64,
    pub harnesses: PathBuf,
    pub lib: PathBuf,
    pub now: i64,
    pub queue: Option<PathBuf>,
}

impl Probe {
    /// Write a cache file under `cache`, best effort: a cache that cannot be written is asked
    /// again next time.
    fn put(&self, p: &Path, s: &str) {
        if fs::create_dir_all(&self.cache).is_ok() {
            let _ = fs::write(p, s);
        }
    }

    fn harnesses(&self) -> Option<Value> {
        json::parse(&String::from_utf8_lossy(&fs::read(&self.harnesses).ok()?))
    }

    /// The gateway's answer to the key in `key` at `path`, curl run with `args`, and whether curl
    /// succeeded; `None` when the url or the key cannot be read. The key goes in on stdin, off
    /// the process list.
    pub fn gateway_curl(&self, key: &str, path: &str, args: &[&str]) -> Option<(bool, String)> {
        let url = self.harnesses()?;
        let url = Some(url.at("gateway").at("url"))
            .filter(|u| u.truthy())?
            .text();
        let k = String::from_utf8_lossy(&fs::read(key).ok()?)
            .trim_end_matches('\n')
            .to_string();
        let mut cmd = Command::new("curl");
        cmd.args(["-sS", "-m", "10", "-K", "-"])
            .args(args)
            .arg(format!("{url}{path}"))
            .stderr(Stdio::null());
        let header = format!("header = \"Authorization: Bearer {k}\"\n");
        let (ok, out) = run_with_stdin(&mut cmd, header.as_bytes(), Stdio::piped())?;
        Some((ok, String::from_utf8_lossy(&out).into_owned()))
    }

    /// The gateway's JSON for the key: `None` when it does not answer one (curl `-f`).
    pub fn gateway_get(&self, key: &str, path: &str) -> Option<String> {
        self.gateway_curl(key, path, &["-f"])
            .filter(|(ok, _)| *ok)
            .map(|(_, out)| out)
    }

    /// A POST of `body` to `path`, its answer as `$(...)` reads it: empty when nothing came.
    fn post(&self, key: &str, path: &str, extra: &[&str], body: &Value) -> String {
        let body = body.to_json();
        let mut args = extra.to_vec();
        args.extend([
            "-X",
            "POST",
            "-H",
            "content-type: application/json",
            "-d",
            &body,
        ]);
        self.gateway_curl(key, path, &args)
            .map(|(_, out)| out.trim_end_matches('\n').to_string())
            .unwrap_or_default()
    }

    fn ask(model: &str, max_tokens: bool) -> Value {
        let mut v = Value::obj(vec![("model", Value::Str(model.into()))]);
        if max_tokens {
            v.put("max_tokens", Value::Num(1.0));
        }
        let msg = Value::obj(vec![
            ("role", Value::Str("user".into())),
            ("content", Value::Str("x".into())),
        ]);
        v.put("messages", Value::Arr(vec![msg]));
        v
    }

    /// The spend the gateway refuses this key at for its `kind` (team or key) budget, empty while
    /// it admits it. The gateway enforces a counter it publishes nowhere (on 2026-11-08 it refused
    /// at $380 with /team/info at $204), so a refusal is its only reader; count_tokens passes the
    /// same check and bills nothing. `model` is one the key may call, or the refusal would be
    /// about the model.
    pub fn gateway_refused(&self, key: &str, model: &str, kind: &str) -> String {
        if model.is_empty() {
            eprintln!(
                "claude-acct: {}: no model to run the budget probe with; the spend is the recorded one",
                basename(key)
            );
            return String::new();
        }
        let body = self.post(
            key,
            "/v1/messages/count_tokens",
            &[],
            &Self::ask(model, false),
        );
        refused_spend(&body, kind == "team").unwrap_or_else(|| {
            if budget_probe_unclear(&body) {
                eprintln!(
                    "claude-acct: {}: the budget probe could not tell; the spend is the recorded one",
                    basename(key)
                );
            }
            String::new()
        })
    }

    /// The route's entry (`model_entry`), cached for TTL since route-refused and route-paced both
    /// ask it on one start; `None` when the gateway lists no such route or does not answer.
    fn route_entry(&self, key: &str, model: &str) -> Option<Value> {
        let cache = self.cache.join(format!("route-entry-{}.json", safe(model)));
        let fresh = fs::metadata(&cache).is_ok_and(|m| m.len() > 0)
            && written_ago(&cache).is_some_and(|a| a < self.ttl);
        if let Some(v) = fresh
            .then(|| fs::read_to_string(&cache).ok())
            .flatten()
            .and_then(|t| json::parse(&t))
        {
            return Some(v);
        }
        let entry = model_entry(
            &json::parse(&self.gateway_get(key, "/v1/model/info")?)?,
            model,
        )?;
        self.put(&cache, &format!("{}\n", entry.to_json()));
        Some(entry)
    }

    fn prom_q(&self, query: &str, time: Option<&str>) -> Option<String> {
        let mut args = vec![query];
        args.extend(time);
        bridge_out(&self.lib.join("prom.sh"), "prom_q", &args, &[])
    }

    /// Whether the gateway sheds the route now: Prometheus reads its deployment (the entry's id)
    /// at litellm_deployment_state above 0, the reading LiteLLMUpstreamUnhealthy fires on; false
    /// while it reads 0 or cannot be read. A free route has no budget to probe, so dispatch
    /// started runs into beam-free on 11-20 and 11-21 while OpenCode answered 429 past its daily
    /// quota (ar-4229).
    fn sheds(&self, key: &str, model: &str, entry: &Value) -> bool {
        let id = entry.at("id");
        let id = if id.truthy() {
            id.text()
        } else {
            String::new()
        };
        if !Ere::new("^[A-Za-z0-9._-]+$").is_match(&id) {
            return false;
        }
        match self.prom_q(
            &format!("max(litellm_deployment_state{{model_id=\"{id}\"}}) > 0"),
            None,
        ) {
            Some(out) => json::parse(&out).is_some_and(|v| v.at("data").at("result").len() > 0.0),
            None => {
                eprintln!(
                    "claude-acct: {}: Prometheus is unreadable, so whether the gateway sheds {model} is not read",
                    basename(key)
                );
                false
            }
        }
    }

    /// Why the gateway refuses `model`'s route now, empty while it admits it or cannot say. Only a
    /// route with a deployment budget (a budget_duration), or one the gateway sheds, is probed, by
    /// one completion capped at 1 token (`classify` reads the answer): /key/info never carries a
    /// deployment budget and count_tokens skips the router (ar-165), and a plan's own window
    /// refusal refuses on any route (ar-4225). The verdict is cached for TTL, a route with no
    /// budget that is not shed too, so a pass's retries send one probe; a plan's window refusal is
    /// held until the reset it names (`<cache>.until`), since each probe of a spent route is a
    /// failed request (ar-4225). Extra Usage turned on early: delete `<cache dir>/route-*`.
    pub fn route_refused(&self, key: &str, model: &str) -> String {
        let cache = self.cache.join(format!("route-{}.txt", safe(model)));
        let until_file = with_suffix(&cache, ".until");
        let now = clock::now();
        let until = fs::read_to_string(&until_file)
            .ok()
            .and_then(|t| digits(t.trim_end_matches('\n')))
            .unwrap_or(0);
        if cache.is_file() && written_ago(&cache).is_some_and(|a| a < self.ttl || now < until) {
            return String::from_utf8_lossy(&fs::read(&cache).unwrap_or_default()).into_owned();
        }
        let entry = self.route_entry(key, model);
        let info = entry.as_ref().and_then(budget_params);
        if info.is_none() && !entry.as_ref().is_some_and(|e| self.sheds(key, model, e)) {
            self.put(&cache, "");
            return String::new();
        }
        let body = self.post(
            key,
            "/v1/chat/completions",
            &["-m", "30"],
            &Self::ask(model, true),
        );
        let Some(r) = classify(&body, model, info.as_ref()) else {
            eprintln!(
                "claude-acct: {}: the route probe for {model} could not tell; its deployment budget is not read",
                basename(key)
            );
            return String::new();
        };
        if let Some(reset) = &r.unread {
            eprintln!(
                "claude-acct: {}: {model} resets in \"{reset}\", which is not read; its refusal is cached for TTL only",
                basename(key)
            );
        }
        self.put(&cache, &r.why);
        if r.held > 0 {
            write_atomic(&until_file, &format!("{}\n", now + r.held));
        } else {
            let _ = fs::remove_file(&until_file);
        }
        r.why
    }

    /// Why the route takes no more starts this window, empty while it does: its deployment
    /// budget (max_budget per budget_duration) over `run_usd` is the runs a window carries, 1 at
    /// least, and that many runs on the route (`paced_count`) started inside the last
    /// budget_duration, any state, since a run that ended still spent the window. The 11-19 go
    /// canary lane started 8 runs into one $2.85 window, each refused at its first message
    /// (ar-3902). `None` is room, as is a route it cannot read.
    pub fn route_paced(
        &self,
        key: &str,
        model: &str,
        source: &str,
        run_usd: &str,
    ) -> Option<String> {
        let info = budget_params(&self.route_entry(key, model)?)?;
        let empty = Value::Str(String::new());
        let max = info.or("max_budget", &empty).text();
        let dur = info.or("budget_duration", &empty).text();
        if !Ere::new(NUM_RE).is_match(&max) {
            return None;
        }
        let (n, unit) = count_unit(&dur)?;
        let secs = n.checked_mul(unit)?;
        let run: f64 = run_usd
            .parse()
            .ok()
            .filter(|r: &f64| *r > 0.0 && r.is_finite())?;
        let cap = ((max.parse::<f64>().ok()? / run) as i64).max(1);
        let cut = self.now.checked_sub(secs)?;
        let harnesses = self.harnesses()?;
        let runs = paced_count(
            &self.queue_since(&clock::local_day(cut))?,
            &harnesses,
            source,
            model,
            cut,
        )?;
        (runs as i64 >= cap).then(|| {
            format!(
                "{runs} runs started on {model} in the last {dur}, all its ${max} a window carries at ${run_usd} a run"
            )
        })
    }

    /// The queue items active now or done since `day`, as `agent-queue list --json --state all
    /// --since <day>` prints them. A caller that shares one active listing for its run (`queue`,
    /// CLAUDE_ACCT_QUEUE: fleet-dispatch trainee-pool) gives its active.json, and the done items
    /// are listed into done-since-<day>.json beside it, so the run's rooms, called one after
    /// another, make one done listing, not one each (ar-9442).
    fn queue_since(&self, day: &str) -> Option<String> {
        let list = |state: &str| {
            stdout_of(
                Command::new("agent-queue")
                    .args(["list", "--json", "--state", state, "--since", day])
                    .stderr(Stdio::null()),
            )
        };
        let shared = self
            .queue
            .as_ref()
            .and_then(|d| Some((d, fs::read_to_string(d.join("active.json")).ok()?)));
        let Some((dir, active)) = shared else {
            return list("all");
        };
        let file = dir.join(format!("done-since-{day}.json"));
        let done = match fs::read_to_string(&file) {
            Ok(d) => d,
            Err(_) => {
                let d = format!("{}\n", list("done")?);
                write_atomic(&file, &d);
                d
            }
        };
        Some(format!("{}\n{done}", active.trim_end()))
    }

    /// The requests the gateway took on `model` (requested_model) since 00:00 UTC, from
    /// Prometheus; empty when it cannot be read, which reads as room and says so on stderr.
    /// increase() extrapolates and reads 0 in the first scrape or two after midnight, so the count
    /// is near, not exact: the rpd headroom under the provider's limit covers it (ar-5732).
    pub fn route_rpd(&self, model: &str, rpd: &str) -> String {
        let now = self.now;
        if model.contains(['"', '\\']) {
            return String::new();
        }
        let secs = Some(now % 86400).filter(|s| *s > 0).unwrap_or(1);
        let q = format!(
            "sum(increase(litellm_proxy_total_requests_metric_total{{requested_model=\"{model}\"}}[{secs}s]))"
        );
        let Some(out) = self.prom_q(&q, Some(&now.to_string())) else {
            eprintln!(
                "claude-acct: Prometheus is unreadable, so today's requests on {model} are not read against its rpd {rpd}"
            );
            return String::new();
        };
        rpd_count(&out).map(|n| n.to_string()).unwrap_or_default()
    }

    /// Source `name`'s usage JSON as `host` reads it: `claude-acct usage-source` there over
    /// fleet_host_run, told it is `host` so it reads the row itself. A host= row's login (agy,
    /// codex) is on its host only, and the lease holder paces the runs it places there wherever
    /// it runs (ar-7623). The call is bounded (CLAUDE_ACCT_REMOTE_TIMEOUT, 45 s: past agy's own
    /// 30), and a host that did not answer (ssh 255, or that bound) is remembered for TTL
    /// (`host-<host>.failed`), so its rows cost one wait a TTL. `None`, said on stderr, when it
    /// did not read it; `sources` names the sources file in that message.
    pub fn read_remote(&self, host: &str, name: &str, sources: &str) -> Option<String> {
        let failed = self.cache.join(format!("host-{host}.failed"));
        if failed.is_file() {
            if let Some(a) = written_ago(&failed).filter(|a| *a < self.ttl) {
                let rc = fs::read_to_string(&failed).unwrap_or_default();
                eprintln!(
                    "claude-acct: {name}: its host {host} did not answer {a} s ago (exit {}); asked again after {} s",
                    rc.trim_end_matches('\n'),
                    self.ttl
                );
                return None;
            }
        }
        let lib = self.lib.join("fleet-hosts.sh");
        if !lib.is_file() {
            eprintln!("claude-acct: {name}: no fleet-hosts.sh, so its host {host} cannot be asked");
            return None;
        }
        let bound = env_set("CLAUDE_ACCT_REMOTE_TIMEOUT").unwrap_or_else(|| "45".into());
        let me = format!("CLAUDE_ACCT_HOST={host}");
        let args = [
            host,
            "timeout",
            "-k",
            "5",
            &bound,
            "env",
            &me,
            "claude-acct",
            "usage-source",
            name,
        ];
        let (rc, out) =
            bridge_rc_out(&lib, "fleet_host_run", &args, &[]).unwrap_or((127, String::new()));
        if rc == 255 || rc == 124 {
            self.put(&failed, &format!("{rc}\n"));
        }
        if rc != 0 || !matches!(json::parse(&out), Some(Value::Obj(_))) {
            eprintln!("claude-acct: {name}: its host {host} did not read it (exit {rc}; host= in {sources})");
            return None;
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;

    #[test]
    fn rpd_count_reads_a_count_written_with_a_fraction() {
        let out = r#"{"data":{"result":[{"value":[1,5.0]}]}}"#;
        assert_eq!(rpd_count(out), Some(5));
        let out = r#"{"data":{"result":[{"value":[1,"5.0"]}]}}"#;
        assert_eq!(rpd_count(out), Some(5));
    }

    #[test]
    fn source_host_names_the_first_other_host_a_row_names() {
        let conf = "# go codex ref host=far\n\
                    short codex\n\
                    go  codex ref reserve=5\n\
                    go\tcodex ref host=razer,asus reserve=1\n\
                    go codex ref host=never\n\
                    here agy ref host=asus,me\n\
                    empty agy ref host=\n";
        assert_eq!(
            source_host(conf, "me", "go").as_deref(),
            Some("razer"),
            "a row without host= leaves the later rows asked; the first with one decides"
        );
        assert_eq!(source_host(conf, "razer", "go"), None, "this host reads it");
        assert_eq!(source_host(conf, "me", "here"), None);
        assert_eq!(source_host(conf, "me", "empty").as_deref(), Some(""));
        assert_eq!(
            source_host(conf, "me", "short"),
            None,
            "fewer than 3 fields"
        );
        assert_eq!(source_host(conf, "me", "nope"), None);
        assert_eq!(source_host("", "me", "go"), None);
    }

    #[test]
    fn a_budget_refusal_names_the_spend_of_its_kind() {
        let team = "Budget has been exceeded! Team=t1 Current cost: 380.5, Max budget: 300";
        assert_eq!(refused_spend(team, true).as_deref(), Some("380.5"));
        assert_eq!(
            refused_spend(team, false),
            None,
            "a key budget names no team"
        );
        let key =
            "{\"error\":\"Budget has been exceeded! Current cost: 1.2e+02, Max budget: 100\"}";
        assert_eq!(refused_spend(key, false).as_deref(), Some("1.2e+02"));
        assert!(!budget_probe_unclear(key));
        assert!(budget_probe_unclear(""));
        assert!(budget_probe_unclear("{\"error\":\"bad\"}"));
        assert!(!budget_probe_unclear("{\"input_tokens\":1}"));
    }

    #[test]
    fn a_route_probe_answer_reads_as_its_refusal() {
        let info = json::parse(r#"{"max_budget":2.85,"budget_duration":"5h"}"#).unwrap();
        let crossed = "No deployments available - crossed budget for x: 3.054 >= 5h";
        let r = classify(crossed, "go", Some(&info)).unwrap();
        assert_eq!(
            r.why,
            "the gateway refuses go: its deployment budget of $2.85 per 5h is spent ($3.05)"
        );
        assert_eq!(
            classify(crossed, "go", None).unwrap().why,
            "the gateway refuses go: its deployment budget of $? per 5h is spent ($3.05)"
        );
        assert_eq!(
            classify("crossed budget", "go", None).unwrap().why,
            "the gateway refuses go: its deployment budget is spent"
        );
        let plan = "GoUsageLimitError: Usage limit reached (monthly, resets in 13d 5h)";
        let r = classify(plan, "go", Some(&info)).unwrap();
        assert_eq!(
            r.why,
            "the upstream refuses go: its monthly usage limit is spent, resets in 13d 5h"
        );
        assert_eq!(r.held, 13 * 86400 + 5 * 3600 + 3600);
        assert_eq!(r.unread, None);
        let r = classify("usage limit reached (daily, resets in soon)", "go", None).unwrap();
        assert_eq!((r.held, r.unread.as_deref()), (0, Some("soon")));
        assert_eq!(
            classify("litellm.RateLimitError: 429", "free", None)
                .unwrap()
                .why,
            "the upstream refuses free: it answers 429, a rate limit or a spent quota"
        );
        assert_eq!(
            classify("litellm.RateLimitError: 429", "go", Some(&info)),
            None,
            "a 429 on a budgeted route may pass"
        );
        assert_eq!(classify("", "go", None), None);
        assert_eq!(classify("{\"error\":{}}", "go", None), None);
        assert_eq!(
            classify("{\"choices\":[]}", "go", None).unwrap().why,
            "",
            "a completion: the route admits"
        );
    }

    #[test]
    fn a_reset_holds_one_smallest_unit_past_what_it_names() {
        assert_eq!(reset_hold("13d 5h"), 13 * 86400 + 5 * 3600 + 3600);
        assert_eq!(reset_hold("2w"), 3 * 604800);
        assert_eq!(reset_hold("1h 30m"), 3600 + 1800 + 60);
        assert_eq!(
            reset_hold("5h soon"),
            0,
            "a word that is not read voids the hold"
        );
        assert_eq!(reset_hold("5x"), 0);
        assert_eq!(reset_hold("h"), 0);
        assert_eq!(reset_hold("  "), 0);
    }

    #[test]
    fn a_route_entry_is_its_params_and_id() {
        let info = json::parse(
            r#"{"data":[{"model_name":"m1 (glm)","litellm_params":{"max_budget":2.85,"budget_duration":"5h"}},
                {"model_name":"m1 (kimi)","litellm_params":{},"model_info":{"id":"kimi-id"}}]}"#,
        )
        .unwrap();
        let glm = model_entry(&info, "m1 (glm)").unwrap();
        assert_eq!(
            glm.to_json(),
            r#"{"params":{"max_budget":2.85,"budget_duration":"5h"},"id":null}"#
        );
        assert!(budget_params(&glm).is_some());
        let kimi = model_entry(&info, "m1 (kimi)").unwrap();
        assert_eq!(kimi.to_json(), r#"{"params":{},"id":"kimi-id"}"#);
        assert_eq!(budget_params(&kimi), None);
        assert_eq!(model_entry(&info, "m2"), None);
    }

    #[test]
    fn the_rpd_count_is_the_series_value_rounded_down() {
        let one = |v: &str| {
            format!(r#"{{"status":"success","data":{{"result":[{{"value":[1,{v}]}}]}}}}"#)
        };
        assert_eq!(rpd_count(&one("\"1234.7\"")), Some(1234));
        assert_eq!(rpd_count(&one("12")), Some(12));
        assert_eq!(
            rpd_count(r#"{"data":{"result":[]}}"#),
            Some(0),
            "no series: 0"
        );
        assert_eq!(rpd_count(&one("\"NaN\"")), None);
        assert_eq!(rpd_count(&one("\"-3\"")), None);
        assert_eq!(rpd_count("not json"), None);
    }

    #[test]
    fn paced_counts_the_runs_on_the_route_since_the_cut() {
        let h = json::parse(
            r#"{"harnesses":{"go":{"source":"go","models":{"opus":"go/glm-5.3"},"launcher":"opencode"},
                "claude":{"source":"claude","models":{"opus":"glm-5.3"}}}}"#,
        )
        .unwrap();
        let cut = clock::from_utc_iso("2026-11-19T10:00:00Z").unwrap();
        let stream = r#"{"agent":"go","model":"opus","started":"2026-11-19T10:00:00.123Z"}
            {"agent":"go","model":"opus","started":"2026-11-19T11:00:00Z"}
            {"agent":"go","model":"opus","started":"2026-11-19T09:59:59Z"}
            {"agent":"go","model":"sonnet","started":"2026-11-19T11:00:00Z"}
            {"agent":"claude","model":"opus","started":"2026-11-19T11:00:00Z"}
            {"agent":"go","model":"opus","started":null}
            {"model":"opus","started":"2026-11-19T11:00:00Z"}"#;
        assert_eq!(paced_count(stream, &h, "go", "glm-5.3", cut), Some(2));
        let twice = r#"{"slug":"a","agent":"go","model":"opus","started":"2026-11-19T11:00:00Z"}
            {"slug":"a","agent":"go","model":"opus","started":"2026-11-19T11:00:00Z","state":"done"}"#;
        assert_eq!(paced_count(twice, &h, "go", "glm-5.3", cut), Some(1));
        assert_eq!(paced_count("", &h, "go", "glm-5.3", cut), Some(0));
        assert_eq!(paced_count("[1]", &h, "go", "glm-5.3", cut), None);
        assert_eq!(
            paced_count(r#"{"started":5}"#, &h, "go", "glm-5.3", cut),
            None
        );
        assert_eq!(
            drop_fraction("2026-11-19T10:00:00.5Z"),
            "2026-11-19T10:00:00Z"
        );
        assert_eq!(drop_fraction("a.b.12c"), "a.bc");
    }

    fn probe(s: &Scratch) -> Probe {
        Probe {
            cache: s.0.join("cache"),
            ttl: 300,
            harnesses: s.0.join("no-harnesses.json"),
            lib: s.0.join("no-lib"),
            now: 0,
            queue: None,
        }
    }

    #[test]
    fn a_shared_queue_listing_is_read_from_its_files() {
        let s = Scratch::new("route-queue");
        let dir = s.0.join("queue");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("active.json"), "{\"slug\":\"a\"}\n").unwrap();
        fs::write(dir.join("done-since-2026-11-19.json"), "{\"slug\":\"d\"}\n").unwrap();
        let p = Probe {
            queue: Some(dir),
            ..probe(&s)
        };
        assert_eq!(
            p.queue_since("2026-11-19").as_deref(),
            Some("{\"slug\":\"a\"}\n{\"slug\":\"d\"}\n")
        );
    }

    #[test]
    fn a_route_verdict_is_read_from_its_cache_while_fresh_or_held() {
        let s = Scratch::new("route-cache");
        let p = probe(&s);
        fs::create_dir_all(&p.cache).unwrap();
        let cache = p.cache.join("route-m1__glm_.txt");
        fs::write(&cache, "the gateway refuses m1 (glm): spent").unwrap();
        assert_eq!(
            p.route_refused("/k/key", "m1 (glm)"),
            "the gateway refuses m1 (glm): spent"
        );
        // Past its TTL a held refusal is still read; with no hold it is probed again, and with no
        // gateway url the route reads as room, cached so.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(600);
        fs::File::options()
            .write(true)
            .open(&cache)
            .unwrap()
            .set_modified(old)
            .unwrap();
        fs::write(
            with_suffix(&cache, ".until"),
            format!("{}\n", clock::now() + 3600),
        )
        .unwrap();
        assert_eq!(
            p.route_refused("/k/key", "m1 (glm)"),
            "the gateway refuses m1 (glm): spent"
        );
        fs::remove_file(with_suffix(&cache, ".until")).unwrap();
        assert_eq!(p.route_refused("/k/key", "m1 (glm)"), "");
        assert_eq!(fs::read_to_string(&cache).unwrap(), "");
    }

    #[test]
    fn a_host_that_did_not_answer_is_not_asked_again_within_the_ttl() {
        let s = Scratch::new("route-remote");
        let p = probe(&s);
        fs::create_dir_all(&p.cache).unwrap();
        fs::write(p.cache.join("host-razer.failed"), "255\n").unwrap();
        assert_eq!(p.read_remote("razer", "agy", "/s"), None);
        assert_eq!(
            p.read_remote("asus", "agy", "/s"),
            None,
            "no fleet-hosts.sh"
        );
    }

    #[test]
    fn count_unit_takes_one_ascii_unit() {
        assert_eq!(count_unit("5d"), Some((5, 86400)));
        assert_eq!(count_unit("5\u{e9}"), None);
        assert_eq!(count_unit("d"), None);
        assert_eq!(count_unit(""), None);
    }

    #[test]
    fn no_model_or_no_gateway_is_no_refusal() {
        let s = Scratch::new("route-gw");
        let p = probe(&s);
        assert_eq!(p.gateway_refused("/k/key", "", "team"), "");
        assert_eq!(p.gateway_get("/k/key", "/key/info"), None);
        assert_eq!(p.route_rpd("a\"b", "100"), "");
        assert_eq!(p.route_paced("/k/key", "go", "go", "1"), None);
    }
}
