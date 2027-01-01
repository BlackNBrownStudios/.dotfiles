//! The Costs tab's "Where the tokens go" and "What Langfuse sees": tool output by tool, each tool
//! opening to its parts (Bash by command, the rest by file type), over the newest week of
//! snapshots and the newest day. It sums `~/.agent/token-usage/<day>.json`, the nightly record
//! `agent-usage tokens snapshot` writes from `claude-recall tool-output`; running that from a view
//! takes minutes. `costs::read` parses the files once; this sums the parsed days, and the dollars
//! per tool are the tool cut over the same days.

use chrono::{Days, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::costs::{Snapshot, ToolDay, STALE_SECS};
use crate::display::Shown;
use crate::table::{Keys, Row, Sum, Summary, Val};

/// Calendar days the week view sums, the newest snapshot's day the last.
const WEEK_DAYS: usize = 7;
/// Tools named in the table before the rest fold into an Other that opens to every one of them:
/// agent-web's four chart `SLOTS` (dashboards rule 5).
const NAMED: usize = 4;
/// The tool whose parts are the `by_command` heads; every other tool's are its `by_tool_filetype` rows.
pub const SHELL: &str = "Bash";

#[derive(Serialize, Debug, Default, Clone, PartialEq, Deserialize)]
pub struct Tokens {
    /// The newest snapshot's day, and when it was written.
    pub date: String,
    pub generated_at: Option<i64>,
    /// Older than `STALE_SECS` or undated: both surfaces turn the head amber.
    pub stale: bool,
    pub week: Split,
    /// The newest snapshot alone: yesterday, unless the nightly run stopped.
    pub day: Split,
    /// What only Langfuse can say about the newest snapshot's day.
    pub langfuse: LangfuseView,
}

/// The newest snapshot's Langfuse section, or why it has none: the reader failed that night
/// (`why` is its stderr line), or the snapshot predates the reader.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct LangfuseView {
    pub figures: Option<Langfuse>,
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub why: Option<Shown>,
    /// The slowest tools' summary once a surface asks for a view (`Tokens::view`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Summary>,
}

impl Tokens {
    /// Both windows' tool tables under `tools` and the slowest tools under `slow`, `per` a page:
    /// the web's Tokens tab. The window switch stays on the page, so one view keys both windows.
    pub fn view(&mut self, tools: Keys, slow: Keys, per: usize) {
        self.week.view(tools, per);
        self.day.view(tools, per);
        if let Some(f) = self.langfuse.figures.as_mut() {
            let (rows, table) = slow.cut(&f.tools, per);
            f.tools = rows;
            self.langfuse.table = Some(table);
        }
    }
}

/// A tool Langfuse timed: the slowest first, as the reader sends them.
impl Row for LfTool {
    const COLUMNS: &'static [&'static str] = &["tool", "calls", "p50", "p95", "total"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["tool"];
    const SUMS: &'static [(&'static str, Sum)] = &[("calls", Sum::Count), ("total", Sum::Secs)];
    const LEAD: &'static str = "tool";
    const GLANCE: &'static [&'static str] = &["calls", "p95", "total"];

    fn val(&self, col: &str) -> Val {
        match col {
            "tool" => Val::word(&self.tool),
            "calls" => Val::Num(self.calls as f64),
            "p50" => Val::Num(self.p50_ms as f64),
            "p95" => Val::Num(self.p95_ms as f64),
            "total" => Val::Num(self.total_s as f64),
            _ => Val::None,
        }
    }
    fn in_state(&self, _: &str) -> bool {
        true
    }
}

/// `agent-usage langfuse`'s answer for one day, as the snapshot keeps it under `.langfuse`.
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Langfuse {
    /// Slowest in total first, the reader's own cut.
    pub tools: Vec<LfTool>,
    pub tool_executions: u64,
    pub tool_errors: u64,
    pub tool_error_share: Option<f64>,
    pub tool_error_classes: Vec<Count>,
    /// `tool_error_classes` as both surfaces word them (`classes_line`), kept as written: a
    /// class is a name the reader looks up (`invalid_key`), which the cleaning could take apart.
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub tool_error_line: Shown,
    pub gateway_calls: u64,
    pub gateway_errors: u64,
    pub gateway_error_share: Option<f64>,
    pub gateway_error_classes: Vec<Count>,
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub gateway_error_line: Shown,
    pub gateway_cost_usd: f64,
    pub gateway_tokens: u64,
    /// The three dearest upstream models; the rest is `gateway_other_models`.
    pub gateway_models: Vec<LfModel>,
    pub gateway_other_models: usize,
    /// More errors than the reader paged through: the classes are partial.
    pub truncated: bool,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct LfTool {
    pub tool: String,
    pub calls: u64,
    pub p50_ms: u64,
    pub p95_ms: u64,
    pub total_s: u64,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct LfModel {
    pub model: String,
    pub calls: u64,
    pub errors: u64,
    pub cost_usd: f64,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Count {
    /// The error class as the reader names it (`ShellError`, `invalid_key`).
    #[serde(rename = "name")]
    pub class: String,
    pub n: u64,
}

/// An error list as one phrase: `ShellError 781, Timeout 2`, or `none` with no class.
pub fn classes_line(cs: &[Count]) -> String {
    if cs.is_empty() {
        return crate::reading::NONE.into();
    }
    cs.iter()
        .map(|c| format!("{} {}", c.class, c.n))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Models named in the gateway cut before the rest fold into a count.
const GATEWAY_MODELS: usize = 3;

/// A snapshot's `.langfuse` value; None for null or absent, which is the reader failing.
pub fn langfuse(v: &serde_json::Value) -> Option<Langfuse> {
    if !v.is_object() {
        return None;
    }
    let n = |v: &serde_json::Value| v.as_u64().unwrap_or(0);
    let counts = |v: &serde_json::Value| {
        let mut out: Vec<Count> = v
            .as_object()
            .into_iter()
            .flatten()
            .map(|(class, c)| Count {
                class: class.clone(),
                n: n(c),
            })
            .collect();
        out.sort_by(|a, b| b.n.cmp(&a.n).then_with(|| a.class.cmp(&b.class)));
        out
    };
    let (te, gw) = (&v["tool_errors"], &v["gateway"]);
    let mut models: Vec<LfModel> = gw["by_model"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(model, m)| LfModel {
            model: model.clone(),
            calls: n(&m["calls"]),
            errors: n(&m["errors"]),
            cost_usd: m["cost_usd"].as_f64().unwrap_or(0.0),
        })
        .collect();
    models.sort_by(|a, b| {
        b.cost_usd
            .total_cmp(&a.cost_usd)
            .then_with(|| b.calls.cmp(&a.calls))
    });
    let other = models.len().saturating_sub(GATEWAY_MODELS);
    models.truncate(GATEWAY_MODELS);
    Some(Langfuse {
        tools: v["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| LfTool {
                tool: t["tool"].as_str().unwrap_or("?").to_string(),
                calls: n(&t["calls"]),
                p50_ms: n(&t["p50_ms"]),
                p95_ms: n(&t["p95_ms"]),
                total_s: n(&t["total_s"]),
            })
            .collect(),
        tool_executions: n(&te["executions"]),
        tool_errors: n(&te["errors"]),
        tool_error_share: te["share"].as_f64(),
        tool_error_classes: counts(&te["by_class"]),
        tool_error_line: Shown::note_kept(&classes_line(&counts(&te["by_class"]))),
        gateway_calls: n(&gw["calls"]),
        gateway_errors: n(&gw["errors"]),
        gateway_error_share: gw["error_share"].as_f64(),
        gateway_error_classes: counts(&gw["by_error"]),
        gateway_error_line: Shown::note_kept(&classes_line(&counts(&gw["by_error"]))),
        gateway_cost_usd: gw["cost_usd"].as_f64().unwrap_or(0.0),
        gateway_tokens: n(&gw["tokens"]),
        gateway_models: models,
        gateway_other_models: other,
        truncated: te["truncated"].as_bool().unwrap_or(false)
            || gw["truncated"].as_bool().unwrap_or(false),
    })
}

/// One window's totals and its tool table; each tool row opens to its own rows (`Share::parts`).
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Split {
    /// Snapshots summed, and how many of them name an error or lack `by_tool`.
    pub days: usize,
    pub partial: usize,
    pub context: u64,
    pub per_response: u64,
    /// Share of the context that was carried tool output.
    pub carried_share: f64,
    pub tools: Vec<Share>,
    /// The tool table's summary once a surface asks for a view (`Tokens::view`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Summary>,
}

impl Split {
    /// The top-level tool rows under `k`: each named row keeps the chart slot of its place before
    /// the view, so a sort or a search never recolours a tool. A row's parts stay whole.
    fn view(&mut self, k: Keys, per: usize) {
        for (i, r) in self.tools.iter_mut().enumerate() {
            r.slot = (!r.other).then_some(i);
        }
        let (rows, table) = k.cut(&self.tools, per);
        self.tools = rows;
        self.table = Some(table);
    }
}

/// A tool row of a window. A bare word finds a tool by any part it opens to (`sed` finds Bash).
impl Row for Share {
    const COLUMNS: &'static [&'static str] =
        &["tool", "calls", "output", "share", "carried", "time", "avg"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &[];
    const KEY: &'static [&'static str] = &["tool"];
    const SUMS: &'static [(&'static str, Sum)] = &[
        ("calls", Sum::Count),
        ("output", Sum::Count),
        ("carried", Sum::Tokens),
        ("time", Sum::Ms),
    ];
    const LEAD: &'static str = "tool";
    const GLANCE: &'static [&'static str] = &["calls", "output", "share"];

    fn val(&self, col: &str) -> Val {
        let timed = |v: u64| {
            if self.timed == 0 {
                Val::None
            } else {
                Val::Num(v as f64)
            }
        };
        match col {
            "tool" => Val::word(&self.tool),
            "calls" => Val::Num(self.calls as f64),
            "output" => Val::Num(self.chars as f64),
            "share" => Val::Num(self.share),
            "carried" => Val::Num(self.carried_tokens as f64),
            "time" => timed(self.ms),
            "avg" => timed(self.ms.checked_div(self.timed).unwrap_or(0)),
            _ => Val::None,
        }
    }
    fn in_state(&self, _: &str) -> bool {
        true
    }
    fn text(&self) -> String {
        fn names(r: &Share, out: &mut Vec<String>) {
            out.push(r.tool.to_lowercase());
            r.parts.iter().for_each(|p| names(p, out));
        }
        let mut out = vec![];
        names(self, &mut out);
        out.join("\n")
    }
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq)]
pub struct Share {
    /// The tool, Bash command head or file type the row counts, or `Other`.
    #[serde(rename = "name")]
    pub tool: String,
    pub calls: u64,
    pub chars: u64,
    /// Of all tool output in the window, so a Bash command's reads against the whole.
    pub share: f64,
    pub carried_tokens: u64,
    /// Wall time summed over `timed` of the calls, so a mean is `ms / timed`, exact over any window;
    /// a day's p50 and p95 do not add across days, so they stay in `claude-recall tool-output`.
    pub ms: u64,
    pub timed: u64,
    /// The rest of the table, not a tool or command of that name.
    pub other: bool,
    /// What the row opens to, every row the snapshots name, largest first: Bash's commands, another
    /// tool's file types, the tools a tool table's Other holds. A row's own Other is the part of it
    /// the snapshots did not name. Empty for a row nothing splits.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<Share>,
    /// A named top-level row's chart colour, its place in the table before a view (`Split::view`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<usize>,
}

/// The newest week of `days` (newest first, as `costs::snapshots` gives them). None with no
/// snapshot at all, which is no error: the head says so.
pub fn from_snapshots(days: &[Snapshot], now: i64) -> Option<Tokens> {
    let newest = days.first()?;
    let (date, generated_at) = (newest.date.clone(), newest.generated_at);
    // A night the run missed leaves no file, and "7d" must not reach back past it.
    let first =
        NaiveDate::parse_from_str(&date, "%Y-%m-%d").ok()? - Days::new(WEEK_DAYS as u64 - 1);
    let first = first.format("%Y-%m-%d").to_string();
    // Newest first, so the week is a prefix.
    let n = days
        .iter()
        .take(WEEK_DAYS)
        .take_while(|d| d.date >= first)
        .count();
    let found = &days[..n];
    Some(Tokens {
        date,
        generated_at,
        stale: generated_at.is_none_or(|t| now - t > STALE_SECS),
        week: split(found),
        day: split(&found[..1]),
        langfuse: LangfuseView {
            figures: found[0].langfuse.clone(),
            why: found[0].langfuse_error.clone(),
            table: None,
        },
    })
}

fn split(days: &[Snapshot]) -> Split {
    let tools = summed(days.iter().flat_map(|d| &d.tools));
    let all = total(&tools);
    let (context, responses, carried) = days
        .iter()
        .filter_map(|d| d.totals.as_ref())
        .fold((0, 0, 0), |a, t| {
            (a.0 + t.context, a.1 + t.responses, a.2 + t.carried_tokens)
        });
    // Each tool's rows open to its parts. A snapshot keeps only each day's top parts, so the tool's
    // own row is the whole they split: the parts listed fall short of it, and the gap is its Other.
    let opened = |tools: &[ToolDay], mut rows: Vec<Share>| {
        for (r, tool) in rows.iter_mut().zip(tools) {
            let parts = summed(
                days.iter()
                    .flat_map(|d| d.parts.get(&tool.tool).into_iter().flatten()),
            );
            if !parts.is_empty() {
                r.parts = shares(&parts, tool, all.chars, "Other".into());
            }
        }
        rows
    };
    let (top, rest) = tools.split_at(tools.len().min(NAMED));
    let mut rows = opened(
        top,
        shares(top, &all, all.chars, format!("Other ({})", rest.len())),
    );
    if let Some(other) = rows.get_mut(top.len()) {
        other.parts = opened(rest, shares(rest, &total(rest), all.chars, String::new()));
    }
    Split {
        days: days.len(),
        partial: days
            .iter()
            .filter(|d| d.errors > 0 || d.tools.is_empty())
            .count(),
        context,
        per_response: context.checked_div(responses).unwrap_or(0),
        carried_share: ratio(carried, context),
        tools: rows,
        table: None,
    }
}

/// Each name's days added up, the largest first.
fn summed<'a>(rows: impl Iterator<Item = &'a ToolDay>) -> Vec<ToolDay> {
    let mut by: BTreeMap<&str, ToolDay> = BTreeMap::new();
    for r in rows {
        let c = by.entry(&r.tool).or_insert_with(|| ToolDay {
            tool: r.tool.clone(),
            ..Default::default()
        });
        c.calls += r.calls;
        c.chars += r.chars;
        c.carried_tokens += r.carried_tokens;
        c.ms += r.ms;
        c.timed += r.timed;
    }
    let mut out: Vec<ToolDay> = by.into_values().collect();
    out.sort_by(|a, b| b.chars.cmp(&a.chars).then_with(|| a.tool.cmp(&b.tool)));
    out
}

fn total(rows: &[ToolDay]) -> ToolDay {
    rows.iter().fold(ToolDay::default(), |a, r| ToolDay {
        calls: a.calls + r.calls,
        chars: a.chars + r.chars,
        carried_tokens: a.carried_tokens + r.carried_tokens,
        ms: a.ms + r.ms,
        timed: a.timed + r.timed,
        ..a
    })
}

/// Every row of `named`, then what `whole` holds beyond them as `other`; nothing left, no row.
fn shares(named: &[ToolDay], whole: &ToolDay, all_chars: u64, other: String) -> Vec<Share> {
    let shown = total(named);
    let rest = ToolDay {
        tool: other,
        calls: whole.calls.saturating_sub(shown.calls),
        chars: whole.chars.saturating_sub(shown.chars),
        carried_tokens: whole.carried_tokens.saturating_sub(shown.carried_tokens),
        ms: whole.ms.saturating_sub(shown.ms),
        timed: whole.timed.saturating_sub(shown.timed),
        ..Default::default()
    };
    let row = |c: &ToolDay, other| Share {
        tool: c.tool.clone(),
        calls: c.calls,
        chars: c.chars,
        share: ratio(c.chars, all_chars),
        carried_tokens: c.carried_tokens,
        ms: c.ms,
        timed: c.timed,
        other,
        parts: vec![],
        slot: None,
    };
    named
        .iter()
        .map(|c| row(c, false))
        .chain((rest.chars > 0).then(|| row(&rest, true)))
        .collect()
}

fn ratio(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        0.0
    } else {
        part as f64 / whole as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_list_is_one_phrase_and_none_when_empty() {
        let c = |name: &str, n| Count {
            class: name.into(),
            n,
        };
        assert_eq!(
            classes_line(&[c("ShellError", 781), c("Timeout", 2)]),
            "ShellError 781, Timeout 2"
        );
        assert_eq!(classes_line(&[]), crate::reading::NONE);
    }

    const NOW: i64 = 1_800_000_000;

    /// The way `costs::read` gets there: parse the directory, then sum.
    fn read(dir: &std::path::Path, now: i64, errors: &mut Vec<String>) -> Option<Tokens> {
        from_snapshots(&crate::costs::snapshots(dir, 30, errors), now)
    }

    use agent_core::scratch::Scratch;

    fn dir(tag: &str) -> Scratch {
        Scratch::new(&format!("hub-tokens-{tag}"))
    }

    fn stamp(age: i64) -> String {
        chrono::DateTime::from_timestamp(NOW - age, 0)
            .unwrap()
            .to_rfc3339()
    }

    fn day(d: &Scratch, date: &str, age: i64, bash: u64, sed: u64) {
        let doc = serde_json::json!({
            "generated_at": stamp(age),
            "errors": [],
            "totals": {"responses": 10, "context": 1000, "carried_tokens": 150},
            "by_tool": [
                {"tool": "Bash", "calls": 4, "chars": bash, "carried_tokens": 100},
                {"tool": "Read", "calls": 1, "chars": 100, "carried_tokens": 50},
            ],
            "by_command": [{"head": "sed", "calls": 2, "chars": sed, "carried_tokens": 60}],
        });
        std::fs::write(d.0.join(format!("{date}.json")), doc.to_string()).unwrap();
    }

    #[test]
    fn an_empty_or_missing_dir_is_no_section_and_no_error() {
        let d = dir("empty");
        let mut errors = vec![];
        assert_eq!(read(&d.0, NOW, &mut errors), None);
        assert_eq!(read(&d.0.join("none"), NOW, &mut errors), None);
        assert!(errors.is_empty());
    }

    #[test]
    fn the_week_sums_the_days_and_the_day_is_the_newest_alone() {
        let d = dir("sum");
        day(&d, "2027-01-14", 90_000, 300, 100);
        day(&d, "2027-01-15", 3_600, 900, 200);
        let t = read(&d.0, NOW, &mut vec![]).unwrap();
        assert_eq!(t.date, "2027-01-15");
        assert!(!t.stale);
        assert_eq!((t.week.days, t.day.days), (2, 1));
        assert_eq!(t.week.context, 2000);
        assert_eq!(t.week.per_response, 100);
        assert_eq!(t.week.carried_share, 0.15);
        assert_eq!(t.week.tools[0].tool, "Bash");
        assert_eq!(t.week.tools[0].chars, 1200);
        assert_eq!(t.day.tools[0].chars, 900);
    }

    #[test]
    fn only_the_newest_seven_snapshots_count() {
        let d = dir("seven");
        for n in 1..=9 {
            day(&d, &format!("2027-01-{n:02}"), 3_600, 100, 10);
        }
        let t = read(&d.0, NOW, &mut vec![]).unwrap();
        assert_eq!(t.week.days, 7);
        assert_eq!(t.week.context, 7000);
    }

    #[test]
    fn a_night_with_no_snapshot_does_not_stretch_the_week() {
        let d = dir("gap");
        for n in [1, 2, 10, 11, 12] {
            day(&d, &format!("2027-01-{n:02}"), 3_600, 100, 10);
        }
        let t = read(&d.0, NOW, &mut vec![]).unwrap();
        assert_eq!((t.date.as_str(), t.week.days), ("2027-01-12", 3));
    }

    #[test]
    fn a_snapshot_past_the_limit_or_undated_is_stale() {
        let d = dir("stale");
        day(&d, "2027-01-15", STALE_SECS + 1, 100, 10);
        assert!(read(&d.0, NOW, &mut vec![]).unwrap().stale);
        day(&d, "2027-01-15", STALE_SECS, 100, 10);
        assert!(!read(&d.0, NOW, &mut vec![]).unwrap().stale);
        std::fs::write(d.0.join("2027-01-15.json"), "{}").unwrap();
        assert!(read(&d.0, NOW, &mut vec![]).unwrap().stale);
    }

    #[test]
    fn a_broken_file_is_named_and_the_others_still_count() {
        let d = dir("broken");
        day(&d, "2027-01-14", 3_600, 100, 10);
        std::fs::write(d.0.join("2027-01-15.json"), "not json").unwrap();
        let mut errors = vec![];
        let t = read(&d.0, NOW, &mut errors).unwrap();
        assert_eq!(t.date, "2027-01-14");
        assert_eq!(errors, ["tokens: 2027-01-15.json does not parse"]);
    }

    #[test]
    fn a_snapshot_without_by_tool_or_with_errors_counts_as_partial() {
        let d = dir("partial");
        day(&d, "2027-01-13", 3_600, 100, 10);
        std::fs::write(d.0.join("2027-01-14.json"), r#"{"errors":["recall"]}"#).unwrap();
        std::fs::write(d.0.join("2027-01-15.json"), "{}").unwrap();
        let t = read(&d.0, NOW, &mut vec![]).unwrap();
        assert_eq!((t.week.days, t.week.partial), (3, 2));
    }

    #[test]
    fn past_the_slots_tools_fold_into_a_counted_other() {
        let c = |name: &str, chars| ToolDay {
            tool: name.into(),
            calls: 1,
            chars,
            carried_tokens: 2,
            ..Default::default()
        };
        let tools = vec![
            c("Bash", 60),
            c("Read", 20),
            c("Grep", 10),
            c("Glob", 5),
            c("Edit", 3),
            c("Write", 2),
        ];
        let parts = BTreeMap::from([("Edit".to_string(), vec![c(".rs", 2)])]);
        let s = split(&[Snapshot {
            tools,
            parts,
            ..Default::default()
        }]);
        let names: Vec<&str> = s.tools.iter().map(|t| t.tool.as_str()).collect();
        assert_eq!(names, ["Bash", "Read", "Grep", "Glob", "Other (2)"]);
        let other = &s.tools[NAMED];
        assert_eq!((other.calls, other.chars, other.share), (2, 5, 0.05));
        assert_eq!(other.carried_tokens, 4);
        // Other opens to every tool it holds, and each of those opens to its own parts.
        let held: Vec<&str> = other.parts.iter().map(|t| t.tool.as_str()).collect();
        assert_eq!(held, ["Edit", "Write"]);
        let edit: Vec<(&str, u64)> = other.parts[0]
            .parts
            .iter()
            .map(|p| (p.tool.as_str(), p.chars))
            .collect();
        assert_eq!(edit, [(".rs", 2), ("Other", 1)]);
        assert!(other.parts[1].parts.is_empty(), "nothing splits Write");
    }

    #[test]
    fn the_tool_table_finds_a_tool_by_its_parts_and_keeps_each_row_s_slot_under_a_sort() {
        let c = |name: &str, calls, chars| ToolDay {
            tool: name.into(),
            calls,
            chars,
            ..Default::default()
        };
        let tools = vec![c("Bash", 1, 60), c("Read", 9, 20), c("Grep", 5, 10)];
        let parts = BTreeMap::from([("Bash".to_string(), vec![c("sed", 1, 30)])]);
        let view = |q: &str, sort: &str| {
            let mut s = split(&[Snapshot {
                tools: tools.clone(),
                parts: parts.clone(),
                ..Default::default()
            }]);
            s.view(
                Keys {
                    q,
                    sort,
                    dir: "desc",
                    ..Default::default()
                },
                50,
            );
            assert_eq!(s.table.as_ref().unwrap().total, 3);
            s.tools
                .into_iter()
                .map(|t| (t.tool, t.slot))
                .collect::<Vec<_>>()
        };
        let row = |n: &str, i| (n.to_string(), Some(i));
        assert_eq!(
            view("sed", ""),
            [row("Bash", 0)],
            "a word finds a tool by a part"
        );
        assert_eq!(view("tool:grep", ""), [row("Grep", 2)]);
        assert_eq!(
            view("", "calls"),
            [row("Read", 1), row("Grep", 2), row("Bash", 0)],
            "a sort keeps each tool's colour"
        );
    }

    #[test]
    fn the_slowest_tools_narrow_by_word_and_sort_by_their_times() {
        let lf = |tool: &str, p95_ms, total_s| LfTool {
            tool: tool.into(),
            calls: 1,
            p95_ms,
            total_s,
            ..Default::default()
        };
        let view = |q: &str, sort: &str| {
            let mut t = Tokens {
                langfuse: LangfuseView {
                    figures: Some(Langfuse {
                        tools: vec![
                            lf("Bash", 900, 30),
                            lf("Read", 20, 50),
                            lf("Task", 5000, 10),
                        ],
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                ..Default::default()
            };
            let slow = Keys {
                q,
                sort,
                dir: "desc",
                ..Default::default()
            };
            t.view(Keys::default(), slow, 50);
            crate::assert_reads_back(&t);
            assert_eq!(t.langfuse.table.as_ref().unwrap().total, 3);
            let f = t.langfuse.figures.unwrap();
            f.tools.into_iter().map(|x| x.tool).collect::<Vec<_>>()
        };
        assert_eq!(view("task", ""), ["Task"]);
        assert_eq!(view("", "p95"), ["Task", "Bash", "Read"]);
        assert_eq!(view("", "total"), ["Read", "Bash", "Task"]);
    }

    #[test]
    fn bash_opens_to_every_command_named_and_its_other_is_the_rest_of_the_shell() {
        let d = dir("cmd");
        // 1000 chars in all, 900 of them the shell's, 200 of those the one listed head.
        day(&d, "2027-01-15", 3_600, 900, 200);
        let t = read(&d.0, NOW, &mut vec![]).unwrap();
        let c = &t.week.tools[0].parts;
        assert_eq!(c[0].tool, "sed");
        assert_eq!(c[0].share, 0.2);
        assert_eq!((c[1].tool.as_str(), c[1].chars), ("Other", 700));
        assert_eq!((c[1].calls, c[1].carried_tokens), (2, 40));
        assert!(
            t.week.tools[1].parts.is_empty(),
            "a snapshot with no file types opens nothing"
        );
    }

    #[test]
    fn past_four_rows_a_tool_still_names_every_part_the_snapshot_holds() {
        let c = |name: String, chars| ToolDay {
            tool: name,
            calls: 1,
            chars,
            carried_tokens: 0,
            ..Default::default()
        };
        let heads: Vec<ToolDay> = (0..30).map(|i| c(format!("c{i}"), 100 - i)).collect();
        let s = split(&[Snapshot {
            tools: vec![c("Bash".into(), 10_000)],
            parts: BTreeMap::from([("Bash".to_string(), heads)]),
            ..Default::default()
        }]);
        let p = &s.tools[0].parts;
        assert_eq!(p.len(), 31, "all 30 heads, then Other");
        assert_eq!((p[29].tool.as_str(), p[29].other), ("c29", false));
        assert!(p[30].other);
    }

    #[test]
    fn wall_time_sums_over_days_and_a_tool_s_other_holds_the_time_its_parts_do_not() {
        let text = |ms: u64| {
            format!(
                r#"{{"by_tool":[{{"tool":"Bash","calls":4,"chars":100,"carried_tokens":0,"ms":{},"timed":4}}],
                "by_command":[{{"head":"rg","calls":3,"chars":90,"ms":{ms},"timed":3}}]}}"#,
                ms + 500
            )
        };
        let days = [
            crate::costs::snapshot("2027-01-15", &text(1_000)).unwrap(),
            crate::costs::snapshot("2027-01-14", &text(3_000)).unwrap(),
            // before the timing: counted in calls, never in time
            crate::costs::snapshot(
                "2027-01-13",
                r#"{"by_tool":[{"tool":"Bash","calls":4,"chars":100}],
                "by_command":[{"head":"rg","calls":3,"chars":90}]}"#,
            )
            .unwrap(),
        ];
        let s = split(&days);
        let bash = &s.tools[0];
        assert_eq!((bash.calls, bash.ms, bash.timed), (12, 5_000, 8));
        let p: Vec<(&str, u64, u64)> = bash
            .parts
            .iter()
            .map(|p| (p.tool.as_str(), p.ms, p.timed))
            .collect();
        assert_eq!(p, [("rg", 4_000, 6), ("Other", 1_000, 2)]);
    }

    #[test]
    fn a_snapshot_keeps_its_parts_and_reads_back_whole() {
        let text = r#"{"by_tool":[{"tool":"Bash","calls":1,"chars":9,"carried_tokens":2}],
            "by_command":[{"head":"sed","calls":1,"chars":9}],
            "by_tool_filetype":{"Bash":[{"filetype":"code .rs","calls":1,"chars":3}],
                                "Read":[{"filetype":"prose .md","calls":1,"chars":4}]},
            "totals":{"context":5},"errors":["x"]}"#;
        let s = crate::costs::snapshot("2027-01-15", text).unwrap();
        assert_eq!(s.tools[0].chars, 9);
        assert_eq!(
            s.parts["Bash"][0].tool, "sed",
            "Bash splits by command, not file type"
        );
        assert_eq!(s.parts["Read"][0].tool, "prose .md");
        assert_eq!(s.totals.as_ref().unwrap().context, 5);
        assert_eq!(s.errors, 1);
        // The web gets `costs::Board`, which carries no snapshot; the kept read carries them all.
        crate::assert_reads_back(&s);
    }

    #[test]
    fn no_tool_output_divides_by_nothing() {
        let s = split(&[Snapshot::default()]);
        assert_eq!((s.per_response, s.carried_share), (0, 0.0));
        assert!(s.tools.is_empty());
    }

    fn lf_doc() -> serde_json::Value {
        serde_json::json!({
            "tools": [{"tool": "Bash", "calls": 9, "p50_ms": 99, "p95_ms": 17_487, "total_s": 224_341}],
            "tool_errors": {"executions": 100, "errors": 4, "share": 0.04, "truncated": false,
                            "by_class": {"RipgrepTimeoutError": 1, "ShellError": 3}},
            "gateway": {"calls": 20, "errors": 5, "error_share": 0.25, "cost_usd": 3.5, "tokens": 900,
                        "truncated": true, "by_error": {"invalid_key": 5},
                        "by_model": {"a": {"calls": 1, "errors": 0, "cost_usd": 0.1},
                                     "b": {"calls": 2, "errors": 0, "cost_usd": 3.0},
                                     "c": {"calls": 3, "errors": 5, "cost_usd": 0.0},
                                     "d": {"calls": 4, "errors": 0, "cost_usd": 0.4}}}
        })
    }

    #[test]
    fn the_langfuse_section_is_read_with_classes_by_count_and_the_dearest_models() {
        let l = langfuse(&lf_doc()).unwrap();
        assert_eq!(
            (l.tool_executions, l.tool_errors, l.tool_error_share),
            (100, 4, Some(0.04))
        );
        let classes: Vec<&str> = l
            .tool_error_classes
            .iter()
            .map(|c| c.class.as_str())
            .collect();
        assert_eq!(classes, ["ShellError", "RipgrepTimeoutError"]);
        assert_eq!(
            (l.gateway_calls, l.gateway_errors, l.gateway_cost_usd),
            (20, 5, 3.5)
        );
        let models: Vec<&str> = l.gateway_models.iter().map(|m| m.model.as_str()).collect();
        assert_eq!((models, l.gateway_other_models), (vec!["b", "d", "a"], 1));
        assert!(l.truncated);
        assert_eq!(l.tools[0].total_s, 224_341);
    }

    #[test]
    fn a_null_langfuse_is_no_figures_and_the_reader_s_reason_comes_through_in_a_person_s_words() {
        assert_eq!(langfuse(&serde_json::Value::Null), None);
        let d = dir("lf-null");
        day(&d, "2027-01-14", 3_600, 100, 10);
        let doc = serde_json::json!({
            "generated_at": stamp(3_600), "errors": ["recall: x", "langfuse: no key (rbw langfuse-api)"],
            "langfuse": null, "by_tool": [],
        });
        std::fs::write(d.0.join("2027-01-15.json"), doc.to_string()).unwrap();
        let t = read(&d.0, NOW, &mut vec![]).unwrap();
        assert_eq!(t.langfuse.figures, None);
        // the reason, with no vault entry's name on a page
        assert_eq!(
            t.langfuse.why.as_ref().map(Shown::text),
            Some(crate::reading::NO_CREDENTIAL)
        );
    }

    #[test]
    fn the_newest_snapshot_s_langfuse_is_the_one_shown() {
        let d = dir("lf-new");
        let doc =
            serde_json::json!({"generated_at": stamp(3_600), "errors": [], "langfuse": lf_doc()});
        std::fs::write(d.0.join("2027-01-15.json"), doc.to_string()).unwrap();
        day(&d, "2027-01-14", 90_000, 100, 10);
        let t = read(&d.0, NOW, &mut vec![]).unwrap();
        assert_eq!(t.langfuse.figures.unwrap().gateway_calls, 20);
        assert_eq!(t.langfuse.why, None);
    }
}
