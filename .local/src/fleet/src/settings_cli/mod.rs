//! `settings`: every operator-tunable setting with the value in force, and the one way to set or end
//! an override of one without a PR (`usage.txt`; usage and troubleshooting:
//! `.local/src/docs/settings.md`). The registry types and bounds each setting; its default stays in
//! git (a conf line, or the registry row); an override or window only lays over it, and
//! [`agent_core::settings`] reads all three for every caller and writes the overrides file
//! ([`agent_core::settings::write`]).
//!
//! KEY is namespaced, `<group>.<NAME>`. A time is anything [`fleet_base::clock::epoch_of`] reads
//! (`tomorrow 22:00`, `2026-11-24T22:00`, `@1795586400`). A set takes only a value of the
//! setting's type inside its registry bounds. A window beats the standing override; when it ends,
//! the standing one or the default is back with no timer. A standing override left past stale_days
//! is a second default: stale lists it, promote makes it the default, end drops it.

mod history;
mod list;
mod promote;

use agent_core::caller;
use agent_core::settings::write::{self as w, Kept, NoRow, Row};
use agent_core::settings::{self, Change, Paths, Settings};

const SETTINGS_USAGE: &str = include_str!("usage.txt");
const TOOL: &str = "settings";

/// How a verb stops short of its answer.
pub(crate) enum Stop {
    /// `settings: MSG` on stderr, exit 1.
    Die(String),
    /// The usage on stderr, exit 2.
    Usage,
}

type Done = Result<i32, Stop>;

fn die<T>(msg: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Die(msg.into()))
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let cx = Cx::new();
    let r = match a.split_first() {
        None => list::run(&cx, &[]),
        Some((&("--json" | "--group"), _)) => list::run(&cx, &a),
        Some((verb, rest)) => match *verb {
            "get" => cx.get(rest),
            "set" => cx.set(rest),
            "end" => cx.end(rest),
            "history" => history::run(&cx, rest),
            "stale" => cx.stale(rest),
            "why" => cx.why(rest),
            "promote" => promote::run(&cx, rest),
            "env" => cx.env(rest),
            "overrides" => cx.overrides(rest),
            _ => Err(Stop::Usage),
        },
    };
    match r {
        Ok(rc) => rc,
        Err(Stop::Die(m)) => {
            settings::say(TOOL, &m);
            1
        }
        Err(Stop::Usage) => {
            eprint!("{SETTINGS_USAGE}");
            2
        }
    }
}

/// The layer's paths and clock, read once for the call.
pub(crate) struct Cx {
    pub paths: Paths,
    pub now: i64,
}

/// A short local time, the one the fleet line prints: `Mon 07 13:00`.
pub(crate) fn at(t: &str) -> String {
    fleet_base::clock::local_wd_hm(t.trim().parse::<f64>().map_or(0, |n| n as i64))
}

/// A `source` answer as words: default, override, or window to its end.
pub(crate) fn source_text(src: &str) -> String {
    match src.strip_prefix("window ") {
        Some(u) => format!("window to {}", at(u)),
        None => src.to_string(),
    }
}

impl Cx {
    fn new() -> Cx {
        // a conf path's root: this checkout, which also holds the registry's fixture promote changes
        let repo = fleet_base::checkout::local()
            .map(|l| settings::checkout(&l))
            .unwrap_or_default();
        let paths = Paths::from_env(&repo);
        Cx {
            now: paths.now,
            paths,
        }
    }

    fn reg(&self) -> String {
        self.paths.registry.display().to_string()
    }

    /// The registry read, or the line naming it.
    pub(crate) fn ready(&self) -> Result<Settings, Stop> {
        Settings::load(self.paths.clone())
            .map_err(|_| Stop::Die(format!("cannot read the settings registry {}", self.reg())))
    }

    /// The registry read, with KEY a setting in it.
    pub(crate) fn known(&self, key: &str) -> Result<Settings, Stop> {
        let s = self.ready()?;
        if !s.has(key) {
            return die(format!(
                "'{key}' is not a setting in {} (settings lists them)",
                self.reg()
            ));
        }
        Ok(s)
    }

    /// The overrides file's rows that have not ended, one `key|value|from|until|by` a line.
    pub(crate) fn live(&self) -> Result<String, Stop> {
        settings::text_if_there(&self.paths.overrides)
            .map(|t| settings::live_rows(&t.unwrap_or_default(), self.now as f64))
            .map_err(Stop::Die)
    }

    /// Who runs this: agent-web for a run by the hub's audited routes (AGENT_AUDITED is the runner's
    /// pid, this tool's parent, the same test as audit_append in lib/audit.sh) that carries no agent
    /// session (kblab uses that runner too, for the caller it finds), else hand. It names the writer
    /// and grants nothing: `Settings::refusal` decides.
    pub(crate) fn actor() -> String {
        let audited =
            fleet_base::var("AGENT_AUDITED") == std::os::unix::process::parent_id().to_string();
        if audited && settings::agent_session().is_none() {
            "agent-web".into()
        } else {
            "hand".into()
        }
    }

    /// The history line of a change, warning when it could not be written.
    fn log(&self, op: &str, key: &str, v: &str, f: &str, u: &str, by: &str) {
        if settings::log(&self.paths, op, key, v, f, u, by).is_err() {
            eprintln!(
                "settings: the {op} is in force but {} was not written",
                self.paths.history().display()
            );
        }
    }

    /// Nothing when this run may CHANGE KEY; else the refusal logged, by the agent session it came from, the caller's
    /// kind when that is why (it is not the human; a locked key is refused to everyone), or BY, and its words.
    fn allowed(
        &self,
        s: &Settings,
        (key, change): (&str, Change),
        v: &str,
        by: &str,
    ) -> Result<(), Stop> {
        let Some(why) = s.refusal(key, change) else {
            return Ok(());
        };
        let who = settings::agent_session().unwrap_or_else(|| {
            match caller::current().kind {
                other if other != caller::Kind::Human && !s.locked(key) => other.as_str(),
                _ => by,
            }
            .to_string()
        });
        self.log("refused", key, v, "", "", &who);
        die(why)
    }

    /// The rows an edit of KEY starts from, a malformed row of it dropped and named.
    fn kept(&self, s: &Settings, text: &str, key: &str) -> Kept {
        let kept = w::keep_rows(text, key, |r: &Row| s.row_ok(&r.k, &r.v, &r.f, &r.u));
        for r in &kept.dropped {
            eprintln!("settings: dropped a malformed {key} row: {}", r.line());
        }
        kept
    }

    /// One write of the overrides file; Err is the edit's refusal or the write's failure.
    fn write(&self, edit: impl FnOnce(&str) -> Result<String, String>) -> Result<(), Stop> {
        w::write(&self.paths, edit).map_err(Stop::Die)
    }

    /// The value in force and its source, as set and end report it.
    fn in_force(s: &Settings, key: &str) -> String {
        let v = s.get(key).unwrap_or_default();
        format!("{v} ({})", source_text(&s.source(key).unwrap_or_default()))
    }

    /// A time argument as epoch seconds.
    fn epoch(t: &str) -> Result<i64, Stop> {
        fleet_base::clock::epoch_of(t)
            .map_or_else(|| die(format!("cannot read the time '{t}'")), Ok)
    }

    fn get(&self, rest: &[&str]) -> Done {
        let [key] = rest else { return Err(Stop::Usage) };
        let s = self.known(key)?;
        match s.get(key) {
            Ok(v) if !v.is_empty() => {
                println!("{v}");
                Ok(0)
            }
            Ok(_) => Ok(1),
            Err(e) => {
                settings::say(TOOL, &e);
                Ok(1)
            }
        }
    }

    fn set(&self, rest: &[&str]) -> Done {
        let [key, value, opts @ ..] = rest else {
            return Err(Stop::Usage);
        };
        let [from, until, dur, ask] = set_flags(opts)?;
        let s = self.known(key)?;
        let mut by = Self::actor();
        self.allowed(&s, (key, Change::Set), value, &by)?;
        s.check(key, value).map_err(Stop::Die)?;
        if !ask.is_empty() {
            by.push_str(&format!(" (ask {ask})"));
        }
        if !until.is_empty() && !dur.is_empty() {
            return die("--for and --until both end a window; give one");
        }
        let now = self.now;
        if until.is_empty() && dur.is_empty() {
            return self.set_standing(&s, [key, value, from], now, &by);
        }
        let from = if from.is_empty() {
            now
        } else {
            Self::epoch(from)?
        };
        let until = if dur.is_empty() {
            Self::epoch(until)?
        } else {
            from.checked_add(seconds_of(dur)?)
                .ok_or_else(|| Stop::Die(format!("--for {dur} runs past the end of time")))?
        };
        window_fits((from, until), now, s.window_max_days(), &self.reg()).map_err(Stop::Die)?;
        self.write(|t| {
            w::put_window(&self.kept(&s, t, key), key, value, (from, until), now, &by).map_err(|r| {
                format!(
                    "it overlaps the {key} window {} from {} until {}; end that one first (settings end {key} @{})",
                    r.v,
                    at(&r.f),
                    at(&r.u),
                    r.f
                )
            })
        })?;
        let (f, u) = (from.to_string(), until.to_string());
        self.log("set", key, value, &f, &u, &by);
        let s = self.ready()?;
        println!(
            "{key}: {value} from {} until {}; in force now: {}",
            at(&f),
            at(&u),
            Self::in_force(&s, key)
        );
        Ok(0)
    }

    /// `set` with no window end: a standing override from now.
    fn set_standing(
        &self,
        s: &Settings,
        [key, value, from]: [&str; 3],
        now: i64,
        by: &str,
    ) -> Done {
        if !from.is_empty() {
            return die("--from needs --until or --for: a standing override starts now");
        }
        if let Some(why) = s.needs_end(key, value) {
            return die(why); // gate: settings-raise-needs-end
        }
        self.write(|t| Ok(w::put_standing(&self.kept(s, t, key), key, value, now, by)))?;
        self.log("set", key, value, &now.to_string(), "", by);
        println!("{key}: {value}, standing, until settings end {key}");
        Ok(0)
    }

    fn end(&self, rest: &[&str]) -> Done {
        let (key, from) = match rest {
            [k] => (*k, None),
            [k, f] => (*k, Some(*f)),
            _ => return Err(Stop::Usage),
        };
        let live = self.live()?;
        let has_row = |k: &str| live.lines().any(|l| l.split('|').next() == Some(k));
        // an override of a key the registry dropped is read by nothing: anyone may end it, so stale
        // clears
        if let Ok(s) = Settings::load(self.paths.clone()) {
            if !s.has(key) && has_row(key) {
                let from = from.map(Self::epoch).transpose()?;
                self.drop_row(&s, key, from)?;
                let f = from.map_or_else(String::new, |f| f.to_string());
                self.log("end", key, "", &f, "", &Self::actor());
                println!("{key}: ended; the registry has no such key, so nothing read it");
                return Ok(0);
            }
        }
        let s = self.known(key)?;
        let by = Self::actor();
        let from = from.map(Self::epoch).transpose()?;
        // a malformed row is damage, not a value someone chose: anyone may drop it, so its readers
        // resume. The skip is the malformed row's alone: a well-formed window beside the damage is a
        // choice, and an end that names one takes it, so the refusal guards it as ever
        let named = from.is_some_and(|f| {
            live.lines().map(Row::parse).any(|r| {
                r.k == key
                    && r.f == f.to_string()
                    && agent_core::digits(&r.u)
                    && r.u.parse::<i64>().unwrap_or(0) > self.now
                    && s.row_ok(&r.k, &r.v, &r.f, &r.u)
            })
        });
        if s.override_of(key).is_ok() || named {
            self.allowed(&s, (key, Change::End), "", &by)?;
        }
        self.drop_row(&s, key, from)?;
        let f = from.map_or_else(String::new, |f| f.to_string());
        self.log("end", key, "", &f, "", &by);
        let s = self.ready()?;
        let v = s.get(key).unwrap_or_default();
        println!(
            "{key}: {v} now ({})",
            source_text(&s.source(key).unwrap_or_default())
        );
        Ok(0)
    }

    fn drop_row(&self, s: &Settings, key: &str, from: Option<i64>) -> Result<(), Stop> {
        let now = self.now;
        self.write(|t| {
            w::drop_row(&self.kept(s, t, key), key, from, now).map_err(|e| match e {
                NoRow::Standing => format!("{key} has no standing override (a window ends by its start: settings end {key} <from>; settings lists them)"),
                NoRow::Window => format!(
                    "{key} has no window that starts at {} and has not ended",
                    at(&from.unwrap_or(0).to_string())
                ),
            })
        })
    }

    /// Each stale standing override, its age and the two ways out, then each override of a key the
    /// registry no longer has and the one way out: exit 1 when there is one, 0 when none, 2 when the
    /// file or the registry cannot be read.
    fn stale(&self, rest: &[&str]) -> Done {
        if !rest.is_empty() {
            return Err(Stop::Usage);
        }
        let file = &self.paths.overrides;
        let text = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(_) if !file.exists() => String::new(),
            Err(_) => {
                eprintln!("settings: cannot read {}", file.display());
                return Ok(2);
            }
        };
        let max = crate::core_cli::settings::stale_days().map_err(|e| Stop::Die(e.into()))?;
        let reg = Settings::load(self.paths.clone()).ok();
        let now = self.now as f64;
        let orphans = reg
            .as_ref()
            .map_or_else(String::new, |s| s.orphans(&text, now));
        let orphan = |k: &str| orphans.lines().any(|l| l.split('|').next() == Some(k));
        let mut rc = 0;
        for l in settings::stale(&text, now, max).lines() {
            let f: Vec<&str> = l.splitn(4, '|').collect();
            let [k, v, since, d] = f[..] else { continue };
            if k.is_empty() || orphan(k) {
                continue; // an orphan is listed below: promote has no default to fold it into
            }
            println!("{k} {v}: standing since {} ({d} days, over {}); settings promote {k} folds it into its default, settings end {k} drops it", at(since), fleet_base::json::num(max));
            rc = 1;
        }
        for l in orphans.lines() {
            let f: Vec<&str> = l.splitn(4, '|').collect();
            let [k, v, from, until] = f[..] else { continue };
            if k.is_empty() {
                continue;
            }
            let (what, end) = if until.is_empty() {
                (format!("standing since {}", at(from)), String::new())
            } else {
                (
                    format!("a window from {} until {}", at(from), at(until)),
                    format!(" @{from}"),
                )
            };
            println!("{k} {v}: {what}, but {k} is not in {}, so nothing reads it; settings end {k}{end} drops it", self.reg());
            rc = 1;
        }
        if reg.is_none() {
            eprintln!("settings: cannot read the settings registry {}, so no override of a key it dropped is listed", self.reg());
            return Ok(2);
        }
        Ok(rc)
    }

    fn why(&self, rest: &[&str]) -> Done {
        let [key] = rest else { return Err(Stop::Usage) };
        let s = self.known(key)?;
        match s.why(key) {
            Some(w) => print!("{w}"),
            None => {
                let file = s
                    .conf_file(key)
                    .filter(|f| !f.is_empty())
                    .unwrap_or_else(|| self.reg());
                println!("{key}: no reason recorded in {file}");
            }
        }
        Ok(0)
    }

    /// An export line for each key of GROUP.ID.* that is not on its default, nothing for the rest
    /// (the runner's conf stays the default); exit 1 when a row of one is malformed. A runner's
    /// ENABLED is a key of it with no row to list. A key of another group whose default is a line of
    /// the same conf (dispatch.MAX_LOAD, in fleet-dispatch.conf) is unset under its conf name: the
    /// unit's EnvironmentFile puts that line in the environment, which its reader takes before the
    /// live setting. Unset and not exported, so no session the runner starts keeps a value past its window.
    fn env(&self, rest: &[&str]) -> Done {
        let [gid] = rest else { return Err(Stop::Usage) };
        let ok = gid.split_once('.').is_some_and(|(g, id)| {
            let mut c = g.chars();
            c.next().is_some_and(|c| c.is_ascii_lowercase())
                && c.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
                && !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        });
        if !ok {
            return Err(Stop::Usage);
        }
        let s = self.ready()?;
        let enabled = format!("{gid}.ENABLED");
        let mut keys: Vec<String> = s.keys("").iter().map(|k| k.to_string()).collect();
        if !s.has_row(&enabled) && s.has(&enabled) {
            keys.push(enabled);
        }
        let head = format!("{gid}.");
        let group = gid.split_once('.').map_or(*gid, |(g, _)| g);
        let conf = s.conf_path(group, &format!("{gid}.ENABLED"));
        let mut rc = 0;
        for k in &keys {
            if !k.starts_with(&head) {
                if s.conf_file(k).as_deref() == Some(conf.as_str()) {
                    println!("unset {}", s.conf_name(k));
                }
                continue;
            }
            match s.override_of(k) {
                Err(e) => {
                    settings::say(TOOL, &e);
                    rc = 1;
                }
                Ok(Some(v)) if !v.is_empty() => {
                    let name = k.rsplit('.').next().unwrap_or(k);
                    println!("export {name}={}", shell_word(&v));
                }
                Ok(_) => {}
            }
        }
        Ok(rc)
    }

    /// The live layer of GROUP, for a reader that holds its defaults: key, value, conf name, type,
    /// tab separated; exit 1, naming the row, on a malformed override of one.
    fn overrides(&self, rest: &[&str]) -> Done {
        let [group] = rest else {
            return Err(Stop::Usage);
        };
        let mut c = group.chars();
        let ok = c.next().is_some_and(|c| c.is_ascii_lowercase())
            && c.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        if !ok {
            return Err(Stop::Usage);
        }
        let s = self.ready()?;
        let rows = s.overrides(group).map_err(Stop::Die)?;
        for (k, v) in rows.iter().filter(|(k, _)| !k.is_empty()) {
            let ty = s.meta(k, "type").unwrap_or_default();
            println!("{k}\t{v}\t{}\t{ty}", s.conf_name(k));
        }
        Ok(0)
    }
}

/// `<n>m`, `<n>h` or `<n>d` as seconds.
/// `set`'s flags, each given once with its value: `[--from, --until, --for, --ask]`, "" when not given.
fn set_flags<'a>(opts: &[&'a str]) -> Result<[&'a str; 4], Stop> {
    let mut v = [""; 4];
    let mut o = opts.iter();
    while let Some(flag) = o.next() {
        let val = *o.next().ok_or(Stop::Usage)?;
        let i = match *flag {
            "--from" => 0,
            "--until" => 1,
            "--for" => 2,
            "--ask"
                if !val.is_empty()
                    && val
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') =>
            {
                3
            }
            _ => return Err(Stop::Usage),
        };
        v[i] = val;
    }
    Ok(v)
}

/// Why the window `(from, until)` may not be set at `now`: an end not in the future, not after its
/// start, or past `window_max_days` (`days`, as the registry `reg` holds it).
fn window_fits((from, until): (i64, i64), now: i64, days: &str, reg: &str) -> Result<(), String> {
    if until <= now {
        return Err(format!(
            "the end {} is not in the future (for a time tomorrow, say 'tomorrow 22:00')",
            at(&until.to_string())
        ));
    }
    if until <= from {
        return Err(format!(
            "the end {} is not after the start {}",
            at(&until.to_string()),
            at(&from.to_string())
        ));
    }
    if !agent_core::digits(days) {
        return Err(format!(
            "window_max_days is not set to a whole number in {reg}"
        ));
    }
    if until - from > days.parse::<i64>().unwrap_or(0) * 86400 {
        return Err(format!("the window is longer than window_max_days ({days} days, {reg}): a forgotten one must end by itself"));
    }
    Ok(())
}

fn seconds_of(d: &str) -> Result<i64, Stop> {
    let bad = || Stop::Die(format!("--for takes <n>m, <n>h or <n>d, not '{d}'"));
    let unit = d.chars().last().ok_or_else(bad)?;
    let n = &d[..d.len() - unit.len_utf8()];
    if !agent_core::digits(n) {
        return Err(bad());
    }
    let n: i64 = n.parse().map_err(|_| bad())?;
    let per = match unit {
        'm' => 60,
        'h' => 3600,
        'd' => 86400,
        _ => return Err(bad()),
    };
    n.checked_mul(per).ok_or_else(bad)
}

/// A value as one shell word: bare when it needs no quotes, else in single quotes.
fn shell_word(v: &str) -> String {
    if v.chars()
        .all(|c| c.is_ascii_alphanumeric() || "_.,:/+@%=-".contains(c))
    {
        v.to_string()
    } else {
        crate::quoted(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_is_minutes_hours_or_days() {
        assert_eq!(seconds_of("90m").ok(), Some(5400));
        assert_eq!(seconds_of("2h").ok(), Some(7200));
        assert_eq!(seconds_of("1d").ok(), Some(86400));
        for bad in [
            "",
            "h",
            "2",
            "2w",
            "-1h",
            "1.5h",
            "5\u{e9}",
            "\u{e9}",
            "999999999999999999d",
        ] {
            assert!(matches!(seconds_of(bad), Err(Stop::Die(_))), "{bad}");
        }
    }

    #[test]
    fn a_shell_word_is_bare_unless_it_needs_quotes() {
        assert_eq!(shell_word("0.75"), "0.75");
        assert_eq!(shell_word("a b"), "'a b'");
        assert_eq!(shell_word("it's"), r"'it'\''s'");
    }

    #[test]
    fn a_window_source_reads_as_its_end() {
        assert_eq!(source_text("override"), "override");
        assert!(source_text("window 0").starts_with("window to "));
    }
}
