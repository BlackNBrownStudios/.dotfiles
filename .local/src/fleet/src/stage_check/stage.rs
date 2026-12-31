//! Stage mode: the Requirements rows of the project's stage and every stage below it.

use super::docs::{depts_text, enforced_from, known_dept, rows};
use super::judge::{line, Evidence, Extra};
use super::{at_least, die, front_page, head_tag, ladder_text, Ctx, R};
use fleet_base::json::{count, str_or_null, text, Value};

/// One judged Requirements row.
struct Res {
    stage: String,
    r: &'static str,
    req: String,
    check: String,
    dept: String,
    ev: Vec<String>,
}

pub(super) fn stage(c: &mut Ctx) -> R<i32> {
    let stages = ladder_text();
    let ladder: Vec<&str> = stages.split_whitespace().collect();
    if ladder.is_empty() {
        return Err(die("notes projects --stages printed nothing"));
    }
    let target = target(c, &ladder)?;
    if !at_least(&ladder, &target, ladder[0]) {
        return Err(die(&format!("unknown stage \"{target}\" (want: {stages})")));
    }
    let res = judged(c, &ladder, &target)?;
    if c.a.by_dept {
        by_dept(&c.stages_doc, &res);
    }
    let from = enforced_from(&c.stages_doc);
    let today = fleet_base::env_set("STAGE_GATE_TODAY")
        .unwrap_or_else(|| fleet_base::clock::local_day(fleet_base::clock::now_f64() as i64));
    let fails = res.iter().filter(|x| x.r == "FAIL").count();
    let blocks = fails > 0 && !from.is_empty() && today.as_str() >= from.as_str();
    let name = &c.a.name;
    if c.a.json {
        println!("{}", report(c, &target, &res, &from, blocks).to_pretty());
    } else if fails == 0 {
        println!("gate: {name} meets #{target}");
    } else if blocks {
        println!("gate: {name} fails {fails} row(s) for #{target}");
    } else {
        let until = if from.is_empty() {
            "an Enforced from: date is set"
        } else {
            &from
        };
        println!("gate: {name} fails {fails} row(s) for #{target} (report-only until {until})");
    }
    Ok(if blocks { 1 } else { 0 })
}

/// `--stage`, else the stage the project's front page declares; exit 2, said, when neither.
fn target(c: &mut Ctx, ladder: &[&str]) -> R<String> {
    if c.a.target.is_empty() && !c.lab.is_empty() {
        let page = front_page(&c.lab)?;
        c.a.target = head_tag(&page, ladder).unwrap_or("").to_string();
    }
    if c.a.target.is_empty() {
        return Err(die(&format!(
            "\"{}\" declares no stage; pass --stage",
            c.a.name
        )));
    }
    Ok(c.a.target.clone())
}

/// Each Requirements row at or below the target that applies, judged, its line printed unless
/// `--json` or `--by-dept` reports it.
fn judged(c: &Ctx, ladder: &[&str], target: &str) -> R<Vec<Res>> {
    let depts = depts_text(&c.stages_doc);
    let mut evidence: Option<Evidence> = None;
    let mut res: Vec<Res> = Vec::new();
    for row in rows(&c.stages_doc, "Requirements") {
        let (st, app, req, check, dept) = (
            crate::nth(&row, 0),
            crate::nth(&row, 1),
            crate::nth(&row, 2),
            crate::nth(&row, 3),
            crate::nth(&row, 4),
        );
        known_dept(&c.stages_doc, &depts, dept, req)?;
        if !at_least(ladder, target, st) || !c.applies(app) {
            continue;
        }
        let r = c.judge(check, target);
        let ev = if matches!(r, "HUMAN" | "TODO") {
            evidence
                .get_or_insert_with(|| Evidence::load(&c.lab))
                .of(st, req)
        } else {
            Vec::new()
        };
        if !c.a.json && !c.a.by_dept {
            println!("{}", line(5, r, st, req, check, &Extra::Evidence(&ev)));
        }
        res.push(Res {
            stage: st.into(),
            r,
            req: req.into(),
            check: check.into(),
            dept: dept.into(),
            ev,
        });
    }
    Ok(res)
}

/// `--by-dept`: the rows under each Department that has any, with its met count.
fn by_dept(stages_doc: &str, res: &[Res]) {
    for d in rows(stages_doc, "Departments") {
        let (id, title) = (crate::nth(&d, 0), crate::nth(&d, 1));
        let mine: Vec<&Res> = res.iter().filter(|x| x.dept == id).collect();
        if mine.is_empty() {
            continue;
        }
        let met = mine.iter().filter(|x| x.r == "PASS").count();
        println!("{title}: {met}/{} met", mine.len());
        for x in mine {
            println!(
                "  {}",
                line(5, x.r, &x.stage, &x.req, &x.check, &Extra::Evidence(&x.ev))
            );
        }
    }
}

/// The `--json` report.
fn report(c: &Ctx, target: &str, res: &[Res], from: &str, blocks: bool) -> Value {
    let n = |r: &str| res.iter().filter(|x| x.r == r).count();
    let reqs = res
        .iter()
        .map(|x| {
            let mut v = Value::obj(vec![
                ("stage", text(&x.stage)),
                ("result", text(x.r)),
                ("requirement", text(&x.req)),
                ("check", text(&x.check)),
                ("dept", text(&x.dept)),
            ]);
            if !x.ev.is_empty() {
                v.put(
                    "evidence",
                    Value::Arr(x.ev.iter().map(|e| text(e)).collect()),
                );
            }
            v
        })
        .collect();
    Value::obj(vec![
        ("project", text(&c.a.name)),
        ("type", str_or_null(&c.typ)),
        ("stage", text(target)),
        ("met", count(n("PASS"))),
        ("total", count(res.len())),
        ("fail", count(n("FAIL"))),
        ("human", count(n("HUMAN"))),
        ("todo", count(n("TODO"))),
        ("enforced_from", str_or_null(from)),
        ("blocks", Value::Bool(blocks)),
        ("requirements", Value::Arr(reqs)),
    ])
}
