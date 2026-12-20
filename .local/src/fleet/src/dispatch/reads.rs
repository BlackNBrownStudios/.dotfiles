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
use crate::call::{emit as emit_line, need};
use crate::ere::{collate, Ere};
use crate::json::{self, Value};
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
            match stopped(held.as_deref(), crate::clock::now(), min, json) {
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

/// The dispatch skip rules whose skip reads as shaping, when neither the environment nor the conf
/// names any (the bash entry's `DISPATCH_PLAN_RULES` default; a test holds the two equal).
pub const PLAN_RULES_DEFAULT: &str =
    "unclear bundle too-big multi-area stage-limit question tier-above unknown duplicate";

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

/// pass.sh `held_short`: a pass's reason without the notes ahead of its gate (tier-3 and plan counts,
/// a judge that could not judge), the item that waits, the run-out forecast and the parentheses.
pub fn held_short(why: &str) -> String {
    let sed = |re: &str, with: &str, all: bool, t: String| Ere::new(re).substitute(&t, with, all);
    let t = sed(
        r"^(budget: could not judge the new rows[^;]*; )?((tagged [0-9]+ for a plan|could not judge the new rows[^;]*); )+",
        r"\1",
        false,
        why.to_string(),
    );
    let t = sed(
        r",? (queue item [^ ]+|every queue item) waits$",
        "",
        false,
        t,
    );
    let t = sed(
        r", (no item waits on run units or machine pace|[0-9]+ other items? waits? on run units or machine pace)$",
        "",
        false,
        t,
    );
    let t = sed(r", runs out [^,]* at this rate", "", false, t);
    sed(r" \([^)]*\)", "", true, t)
}

/// status.sh `held_clears`: what ends the hold, in the words of the gate that holds.
pub fn held_clears(why: &str) -> &'static str {
    let at = |p: &str| why.starts_with(p);
    if at("held") {
        "Clears with agent-hold release dispatch"
    } else if at("no account has room") {
        "Clears when an account is back under its pace"
    } else if at("account usage unreadable") {
        "Clears when claude-acct reads usage again"
    } else if at("cluster") {
        "Clears when fleet-shepherd infra reads the k3s cluster green"
    } else if at("fleet-assess says HOLD") || at("load ") || at("machine pace") {
        "Clears when the machine's load falls"
    } else if at("github budget") {
        "Clears when the GitHub API budget refills"
    } else if at("budget: could not judge") {
        "Clears when dispatch-judge's daily budget resets"
    } else {
        "fleet-dispatch run --dry-run names the gate"
    }
}

/// status.sh `stopped_line`: the Stopped line (or its JSON) for a standing hold (`held`, the
/// `<since> <why>` of held-state) that has stood `min` minutes or more at `now`; None for no hold or a
/// younger one. The line is one of at most 160 characters: the reason is cut at the last clause that
/// fits, and the JSON carries the whole of it.
pub fn stopped(held: Option<&str>, now: i64, min: i64, json: bool) -> Option<String> {
    let held = held?;
    let (since, why) = match held.split_once(char::is_whitespace) {
        Some((s, w)) => (s, w.trim()),
        None => (held, ""),
    };
    let since: i64 = since.parse().ok()?;
    let stood = now - since;
    if stood < min * 60 {
        return None;
    }
    let full = held_short(why);
    let clears = held_clears(&full);
    let head = format!(
        "Dispatch stopped {}: ",
        agent_core::fmt::dur_secs(stood as f64)
    );
    let max =
        (160 - head.chars().count() as i64 - clears.chars().count() as i64 - 3).max(0) as usize;
    let mut why = full.as_str();
    while why.chars().count() > max {
        match [", ", "; "].iter().filter_map(|s| why.rfind(s)).max() {
            Some(i) => why = &why[..i],
            None => break,
        }
    }
    let why: String = why.chars().take(max).collect();
    let line = format!("{head}{why}. {clears}.");
    Some(if json {
        Value::obj(vec![
            ("runner", Value::Str("fleet-dispatch".into())),
            ("since", Value::Num(since as f64)),
            ("line", Value::Str(line)),
            ("why", Value::Str(full)),
            ("clears", Value::Str(clears.into())),
        ])
        .to_json()
    } else {
        line
    })
}

/// row-tags.sh `tag_of`: the value of a row's first `#<ns>/<value>` tag (after whitespace, before
/// any `<!--` comment), whose last character is not a dot.
pub fn tag_of(text: &str, ns: &str) -> Option<String> {
    let body = format!(" {}", text.split("<!--").next().unwrap_or(""));
    let needle = format!("#{ns}/");
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    for (i, _) in body.match_indices(&needle) {
        if !body[..i].ends_with(char::is_whitespace) {
            continue;
        }
        let rest = &body[i + needle.len()..];
        let run = rest
            .find(|c: char| !(word(c) || c == '.'))
            .unwrap_or(rest.len());
        let tag = rest[..run].trim_end_matches('.');
        if !tag.is_empty() {
            return Some(tag.to_string());
        }
    }
    None
}

/// row-facts.sh `row_tier_set`: 3 for a row typed or scoped `ci` or `infra` (`ci:`, `ci(area):`,
/// `fix(ci):`), else its `#tier/` tag when that is 1, 2 or 3; None for no tier.
pub fn row_tier(text: &str) -> Option<u8> {
    let body = match text.strip_prefix("- [") {
        Some(r) if r.chars().nth(1) == Some(']') && r.chars().nth(2) == Some(' ') => {
            &r[r.chars().next()?.len_utf8() + 2..]
        }
        _ => text,
    };
    let b = body.to_lowercase();
    if ["ci:", "ci(", "infra:", "infra("]
        .iter()
        .any(|p| b.starts_with(p))
        || b.contains("(ci):")
        || b.contains("(infra):")
    {
        return Some(3);
    }
    match tag_of(text, "tier")?.as_str() {
        "1" => Some(1),
        "2" => Some(2),
        "3" => Some(3),
        _ => None,
    }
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
    if let Some(t) = row_tier(&text) {
        return t;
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
    fn held_short_drops_what_the_stopped_line_says_elsewhere() {
        assert_eq!(
            held_short(
                "tagged 3 for a plan; could not judge the new rows (x); no account has room"
            ),
            "no account has room"
        );
        assert_eq!(
            held_short("budget: could not judge the new rows (2); tagged 1 for a plan; rest"),
            "budget: could not judge the new rows; rest"
        );
        assert_eq!(
            held_short("load 9 (limit 8), queue item a-b waits"),
            "load 9"
        );
        assert_eq!(
            held_short("held, 2 other items wait on run units or machine pace"),
            "held"
        );
        assert_eq!(held_short("a, runs out in 3h at this rate, b"), "a, b");
        // NEGATIVE CONTROL: a reason with none of them is as it was
        assert_eq!(held_short("no account has room"), "no account has room");
    }

    #[test]
    fn held_clears_names_the_gate_that_holds() {
        assert_eq!(
            held_clears("held (agent-hold dispatch)"),
            "Clears with agent-hold release dispatch"
        );
        assert_eq!(
            held_clears("load 9"),
            "Clears when the machine's load falls"
        );
        assert_eq!(
            held_clears("budget: could not judge x"),
            "Clears when dispatch-judge's daily budget resets"
        );
        assert_eq!(
            held_clears("other"),
            "fleet-dispatch run --dry-run names the gate"
        );
    }

    #[test]
    fn the_stopped_line_needs_a_hold_that_has_stood_long_enough() {
        let held = "1000 no account has room; main is the closest, 5 points over its weekly pace";
        assert_eq!(stopped(None, 9999, 0, false), None);
        // NEGATIVE CONTROL: a hold under the threshold prints nothing
        assert_eq!(stopped(Some(held), 1000 + 59 * 60, 60, false), None);
        assert_eq!(
            stopped(Some(held), 1000 + 3 * 3600, 60, false).unwrap(),
            "Dispatch stopped 3h00m: no account has room; main is the closest, 5 points over its weekly pace. Clears when an account is back under its pace."
        );
        assert_eq!(stopped(Some("x why"), 9999, 0, false), None);
    }

    #[test]
    fn a_long_reason_is_cut_at_the_last_clause_that_fits_and_the_json_keeps_it_whole() {
        let why = format!(
            "no account has room; {}, {}",
            "a".repeat(60),
            "b".repeat(90)
        );
        let held = format!("0 {why}");
        let line = stopped(Some(&held), 3600, 0, false).unwrap();
        assert!(line.chars().count() <= 160, "{line}");
        assert!(line.contains("no account has room; aaaa"), "{line}");
        assert!(!line.contains("bbb"), "{line}");
        let j = json::parse(&stopped(Some(&held), 3600, 0, true).unwrap()).unwrap();
        assert_eq!(j.at("why").as_str(), Some(why.as_str()));
        assert_eq!(j.at("runner").as_str(), Some("fleet-dispatch"));
        assert_eq!(j.at("since").as_f64(), Some(0.0));
        assert_eq!(j.at("line").as_str(), Some(line.as_str()));
        // a single clause too long for the line is cut mid-word
        let one = format!("0 {}", "z".repeat(200));
        assert!(stopped(Some(&one), 3600, 0, false).unwrap().chars().count() <= 160);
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

    #[test]
    fn a_row_checkbox_is_no_part_of_its_type() {
        assert_eq!(row_tier("- [ ] ci: x"), Some(3));
        assert_eq!(row_tier("- [x] Infra(a): x"), Some(3));
        assert_eq!(row_tier("- [ ] feat: x #tier/2 <!-- id:ar-1 -->"), Some(2));
        assert_eq!(row_tier("feat: x <!-- #tier/2 -->"), None);
        assert_eq!(tag_of("a#tier/2", "tier"), None);
        assert_eq!(tag_of("a #size/m. b", "size").as_deref(), Some("m"));
    }

    #[test]
    fn the_plan_rules_default_is_the_bash_entrys() {
        let entry = include_str!("../../../fleet-dispatch/fleet-dispatch");
        let line = entry
            .lines()
            .find(|l| l.starts_with(": \"${DISPATCH_PLAN_RULES:="))
            .expect("the entry sets a default");
        assert!(
            line.contains(&format!(":={PLAN_RULES_DEFAULT}}}")),
            "{line}"
        );
    }
}
