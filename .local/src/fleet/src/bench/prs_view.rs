//! The open PRs' readers and views around prs.rs's classing (plan P148): prs_forgejo's shape for a
//! Forgejo repo's PRs, and cmd_prs' `--check` lines and its summary, with the one line per PR and
//! per branch they share (the entry's PRS_LINE). The bash keeps the reads.

use super::reds::key;
use super::vals::each;
use agent_core::fmt::plural;
use fleet_base::json::{self, Value};

type R<T> = Result<T, String>;

/// prs_forgejo: the PRs of `repo` (`<host>/<owner>/<name>`) its owner opened, in prs_search's shape.
pub fn forgejo_rows(repo: &str, prs: &Value) -> R<Vec<Value>> {
    let owner = repo
        .split('/')
        .nth(1)
        .map_or(Value::Null, |o| Value::Str(o.into()));
    let mut out = Vec::new();
    for p in each(prs)? {
        if *key(p, "author")? != owner {
            continue;
        }
        let ci = match key(p, "ci")? {
            v if v.truthy() => v.clone(),
            _ => Value::Str("NONE".into()),
        };
        let checks = match ci.as_str() {
            Some("PENDING") => "PENDING",
            Some("FAIL") => "FAILURE",
            Some("PASS") => "SUCCESS",
            Some(_) => "NONE",
            None => return Err(format!("cannot index object with {}", ci.to_json())),
        };
        let f = |k: &str| key(p, k).cloned();
        out.push(Value::obj(vec![
            ("ref", Value::Str(format!("{repo}#{}", f("number")?.text()))),
            ("branch", f("branch")?),
            ("head", f("head_sha")?),
            ("title", f("title")?),
            ("items", f("items")?),
            ("draft", f("draft")?),
            ("created", f("created_at")?),
            ("updated", f("updated_at")?),
            ("commit", f("updated_at")?),
            ("mergeable", Value::Str("UNKNOWN".into())),
            ("url", f("url")?),
            ("checks", Value::Str(checks.into())),
        ]));
    }
    Ok(out)
}

/// PRS_LINE's `why`: what holds the PR in its class.
fn why(p: &Value) -> String {
    let checks = p.at("checks").as_str().unwrap_or("");
    let conflict = p.at("mergeable").as_str() == Some("CONFLICTING");
    let owner = p.at("owner");
    let mut w: Vec<String> = Vec::new();
    if p.at("class").as_str() == Some("queued") {
        w.push(format!("in the merge queue {}h", p.at("queued_h").text()));
    }
    match checks {
        "FAILURE" | "ERROR" => w.push("checks red".into()),
        "LANE" => w.push(format!(
            "waiting on the Landing lane (#{})",
            p.at("lane_holder").text()
        )),
        "PENDING" | "EXPECTED" => w.push("checks pending".into()),
        _ => {}
    }
    if conflict {
        w.push("conflicts".into());
    }
    if checks == "SUCCESS"
        && !conflict
        && owner.at("state").as_str() == Some("running")
        && *owner.at("human_merges") != Value::Bool(true)
    {
        w.push("green, not landed".into());
    }
    w.join(", ")
}

/// PRS_LINE's `line`: the PR, its idle hours, its item and why it is in its class.
fn line(p: &Value) -> String {
    let owner = p.at("owner");
    let item = match (owner.truthy(), owner.at("returned")) {
        (true, Value::Str(row)) => {
            format!(", item {} (returned to row {row})", owner.at("slug").text())
        }
        (true, _) => format!(
            ", item {} ({})",
            owner.at("slug").text(),
            owner.at("state").text()
        ),
        (false, _) => ", no item".into(),
    };
    let why = match why(p) {
        w if w.is_empty() => w,
        w => format!(", {w}"),
    };
    let title = match p.at("title") {
        Value::Str(t) => json::head(t, 70).to_string(),
        v => v.text(),
    };
    format!(
        "{} idle {}h{item}{why}: {title}",
        p.at("ref").text(),
        p.at("idle_h").text()
    )
}

/// PRS_LINE's `branch_line`: an unowned branch and its idle hours.
fn branch_line(b: &Value) -> String {
    format!(
        "{} {} ({}) idle {}h",
        b.at("repo").text(),
        b.at("branch").text(),
        b.at("kind").text(),
        b.at("idle_h").text()
    )
}

/// `sort_by(-.idle_h)`: the longest idle first, ties in their order.
fn idlest(v: Vec<&Value>) -> Vec<&Value> {
    json::sort_by(v, |p| Value::Num(-p.at("idle_h").f()))
}

/// The PRs of one class, the idlest first.
fn of_class<'a>(j: &'a Value, c: &str) -> R<Vec<&'a Value>> {
    let ps = each(key(j, "prs")?)?;
    Ok(idlest(
        ps.into_iter()
            .filter(|p| p.at("class").as_str() == Some(c))
            .collect(),
    ))
}

/// cmd_prs --check <class>: a count line and one RED line each, none when the class is empty; for
/// `blocked`, the PRs GitHub has not computed a conflict for yet.
pub fn check_text(j: &Value, c: &str) -> R<String> {
    let mut out = String::new();
    if c == "branches" {
        let bs = idlest(each(key(j, "branches")?)?);
        if !bs.is_empty() {
            out += &format!(
                "{}\n",
                plural(bs.len(), "unowned branch", "unowned branches")
            );
            bs.iter()
                .for_each(|b| out += &format!("RED {}\n", branch_line(b)));
        }
    } else {
        let ps = of_class(j, c)?;
        if !ps.is_empty() {
            out += &format!(
                "{}\n",
                plural(ps.len(), &format!("{c} PR"), &format!("{c} PRs"))
            );
            ps.iter().for_each(|p| out += &format!("RED {}\n", line(p)));
        }
    }
    let unread = key(j, "unread")?;
    if unread.len() > 0.0 && c == "blocked" {
        let names: Vec<String> = each(unread)?.into_iter().map(json::join_cell).collect();
        out += &format!("GitHub has not computed whether {} conflict with the base yet (each was read on its own, which starts the compute: the next probe reads it)\n", names.join(", "));
    }
    Ok(out)
}

/// cmd_prs' summary: the bounds, each class's PRs, and the first 20 unowned branches.
pub fn summary_text(j: &Value) -> R<String> {
    let b = key(j, "bounds")?;
    let mut out = format!(
        "open PRs: {}, stranded after {}h with no live item, blocked after {}h idle, queued after {}h in the merge queue, aged past {}d or a draft, off when its project is off (#dispatch/off) or a client project hidden here, mirror when it is a GitHub mirror PR of a Forgejo repo; idle counts from the last commit\n",
        json::num(key(j, "prs")?.len()),
        b.at("idle_h").text(),
        b.at("blocked_h").text(),
        b.at("queued_h").text(),
        b.at("window_d").text()
    );
    for c in ["stranded", "blocked", "queued", "aged", "off", "mirror"] {
        let ps = of_class(j, c)?;
        out += &format!("\n{c}: {}\n", ps.len());
        ps.iter().for_each(|p| out += &format!("  {}\n", line(p)));
    }
    let bs = idlest(each(key(j, "branches")?)?);
    out += &format!(
        "\nunowned branches (land, open a PR or delete): {}\n",
        bs.len()
    );
    bs.iter()
        .take(20)
        .for_each(|b| out += &format!("  {}\n", branch_line(b)));
    if bs.len() > 20 {
        out += &format!(
            "  and {} more: fleet-bench prs --check branches\n",
            bs.len() - 20
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Value {
        json::parse(
            r#"{"bounds":{"idle_h":24,"blocked_h":12,"window_d":14,"queued_h":4},
"prs":[{"ref":"o/r#1","idle_h":2,"class":"blocked","checks":"FAILURE","mergeable":"CONFLICTING","title":"one"},
{"ref":"o/r#2","idle_h":30,"class":"stranded","checks":"SUCCESS","mergeable":"MERGEABLE","owner":{"slug":"ar-1","state":"running"},"title":"two"},
{"ref":"o/r#3","idle_h":5,"class":"blocked","checks":"PENDING","title":null},
{"ref":"o/r#4","idle_h":7,"class":"queued","queued_h":6,"checks":"PENDING","merge_queue":true,"title":"four"}],
"branches":[{"repo":"o/r","branch":"b1","kind":"agent","idle_h":3},{"repo":"o/r","branch":"b2","kind":"agent","idle_h":9}],
"unread":["o/r#3"]}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_returned_owner_names_the_row_it_waits_on() {
        let p = json::parse(
            r#"{"ref":"o/r#5","idle_h":30,"class":"aged","checks":"SUCCESS","mergeable":"MERGEABLE","owner":{"slug":"ar-5","state":"done","returned":"agent-runtime:ar-5"},"title":"five"}"#,
        )
        .unwrap();
        assert_eq!(
            line(&p),
            "o/r#5 idle 30h, item ar-5 (returned to row agent-runtime:ar-5): five"
        );
    }

    #[test]
    fn check_text_counts_the_class_and_lists_each_red() {
        assert_eq!(
            check_text(&doc(), "blocked").unwrap(),
            "2 blocked PRs\nRED o/r#3 idle 5h, no item, checks pending: null\nRED o/r#1 idle 2h, no item, checks red, conflicts: one\nGitHub has not computed whether o/r#3 conflict with the base yet (each was read on its own, which starts the compute: the next probe reads it)\n"
        );
        assert_eq!(
            check_text(&doc(), "stranded").unwrap(),
            "1 stranded PR\nRED o/r#2 idle 30h, item ar-1 (running), green, not landed: two\n"
        );
        assert_eq!(
            check_text(&doc(), "branches").unwrap(),
            "2 unowned branches\nRED o/r b2 (agent) idle 9h\nRED o/r b1 (agent) idle 3h\n"
        );
        assert_eq!(
            check_text(&doc(), "queued").unwrap(),
            "1 queued PR\nRED o/r#4 idle 7h, no item, in the merge queue 6h, checks pending: four\n"
        );
        assert_eq!(check_text(&doc(), "aged").unwrap(), "");
    }

    #[test]
    fn why_names_the_landing_lane_holder() {
        let p = json::parse(r#"{"checks":"LANE","lane_holder":4012}"#).unwrap();
        assert_eq!(why(&p), "waiting on the Landing lane (#4012)");
    }

    #[test]
    fn summary_text_lists_every_class() {
        let out = summary_text(&doc()).unwrap();
        assert!(out.starts_with("open PRs: 4, stranded after 24h with no live item, blocked after 12h idle, queued after 4h in the merge queue, aged past 14d"));
        assert!(out.contains("\n\nqueued: 1\n  o/r#4 idle 7h, no item, in the merge queue 6h"));
        assert!(out.contains("\n\nstranded: 1\n  o/r#2 idle 30h"));
        assert!(out.contains("\n\nmirror: 0\n\nunowned branches (land, open a PR or delete): 2\n  o/r b2 (agent) idle 9h\n  o/r b1 (agent) idle 3h\n"));
    }

    #[test]
    fn forgejo_rows_keep_the_owners_prs_in_the_search_shape() {
        let prs = json::parse(r#"[{"author":"me","number":4,"branch":"b","head_sha":"s","title":"t","items":["i"],"draft":false,"created_at":"c","updated_at":"u","url":"x","ci":"FAIL"},{"author":"you","number":5}]"#).unwrap();
        let rows = forgejo_rows("forge.example/me/repo", &prs).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].to_json(),
            r#"{"ref":"forge.example/me/repo#4","branch":"b","head":"s","title":"t","items":["i"],"draft":false,"created":"c","updated":"u","commit":"u","mergeable":"UNKNOWN","url":"x","checks":"FAILURE"}"#
        );
    }
}
