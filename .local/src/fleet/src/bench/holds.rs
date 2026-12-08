//! The cleanup holds' math reds.sh ran as jq (hold_reds, hold_streak): the merged cleanups, the
//! ones in a red's window, the ones since the last green, and the hold record a red writes over
//! them. reds.sh keeps the reads: the run ledger, the run logs, a merge's files and the liveness
//! probe's reach. A value jq could not have read the same way fails the call, as it failed the jq.

use super::reds::{each, ep, key, s, tagged};
use super::R;
use crate::json::{head, Value};

/// jq's `tostring`: a string as itself, anything else as its JSON text.
fn tostring(v: &Value) -> String {
    match v {
        Value::Str(t) => t.clone(),
        other => other.to_json(),
    }
}

/// jq's `split(" ")`: an empty string has no part.
fn words(t: &str) -> Vec<&str> {
    if t.is_empty() {
        Vec::new()
    } else {
        t.split(' ').collect()
    }
}

/// `^[^/# ]+/[^/# ]+#[0-9]+$`: an `owner/repo#N` PR.
fn pr_ref(t: &str) -> bool {
    let word = |w: &str| !w.is_empty() && !w.contains(['/', '#', ' ']);
    let Some((repo, n)) = t.split_once('#') else {
        return false;
    };
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    word(owner) && word(name) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
}

/// A number jq compares as one; anything else fails (a merge's `at` is always one).
fn at(m: &Value) -> R<f64> {
    key(m, "at")?
        .as_f64()
        .ok_or_else(|| format!("at {} is not a number", m.at("at").to_json()))
}

/// hold_reds' merges: one `{slug, repo, n, sha, at}` for each PR a merged cleanup item records,
/// its `pr:` and `merged:` lists in step (agent-land writes one PR per repo), `at` when the item
/// finished.
pub fn merges(items: &Value) -> R<Vec<Value>> {
    let mut out = Vec::new();
    for it in each(items)? {
        if !tagged(it, "cleanup")? {
            continue;
        }
        let merged = it.or("merged", &Value::Null);
        if *merged == Value::Null || *merged == s("") {
            continue;
        }
        let Some(fin) = ep(key(it, "finished")?)? else {
            continue;
        };
        let (prs, shas) = (tostring(key(it, "pr")?), tostring(merged));
        let (prs, shas) = (words(&prs), words(&shas));
        for i in 0..prs.len().max(shas.len()) {
            let (Some(pr), Some(sha)) = (prs.get(i), shas.get(i)) else {
                continue;
            };
            if !pr_ref(pr) {
                continue;
            }
            let (repo, n) = pr.split_once('#').unwrap_or((pr, ""));
            out.push(Value::Obj(vec![
                ("slug".into(), it.at("slug").clone()),
                ("repo".into(), s(repo)),
                ("n".into(), s(n)),
                ("sha".into(), s(sha)),
                ("at".into(), Value::Num(fin)),
            ]));
        }
    }
    Ok(out)
}

/// The merges a red at `red` counts against: landed at or before it, and at most `hold_s` before.
fn within(t: f64, red: f64, hold_s: f64) -> bool {
    t <= red && red - t <= hold_s
}

/// The merges a fleet-liveness trip `since` counts against.
pub fn near_trip(merges: &[Value], since: f64, hold_s: f64) -> R<Vec<Value>> {
    let mut out = Vec::new();
    for m in merges {
        if within(at(m)?, since, hold_s) {
            out.push(m.clone());
        }
    }
    Ok(out)
}

/// The merges of `repo` main's red streak counts against, each at its own push run's start when
/// the ledger has one for the red's workflow (the item finishes after the push), else when its
/// item finished.
pub fn near_streak(
    merges: &[Value],
    streak: &Value,
    runs: &Value,
    repo: &str,
    hold_s: f64,
) -> R<Vec<Value>> {
    let red_run = key(streak, "red")?;
    let red = ep(key(red_run, "createdAt")?)?;
    let mut out = Vec::new();
    for m in merges {
        if *key(m, "repo")? != s(repo) {
            continue;
        }
        let mut started = Vec::new();
        for r in each(runs)? {
            if key(r, "workflowPath")? == key(red_run, "workflowPath")?
                && key(r, "headSha")? == key(m, "sha")?
            {
                started.push(ep(key(r, "createdAt")?)?);
            }
        }
        let t = match started.first() {
            Some(Some(t)) => *t,
            _ => at(m)?,
        };
        // a red with no time is before every merge, as null sorts below every number
        if red.is_some_and(|red| within(t, red, hold_s)) {
            let mut m = m.clone();
            if let Value::Obj(kv) = &mut m {
                // jq's `.at = t`: the key keeps its place, or is added last
                match kv.iter_mut().rev().find(|(k, _)| k == "at") {
                    Some((_, v)) => *v = Value::Num(t),
                    None => kv.push(("at".into(), Value::Num(t))),
                }
            }
            out.push(m);
        }
    }
    Ok(out)
}

/// Of the merges near a red streak, the ones after its last green run.
pub fn since_green(near: &[Value], streak: &Value) -> R<Vec<Value>> {
    let green = ep(key(key(streak, "green")?, "createdAt")?)?;
    let mut out = Vec::new();
    for m in near {
        // `.at > null` holds for every number
        let keep = match green {
            Some(g) => at(m)? > g,
            None => true,
        };
        if keep {
            out.push(m.clone());
        }
    }
    Ok(out)
}

/// The hold of a fleet-liveness trip `since` on `watch`, over the merges it reaches.
pub fn trip_record(since: i64, watch: &str, hits: Vec<Value>) -> Value {
    Value::Obj(vec![
        ("name".into(), s(&format!("liveness-{since}"))),
        (
            "what".into(),
            s(&format!(
                "{watch} tripped, evidence: watch-companion-loop list --long {watch}"
            )),
        ),
        ("merges".into(), Value::Arr(hits)),
    ])
}

/// jq's `ascii_downcase | gsub("[^a-z0-9]+"; "-")`: a workflow title as a row name's word.
fn slug(t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    for c in t.chars().map(|c| c.to_ascii_lowercase()) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out
}

/// The hold of main's red streak over the merges it counts against; `failed` is the bats files the
/// red run named, one a line, "" when it named none.
pub fn streak_record(streak: &Value, failed: &str, hits: Vec<Value>) -> R<Value> {
    let sha = match key(key(streak, "red")?, "headSha")? {
        Value::Str(t) => head(t, 8).to_string(),
        Value::Null => "null".into(),
        other => return Err(format!("headSha {} is not text", other.to_json())),
    };
    let workflow = match key(streak, "workflow")? {
        Value::Str(t) => t.as_str(),
        other => return Err(format!("workflow {} is not text", other.to_json())),
    };
    let named = if failed.is_empty() {
        ", no bats file named".to_string()
    } else {
        format!(": {}", failed.split('\n').collect::<Vec<_>>().join(", "))
    };
    Ok(Value::Obj(vec![
        ("name".into(), s(&format!("ci-{sha}-{}", slug(workflow)))),
        ("what".into(), s(&format!("{workflow} red at {sha}{named}"))),
        ("merges".into(), Value::Arr(hits)),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    fn v(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    fn line(vs: &[Value]) -> String {
        vs.iter().map(Value::to_json).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn merges_pair_each_pr_with_its_merge_and_skip_what_is_no_merged_cleanup() {
        let items = v(r#"[
          {"slug":"a","tags":"cleanup","pr":"o/r#1 o/s#2","merged":"s1 s2","finished":"2026-12-08T10:00:00Z"},
          {"slug":"b","tags":"cleanup","pr":"o/r#3 bad 4","merged":"s3 s4 s5","finished":"2026-12-08T10:00:00Z"},
          {"slug":"c","tags":"cleanup","pr":"o/r#5 o/r#6","merged":"s5","finished":"2026-12-08T10:00:00Z"},
          {"slug":"d","tags":"red","pr":"o/r#7","merged":"s7","finished":"2026-12-08T10:00:00Z"},
          {"slug":"e","tags":"cleanup","pr":"o/r#8","merged":"","finished":"2026-12-08T10:00:00Z"},
          {"slug":"f","tags":"cleanup","pr":"o/r#9","merged":"s9","finished":""},
          {"slug":"g","tags":"cleanup","pr":10,"merged":"s10","finished":"2026-12-08T10:00:00Z"}
        ]"#);
        let t = 1_796_724_000;
        assert_eq!(
            line(&merges(&items).unwrap()),
            [
                format!(r#"{{"slug":"a","repo":"o/r","n":"1","sha":"s1","at":{t}}}"#),
                format!(r#"{{"slug":"a","repo":"o/s","n":"2","sha":"s2","at":{t}}}"#),
                format!(r#"{{"slug":"b","repo":"o/r","n":"3","sha":"s3","at":{t}}}"#),
                format!(r#"{{"slug":"c","repo":"o/r","n":"5","sha":"s5","at":{t}}}"#),
            ]
            .join("\n")
        );
        assert!(pr_ref("o/r#12") && !pr_ref("o/r#") && !pr_ref("o#1") && !pr_ref("o/r/x#1"));
        assert!(!pr_ref("o/r#1a") && !pr_ref("o r/x#1") && !pr_ref("/r#1"));
        assert!(merges(&v(r#"[{"tags":"cleanup","merged":"x","finished":5}]"#)).is_err());
        assert!(merges(&v("{}")).is_err());
    }

    #[test]
    fn a_trip_counts_the_merges_landed_in_the_hold_before_it() {
        let ms = [
            v(r#"{"slug":"in","at":100}"#),
            v(r#"{"slug":"edge","at":40}"#),
            v(r#"{"slug":"old","at":39}"#),
            v(r#"{"slug":"after","at":101}"#),
        ];
        let near = near_trip(&ms, 100.0, 60.0).unwrap();
        assert_eq!(
            line(&near),
            r#"{"slug":"in","at":100}"#.to_string() + "\n" + r#"{"slug":"edge","at":40}"#
        );
        assert_eq!(
            trip_record(100, "fleet-liveness", near).to_json(),
            r#"{"name":"liveness-100","what":"fleet-liveness tripped, evidence: watch-companion-loop list --long fleet-liveness","merges":[{"slug":"in","at":100},{"slug":"edge","at":40}]}"#
        );
        assert!(near_trip(&[v(r#"{"at":"x"}"#)], 1.0, 1.0).is_err());
    }

    #[test]
    fn a_streak_counts_its_repo_merges_at_their_own_push_run() {
        let streak = v(
            r#"{"workflow":"Tests / Unit","red":{"id":9,"headSha":"abcdef0123","workflowPath":"w.yml","createdAt":"2026-12-08T10:00:00Z"},"green":{"createdAt":"2026-12-08T09:00:00Z"}}"#,
        );
        let runs = v(r#"[
          {"workflowPath":"w.yml","headSha":"s1","createdAt":"2026-12-08T09:30:00Z"},
          {"workflowPath":"x.yml","headSha":"s2","createdAt":"2026-12-08T09:59:00Z"}
        ]"#);
        let ms = [
            v(r#"{"slug":"a","repo":"o/r","sha":"s1","at":1796727600}"#),
            v(r#"{"slug":"b","repo":"o/r","sha":"s2","at":1796720000}"#),
            v(r#"{"slug":"c","repo":"o/x","sha":"s1","at":1796727000}"#),
            v(r#"{"slug":"d","repo":"o/r","sha":"s3","at":1796727600}"#),
        ];
        let near = near_streak(&ms, &streak, &runs, "o/r", 3600.0).unwrap();
        assert_eq!(
            line(&near),
            r#"{"slug":"a","repo":"o/r","sha":"s1","at":1796722200}"#
        );
        let hits = since_green(&near, &streak).unwrap();
        assert_eq!(hits.len(), 1);
        let gone = v(r#"{"red":{"createdAt":null},"green":null}"#);
        assert!(near_streak(&ms, &gone, &runs, "o/r", 3600.0)
            .unwrap()
            .is_empty());
        assert_eq!(since_green(&ms, &gone).unwrap().len(), 4);
        let late = v(r#"{"green":{"createdAt":"2026-12-08T09:45:00Z"}}"#);
        assert!(since_green(&near, &late).unwrap().is_empty());
        assert_eq!(
            streak_record(
                &streak,
                "tests/unit/a.bats\ntests/unit/b.bats",
                hits.clone()
            )
            .unwrap()
            .to_json(),
            r#"{"name":"ci-abcdef01-tests-unit","what":"Tests / Unit red at abcdef01: tests/unit/a.bats, tests/unit/b.bats","merges":[{"slug":"a","repo":"o/r","sha":"s1","at":1796722200}]}"#
        );
        let bare = v(r#"{"workflow":"Lint","red":{}}"#);
        assert_eq!(
            streak_record(&bare, "", vec![]).unwrap().to_json(),
            r#"{"name":"ci-null-lint","what":"Lint red at null, no bats file named","merges":[]}"#
        );
        assert!(streak_record(&v(r#"{"workflow":5,"red":{}}"#), "", vec![]).is_err());
    }

    #[test]
    fn slug_keeps_ascii_letters_and_digits_and_joins_the_rest_into_one_dash() {
        assert_eq!(slug("Tests / Unit"), "tests-unit");
        assert_eq!(slug("--CI  ci--"), "-ci-ci-");
        assert_eq!(slug("caf\u{e9} 2"), "caf-2");
        assert_eq!(slug(""), "");
    }
}
