//! `fleet-bench rules`: the register's rows measured against this machine, and what is wrong with them.
//! `--new` and `--changed` are gate_rows.rs and rules_changed.rs, `--gates` is rules_gates.rs,
//! `--dropped` is rules_dropped.rs.
//! The verb's plain and `--json` reads are kept answers (kept_run.rs).
//!
//! The rule register: one JSON row per rule, its kind, the number it rests on, a confidence and a
//! revisit trigger (~/.local/src/docs/standards.md, the last rule). A row with `measure` re-measures
//! itself here: `measure` prints a number (`value`), and with `max` or `min`, `holds` says it is inside
//! the bound. A measure without a bound is a reading: a knob set in its own source (a cap, a share)
//! is read there, so its number has one home; a bound copied from the file the measure reads can
//! never move, and --check fails it (`restates`: a bounded measure naming its own source, ~ or $HOME,
//! that is not a size or count, i.e. no wc, grep -c, stat or find). A size or count is a real bound.
//! confidence low records a number known not to hold, so `moved` is a change from what the register
//! says, never a number merely being past its line. `dead` is a measure that printed no number, with
//! the last line of its stderr, or that it timed out, as `err`. A measure whose stderr says GitHub did
//! not answer is `limited`, not dead: nothing was measured, so it reads `absent` and no gate goes red
//! until it answers again. That is a rate limit (HTTP 403 "API rate limit exceeded"; the core budget
//! is shared by every session) or a transport failure on a line naming github.com
//! (RULES_UNANSWERED_RE): one failed gh run list turned the tests.yml budget rule dead on a 2026-11-18
//! Stack read and it read fine minutes later (ar-3274). Any other tool's failure, a local service
//! down or a measure's own syntax error, stays dead.
//! `anchored` is the rule's text still being in its source; null when the source is not on this
//! machine, and then its measure is not run (`states`). A source deleted from a checkout that is
//! here is not that case: it reads false, so `stale` (rules_source.rs). A source tracked in a git checkout is read at that repo's tip (origin/HEAD, or
//! the HEAD of its one remote), as of its last fetch (nothing here fetches), never its working tree: a main checkout sits weeks behind (the bnb
//! platform one was detached 57 commits back, so the anchors #1644 dropped read as present, ar-6241);
//! rules_source.rs says what is read for it. `state` is the one verdict, first of stale, absent
//! (source not here, or limited, and its enforcer holds), dead, restates, moved, layer, enforcer, else ok: --check fails all but absent and ok, and Stack shows it as is. A row's optional `scenario` is the hard
//! situation the rule decides: the must-keep list a context trim is checked against (context-trim skill).
//! `form` says whether a row is a rule (text a session reads, a .md source) or a mechanism (a hook,
//! script or config that enforces one); the source decides it, and a row's own `form` overrides that.
//! `enforced_by` names what holds a rule row to its text: `test:<path>` (a bats or Rust test file, optionally
//! `test:<path>::<test name>`, an `@test` name or a `.rs` fn name; an absolute or ~ path), `hook:<path>`, `ci:<path>`, or `review` (nothing but a reader, the prose-only
//! row). A mechanism row is its own enforcer and needs none. `enforcer` is the verdict: ok, review, missing (a
//! rule row names none), bad (not that grammar) or dead (the path, or the test name in it, is not there), and
//! it is judged wherever the row's source is: a gate that skipped the rows it had no source for passed 13 dead ones (ar-13464). --check fails a missing, bad or dead one, and
//! fails when the `review` rows outnumber RULES_PROSE_BASELINE (`review=N`), which may only shrink: a new
//! rule row names a check, or it is one more prose-only row and the count has to be argued for. It fails too on a
//! clause that left the register with no settled verdict (rules_dropped.rs), and on a rule line of a source
//! the register reads that has no row and no verdict, which counts with the `review` rows
//! (rules_unregistered.rs).

use super::{conf, gate_rows, io, rules_changed, rules_dropped, rules_gates, rules_unregistered};
use crate::bench::rules_source::Sources;
use crate::bench::{board, rules};
use fleet_base::clock;
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::path::Path;
use std::process::{Command, Stdio};

/// GNU `timeout`'s status for a command it stopped.
const TIMED_OUT: i32 = 124; // mechanism: fixed by coreutils
/// The most of a measure's error line a row carries.
const WHY_MAX: usize = 200; // limit(size): one row on one line

/// What a rule's enforced_by names: `none`, `review`, `ok`, `dead` (nothing on disk holds it) or `bad`
/// (no form this reads). `test:`, `hook:` and `ci:` take an absolute path or one under `~`; a test may add
/// `::<name>`, as written in an `@test "<name>"` line, or in a `.rs` file the name of its `fn`.
pub(super) fn enforcer(v: &str, home: &str) -> &'static str {
    if v.is_empty() {
        return "none";
    }
    if v == "review" {
        return "review";
    }
    let Some((kind, rest)) = v
        .split_once(':')
        .filter(|(k, _)| matches!(*k, "test" | "hook" | "ci"))
    else {
        return "bad";
    };
    let (path, name) = match rest.split_once("::").filter(|_| kind == "test") {
        Some((_, "")) => return "bad",
        Some((p, n)) => (p, Some(n)),
        None => (rest, None),
    };
    let path = match path.strip_prefix('~') {
        Some(p) => format!("{home}{p}"),
        None => path.to_string(),
    };
    if !path.starts_with('/') {
        return "bad";
    }
    if !Path::new(&path).is_file() {
        return "dead";
    }
    let Some(name) = name else {
        return "ok";
    };
    let body = crate::outcomes::read(Path::new(&path)).unwrap_or_default();
    let held = if path.ends_with(".rs") {
        let re = Ere::new(&format!(
            "(^|[^A-Za-z0-9_])fn[[:space:]]+{name}[[:space:]]*[(<]"
        ));
        Ere::new("^[A-Za-z_][A-Za-z0-9_]*$").is_match(name) && body.lines().any(|l| re.is_match(l))
    } else {
        body.contains(&format!("@test \"{name}\""))
    };
    if held {
        "ok"
    } else {
        "dead"
    }
}

/// Each plain command that heads two or more measures' pipelines (`<head> | <filter>`): 13 hook rows each
/// ran the same 3 to 9 s read, and the Stack read took 105 s (ar-7784).
fn shared_heads<'a>(cmds: impl Iterator<Item = &'a str>) -> HashSet<String> {
    let plain = Ere::new("^[[:alnum:] _./~=:,-]+$");
    let (mut once, mut shared) = (HashSet::new(), HashSet::new());
    for (head, _) in cmds.filter_map(|c| c.split_once(" | ")) {
        if plain.is_match(head) && !once.insert(head.to_string()) {
            shared.insert(head.to_string());
        }
    }
    shared
}

/// What a measure answered: its status, the last line it printed and its stderr.
#[derive(Clone, Default)]
struct Answer {
    rc: i32,
    out: String,
    err: String,
}

/// The register's measures, run with each shared head once.
struct Measures {
    timeout: String,
    shared: HashSet<String>,
    heads: HashMap<String, Answer>,
}

impl Measures {
    fn sh(&self, cmd: &str, input: Option<&str>) -> Answer {
        let failed = |e: String| Answer {
            rc: 127,
            err: e,
            ..Answer::default()
        };
        let held = match input.map(|t| io::Temp::new(t.as_bytes())).transpose() {
            Ok(t) => t,
            Err(e) => return failed(e),
        };
        let stdin = match &held {
            Some(t) => match File::open(&t.0) {
                Ok(f) => Stdio::from(f),
                Err(e) => return failed(e.to_string()),
            },
            None => Stdio::null(),
        };
        match fleet_base::output(
            Command::new("timeout")
                .args([&self.timeout, "bash", "-c", cmd])
                .stdin(stdin),
        ) {
            Ok(o) => Answer {
                rc: o.status.code().unwrap_or(1),
                out: String::from_utf8_lossy(&o.stdout).into_owned(),
                err: String::from_utf8_lossy(&o.stderr).into_owned(),
            },
            Err(e) => failed(e.to_string()),
        }
    }

    /// `cmd`'s answer. Behind a shared head each row's filter reads the head's one output, and the head's
    /// stderr comes first, as in the one pipeline, so a rate limit it hit still reads.
    fn run(&mut self, cmd: &str) -> Answer {
        let split = cmd
            .split_once(" | ")
            .filter(|(head, _)| self.shared.contains(*head));
        let mut a = match split {
            None => self.sh(cmd, None),
            Some((head, filter)) => {
                if !self.heads.contains_key(head) {
                    let a = self.sh(head, None);
                    self.heads.insert(head.to_string(), a);
                }
                let first = self.heads[head].clone();
                let mut a = self.sh(filter, Some(&first.out));
                a.err = first.err + &a.err;
                if first.rc == TIMED_OUT {
                    a.rc = TIMED_OUT;
                    a.out.clear();
                }
                a
            }
        };
        a.out = a.out.lines().last().unwrap_or("").to_string();
        a
    }
}

/// GitHub did not answer: a rate limit, or a transport failure on a line that names github.com. A
/// counting measure prints 0 then, so its number goes too.
fn unanswered(err: &str) -> bool {
    let limit = Ere::icase("rate limit.*HTTP (403|429)");
    let transport = Ere::icase(&conf::get("RULES_UNANSWERED_RE"));
    err.lines().any(|l| {
        limit.is_match(l) || (l.to_lowercase().contains("github.com") && transport.is_match(l))
    })
}

/// The register's rows, each with its form, anchor, value, error and state (bench/rules.rs derives them
/// from what this gathers off the disk). A source not on this machine is absent whatever its measure would
/// print, so the measure is not run: a count over the missing checkout prints 0, which moved the row on
/// every machine without it (ar-10318).
fn states(register: &[Value], sources: &mut Sources) -> Result<Vec<Value>, String> {
    let home = conf::home();
    let field = |r: &Value, k: &str| rules::text_or_empty(r, k).map(|t| t.replace('\n', " "));
    let anchors = sources.anchored(register, &home)?;
    let cmds = register
        .iter()
        .map(|r| field(r, "measure"))
        .collect::<Result<Vec<_>, _>>()?;
    let timeout = conf::get("RULES_MEASURE_TIMEOUT");
    let mut measures = Measures {
        shared: shared_heads(cmds.iter().map(String::as_str)),
        heads: HashMap::new(),
        timeout,
    };
    let mut facts = Vec::new();
    for ((row, cmd), anchored) in register.iter().zip(&cmds).zip(anchors) {
        let (mut value, mut limited, mut why) = (String::new(), false, String::new());
        if !cmd.is_empty() && anchored.is_some() {
            let a = measures.run(cmd);
            limited = unanswered(&a.err);
            why = if a.rc == TIMED_OUT {
                format!("timed out after {}s", measures.timeout)
            } else {
                let last = a.err.lines().rfind(|l| !l.is_empty()).unwrap_or("");
                last.chars().take(WHY_MAX).collect()
            };
            if !limited {
                value = a.out;
            }
        }
        facts.push(rules::Facts {
            anchored,
            value,
            limited,
            enforcer: enforcer(&field(row, "enforced_by")?, &home),
            why,
        });
    }
    let globals = conf::get("RULES_GLOBAL_SOURCES");
    rules::states(register, &facts, &globals, &home)
}

/// One line per lesson the dream sweep found RULES_LESSON_SEEN times or more whose enforced_by marker is
/// neither a test, hook or ci that resolves nor an explicit `review`: a lesson no check can hold says so in
/// writing. No lessons dir or CLI is no problem.
fn lesson_problems() -> Vec<String> {
    let dir = match fleet_base::env_set("RULES_LESSONS_DIR") {
        Some(d) => d,
        None => match agent_core::store::dir("lessons") {
            Ok(d) => d.display().to_string(),
            Err(_) => return vec![
                "lesson: no lessons store in the registry (store_dir lessons), so no lesson was checked"
                    .into(),
            ],
        },
    };
    let cli =
        fleet_base::env_set("RULES_LESSONS_CMD").unwrap_or_else(|| super::review::tool("lessons"));
    if !Path::new(&dir).is_dir() || !Path::new(&cli).is_file() {
        return Vec::new();
    }
    let seen = conf::get("RULES_LESSON_SEEN");
    let out = io::command_any(&[&cli, "seen", "--min", &seen, &dir]);
    out.lines()
        .filter_map(|l| unheld(l, &conf::home()))
        .collect()
}

/// The problem in one `lessons seen` row (`file:line`, times seen, enforced_by or `-`, title).
fn unheld(row: &str, home: &str) -> Option<String> {
    let mut cells = row.splitn(4, '\t');
    let mut cell = || cells.next().unwrap_or("");
    let (at, seen, enf, title) = (cell(), cell(), cell(), cell());
    let enf = if enf == "-" { "" } else { enf };
    if at.is_empty() || matches!(enforcer(enf, home), "ok" | "review") {
        return None;
    }
    let at = at.rsplit('/').next().unwrap_or(at);
    let enf = if enf.is_empty() { "missing" } else { enf };
    Some(format!("lesson: {at}: seen {seen} times, enforced_by {enf}; add <!-- enforced_by:test:<path> --> (or hook:, ci:) once a check holds it: {title}"))
}

/// Every line `--check` fails on: a row's own state, the prose rows against their baseline count (more
/// means a rule landed with no check, fewer that the baseline is slack), and the unheld lessons.
/// `unregistered` is how many rules have no row, which count as prose rows.
fn problems(
    states: &[Value],
    unregistered: usize,
    lessons: Vec<String>,
) -> Result<Vec<String>, String> {
    let (mut lines, err) = rules::problems(
        states,
        &clock::utc_z(clock::epoch_of("now").unwrap_or(0))[..10],
    );
    if let Some(e) = err {
        return Err(e);
    }
    let file = conf::get("RULES_PROSE_BASELINE");
    // a missing baseline is no baseline, not a read error
    let base = crate::outcomes::read(Path::new(&file)).ok();
    lines.extend(rules::prose_problems(
        states,
        unregistered,
        base.as_deref(),
        &file,
    )?);
    lines.extend(lessons);
    lines.retain(|l| !l.is_empty());
    Ok(lines)
}

fn print(lines: &[String]) {
    io::out(&lines.iter().map(|l| l.clone() + "\n").collect::<String>());
}

/// How many rules have no row, and a line for each; with `check` a line too for each dropped clause.
fn unsettled(
    register: &[Value],
    check: bool,
    sources: &mut Sources,
) -> Result<(usize, Vec<String>), String> {
    let Some(rec) = rules_dropped::record(register)? else {
        return Ok((0, Vec::new()));
    };
    let globals = conf::get("RULES_GLOBAL_SOURCES");
    let found = rules_unregistered::found(register, &rec, &globals, sources)?;
    let mut lines = rules_unregistered::problems(&found, &rec);
    if check {
        lines.extend(rules_dropped::problems(register, &rec, sources)?);
    }
    Ok((found.len(), lines))
}

/// The register's states, problems, or both. A register it could not read fails (2), never an empty pass.
pub(super) fn read(mode: &str) -> i32 {
    let said = |e: &str, what: &str| {
        io::say(e);
        io::say(&format!("rules: the register's {what} could not be read"));
        2
    };
    let file = conf::get("RULES_REGISTER");
    let register = match agent_core::files::nonempty(Path::new(&file)) {
        true => board::values(Path::new(&file)),
        false => Ok(Vec::new()),
    };
    let mut sources = Sources::default();
    let states = register.and_then(|r| states(&r, &mut sources).map(|s| (r, s)));
    let (register, states) = match states {
        Ok(read) => read,
        Err(e) => return said(&e, "sources"),
    };
    match mode {
        "--json" => {
            io::out(&(Value::Arr(states).to_pretty() + "\n"));
            return 0;
        }
        "--scenarios" => {
            let (lines, ok) = rules::scenarios(&states);
            print(&lines);
            return i32::from(!ok);
        }
        _ => {}
    }
    let check = mode == "--check";
    let (unregistered, settle) = match unsettled(&register, check, &mut sources) {
        Ok(u) => u,
        Err(e) => return said(&e, "rules with no row"),
    };
    let mut problems = match problems(&states, unregistered, lesson_problems()) {
        Ok(p) => p,
        Err(e) => return said(&e, "problems"),
    };
    problems.extend(settle);
    if !check {
        print(&rules::summary(&states, unregistered));
    }
    print(&problems);
    i32::from(check && !problems.is_empty())
}

/// `fleet-bench rules`. The plain and `--json` reads are kept answers (kept_run.rs).
pub(super) fn verb(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        None | Some("--json" | "--live") => super::kept_run::kept("rules", args),
        Some(m @ ("--check" | "--scenarios")) => read(m),
        Some("--new") => gate_rows::new_rows(&args[1..]),
        Some("--dropped") => rules_dropped::verb(),
        Some("--gates") => rules_gates::verb(args.get(1).map_or("", String::as_str)),
        Some("--changed") => match args.get(1).filter(|s| !s.is_empty()) {
            Some(since) => rules_changed::verb(since),
            None => {
                io::say("rules --changed needs a since time");
                2
            }
        },
        Some(o) => {
            io::say(&format!("rules: unknown option {o}"));
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn an_enforcer_must_name_a_check_that_is_there() {
        let d = Scratch::new("enforcer");
        let home = d.0.display().to_string();
        std::fs::write(d.0.join("t.bats"), "@test \"a b\" {\n").expect("bats");
        std::fs::write(d.0.join("t.rs"), "  fn holds() {}\n").expect("rs");
        let at = |v: &str| enforcer(v, &home);
        assert_eq!(
            (at(""), at("review"), at("x:/y")),
            ("none", "review", "bad")
        );
        assert_eq!(
            (at("ci:~/t.bats"), at("ci:~/gone"), at("ci:t")),
            ("ok", "dead", "bad")
        );
        assert_eq!(
            (at("test:~/t.bats::a b"), at("test:~/t.bats::a")),
            ("ok", "dead")
        );
        assert_eq!(
            (at("test:~/t.rs::holds"), at("test:~/t.rs::hold")),
            ("ok", "dead")
        );
        assert_eq!((at("test:~/t.rs::"), at("test:")), ("bad", "bad"));
    }

    #[test]
    fn a_shared_head_runs_once_and_each_filter_reads_it() {
        let d = Scratch::new("heads");
        let log = d.0.join("log").display().to_string();
        std::fs::write(
            d.0.join("head"),
            format!("echo x >>{log}\necho one\necho two\necho warn >&2\n"),
        )
        .expect("script");
        let head = format!("sh {}/head", d.0.display());
        let cmds = [format!("{head} | grep -c ."), format!("{head} | tail -1")];
        let mut m = Measures {
            timeout: "20".into(),
            shared: shared_heads(cmds.iter().map(String::as_str)),
            heads: HashMap::new(),
        };
        let answers = cmds.iter().map(|c| m.run(c)).collect::<Vec<_>>();
        assert_eq!(
            (answers[0].out.as_str(), answers[1].out.as_str()),
            ("2", "two")
        );
        assert_eq!(answers[1].err, "warn\n");
        assert_eq!(std::fs::read_to_string(&log).expect("log"), "x\n");
    }

    #[test]
    fn a_repeated_lesson_needs_a_check_or_a_written_review() {
        let line = |enf: &str| unheld(&format!("/l/a.md:3\t4\t{enf}\tT"), "/h");
        assert_eq!(line("review"), None);
        assert!(line("-")
            .is_some_and(|l| l.starts_with("lesson: a.md:3: seen 4 times, enforced_by missing; ")));
        assert!(line("ci:/gone")
            .is_some_and(|l| l.contains("enforced_by ci:/gone; ") && l.ends_with(": T")));
    }
}
