//! Sessions' Runners inner tab: one table of the runners that work on their own (agentctl's
//! lanes), by tier, under the legend of what each kind means, from hub-core's `fleet` (the same
//! reader as agent-web's Runners). The sessions are the Sessions inner tab's (controls.rs); the
//! Claude accounts and the token folds are the Costs tab's (coststab.rs, tokens.rs). Named apart
//! from `fleet.rs`, which is the sessions' watch page. One runner's page (`runner_page`) is
//! hub-core's `fleet::runner`, as agent-web's `#sessions/runners/<runner>`.

use hub_core::boards::Due;
use hub_core::fleet::runner::{self, Extras, Runner, Totals};
use hub_core::fleet::who::Who;
use hub_core::fleet::{AskVerdict, Dispatch, Eval, Fleet, Judge, Registry, ASK_FILTERS};
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::{cell, clip_line, len, wrap, Cell, Table};
use crate::fmt::{clock, heading, older, pct, Palette};
use agent_core::fmt::{dur_secs, tokens, usd_opt};
use hub_core::layout::FOLD_ROWS;
use hub_core::shepherd::Card;

/// The rows as shown: the table's query, state and sort applied. j/k step through these and
/// Enter opens the one selected.
pub fn shown<'a>(f: &'a Fleet, t: &DataTable) -> Vec<&'a Who> {
    t.view.apply(&f.who)
}

/// The Runners inner tab: the table of runners, the row j/k picked (`t.sel`) drawn reversed:
/// Enter opens its page. Also the line that row is on, counted past every line above it (the
/// errors, the heading, the legend and the chips, each as wrapped), so the app keeps it in view.
pub fn page(
    f: &Fleet,
    t: &DataTable,
    p: Palette,
    now: i64,
    w: usize,
) -> (Vec<Line<'static>>, Option<usize>) {
    let mut out = vec![];
    for e in &f.errors {
        out.push(clip_line(Line::styled(e.text().to_string(), p.warn()), w));
    }
    let rows = shown(f, t);
    out.push(clip_line(
        heading(
            "RUNNERS",
            format!(
                "  {} of {} rows, {}",
                rows.len(),
                f.who.len(),
                hub_core::costs::spend_badge()
            ),
            p,
        ),
        w,
    ));
    for l in wrap(
        &f.legend.iter().map(|l| l.full()).collect::<Vec<_>>(),
        " | ",
        w,
    ) {
        out.push(clip_line(Line::styled(l, p.dim()), w));
    }
    let unled: Vec<&str> = f.unled.full().split_whitespace().collect();
    for l in wrap(&unled, " ", w) {
        out.push(clip_line(Line::styled(l, p.warn()), w));
    }
    out.extend(wrap_spans(t.status(&f.who, p), w));
    // The table's head is its first line; the selected row is under it.
    let sel = (!rows.is_empty()).then(|| out.len() + 1 + t.sel.min(rows.len() - 1));
    out.extend(who_table(&rows, t, p, now, w, f.who.is_empty()));
    (out, sel)
}

/// The chip line broken between chips so every chip shows in a narrow pane; a chip's own
/// leading gap is dropped where a line starts.
fn wrap_spans(spans: Vec<Span<'static>>, w: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Vec<Span<'static>>> = vec![vec![]];
    let mut used = 0;
    for sp in spans {
        let n = len(&sp.content);
        if used > 0 && used + n > w {
            lines.push(vec![]);
            used = 0;
        }
        let sp = if used == 0 {
            Span::styled(sp.content.trim_start().to_string(), sp.style)
        } else {
            sp
        };
        used += len(&sp.content);
        lines.last_mut().unwrap().push(sp);
    }
    lines
        .into_iter()
        .map(|l| clip_line(Line::from(l), w))
        .collect()
}

/// `Who::COLUMNS` in capitals, in its order: the sort mark is placed by that index.
const WHO_HEADER: [&str; 8] = [
    "KIND", "WHO", "STATE", "COST 24H", "SINCE", "FOR", "DOING", "UNDER",
];

fn who_table(
    rows: &[&Who],
    t: &DataTable,
    p: Palette,
    now: i64,
    w: usize,
    none_at_all: bool,
) -> Vec<Line<'static>> {
    if rows.is_empty() {
        return vec![Line::styled(
            if none_at_all {
                "No runners without a timer in ~/.config/agentctl/agents; scheduled ones are on Schedules."
            } else {
                "No runner matches (/ query, f state, x clears)."
            },
            p.dim(),
        )];
    }
    let cells = rows
        .iter()
        .map(|r| {
            let state = match r.state.as_str() {
                "failed" | "held" => p.bad(),
                "needs you" | "stalled" => p.warn(),
                "working" => p.good(),
                _ => p.dim(),
            };
            vec![
                cell(r.kind.clone(), p.dim()),
                cell(r.who.clone(), p.head()),
                cell(r.state.clone(), state),
                format!(
                    "{}{}",
                    if r.cost_estimated { "~" } else { "" },
                    usd_opt(r.cost_24h)
                )
                .into(),
                r.since
                    .map_or("-".into(), |s| dur_secs((now - s) as f64))
                    .into(),
                r.purpose.full().to_string().into(),
                r.doing.full().to_string().into(),
                cell(r.under.full().to_string(), p.dim()),
            ]
        })
        .collect();
    let mut out = Table {
        header: WHO_HEADER.to_vec(),
        rows: cells,
        // FOR, capped, keeps its place beside WHO; DOING is the flex column and takes the rest.
        keep: vec![1, 0, 2, 3, 5, 6, 4, 7],
        flex: Some(6),
        flexmin: 12,
        right: vec![3, 4],
        cap: vec![(1, 18), (5, 40), (7, 22)],
        mark: t.mark::<Who>(),
        ..Default::default()
    }
    .fit(w, p.head());
    // A re-read can leave fewer rows than the selection until the next key.
    if let Some(l) = out.get_mut(t.sel.min(rows.len() - 1) + 1) {
        l.style = p.sel();
    }
    out
}

/// Sessions' Shepherd inner tab: the pass card (`fleet-shepherd stats`, worded by hub-core's
/// `shepherd::Card`, the words the web tab draws), `fleet-shepherd`'s ledger, who holds the pass
/// lease and when it took it, then each line due with its role, how long it has waited, and
/// whether the last pass left it unhandled. The pass's rundowns are Log's Rundowns.
pub fn shepherd_page(
    d: &Due,
    pass: Option<&Result<Card, String>>,
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let lease = match (&d.lease_holder, d.lease_at) {
        (Some(h), Some(at)) => format!(
            "lease {h}, taken {} ago",
            dur_secs((now - at as i64) as f64)
        ),
        (Some(h), None) => format!("lease {h}"),
        _ => "no pass holds the lease".into(),
    };
    let mut out = pass_card(pass, p, w);
    out.push(clip_line(
        heading("SHEPHERD", format!("  {} due, {lease}", d.due.len()), p),
        w,
    ));
    if d.due.is_empty() {
        out.push(Line::styled("Nothing due.", p.dim()));
    } else {
        let rows = d
            .due
            .iter()
            .map(|l| {
                vec![
                    cell(
                        if l.role.is_empty() {
                            "-".into()
                        } else {
                            l.role.clone()
                        },
                        p.dim(),
                    ),
                    match l.first_seen {
                        0 => "-".into(),
                        t => dur_secs((now - t as i64) as f64).into(),
                    },
                    if l.unhandled {
                        cell(format!("unhandled: {}", l.ledger_line), p.warn())
                    } else {
                        l.ledger_line.clone().into()
                    },
                ]
            })
            .collect();
        out.extend(
            Table {
                header: vec!["ROLE", "WAITING", "LINE"],
                rows,
                keep: vec![2, 0, 1],
                flex: Some(2),
                flexmin: 12,
                right: vec![1],
                cap: vec![(0, 18)],
                ..Default::default()
            }
            .fit(w, p.head()),
        );
    }
    out.push(clip_line(
        Line::styled("The pass's rundowns: Log > Rundowns.", p.dim()),
        w,
    ));
    out
}

/// The pass card's lines: its flags amber, then what runs now, the last verdict and the day's counts.
fn pass_card(pass: Option<&Result<Card, String>>, p: Palette, w: usize) -> Vec<Line<'static>> {
    let c = match pass {
        None => {
            return vec![clip_line(
                Line::styled("Reading fleet-shepherd stats.", p.dim()),
                w,
            )]
        }
        Some(Err(e)) => {
            return vec![clip_line(
                Line::styled(format!("fleet-shepherd stats gave nothing: {e}."), p.warn()),
                w,
            )]
        }
        Some(Ok(c)) => c,
    };
    let mut out = vec![clip_line(heading("PASS", String::new(), p), w)];
    if !c.flags.is_empty() {
        out.push(clip_line(Line::styled(c.flags.join(", "), p.warn()), w));
    }
    if !c.why.is_empty() {
        out.push(clip_line(Line::raw(c.why.clone()), w));
    }
    let now = if c.attach.is_empty() {
        c.now.clone()
    } else {
        format!("{} {}", c.now, c.attach)
    };
    out.push(clip_line(Line::raw(now), w));
    out.push(clip_line(Line::raw(c.last.clone()), w));
    out.push(clip_line(Line::styled(c.totals.clone(), p.dim()), w));
    out.push(Line::raw(""));
    out
}

/// Log's Judges' verdicts section: both judges' counts and their lists, each at most `FOLD_ROWS`;
/// `filter` is one of `ASK_FILTERS`, for the answer judge's.
pub fn verdicts(f: &Fleet, filter: &str, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![dispatch_head(&f.dispatch, p, w)];
    out.extend(dispatch_list(&f.dispatch, p, now, w));
    out.push(Line::raw(""));
    out.push(judge_head(&f.judge, p, w));
    out.extend(judge_list(&f.judge, filter, FOLD_ROWS, p, now, w));
    out
}

fn secs(ms: Option<u64>) -> String {
    ms.map_or("-".into(), |ms| dur_secs(ms as f64 / 1000.0))
}

const PAD: &str = "    ";

/// One runner's registry, as agent-web's expanded row: its role and what the role takes away,
/// model, prompt and its sha, trigger, 24h calls, the newest call's Langfuse trace, and a judge's
/// per-rule table.
fn registry(r: &Registry, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let c = &r.calls;
    let prompt = if r.prompt_path.is_empty() {
        "-".to_string()
    } else {
        let sha = if c.prompt_sha.is_empty() {
            r.eval.as_ref().map_or("", |e| e.prompt_sha.as_str())
        } else {
            &c.prompt_sha
        };
        format!(
            "{} {sha}",
            r.prompt_path.rsplit('/').next().unwrap_or(&r.prompt_path)
        )
    };
    let dash = |s: &str| {
        if s.is_empty() {
            "-".to_string()
        } else {
            s.to_string()
        }
    };
    let mut out = vec![
        Line::from(vec![
            Span::raw(PAD),
            Span::styled(dash(&r.role), p.head()),
            Span::styled(format!("  {}", r.caps.full()), p.dim()),
        ]),
        Line::from(vec![
            Span::raw(PAD),
            Span::styled(
                format!(
                    "model {}  prompt {prompt}  effect {}",
                    dash(&r.model),
                    dash(&r.effect_mode)
                ),
                p.dim(),
            ),
        ]),
        Line::from(vec![
            Span::raw(PAD),
            Span::raw(format!(
                "trigger {} | 24h: {} calls, ",
                r.trigger.full(),
                c.n_24h
            )),
            Span::styled(
                format!("{} errors", c.errors_24h),
                if c.errors_24h > 0 {
                    p.bad()
                } else {
                    Default::default()
                },
            ),
            Span::raw(format!(
                ", {}, {} tokens, p95 {}",
                usd_opt(c.cost_24h),
                tokens(Some(c.tokens_24h as f64)),
                secs(c.p95_ms)
            )),
        ]),
    ];
    if let Some(x) = c.recent.first() {
        out.push(Line::from(vec![
            Span::raw(PAD),
            Span::styled(
                format!(
                    "last call {} {} {}  {}",
                    clock(x.at, now),
                    secs(Some(x.ms)),
                    if x.ok { "ok" } else { "error" },
                    if x.link.is_empty() { &x.id } else { &x.link }
                ),
                if x.ok { p.dim() } else { p.bad() },
            ),
        ]));
    }
    let mut out: Vec<_> = out.into_iter().map(|l| clip_line(l, w)).collect();
    if let Some(e) = &r.eval {
        out.extend(eval(e, p, w));
    }
    out
}

/// A judge's per-rule table from judge-eval, each rule live or not.
fn eval(e: &Eval, p: Palette, w: usize) -> Vec<Line<'static>> {
    if e.rules.is_empty() {
        return vec![clip_line(
            Line::styled(
                format!("{PAD}no verdicts under prompt {}", e.prompt_sha),
                p.dim(),
            ),
            w,
        )];
    }
    // judge-eval gives percents, fmt::pct takes ratios.
    let pct = |x: Option<f64>| pct(x.map(|x| x / 100.0));
    let rows = e
        .rules
        .iter()
        .map(|r| {
            let live = if r.live { "yes" } else { "no" };
            vec![
                cell(r.judge_rule.clone(), Default::default()),
                r.verdicts.to_string().into(),
                r.scored.to_string().into(),
                pct(r.precision).into(),
                pct(r.false_defer_pct).into(),
                cell(live, if r.live { p.good() } else { p.dim() }),
            ]
        })
        .collect();
    Table {
        header: vec!["RULE", "CALLS", "SCORED", "PREC", "FALSE-DEFER", "LIVE"],
        rows,
        keep: vec![0, 5, 3, 4, 1, 2],
        right: vec![1, 2, 3, 4],
        ..Default::default()
    }
    .fit(w.saturating_sub(PAD.len()), p.dim())
    .into_iter()
    .map(|l| {
        let mut spans = vec![Span::raw(PAD)];
        spans.extend(l.spans);
        Line::from(spans)
    })
    .collect()
}

/// A tile label of `vocab::TILES` in lower case, as the web's tile says it, inline in a head line.
fn word(key: &str) -> String {
    hub_core::vocab::tile(key).to_lowercase()
}

fn dispatch_head(d: &Dispatch, p: Palette, w: usize) -> Line<'static> {
    let floor = if d.partial { "+" } else { "" };
    let mut kinds: Vec<&String> = d.counts_7d.keys().chain(d.counts_24h.keys()).collect();
    kinds.sort();
    kinds.dedup();
    let mut counts: Vec<String> = kinds
        .iter()
        .map(|k| {
            format!(
                "{k} {} ({}{floor} in 7d)",
                d.counts_24h.get(*k).unwrap_or(&0),
                d.counts_7d.get(*k).unwrap_or(&0)
            )
        })
        .collect();
    for verb in ["started", "reaped"] {
        counts.push(format!(
            "{} {}",
            word(verb),
            d.log_24h.get(verb).unwrap_or(&0)
        ));
    }
    clip_line(
        heading("DISPATCH JUDGE", format!("  24h: {}", counts.join("  ")), p),
        w,
    )
}

fn dispatch_list(d: &Dispatch, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    if d.recent.is_empty() {
        return vec![Line::styled("No verdicts yet.", p.dim())];
    }
    let mut out = vec![];
    let rows = d
        .recent
        .iter()
        .take(FOLD_ROWS)
        .map(|v| {
            let style = match v.verdict.as_str() {
                "dispatch" => p.good(),
                "failed" => p.bad(),
                _ => p.warn(),
            };
            vec![
                clock(v.ts, now).into(),
                v.project.clone().into(),
                cell(v.verdict.clone(), style),
                v.tier.map_or("-".into(), |t| format!("{t}")).into(),
                match v.clear {
                    None => "-",
                    Some(true) => "yes",
                    Some(false) => "no",
                }
                .into(),
                v.key.clone().into(),
                cell(v.reason.full().to_string(), p.dim()),
            ]
        })
        .collect();
    out.extend(
        Table {
            header: vec![
                "WHEN", "PROJECT", "VERDICT", "TIER", "DEFINED", "ROW", "REASON",
            ],
            rows,
            keep: vec![0, 2, 5, 1, 3, 4],
            flex: Some(6),
            flexmin: 20,
            right: vec![3],
            cap: vec![(1, 20), (5, 50)],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.extend(older(d.recent.len(), FOLD_ROWS, p));
    out
}

/// judge-eval's numbers as it gives them; nothing is recounted here.
fn judge_head(j: &Judge, p: Palette, w: usize) -> Line<'static> {
    let share = j
        .precision
        .map(|x| format!(" ({x}% precision)"))
        .unwrap_or_default();
    let prompt = if j.prompt_sha.is_empty() {
        "none"
    } else {
        j.prompt_sha.as_str()
    };
    clip_line(
        heading(
            "ANSWER JUDGE",
            format!(
                "  prompt {prompt}  {} {}{share}  {} {}  {} {}  {} {}  {} {}",
                word("agree"),
                j.agree,
                word("disagree"),
                j.disagree,
                word("deferred"),
                j.deferred,
                word("pending"),
                j.pending,
                word("unscored"),
                j.unscored
            ),
            p,
        ),
        w,
    )
}

/// judge-eval's percent as it gives it, or "-" with none.
fn share(x: Option<f64>) -> String {
    x.map_or("-".to_string(), |x| format!("{x}%"))
}

/// The answer judge per type and impact level, judge-eval's cells under its current prompt. A
/// live cell's scored count is the answers the human reviewed (AUDITED); silence scores nothing.
fn judge_cells(j: &Judge, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![clip_line(
        Line::styled(
            "  By type and level (self, repo, fleet), under the current prompt:",
            p.dim(),
        ),
        w,
    )];
    if j.cells.is_empty() {
        out.push(clip_line(
            Line::styled(
                format!(
                    "{PAD}no verdicts under prompt {}",
                    if j.prompt_sha.is_empty() {
                        "none"
                    } else {
                        &j.prompt_sha
                    }
                ),
                p.dim(),
            ),
            w,
        ));
        return out;
    }
    let or_dash = |s: &str, none: &str| {
        if s.is_empty() {
            none.to_string()
        } else {
            s.to_string()
        }
    };
    let rows = j
        .cells
        .iter()
        .map(|c| {
            let prec = match (c.precision, c.precision_lo, c.precision_hi) {
                (Some(x), Some(lo), Some(hi)) => format!("{x}% [{lo}-{hi}]"),
                (x, _, _) => share(x),
            };
            vec![
                or_dash(&c.kind, "(no type)").into(),
                or_dash(&c.level, "-").into(),
                c.verdicts.to_string().into(),
                c.scored.to_string().into(),
                prec.into(),
                c.pending.to_string().into(),
                cell(
                    if c.live { "yes" } else { "no" }.to_string(),
                    if c.live { p.good() } else { p.dim() },
                ),
                c.audited.to_string().into(),
                share(c.level_raised_pct).into(),
            ]
        })
        .collect();
    out.extend(
        Table {
            header: vec![
                "TYPE",
                "LEVEL",
                "VERD",
                "SCORED",
                "PREC [95%]",
                "PEND",
                "LIVE",
                "AUDITED",
                "RAISED",
            ],
            rows,
            keep: vec![0, 1, 4, 3, 6, 7, 2, 5, 8],
            right: vec![2, 3, 4, 5, 7, 8],
            ..Default::default()
        }
        .fit(w.saturating_sub(PAD.len()), p.dim())
        .into_iter()
        .map(|l| {
            let mut spans = vec![Span::raw(PAD)];
            spans.extend(l.spans);
            Line::from(spans)
        }),
    );
    out
}

/// The week's line, the filters, then what the judge said on each ask and why, at most `cap`.
fn judge_list(
    j: &Judge,
    filter: &str,
    cap: usize,
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let filters = ASK_FILTERS
        .map(|f| {
            if f == filter {
                format!("[{f}]")
            } else {
                f.to_string()
            }
        })
        .join(" ");
    let mut out = vec![
        clip_line(
            Line::styled(
                format!(
                    "  7d: {} answered, {} would answer, {} right",
                    share(j.week.live_pct),
                    share(j.week.coverage),
                    share(j.week.precision)
                ),
                p.dim(),
            ),
            w,
        ),
        clip_line(Line::styled(format!("  V: {filters}"), p.dim()), w),
    ];
    let shown: Vec<&AskVerdict> = j.verdicts.iter().filter(|v| v.shown(filter)).collect();
    if shown.is_empty() {
        out.push(Line::styled("No verdicts here.", p.dim()));
        return out;
    }
    let rows = shown
        .iter()
        .take(cap)
        .map(|x| {
            let wrong = x.score == "wrong";
            vec![
                x.at.map_or("-".into(), |t| clock(t, now)).into(),
                x.project.clone().into(),
                if x.kind.is_empty() {
                    &x.judge_rule
                } else {
                    &x.kind
                }
                .clone()
                .into(),
                x.state.clone().into(),
                x.question.full().to_string().into(),
                why(x).into(),
                if wrong {
                    cell(x.you.full().to_string(), p.warn())
                } else {
                    x.you.full().to_string().into()
                },
            ]
        })
        .collect();
    out.extend(
        Table {
            header: vec!["WHEN", "PROJECT", "TYPE", "SAID", "QUESTION", "WHY", "YOU"],
            rows,
            keep: vec![0, 3, 6, 2, 1, 4],
            flex: Some(5),
            flexmin: 20,
            cap: vec![(1, 20), (2, 20), (4, 40), (6, 16)],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.extend(older(shown.len(), cap, p));
    out
}

/// `[ ]` and Esc on a runner's page, for its first line.
const PAGE_KEYS: &str = "[ ] runner  Esc all runners";

/// One runner's page (`hub tab 'sessions runners <runner>'`, Enter on a Runners row): summary first, then 14
/// days of runs, its status and activity, 24h and 7d calls, the registry, the lane's extras block
/// (`DETAIL=` in its conf), the conf and, for a lane, its instructions (`judge-eval prompts`), as
/// agent-web's `#sessions/runners/<runner>`. The instructions come last: they run to hundreds of lines.
pub fn runner_page(
    name: &str,
    r: Option<&Result<Runner, String>>,
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let r = match r {
        None => return vec![Line::styled(format!("Reading {name}..."), p.dim())],
        Some(Err(e)) => {
            return vec![
                clip_line(Line::styled(e.clone(), p.warn()), w),
                Line::styled(format!("  {PAGE_KEYS}"), p.dim()),
            ]
        }
        Some(Ok(r)) => r,
    };
    let mut out = runner_summary(r, p, now, w);
    out.extend(runner_runs(r, p, now, w));
    out.extend(runner_status(r, p, now, w));
    out.extend(runner_calls(r, p, w));

    out.push(Line::raw(""));
    out.push(clip_line(heading("REGISTRY", String::new(), p), w));
    out.extend(registry(&r.registry, p, now, w));
    out.extend(extras(&r.extras, p, now, w));

    out.extend(conf(r, p, w));
    out.extend(instructions(r, p, w));
    out
}

/// A runner page's top: its errors, the name and lane, the description, the state line and the status detail.
fn runner_summary(r: &Runner, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![];
    for e in &r.errors {
        out.push(clip_line(Line::styled(e.text().to_string(), p.warn()), w));
    }
    let lane = if r.lane.is_empty() {
        "no lane"
    } else {
        &r.lane
    };
    out.push(clip_line(
        heading(
            &r.runner.to_uppercase(),
            format!("  {lane}  {PAGE_KEYS}"),
            p,
        ),
        w,
    ));
    if !r.description.is_empty() {
        out.push(clip_line(
            Line::styled(format!("  {}", r.description.full()), p.dim()),
            w,
        ));
    }
    out.push(runner_state_line(r, p, now, w));
    if let Some(x) = r.status.get("detail").filter(|x| !x.is_empty()) {
        out.push(clip_line(Line::raw(format!("  status: {x}")), w));
    }
    out
}

/// The runner's state, next run, 14 day run count and 24h calls on one line.
fn runner_state_line(r: &Runner, p: Palette, now: i64, w: usize) -> Line<'static> {
    let state = match r.running_since {
        Some(t) => format!("running since {}", clock(t, now)),
        None if !r.enabled => "off, disabled in its conf".into(),
        None => r.state.clone(),
    };
    let next = r.next.map_or("-".into(), |t| clock(t, now));
    let d = &r.calls.day;
    clip_line(
        Line::from(vec![
            Span::raw(format!(
                "  {state} | next {next} | 14d: {} runs, ",
                r.runs_total
            )),
            Span::styled(
                format!("{} failed", r.failed_total),
                if r.failed_total > 0 {
                    p.bad()
                } else {
                    Default::default()
                },
            ),
            Span::raw(format!(
                " | 24h: {} calls, {} errors, {}",
                d.calls,
                d.errors,
                usd_opt(d.cost)
            )),
        ]),
        w,
    )
}

/// The RUNS section: its heading, the runs per day and the table of the runner's last runs.
fn runner_runs(r: &Runner, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![Line::raw("")];
    out.push(clip_line(
        heading(
            "RUNS",
            format!(
                "  14 days of runs.jsonl; a run's log: {}, h on {}",
                hub_core::layout::bar_label("infra"),
                r.runner
            ),
            p,
        ),
        w,
    ));
    let days: Vec<String> = r
        .days
        .iter()
        .filter(|x| x.runs > 0)
        .map(|x| format!("{} {}/{}", x.day, x.runs, x.failed))
        .collect();
    if !days.is_empty() {
        out.push(clip_line(
            Line::styled(
                format!("  runs/failed by day: {}", days.join("  ")),
                p.dim(),
            ),
            w,
        ));
    }
    if r.runs.is_empty() {
        let call = if r.registry.kind == "call" {
            format!(" ({}; its calls are below)", r.registry.trigger.full())
        } else {
            String::new()
        };
        out.push(Line::styled(format!("  no run in 14 days{call}"), p.dim()));
    } else {
        out.extend(
            Table {
                header: vec!["STARTED", "TOOK", "RESULT", "DETAIL"],
                rows: runner_run_rows(r, p, now),
                keep: vec![0, 2, 1, 3],
                right: vec![1],
                ..Default::default()
            }
            .fit(w, p.head()),
        );
        out.extend(older(r.runs_older as usize, 0, p));
    }
    out
}

/// One table row per run: when it started, how long it took, its result and its detail.
fn runner_run_rows(r: &Runner, p: Palette, now: i64) -> Vec<Vec<Cell>> {
    r.runs
        .iter()
        .map(|j| {
            let style = match (j.ok, j.state) {
                (_, hub_core::jobs::State::Running) => p.warn(),
                (Some(false), _) => p.bad(),
                (Some(true), _) => p.good(),
                (None, _) => p.dim(),
            };
            let result = if j.result.is_empty() {
                match j.state {
                    hub_core::jobs::State::Running => "running",
                    hub_core::jobs::State::Queued => "waiting",
                    hub_core::jobs::State::Done => "done",
                }
                .to_string()
            } else {
                j.result.clone()
            };
            vec![
                j.started.map_or("-".into(), |t| clock(t, now)).into(),
                j.secs.map_or("-".into(), |x| dur_secs(x as f64)).into(),
                cell(result, style),
                cell(j.detail.clone(), p.dim()),
            ]
        })
        .collect()
}

/// The STATUS section: the status file's keys, then the activity log.
fn runner_status(r: &Runner, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![Line::raw("")];
    out.push(clip_line(
        heading("STATUS", "  its status file, then activity.log", p),
        w,
    ));
    if r.status.is_empty() {
        out.push(Line::styled("  No status file.", p.dim()));
    }
    for (k, v) in &r.status {
        let v = match (k.as_str(), v.parse::<i64>()) {
            ("updated" | "next", Ok(t)) => clock(t, now),
            _ => v.clone(),
        };
        out.push(clip_line(Line::raw(format!("  {k:<8} {v}")), w));
    }
    for a in &r.activity {
        let style = match a.ok {
            Some(false) => p.bad(),
            None => p.warn(),
            Some(true) => p.good(),
        };
        out.push(clip_line(
            Line::from(vec![
                Span::raw(format!("  {} ", a.at.map_or("-".into(), |t| clock(t, now)))),
                Span::styled(format!("{} ", a.verdict), style),
                Span::styled(a.text.full().to_string(), p.dim()),
            ]),
            w,
        ));
    }
    out
}

/// The CALLS section: a 24h and a 7d row of calls, errors, tokens, dollars and median latency.
fn runner_calls(r: &Runner, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![Line::raw("")];
    let floor = if r.calls.partial { "+" } else { "" };
    out.push(clip_line(heading("CALLS", "  calls.jsonl", p), w));
    let row = |l: &str, t: &Totals, f: &str| {
        vec![
            l.to_string().into(),
            format!("{}{f}", t.calls).into(),
            cell(
                format!("{}{f}", t.errors),
                if t.errors > 0 {
                    p.bad()
                } else {
                    Default::default()
                },
            ),
            format!("{}{f}", tokens(Some(t.tokens as f64))).into(),
            usd_opt(t.cost).into(),
            secs(t.p50_ms).into(),
        ]
    };
    out.extend(
        Table {
            header: vec!["", "CALLS", "ERRORS", "TOKENS", "$", "P50"],
            rows: vec![
                row("24h", &r.calls.day, ""),
                row("7d", &r.calls.week, floor),
            ],
            keep: vec![0, 1, 2, 4, 3, 5],
            right: vec![1, 2, 3, 4, 5],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out
}

/// The runner's conf as agentctl sources it, one `KEY=value` a line.
fn conf(r: &Runner, p: Palette, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![Line::raw("")];
    out.push(clip_line(
        heading(
            "CONF",
            format!("  ~/.config/agentctl/agents/{}.conf", r.runner),
            p,
        ),
        w,
    ));
    for c in &r.conf {
        out.push(clip_line(
            Line::from(vec![
                Span::raw(format!("  {}=", c.key)),
                Span::styled(c.setting.clone(), p.dim()),
            ]),
            w,
        ));
    }
    out
}

/// A lane's instructions (`judge-eval prompts`) under their heading, each line wrapped to the pane;
/// nothing for any other runner.
fn instructions(r: &Runner, p: Palette, w: usize) -> Vec<Line<'static>> {
    if r.prompt_md.is_empty() {
        return vec![];
    }
    let mut out = vec![
        Line::raw(""),
        clip_line(
            heading(
                "INSTRUCTIONS",
                format!("  judge-eval prompts {}", r.runner),
                p,
            ),
            w,
        ),
    ];
    for l in r.prompt_md.lines() {
        out.extend(crate::projtab::wrapped(
            "  ",
            l,
            ratatui::style::Style::default(),
            p,
            w,
        ));
    }
    out
}

/// The lane's extras block, as `DETAIL=` in the runner's conf picks it.
fn extras(x: &Extras, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![Line::raw("")];
    match x {
        Extras::None => return vec![],
        Extras::DispatchVerdicts { dispatch } => {
            out.push(dispatch_head(dispatch, p, w));
            out.extend(dispatch_list(dispatch, p, now, w));
        }
        Extras::AskJudge { judge } => {
            out.push(judge_head(judge, p, w));
            out.extend(judge_cells(judge, p, w));
            out.extend(judge_list(
                judge,
                ASK_FILTERS[0],
                runner::PAGE_ROWS,
                p,
                now,
                w,
            ));
        }
        Extras::Ingest {
            counts_7d,
            steps,
            partial,
        } => {
            let floor = if *partial { "+" } else { "" };
            let counts: Vec<String> = counts_7d
                .iter()
                .map(|(k, n)| format!("{k} {n}{floor}"))
                .collect();
            out.push(clip_line(
                heading("INTAKE", format!("  7d: {}", counts.join("  ")), p),
                w,
            ));
            if steps.is_empty() {
                out.push(Line::styled("  No intake step in 7 days.", p.dim()));
            }
            for t in steps {
                let at = hub_core::fleet::ts(&t.ts).map_or("-".into(), |x| clock(x, now));
                let to = if t.to.is_empty() {
                    String::new()
                } else {
                    format!(" -> {}", t.to)
                };
                out.push(clip_line(
                    Line::from(vec![
                        Span::raw(format!("  {at} {} ", t.verb)),
                        Span::styled(format!("{}{to} ", t.from), p.dim()),
                        Span::raw(t.text.full().to_string()),
                    ]),
                    w,
                ));
            }
        }
        // Every watch with what it checks, where and what to do is Alerts' Watches; here only
        // the count and the way there; `tripped` is hub-core's (runner::tripped).
        Extras::SentinelWatches { watches, tripped } => {
            let trip = *tripped;
            let alerts = hub_core::layout::bar_label("alerts");
            out.push(clip_line(
                heading(
                    "WATCHES",
                    format!(
                        "  {} watches, {trip} tripped: {alerts}, Watches",
                        watches.len()
                    ),
                    p,
                ),
                w,
            ));
        }
    }
    out
}

/// The rule behind the call, the quote that decided it, then the judge's reason.
fn why(x: &AskVerdict) -> String {
    let rule = if x.judge_rule.is_empty() || x.judge_rule == x.kind {
        String::new()
    } else {
        format!("{}: ", x.judge_rule)
    };
    if x.evidence.is_empty() {
        format!("{rule}{}", x.reason.full())
    } else {
        format!("{rule}\"{}\" {}", x.evidence.full(), x.reason.full())
    }
}

#[cfg(test)]
pub mod tests;
