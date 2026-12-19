//! The text views of findings.sh's depth-2 and depth-3 verbs (plan P148): cmd_health's table and
//! verdict over health_rows, and cmd_loop's summary and its briefing line over loop_episodes. The
//! bash keeps the reads and the verbs' words.

use super::kpi::median;
use super::reds::key;
use crate::json::{self, Value};
use std::collections::HashMap;

type R<T> = Result<T, String>;

/// The records awk reads from text: none from none, else one per line, a last newline ending the
/// last record rather than starting one.
fn records(text: &str) -> Vec<&str> {
    match text {
        "" => Vec::new(),
        t => t.strip_suffix('\n').unwrap_or(t).split('\n').collect(),
    }
}

/// A tab-separated field, "" past the last.
fn field<'a>(r: &[&'a str], i: usize) -> &'a str {
    r.get(i).copied().unwrap_or("")
}

/// cmd_health's table, one `part state detail` line per row (a `!` row a stale flows name), then
/// its verdict line; true when a row is a TRIP or an ERROR, which the verb exits 1 on.
pub fn health_text(rows: &str) -> (String, bool) {
    let recs: Vec<Vec<&str>> = records(rows)
        .iter()
        .map(|r| r.split('\t').collect())
        .collect();
    let w = recs
        .iter()
        .filter(|r| field(r, 0) != "!")
        .map(|r| field(r, 0).chars().count())
        .max()
        .unwrap_or(0);
    let mut out = String::new();
    for r in &recs {
        out += &match field(r, 0) {
            "!" => format!(
                "{:<w$}  {:<9}  {} names {}\n",
                "?",
                "STALE",
                field(r, 1),
                field(r, 2)
            ),
            a => format!("{a:<w$}  {:<9}  {}\n", field(r, 1), field(r, 2)),
        };
    }
    out += &health_verdict(&recs);
    let down = rows
        .split('\n')
        .any(|l| l.contains("\tTRIP\t") || l.contains("\tERROR\t"));
    (out, down)
}

/// cmd_health's verdict line: RED on a TRIP or an ERROR, GAPS on anything unwatched, quarantined,
/// pending or stale, else GREEN, with each count and the parts down or quarantined.
fn health_verdict(recs: &[Vec<&str>]) -> String {
    let (mut n, mut stale, mut c) = (0, 0, HashMap::<&str, i64>::new());
    let (mut bad, mut q) = (Vec::new(), Vec::new());
    for r in recs {
        if field(r, 0) == "!" {
            stale += 1;
            continue;
        }
        n += 1;
        *c.entry(field(r, 1)).or_default() += 1;
        match field(r, 1) {
            "TRIP" | "ERROR" => bad.push(field(r, 0)),
            "TRIP/Q" => q.push(field(r, 0)),
            _ => {}
        }
    }
    let k = |s: &str| c.get(s).copied().unwrap_or(0);
    let v = if k("TRIP") + k("ERROR") > 0 {
        "RED"
    } else if k("UNCOVERED") + k("TRIP/Q") + k("PENDING") + stale > 0 {
        "GAPS"
    } else {
        "GREEN"
    };
    let mut out = format!(
        "fleet health {v}: {n} parts, {} OK, {} TRIP, {} ERROR, {} UNCOVERED",
        k("OK"),
        k("TRIP"),
        k("ERROR"),
        k("UNCOVERED")
    );
    for s in ["TRIP/Q", "PENDING"] {
        if k(s) > 0 {
            out += &format!(", {} {s}", k(s));
        }
    }
    if !bad.is_empty() {
        out += &format!(" (down: {})", bad.join(", "));
    }
    if !q.is_empty() {
        out += &format!(" (quarantined: {})", q.join(", "));
    }
    if stale > 0 {
        out += &format!(", {stale} stale flows names");
    }
    out + "\n"
}

/// The episodes in jq's order of their `episode`.
fn by_episode(rows: &[Value]) -> R<Vec<&Value>> {
    for r in rows {
        key(r, "episode")?;
    }
    Ok(json::sort_by(rows.iter().collect(), |r| {
        r.at("episode").clone()
    }))
}

/// cmd_loop --firing: the briefing's sentence for each dark episode still firing at `t`.
pub fn loop_firing(t: i64, rows: &[Value]) -> R<String> {
    let mut out = String::new();
    for r in by_episode(rows)? {
        if !(key(r, "dark")?.truthy() && key(r, "open")?.truthy()) {
            continue;
        }
        let at = key(r, "human_at")?.as_f64().ok_or_else(|| {
            format!(
                "{t} and {} cannot be subtracted",
                r.at("human_at").to_json()
            )
        })?;
        out += &format!(
            "Finding {} has been yours for {}m and still fires, with nothing done but a page. Run fleet-bench loop.\n",
            r.at("fact").text(),
            json::num(((t as f64 - at) / 60.0).floor())
        );
    }
    Ok(out)
}

/// One episode's row: whether it went dark or how soon it was answered, whether it still fires,
/// its fact and what answered it.
fn loop_row(r: &Value) -> R<String> {
    let first = key(r, "first_response_min")?;
    let mark = if key(r, "dark")?.truthy() {
        "DARK".to_string()
    } else if *first != Value::Null {
        format!("{}m", first.text())
    } else {
        "-".into()
    };
    let state = if key(r, "open")?.truthy() {
        "firing"
    } else {
        "cleared"
    };
    let resp = match key(r, "responses")? {
        v if v.len() == 0.0 => "no response".to_string(),
        v => super::vals::each(v)?
            .into_iter()
            .map(json::join_cell)
            .collect::<Vec<_>>()
            .join(","),
    };
    let cell = |s: &str| json::tsv_escape(s);
    Ok(format!(
        "{:<6} {:<8} {:<40} {}\n",
        cell(&mark),
        state,
        json::tsv_cell(r.at("fact"))?,
        cell(&resp)
    ))
}

/// cmd_loop's summary of the window's episodes, then one row each.
pub fn loop_text(rows: &[Value]) -> R<String> {
    let mut dark = 0;
    let mut firing = 0;
    let mut firsts = Vec::new();
    for r in rows {
        let d = key(r, "dark")?.truthy();
        dark += usize::from(d);
        firing += usize::from(d && key(r, "open")?.truthy());
        let first = key(r, "first_response_min")?;
        if first.as_f64().is_some() {
            firsts.push(first);
        }
    }
    let med = match median(firsts) {
        Value::Null => "no act recorded".to_string(),
        m => format!("first response after {}m median", m.text()),
    };
    let mut out = format!(
        "loop, 7d: {} episodes, {dark} dark ({firing} still firing), {med}\n",
        rows.len()
    );
    for r in by_episode(rows)? {
        out += &loop_row(r)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_text_pads_the_table_and_names_the_verdict() {
        let (out, down) =
            health_text("queue\tOK\tfresh\n!\tflowx\tgone\nlanding\tTRIP\tred 2h\nci\tTRIP/Q\tq\n");
        assert_eq!(
            out,
            "queue    OK         fresh\n?        STALE      flowx names gone\nlanding  TRIP       red 2h\nci       TRIP/Q     q\nfleet health RED: 3 parts, 1 OK, 1 TRIP, 0 ERROR, 0 UNCOVERED, 1 TRIP/Q (down: landing) (quarantined: ci), 1 stale flows names\n"
        );
        assert!(down);
        let (green, down) = health_text("a\tOK\tx\n");
        assert_eq!(
            green,
            "a  OK         x\nfleet health GREEN: 1 parts, 1 OK, 0 TRIP, 0 ERROR, 0 UNCOVERED\n"
        );
        assert!(!down);
        assert!(health_text("").0.starts_with("fleet health GREEN: 0 parts"));
    }

    #[test]
    fn loop_views_follow_the_jq() {
        let rows = json::values(
            r#"{"episode":"2","dark":true,"open":true,"fact":"f2","human_at":100,"first_response_min":null,"responses":[]}
{"episode":"1","dark":false,"open":false,"fact":"f1","human_at":0,"first_response_min":3,"responses":["fix","page"]}
{"episode":"3","dark":false,"open":true,"fact":"f3","first_response_min":8,"responses":null}"#,
        );
        assert_eq!(
            loop_firing(700, &rows).unwrap(),
            "Finding f2 has been yours for 10m and still fires, with nothing done but a page. Run fleet-bench loop.\n"
        );
        assert_eq!(
            loop_text(&rows).unwrap(),
            "loop, 7d: 3 episodes, 1 dark (1 still firing), first response after 5.5m median\n3m     cleared  f1                                       fix,page\nDARK   firing   f2                                       no response\n8m     firing   f3                                       no response\n"
        );
    }
}
