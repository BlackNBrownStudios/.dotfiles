//! The board walk's readers (P240 of the port plan): the worker registry and the facts of a row the
//! walk reads with no store but its text (tier, owner, size, the worker that takes it or why none
//! does, the verdict sigs and the priority), so both bash walks (row-facts.sh cmd_candidates, fill.sh
//! t3_rows) ask once a board and P241's native walk calls them in process.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! workers --file F --ceiling N [--reads LANE]
//!                                        `rank TAB name TAB max TAB only TAB lane TAB untagged` per worker, "-" for empty; with --reads, exit 0 when an untagged worker reads LANE, else 1 (core.sh)
//! walk-facts --lane L [--file F --ceiling N] < rows
//!                                        per `key US text US t3tags US t3full US cleanup US details` row, RS-ended:
//!                                        `owner US tier US t3tier US wrank US wname US wtier US nobody US authpr US line US dsig US prio US priority US size` (row-facts.sh)

use super::op::{lines, verdict, Ops};
use super::rowfacts::sig;
use crate::call::{emit, need, whole};
use crate::json::{self, Value};
use crate::row_tags::{owner, said, size, tag_of};
use std::path::Path;

pub(super) const OPS: &Ops = &[
    ("workers", &["--file", "--ceiling", "--reads"], 0, |c| {
        let w = Workers::load(Path::new(need(c, "--file")?), whole(c, "--ceiling")?)?;
        match c.flag("--reads") {
            Some(lane) => Ok(verdict(w.reads_untagged(lane))),
            None => lines(w.0.iter().map(Worker::line).collect()),
        }
    }),
    ("walk-facts", &["--lane", "--file", "--ceiling"], 0, |c| {
        // No --file is no registry: a one-row read of a pure fact (row_fact) needs no worker.
        let (w, ceiling) = match c.flag("--file") {
            Some(f) => {
                let n = whole(c, "--ceiling")?;
                (Workers::load(Path::new(f), n)?, n)
            }
            None => (Workers(Vec::new()), 0),
        };
        let (lane, rows) = (need(c, "--lane")?, c.stdin_text()?);
        let out: String = rows
            .split('\x1e')
            .filter(|r| !r.is_empty())
            .map(|r| facts(&w, lane, ceiling, r) + "\x1e")
            .collect();
        emit(out);
        Ok(0)
    }),
];

/// One worker of the registry (workers.json): its place in the file, the highest tier it takes
/// (capped at the unattended ceiling), the tag a row must carry, the owner lane it reads, and
/// whether it takes rows that name no worker.
pub struct Worker {
    pub rank: usize,
    pub name: String,
    pub max: i64,
    pub only: String,
    pub lane: String,
    pub untagged: bool,
}

impl Worker {
    /// core.sh `workers`' line, "-" for an empty only or lane.
    fn line(&self) -> String {
        let dash = |s: &str| {
            if s.is_empty() {
                "-".to_string()
            } else {
                s.to_string()
            }
        };
        let (r, n, m) = (self.rank, &self.name, self.max);
        let (o, l, u) = (dash(&self.only), dash(&self.lane), self.untagged);
        format!("{r}\t{n}\t{m}\t{o}\t{l}\t{u}")
    }
}

/// The registry in file order, which ranks the workers.
pub struct Workers(pub Vec<Worker>);

impl Workers {
    /// The registry from workers.json with its live `workers.*` settings laid on (agent-core's
    /// json-overlay), each max_tier capped at `ceiling`.
    pub fn load(file: &Path, ceiling: i64) -> Result<Self, String> {
        let text = crate::front::settings()?.json_overlay("workers", file)?;
        Self::parse(&text, ceiling)
    }

    /// `workers`' jq over the overlaid text: a missing, null or false max_tier is 0, only_tag and lane
    /// are "" when unset, untagged is `true` alone. A registry that is no object, or a max_tier that is
    /// no number, refuses, as the jq failed and printed no worker.
    pub fn parse(text: &str, ceiling: i64) -> Result<Self, String> {
        let Some(Value::Obj(pairs)) = json::parse(text.trim()) else {
            return Err("workers: the registry is no JSON object".into());
        };
        let s = |v: &Value, k| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let mut out = Vec::new();
        for (rank, (name, v)) in pairs.iter().enumerate() {
            let max = match v.get("max_tier") {
                None | Some(Value::Null | Value::Bool(false)) => 0.0,
                Some(m) => m
                    .as_f64()
                    .ok_or(format!("workers: {name}'s max_tier is no number"))?,
            };
            let max = (max.min(ceiling as f64)).floor() as i64;
            let untagged = matches!(v.get("untagged"), Some(Value::Bool(true)));
            let (only, lane) = (s(v, "only_tag"), s(v, "lane"));
            out.push(Worker {
                rank,
                name: name.clone(),
                max,
                only,
                lane,
                untagged,
            });
        }
        Ok(Workers(out))
    }

    /// An untagged worker reads that owner's rows (its lane, or every one).
    pub fn reads_untagged(&self, owner: &str) -> bool {
        self.0
            .iter()
            .any(|w| w.untagged && (w.lane.is_empty() || w.lane == owner))
    }

    /// The first worker that may take a row owned by `owner`, with the tier it takes
    /// it at; none for a row on the human-merge list by a tag (`t3tags`). A row with no tier tag counts
    /// as the highest tier an untagged worker takes.
    pub fn take(&self, owner: &str, text: &str, t3tags: &str) -> Option<(&Worker, i64)> {
        if !t3tags.is_empty() {
            return None;
        }
        let (tag, row_t, spaced) = (tag_of(text, "worker"), tier(text), format!(" {text} "));
        self.0.iter().find_map(|w| {
            let named = if w.untagged {
                tag.is_empty()
            } else {
                tag == w.name
            };
            let only = w.only.is_empty() || spaced.contains(&format!(" #{} ", w.only));
            let lane = w.lane.is_empty() || w.lane == owner;
            let t = row_t.or(w.untagged.then_some(w.max))?;
            (named && only && lane && t <= w.max).then_some((w, t))
        })
    }
}

/// The row tier: 1, 2 or 3 from the row's `#tier/` tag; a row typed or scoped ci or infra (`ci:`,
/// `ci(area):`, `fix(ci):`) is tier 3 however it is tagged.
pub fn tier(text: &str) -> Option<i64> {
    let b = text
        .strip_prefix("- [")
        .and_then(|r| r.get(1..))
        .and_then(|r| r.strip_prefix("] "));
    let body = b.unwrap_or(text).to_lowercase();
    let typed = ["ci:", "ci(", "infra:", "infra("]
        .iter()
        .any(|p| body.starts_with(p));
    if typed || body.contains("(ci):") || body.contains("(infra):") {
        return Some(3);
    }
    match tag_of(text, "tier") {
        t @ ("1" | "2" | "3") => t.parse().ok(),
        _ => None,
    }
}

/// `sig_text`: the text a verdict is keyed by, the said text's first line with its words squeezed
/// and its `#of/` links and priority tags left out: no verdict field reads them, and triage's
/// --link and --priority passes add them to hundreds of rows at once.
pub fn sig_text(text: &str) -> String {
    let line = said(text).split('\n').next().unwrap_or("");
    let prio = |w: &str| {
        w.strip_prefix('#')
            .is_some_and(agent_core::priority::is_word)
    };
    let kept = line
        .split([' ', '\t'])
        .filter(|w| !w.is_empty() && !w.starts_with("#of/") && !prio(w));
    kept.collect::<Vec<_>>().join(" ")
}

/// `prio_text_rank_set`: the rank of the first priority word (in rank order, the default skipped)
/// whose `#word` the text holds anywhere, else the row grammar's default.
pub fn prio(text: &str) -> usize {
    let (words, d) = (
        agent_core::priority::words(),
        agent_core::priority::row_default(),
    );
    let hit = words
        .iter()
        .position(|w| *w != d && text.contains(&format!("#{w}")));
    hit.or_else(|| agent_core::priority::rank(d)).unwrap_or(0)
}

/// The queue priority a row asks for; the lowest word is high on a cleanup row
/// (`cleanup` 0), as agent-queue's order ranks it.
pub fn priority(rank: usize, cleanup: bool) -> &'static str {
    let words = agent_core::priority::words();
    if cleanup && rank + 1 == words.len() {
        return "high";
    }
    words
        .get(rank)
        .copied()
        .unwrap_or_else(agent_core::priority::row_default)
}

/// Why no worker takes a row `take` turned down, with the line it reads instead
/// when authpr_row lets a held title word through (the auth-pr rule, which reads the verdicts and
/// stays bash): its tags or kind put it on the human-merge list; it is tier 3, or untiered where no
/// untagged worker reads its lane, so the tier-3 gate takes it unless a skip word keeps it with the
/// human; no untagged worker reads its lane; its tier is past the unattended ceiling; or its tags
/// and tier fit none.
pub fn nobody(
    w: &Workers,
    lane: &str,
    text: &str,
    t3: (&str, &str),
    ceiling: i64,
) -> (String, String) {
    let (covers, t) = (w.reads_untagged(lane), tier(text));
    let gate = t == Some(3) || (t.is_none() && !covers);
    if lane == "agent" {
        let by_words = t3.0.is_empty() && gate && !t3.1.is_empty();
        if by_words || !t3.0.is_empty() {
            let (skip, via) = if by_words {
                (t3.1, AUTH_PR)
            } else {
                (t3.0, "")
            };
            return (format!("tier3 skip: {skip}"), via.into());
        }
        if t == Some(3) {
            return ("tier3 only: the tier-3 gate takes it".into(), String::new());
        }
        if gate {
            return (
                format!("tier3 only: no day worker reads the {lane} lane"),
                String::new(),
            );
        }
    }
    let why = match t {
        _ if !covers => format!("no untagged worker reads the {lane} lane"),
        Some(t) if t > ceiling => format!("tier {t}: past the unattended ceiling"),
        _ => "no worker takes its tags or tier".into(),
    };
    (why, String::new())
}

/// nobody's line for a row held by a title word that authpr_row lets through.
const AUTH_PR: &str =
    "tier3 only: the tier-3 gate takes it under auth-pr, as a PR the human merges";

/// One `walk-facts` row's answer (the module doc's fields). `t3tier` is the row's tier as the
/// tier-3 gate reads it (t3_rows): an untiered row on a lane no untagged worker reads is 3.
fn facts(w: &Workers, lane: &str, ceiling: i64, rec: &str) -> String {
    let f: Vec<&str> = rec.split('\x1f').collect();
    let at = |i: usize| f.get(i).copied().unwrap_or("");
    let (text, t3, cleanup, details) = (at(1), (at(2), at(3)), at(4) == "0", at(5));
    let (own, t) = (owner(text, lane), tier(text));
    let t3tier = t.or((!w.reads_untagged(lane)).then_some(3));
    let (wrank, wname, wtier, nobody, authpr) = match w.take(&own, text, t3.0) {
        Some((x, wt)) => (
            x.rank.to_string(),
            x.name.clone(),
            wt.to_string(),
            String::new(),
            String::new(),
        ),
        None => {
            let (n, a) = nobody(w, &own, text, t3, ceiling);
            ("99".into(), String::new(), String::new(), n, a)
        }
    };
    let dsig = if details.is_empty() || details == "\"\"" {
        "none".into()
    } else {
        sig(details.as_bytes())
    };
    let rank = prio(text);
    let opt = |t: Option<i64>| t.map(|t| t.to_string()).unwrap_or_default();
    [
        own,
        opt(t),
        opt(t3tier),
        wrank,
        wname,
        wtier,
        nobody,
        authpr,
        sig(sig_text(text).as_bytes()),
        dsig,
        rank.to_string(),
        priority(rank, cleanup).into(),
        size(text).into(),
    ]
    .join("\x1f")
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = r#"{"fleet": {"max_tier": 1, "only_tag": "ui"},
        "board": {"max_tier": 3, "untagged": true, "lane": "agent"}, "off": {"max_tier": null}}"#;

    fn reg() -> Workers {
        Workers::parse(REG, 2).unwrap()
    }

    #[test]
    fn the_registry_keeps_file_order_caps_each_tier_and_refuses_what_jq_could_not_read() {
        let w = reg();
        let got: Vec<String> = w.0.iter().map(Worker::line).collect();
        assert_eq!(
            got,
            [
                "0\tfleet\t1\tui\t-\tfalse",
                "1\tboard\t2\t-\tagent\ttrue",
                "2\toff\t0\t-\t-\tfalse"
            ]
        );
        assert!(w.reads_untagged("agent"));
        // NEGATIVE CONTROL: the untagged worker reads its own lane alone, and no object or a word tier refuses
        assert!(!w.reads_untagged("human"));
        assert!(Workers::parse("[]", 2).is_err());
        assert!(Workers::parse(r#"{"x": {"max_tier": "two"}}"#, 2).is_err());
    }

    #[test]
    fn take_finds_the_first_worker_by_tag_only_tag_lane_and_tier() {
        let w = reg();
        let name = |r: Option<(&Worker, i64)>| r.map(|(x, t)| format!("{}:{t}", x.name));
        assert_eq!(
            name(w.take("agent", "- [ ] a #worker/fleet #tier/1 #ui", "")).as_deref(),
            Some("fleet:1")
        );
        assert_eq!(
            name(w.take("agent", "- [ ] a bare row", "")).as_deref(),
            Some("board:2")
        );
        assert_eq!(
            name(w.take("agent", "- [ ] a #tier/1", "")).as_deref(),
            Some("board:1")
        );
        // NEGATIVE CONTROL: no only_tag, past the cap, another lane, or a human-merge tag takes none
        assert!(w
            .take("agent", "- [ ] a #worker/fleet #tier/1", "")
            .is_none());
        assert!(w.take("agent", "- [ ] a #tier/3", "").is_none());
        assert!(w.take("human", "- [ ] a bare row", "").is_none());
        assert!(w
            .take("agent", "- [ ] a bare row", "#needs/human-merge")
            .is_none());
    }

    #[test]
    fn tier_reads_the_tag_and_a_ci_or_infra_type_is_three() {
        assert_eq!(tier("- [ ] chore(box): tidy #tier/2"), Some(2));
        assert_eq!(tier("- [ ] ci: fix the gate #tier/1"), Some(3));
        assert_eq!(tier("- [ ] fix(CI): the gate"), Some(3));
        assert_eq!(tier("infra(k3s): a node"), Some(3));
        // NEGATIVE CONTROL: no tag, a tier past 3, or ci only in passing is no tier
        assert_eq!(tier("- [ ] chore(box): tidy"), None);
        assert_eq!(tier("- [ ] chore(box): tidy #tier/4"), None);
        assert_eq!(tier("- [ ] chore(box): ci: in passing"), None);
    }

    #[test]
    fn sig_text_squeezes_the_first_said_line_and_drops_links_and_priority_tags() {
        let t = "- [ ]  fix(box):\tthe  gate #high #of/ar-1 #tier/1 <!-- id:x-1 -->";
        assert_eq!(sig_text(t), "- [ ] fix(box): the gate #tier/1");
        assert_eq!(sig_text("a #low\nsecond line"), "a");
        // NEGATIVE CONTROL: a word that only opens like a priority tag stays
        assert_eq!(sig_text("a #highest"), "a #highest");
    }

    #[test]
    fn priority_is_the_first_tagged_word_and_low_is_high_on_a_cleanup_row() {
        assert_eq!(priority(prio("- [ ] a #urgent #low"), false), "urgent");
        assert_eq!(priority(prio("- [ ] a"), false), "normal");
        assert_eq!(priority(prio("- [ ] a #low"), true), "high");
        // NEGATIVE CONTROL: a low row of no cleanup stays low, a high cleanup row stays high
        assert_eq!(priority(prio("- [ ] a #low"), false), "low");
        assert_eq!(priority(prio("- [ ] a #high"), true), "high");
    }

    #[test]
    fn nobody_names_the_first_reason_no_worker_takes_the_row() {
        let w = Workers::parse(r#"{"fleet": {"max_tier": 1}}"#, 2).unwrap();
        let why = |lane, text, t3| nobody(&w, lane, text, t3, 2);
        let s = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            why("agent", "- [ ] tidy", ("", "")),
            s("tier3 only: no day worker reads the agent lane", "")
        );
        assert_eq!(
            why("agent", "- [ ] tidy #tier/3", ("", "")),
            s("tier3 only: the tier-3 gate takes it", "")
        );
        assert_eq!(
            why(
                "agent",
                "- [ ] tidy #tier/1",
                ("#needs/human-merge", "#needs/human-merge")
            ),
            s("tier3 skip: #needs/human-merge", "")
        );
        assert_eq!(
            why("agent", "- [ ] run sudo #tier/3", ("", "sudo")),
            s("tier3 skip: sudo", AUTH_PR)
        );
        assert_eq!(
            why("agent", "- [ ] tidy #tier/1", ("", "")),
            s("no untagged worker reads the agent lane", "")
        );
        let w = Workers::parse(r#"{"board": {"max_tier": 1, "untagged": true}}"#, 2).unwrap();
        let why = |lane, text| nobody(&w, lane, text, ("", ""), 2).0;
        assert_eq!(
            why("human", "- [ ] tidy #tier/3"),
            "tier 3: past the unattended ceiling"
        );
        // NEGATIVE CONTROL: a skip word on a row a day worker would read is no skip
        assert_eq!(
            nobody(&w, "agent", "- [ ] sudo #tier/2", ("", "sudo"), 2).0,
            "no worker takes its tags or tier"
        );
    }

    #[test]
    fn walk_facts_answers_each_field_of_a_row() {
        let w = reg();
        let f = |rec: &str| {
            facts(&w, "agent", 2, rec)
                .split('\x1f')
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        let got = f("k\x1f- [ ] chore(box): tidy #low #size/m\x1f\x1f\x1f0\x1f\"\"");
        let line = sig(b"- [ ] chore(box): tidy #size/m");
        let want = [
            "agent",
            "",
            "",
            "1",
            "board",
            "2",
            "",
            "",
            line.as_str(),
            "none",
            "3",
            "high",
            "M",
        ];
        assert_eq!(got, want);
        let got = f("k\x1f- [ ] fix: x #owner/human #tier/3\x1f\x1f\x1f1\x1f[\"d\"]");
        assert_eq!(
            &got[..8],
            [
                "human",
                "3",
                "3",
                "99",
                "",
                "",
                "no untagged worker reads the human lane",
                ""
            ]
        );
        assert_eq!(got[9], sig(b"[\"d\"]"));
    }
}
