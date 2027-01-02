//! The usage readers and their caches: each Claude account's plan windows (one 1-token call on the
//! messages endpoint, whose ratelimit headers carry them), each source's reading (Codex rollouts,
//! agy's /usage, the gateway's key and team budgets, or the host= row's own host), the session
//! rate Prometheus measures, the 24 h spend, and the loop that turns them into usage rows (usage.rs)
//! for the report verbs (cli.rs). Every reading is cached under the probe's cache dir for its TTL.

use super::accounts::{accounts_in, stdout_utf8, Ctx};
use super::base::{self, Base, RowRead};
use super::lives;
use super::read;
use super::route::{source_host, Probe};
use super::sources::{self, Conf, Source};
use super::token;
use super::usage::{self, Inputs};
use crate::env_set;
use agent_core::files::written_ago;
use fleet_base::json::{self, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The window a reading without its own length covers: a week, in seconds.
const WEEK: i64 = 604800; // mechanism: the plan window is a week, no operator choice.

const SESSION_RATE: &str = "0.07";
const CLAUDE_SESSION_RATE: &str = "0.25";

const MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";

/// What the readers work from: the probe (cache, TTL, harnesses.json, fleet-host-run, the Prometheus reader, the clock),
/// the sources file and this host's name, the process table and home, and the settings cli.rs's
/// `Env` read from pace.conf.
pub struct Reader<'a> {
    pub probe: &'a Probe,
    pub sources: String,
    pub me: String,
    pub proc: PathBuf,
    pub home: PathBuf,
    /// PACE_SLACK_PCT and RESERVE_PCT as written, scaled by the machine-mode level per pass.
    pub slack: String,
    pub reserve: String,
    /// How long a measured session rate is kept, seconds.
    pub rate_ttl: i64,
    /// The fleet state document, which has the other machines' sessions, and the age in seconds
    /// past which it is stale.
    pub fleet_state: PathBuf,
    pub fleet_stale: i64,
}

/// The cache file's text when it is nonempty and written less than `ttl` seconds ago.
fn fresh(p: &Path, ttl: i64) -> Option<String> {
    let text = fs::read_to_string(p).ok().filter(|t| !t.is_empty())?;
    written_ago(p).is_some_and(|a| a < ttl).then_some(text)
}

/// The first line of `text` less its CR, `no answer` when it has none: why a probe got no headers.
fn first_line(text: &str) -> String {
    let l = text.lines().next().unwrap_or("").replace('\r', "");
    if l.is_empty() {
        "no answer".into()
    } else {
        l
    }
}

/// The probe call's body: the haiku model harnesses.json names, and Claude Code's own system line
/// (any other call is refused 429 with no headers).
pub fn probe_body(harnesses: Option<&Value>) -> Option<String> {
    let model = harnesses?.at("models").at("claude").at("haiku").as_str()?;
    let msg = Value::obj(vec![
        ("role", Value::Str("user".into())),
        ("content", Value::Str("hi".into())),
    ]);
    Some(
        Value::obj(vec![
            ("model", Value::Str(model.into())),
            ("max_tokens", Value::Num(1.0)),
            (
                "system",
                Value::Str("You are Claude Code, Anthropic's official CLI for Claude.".into()),
            ),
            ("messages", Value::Arr(vec![msg])),
        ])
        .to_json(),
    )
}

/// The first JSON document of agy's answer, null when it has none.
fn first_doc(out: &str) -> Result<Value, String> {
    let mut first = None;
    for doc in json::stream(out) {
        let Ok((v, _)) = doc else {
            return Err("/usage answered no JSON".into());
        };
        first.get_or_insert(v);
    }
    Ok(first.unwrap_or(Value::Null))
}

fn window(b: &Value) -> Option<&str> {
    b.at("window").as_str()
}

fn remaining(b: &Value) -> Option<f64> {
    b.at("remaining_fraction").as_f64()
}

/// The buckets of `stem` in a /usage answer: those whose id is `<stem>-<window>`.
fn stem_buckets<'a>(u: &'a Value, stem: &str) -> Vec<&'a Value> {
    u.at("command")
        .at("data")
        .at("groups")
        .items()
        .iter()
        .flat_map(|g| g.at("buckets").items())
        .filter(|b| b.at("id").as_str() == Some(&format!("{stem}-{}", b.at("window").text())))
        .collect()
}

/// Why the buckets of `stem` cannot be read: no weekly one, a window of another name, or one
/// with no remaining fraction.
fn bucket_fault(b: &[&Value], stem: &str) -> Option<String> {
    if b.iter().all(|x| window(x) != Some("weekly")) {
        return Some(format!("no bucket {stem}-weekly in /usage"));
    }
    if b.iter()
        .any(|x| !matches!(window(x), Some("weekly" | "5h")))
    {
        let names = Value::Arr(b.iter().map(|x| x.at("window").clone()).collect());
        return Some(format!(
            "a window of unknown name {} in {stem}",
            names.to_json()
        ));
    }
    b.iter()
        .any(|x| remaining(x).is_none())
        .then(|| format!("a bucket of {stem} with no remaining_fraction"))
}

/// agy's `/usage` answer read into the usage endpoint's shape for the `<stem>-weekly` and
/// `<stem>-5h` buckets, or why it cannot be.
pub fn agy_usage(out: &str, stem: &str) -> Result<Value, String> {
    let u = first_doc(out)?;
    if u.at("status").as_str() != Some("SUCCESS") {
        let (nothing, none) = (Value::Str("nothing".into()), Value::Str(String::new()));
        return Err(format!(
            "/usage answered {}: {}",
            u.or("status", &nothing).text(),
            u.or("error", &none).text()
        ));
    }
    let b = stem_buckets(&u, stem);
    if let Some(why) = bucket_fault(&b, stem) {
        return Err(why);
    }
    let win = |w: &str| {
        b.iter()
            .find(|x| window(x) == Some(w))
            .map_or(Value::Null, |x| {
                let used = ((1.0 - remaining(x).unwrap_or(0.0)) * 1000.0).round() / 10.0;
                Value::obj(vec![
                    ("utilization", Value::Num(used)),
                    ("resets_at", x.at("reset_time").clone()),
                ])
            })
    };
    let reached = b.iter().any(|x| remaining(x).is_some_and(|f| f <= 0.0));
    Ok(Value::obj(vec![
        ("plan", Value::Null),
        ("five_hour", win("5h")),
        ("seven_day", win("weekly")),
        ("paced", Value::Bool(true)),
        ("reached", Value::Bool(reached)),
    ]))
}

/// The Prometheus query of the measured session rate: week percent per working session-hour over
/// the last 6 h, of the Claude accounts or of one source. Only the accounts the numerator has a
/// 6h-old sample for count their working sessions. The week is spent by every machine, so the
/// published working cost counts every machine's sessions too (lives.rs `others`).
pub fn rate_query(source: Option<&str>) -> String {
    let sel = match source {
        Some(s) => format!("account=\"{s}\""),
        None => "kind=~\"claude|\"".into(),
    };
    format!(
        "sum(clamp_min(max by (account) (claude_account_week_used_percent{{{sel}}}) - max by (account) (claude_account_week_used_percent{{{sel}}} offset 6h), 0)) / sum(avg_over_time((max by (account) (claude_account_working_cost{{{sel}}}))[6h:5m]) and on (account) max by (account) (claude_account_week_used_percent{{{sel}}} offset 6h)) / 6"
    )
}

/// A Prometheus sample's value as a number (its value pair's second item, a string).
fn prom_num(r: &Value) -> Option<f64> {
    match r.at("value").items().get(1)? {
        Value::Str(s) => s.trim().parse().ok(),
        other => other.as_f64(),
    }
}

/// The first result of a Prometheus answer as a number.
fn first_result(text: &str) -> Option<f64> {
    let v = json::parse(text)?;
    prom_num(v.at("data").at("result").items().first()?)
}

/// Dollars each email spent in the last 24 h, from a Prometheus answer; `None` when it is not one.
pub fn spend_of(text: &str) -> Option<Value> {
    let v = json::parse(text)?;
    let mut out = Value::Obj(Vec::new());
    for r in v.at("data").at("result").items() {
        let none = Value::Str(String::new());
        let key = r.at("metric").or("user_email", &none).text();
        out.put(&key, Value::Num(prom_num(r)?));
    }
    Some(out)
}

/// The installed Claude Code's version, for the probe's User-Agent; read once per process, `2`
/// when `claude --version` says nothing.
fn claude_version() -> &'static str {
    static VER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VER.get_or_init(|| {
        stdout_utf8(
            Command::new("claude")
                .arg("--version")
                .stderr(Stdio::null()),
        )
        .and_then(|v| v.split_whitespace().next().map(str::to_string))
        .unwrap_or_else(|| "2".into())
    })
}

/// The response headers of one probe call with token `tok` and `body`, empty when curl gave none.
/// The token goes in on stdin (-K -): argv is readable by every process on the machine.
fn probe_headers(tok: &str, body: &str) -> String {
    let mut curl = Command::new("curl");
    curl.args(["-sS", "-m", "10", "-K", "-", "-D", "-", "-o", "/dev/null"])
        .arg(MESSAGES_URL)
        .args(["-H", "anthropic-version: 2023-06-01"])
        .args(["-H", "anthropic-beta: oauth-2025-04-20"])
        .arg("-H")
        .arg(format!(
            "User-Agent: claude-cli/{} (external, cli)",
            claude_version()
        ))
        .args(["-H", "x-app: cli", "-H", "content-type: application/json"])
        .args(["-d", body])
        .stderr(Stdio::null());
    let header = format!("header = \"Authorization: Bearer {tok}\"\n");
    token::run_with_stdin(&mut curl, header.as_bytes(), Stdio::piped())
        .map(|(_, out)| String::from_utf8_lossy(&out).into_owned())
        .unwrap_or_default()
}

/// `m` on stderr under `who`, and no reading.
fn say(who: &str, m: &str) -> Option<String> {
    eprintln!("claude-acct: {who}: {m}");
    None
}

fn number(what: &str, v: &str) -> Result<f64, String> {
    v.trim()
        .parse()
        .map_err(|_| format!("{what} is not a number: {v}"))
}

impl Reader<'_> {
    fn cache(&self) -> &Path {
        &self.probe.cache
    }

    /// `body` written to `<cache>/<file>` through a temp file beside it, so a reader never sees half
    /// of it; false when it could not be.
    fn keep(&self, file: &str, body: &str) -> bool {
        fs::create_dir_all(self.cache()).is_ok()
            && agent_core::files::replace(&self.cache().join(file), body).is_ok()
    }

    /// Account `name`'s windows, in the usage endpoint's shape. The usage endpoint refuses the
    /// setup token (403), but every call on the messages endpoint answers with the plan's windows
    /// in its anthropic-ratelimit-unified-* headers, so one 1-token call reads them; a call refused
    /// at the limit still carries them. No token is no call: the token reader's own line (rbw
    /// locked) says why, so a failed read names its fix.
    pub fn fetch(&self, name: &str) -> Option<String> {
        let file = format!("{name}.json");
        if let Some(t) = fresh(&self.cache().join(&file), self.probe.ttl) {
            return Some(t);
        }
        let ctx = Ctx::new(&fleet_base::checkout::local().ok()?);
        let tok = token::token_of(&ctx, name)?;
        let Some(body) = probe_body(self.probe.harnesses().as_ref()) else {
            eprintln!(
                "claude-acct: {name} usage read failed: {} names no models.claude.haiku for the probe",
                self.probe.harnesses.display()
            );
            return None;
        };
        let hdrs = probe_headers(&tok, &body);
        match read::ratelimit(&hdrs) {
            Some(v) => {
                let text = format!("{}\n", v.to_json());
                self.keep(&file, &text);
                Some(text)
            }
            None => {
                eprintln!(
                    "claude-acct: {name} usage read failed: {}",
                    first_line(&hdrs)
                );
                None
            }
        }
    }

    /// agy's /usage for the buckets of `stem`. A failed read is remembered for TTL
    /// (`agy-<stem>.failed`, its reason), so a machine where agy is logged out costs one wait a TTL.
    pub fn read_agy(&self, stem: &str) -> Option<String> {
        let failed = self.cache().join(format!("agy-{stem}.failed"));
        if failed.is_file() {
            if let Some(a) = written_ago(&failed).filter(|a| *a < self.probe.ttl) {
                let why = fs::read_to_string(&failed).unwrap_or_default();
                eprintln!(
                    "claude-acct: agy: {why} (read {a} s ago; retried after {} s)",
                    self.probe.ttl
                );
                return None;
            }
        }
        fs::create_dir_all(self.cache()).ok()?;
        let bound = "30"; // mechanism: a guard on a hung agy call
        let out = fleet_base::output(
            Command::new("timeout")
                .args([
                    "-k",
                    "5",
                    bound,
                    "agy",
                    "--output-format",
                    "json",
                    "-p",
                    "/usage",
                ])
                .current_dir(self.cache())
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        );
        let read = match out {
            Ok(o) if o.status.success() => agy_usage(&String::from_utf8_lossy(&o.stdout), stem),
            out => {
                use std::os::unix::process::ExitStatusExt;
                let rc = out.map_or(127, |o| {
                    o.status
                        .code()
                        .unwrap_or_else(|| 128 + o.status.signal().unwrap_or(0))
                });
                Err(format!(
                    "/usage failed or timed out (exit {rc}): not logged in, or not installed"
                ))
            }
        };
        match read {
            Ok(v) => {
                let _ = fs::remove_file(&failed);
                Some(format!("{}\n", v.to_json()))
            }
            Err(why) => {
                agent_core::files::report_write(&failed, fs::write(&failed, &why));
                eprintln!("claude-acct: agy: {why}");
                None
            }
        }
    }

    /// The reading of a source that is not a Claude account, cached for TTL (a Codex one only until
    /// Codex refuses a run, which its rollouts show at once). A host= row is read on its host.
    pub fn fetch_source(&self, s: &Source) -> Option<String> {
        let (name, kind, r) = (&s.name, s.kind.as_str(), &s.reference);
        let file = format!("{name}.json");
        let cache = self.cache().join(&file);
        if let Some(t) = fresh(&cache, self.probe.ttl) {
            if !(kind == "codex" && read::refused_since(Path::new(r), &cache)) {
                return Some(t);
            }
        }
        let src = fs::read_to_string(&self.sources).unwrap_or_default();
        let out = match source_host(&src, &self.me, name) {
            Some(host) => self.probe.read_remote(&host, name, &self.sources)?,
            None => self.read_source(s)?,
        };
        let out = out.trim_end_matches('\n');
        if out.is_empty() {
            return None;
        }
        let text = format!("{out}\n");
        self.keep(&file, &text).then_some(text)
    }

    fn read_source(&self, s: &Source) -> Option<String> {
        let r = &s.reference;
        match s.kind.as_str() {
            "codex" => match read::codex(r, self.probe.now as f64, WEEK as f64) {
                Ok(v) => Some(v.to_json()),
                Err(e) => say("codex", &e),
            },
            kind @ ("litellm-key" | "litellm-team") => self.read_litellm(&s.name, kind, r),
            "agy" => self.read_agy(r),
            kind => say(
                &s.name,
                &format!("unknown kind '{kind}' (codex, agy, litellm-key, litellm-team)"),
            ),
        }
    }

    /// A gateway budget: the key's own (`litellm-key`) or its team's, with the refusal the
    /// gateway's log shows for the key's first model.
    fn read_litellm(&self, name: &str, kind: &str, r: &str) -> Option<String> {
        if fs::File::open(r).is_err() {
            return say(name, &format!("no key file {r}"));
        }
        let get = |path: &str, field: &str| {
            self.probe
                .gateway_get(r, path)
                .and_then(|t| json::parse(&t))
                .map(|v| v.at(field).clone())
                .filter(Value::truthy)
        };
        let Some(info) = get("/key/info", "info") else {
            return say(name, "could not read the key's info from the gateway");
        };
        let models = info.at("models").items();
        let model = models.first().filter(|m| m.truthy()).map(Value::text);
        let refused = (self.probe).gateway_refused(r, model.as_deref().unwrap_or(""), &kind[8..]);
        let refused = json::parse(refused.trim()).unwrap_or(Value::Null);
        if kind == "litellm-key" {
            return read::budget(&info, &refused).map(|v| v.to_json());
        }
        let team = info.at("team_id");
        if !team.truthy() {
            return say(name, "the key is in no team");
        }
        let team = team.text();
        get(&format!("/team/info?team_id={team}"), "team_info")
            .and_then(|t| read::budget(&t, &refused))
            .map(|v| v.to_json())
            .or_else(|| {
                say(
                    name,
                    &format!("could not read team {team} from the gateway"),
                )
            })
    }

    /// The account names (a source may not take one) and the rows of the sources file, with the
    /// warnings its parse gave; none when there is no sources file.
    pub fn source_rows(&self) -> (Vec<Source>, Vec<String>) {
        let Ok(text) = fs::read_to_string(&self.sources) else {
            return (Vec::new(), Vec::new());
        };
        let names: Vec<String> = self.accounts().into_iter().map(|(n, _)| n).collect();
        let home = self.home.to_string_lossy();
        let conf = Conf {
            path: &self.sources,
            accounts: &names,
            home: &home,
        };
        sources::parse(&text, &conf)
    }

    fn accounts(&self) -> Vec<(String, String)> {
        accounts_in(&agent_core::account::accounts_file(), &self.home)
    }

    /// The week percent one working session burns an hour: Prometheus's measure over the last 6 h,
    /// of the Claude accounts or of `source`, kept for RATE_TTL; the fixed default when it has
    /// none in (0, 10). `nospend` asks Prometheus nothing and reads a kept one at any age.
    pub fn session_rate(&self, nospend: bool, source: Option<&str>) -> String {
        let (file, dflt) = match source {
            Some(s) => (format!("session_rate.{s}"), SESSION_RATE),
            None => ("session_rate".to_string(), CLAUDE_SESSION_RATE),
        };
        let path = self.cache().join(&file);
        let kept = fs::read_to_string(&path).ok().filter(|t| !t.is_empty());
        if let Some(t) = kept {
            if nospend || written_ago(&path).is_some_and(|a| a < self.rate_ttl) {
                return t.trim_end_matches('\n').to_string();
            }
        }
        if nospend {
            return dflt.to_string();
        }
        let r = self
            .probe
            .prom_q(&rate_query(source), None)
            .and_then(|t| first_result(&t))
            .filter(|r| *r > 0.0 && *r < 10.0)
            .map_or_else(|| dflt.to_string(), json::num);
        self.keep(&file, &format!("{r}\n"));
        r
    }

    fn spend_24h(&self) -> Value {
        self.probe
            .prom_q(
                "sum by (user_email) (increase(claude_code_cost_usage_USD_total[24h]))",
                None,
            )
            .and_then(|t| spend_of(&t))
            .unwrap_or(Value::Null)
    }

    /// Slack and reserve scaled by the machine-mode level (the room verdict is for automatic
    /// starts; pick's rank, which `cl` uses, keeps the conf's own reserve), then each source's own
    /// reserve scaled the same way (agent_core::machine_mode).
    fn scaled(&self, own: &[&str]) -> Vec<String> {
        let mut pairs = vec![
            ("CLAUDE_ACCT_PACE_SLACK_PCT", self.slack.as_str()),
            ("CLAUDE_ACCT_RESERVE_PCT", self.reserve.as_str()),
        ];
        pairs.extend(own.iter().map(|r| ("CLAUDE_ACCT_RESERVE_PCT", *r)));
        agent_core::machine_mode::level_scale(&pairs)
    }

    /// The rows a pass reads: each account, then (`all`) each source row, each limited to the
    /// names `only` lists when it lists any.
    fn rows_of(&self, all: bool, only: &str) -> Vec<Source> {
        let mut rows: Vec<Source> = self
            .accounts()
            .into_iter()
            .filter(|(n, _)| sources::wants(only, n))
            .map(|(name, dir)| Source {
                name,
                kind: "claude".into(),
                reference: dir,
                ..Source::default()
            })
            .collect();
        if all {
            let (src, warn) = self.source_rows();
            warn.iter().for_each(|w| eprintln!("{w}"));
            rows.extend(src.into_iter().filter(|s| sources::wants(only, &s.name)));
        }
        rows
    }

    /// The inputs of a pass, read now: the scaled slack and reserves, the 24 h spend, the claudes
    /// live now, (`all`) the running queue items' harnesses, and each row's reading, rate, read time
    /// and email. None of these moves with a pick of a dispatch round (base.rs).
    fn inputs(&self, rows: &[Source], nospend: bool, all: bool) -> Result<Base, String> {
        let own: Vec<&str> = rows
            .iter()
            .filter(|s| !s.reserve.is_empty())
            .map(|s| s.reserve.as_str())
            .collect();
        let scaled = self.scaled(&own);
        let claude_rate = match rows.iter().any(|s| s.kind == "claude") {
            true => self.session_rate(nospend, None),
            false => String::new(),
        };
        let (away, count_gap) = lives::WEIGHTS.others(
            &self.fleet_state,
            self.probe.now,
            self.fleet_stale,
            &self.accounts(),
        );
        let mut live = lives::WEIGHTS.live(&self.proc, &self.home, self.probe.now);
        live.extend(away);
        Ok(Base {
            key: base_key(nospend),
            scaled,
            spend: if nospend {
                Value::Null
            } else {
                self.spend_24h()
            },
            running: if all {
                lives::running_agents()
            } else {
                Vec::new()
            },
            lives: live,
            count_gap,
            rows: rows
                .iter()
                .map(|s| self.read_row(s, nospend, &claude_rate))
                .collect(),
        })
    }

    /// The pass's inputs: with CLAUDE_ACCT_BASE naming a file on a full pass (`all`, no `only`, the
    /// one a dispatch round's picks each make), the base kept there when it fits this pass, else
    /// read now and kept there (base.rs); read now otherwise.
    fn base(&self, rows: &[Source], nospend: bool, all: bool, only: &str) -> Result<Base, String> {
        let Some(file) = env_set("CLAUDE_ACCT_BASE").filter(|_| all && only.is_empty()) else {
            return self.inputs(rows, nospend, all);
        };
        let file = PathBuf::from(file);
        let names: Vec<&str> = rows.iter().map(|s| s.name.as_str()).collect();
        if let Some(b) = base::load(&file).filter(|b| b.fits(&base_key(nospend), &names)) {
            return Ok(b);
        }
        let t = std::time::Instant::now();
        let b = self.inputs(rows, nospend, all)?;
        base::save(&file, &b, t.elapsed().as_secs_f64());
        Ok(b)
    }

    /// What every row of a pass weighs alike: the inputs' scaled slack and reserves and spend, and
    /// the live sessions and each source's live count with the round's pending
    /// starts (CLAUDE_ACCT_PENDING) added, so each pick counts the picks before it.
    fn pass(&self, b: &Base, all: bool) -> Result<Pass, String> {
        let srclive = if all {
            let pend = lives::pending_harnesses();
            lives::source_counts(self.probe.harnesses().as_ref(), &b.running, &pend)
        } else {
            Value::Obj(Vec::new())
        };
        let mut live = b.lives.clone();
        live.extend(lives::pending_lives());
        Ok(Pass {
            slack: number("slack", &b.scaled[0])?,
            reserve: number("reserve", &b.scaled[1])?,
            default_reserve: number("--reserve", &self.reserve)?,
            own: b.scaled[2..].to_vec(),
            spend: b.spend.clone(),
            lives: live,
            count_gap: b.count_gap.clone(),
            srclive,
        })
    }

    /// Row `s`'s inputs: an account's own probe, the Claude rate and its email, a source's reading
    /// and its rate (a dollar budget has no pace: the default); an unread account's read time is
    /// its cache file's age, which outlives the TTL.
    fn read_row(&self, s: &Source, nospend: bool, claude_rate: &str) -> RowRead {
        let (text, rate) = if s.kind == "claude" {
            (self.fetch(&s.name), claude_rate.to_string())
        } else if s.kind.starts_with("litellm-") {
            (self.fetch_source(s), SESSION_RATE.to_string())
        } else {
            let rate = self.session_rate(nospend, Some(&s.name));
            (self.fetch_source(s), rate)
        };
        let usage = text.and_then(|t| object_of(&s.name, &t));
        let read_at = match (&usage, s.kind.as_str()) {
            (None, "claude") => mtime(&self.cache().join(format!("{}.json", s.name))),
            _ => String::new(),
        };
        let email = match (s.kind.as_str(), s.reference.as_str()) {
            ("claude", "") => super::core::email_of(&self.home.join(".claude.json")),
            ("claude", d) => super::core::email_of(&Path::new(d).join(".claude.json")),
            _ => String::new(),
        };
        RowRead {
            name: s.name.clone(),
            usage,
            rate,
            read_at,
            email,
        }
    }

    /// `(live, working, cost)` of row `s`: an account's sessions, a source's running and pending
    /// harnesses, counted alike.
    fn live_of(&self, s: &Source, p: &Pass) -> (f64, f64, f64) {
        if s.kind != "claude" {
            let n = p.srclive.at(&s.name).as_f64().unwrap_or(0.0);
            return (n, n, n);
        }
        lives::count(&p.lives, &s.reference)
    }

    /// One usage row (usage.rs) of `s` from its inputs `r`; `own` is its own reserve as the level
    /// scaled it.
    fn row(&self, s: &Source, r: &RowRead, p: &Pass, own: Option<&str>) -> Result<Value, String> {
        let (live, working, cost) = self.live_of(s, p);
        let (room_reserve, reserve) = match own {
            None => (p.reserve, p.default_reserve),
            Some(scaled) => (
                number("reserve", scaled)?,
                number(&format!("{}'s reserve", s.name), &s.reserve)?,
            ),
        };
        let rate = number("the session rate", &r.rate).unwrap_or_else(|e| {
            eprintln!("claude-acct: {}: {e}", s.name);
            0.0
        });
        Ok(usage::row(&Inputs {
            name: s.name.clone(),
            kind: s.kind.clone(),
            dir: s.reference.clone(),
            email: r.email.clone(),
            state: if r.usage.is_some() { "ok" } else { "unread" }.into(),
            parent: s.parent.clone(),
            max_live: s.max_live.clone(),
            alert: s.alert.clone(),
            basis: s.basis.clone(),
            run_usd: s.run_usd.clone(),
            rpd: s.rpd.clone(),
            read_at: r.read_at.clone(),
            live,
            working,
            cost,
            count_gap: match s.kind.as_str() {
                "claude" => p.count_gap.clone(),
                _ => String::new(), // its running items come from the queue, which every machine shares
            },
            spend: p.spend.clone(),
            now: self.probe.now,
            reserve,
            rate,
            slack: p.slack,
            room_reserve,
            week: WEEK,
            usage: r.usage.clone().unwrap_or(Value::Obj(Vec::new())),
        }))
    }

    /// One usage row per account the accounts file lists, then (`all`) per row of the sources
    /// file, each limited to the names `only` lists when it lists any. `nospend` asks Prometheus
    /// nothing (no 24 h spend, the kept or default rates). Rows in the usage-row model (usage.rs),
    /// folded onto their parents under `all`. The inputs may come from a dispatch round's base
    /// (`base`); the pending starts and the verdict are this call's own.
    pub fn usage(&self, nospend: bool, all: bool, only: &str) -> Result<Vec<Value>, String> {
        let rows = self.rows_of(all, only);
        if rows.is_empty() {
            return Ok(Vec::new()); // a pass with no rows reads nothing, so nothing can fail it
        }
        let b = self.base(&rows, nospend, all, only)?;
        let p = self.pass(&b, all)?;
        let mut own = p.own.iter();
        let mut out = Vec::new();
        for s in &rows {
            let mine = (!s.reserve.is_empty()).then(|| own.next().map_or("", String::as_str));
            let r = b
                .row(&s.name)
                .ok_or_else(|| format!("{}: no inputs read", s.name))?;
            out.push(self.row(s, r, &p, mine)?);
        }
        Ok(if all { usage::fold(out) } else { out })
    }
}

/// The pass shape a base is read for: a nospend pass keeps no spend and reads the kept rates.
fn base_key(nospend: bool) -> String {
    format!("nospend={nospend}")
}

/// What every row of one usage pass shares (`Reader::pass`).
struct Pass {
    slack: f64,
    reserve: f64,
    default_reserve: f64,
    /// Each source's own reserve as the level scaled it, in row order.
    own: Vec<String>,
    spend: Value,
    lives: Vec<lives::Life>,
    count_gap: String,
    srclive: Value,
}

/// A reading parsed, when it is a JSON object; said on stderr when it is not.
fn object_of(name: &str, text: &str) -> Option<Value> {
    match json::parse(text) {
        Some(v @ Value::Obj(_)) => Some(v),
        _ => {
            eprintln!(
                "claude-acct: {name}: its reading is not a JSON object: {}",
                json::head(text.trim_end(), 80)
            );
            None
        }
    }
}

/// The file's mtime in epoch seconds, empty when it is not there.
pub(crate) fn mtime(p: &Path) -> String {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(String::new(), |d| d.as_secs().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::prom::Unread;
    use fleet_base::test_util::{write, Scratch};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// What a test's Prometheus answers (unreadable while None), and each query it was asked with
    /// the default seconds it was given.
    #[derive(Default)]
    struct Prom {
        answer: RefCell<Option<String>>,
        asked: RefCell<Vec<(String, String)>>,
    }

    /// A probe over a scratch cache and a `Prom`.
    fn rate_reader(s: &Scratch) -> (Probe, Rc<Prom>) {
        let prom = Rc::new(Prom::default());
        let asked = Rc::clone(&prom);
        let probe = Probe {
            cache: s.0.join("cache"),
            ttl: 300,
            harnesses: s.0.join("h.json"),
            host_run: s.0.join("no-fleet-host-run"),
            prom: Box::new(move |q, _, secs| {
                asked.asked.borrow_mut().push((secs.into(), q.into()));
                asked.answer.borrow().clone().ok_or(Unread::Failed)
            }),
            now: 1,
        };
        (probe, prom)
    }

    fn reader(probe: &Probe) -> Reader<'_> {
        Reader {
            probe,
            sources: String::new(),
            me: "h".into(),
            proc: "/no/proc".into(),
            home: "/no/home".into(),
            slack: "5".into(),
            reserve: "10".into(),
            rate_ttl: 3600,
            fleet_state: "/no/state.json".into(),
            fleet_stale: 300,
        }
    }

    #[test]
    fn the_session_rate_comes_from_prometheus_is_kept_falls_back_and_a_pick_never_asks() {
        let s = Scratch::new("rate");
        let (probe, prom) = rate_reader(&s);
        let r = reader(&probe);
        let kept = probe.cache.join("session_rate");
        // a pick (nospend) never asks Prometheus, so `cl` off the LAN does not wait
        assert_eq!(r.session_rate(true, None), "0.25");
        assert!(!kept.exists() && prom.asked.borrow().is_empty());
        *prom.answer.borrow_mut() = Some(
            r#"{"status":"success","data":{"result":[{"metric":{},"value":[0,"0.31"]}]}}"#.into(),
        );
        assert_eq!(r.session_rate(false, None), "0.31");
        let day_old = std::time::SystemTime::now() - std::time::Duration::from_secs(86400);
        let f = fs::File::options().write(true).open(&kept).unwrap();
        f.set_modified(day_old).unwrap();
        assert_eq!(
            r.session_rate(true, None),
            "0.31",
            "nospend reads it at any age"
        );
        *prom.answer.borrow_mut() = None;
        write(&kept, "0.31\n");
        assert_eq!(r.session_rate(false, None), "0.31", "kept while fresh");
        fs::remove_file(&kept).unwrap();
        assert_eq!(
            r.session_rate(false, None),
            "0.25",
            "unreadable: the default"
        );
        // a source keeps the queue-item rate: the Claude one is a different unit (ar-1018)
        assert_eq!(r.session_rate(false, Some("codex")), "0.07");
        let asked = |source| ("5".to_string(), rate_query(source));
        assert_eq!(
            *prom.asked.borrow(),
            [asked(None), asked(None), asked(Some("codex"))]
        );
    }

    fn agy(groups: &str) -> String {
        format!(
            r#"{{"status":"SUCCESS","command":{{"data":{{"groups":[{{"buckets":{groups}}}]}}}}}}"#
        )
    }

    #[test]
    fn agy_reads_the_weekly_and_5h_buckets_of_its_stem() {
        let out = agy(
            r#"[{"id":"g-weekly","window":"weekly","remaining_fraction":0.7,"reset_time":"T1"},
                {"id":"g-5h","window":"5h","remaining_fraction":0,"reset_time":"T2"},
                {"id":"o-weekly","window":"weekly","remaining_fraction":0.1}]"#,
        );
        assert_eq!(
            agy_usage(&out, "g").unwrap().to_json(),
            r#"{"plan":null,"five_hour":{"utilization":100,"resets_at":"T2"},"seven_day":{"utilization":30,"resets_at":"T1"},"paced":true,"reached":true}"#
        );
    }

    #[test]
    fn agy_says_why_it_cannot_read_an_answer() {
        assert_eq!(agy_usage("", "g").unwrap_err(), "/usage answered nothing: ");
        assert_eq!(
            agy_usage("nope", "g").unwrap_err(),
            "/usage answered no JSON"
        );
        assert_eq!(
            agy_usage(r#"{"status":"ERROR","error":"denied"}"#, "g").unwrap_err(),
            "/usage answered ERROR: denied"
        );
        assert_eq!(
            agy_usage(
                &agy(r#"[{"id":"g-5h","window":"5h","remaining_fraction":1}]"#),
                "g"
            )
            .unwrap_err(),
            "no bucket g-weekly in /usage"
        );
        let odd = r#"[{"id":"g-weekly","window":"weekly","remaining_fraction":1},{"id":"g-day","window":"day","remaining_fraction":1}]"#;
        assert_eq!(
            agy_usage(&agy(odd), "g").unwrap_err(),
            r#"a window of unknown name ["weekly","day"] in g"#
        );
        let bare = r#"[{"id":"g-weekly","window":"weekly"}]"#;
        assert_eq!(
            agy_usage(&agy(bare), "g").unwrap_err(),
            "a bucket of g with no remaining_fraction"
        );
    }

    #[test]
    fn the_probe_names_the_haiku_model_and_claude_codes_system_line() {
        let h = json::parse(r#"{"models":{"claude":{"haiku":"claude-haiku-x"}}}"#).unwrap();
        assert_eq!(
            probe_body(Some(&h)).unwrap(),
            r#"{"model":"claude-haiku-x","max_tokens":1,"system":"You are Claude Code, Anthropic's official CLI for Claude.","messages":[{"role":"user","content":"hi"}]}"#
        );
        assert_eq!(probe_body(Some(&json::parse("{}").unwrap())), None);
        assert_eq!(probe_body(None), None);
    }

    #[test]
    fn the_rate_query_selects_the_claude_accounts_or_one_source() {
        let q = rate_query(None);
        assert!(q.starts_with(
            r#"sum(clamp_min(max by (account) (claude_account_week_used_percent{kind=~"claude|"})"#
        ));
        assert!(q.ends_with(r#"offset 6h)) / 6"#));
        assert!(
            rate_query(Some("codex")).contains(r#"claude_account_working_cost{account="codex"}"#)
        );
        // each account collapses to one series, so a new metric label still has a partner 6h back
        assert!(q.contains(
            r#"max by (account) (claude_account_week_used_percent{kind=~"claude|"} offset 6h)"#
        ));
        assert!(rate_query(Some("codex")).contains(r#"avg_over_time((max by (account) (claude_account_working_cost{account="codex"}))[6h:5m]) and on (account)"#));
    }

    #[test]
    fn prometheus_answers_read_as_a_rate_and_a_spend() {
        let a = r#"{"data":{"result":[{"metric":{"user_email":"a@x"},"value":[1,"0.25"]},{"metric":{},"value":[1,"2"]}]}}"#;
        assert_eq!(first_result(a), Some(0.25));
        assert_eq!(spend_of(a).unwrap().to_json(), r#"{"a@x":0.25,"":2}"#);
        assert_eq!(first_result(r#"{"data":{"result":[]}}"#), None);
        assert_eq!(spend_of("nope"), None);
    }

    #[test]
    fn a_probe_with_no_headers_says_what_came_back() {
        assert_eq!(first_line("HTTP/2 429\r\nx: y"), "HTTP/2 429");
        assert_eq!(first_line(""), "no answer");
    }

    #[test]
    fn a_setting_that_is_not_a_number_is_named_not_read_as_zero() {
        assert_eq!(number("reserve", " 1.5 "), Ok(1.5));
        assert_eq!(
            number("reserve", "x"),
            Err("reserve is not a number: x".into())
        );
    }

    #[test]
    fn a_name_no_account_has_gives_no_row() {
        let s = Scratch::new("rows-of");
        let (probe, _) = rate_reader(&s);
        assert!(reader(&probe).rows_of(false, "no-such-account").is_empty());
    }

    #[test]
    fn a_sources_live_count_is_its_running_harnesses() {
        let s = Scratch::new("live-of");
        let (probe, _) = rate_reader(&s);
        let pass = Pass {
            slack: 5.0,
            reserve: 10.0,
            default_reserve: 10.0,
            own: Vec::new(),
            spend: Value::Null,
            lives: Vec::new(),
            count_gap: String::new(),
            srclive: json::parse(r#"{"codex":2}"#).unwrap(),
        };
        let row = |name: &str| Source {
            name: name.into(),
            kind: "codex".into(),
            ..Source::default()
        };
        let live = |name| reader(&probe).live_of(&row(name), &pass);
        assert_eq!(live("codex"), (2.0, 2.0, 2.0));
        assert_eq!(live("go"), (0.0, 0.0, 0.0));
    }
}
