//! `fleet-bench epics`' text view (native/epics_run.rs): epics_json's object, with the idle
//! fields epic_idle.rs adds, as the lines the verb prints. A header of counts, then per project its
//! flow, each epic's step and progress, and on an epic epic_idle_h counts how long it has sat
//! still and what holds it.

use super::flow::hm;
use fleet_base::json::{self, Value};

/// `s` cut to `n` codepoints, its last three `...` when it was longer.
fn cut(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}...", json::head(s, n - 3))
    } else {
        s.into()
    }
}

/// One epic's line.
fn epic_line(e: &Value) -> String {
    let title = e
        .at("title")
        .as_str()
        .map_or_else(|| e.at("title").text(), |t| cut(t, 48));
    let total = json::num(e.at("open").f() + e.at("done").f());
    let mut l = format!(
        "  {}  {title}  [{}]  {}/{total}",
        e.at("id").text(),
        e.at("step").text(),
        e.at("done").text()
    );
    if e.at("idle_counts").truthy() {
        let by: Vec<String> = e.at("blocked_by").items().iter().map(Value::text).collect();
        l += &format!(
            ", idle {}h, blocked by {}",
            e.or("idle_h", &Value::Str("-".into())).text(),
            by.join(" -> ")
        );
    }
    l
}

/// One project's lines: a blank, its flow, its epics, its loose rows and plans.
fn project_lines(p: &Value, out: &mut Vec<String>) {
    let f = p.at("flow");
    let head = format!(
        "{}  ideas {} | briefs {} | plans {} | epics {} | rows {} | landed {} | verified {}",
        p.at("project").text(),
        f.at("ideas").text(),
        f.at("briefs").text(),
        f.at("plans").text(),
        f.at("epics").text(),
        f.at("rows").text(),
        f.at("landed").text(),
        f.at("verified").text()
    );
    out.extend([String::new(), head]);
    let key = |e: &&Value| {
        Value::Arr(vec![
            Value::Bool(e.at("state").as_str() != Some("open")),
            Value::Bool(e.at("step").as_str() == Some("landed")),
            Value::Num(-e.at("open").f()),
        ])
    };
    out.extend(
        json::sort_by(p.at("epics").items().iter().collect(), key)
            .into_iter()
            .map(epic_line),
    );
    let (rows, plans) = (
        p.at("unlinked").at("rows").items(),
        p.at("unlinked").at("plans").items(),
    );
    if !rows.is_empty() {
        out.push(format!("  {} open rows with no epic", rows.len()));
    }
    if !plans.is_empty() {
        let names: Vec<String> = plans
            .iter()
            .map(|v| v.text().rsplit('/').next().unwrap_or("").to_string())
            .collect();
        out.push(format!("  plans with no epic: {}", names.join(", ")));
    }
}

/// The view's lines, each ending in a newline.
pub fn text(ej: &Value) -> String {
    let ps = ej.at("projects").items();
    let all: Vec<&Value> = ps.iter().flat_map(|p| p.at("epics").items()).collect();
    let n = |f: &dyn Fn(&Value) -> bool| all.iter().filter(|e| f(e)).count();
    let step = |e: &Value, s: &str| e.at("step").as_str() == Some(s);
    let mut out = vec![format!(
        "epics {}: {} open, {} landed, {} verified",
        hm(ej.at("made_epoch")),
        n(&|e| e.at("state").as_str() == Some("open") && !step(e, "landed")),
        n(&|e| step(e, "landed")),
        n(&|e| step(e, "verified")),
    )];
    for p in ps.iter().filter(|p| {
        !p.at("epics").items().is_empty() || !p.at("unlinked").at("plans").items().is_empty()
    }) {
        project_lines(p, &mut out);
    }
    out.iter().map(|l| format!("{l}\n")).collect()
}
