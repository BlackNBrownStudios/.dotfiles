//! The judge's model call (plan P229): a verdict for every row no verdict covers, `BATCH` rows a call,
//! each verdict appended to the cache (dispatch_conf::verdicts_file). Each names the policy rule that
//! decided it (`rule`) and its call (`judge_call`, its calls.jsonl line). Rows the reply left out are asked
//! for once more in a call of their own: on 2026-11-11 ucp-469 was left out at 07:18 and judged at 07:33,
//! but its error verdict held runner-score red for 24h. A row the calls could not judge gets an `error`
//! verdict saying why: the call failed, the reply named no rule of the policy, or both calls left it out.
//! A failed call fails its own rows alone; a second one in a row is a judge that is down, which ends the
//! calls as a budget stop does, and the rows not asked keep no line. A pass (`nowait`) makes one batch's
//! call. fill.rs (judge_once) is its one caller; the reply's parts are verdicts.rs.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table), the tests' door to the judge:
//! judge [--nowait 1] < rows        judge the candidate rows (JSON lines), the failure's why on stderr

use super::op::Ops;
use super::rowfacts::sig;
use super::verdicts::{self, Stamp};
use super::{feed, key_text, suggest, sys, walk};
use crate::ask::sys::{run, Opt};
use crate::dispatch_constants::{
    DISPATCH_TWIN_CHARS, DISPATCH_TWIN_DAYS, DISPATCH_TWIN_MIN, DISPATCH_TWIN_TOP,
};
use agent_core::md;
use agent_core::sheet_rows::is_row_id;
use fleet_base::call::say;
use fleet_base::json::{self, Value};
use std::path::{Path, PathBuf};

/// Rows one model call carries: a size, not a limit, since every row is asked; a pass's rest is
/// fleet-promote's (judge_once).
// mechanism: a prompt's size, and every row is asked; no operator choice
pub(super) const BATCH: usize = 40;
// mechanism: agentctl-run's exit for a budget stop
const EX_BUDGET: i32 = fleet_base::EX_TEMPFAIL;
/// The decision classes of the ask policy (.config/agent-ask/policy.md "The human's") a human-rule
/// skip may name besides the capabilities.md keys.
const HUMAN_CLASSES: &str = "knowledge external taste";
/// The judge call, unless DISPATCH_JUDGE_CMD sets its own (a word list: the tests' stub).
const JUDGE_CMD: &str = "agentctl-run --agent dispatch-judge";

/// What a judge reads: the policy and its sig, the capabilities doc, the schema, the command, and the cache.
pub(super) struct Judge {
    rules: Value,
    caps: Value,
    psig: String,
    doc: PathBuf,
    schema: Option<String>,
    cmd: Vec<String>,
    file: PathBuf,
    /// Why the last call or read failed, for the pass's settle line.
    pub why: String,
}

/// One call's end: its exit, its verdict lines, and the reply's head when it had none.
struct Asked {
    rc: i32,
    verdicts: Vec<String>,
    reply: String,
}

impl Judge {
    /// The judge's settings, or why they do not read (no policy or sig, a schema with no verdicts array).
    pub(super) fn load() -> Result<Judge, String> {
        let (policy, doc) = super::verbs::judge_files()
            .map_err(|_| "the dispatch conf did not read".to_string())?;
        let psig = Some(super::reads::policy_sig(&policy, &doc))
            .filter(|s| policy.is_file() && !s.is_empty())
            .ok_or_else(|| format!("no policy at {}, or its sig did not read", policy.display()))?;
        let schema = super::verbs::judge_conf("DISPATCH_SCHEMA", "SCHEMA");
        if let Some(s) = &schema {
            let ok = std::fs::read_to_string(s)
                .ok()
                .and_then(|t| json::parse(&t))
                .is_some_and(|v| {
                    v.at("properties").at("verdicts").at("type").as_str() == Some("array")
                });
            if !ok {
                return Err(format!("no readable schema with a verdicts array at {s}"));
            }
        }
        let split = |v: &str| v.split_whitespace().map(String::from).collect::<Vec<_>>();
        let classes = split(HUMAN_CLASSES);
        let keys = agent_core::capabilities::keys(&doc).join("\n");
        let rules = Value::Arr(
            crate::judge::rules(&policy)
                .into_iter()
                .map(Value::Str)
                .collect(),
        );
        Ok(Judge {
            rules,
            caps: json::parse(&verdicts::capability_names(&keys, &classes))
                .unwrap_or(Value::Arr(vec![])),
            psig,
            doc,
            schema,
            cmd: split(&fleet_base::var_or("DISPATCH_JUDGE_CMD", JUDGE_CMD)),
            file: fleet_store::dispatch_conf::verdicts_file(),
            why: String::new(),
        })
    }

    /// judge: every row of `rows` (JSON lines), each project's best-ranked row in turn, then each one's
    /// second, and so on, so a budget stop leaves no project unread; within a round a cleanup row goes
    /// first. The exit is the last failed batch's, EX_BUDGET at once on a budget stop.
    pub(super) fn all(&mut self, rows: &str, nowait: bool) -> i32 {
        let cands = order(json::values(rows));
        if cands.is_empty() {
            return 0;
        }
        if let Some(d) = self.file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        calls(cands.chunks(BATCH), nowait, |batch| {
            let text: String = batch.iter().map(|r| format!("{}\n", r.to_json())).collect();
            self.batch(&text)
        })
    }

    /// judge_batch: one call for `rows`, and the one retry for those the reply left out.
    fn batch(&mut self, rows: &str) -> i32 {
        let cid = crate::calls::new_id();
        let got = self.ask(rows, &cid);
        // A budget stop is no verdict on any row, so it leaves no error line and they are judged again.
        if got.rc == EX_BUDGET {
            // The file is newer than the candidates snapshot, so the pass tail rewrites it.
            if let Err(e) = fleet_store::dispatch_conf::verdicts_touch(&self.file) {
                say(
                    sys::TOOL,
                    &format!("judge: could not mark {}: {e}", self.file.display()),
                );
            }
            say(sys::TOOL, &format!("judge {}", self.why));
            return got.rc;
        }
        // A pass that could not judge must not read as "no row qualifies".
        if got.rc != 0 || got.verdicts.is_empty() {
            let why = self.why.clone();
            self.append(&verdicts::errors(rows, &why, &self.stamp(&cid)));
            let reply = if got.reply.is_empty() {
                String::new()
            } else {
                format!(": {}", got.reply)
            };
            say(
                sys::TOOL,
                &format!("judge {why} for {} row(s){reply}", count(rows)),
            );
            return 1;
        }
        self.append(&got.verdicts);
        self.size_back(rows, &got.verdicts);
        self.retry(verdicts::missing(rows, &got.verdicts.join("\n")))
    }

    /// The one retry for the `missing` rows a reply left out.
    fn retry(&mut self, missing: Vec<String>) -> i32 {
        if missing.is_empty() {
            return 0;
        }
        say(
            sys::TOOL,
            &format!(
                "judge: the reply left out {} row(s), asking again for them",
                missing.len()
            ),
        );
        let missing = missing.join("\n") + "\n";
        let cid = crate::calls::new_id();
        let again = self.ask(&missing, &cid);
        // A retry stopped at its budget leaves no error line either; the pass names the stop (settle).
        if again.rc == EX_BUDGET {
            self.why = format!(
                "the retry for {} left-out row(s) {}",
                count(&missing),
                self.why
            );
            say(sys::TOOL, &format!("judge: {}", self.why));
            return again.rc;
        }
        if again.rc != 0 {
            let why = format!(
                "the reply had no verdict for this row, and the retry {}",
                self.why
            );
            self.append(&verdicts::errors(&missing, &why, &self.stamp(&cid)));
            return 0;
        }
        self.append(&again.verdicts);
        self.size_back(&missing, &again.verdicts);
        let left = verdicts::missing(&missing, &again.verdicts.join("\n"));
        let left: String = left.iter().map(|l| format!("{l}\n")).collect();
        let why = "neither the reply nor its retry had a verdict for this row";
        self.append(&verdicts::errors(&left, why, &self.stamp(&cid)));
        0
    }

    fn stamp<'a>(&'a self, cid: &'a str) -> Stamp<'a> {
        Stamp {
            at: fleet_base::clock::local_is(fleet_base::clock::now()),
            policy: &self.psig,
            call: cid,
        }
    }

    /// Lines appended to the cache, which it makes when missing.
    fn append(&self, lines: &[String]) {
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        if let Err(e) = fleet_store::dispatch_conf::verdicts_append(&self.file, &text) {
            say(
                sys::TOOL,
                &format!("judge: could not write {}: {e}", self.file.display()),
            );
        }
    }

    /// judge_ask: one model call for `rows`. Rows are numbered and counted: on 2026-11-07 two 40-row passes
    /// came back with 39 verdicts, each dropping one row whole (hc-122, ar-269). Asking was not enough
    /// (2026-11-11, ucp-469 dropped from 41), so the call's schema holds the reply to the count too.
    /// A verdict on a row not asked is dropped, so a retry cannot re-record one judged already.
    fn ask(&mut self, rows: &str, cid: &str) -> Asked {
        let fail = |rc| Asked {
            rc,
            verdicts: vec![],
            reply: String::new(),
        };
        let shown: Vec<String> = json::values(rows).iter().map(prompt_row).collect();
        let n = shown.len();
        let numbered: Vec<String> = shown
            .iter()
            .enumerate()
            .map(|(i, r)| format!("{}. {r}", i + 1))
            .collect();
        let acts = verdicts::acts_block(&agent_core::capabilities::acts(&self.doc));
        let prompt = format!(
            "## Rows to judge\n\n{}{acts}{}\n\n## Answer\n\nThere are {n} rows above. Return exactly {n} verdicts in the structured output, one per numbered row, in the same order. Copy project, owner and key exactly as given.",
            numbered.join("\n"),
            work(rows),
        );
        // The call runs in an empty directory: from inside a repo, that repo's Stop hook runs its
        // tests after the answer, and the model's last message becomes a reply to the hook instead
        // of the verdicts (2026-10-27, run from ~/.dotfiles: every pass failed on one row).
        let wd = std::env::temp_dir().join(format!("fleet-judge.{}.{cid}", std::process::id()));
        if std::fs::create_dir(&wd).is_err() {
            self.why = "no scratch dir to run the call in".into();
            return fail(1);
        }
        let got = self.call(&wd, n, &prompt, cid);
        let _ = std::fs::remove_dir_all(&wd);
        let (rc, out) = match got {
            Ok(r) => r,
            Err(why) => {
                self.why = why;
                return fail(1);
            }
        };
        if rc == EX_BUDGET {
            self.why = "stopped at its budget".into();
            return fail(rc);
        }
        if rc != 0 {
            return fail(rc);
        }
        // The reply is the schema's one object (SCHEMA in the agent's conf); prose yields no verdicts.
        let verdicts = verdicts::judged(&out, rows, &self.rules, &self.caps, &self.stamp(cid));
        let reply = if verdicts.is_empty() {
            self.why = "the reply had no verdicts".into();
            out.chars().take(200).collect()
        } else {
            String::new()
        };
        Asked {
            rc,
            verdicts,
            reply,
        }
    }

    /// The model call in `wd`, held to `n` verdicts by its schema: its exit and stdout; a failed call's
    /// why is set here, with the head of what it said on stderr.
    fn call(
        &mut self,
        wd: &Path,
        n: usize,
        prompt: &str,
        cid: &str,
    ) -> Result<(i32, String), String> {
        let mut words: Vec<String> = self.cmd.clone();
        // Claude Code checks the reply against this schema and hands a short one back to the model in
        // the same call, so a dropped row is usually answered there; judge asks once more for the rest.
        if let Some(s) = &self.schema {
            let fail = || format!("could not read the schema at {s}");
            let text = std::fs::read_to_string(s).map_err(|_| fail())?;
            let held =
                verdicts::schema(&text, Value::Num(n as f64), &self.rules, self.caps.clone())
                    .map_err(|_| fail())?;
            let path = wd.join("schema.json");
            std::fs::write(&path, held + "\n").map_err(|_| fail())?;
            words.extend(["--schema".to_string(), path.display().to_string()]);
        }
        words.extend(["-p".to_string(), prompt.to_string()]);
        let w: Vec<&str> = words.iter().map(String::as_str).collect();
        let r = run(
            &w,
            &Opt {
                capture_err: true,
                cwd: Some(wd),
                env: &[("AGENTCTL_CALL_ID", cid)],
                ..Opt::default()
            },
        );
        if r.code != 0 && r.code != EX_BUDGET {
            let err: String = r
                .err
                .chars()
                .take(200)
                .collect::<String>()
                .replace('\n', " ");
            let err = if err.is_empty() {
                String::new()
            } else {
                format!(": {err}")
            };
            self.why = format!("call failed (exit {}){err}", r.code);
        }
        Ok((r.code, r.out))
    }

    /// size_back: tag each unsized row (with an id) the judge sized with that `#size/`, so the row is
    /// the one size store (the human's choice, ask Q0lKDF). The verdict is then recorded again for the
    /// row's new text, which differs only by that tag, so it is not judged twice. A row whose text did not
    /// read records nothing, since no row matches an empty signature: the row is judged again.
    fn size_back(&self, rows: &str, got: &[String]) {
        let cands = json::values(rows);
        for v in got.iter().filter_map(|l| json::parse(l)) {
            let Some(row) = cands.iter().find(|c| {
                ["project", "owner", "key"]
                    .iter()
                    .all(|k| c.at(k) == v.at(k))
            }) else {
                continue;
            };
            let Some(tag) = size_tag(row, &v) else {
                continue;
            };
            let (p, lane, key) = (
                key_text(&v, "project"),
                key_text(&v, "owner"),
                key_text(&v, "key"),
            );
            let prof = key_text(row, "profile");
            let mut w = vec!["notes"];
            if !prof.is_empty() {
                w.extend(["--profile", &prof]);
            }
            w.extend(["ptask", &p]);
            if lane == "agent" {
                w.extend(["--owner", "agent"]);
            }
            w.extend(["tag", "--add", &tag, &key]);
            if run(&w, &Opt::silent()).code != 0 {
                say(
                    sys::TOOL,
                    &format!("size_back: could not tag {p} {key} {tag}"),
                );
                continue;
            }
            let Some(raw) = feed::row_line(&prof, &p, &lane, &key).filter(|r| !r.is_empty()) else {
                continue;
            };
            let mut again = v.clone();
            again.put("line", Value::Str(sig(walk::sig_text(&raw).as_bytes())));
            self.append(&[again.to_json()]);
        }
    }
}

/// The rows in judging order: rank (suggest.rs), then round-robin over projects by each one's rank
/// order, a cleanup row first within a round (review of #1222).
fn order(rows: Vec<Value>) -> Vec<Value> {
    let ranked = suggest::rank(rows);
    let mut keyed: Vec<(usize, f64, usize, Value)> = Vec::new();
    let by_project = json::group_by(ranked.into_iter().enumerate().collect(), |(_, r)| {
        r.at("project").clone()
    });
    for group in by_project {
        for (round, (i, row)) in group.into_iter().enumerate() {
            let cleanup = match row.at("cleanup") {
                Value::Null | Value::Bool(false) => 1.0,
                v => v.as_f64().unwrap_or(1.0),
            };
            keyed.push((round, cleanup, i, row));
        }
    }
    keyed.sort_by(|a, b| {
        (a.0, a.1, a.2)
            .partial_cmp(&(b.0, b.1, b.2))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    keyed.into_iter().map(|k| k.3).collect()
}

/// A row as the prompt shows it: `{project, stage, owner, key, text, tier}`, its size and details when it has them.
fn prompt_row(r: &Value) -> String {
    let mut v = Value::obj(
        ["project", "stage", "owner", "key", "text", "tier"]
            .iter()
            .map(|k| (*k, r.at(k).clone()))
            .collect(),
    );
    if !key_text(r, "row_size").is_empty() {
        v.put("size", r.at("row_size").clone());
    }
    if !key_text(r, "details").is_empty() {
        v.put("details", r.at("details").clone());
    }
    v.to_json()
}

fn count(lines: &str) -> usize {
    lines.lines().filter(|l| !l.is_empty()).count()
}

/// judge_work: the prompt block that lists, under each numbered row, the DISPATCH_TWIN_TOP queue items
/// of its project, active or landed (ok, with a PR) in the last DISPATCH_TWIN_DAYS, whose title shares at
/// least DISPATCH_TWIN_MIN percent of its words with the row's (the words and share of notes `similar`),
/// the row's own items left out; nothing when no row has one. Each row was shown alone, so the judge
/// started rows a queued item or a merged PR already covered: 16 of 22 wrong `fits` answers in the 7 days
/// to 2026-12-09 were cancels for a duplicate or an earlier fix (ar-8733).
fn work(rows: &str) -> String {
    if DISPATCH_TWIN_TOP <= 0 {
        return String::new();
    }
    let since = format!("{DISPATCH_TWIN_DAYS}d");
    let items = sys::queue_items(&["list", "--json", "--state", "active"]).and_then(|mut a| {
        a.extend(sys::queue_items(&[
            "list", "--json", "--state", "done", "--since", &since,
        ])?);
        Some(a)
    });
    let Some(items) = items else {
        say(
            sys::TOOL,
            "judge: could not read the queue, so no row is shown the work near it",
        );
        return String::new();
    };
    let items: Vec<Value> = items
        .into_iter()
        .filter(|v| matches!(v, Value::Obj(_)))
        .collect();
    let rows = json::values(rows);
    // Each row's text, then each item's title (else its task's first line), as the titles the row
    // grammar's home, `agent_core::md`, reads out of them: no type, area, hashtag or stamp.
    let flat = |s: String| s.replace(['\r', '\n', '\t'], " ");
    let texts: Vec<String> = rows
        .iter()
        .map(|r| flat(key_text(r, "text")))
        .chain(items.iter().map(|it| {
            let t = key_text(it, "title");
            flat(if t.is_empty() && matches!(it.at("title"), Value::Null) {
                key_text(it, "task")
                    .split('\n')
                    .next()
                    .unwrap_or("")
                    .to_string()
            } else {
                t
            })
        }))
        .collect();
    let titles: Vec<String> = texts.iter().map(|t| md::row_title_field(t)).collect();
    near(&rows, &items, &titles)
}

/// A title's words as notes `similar` takes them: lower case, split on space, cut of what is no letter
/// or digit at each end, three characters or more, each once.
fn words(s: &str) -> Vec<String> {
    let edge = |c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit());
    let mut w: Vec<String> = s
        .to_ascii_lowercase()
        .split_whitespace()
        .map(|w| w.trim_matches(edge).to_string())
        .filter(|w| w.chars().count() >= 3)
        .collect();
    w.sort();
    w.dedup();
    w
}

/// judge_work's block over `rows`, the queue `items` and `titles` (each row's, then each item's).
fn near(rows: &[Value], items: &[Value], titles: &[String]) -> String {
    let projects: Vec<String> = rows.iter().map(|r| key_text(r, "project")).collect();
    let t = |i: usize| titles.get(i).cloned().unwrap_or_default();
    let pool: Vec<Item> = items
        .iter()
        .enumerate()
        .map(|(k, it)| {
            let title: String = t(rows.len() + k)
                .chars()
                .take(DISPATCH_TWIN_CHARS as usize)
                .collect();
            Item {
                it,
                w: words(&title),
                title,
            }
        })
        .filter(|x| {
            projects.contains(&key_text(x.it, "project"))
                && (key_text(x.it, "state") != "done" || key_text(x.it, "outcome") == "landed")
                && !x.w.is_empty()
        })
        .collect();
    let mut blocks = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let lines = near_lines(row, &words(&t(i)), &pool);
        if lines.is_empty() {
            continue;
        }
        blocks.push(format!("Row {}:\n{}", i + 1, lines.join("\n")));
    }
    if blocks.is_empty() {
        return String::new();
    }
    format!(
        "\n\n## Queue items near each row (queued, running, in review, or landed in the last {DISPATCH_TWIN_DAYS} days)\n\n{}",
        blocks.join("\n\n")
    )
}

/// A queue item of the same project near a row's words: its record, title cut, and the title's words.
struct Item<'a> {
    it: &'a Value,
    title: String,
    w: Vec<String>,
}

/// The lines for one `row` (its title's words `w`): the top DISPATCH_TWIN_TOP items of `pool` whose
/// words share at least DISPATCH_TWIN_MIN percent with the row's, open first, one per title.
fn near_lines(row: &Value, w: &[String], pool: &[Item]) -> Vec<String> {
    let (p, key) = (key_text(row, "project"), key_text(row, "key"));
    let mut hits: Vec<(i64, bool, &Item)> = pool
        .iter()
        .filter(|x| {
            key_text(x.it, "project") == p
                && key_text(x.it, "slug") != key
                && key_text(x.it, "row") != format!("{p}:{key}")
                && key_text(x.it, "from") != format!("board:{p}:{key}")
        })
        .filter_map(|x| {
            let n = x.w.iter().filter(|a| w.contains(a)).count();
            let mut all: Vec<&String> = w.iter().chain(&x.w).collect();
            all.sort();
            all.dedup();
            let share = (n * 100 / all.len().max(1)) as i64;
            (n > 0 && share >= DISPATCH_TWIN_MIN)
                .then(|| (share, key_text(x.it, "state") == "done", x))
        })
        .collect();
    hits.sort_by_key(|h| (-h.0, h.1));
    let mut seen = std::collections::HashSet::new();
    hits.retain(|h| seen.insert(h.2.title.to_ascii_lowercase()));
    hits.truncate(DISPATCH_TWIN_TOP as usize);
    hits.iter()
        .map(|(_, done, x)| {
            let state = if *done {
                "landed".to_string()
            } else {
                key_text(x.it, "state")
            };
            let pr = key_text(x.it, "pr");
            let pr = if pr.is_empty() { pr } else { format!(", {pr}") };
            format!("- {} ({state}{pr}): {}", key_text(x.it, "slug"), x.title)
        })
        .collect()
}

/// The judge over `rows` for a fill: its exit and why it failed (empty when it did not).
pub(super) const OPS: &Ops = &[("judge", &["--nowait"], 0, |c| {
    let rows = c.stdin_text()?;
    if rows.trim().is_empty() {
        return Ok(0);
    }
    Ok(judge_rows(&rows, c.flag("--nowait") == Some("1")).0)
})];

pub(super) fn judge_rows(rows: &str, nowait: bool) -> (i32, String) {
    match Judge::load() {
        Ok(mut j) => {
            let rc = j.all(rows, nowait);
            (rc, j.why)
        }
        Err(why) => {
            say(sys::TOOL, &why);
            (1, why)
        }
    }
}

/// One `one` per batch, at most one under `nowait`. A budget stop ends them at once, and so do two failed
/// calls in a row, a judge that is down; the exit is the last failed batch's.
fn calls<T>(batches: impl Iterator<Item = T>, nowait: bool, mut one: impl FnMut(T) -> i32) -> i32 {
    let (mut rc, mut fails) = (0, 0);
    for batch in batches {
        let brc = one(batch);
        if brc == EX_BUDGET {
            return brc;
        }
        if brc != 0 {
            rc = brc;
        }
        fails = if brc != 0 { fails + 1 } else { 0 };
        if nowait || fails >= 2 {
            break;
        }
    }
    rc
}

/// The size tag verdict `v` puts on `row`: none on a row with a size or no id, or from a verdict that
/// is an error or names no size.
fn size_tag(row: &Value, v: &Value) -> Option<String> {
    let size = key_text(v, "size");
    (key_text(row, "row_size").is_empty()
        && key_text(v, "verdict") != "error"
        && matches!(size.as_str(), "S" | "M" | "L")
        && is_row_id(&key_text(v, "key")))
    .then(|| format!("size/{}", size.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    #[test]
    fn words_are_lower_trimmed_three_long_and_unique() {
        assert_eq!(
            words("Fix(game): the MENU crashes, the menu!"),
            ["crashes", "fix(game", "menu", "the"]
        );
        // NEGATIVE CONTROL: short words and bare punctuation are no words
        assert!(words("a an -- ..").is_empty());
    }

    #[test]
    fn a_row_is_shown_the_queue_items_near_it_and_not_its_own() {
        let rows = vec![
            j(r#"{"project":"gm","key":"gm-7","text":"x"}"#),
            j(r#"{"project":"gm","key":"gm-8","text":"y"}"#),
        ];
        let items = vec![
            j(r#"{"project":"gm","slug":"gm-3","state":"queued"}"#),
            j(r#"{"project":"gm","slug":"gm-4","state":"done","outcome":"landed","pr":"o/r#5"}"#),
            j(r#"{"project":"gm","slug":"gm-7","state":"queued"}"#),
            j(r#"{"project":"gm","slug":"gm-9","state":"done","outcome":"failed"}"#),
            j(r#"{"project":"other","slug":"ot-1","state":"queued"}"#),
        ];
        let titles: Vec<String> = [
            "the menu crashes on resume",
            "tidy the glossary",
            "menu crashes on resume",
            "the menu crashes on resume again",
            "the menu crashes on resume",
            "the menu crashes on resume",
            "the menu crashes on resume",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let got = near(&rows, &items, &titles);
        assert!(got.starts_with("\n\n## Queue items near each row (queued, running, in review, or landed in the last 14 days)\n\nRow 1:\n"));
        assert!(got.contains("- gm-3 (queued): menu crashes on resume"));
        assert!(got.contains("- gm-4 (landed, o/r#5): the menu crashes on resume again"));
        // NEGATIVE CONTROL: the row's own item, a failed item, another project and an unrelated row are not shown
        assert!(!got.contains("gm-7 ("));
        assert!(!got.contains("gm-9"));
        assert!(!got.contains("ot-1"));
        assert!(!got.contains("Row 2:"));
        assert_eq!(near(&rows, &[], &titles), "");
    }

    #[test]
    fn rows_go_round_robin_over_projects_a_cleanup_row_first_in_its_round() {
        let rows = ["a1", "a2", "b1"]
            .iter()
            .map(|k| {
                j(&format!(
                    r#"{{"project":"{}","key":"{k}","stage":"beta"}}"#,
                    &k[..1]
                ))
            })
            .collect();
        let keys: Vec<String> = order(rows).iter().map(|r| key_text(r, "key")).collect();
        assert_eq!(keys, ["a1", "b1", "a2"]);
    }

    #[test]
    fn the_prompt_row_carries_size_and_details_only_when_set() {
        let r = j(
            r#"{"project":"p","stage":"beta","owner":"agent","key":"k","text":"t","tier":1,"row_size":"s","details":"","line":"L"}"#,
        );
        assert_eq!(
            prompt_row(&r),
            r#"{"project":"p","stage":"beta","owner":"agent","key":"k","text":"t","tier":1,"size":"s"}"#
        );
    }

    #[test]
    fn two_failed_calls_in_a_row_or_a_budget_stop_end_the_judge_calls() {
        let run = |codes: &[i32], nowait: bool| {
            let mut made = 0;
            let rc = calls(codes.iter(), nowait, |c| {
                made += 1;
                *c
            });
            (rc, made)
        };
        assert_eq!(run(&[0, 0, 0], false), (0, 3));
        assert_eq!(run(&[1, 1, 0], false), (1, 2));
        // a good call between two failed ones clears the count, and the failure is still the exit
        assert_eq!(run(&[1, 0, 1, 0], false), (1, 4));
        assert_eq!(run(&[0, EX_BUDGET, 0], false), (EX_BUDGET, 2));
        assert_eq!(run(&[0, 0], true), (0, 1));
    }

    #[test]
    fn a_verdict_sizes_only_a_row_with_an_id_and_no_size() {
        let row = j(r#"{"key":"ar-1"}"#);
        let v = j(r#"{"key":"ar-1","verdict":"dispatch","size":"M"}"#);
        assert_eq!(size_tag(&row, &v).as_deref(), Some("size/m"));
        let sized = j(r#"{"key":"ar-1","row_size":"S"}"#);
        assert_eq!(size_tag(&sized, &v), None);
        for v in [
            r#"{"key":"ar-1","verdict":"error","size":"M"}"#,
            r#"{"key":"ar-1","verdict":"dispatch","size":"XL"}"#,
            r#"{"key":"ar-1","verdict":"dispatch"}"#,
            r#"{"key":"a row with no id","verdict":"dispatch","size":"M"}"#,
        ] {
            assert_eq!(size_tag(&row, &j(v)), None, "{v}");
        }
    }
}
