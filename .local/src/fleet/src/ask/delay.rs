//! The judge's live answers: which cells (`<type>@<level>`) it answers, how long each waits, and
//! the answer it gives at post. The one reader of DELAY_RULES and of GRACE_RULES, the wait after
//! which an ask the judge sent to the human for a grace criterion takes the asker's recommendation.

use super::state;
use super::sys::{fm_set, Env};
use agent_core::asks::Ask;
use std::collections::HashMap;
use std::path::Path;

/// One live cell: the judge answers `rule` at `level` after `wait` minutes.
#[derive(Debug, PartialEq)]
pub struct Cell {
    pub rule: String,
    pub level: String,
    pub wait: i64,
}

/// The live cells: `delay` (DELAY_RULES, an ask type each) answers a take-recommend or answer
/// verdict, `grace` (GRACE_RULES, a human criterion each) a human one; `human` is the policy's
/// human criteria a grace answer reads an ask's `judge_met` by.
#[derive(Debug, Default)]
pub struct Live {
    pub delay: Vec<Cell>,
    pub grace: Vec<Cell>,
    pub human: Vec<String>,
    /// JUDGE_HARD_STOPS: a grace answers an ask of one of these types only by its `GRACE_TYPES` pair.
    pub stops: Vec<String>,
}

impl Live {
    /// The minutes `rule` waits at `level`, in either table (they never share a rule); None when
    /// the judge does not answer it there.
    pub fn wait(&self, rule: &str, level: &str) -> Option<i64> {
        find(&self.delay, rule, level)
            .or_else(|| find(&self.grace, rule, level))
            .map(|c| c.wait)
    }

    /// The minutes `ask` waits before its live answer goes out: a human call waits the longest grace
    /// of every criterion it held, so no one criterion's shorter row cuts another's wait.
    pub fn ask_wait(&self, ask: &Ask) -> Option<i64> {
        let level = ask.get("judge_level");
        if ask.get("judge") != "human" {
            return self.wait(ask.get("judge_rule"), level);
        }
        held(self, ask)
            .map(|c| find(&self.grace, c, level).map(|g| g.wait))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .max()
    }
}

/// The human criteria `ask` held: its `judge_rule`, then each of `judge_met` that is one.
fn held<'a>(live: &'a Live, ask: &'a Ask) -> impl Iterator<Item = &'a str> {
    let met = ask.get("judge_met").split_whitespace();
    std::iter::once(ask.get("judge_rule"))
        .chain(met.filter(|m| live.human.iter().any(|h| h == m)))
        .filter(|c| !c.is_empty())
}

fn find<'a>(cells: &'a [Cell], rule: &str, level: &str) -> Option<&'a Cell> {
    cells.iter().find(|c| c.rule == rule && c.level == level)
}

/// The table a row came from: its conf key, and why a row's rule is refused (None when the table
/// takes it).
struct Table<'a> {
    key: &'static str,
    refuse: &'a dyn Fn(&str) -> Option<String>,
}

/// The human criterion no grace answers: judge_derive flags an ask that meets it human-only.
const NEVER_GRACED: &[&str] = &["external"];

/// The hard-stop type (JUDGE_HARD_STOPS) a grace may still answer, paired with the human criterion
/// that is its nature: a taste ask is typed product_taste, a knowledge one human_fact. Any other
/// hard-stop type (ci_capacity_ops, credential_or_account, human_physical_action, other) stays the
/// human's, as no DELAY_RULES row can name it.
const GRACE_TYPES: &[(&str, &str)] = &[("knowledge", "human_fact"), ("taste", "product_taste")];

/// One row as `(rule, level, minutes)`, or what is wrong with it. The table's refusal is checked
/// first, on the text before the first `@` or `=`.
fn parse_row<'a>(row: &'a str, t: &Table) -> Result<(&'a str, &'a str, i64), String> {
    let key = t.key;
    let kind = row.split(['@', '=']).next().unwrap_or("");
    if let Some(why) = (t.refuse)(kind) {
        return Err(format!("{key} refuses {kind}: {why}"));
    }
    let bad = || format!("{key} refuses '{row}': a row is <type>@<level>=<minutes>");
    let (kind, rest) = row.split_once('@').ok_or_else(bad)?;
    let (level, minutes) = rest.split_once('=').ok_or_else(bad)?;
    let whole = |s: &str, ok: fn(char) -> bool| !s.is_empty() && s.chars().all(ok);
    if kind.is_empty()
        || kind.contains('=')
        || !whole(level, |c| c.is_ascii_lowercase())
        || !whole(minutes, |c| c.is_ascii_digit())
    {
        return Err(bad());
    }
    let wait: i64 = minutes.parse().map_err(|_| bad())?;
    Ok((kind, level, wait))
}

/// The live cells of `rules` (DELAY_RULES, comma or space separated), one per level band a row
/// covers, lowest first; `demoted` is the set of `<type>@<level>` taken out; `say` takes each
/// refusal. A type may carry one row per level band: `t@repo=0 t@fleet=240` answers self and repo
/// at post and waits 240 minutes at fleet, so a wider reach waits longer.
pub fn cells(
    rules: &str,
    levels: &[&str],
    hard_stops: &[&str],
    demoted: &[String],
    say: &mut dyn FnMut(String),
) -> Vec<Cell> {
    let refuse = |k: &str| {
        hard_stops
            .contains(&k)
            .then(|| "a hard stop is the human's".to_string())
    };
    let t = Table {
        key: "DELAY_RULES",
        refuse: &refuse,
    };
    rows(&t, rules, levels, demoted, say)
}

/// The grace cells of `rules` (GRACE_RULES, read as DELAY_RULES is): a row names a human criterion
/// of `human`, never `external`, and its cells answer an ask the judge sent to the human for it with
/// the asker's recommendation: at post on a wait of 0, else once the wait passes with no reply.
pub fn grace_cells(
    rules: &str,
    levels: &[&str],
    human: &[&str],
    demoted: &[String],
    say: &mut dyn FnMut(String),
) -> Vec<Cell> {
    let refuse = |k: &str| {
        if NEVER_GRACED.contains(&k) {
            Some("a human-only criterion is never graced".to_string())
        } else if !human.contains(&k) {
            Some(format!(
                "a grace row names a human criterion, one of {}",
                human.join(" ")
            ))
        } else {
            None
        }
    };
    let t = Table {
        key: "GRACE_RULES",
        refuse: &refuse,
    };
    rows(&t, rules, levels, demoted, say)
}

fn rows(
    t: &Table,
    rules: &str,
    levels: &[&str],
    demoted: &[String],
    say: &mut dyn FnMut(String),
) -> Vec<Cell> {
    let key = t.key;
    let mut ceil: HashMap<&str, usize> = HashMap::new();
    let mut out = Vec::new();
    for row in rules
        .split([',', ' ', '\t', '\n'])
        .filter(|r| !r.is_empty())
    {
        let (kind, level, wait) = match parse_row(row, t) {
            Ok(r) => r,
            Err(e) => {
                say(e);
                continue;
            }
        };
        let Some(rank) = levels.iter().position(|l| *l == level).map(|i| i + 1) else {
            say(format!(
                "{key} refuses '{row}': the judge answers at {}, never {level}",
                levels.join(" ")
            ));
            continue;
        };
        let top = ceil.get(kind).copied().unwrap_or(0);
        if rank <= top {
            say(format!("{key} refuses '{row}': {kind} has a row at {level} or above already (rows for one type go up the levels)"));
            continue;
        }
        ceil.insert(kind, rank);
        for l in levels.iter().take(rank).skip(top) {
            if !demoted.contains(&format!("{kind}@{l}")) {
                out.push(Cell {
                    rule: kind.to_string(),
                    level: l.to_string(),
                    wait,
                });
            }
        }
    }
    out
}

/// The cells the judge answers now, DELAY_RULES' then GRACE_RULES', read from agent-ask's
/// settings; each refusal on stderr. The two never share a rule: a delay row refuses every human
/// criterion (a hard stop) and a grace row takes only those.
pub fn live(env: &Env) -> Live {
    live_with(env, &demoted(env), &mut |e| eprintln!("agent-ask: {e}"))
}

/// The demote list: the `<type>@<level>` that leads each line of AGENT_ASK_DEMOTED, none when it
/// does not read, past any type of AGENT_ASK_NEVER_DEMOTE.
pub fn demoted(env: &Env) -> Vec<String> {
    let text = std::fs::read_to_string(env.ctx.s("AGENT_ASK_DEMOTED")).unwrap_or_default();
    listed(&text, &never_demoted(env))
}

/// AGENT_ASK_NEVER_DEMOTE: the ask types no override takes out of the live set.
pub fn never_demoted(env: &Env) -> Vec<String> {
    super::judge::list(env, "AGENT_ASK_NEVER_DEMOTE")
}

/// The cells of the demote file `text`, but a line for a type in `never`: one written before its
/// type joined the list (or on another host) no longer holds it.
fn listed(text: &str, never: &[String]) -> Vec<String> {
    text.lines()
        .map(|l| l.split('\t').next().unwrap_or(""))
        .filter(|c| {
            !never
                .iter()
                .any(|t| c.split('@').next() == Some(t.as_str()))
        })
        .map(str::to_string)
        .collect()
}

/// `live` under the demote list `demoted`, each refusal to `say`: judge-eval's promote reads the
/// cells the rows open with none demoted, to tell a demoted cell from one no row opens.
pub fn live_with(env: &Env, demoted: &[String], say: &mut dyn FnMut(String)) -> Live {
    use super::judge::{list, strs};
    let (levels, stops) = (list(env, "JUDGE_LEVELS"), list(env, "JUDGE_HARD_STOPS"));
    let human = list(env, "JUDGE_HUMAN_CRITERIA");
    let lv = strs(&levels);
    let delay = cells(
        &env.ctx.conf("DELAY_RULES", ""),
        &lv,
        &strs(&stops),
        demoted,
        say,
    );
    let grace = grace_cells(
        &env.ctx.conf("GRACE_RULES", ""),
        &lv,
        &strs(&human),
        demoted,
        say,
    );
    Live {
        delay,
        grace,
        human,
        stops,
    }
}

/// The answer the judge gives this ask when its rule is live. None on anything else: a human's
/// approval (`judge::human_approval`), a human-only ask, an error call, a shadow rule, and an ask with a check, which its
/// check passing answers (`check::settle`) or the human does, so it holds as a gate (ar-9091). A
/// human call is answered only by its grace (`grace_answer`). The one place that decides.
pub fn live_answer(live: &Live, ask: &Ask) -> Option<String> {
    if super::judge::human_approval(ask).is_some()
        || ask.get("judge_human_only") == "true"
        || has_check(ask)
    {
        return None;
    }
    let judge = ask.get("judge");
    if judge == "human" {
        return grace_answer(live, ask);
    }
    let ans = match judge {
        "take-recommend" => ask.get("recommend"),
        _ => judge.strip_prefix("answer:")?,
    };
    let rule = ask.get("judge_rule");
    if ans.is_empty() || find(&live.delay, rule, ask.get("judge_level")).is_none() {
        return None;
    }
    Some(ans.to_string())
}

/// Whether an answer of the judge's to `ask`, of type `rule` at `level`, goes out, now or after its
/// wait (`live_answer`, asked before the verdict is written).
pub fn answers(live: &Live, ask: &Ask, rule: &str, level: &str) -> bool {
    !has_check(ask) && find(&live.delay, rule, level).is_some()
}

/// The grace answer to an ask the judge sent to the human: the asker's recommendation, when every
/// human criterion it met (`judge_rule` and each in `judge_met`) has a grace cell at its level, the
/// judge held no answer of its own back for the human floor, its type is no hard stop past its
/// `GRACE_TYPES` pair, and the option recommended is no act only a person can do (ar-7895: an answer
/// nobody acts on records "answered" while the work stalls).
fn grace_answer(live: &Live, ask: &Ask) -> Option<String> {
    let (rule, level, rec) = (
        ask.get("judge_rule"),
        ask.get("judge_level"),
        ask.get("recommend"),
    );
    if rule.is_empty() || rec.is_empty() || !ask.get("judge_held_answer").is_empty() {
        return None;
    }
    let crit: Vec<&str> = held(live, ask).collect();
    if !crit.iter().all(|c| find(&live.grace, c, level).is_some()) {
        return None;
    }
    let ty = ask.get("judge_type");
    if live.stops.iter().any(|s| s == ty)
        && !GRACE_TYPES
            .iter()
            .any(|(c, t)| *t == ty && crit.contains(c))
    {
        return None;
    }
    if super::judge::person_option_note(ask, rec).is_some() {
        return None;
    }
    Some(rec.to_string())
}

/// Whether a live answer goes out now. A wait of 0 does. Any other wait arms the ask and says no:
/// `assume_answer`, then `assume_at`, the deadline. The same answer keeps its clock, a different
/// one starts a full window. `assume_at` stays on a fired ask as its record.
pub fn due(env: &Env, live: &Live, file: &Path, ask: &Ask, ans: &str) -> bool {
    let wait = live.ask_wait(ask).unwrap_or(0);
    if wait <= 0 {
        return true;
    }
    if !ask.get("assume_at").is_empty() && ask.get("assume_answer") == ans {
        return false;
    }
    let at = fleet_base::clock::local_iso(env.now().saturating_add(wait.saturating_mul(60)));
    fm_set(file, &[("assume_answer", ans), ("assume_at", &at)]);
    env.changed();
    false
}

/// The ask carries a check: its proof answers it, never a verdict, a standing order or a join. The
/// field `check::settle` runs, so an ask gated here is one its check can answer.
pub fn has_check(ask: &Ask) -> bool {
    !ask.get("check").is_empty()
}

/// The line that tells a session the judge answered and why.
pub fn said(ask: &Ask, ans: &str) -> String {
    let reason = ask.get("judge_reason");
    format!(
        "Answered by the judge ({}): {ans} - {}. Proceed; the human can override in this session.",
        ask.get("judge_rule"),
        reason.strip_suffix('.').unwrap_or(reason)
    )
}

/// At post, answer the ask as its judge said when its rule is live and its wait is 0. The asker
/// reads the answer on its stderr, not typed into its pane or filed.
pub fn answer_live(env: &Env, file: &Path) -> bool {
    let cells = live(env);
    let ask = env.ask(file);
    let Some(ans) = live_answer(&cells, &ask) else {
        return false;
    };
    if !due(env, &cells, file, &ask, &ans) {
        return false;
    }
    if !matches!(
        state::record_answer(&env.root, file, "judge", &ans, &[], env.now()),
        Ok(true)
    ) {
        return false;
    }
    told_at_post(env, file, &said(&env.ask(file), &ans));
    true
}

/// An ask answered live at its own post: the asker reads `line` on stderr, and the answer goes to
/// any other session waiting on it, then to its resume.
pub fn told_at_post(env: &Env, file: &Path, line: &str) {
    eprintln!("{line}");
    let ask = env.ask(file);
    // A session that joined the blocker ask during the judge's call reads the answer from no
    // stderr: it goes out through delivery, past the asker, who has it here. So does the answer
    // to an asker that posted with --file-answer: it reads nothing, and delivery files the row a
    // human's answer would. fleet-triage's spent-cause ask zSyZIq was answered here and filed
    // nothing, so its red stayed on the board with no work (ar-10761). Only the asker's own flag
    // says so: dispatch's headless asks also name no session, and their answer reaches the item
    // or row that waits on them (ask_answered_requeue, a gate), so a row here would be a copy.
    if env.sessions(&ask).len() > 1 || files_answer(&ask) {
        fm_set(
            file,
            &[
                ("delivery", "queued"),
                ("delivery_at", &env.now_iso()),
                ("delivery_skip", ask.get("claude_session")),
            ],
        );
        state::delivery_changed(&env.root);
    }
    // An asker with a session is reading this line now, so it carries on; a script with none has
    // its resume.
    let who = if ask.get("claude_session").is_empty() {
        ""
    } else {
        "the asking session"
    };
    super::deliver::start_resume(env, ask.get("id"), who);
}

/// Whether the asker posted with --file-answer: delivery files the answer even when the judge gave
/// it at post.
pub(super) fn files_answer(ask: &Ask) -> bool {
    ask.get("file_answer") == "yes"
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVELS: &[&str] = &["self", "repo", "fleet", "critical"];

    fn read(rules: &str, demoted: &[&str]) -> (Vec<(String, String, i64)>, Vec<String>) {
        let mut said = Vec::new();
        let d: Vec<String> = demoted.iter().map(|s| s.to_string()).collect();
        let c = cells(rules, LEVELS, &["external"], &d, &mut |e| said.push(e));
        (
            c.into_iter().map(|c| (c.rule, c.level, c.wait)).collect(),
            said,
        )
    }

    fn t(a: &str, b: &str, n: i64) -> (String, String, i64) {
        (a.into(), b.into(), n)
    }

    #[test]
    fn a_row_covers_each_level_band_above_the_last_one_of_its_type() {
        let (c, said) = read("t@repo=0,t@fleet=240", &[]);
        assert!(said.is_empty());
        assert_eq!(
            c,
            [t("t", "self", 0), t("t", "repo", 0), t("t", "fleet", 240)]
        );
    }

    #[test]
    fn a_demoted_cell_is_left_out() {
        let (c, _) = read("t@repo=5", &["t@self"]);
        assert_eq!(c, [t("t", "repo", 5)]);
    }

    #[test]
    fn a_demote_line_for_a_never_demoted_type_holds_nothing() {
        let text = "proceed_or_hold@repo\t2026-12-07T22:26:32-0800\tx\nt@self\t2026-12-07T00:00:00-0800\ty\n";
        let never = ["proceed_or_hold".to_string()];
        assert_eq!(listed(text, &never), ["t@self"]);
        // negative control: with the list empty the same line demotes its cell
        assert_eq!(listed(text, &[]), ["proceed_or_hold@repo", "t@self"]);
        // a type whose name only starts with a listed one is still demoted
        assert_eq!(
            listed("proceed_or_hold_x@repo\t-\tz\n", &never),
            ["proceed_or_hold_x@repo"]
        );
    }

    #[test]
    fn the_judges_own_hard_stops_refuse_other_and_ci_sizing_while_the_row_beside_them_stands() {
        let stops = agent_core::shlib::judge_words("HARD_STOPS");
        let stops: Vec<&str> = stops.split_whitespace().collect();
        let mut said = Vec::new();
        let c = cells(
            "other@self=0,ci_capacity_ops@repo=0,ship_deploy@repo=0",
            LEVELS,
            &stops,
            &[],
            &mut |e| said.push(e),
        );
        assert!(!c.is_empty() && c.iter().all(|c| c.rule == "ship_deploy"));
        assert_eq!(said.len(), 2, "{said:?}");
    }

    #[test]
    fn a_bad_row_is_refused_with_its_reason_and_the_rest_read() {
        let (c, said) = read(
            "external@repo=0 x@repo t@nope=1 u@fleet=1 u@repo=2 ok@self=3",
            &[],
        );
        assert_eq!(c.len(), 4, "u's three bands and ok: {c:?}");
        assert_eq!(
            said,
            [
                "DELAY_RULES refuses external: a hard stop is the human's",
                "DELAY_RULES refuses 'x@repo': a row is <type>@<level>=<minutes>",
                "DELAY_RULES refuses 't@nope=1': the judge answers at self repo fleet critical, never nope",
                "DELAY_RULES refuses 'u@repo=2': u has a row at repo or above already (rows for one type go up the levels)",
            ]
        );
    }

    #[test]
    fn the_live_answer_is_the_recommendation_or_the_judges_text_in_a_live_cell() {
        let (c, _) = read("t@repo=0", &[]);
        let cells = Live {
            delay: c
                .into_iter()
                .map(|(rule, level, wait)| Cell { rule, level, wait })
                .collect(),
            ..Live::default()
        };
        let ask = |s: &str| Ask::parse(s);
        let live = |s: &str| live_answer(&cells, &ask(s));
        assert_eq!(
            live("judge: take-recommend\njudge_rule: t\njudge_level: repo\nrecommend: a\n"),
            Some("a".into())
        );
        assert_eq!(
            live("judge: answer:go on\njudge_rule: t\njudge_level: self\n"),
            Some("go on".into())
        );
        assert_eq!(
            live("judge: answer:x\njudge_rule: t\njudge_level: fleet\n"),
            None
        );
        assert_eq!(
            live("judge: human\njudge_rule: t\njudge_level: repo\n"),
            None
        );
        assert_eq!(
            live("judge: take-recommend\njudge_rule: t\njudge_level: repo\nrecommend: a\nkind: approval\n"),
            Some("a".into())
        );
        for human in ["human_yes: yes\n", "audit_of: q1\n"] {
            assert_eq!(
                live(&format!("judge: take-recommend\njudge_rule: t\njudge_level: repo\nrecommend: a\nkind: approval\n{human}")),
                None,
                "{human}"
            );
        }
        assert_eq!(
            live("judge: answer:x\njudge_rule: t\njudge_level: repo\nkind: approval\n"),
            None
        );
        assert_eq!(
            live("judge: take-recommend\njudge_rule: t\njudge_level: repo\nrecommend: a\njudge_human_only: true\n"),
            None
        );
        assert_eq!(
            live("judge: take-recommend\njudge_rule: t\njudge_level: repo\nrecommend: a\ncheck: false\n"),
            None
        );
    }

    const HUMAN: &[&str] = &["knowledge", "external", "taste", "unclear-ask"];

    fn grace(rules: &str) -> (Live, Vec<String>) {
        let mut said = Vec::new();
        let delay = cells("t@repo=0", LEVELS, &["external"], &[], &mut |e| {
            said.push(e)
        });
        let grace = grace_cells(rules, LEVELS, HUMAN, &[], &mut |e| said.push(e));
        let human = HUMAN.iter().map(|s| s.to_string()).collect();
        let stops = [
            "knowledge",
            "taste",
            "human_fact",
            "product_taste",
            "ci_capacity_ops",
            "credential_or_account",
        ]
        .map(String::from)
        .to_vec();
        (
            Live {
                delay,
                grace,
                human,
                stops,
            },
            said,
        )
    }

    #[test]
    fn a_grace_row_names_a_human_criterion_other_than_external() {
        let (live, said) =
            grace("knowledge@fleet=240 external@repo=5 t@repo=5 taste@self=0 taste@repo=60");
        let g: Vec<_> = live
            .grace
            .iter()
            .map(|c| (c.rule.as_str(), c.level.as_str(), c.wait))
            .collect();
        assert_eq!(
            g,
            [
                ("knowledge", "self", 240),
                ("knowledge", "repo", 240),
                ("knowledge", "fleet", 240),
                ("taste", "self", 0),
                ("taste", "repo", 60),
            ]
        );
        assert_eq!(
            said,
            [
                "GRACE_RULES refuses external: a human-only criterion is never graced",
                "GRACE_RULES refuses t: a grace row names a human criterion, one of knowledge external taste unclear-ask",
            ]
        );
    }

    #[test]
    fn a_human_call_takes_the_recommendation_only_in_its_grace_cell() {
        let (live, _) = grace("knowledge@fleet=240");
        let ask = |extra: &str| {
            Ask::parse(&format!(
                "judge: human\njudge_rule: knowledge\njudge_met: knowledge reversible\njudge_level: repo\nrecommend: a\noptions: a|b\n{extra}"
            ))
        };
        assert_eq!(live_answer(&live, &ask("")), Some("a".into()));
        assert_eq!(live.wait("knowledge", "repo"), Some(240));
        assert_eq!(
            live_answer(&live, &ask("kind: approval\n")),
            Some("a".into())
        );
        // no recommendation, a criterion met with no grace row, human-only, a human's approval, a check
        for extra in [
            "judge_human_only: true\n",
            "kind: approval\nhuman_yes: yes\n",
            "check: true\n",
            "judge_held_answer: a\n",
        ] {
            assert_eq!(live_answer(&live, &ask(extra)), None, "{extra}");
        }
        let other = |s: &str| live_answer(&live, &Ask::parse(s));
        assert_eq!(
            other("judge: human\njudge_rule: knowledge\njudge_level: repo\n"),
            None
        );
        assert_eq!(
            other("judge: human\njudge_rule: knowledge\njudge_met: knowledge unclear-ask reversible\njudge_level: repo\nrecommend: a\n"),
            None
        );
        assert_eq!(
            other("judge: human\njudge_rule: taste\njudge_level: repo\nrecommend: a\n"),
            None
        );
        assert_eq!(
            other("judge: human\njudge_rule: knowledge\njudge_level: critical\nrecommend: a\n"),
            None
        );
        // a recommendation only a person can carry out (ar-7895)
        assert_eq!(
            other("judge: human\njudge_rule: knowledge\njudge_level: repo\nrecommend: a\noptions: a|b\noption_notes: you merge it by hand|leave it\n"),
            None
        );
        // a grace cell never answers a take-recommend verdict, nor a delay cell a human one
        assert_eq!(
            other(
                "judge: take-recommend\njudge_rule: knowledge\njudge_level: repo\nrecommend: a\n"
            ),
            None
        );
        assert_eq!(
            other("judge: human\njudge_rule: t\njudge_level: repo\nrecommend: a\n"),
            None
        );
    }

    #[test]
    fn a_human_call_waits_the_longest_grace_of_every_criterion_it_held() {
        let (live, _) = grace("knowledge@fleet=240 taste@fleet=480");
        let ask = |met: &str| {
            Ask::parse(&format!(
                "judge: human\njudge_rule: knowledge\njudge_met: {met}\njudge_level: repo\nrecommend: a\n"
            ))
        };
        assert_eq!(live.ask_wait(&ask("knowledge")), Some(240));
        assert_eq!(live.ask_wait(&ask("knowledge taste")), Some(480));
        assert_eq!(live.ask_wait(&ask("knowledge unclear-ask")), None);
    }

    #[test]
    fn a_grace_answers_a_hard_stop_type_only_by_its_criterion_pair() {
        let (live, _) = grace("knowledge@fleet=240 taste@fleet=240");
        let ask = |rule: &str, ty: &str| {
            live_answer(
                &live,
                &Ask::parse(&format!(
                    "judge: human\njudge_rule: {rule}\njudge_type: {ty}\njudge_level: repo\nrecommend: a\n"
                )),
            )
        };
        assert_eq!(ask("knowledge", "human_fact"), Some("a".into()));
        assert_eq!(ask("taste", "product_taste"), Some("a".into()));
        assert_eq!(ask("knowledge", "engineering_design"), Some("a".into()));
        // a hard-stop type not paired with the criterion held stays the human's
        assert_eq!(ask("knowledge", "product_taste"), None);
        assert_eq!(ask("knowledge", "ci_capacity_ops"), None);
        assert_eq!(ask("taste", "credential_or_account"), None);
    }

    #[test]
    fn the_judge_said_line_drops_one_trailing_period() {
        let a = Ask::parse("judge_rule: t\njudge_reason: it is so.\n");
        assert_eq!(
            said(&a, "a"),
            "Answered by the judge (t): a - it is so. Proceed; the human can override in this session."
        );
    }

    #[test]
    fn only_an_ask_posted_with_file_answer_files_its_answer_at_post() {
        let ask = |s: &str| {
            Ask::parse(&format!(
                "id: A1
project: demo
{s}"
            ))
        };
        // fleet-triage's spent-cause ask (zSyZIq) posts with --file-answer
        assert!(files_answer(&ask("file_answer: yes
")));
        // a dispatch ask names no session either, and files nothing (ar-10761 validation)
        assert!(!files_answer(&ask("task: ar-1
")));
        assert!(!files_answer(&ask("")));
    }
}
