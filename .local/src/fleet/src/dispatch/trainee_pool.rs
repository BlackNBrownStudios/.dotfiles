//! What the trainee floor draws from and what of it a trainee takes (P225): the candidate walk's
//! open agent rows, the next queued item or board row each harness gets, and `trainee-pool`'s
//! report. The ladder's "is this harness open" gate stays in bash (ladder_open_why), so its answers
//! come in as `--pass` and `--held`.
//!
//! Its `fleet-dispatch store` ops:
//! trainee-rows --today D                       stdin the walk's `gates GS GS idle`; a row a line, in rank order
//! trainee-queued-pick --harness H              stdin queued item lines; the first one H's trainees take
//! trainee-board-pick --harness H [--refused F] stdin rows; the first one H's trainees take, F gets each no trainee takes
//! trainee-pool --today D --floor-why W --pass J --held J [-- --json]
//!     stdin `gates GS judged GS idle GS queued GS rooms`; J is `[{harness, why}]` in floor order, then `{source: why}`

use super::op::{json_of, lines, Ops};
use super::rank::{rank_fields, Regs, Today};
use super::startrows::start_harness;
use super::suggest::{self, word, Facts};
use super::trainee_gate::Gate;
use super::{board, candidates, sys};
use crate::call::{emit, need, say, Call};
use crate::ere::Ere;
use crate::json::{self, Value};
use std::collections::HashMap;
use std::io::Write;

/// The tags a board row's words size it by.
const SIZED_ERE: &str = "#(pts/[0-9]+|size/)";

fn failed(what: &str) -> i32 {
    say("fleet-dispatch", &format!("trainee_rows: {what}"));
    1
}

/// Each board row's full detail lines: a row's own `.details` carries only up to
/// DISPATCH_DETAIL_CHARS, and without the whole brief no row can be judged as promote would queue it.
fn briefs() -> Result<HashMap<[String; 3], String>, i32> {
    let r = sys::read(&["notes", "board", "--json"], None);
    let feed = r.ok().then(|| json::parse(&r.out)).flatten();
    let Some(feed) = feed else {
        return Err(failed("notes board --json failed"));
    };
    Ok(feed
        .at("rows")
        .items()
        .iter()
        .filter(|r| r.at("id") != &Value::Null)
        .map(|r| {
            let key = ["project", "owner", "id"].map(|f| r.at(f).to_json());
            let details: Vec<String> = r.at("details").items().iter().map(Value::text).collect();
            (key, details.join("\n"))
        })
        .collect())
}

/// The floor's read: one walk, a project's tier-3 rows first, ranked, without the rows triage
/// queues itself or a verdict holds. Each row gets its area and brief.
fn rows(walk: &str, today: &str) -> Result<Vec<Value>, i32> {
    let briefs = briefs()?;
    let (rc, walked) = candidates::t3_open(walk).map_err(|e| failed(&e))?;
    if rc != 0 {
        return Err(failed("the board walk failed"));
    }
    let today = Today::new(today).map_err(|e| failed(&e))?;
    let regs = Regs::new();
    let walked: Vec<Value> = walked
        .into_iter()
        .map(|mut row| {
            if row.get("row_tier").is_some() {
                let order = row.at("order").as_f64().unwrap_or(0.0);
                let t3 = vec![
                    row.at("rank").clone(),
                    row.at("prio").clone(),
                    Value::Num(0.0 - order),
                ];
                row.put("worker", Value::Str("tier3".into()));
                row.put("t3rank", Value::Arr(t3));
            }
            // a tier-3 row carries no why yet: it is ranked here, as t3_picks' rows are
            if !row.at("why").truthy() {
                rank_fields(&mut row, &today, &regs);
            }
            row
        })
        .collect();
    let (facts, verdicts) = Facts::load(&walked)?;
    let kept = open_to_floor(&facts, &verdicts, walked, &briefs);
    Ok(suggest::rank(first_of_each(kept)))
}

fn open_to_floor(
    facts: &Facts,
    verdicts: &[Value],
    walked: Vec<Value>,
    briefs: &HashMap<[String; 3], String>,
) -> Vec<Value> {
    let by: HashMap<[String; 3], &Value> = verdicts
        .iter()
        .map(|v| (["project", "owner", "key"].map(|f| v.at(f).to_json()), v))
        .collect();
    walked
        .into_iter()
        .filter(|c| word(c, "owner") == "agent" && !facts.triage_queued(c))
        .filter_map(|mut c| {
            let id = ["project", "owner", "key"].map(|f| c.at(f).to_json());
            let d = by.get(&id).copied();
            if d.is_some_and(|d| facts.holds_back(&c, d)) {
                return None;
            }
            let area = facts.area(&c, d.unwrap_or(&Value::Null));
            let brief = briefs.get(&id).cloned().unwrap_or_default();
            c.put("area", Value::Str(area));
            c.put("brief", Value::Str(brief));
            Some(c)
        })
        .collect()
}

/// jq's `unique_by([.project, .key])`: in key order, the first copy of each, so a tier-3 row's copy,
/// which the walk gives first, carries its worker.
fn first_of_each(rows: Vec<Value>) -> Vec<Value> {
    json::group_by(rows, |r| {
        Value::Arr(vec![r.at("project").clone(), r.at("key").clone()])
    })
    .into_iter()
    .filter_map(|g| g.into_iter().next())
    .collect()
}

fn title_of(row: &Value) -> String {
    board::strip_box(word(row, "text")).to_string()
}

/// The queue item promote would make of a board row, as the gate reads one: its id the slug, its
/// words then its full brief the task, and fill_day's cleanup and tier<N> tags. Judged on the words
/// alone, a row whose brief named ~/.agent/outcomes was promoted for ocfree and then refused at
/// start (ar-2488, 2026-11-23). A plan row's brief names its plan, outside the repo, so it is refused
/// too: promote would queue its phase chain under other slugs, never the one item the floor starts.
fn row_item(row: &Value) -> Value {
    let title = title_of(row);
    let brief = word(row, "brief");
    let task = match brief.is_empty() {
        true => title.clone(),
        false => format!("{title}\n{brief}"),
    };
    let mut tags = Vec::new();
    if row.at("cleanup").as_f64() == Some(0.0) {
        tags.push("cleanup".to_string());
    }
    if row.at("tier").truthy() {
        tags.push(format!("tier{}", row.at("tier").text()));
    }
    Value::obj(vec![
        ("slug", row.at("key").clone()),
        ("project", row.at("project").clone()),
        ("title", Value::Str(title)),
        ("task", Value::Str(task)),
        ("mode", Value::Str(String::new())),
        ("tags", Value::Str(tags.join(" "))),
    ])
}

/// What a board row's verdict is: a trainee takes it, or why none does.
enum Take {
    Yes,
    /// The row itself is refused, whatever the harness.
    Refused(String),
    /// A trainee may take it, but none of these harnesses lists its project.
    NoHarness,
}

fn row_take(gate: &Gate, row: &Value, hs: &[String]) -> Take {
    if let Some(why) = gate.why(&row_item(row), None) {
        return Take::Refused(why);
    }
    let project = word(row, "project");
    match hs.iter().any(|h| gate.harness_takes(h, project)) {
        true => Take::Yes,
        false => Take::NoHarness,
    }
}

/// Whether a harness's trainees may run the queued item.
fn item_ok(gate: &Gate, it: &Value, h: &str) -> bool {
    gate.why(it, None).is_none() && gate.harness_takes(h, word(it, "project"))
}

/// The first queued item, in queue order, the harness's trainees may run: unpinned, with points or
/// a size (row, #pts/N or any #size/ tag; the gate judges the band).
fn queued_pick<'a>(gate: &Gate, h: &str, queued: &'a [Value], sized: &Ere) -> Option<&'a Value> {
    queued.iter().find(|it| {
        let points = match it.at("points") {
            v if v.truthy() => v.text(),
            _ => String::new(),
        };
        let has_size = it.at("size").truthy() && it.at("size").as_str() != Some("");
        let measured = (!points.is_empty() && points.bytes().all(|b| b.is_ascii_digit()))
            || has_size
            || sized.is_match(word(it, "task"));
        measured && start_harness(it) == "claude" && item_ok(gate, it, h)
    })
}

/// The top-ranked board row the harness's trainees take; the rows no trainee takes go to `refused`.
fn board_pick<'a>(
    gate: &Gate,
    h: &str,
    rows: &'a [Value],
    sized: &Ere,
    refused: &mut Vec<&'a Value>,
) -> Option<&'a Value> {
    let one = [h.to_string()];
    for row in rows.iter().filter(|r| sized.is_match(word(r, "text"))) {
        match row_take(gate, row, &one) {
            Take::Yes => return Some(row),
            Take::Refused(_) => refused.push(row),
            Take::NoHarness => {}
        }
    }
    None
}

/// Type every text the gate will ask about in one notes call, not one a row.
fn know_rows(gate: &Gate, rows: &[Value]) {
    let texts: Vec<String> = rows
        .iter()
        .map(row_item)
        .flat_map(|it| {
            let (title, task) = (word(&it, "title"), word(&it, "task"));
            [title.to_string(), format!("{title} {task}")]
        })
        .collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    gate.know_kinds(&texts);
}

/// One line a harness, in the order given: the queued item it takes, else the board row, each taken
/// off its list before the next harness, or none, with the why of a harness the floor passes over.
/// A snapshot: the floor re-reads each harness's room after every start.
fn next_picks(
    gate: &Gate,
    pass: &[(String, Option<String>)],
    mut queued: Vec<Value>,
    mut eligible: Vec<Value>,
) -> Vec<(String, Value)> {
    let sized = Ere::icase(SIZED_ERE);
    let mut out = Vec::new();
    for (h, why) in pass {
        let mut next = vec![("harness", Value::Str(h.clone()))];
        if let Some(why) = why {
            next.push(("from", Value::Null));
            next.push(("why", Value::Str(why.clone())));
        } else if let Some(it) = queued_pick(gate, h, &queued, &sized).cloned() {
            next.push(("from", Value::Str("queue".into())));
            next.push(("id", it.at("slug").clone()));
            next.push(("project", it.at("project").clone()));
            next.push(("title", it.at("title").clone()));
            queued.retain(|q| q.at("slug") != it.at("slug"));
        } else if let Some(row) = board_pick(gate, h, &eligible, &sized, &mut Vec::new()).cloned() {
            next.push(("from", Value::Str("board".into())));
            next.push(("id", row.at("key").clone()));
            next.push(("project", row.at("project").clone()));
            next.push(("title", Value::Str(title_of(&row))));
            eligible
                .retain(|r| r.at("key") != row.at("key") || r.at("project") != row.at("project"));
        } else {
            next.push(("from", Value::Null));
        }
        out.push((h.clone(), Value::obj(next)));
    }
    out
}

/// A refusal with its row's own names and numbers cut, so like refusals count as one.
fn reason_key(why: &str) -> String {
    let has = |needle: &str| why.contains(needle);
    let key = if why.starts_with("its repo ") && has(" is not one a trainee") {
        let rest = why.split_once(" is not one a trainee").map_or("", |p| p.1);
        format!("its repo is not one a trainee{rest}")
    } else if has(" has no .githooks/sensitive-tokens.txt") {
        "its repo has no .githooks/sensitive-tokens.txt".into()
    } else if why.starts_with("its words match ") {
        "its words match the repo sensitive-tokens.txt".into()
    } else if let Some((_, rest)) = why
        .strip_prefix("it names ")
        .and_then(|r| r.split_once(", which "))
    {
        match rest.ends_with(" does not track") {
            true => "it names a file which the repo does not track".into(),
            false => format!("it names a file which {rest}"),
        }
    } else if why.starts_with("its kind ") && has(" opens no PR") {
        let rest = why.split_once(" opens no PR").map_or("", |p| p.1);
        format!("its kind opens no PR{rest}")
    } else if why.starts_with("a ladder run took it once already ") {
        "a ladder run took it once already".into()
    } else {
        why.to_string()
    };
    Ere::new("[0-9]+").replace(&key, "N", true)
}

/// Each row's take, the rows split over up to 8 threads: each runs git on its own, and 1,298 rows
/// one at a time took 100 s in bash, past fleet-bench's BENCH_TRAINEE_CMD timeout (2026-11-19).
fn takes(gate: &Gate, rows: &[Value], hs: &[String]) -> Vec<Take> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let size = rows.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let parts: Vec<_> = rows
            .chunks(size)
            .map(|part| {
                s.spawn(move || {
                    part.iter()
                        .map(|r| row_take(gate, r, hs))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|p| p.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

/// Each refusal and how many rows it turned away, the most first.
fn counted(whys: impl Iterator<Item = String>) -> Vec<(usize, String)> {
    let mut by: HashMap<String, usize> = HashMap::new();
    for why in whys {
        *by.entry(why).or_default() += 1;
    }
    let mut out: Vec<(usize, String)> = by.into_iter().map(|(why, n)| (n, why)).collect();
    out.sort_by(|a, b| b.cmp(a));
    out
}

/// Per trainee source its slots and what its cap is computed from (claude-acct room --json), how
/// many are busy (every item live on it, canaries too), whether it is open, and its harnesses' next rows.
fn sources(
    harnesses: &Value,
    rooms: &Value,
    held: &Value,
    nexts: Vec<(String, Value)>,
) -> Vec<Value> {
    let source = |h: &str| word(harnesses.at(h), "source").to_string();
    json::group_by(nexts, |(h, _)| Value::Str(source(h)))
        .into_iter()
        .map(|group| {
            let s = group.first().map_or_else(String::new, |(h, _)| source(h));
            let r = rooms
                .at("sources")
                .items()
                .iter()
                .find(|r| r.at("name").as_str() == Some(s.as_str()))
                .unwrap_or(&Value::Null);
            let or_null = |v: &Value| if v.truthy() { v.clone() } else { Value::Null };
            let ok = r.at("room").at("ok");
            let hold = held.at(&s);
            let open = ok == &Value::Bool(true);
            let room = if open && hold.truthy() {
                Value::Bool(false)
            } else {
                ok.clone()
            };
            let why = [
                if open { hold.clone() } else { Value::Null },
                r.at("room").at("why").clone(),
            ]
            .into_iter()
            .find(Value::truthy)
            .unwrap_or_else(|| {
                Value::Str(match s.is_empty() {
                    true => "the harness names no source".into(),
                    false => format!("claude-acct room --json has no source {s}"),
                })
            });
            let name = match s.is_empty() {
                true => Value::Null,
                false => Value::Str(s.clone()),
            };
            Value::obj(vec![
                ("name", name),
                ("slots", or_null(r.at("max_live"))),
                ("basis", or_null(r.at("max_live_basis"))),
                ("busy", or_null(r.at("live"))),
                ("room", room),
                ("why", why),
                (
                    "next",
                    Value::Arr(group.into_iter().map(|(_, n)| n).collect()),
                ),
            ])
        })
        .collect()
}

fn source_lines(src: &Value) -> Vec<String> {
    let or = |key: &str, unset: &str| match src.at(key) {
        v if v.truthy() => v.text(),
        _ => unset.to_string(),
    };
    let slots = match src.at("slots").truthy() {
        true => format!(
            "{} slots ({})",
            src.at("slots").text(),
            src.at("basis").text()
        ),
        false => "no slot cap".into(),
    };
    let room = match src.at("room").truthy() {
        true => "open".into(),
        false => format!("shut, {}", src.at("why").text()),
    };
    let mut out = vec![format!(
        "source {}: {slots}, {} busy, {room}",
        or("name", "-"),
        or("busy", "?")
    )];
    out.extend(src.at("next").items().iter().map(|n| {
        let next = if n.at("from").truthy() {
            let title: String = n.at("title").text().chars().take(80).collect();
            format!(
                "{} {} {}: {title}",
                n.at("from").text(),
                n.at("project").text(),
                n.at("id").text()
            )
        } else if n.at("why").truthy() {
            format!("none, {}", n.at("why").text())
        } else {
            "none it takes".into()
        };
        format!("  {} next: {next}", n.at("harness").text())
    }));
    out
}

fn harness_of(c: &Call) -> Result<&str, String> {
    need(c, "--harness")
}

/// `--pass`: the floor's harnesses in its order, each with why the floor passes it over.
fn passed(c: &Call) -> Result<Vec<(String, Option<String>)>, String> {
    Ok(json_of(c, "--pass")?
        .items()
        .iter()
        .map(|p| {
            let why = p.at("why").as_str().map(str::to_string);
            (word(p, "harness").to_string(), why)
        })
        .collect())
}

/// claude-acct's rooms, else said and nothing: no source then shows its slots.
fn rooms_of(text: &str) -> Value {
    let rooms = json::parse(text.trim()).filter(|r| matches!(r.at("sources"), Value::Arr(_)));
    rooms.unwrap_or_else(|| {
        say(
            "trainee pool",
            "claude-acct room --json gave no answer, so no source shows its slots",
        );
        Value::Null
    })
}

/// What `trainee-pool` reports.
struct Report {
    rows: usize,
    eligible: usize,
    harnesses: Vec<String>,
    floor_why: String,
    refused: Vec<(usize, String)>,
    sources: Vec<Value>,
}

impl Report {
    fn floor(&self) -> &'static str {
        match self.floor_why.is_empty() {
            true => "open",
            false => "shut",
        }
    }

    fn json(self) -> Value {
        let floor = Value::obj(vec![
            ("state", Value::Str(self.floor().into())),
            ("why", Value::Str(self.floor_why)),
        ]);
        let refused = self
            .refused
            .into_iter()
            .map(|(count, why)| {
                Value::obj(vec![
                    ("count", Value::Num(count as f64)),
                    ("why", Value::Str(why)),
                ])
            })
            .collect();
        Value::obj(vec![
            ("rows", Value::Num(self.rows as f64)),
            ("eligible", Value::Num(self.eligible as f64)),
            ("floor", floor),
            ("refused", Value::Arr(refused)),
            ("sources", Value::Arr(self.sources)),
        ])
    }

    fn text(&self) -> Vec<String> {
        let names = match self.harnesses.is_empty() {
            true => "none".to_string(),
            false => self.harnesses.join(" "),
        };
        let mut out = vec![format!(
            "trainee pool: {} of {} open agent-board rows (the ones the floor sees) are ones a trainee takes (harnesses: {names})",
            self.eligible, self.rows
        )];
        out.extend(
            self.refused
                .iter()
                .map(|(count, why)| format!("  {count:>4}  {why}")),
        );
        let why = match self.floor_why.is_empty() {
            true => String::new(),
            false => format!(", {}", self.floor_why),
        };
        out.push(format!("trainee floor: {}{why}", self.floor()));
        out.extend(self.sources.iter().flat_map(source_lines));
        out
    }
}

/// The rows a trainee of `hs` takes, and each refusal with how many rows it turned away.
fn sorted(gate: &Gate, rows: &[Value], hs: &[String]) -> (Vec<Value>, Vec<(usize, String)>) {
    let mut eligible = Vec::new();
    let mut whys = Vec::new();
    for (row, take) in rows.iter().zip(takes(gate, rows, hs)) {
        match take {
            Take::Yes => eligible.push(row.clone()),
            Take::Refused(why) => whys.push(reason_key(&why)),
            Take::NoHarness => whys.push(reason_key("no trainee harness takes its project")),
        }
    }
    (eligible, counted(whys.into_iter()))
}

fn pool_op(c: &Call) -> Result<i32, String> {
    let as_json = match c.words.first().map(String::as_str) {
        None => false,
        Some("--json") => true,
        Some(w) => return Err(format!("trainee-pool: {w} is no --json")),
    };
    let pass = passed(c)?;
    let held = json_of(c, "--held")?;
    let floor_why = need(c, "--floor-why")?.to_string();
    let input = c.stdin_text()?;
    let parts: Vec<&str> = input.trim_end_matches('\n').split('\x1d').collect();
    let [gates, judged, idle, queued, rooms] = parts[..] else {
        return Err("trainee-pool: stdin is not gates, judged, idle, queued and rooms".into());
    };
    let walk = format!("{gates}\x1d{judged}\x1d{idle}");
    let rows = match rows(&walk, need(c, "--today")?) {
        Ok(rows) => rows,
        Err(rc) => return Ok(rc),
    };
    let queued = json::slurp(queued, "trainee-pool queued items")?;
    let rooms = rooms_of(rooms);
    let gate = Gate::load()?;
    know_rows(&gate, &rows);
    let harnesses: Vec<String> = pass.iter().map(|p| p.0.clone()).collect();
    let (eligible, refused) = sorted(&gate, &rows, &harnesses);
    let report = Report {
        rows: rows.len(),
        eligible: eligible.len(),
        harnesses,
        floor_why,
        refused,
        sources: sources(
            &gate.harnesses,
            &rooms,
            &held,
            next_picks(&gate, &pass, queued, eligible),
        ),
    };
    if as_json {
        emit(report.json().to_json());
        return Ok(0);
    }
    lines(report.text())
}

pub(crate) const OPS: &Ops = &[
    ("trainee-rows", &["--today"], 0, |c| {
        match rows(&c.stdin_text()?, need(c, "--today")?) {
            Ok(rows) => lines(rows.iter().map(Value::to_json).collect()),
            Err(rc) => Ok(rc),
        }
    }),
    ("trainee-queued-pick", &["--harness"], 0, |c| {
        let h = harness_of(c)?;
        let queued = json::slurp(&c.stdin_text()?, "trainee-queued-pick")?;
        let gate = Gate::load()?;
        let pick = queued_pick(&gate, h, &queued, &Ere::icase(SIZED_ERE));
        lines(pick.map(Value::to_json).into_iter().collect())
    }),
    ("trainee-board-pick", &["--harness", "--refused"], 0, |c| {
        let h = harness_of(c)?;
        let rows = json::slurp(&c.stdin_text()?, "trainee-board-pick")?;
        let gate = Gate::load()?;
        know_rows(&gate, &rows);
        let mut refused = Vec::new();
        let pick = board_pick(&gate, h, &rows, &Ere::icase(SIZED_ERE), &mut refused);
        if let Some(file) = c.flag("--refused") {
            let new: String = refused
                .iter()
                .map(|r| {
                    format!(
                        "{}\t{}\n",
                        json::tsv_escape(word(r, "project")),
                        json::tsv_escape(word(r, "key"))
                    )
                })
                .collect();
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
                .and_then(|mut f| f.write_all(new.as_bytes()))
                .map_err(|e| format!("trainee-board-pick: cannot write {file}: {e}"))?;
        }
        lines(pick.map(Value::to_json).into_iter().collect())
    }),
    (
        "trainee-pool",
        &["--today", "--floor-why", "--pass", "--held"],
        1,
        pool_op,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap_or(Value::Null)
    }

    #[test]
    fn a_row_reads_as_the_item_promote_would_make() {
        let it = row_item(&v(
            r##"{"key":"k1","project":"p","text":"- [ ] fix x","brief":"  see a.sh","cleanup":0,"tier":1}"##,
        ));
        assert_eq!(word(&it, "slug"), "k1");
        assert_eq!(word(&it, "task"), "fix x\n  see a.sh");
        assert_eq!(word(&it, "tags"), "cleanup tier1");
    }

    #[test]
    fn like_refusals_count_as_one() {
        assert_eq!(
            reason_key("its repo /r/a is not one a trainee may see (DISPATCH_TRAINEE_REPOS)"),
            "its repo is not one a trainee may see (DISPATCH_TRAINEE_REPOS)"
        );
        assert_eq!(
            reason_key("it names a/b.rs, which /r does not track"),
            "it names a file which the repo does not track"
        );
        assert_eq!(
            reason_key("it is 13 points, and a trainee takes 8 at most"),
            "it is N points, and a trainee takes N at most"
        );
        assert_eq!(
            reason_key("its kind perf opens no PR"),
            "its kind opens no PR"
        );
        assert_eq!(
            counted(["b", "a", "b", "c"].map(String::from).into_iter()),
            [(2, "b".into()), (1, "c".into()), (1, "a".into())]
        );
    }

    #[test]
    fn a_held_source_is_shut_with_the_holds_why() {
        let harnesses = v(r#"{"g":{"source":"go"},"n":{}}"#);
        let rooms = v(
            r#"{"sources":[{"name":"go","max_live":2,"max_live_basis":"cap","live":1,"room":{"ok":true}}]}"#,
        );
        let nexts = vec![
            ("g".to_string(), v(r#"{"harness":"g","from":null}"#)),
            (
                "n".to_string(),
                v(r#"{"harness":"n","from":null,"why":"x"}"#),
            ),
        ];
        let srcs = sources(&harnesses, &rooms, &v(r#"{"go":"held"}"#), nexts);
        let text: Vec<String> = srcs.iter().flat_map(source_lines).collect();
        assert_eq!(
            text,
            [
                "source -: no slot cap, ? busy, shut, the harness names no source",
                "  n next: none, x",
                "source go: 2 slots (cap), 1 busy, shut, held",
                "  g next: none it takes",
            ]
        );
    }

    #[test]
    fn a_tier3_copy_wins_over_its_open_copy() {
        let rows = vec![
            v(r#"{"project":"p","key":"b"}"#),
            v(r#"{"project":"p","key":"a","worker":"tier3"}"#),
            v(r#"{"project":"p","key":"a","worker":"fleet"}"#),
        ];
        let got: Vec<String> = first_of_each(rows).iter().map(Value::to_json).collect();
        assert_eq!(
            got,
            [
                r#"{"project":"p","key":"a","worker":"tier3"}"#,
                r#"{"project":"p","key":"b"}"#
            ]
        );
    }
}
