//! fleet-bench skills (lib/kpi.sh skills_json, cmd_skills): per skill, the queue items finished
//! in the last N days whose sessions ran it (the outcome rows' uses.skills, and uses.slash
//! naming a skill dir, so a dispatched /one-shot counts), joined to what came of them. Each
//! prints what the jq it replaced printed, byte for byte.

use super::items::{self, Outcomes};
use super::kpi::ratio;
use crate::json::{self, Value};
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

/// What the report reads: the done items of the window, their sessions' outcome rows, the CI
/// rows (`pr-ci.jsonl`) with ci_moved's map of a moved repo's old slug to its new one, and the
/// reds read, with whether that read worked.
pub struct Inputs<'a> {
    pub days: i64,
    pub names: BTreeSet<String>,
    pub items: &'a [Value],
    pub outcomes: &'a Outcomes,
    pub reds: HashMap<String, Value>,
    pub reds_read: bool,
    pub ci: &'a [Value],
    pub moved: &'a Value,
}

/// The skills a slash command may name: each directory of `dir` holding a `SKILL.md`
/// (`find -L dir -mindepth 2 -maxdepth 2 -name SKILL.md`).
pub fn names(dir: &std::path::Path) -> BTreeSet<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return BTreeSet::new();
    };
    rd.filter_map(Result::ok)
        .filter(|e| e.path().join("SKILL.md").is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

/// A finished item as the report scores it.
struct Done<'a> {
    item: &'a Value,
    pk: Vec<String>,
    skills: BTreeSet<String>,
    reverted: bool,
    red: Value,
}

impl Done<'_> {
    fn cancelled(&self) -> bool {
        self.item.at("outcome").as_str() == Some("cancelled")
    }
    fn landed(&self) -> bool {
        items::landed(self.item)
    }
}

/// `sub("^[^:]+:"; "")`: a plugin prefix dropped.
fn bare(s: &str) -> &str {
    match s.find(':') {
        Some(i) if i > 0 => &s[i + 1..],
        _ => s,
    }
}

/// The keys of a `uses.<kind>` object.
fn used<'a>(row: &'a Value, kind: &str) -> impl Iterator<Item = &'a str> {
    let kv = match row.at("uses").at(kind) {
        Value::Obj(kv) => kv.as_slice(),
        _ => &[],
    };
    kv.iter().map(|(k, _)| bare(k))
}

fn done<'a>(i: &Inputs, item: &'a Value) -> Done<'a> {
    let pk = items::prkeys(item);
    let rows: Vec<Value> = items::sids(item)
        .into_iter()
        .filter_map(|s| i.outcomes.get(s))
        .collect();
    let skills = rows
        .iter()
        .flat_map(|r| {
            used(r, "skills")
                .chain(used(r, "slash").filter(|s| i.names.contains(*s)))
                .map(str::to_owned)
        })
        .collect();
    let reverted = rows
        .iter()
        .any(|r| items::reverted(r.at("prs").items(), &pk));
    let red = item
        .at("slug")
        .as_str()
        .and_then(|s| i.reds.get(s))
        .cloned()
        .unwrap_or(Value::Null);
    Done {
        item,
        pk,
        skills,
        reverted,
        red,
    }
}

fn num(n: usize) -> Value {
    Value::Num(n as f64)
}

/// `.gate_runs > 0`, in jq's order of values (a string is past any number).
fn ran_gate(ci: &Value) -> bool {
    json::cmp(ci.or("gate_runs", &Value::Num(0.0)), &Value::Num(0.0)).is_gt()
}

/// What the CI rows of the landed PRs of a group say.
struct CiCount {
    prs: usize,
    gated: usize,
    first: usize,
    red_sum: f64,
}

/// The CI rows of the landed items' PRs, each PR once under its canonical slug.
fn ci_counts(landed: &[&&&Done], ci: &HashMap<String, &Value>, moved: &Value) -> CiCount {
    let pks: BTreeSet<String> = (landed.iter())
        .flat_map(|d| d.pk.iter())
        .map(|k| items::canon(k, moved))
        .collect();
    let cr: Vec<&Value> = pks
        .iter()
        .filter_map(|k| ci.get(k.as_str()).copied())
        .collect();
    let ran: Vec<&&Value> = cr.iter().filter(|c| ran_gate(c)).collect();
    CiCount {
        prs: cr.len(),
        gated: ran.len(),
        first: ran
            .iter()
            .filter(|c| c.at("gate_red") == &Value::Num(0.0))
            .count(),
        red_sum: cr
            .iter()
            .map(|c| c.or("ci_red", &Value::Num(0.0)).as_f64().unwrap_or(0.0))
            .sum(),
    }
}

/// One row of the report: the items `it` scored under `name`; its item count first.
fn score(i: &Inputs, name: &str, it: &[&Done], ci: &HashMap<String, &Value>) -> (usize, Value) {
    let n: Vec<&&Done> = it.iter().filter(|d| !d.cancelled()).collect();
    let l: Vec<&&&Done> = n.iter().filter(|d| d.landed()).collect();
    let rated = n.iter().filter(|d| items::rated(d.item)).count();
    let c = ci_counts(&l, ci, i.moved);
    let tried: Vec<&&Done> = n
        .iter()
        .copied()
        .filter(|d| d.item.or("fix_tries", &Value::Str(String::new())).as_str() != Some(""))
        .collect();
    let fixed = tried.iter().filter(|d| d.landed()).count();
    let held = l.iter().filter(|d| !d.reverted).count();
    let rok = n.iter().filter(|d| d.red.as_str() == Some("fixed")).count();
    let rbad = n.iter().filter(|d| items::red_again(&d.red)).count();
    let reds = |x: usize| if i.reds_read { num(x) } else { Value::Null };
    let f = |k: &str, v: Value| (k.to_string(), v);
    let row = Value::Obj(vec![
        f("skill", Value::Str(name.to_string())),
        f("items", num(n.len())),
        f("cancelled", num(it.len() - n.len())),
        f("landed", num(l.len())),
        f("rated", num(rated)),
        f("landed_rate", ratio(l.len() as f64, rated as f64)),
        f(
            "failed",
            num(n
                .iter()
                .filter(|d| d.item.at("outcome").as_str() == Some("failed"))
                .count()),
        ),
        f("held", num(held)),
        f("held_rate", ratio(held as f64, l.len() as f64)),
        f("ci_prs", num(c.prs)),
        f("ci_red_per_pr", ratio(c.red_sum, c.prs as f64)),
        f("gated", num(c.gated)),
        f("first_pass", num(c.first)),
        f("first_pass_share", ratio(c.first as f64, c.gated as f64)),
        f("fix_tried", num(tried.len())),
        f("fixed", num(fixed)),
        f("fixed_rate", ratio(fixed as f64, tried.len() as f64)),
        f("reds", reds(rok + rbad)),
        f("reds_held", reds(rok)),
        f(
            "reds_held_rate",
            if i.reds_read {
                ratio(rok as f64, (rok + rbad) as f64)
            } else {
                Value::Null
            },
        ),
    ]);
    (n.len(), row)
}

/// The report: `all items`, each skill by its items (most first, then by name), `none recorded`.
pub fn report(i: &Inputs) -> Result<Value, String> {
    let done: Vec<Done> = items::objects(i.items)?
        .into_iter()
        .map(|it| done(i, it))
        .collect();
    let ci: HashMap<String, &Value> =
        i.ci.iter()
            .filter(|c| c.at("repo").truthy() && c.at("number").truthy())
            .map(|c| (items::canon(&items::itemkey(c), i.moved), c))
            .collect();
    let all: Vec<&Done> = done.iter().collect();
    let mut rows = vec![score(i, "all items", &all, &ci).1];
    let names: BTreeSet<&String> = done.iter().flat_map(|d| d.skills.iter()).collect();
    let mut per: Vec<(usize, &String, Value)> = names
        .into_iter()
        .map(|s| {
            let of: Vec<&Done> = done.iter().filter(|d| d.skills.contains(s)).collect();
            let (n, row) = score(i, s, &of, &ci);
            (n, s, row)
        })
        .collect();
    per.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.as_bytes().cmp(b.1.as_bytes()))
    });
    rows.extend(per.into_iter().map(|p| p.2));
    let none: Vec<&Done> = done.iter().filter(|d| d.skills.is_empty()).collect();
    rows.push(score(i, "none recorded", &none, &ci).1);
    Ok(Value::Obj(vec![
        ("days".into(), Value::Num(i.days as f64)),
        ("skills".into(), Value::Arr(rows)),
    ]))
}

/// `c($r; $a; $b)`: a ratio with the counts behind it, `-` over none.
fn cell(r: &Value, a: &Value, b: &Value) -> String {
    if b.as_f64() == Some(0.0) {
        "-".into()
    } else {
        format!("{} ({}/{})", r.text(), a.text(), b.text())
    }
}

/// The report as `fleet-bench skills` prints it.
pub fn table(j: &Value) -> String {
    let mut out = format!(
        "Queue items finished in the last {} days, by each skill their sessions ran (outcome rows' Skill calls and skill slash commands). Each ratio carries its count: held is landed with its PR not reverted, CI red is red CI runs per landed PR with a pr-ci row, first pass the share of those green at the gate first time, fixed is landed after a fix-ci try, reds held is a red fix that `fleet-bench reds` reads fixed (? when it cannot be read). Counts, not a grade: skills ran different tasks.\n\n",
        j.at("days").text()
    );
    out.push_str("| Skill | Items | Cancelled | Landed | Failed | Held | CI red | First pass | Fixed after fix-ci | Reds held |\n");
    out.push_str("|---|---|---|---|---|---|---|---|---|---|\n");
    for s in j.at("skills").items() {
        let g = |k: &str| s.at(k);
        let ci = if g("ci_prs").as_f64() == Some(0.0) {
            "-".to_string()
        } else {
            format!("{} ({} PRs)", g("ci_red_per_pr").text(), g("ci_prs").text())
        };
        let reds = if g("reds") == &Value::Null {
            "?".to_string()
        } else {
            cell(g("reds_held_rate"), g("reds_held"), g("reds"))
        };
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            g("skill").text(),
            g("items").text(),
            g("cancelled").text(),
            cell(g("landed_rate"), g("landed"), g("rated")),
            g("failed").text(),
            cell(g("held_rate"), g("held"), g("landed")),
            ci,
            cell(g("first_pass_share"), g("first_pass"), g("gated")),
            cell(g("fixed_rate"), g("fixed"), g("fix_tried")),
            reds,
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn vals(lines: &[&str]) -> Vec<Value> {
        lines.iter().map(|l| json::parse(l).unwrap()).collect()
    }

    /// The bats fixture of `skills`: a, e in s1; b in s2; c, d in s3; f's session has no row.
    /// Three sessions of one account: the skills and slash commands they ran, one PR reverted.
    fn game_outcomes(s: &Scratch) {
        write(
            &s.0.join("game/2026-12.jsonl"),
            &[
                r#"{"session_id":"s1","uses":{"skills":{"fix-red":1},"slash":{"one-shot":1}}}"#,
                r#"{"session_id":"s2","uses":{"slash":{"my:fix-red":1}}}"#,
                r#"{"session_id":"s3","uses":{"slash":{"one-shot":1,"exit":1}},"prs":[{"repo":"o/r","number":3,"reverted":true}]}"#,
            ]
            .join("\n"),
        );
    }

    const COLS: [&str; 13] = [
        "skill",
        "items",
        "cancelled",
        "landed",
        "landed_rate",
        "failed",
        "held_rate",
        "ci_prs",
        "ci_red_per_pr",
        "first_pass_share",
        "fixed_rate",
        "reds",
        "reds_held_rate",
    ];

    /// Each skill row's chosen fields as one JSON line.
    fn columns(j: &Value, fields: &[&str]) -> Vec<String> {
        j.at("skills")
            .items()
            .iter()
            .map(|r| {
                fields
                    .iter()
                    .map(|k| r.at(k).to_json())
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .collect()
    }

    #[test]
    fn each_skill_is_scored_on_landed_held_ci_fix_and_reds() {
        let s = Scratch::new("bench-skills");
        game_outcomes(&s);
        let o = Outcomes::load(&s.0).unwrap();
        let items = vals(&[
            r#"{"slug":"a","outcome":"landed","sessions":"s1","pr":"o/r#1"}"#,
            r#"{"slug":"b","outcome":"landed","sessions":"s2","pr":"o/r#2"}"#,
            r#"{"slug":"c","outcome":"landed","sessions":"s3","pr":"o/r#3","fix_tries":"1 abc"}"#,
            r#"{"slug":"d","outcome":"failed","sessions":"s3"}"#,
            r#"{"slug":"e","outcome":"cancelled","sessions":"s1"}"#,
            r#"{"slug":"f","outcome":"landed","sessions":"s9","pr":"o/r#9"}"#,
        ]);
        let ci = vals(&[
            r#"{"repo":"o/r","number":1,"ci_red":0,"gate_runs":1,"gate_red":0}"#,
            r#"{"repo":"o/r","number":3,"ci_red":2,"gate_runs":1,"gate_red":1}"#,
        ]);
        let reds = items::reds_by_slug(&vals(&[
            r#"{"slug":"a","outcome":"fixed"}"#,
            r#"{"slug":"b","outcome":"came back"}"#,
            r#"{"slug":"x","outcome":"fixed","cleanup":true}"#,
        ]));
        let mut i = Inputs {
            days: 7,
            names: ["fix-red".to_string(), "one-shot".to_string()].into(),
            items: &items,
            outcomes: &o,
            reds,
            reds_read: true,
            ci: &ci,
            moved: &Value::Null,
        };
        let j = report(&i).unwrap();
        let rows = columns(&j, &COLS);
        assert_eq!(
            rows,
            [
                r#""all items",5,1,4,0.8,1,0.75,2,1,0.5,1,2,0.5"#,
                r#""one-shot",3,1,2,0.667,1,0.5,2,1,0.5,1,1,1"#,
                r#""fix-red",2,1,2,1,0,1,1,0,1,null,2,0.5"#,
                r#""none recorded",1,0,1,1,0,1,0,null,null,null,0,null"#,
            ]
        );
        i.reds_read = false;
        let j = report(&i).unwrap();
        assert!(table(&j)
            .contains("| fix-red | 2 | 1 | 1 (2/2) | 0 | 1 (2/2) | 0 (1 PRs) | 1 (1/1) | - | ? |"));
    }

    #[test]
    fn a_plugin_prefix_is_dropped_and_a_bare_name_kept() {
        assert_eq!(bare("my:fix-red"), "fix-red");
        assert_eq!(bare("fix-red"), "fix-red");
        assert_eq!(bare(":x"), ":x");
    }

    #[test]
    fn an_item_that_is_not_an_object_fails_the_report() {
        let s = Scratch::new("bench-skills-bad");
        let o = Outcomes::load(&s.0).unwrap();
        let items = vals(&["3"]);
        let i = Inputs {
            days: 1,
            names: BTreeSet::new(),
            items: &items,
            outcomes: &o,
            reds: HashMap::new(),
            reds_read: true,
            ci: &[],
            moved: &Value::Null,
        };
        assert!(report(&i).is_err());
    }
}
