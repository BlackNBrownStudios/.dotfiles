//! `fleet-bench epics`' text view (native/epics_run.rs): epics_json's object, with the idle
//! fields epic_idle.rs adds, as the lines the verb prints. A header of counts, then per project its
//! flow, each epic's step, progress and ETA or score, and on an epic epic_idle_h counts how long it
//! has sat still and what holds it.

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

/// An open epic's ETA, or why it has none.
fn when(e: &Value) -> String {
    let eta = e.at("eta");
    if matches!(eta, Value::Null) {
        return format!("no ETA: {}", e.or("no_eta", &Value::Str("-".into())).text());
    }
    let factor = match eta.at("factor") {
        Value::Null => String::new(),
        f => format!(" x{}", f.text()),
    };
    let p50 = eta.or("cal_p50", eta.at("p50"));
    format!(
        "ETA {} (slow {}) {}{factor}",
        hm(p50),
        hm(eta.at("slow")),
        eta.at("basis").text()
    )
}

/// One epic's line.
fn epic_line(e: &Value) -> String {
    let (state, step) = (e.at("state").as_str(), e.at("step").as_str());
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
    let score = e.at("score");
    if state == Some("open") && step != Some("landed") {
        let track = match e.at("track") {
            Value::Null => String::new(),
            t => format!(", {}", t.text()),
        };
        l += &format!("  {}{track}", when(e));
    } else if !matches!(score, Value::Null) {
        let ratio = score.or("ratio", &Value::Str("-".into())).text();
        l += &format!(
            "  landed {}, ratio {ratio}, {}",
            hm(score.at("landed_epoch")),
            score.at("verdict").text()
        );
    }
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
    let mut head = format!(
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
    let a = p.at("accuracy");
    if a.at("scored").as_f64().is_some_and(|n| n > 0.0) {
        head += &format!(
            "  ETAs scored {}, median ratio {}, {} on time",
            a.at("scored").text(),
            a.at("median_ratio").text(),
            a.at("on_time").text()
        );
    }
    out.extend([String::new(), head]);
    let key = |e: &&Value| {
        let p50 = e.at("eta").or("p50", &Value::Num(0.0)).f();
        Value::Arr(vec![
            Value::Bool(e.at("state").as_str() != Some("open")),
            Value::Bool(e.at("step").as_str() == Some("landed")),
            Value::Num(-p50),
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
        "epics {}: {} open, {} landed, {} verified, {} scored",
        hm(ej.at("made_epoch")),
        n(&|e| e.at("state").as_str() == Some("open") && !step(e, "landed")),
        n(&|e| step(e, "landed")),
        n(&|e| step(e, "verified")),
        n(&|e| !matches!(e.at("score"), Value::Null)),
    )];
    for p in ps.iter().filter(|p| {
        !p.at("epics").items().is_empty() || !p.at("unlinked").at("plans").items().is_empty()
    }) {
        project_lines(p, &mut out);
    }
    out.iter().map(|l| format!("{l}\n")).collect()
}
