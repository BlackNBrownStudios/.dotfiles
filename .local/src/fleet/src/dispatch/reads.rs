//! The read verbs of fleet-dispatch that print a fact (P222 of the port plan): the latest verdict of
//! each row (`verdicts`, `report`), the tier of a queue item (`item-tier`) and the Stopped line
//! (`stopped`). This file holds the logic with no side reads, so each part is a pure function a test
//! drives; verbs.rs is the front that loads the conf and reads the files.
//!
//! The bash functions other bash still calls are one-line store wrappers over these ops
//! (cli.rs routes each call to this table):
//! held-short WHY                         the pass's reason without what the Stopped line says elsewhere (pass.sh held_short)
//! stopped-line --min M [json]            the Stopped line (rc 1) when a hold has stood M minutes or more, else nothing (status.sh stopped_line)
//! item-tier --cleanup LIST < item        the queue item's tier: its text, its `tier<N>` tag, a harness project, else 1 (core.sh item_tier)
//! policy-sig --policy FILE --doc FILE    the 12-hex sig of the judge policy and the capabilities doc's acts (row-facts.sh policy_sig)

use super::op::{item, Ops};
use crate::stopped_line::{held_short, stopped};
use fleet_base::call::{emit as emit_line, need};
use fleet_base::ere::collate;
use fleet_base::json::{self, Value};
use std::path::Path;

pub(super) const OPS: &Ops = &[
    ("held-short", &[], 1, |c| {
        emit_line(held_short(c.word(0, "a reason")?));
        Ok(0)
    }),
    ("stopped-line", &["--min"], 1, |c| {
        let min = need(c, "--min")?
            .parse()
            .map_err(|_| "stopped-line: --min is a whole number".to_string())?;
        let held = crate::proof::held(&crate::proof::Env::from_env(), "fleet-dispatch");
        let json = c.words.first().is_some_and(|w| w == "json");
        Ok(
            match stopped(held.as_deref(), fleet_base::clock::now(), min, json) {
                Some(line) => {
                    emit_line(line);
                    1
                }
                None => 0,
            },
        )
    }),
    ("item-tier", &["--cleanup"], 0, |c| {
        emit_line(item_tier(&item(c)?, need(c, "--cleanup")?).to_string());
        Ok(0)
    }),
    ("policy-sig", &["--policy", "--doc"], 0, |c| {
        emit_line(policy_sig(
            Path::new(need(c, "--policy")?),
            Path::new(need(c, "--doc")?),
        ));
        Ok(0)
    }),
];

/// verdicts.sh `cmd_verdicts`: each record as a compact JSON line with `plan: true` for a skip by one
/// of the space-separated `rules`.
pub fn verdict_lines(rows: &[String], rules: &str) -> Vec<String> {
    let rules: Vec<&str> = rules.split(' ').filter(|r| !r.is_empty()).collect();
    rows.iter()
        .filter_map(|l| json::parse(l))
        .map(|mut v| {
            let rule = match v.at("rule") {
                r if r.truthy() => r.clone(),
                _ => Value::Str(String::new()),
            };
            let plan = v.at("verdict").as_str() == Some("skip")
                && rule.as_str().is_some_and(|r| rules.contains(&r));
            v.put("plan", Value::Bool(plan));
            v.to_json()
        })
        .collect()
}

/// verdicts.sh `cmd_report`: two lines per record, sorted by the tab-joined fields as `sort` orders
/// them: the verdict, size, tier, project, owner, area and key, then the reason on its own line,
/// marked stale when the policy changed since a verdict that is not a failure was made.
pub fn report_lines(rows: &[String], sig: &str) -> Vec<String> {
    let cell = |v: &Value| json::tsv_cell(v).unwrap_or_default();
    let mut recs: Vec<Vec<String>> = rows
        .iter()
        .filter_map(|l| json::parse(l))
        .map(|v| {
            let stale =
                v.at("verdict").as_str() != Some("failed") && v.at("policy").as_str() != Some(sig);
            let reason = match v.at("reason") {
                r if r.truthy() => r.text(),
                _ => String::new(),
            };
            let reason = format!(
                "{reason}{}",
                if stale {
                    " (stale: policy changed)"
                } else {
                    ""
                }
            );
            vec![
                cell(v.at("verdict")),
                json::tsv_escape(&json::or_dash(v.at("size"))),
                json::tsv_escape(&json::or_dash(v.at("tier"))),
                cell(v.at("project")),
                cell(v.at("owner")),
                json::tsv_escape(&json::or_dash(v.at("area"))),
                cell(v.at("key")),
                json::tsv_escape(&reason),
            ]
        })
        .collect();
    recs.sort_by(|a, b| collate(&a.join("\t"), &b.join("\t")));
    let mut out = Vec::new();
    for f in recs {
        let key: String = f[6].chars().take(90).collect();
        out.push(format!(
            "{:<9} {:<2} t{:<2} {:<16} {:<6} {:<12} {}",
            f[0], f[1], f[2], f[3], f[4], f[5], key
        ));
        out.push(format!("           {}", f[7]));
    }
    out
}

/// core.sh `item_tier`: what the item's title or task says, else its `tier<N>` tag, else 3 for a
/// project on `cleanup` (the harness projects, space-separated), else 1.
pub fn item_tier(it: &Value, cleanup: &str) -> u8 {
    let part = |k: &str| match it.at(k) {
        v if v.truthy() => Some(v.text()),
        _ => None,
    };
    let text = [part("title"), part("task")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(t) = super::walk::tier(&text) {
        return t as u8;
    }
    let tags = format!(
        " {} ",
        if it.at("tags").truthy() {
            it.at("tags").text()
        } else {
            String::new()
        }
    );
    let tagged = tags.match_indices(" tier").find_map(|(i, _)| {
        let rest = &tags[i + 5..];
        let d = rest.chars().next().filter(|d| ('1'..='9').contains(d))?;
        rest[1..].starts_with(' ').then_some(d as u8 - b'0')
    });
    if let Some(t) = tagged {
        return t;
    }
    let project = it.at("project").text();
    if it.at("project").truthy() && cleanup.split(' ').any(|p| p == project) {
        3
    } else {
        1
    }
}

/// row-facts.sh `policy_sig`: the 12-hex sig of the judge policy's text and then each of the
/// capabilities doc's acts as a `<key>: <act>` line; an unreadable file adds nothing.
pub fn policy_sig(policy: &Path, doc: &Path) -> String {
    let mut data = std::fs::read(policy).unwrap_or_default();
    for (k, act) in agent_core::capabilities::acts(doc) {
        data.extend_from_slice(format!("{k}: {act}\n").as_bytes());
    }
    super::rowfacts::sig(&data)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn verdicts_mark_a_skip_by_a_plan_rule_and_nothing_else() {
        let r = rows(&[
            r#"{"verdict":"skip","rule":"unclear","key":"a"}"#,
            r#"{"verdict":"skip","rule":"fits-not","key":"b"}"#,
            r#"{"verdict":"dispatch","rule":"unclear","key":"c"}"#,
            r#"{"verdict":"skip","rule":null,"key":"d"}"#,
        ]);
        let out = verdict_lines(&r, "unclear bundle");
        assert!(out[0].ends_with(r#""plan":true}"#), "{}", out[0]);
        assert!(out[1].ends_with(r#""plan":false}"#));
        // NEGATIVE CONTROL: a dispatch verdict naming a plan rule is no plan skip
        assert!(out[2].ends_with(r#""plan":false}"#));
        assert!(out[3].ends_with(r#""plan":false}"#));
        // an empty rule list marks none
        assert!(verdict_lines(&r, "")[0].ends_with(r#""plan":false}"#));
    }

    #[test]
    fn a_report_is_two_lines_a_record_sorted_and_marks_a_stale_policy() {
        let r = rows(&[
            r#"{"verdict":"skip","size":"M","tier":2,"project":"p","owner":"agent","area":null,"key":"k2","reason":"too big","policy":"old"}"#,
            r#"{"verdict":"dispatch","size":null,"tier":null,"project":"p","owner":"agent","area":"x","key":"k1","reason":"fits","policy":"now"}"#,
            r#"{"verdict":"failed","project":"p","owner":"agent","key":"k3","reason":"it broke","policy":"old"}"#,
        ]);
        let out = report_lines(&r, "now");
        assert_eq!(out.len(), 6);
        assert_eq!(
            out[0],
            "dispatch  -  t-  p                agent  x            k1"
        );
        assert_eq!(out[1], "           fits");
        assert!(out[2].starts_with("failed "));
        // a failure keeps its reason as it is whatever the policy; any other stale verdict is marked
        assert_eq!(out[3], "           it broke");
        assert_eq!(out[5], "           too big (stale: policy changed)");
        assert!(out[4].starts_with("skip      M  t2  p"));
    }

    #[test]
    fn a_report_cuts_the_key_at_90_characters_and_escapes_a_tab() {
        let key = "k".repeat(120);
        let r = rows(&[&format!(
            r#"{{"verdict":"skip","project":"p","owner":"o","key":"{key}","reason":"a\tb","policy":"s"}}"#
        )]);
        let out = report_lines(&r, "s");
        assert!(out[0].ends_with(&"k".repeat(90)) && !out[0].ends_with(&"k".repeat(91)));
        assert_eq!(out[1], "           a\\tb");
    }

    #[test]
    fn a_tier_is_the_text_then_the_tag_then_the_harness_project_then_one() {
        let it = |s: &str| json::parse(s).unwrap();
        assert_eq!(item_tier(&it(r#"{"title":"ci: fix"}"#), ""), 3);
        assert_eq!(item_tier(&it(r#"{"title":"fix(infra): x"}"#), ""), 3);
        assert_eq!(item_tier(&it(r#"{"title":"x #tier/2"}"#), ""), 2);
        assert_eq!(
            item_tier(&it(r#"{"title":"x","task":"y #tier/3 z"}"#), ""),
            3
        );
        assert_eq!(item_tier(&it(r#"{"title":"x","tags":"a tier2 b"}"#), ""), 2);
        assert_eq!(
            item_tier(
                &it(r#"{"title":"x","project":"agent-runtime"}"#),
                "agent-runtime dotfiles"
            ),
            3
        );
        // NEGATIVE CONTROLS: another project, a tier tag out of range, a tag with a suffix
        assert_eq!(
            item_tier(&it(r#"{"title":"x","project":"game"}"#), "agent-runtime"),
            1
        );
        assert_eq!(item_tier(&it(r#"{"title":"x #tier/9"}"#), ""), 1);
        assert_eq!(item_tier(&it(r#"{"title":"x","tags":"tier22"}"#), ""), 1);
        assert_eq!(item_tier(&it(r#"{"title":"fix: ci"}"#), ""), 1);
        assert_eq!(item_tier(&Value::Null, ""), 1);
        // the text's own tier outranks the project's
        assert_eq!(
            item_tier(
                &it(r#"{"title":"x #tier/1","project":"agent-runtime"}"#),
                "agent-runtime"
            ),
            1
        );
    }
}
