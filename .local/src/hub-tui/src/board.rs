//! The Prometheus pages of `hub` (Home's infra body, CI, Machines), laid out from one
//! `hub_core::infra::Infra` answer. It judges nothing: statuses are `cc:*` rules and rows are the
//! machines, pools and CI rows `hub_core` builds once for both surfaces (`infratables` draws
//! them), so it cannot disagree with Grafana or agent-web's Infra tab.

use hub_core::infra::Infra;
use ratatui::text::{Line, Span};

use crate::fit::{clip_line, wrap};
use crate::fmt::Palette;
use crate::infratables::InfraTables;

pub struct Board<'a> {
    infra: &'a Infra,
    p: Palette,
}

impl<'a> Board<'a> {
    pub fn new(infra: &'a Infra, p: Palette) -> Board<'a> {
        Board { infra, p }
    }

    /// The CI pool in units (`hub_core::jobpods::Units`): its total, a bar of the share taken
    /// with taken, free and real use, and the TAKEN BY rows, the words and cells as hub-core
    /// fills them. Nothing with no CI node read: the head then prints no units.
    pub fn ci_pool(&self, w: usize) -> Vec<Line<'static>> {
        let Some(u) = &self.infra.ci.glance.units else {
            return vec![];
        };
        const BAR: usize = 28;
        let share = (u.share() * 100.0).round() as u32;
        let (on, off) = crate::fmt::bar(Some(share), None, BAR);
        let mut out = vec![
            Line::styled(u.head.full().to_string(), self.p.head()),
            Line::raw(format!("[{on}{off}] {}", u.line)),
        ];
        let rows: Vec<&[String]> = u.rows.iter().map(Vec::as_slice).collect();
        for (i, l) in aligned(&u.columns, &rows, "").into_iter().enumerate() {
            out.push(match i {
                0 => Line::styled(l, self.p.dim()),
                _ => Line::raw(l),
            });
        }
        out.into_iter().map(|l| clip_line(l, w)).collect()
    }

    /// The Runners head: slots, busy and the queue (`hub_core::ci`), the CI runs that went red
    /// in the last day (`failed`, the runs read's `Counts::recent_red`, none before it lands; the
    /// red runs are Runs' red chip), and a red line per kind of job no online runner can take,
    /// naming the missing label.
    pub fn ci_head(&self, failed: Option<usize>, w: usize) -> Vec<Line<'static>> {
        let ci = &self.infra.ci;
        // The red and green chips lead the head: it is long (runs, drain, CPU, units) and a clip
        // at the terminal's edge must cost its tail, never the failed runs.
        let mut head = vec![Span::styled("CI RUNNERS", self.p.head())];
        if let Some(n) = failed.filter(|n| *n > 0) {
            head.push(Span::styled(
                format!("  failed 24h {n} (Runs, red)"),
                self.p.bad(),
            ));
        } else if failed.is_some()
            && ci.glance.busy + ci.glance.queued == 0
            && ci.local.as_ref().is_some_and(|c| c.n == Some(0))
        {
            head.push(Span::styled(
                "  green: nothing waiting or failed in 24h",
                self.p.good(),
            ));
        }
        head.push(Span::raw(format!("  {}", ci.glance.head)));
        let mut out = vec![clip_line(Line::from(head), w)];
        for line in &ci.red {
            out.push(clip_line(
                Line::styled(format!("! {line}"), self.p.bad()),
                w,
            ));
        }
        out
    }
}

/// A section of the Infra page: its `hub_core::layout` name and its lines.
pub type Section = (&'static str, Vec<Line<'static>>);

/// The Infra page as named sections, less runs, pipelines, tests and jobs, which the app draws
/// from its own reads; the app shows them by inner tab in `hub_core::layout` order, and
/// `inner` is the one shown, whose table has the keys (`infratables`). What is red is the
/// Alerts tab's (`hub_core::alerts`); here the headline numbers lead the machines, then what
/// runs, waits and failed locally. `failed` is the Runners head's (`Board::ci_head`). A failed
/// read is one section with the error and nothing else: a board never leaves the last (maybe
/// green) numbers up.
pub fn infra(
    infra: &Infra,
    p: Palette,
    now: i64,
    w: usize,
    tables: &InfraTables,
    inner: &str,
    failed: Option<usize>,
) -> Vec<Section> {
    if !infra.ok {
        return vec![(
            "machines",
            vec![
                Line::from(vec![
                    Span::styled(" QUERY FAILED ", p.status(Some(2.0)).0),
                    Span::raw(format!(
                        " {}",
                        infra
                            .error
                            .as_ref().map(|e| e.full())
                            .unwrap_or("Prometheus did not answer")
                    )),
                ]),
                Line::raw(""),
                Line::styled(
                    format!(
                        "Nothing is shown rather than old numbers. Retrying every {}s; r retries now.",
                        crate::app::PROM_REFRESH.as_secs()
                    ),
                    p.dim(),
                ),
            ],
        )];
    }
    let b = Board::new(infra, p);
    let blank = || Line::raw("");
    let table = |name| tables.draw(infra, name, inner, p, w);
    let mut ci = b.ci_head(failed, w);
    ci.push(blank());
    ci.extend(pool(&b, w));
    ci.extend(crate::infratables::ci_machines(infra, p, w));
    ci.push(blank());
    ci.extend(table("runners"));
    let mut sections = machines(tables, inner, infra, now, p, w);
    sections.extend([("ci", ci), ("local", local_line(infra, p))]);
    sections
        .into_iter()
        .map(|(n, ls)| (n, ls.into_iter().map(|l| clip_line(l, w)).collect()))
        .collect()
}

/// The sections `hub_core::infra::page` describes (Machines, Job kinds and Waiting), each table under its
/// own view, the one with the table keys marked with its query and its picked row.
fn machines(
    tables: &InfraTables,
    inner: &str,
    infra: &Infra,
    now: i64,
    p: Palette,
    w: usize,
) -> Vec<Section> {
    use hub_core::infra::page::{self, Opts};
    use hub_core::table::View;
    let view = |name| {
        InfraTables::index(name).map_or_else(View::default, |i| tables.views[i].view.clone())
    };
    let o = Opts {
        space: view("space"),
        machines: view("machines"),
        pools: view("pools"),
        queued: view("queued"),
    };
    let keyed = tables.focus(inner).and_then(|i| {
        let id = InfraTables::id(i)?;
        let more = InfraTables::on(inner).len() > 1;
        Some((id, i, more))
    });
    let keys = match keyed {
        Some((_, _, true)) => "[/ f s S x, c next table]",
        _ => "[/ f s S x]",
    };
    let open = |_: &str| true;
    let draw = crate::pagedraw::Draw {
        p,
        w,
        open: &open,
        typing: None,
        fold: hub_core::layout::FOLD_ROWS,
        cursor: keyed
            .filter(|_| InfraTables::picks(inner))
            .map(|(id, i, _)| (id, tables.views[i].sel)),
        keyed: keyed.map(|(id, i, _)| crate::pagedraw::Keyed {
            id,
            typing: tables.views[i].typing.as_deref(),
            keys,
        }),
        at: Default::default(),
    };
    page::page_of(infra, &o, now, &page::SECTIONS)
        .iter()
        .map(|s| {
            let mut out = vec![];
            draw.section(s, &mut out);
            // The page puts its own blank line between sections.
            if out.last().is_some_and(|l| l.width() == 0) {
                out.pop();
            }
            (s.id, out)
        })
        .collect()
}

/// Infra's Providers (`hub_core::providers`): the head with every open incident under it, then
/// one aligned row a provider, problems first. Not read yet, or provider-status not answering,
/// says so and draws no rows, so a missing answer never reads as all clear.
pub fn providers(
    pr: Option<&hub_core::providers::Providers>,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let Some(pr) = pr else {
        return vec![Line::styled(
            "PROVIDERS  reading provider-status...",
            p.dim(),
        )];
    };
    // The count is hub-core's `open`, the one agent-web's head and the waybar chip read.
    let head = match pr.open().len() {
        0 => "PROVIDERS".to_string(),
        n => format!("PROVIDERS  {n}"),
    };
    let mut out = vec![Line::styled(head, p.hue(pr.level()).patch(p.head()))];
    for l in wrap(&pr.says(), "; ", w.saturating_sub(2)) {
        out.push(Line::styled(format!("! {l}"), p.hue(pr.level())));
    }
    // No rows: its `says` line is the whole answer, never an empty table.
    if !pr.rows.is_empty() {
        out.extend(provider_rows(&pr.rows, p, w));
    }
    out.into_iter().map(|l| clip_line(l, w)).collect()
}

/// The providers on the shared table (`fit::Table`): each row in its level's hue, `-` for no
/// incident; the incident column takes the room left and the state drops last.
fn provider_rows(
    rows: &[hub_core::providers::Provider],
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    use crate::fit::{cell, Table};
    let cells = rows
        .iter()
        .map(|r| {
            let incident = match hub_core::table::Row::val(r, "incident") {
                hub_core::table::Val::Text(t) if !t.is_empty() => t,
                _ => "-".into(),
            };
            let st = p.hue(r.level());
            vec![
                cell(r.provider.clone(), st),
                cell(r.state.clone(), st),
                cell(incident, st),
            ]
        })
        .collect();
    Table {
        header: vec!["provider", "state", "incident"],
        rows: cells,
        keep: vec![0, 1, 2],
        flex: Some(2),
        ..Default::default()
    }
    .fit(w, p.dim())
}

/// Runners' Local Unity: one count line served by `hub_core::jobs::unity_failed_line`, whose
/// table is Jobs' `hub_core::jobs::UNITY_FAILED` view (`hub --tab infra --q 'jobs <that>'`). A read that has not landed says so, never zero.
fn local_line(infra: &Infra, p: Palette) -> Vec<Line<'static>> {
    let line = infra.ci.local.clone().unwrap_or_else(|| {
        hub_core::count_line::CountLine::unread(
            "Local Unity",
            hub_core::links::Link::to(
                hub_core::links::Kind::JobsView,
                hub_core::jobs::UNITY_FAILED,
            ),
        )
    });
    let to = line.link.tab_args().map_or(String::new(), |(t, a)| {
        format!("  (hub --tab {t} --q '{a}')")
    });
    vec![Line::from(vec![
        Span::styled(line.says().to_string(), p.hue(line.level)),
        Span::styled(to, p.dim()),
    ])]
}

/// A header and its rows of cells as text lines, each column as wide as its widest cell: the
/// first left after `indent`, the rest right two spaces apart; a short row draws its cells and
/// no more. Space and CI POOL draw with it.
fn aligned(columns: &[&str], rows: &[&[String]], indent: &str) -> Vec<String> {
    let cols: Vec<usize> = (0..columns.len())
        .map(|i| {
            rows.iter()
                .map(|r| r.get(i).map_or(0, String::len))
                .chain([columns[i].len()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: Vec<&str>| {
        let mut s = String::new();
        for (i, c) in cells.iter().enumerate() {
            match i {
                0 => s += &format!("{indent}{c:<w$}", w = cols[i]),
                _ => s += &format!("  {c:>w$}", w = cols[i]),
            }
        }
        s
    };
    std::iter::once(line(columns.to_vec()))
        .chain(
            rows.iter()
                .map(|r| line(r.iter().map(String::as_str).collect())),
        )
        .collect()
}

/// The CI pool block and a blank line after it, or nothing with no pool read.
fn pool(b: &Board, w: usize) -> Vec<Line<'static>> {
    let mut out = b.ci_pool(w);
    if !out.is_empty() {
        out.push(Line::raw(""));
    }
    out
}

/// The CI head, the pool in units, one row per CI machine, and the waiting queue by workflow,
/// plain: what `hub ci` prints. `pods` adds the per-pod runner rows after them (`hub ci --pods`).
pub fn ci_runners(infra: &Infra, p: Palette, w: usize, pods: bool) -> Vec<Line<'static>> {
    let t = InfraTables {
        pods,
        ..Default::default()
    };
    let b = Board::new(infra, p);
    let mut out = b.ci_head(None, w);
    out.push(Line::raw(""));
    out.extend(pool(&b, w));
    out.extend(crate::infratables::ci_machines(infra, p, w));
    out.push(Line::raw(""));
    let waiting = hub_core::infra::page::queued_table(
        &infra.ci.queue,
        &hub_core::table::View::default(),
        "Waiting for a runner",
    );
    out.extend(
        crate::pagedraw::Draw::plain(p, w).parts_lines(&[hub_core::view::Part::table(waiting)]),
    );
    if pods {
        out.push(Line::raw(""));
        out.extend(t.draw(infra, "runners", "", p, w));
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    //! The bash board's bats suite (command_center.bats), ported onto the same fixture data.
    use super::*;
    use crate::fit::plain;
    use hub_core::prom::Series;
    use serde_json::{json, Value};
    use std::collections::HashMap;

    fn series(rows: Vec<(Value, &str)>) -> Vec<Series> {
        let res: Vec<Value> = rows
            .into_iter()
            .map(|(m, v)| json!({"metric": m, "value": [0, v]}))
            .collect();
        hub_core::prom::flatten(&json!({"status": "success", "data": {"result": res}})).unwrap()
    }

    fn runner(
        host: &str,
        name: &str,
        state: &str,
        v: &'static str,
        kw: Value,
    ) -> (Value, &'static str) {
        let mut m = json!({"host": host, "name": name, "state": state});
        for (k, x) in kw.as_object().unwrap() {
            m[k] = x.clone();
        }
        (m, v)
    }

    /// Each busy runner runs a job of its kind (`ci_runner_job`): unity unless the fixture
    /// names another pool.
    fn kind_each(i: &mut Infra) {
        let mut rows = i.get("runners").to_vec();
        for s in &mut rows {
            s.labels
                .entry("pool".into())
                .or_insert_with(|| "unity".into());
        }
        let kinds = rows
            .iter()
            .filter(|s| s.label("state") == "running")
            .map(|s| Series {
                labels: [("runner", s.label("name")), ("kind", s.label("pool"))]
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                value: Some(1.0),
                points: vec![],
            })
            .collect();
        i.instant.insert("job_kind", kinds);
    }

    /// A pool's finished-job series: the day's count, pass ratio and usual run time, and for
    /// unity alone the 1h and 5h counts (the others read -, never 0). None finished, none drawn.
    fn pool_day<'a>(
        pool: &'a str,
        done: Option<&'a str>,
        ratio: &'a str,
        usual: &'a str,
    ) -> Vec<(Value, &'a str)> {
        let row = |name: &str, v| (json!({"__name__": name, "pool": pool}), v);
        let windows = [("cc:pool_done_1h", "2"), ("cc:pool_done_5h", "9")];
        let mut out: Vec<_> = windows
            .iter()
            .filter(|_| pool == "unity")
            .map(|&(n, v)| row(n, v))
            .collect();
        if let Some(d) = done {
            out.extend([
                row("cc:pool_done_24h", d),
                row("cc:pool_pass_ratio_24h", ratio),
                row("cc:pool_run_seconds_24h", usual),
            ]);
        }
        out
    }

    /// The bats fixture: razer-laptop with four unity runners (three busy), an offline
    /// mac-mini, a queue for #412, a stuck run, and a day of failed local gates.
    pub(crate) fn fixture() -> Infra {
        let mut cc = vec![
            (json!({"__name__": "cc:overall_status"}), "2"),
            (
                json!({"__name__": "cc:domain_status", "domain": "k3s"}),
                "0",
            ),
            (
                json!({"__name__": "cc:domain_status", "domain": "llm"}),
                "2",
            ),
            (json!({"__name__": "cc:k3s_nodes_ready"}), "8"),
            (json!({"__name__": "cc:k3s_nodes_total"}), "8"),
            (json!({"__name__": "cc:asks_open"}), "0"),
        ];
        for (n, v) in [
            ("cc:host_cpu_busy_ratio", "0.91"),
            ("cc:host_cpu_busy_ratio:avg6h", "0.31"),
            ("cc:host_load1", "9.84"),
            ("cc:host_cores", "16"),
            ("cc:host_mem_used_ratio", "0.6"),
            ("cc:host_temp_c", "84.2"),
        ] {
            cc.push((json!({"__name__": n, "host": "razer-laptop"}), v));
        }
        cc.push((
            json!({"__name__": "cc:host_cpu_busy_ratio", "host": "mac-mini"}),
            "0.03",
        ));
        // windows has slots and nothing waiting: it must read 0, never vanish; and no
        // finished series, so DONE, USUAL and PASS read -, never 0.
        for (pool, slots, busy, waiting, oldest, done, ratio, usual) in [
            (
                "unity",
                "4",
                "3",
                "3",
                Some("8880"),
                Some("72"),
                "0.24",
                "1260",
            ),
            ("light", "2", "0", "1", Some("60"), Some("40"), "0.8", "120"),
            ("windows", "1", "0", "0", None, None, "", ""),
        ] {
            cc.push((json!({"__name__": "cc:pool_slots", "pool": pool}), slots));
            cc.push((json!({"__name__": "cc:pool_busy", "pool": pool}), busy));
            cc.push((
                json!({"__name__": "cc:pool_waiting", "pool": pool}),
                waiting,
            ));
            if let Some(o) = oldest {
                cc.push((
                    json!({"__name__": "cc:pool_oldest_wait_seconds", "pool": pool}),
                    o,
                ));
            }
            cc.extend(pool_day(pool, done, ratio, usual));
        }
        let runners = vec![
            runner(
                "razer-laptop",
                "razer-1",
                "running",
                "2160",
                json!({"repo": "unity-core-playground", "pr": "412",
                "branch": "feat/apociseum-third", "job_name": "PlayMode 2", "workflow": "Tests", "title": "Apociseum third arena"}),
            ),
            runner(
                "razer-laptop",
                "razer-2",
                "running",
                "300",
                json!({"repo": "platform", "branch": "develop",
                "job_name": "E2E", "workflow": "E2E", "title": "E2E"}),
            ),
            runner("razer-laptop", "razer-3", "idle", "0", json!({})),
            runner(
                "razer-laptop",
                "razer-4",
                "running",
                "5580",
                json!({"repo": "unity-core-playground", "pr": "1110",
                "branch": "feat/automatch-phase", "job_name": "PlayMode 4", "workflow": "Tests", "title": "Tests"}),
            ),
            runner(
                "mac-mini",
                "mini-1",
                "offline",
                "0",
                json!({"pool": "macos"}),
            ),
        ];
        let mut waiting: Vec<(Value, &str)> = ["600", "8880", "120"]
            .into_iter()
            .map(|v| (json!({"pool": "unity", "repo": "unity-core-playground", "pr": "412", "stuck": "false",
                "branch": "feat/apociseum-third"}), v))
            .collect();
        waiting.push((
            json!({"pool": "light", "repo": "platform", "branch": "develop", "stuck": "false"}),
            "60",
        ));
        // A run queued 45 days with no jobs: DOWN's, and never the queue's age.
        waiting.push((
            json!({"pool": "other", "repo": "platform", "branch": "develop", "stuck": "true"}),
            "3949200",
        ));
        let mut i = Infra {
            ok: true,
            ..Default::default()
        };
        i.instant.insert("cc", series(cc));
        i.instant.insert("runners", series(runners));
        kind_each(&mut i);
        i.instant.insert("waiting", series(waiting));
        i.instant.insert("api", series(vec![(json!({}), "1")]));
        i.instant
            .insert("exporter_up", series(vec![(json!({}), "1")]));
        i.instant.insert("gates", vec![]);
        i.instant.insert(
            "red",
            series(vec![(json!({"item": "watch gateway-errors"}), "1")]),
        );
        i
    }

    /// The cluster: razer-laptop a CI node of 4 cores and 16G with two light job pods on it,
    /// booking 2.5 cores and 1.0G.
    fn with_pods(i: &mut Infra) {
        let (mut pods, mut req) = (vec![], vec![]);
        for name in ["arc-org-light-runner-a1", "arc-org-light-runner-b2"] {
            pods.push((
                json!({"pod": name, "node": "razer-laptop", "phase": "Running",
                "created_by_kind": "EphemeralRunner", "created_by_name": name}),
                "1",
            ));
            req.push((json!({"pod": name, "resource": "cpu"}), "1.25"));
            req.push((json!({"pod": name, "resource": "memory"}), "536870912"));
        }
        i.instant.insert("job_pods", series(pods));
        i.instant.insert("job_requests", series(req));
        let a = |r: &str, v: &'static str| (json!({"node": "razer-laptop", "resource": r}), v);
        i.instant.insert(
            "ci_alloc",
            series(vec![a("cpu", "4"), a("memory", "17179869184")]),
        );
    }

    /// Two gates on the workstation, one on a branch with a PR in the queue (#412).
    pub(crate) fn with_gates(i: &mut Infra) {
        let g = |wt: &str, br: &str, plat: &str, repo: &str, v: &'static str| {
            (
                json!({"__name__": "cc:host_local_gate", "host": "workstation", "worktree": wt,
                "branch": br, "platform": plat, "repo": repo}),
                v,
            )
        };
        i.instant.insert(
            "gates",
            series(vec![
                g(
                    "unity-core-playground-agent-7",
                    "feat/apociseum-third",
                    "PlayMode",
                    "unity-core-playground",
                    "2160",
                ),
                g(
                    "unity-core-playground-agent-9",
                    "fix/x",
                    "EditMode",
                    "",
                    "45",
                ),
            ]),
        );
    }

    /// The workstation's ledger says 14 local runs done at 50%.
    fn with_local_ledger(i: &mut Infra) {
        let cc = i.instant.get_mut("cc").unwrap();
        for (n, v) in [
            ("cc:host_local_done_24h", "14"),
            ("cc:host_local_pass_ratio_24h", "0.5"),
        ] {
            cc.extend(series(vec![(
                json!({"__name__": n, "host": "workstation"}),
                v,
            )]));
        }
    }

    /// The runs read's red runs of the last day, for the Runners head (`Board::ci_head`).
    const FAILED: Option<usize> = Some(2);

    /// The fixture with its CI join built, as `gather` leaves it.
    pub(crate) fn built(i: &Infra) -> Infra {
        let mut j = i.clone();
        j.derive();
        j
    }

    /// The whole Infra page as plain text, every pod row drawn.
    fn text(i: &Infra, w: usize) -> String {
        infra(
            &built(i),
            Palette { no_color: true },
            0,
            w,
            &InfraTables {
                pods: true,
                ..Default::default()
            },
            "",
            FAILED,
        )
        .into_iter()
        .flat_map(|(_, ls)| ls)
        .map(|l| plain(&l))
        .collect::<Vec<_>>()
        .join("\n")
    }
    fn squash(s: &str) -> String {
        agent_core::lines::one_line(s)
    }
    /// A line whose words, blanks squashed, are exactly these.
    fn has_line(out: &str, want: &str) -> bool {
        out.lines().any(|l| squash(l) == want)
    }
    fn has(out: &str, want: &str) -> bool {
        squash(out).contains(&squash(want))
    }
    fn assert_line(out: &str, want: &str) {
        assert!(has_line(out, want), "no line {want:?} in:\n{out}");
    }

    /// The Local Unity count of a ledger read with no failed gate in it.
    fn no_local_failures() -> hub_core::count_line::CountLine {
        hub_core::count_line::CountLine::new(
            "Local Unity: 0 failed in 24h",
            0,
            hub_core::vocab::Level::Ok,
            hub_core::links::Link::to(
                hub_core::links::Kind::JobsView,
                hub_core::jobs::UNITY_FAILED,
            ),
        )
    }

    /// The whole Infra page's styled lines at 160 columns.
    fn all_lines(i: &Infra, p: Palette) -> Vec<Line<'static>> {
        let t = InfraTables {
            pods: true,
            ..Default::default()
        };
        infra(&built(i), p, 0, 160, &t, "", FAILED)
            .into_iter()
            .flat_map(|s| s.1)
            .collect()
    }
    /// One Infra section (`hub_core::layout` name) as plain text.
    fn tab(i: &Infra, name: &str, w: usize) -> String {
        infra(
            &built(i),
            Palette { no_color: true },
            0,
            w,
            &InfraTables::default(),
            "",
            FAILED,
        )
        .into_iter()
        .find(|s| s.0 == name)
        .map(|(_, ls)| ls.iter().map(plain).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
    }

    /// One Infra section with the per-pod rows expanded (`e`).
    fn tab_pods(i: &Infra, name: &str, w: usize) -> String {
        infra(
            &built(i),
            Palette { no_color: true },
            0,
            w,
            &InfraTables {
                pods: true,
                ..Default::default()
            },
            "",
            FAILED,
        )
        .into_iter()
        .find(|s| s.0 == name)
        .map(|(_, ls)| ls.iter().map(plain).collect::<Vec<_>>().join("\n"))
        .unwrap_or_default()
    }

    /// aws-burst-1 in the cloud with one of two unity runners busy, and 3 jobs on GitHub's own.
    fn with_cloud(i: &mut Infra, hosted: &'static str) {
        let r = i.instant.get_mut("runners").unwrap();
        r.extend(series(vec![
            runner(
                "aws-burst-1",
                "aws-1",
                "running",
                "120",
                json!({"site": "cloud", "repo": "unity-core-playground", "pr": "9", "job_name": "EditMode"}),
            ),
            runner("aws-burst-1", "aws-2", "idle", "0", json!({"site": "cloud"})),
        ]));
        kind_each(i);
        i.instant.insert(
            "hosted",
            series(vec![(json!({"repo": "platform", "pool": "light"}), hosted)]),
        );
    }

    #[test]
    fn the_ci_runners_section_leads_with_one_row_per_machine_and_folds_the_pod_rows() {
        let i = fixture();
        let ci = tab(&i, "ci", 260);
        assert!(
            ci.starts_with("CI RUNNERS  failed 24h 2 (Runs, red)  3 running, 4 queued (oldest 2h28m), drain - (1h rate unread for light), 4/5 runners up, 2 done 1h, 9 done 5h, 112 done 24h, 44% passed\n\nCI MACHINES  all 1  busy 1\nMACHINE"),
            "{ci}"
        );
        // One row for the machine, its jobs by kind; the pod rows stay folded behind `e`.
        assert!(
            has(
                &ci,
                "razer-laptop up 4 3 75% 91% - 3 [unity] unity-core-playground x2, [unity] platform"
            ),
            "{ci}"
        );
        // No CI node read: no pool block, and the head names no units.
        assert!(!ci.contains("CI POOL"), "{ci}");
        assert_line(&ci, "RUNNERS 3 jobs running, one per pod: e shows each");
        assert!(!has(&ci, "PlayMode 4"), "{ci}");
        let ci = tab_pods(&i, "ci", 160);
        assert!(ci.contains("RUNNERS  all 3  busy 3  late 1\nHOST"), "{ci}");
        // A late job carries the bang; each slot names its pool, job and ref.
        assert_line(
            &ci,
            "razer-laptop 4 busy unity 1h33m! - PlayMode 4 unity-core-playground#1110",
        );
        assert_line(
            &ci,
            "razer-laptop 1 busy unity 36m - PlayMode 2 unity-core-playground#412",
        );
        // No PR shows the branch; a runner with no job has no row.
        assert_line(&ci, "razer-laptop 2 busy unity 5m - E2E develop");
        assert!(!has(&ci, "razer-laptop 3 idle"), "{ci}");
        assert!(!has(&ci, "mac-mini 1 off"), "{ci}");
        // The queue, its own section, names each job's wait, what it needs and who can take it.
        assert_line(
            &tab(&i, "waiting", 160),
            "job pool ref n wait needs can run on starts",
        );
    }

    #[test]
    fn infra_draws_each_layout_section_and_ci_runners_leads_with_its_counts() {
        let i = fixture();
        let names: Vec<_> = infra(
            &i,
            Palette { no_color: true },
            0,
            160,
            &InfraTables::default(),
            "",
            FAILED,
        )
        .into_iter()
        .map(|s| s.0)
        .collect();
        // Jobs, Runs, Tests and Providers are the app's, drawn from their own reads.
        let mut names = names;
        names.sort_unstable();
        let mut want: Vec<_> = hub_core::layout::resolve("infra")
            .unwrap()
            .sections
            .iter()
            .copied()
            .filter(|s| {
                ![
                    "jobs",
                    "runs",
                    "pipelines",
                    "tests",
                    "quarantine",
                    "providers",
                ]
                .contains(s)
            })
            .collect();
        want.sort_unstable();
        assert_eq!(names, want);
        let ci = tab(&i, "ci", 160);
        assert!(
            ci.starts_with("CI RUNNERS  failed 24h 2 (Runs, red)  3 running, 4 queued"),
            "{ci}"
        );
        assert!(has(&ci, "failed 24h 2"), "{ci}");
        // The queue is its own section after the slots; Local Unity is a count line, never a table.
        assert!(tab(&i, "waiting", 160).starts_with("WAITING FOR A RUNNER ("));
        assert!(tab(&i, "local", 160).starts_with("Local Unity: not read"));
    }

    #[test]
    fn providers_name_the_incident_and_an_unread_answer_is_never_all_clear() {
        let pr = hub_core::providers::parse(
            1,
            r#"[{"name":"Claude","state":"ok"},
                {"name":"GitHub","state":"incident","incidents":[{"name":"Actions down","impact":"critical"}]}]"#,
            0,
        );
        let l: Vec<String> = providers(Some(&pr), Palette::default(), 120)
            .iter()
            .map(plain)
            .collect();
        assert_eq!(l[0], "PROVIDERS  1");
        assert_eq!(l[1], "! GitHub: Actions down (critical)");
        assert_eq!(l[2], "provider  state     incident");
        assert_eq!(l[3], "GitHub    incident  Actions down (critical)");
        assert_eq!(l[4], "Claude    ok        -");
        let unread = hub_core::providers::parse(127, "", 0);
        let l: Vec<String> = providers(Some(&unread), Palette::default(), 120)
            .iter()
            .map(plain)
            .collect();
        assert_eq!(
            l,
            [
                "PROVIDERS",
                "! provider-status not read: provider-status exited 127"
            ]
        );
        assert!(plain(&providers(None, Palette::default(), 80)[0]).contains("reading"));
    }

    #[test]
    fn a_quiet_ci_is_one_green_line_and_no_empty_tables() {
        let mut i = fixture();
        i.ci.local = Some(no_local_failures());
        for q in ["runners", "gates", "waiting"] {
            i.instant.insert(q, vec![]);
        }
        i.instant
            .get_mut("cc")
            .unwrap()
            .retain(|s| s.label("__name__") != "cc:pool_waiting");
        let section = |failed, name| {
            infra(
                &built(&i),
                Palette { no_color: true },
                0,
                160,
                &InfraTables::default(),
                "",
                failed,
            )
            .into_iter()
            .find(|s| s.0 == name)
            .map(|(_, ls)| ls.iter().map(plain).collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
        };
        let ci = section(Some(0), "ci");
        assert_line(
            &ci,
            "CI RUNNERS green: nothing waiting or failed in 24h 0 running, 0 queued, -/- runners up, 2 done 1h, 9 done 5h, 112 done 24h, 44% passed",
        );
        // Before the runs read lands, nothing says green: their failures are not known yet.
        assert_line(
            &section(None, "ci"),
            "CI RUNNERS 0 running, 0 queued, -/- runners up, 2 done 1h, 9 done 5h, 112 done 24h, 44% passed",
        );
        // An empty table is its title and why, on one line, with no header or chips.
        assert_line(&ci, "RUNNERS no runner is running a job");
        let waiting = section(Some(0), "waiting");
        assert!(waiting.starts_with("WAITING FOR A RUNNER"), "{waiting}");
        assert_line(&waiting, "Nothing waiting.");
        assert!(!ci.contains("HOST") && !ci.contains("all 0"), "{ci}");
    }

    /// A row of `m`, its words squashed, found by its first word.
    /// The Machines table's row of `first` (Space, above it, has a row per machine too).
    fn row(m: &str, first: &str) -> String {
        let m = m.find("\nMACHINES (").map_or(m, |i| &m[i..]);
        m.lines()
            .map(squash)
            .find(|l| l.split(' ').next() == Some(first))
            .unwrap_or_else(|| panic!("no {first} row in:\n{m}"))
    }

    #[test]
    fn a_cloud_host_is_a_machine_row() {
        let mut i = fixture();
        with_cloud(&mut i, "0");
        let m = tab(&i, "machines", 200);
        assert!(has(&m, "all 3 busy 2 no data 1 cloud 1"), "{m}");
        assert!(!m.contains("governed"), "{m}");
        let aws = row(&m, "aws-burst-1");
        assert!(aws.starts_with("aws-burst-1 no data -"), "{aws}");
        assert!(aws.contains("[unity] unity-core-playground"), "{aws}");
        // No Cloud or Governor section is drawn.
        assert_eq!(tab(&i, "cloud", 160), "");
    }

    /// ar-11803: GitHub's own runners' jobs are in the running figure already (they count in
    /// their kind), so the head shows each job once and never adds them again.
    #[test]
    fn the_header_counts_every_job_once_github_hosted_ones_too() {
        let mut i = fixture();
        with_cloud(&mut i, "3");
        assert_eq!(built(&i).ci.glance.busy, 7);
        let ci = tab(&i, "ci", 260);
        assert!(has(&ci, "7 running,") && has(&ci, "6/7 runners up"), "{ci}");
        assert!(!ci.contains("+3"), "{ci}");
        // Negative control: none on GitHub's runners, the figure is our 4 alone.
        let mut i = fixture();
        with_cloud(&mut i, "0");
        let ci = tab(&i, "ci", 260);
        assert!(has(&ci, "4 running,") && has(&ci, "6/7 runners up"), "{ci}");
    }

    #[test]
    fn no_slot_read_at_all_reads_unknown() {
        let mut i = fixture();
        i.instant.remove("runners");
        let ci = tab(&i, "ci", 260);
        assert!(has(&ci, "0 running,") && has(&ci, "-/- runners up"), "{ci}");
    }

    /// ar-6359: the CI tab counts the pool in units: its total, the share taken beside real
    /// use, TAKEN BY with the other namespaces' pods, and each machine's units, free and memory.
    #[test]
    fn the_ci_tab_counts_the_pool_in_units_taken_by_kind_and_per_machine() {
        let mut i = fixture();
        with_pods(&mut i);
        let o = |r: &str, v: &'static str| (json!({"node": "razer-laptop", "resource": r}), v);
        i.instant.insert(
            "ci_other",
            series(vec![o("cpu", "0.5"), o("memory", "1073741824")]),
        );
        let ci = tab(&i, "ci", 260);
        assert!(
            ci.contains(", taken 3.0/4 units (75%), 4/5 runners up"),
            "{ci}"
        );
        for line in [
            "CI POOL 4 units (1 unit = 1 CI core)",
            "[#####################.......] taken 3.0 of 4 (75%), free 1.0, real use 14.6 (364%)",
            "TAKEN BY PODS EACH UNITS SHARE",
            "arc-org-light 2 1.25 2.5 62%",
            "other - - 0.5 12%",
            "free 1.0 25%",
            "MACHINE STATE UNITS TAKEN REAL MEM JOBS RUNNING",
        ] {
            assert_line(&ci, line);
        }
        assert!(
            has(
                &ci,
                "razer-laptop up 4 3.0 75% 91% 2.0G/16G 3 [starting] x2"
            ),
            "{ci}"
        );
    }

    #[test]
    fn a_machines_row_carries_booked_load_6h_cpu_what_runs_and_what_is_next() {
        let mut i = fixture();
        with_pods(&mut i);
        with_cloud(&mut i, "0");
        let out = tab(&i, "machines", 260);
        assert!(has(&out, "MACHINES (3)"), "{out}");
        assert!(
            has(
                &out,
                "machine state booked cpu now 6h load mem temp disk free running next up since"
            ),
            "{out}"
        );
        // What runs leads with the pods' kind; a machine on no CI node reads - for booked.
        let razer = row(&out, "razer-laptop");
        for want in [
            "up [",
            "2.5/4",
            "1.0G/16G",
            "84C",
            "[starting] x2, [unity] unity-core-playground x2",
        ] {
            assert!(razer.contains(want), "{want}: {razer}");
        }
        assert!(
            row(&out, "aws-burst-1").starts_with("aws-burst-1 no data - "),
            "{out}"
        );
        // A host with one reading is up; its other columns read -, never 0.
        assert!(
            row(&out, "mac-mini").starts_with("mac-mini up - +1 off"),
            "{out}"
        );
    }

    #[test]
    fn queues_show_waiting_oldest_done_usual_pass_longest_queue_first() {
        let out = tab(&fixture(), "pools", 160);
        assert!(out.starts_with("JOB KINDS (3)\nall 3  waiting 2"), "{out}");
        // Each kind's jobs running, waiting, how long one usually runs and the machines running
        // it; no job of it running reads as a dash.
        assert_line(&out, "unity 3 3 2h28m 2 9 72 21m 24% razer-laptop 3");
        assert_line(&out, "light 0 1 1m - - 40 2m 80% -");
        assert_line(&out, "windows 0 0 - - - - - - -");
        assert!(
            has(
                &out,
                "usual: how long a finished job of the kind usually runs"
            ),
            "{out}"
        );
        assert!(!has(&out, "weight"), "{out}");
        // The rows under the header, however many lines the legend wraps to.
        let order: Vec<&str> = out
            .lines()
            .skip_while(|l| !l.starts_with("kind"))
            .skip(1)
            .filter_map(|l| l.split_whitespace().next())
            .collect();
        assert_eq!(order, ["unity", "light", "windows"]);
    }

    #[test]
    fn a_job_past_an_hour_is_marked_and_amber() {
        let i = fixture();
        let out = text(&i, 160);
        assert_line(
            &out,
            "razer-laptop 4 busy unity 1h33m! - PlayMode 4 unity-core-playground#1110",
        );
        assert!(!out.contains("36m!"));
        let p = Palette::default();
        let lines = all_lines(&i, p);
        let span = lines
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.content.trim() == "1h33m!")
            .unwrap();
        assert_eq!(span.style, p.warn());
    }

    #[test]
    fn a_stuck_run_is_out_of_the_queue_and_its_oldest_wait() {
        // Its red row is the Alerts tab's (`alertstab` tests).
        let out = text(&fixture(), 160);
        assert!(has(&out, "4 queued (oldest 2h28m)"), "{out}");
        assert!(!out.contains("RED NOW"), "{out}");
    }

    #[test]
    fn the_queue_groups_by_pool_repo_pr_and_branch_with_count_and_oldest_wait() {
        let out = text(&fixture(), 160);
        // The queue rows carry the PR or branch, the count of identical jobs and the oldest wait.
        assert_line(&out, "- unity unity-core-playground#412 3 2h28m - - -");
        assert_line(&out, "- light develop 1 1m - - -");
    }

    #[test]
    fn local_unity_is_one_count_line_linking_to_the_jobs_view_never_a_table() {
        let mut i = fixture();
        i.ci.local = Some(no_local_failures());
        let out = tab(&i, "local", 160);
        assert!(out.starts_with("Local Unity: 0 failed in 24h"), "{out}");
        assert!(
            out.contains(
                "hub --tab infra --q 'jobs source:unity result:fail result:timeout result:error'"
            ),
            "{out}"
        );
        assert_eq!(out.lines().count(), 1, "{out}");
        let unread = tab(&fixture(), "local", 160);
        assert!(unread.starts_with("Local Unity: not read"), "{unread}");
    }

    #[test]
    fn a_pass_rate_is_red_under_70_and_amber_under_90() {
        let p = Palette::default();
        let lines = all_lines(&fixture(), p);
        let style = |t: &str| {
            lines
                .iter()
                .flat_map(|l| &l.spans)
                .find(|s| s.content.trim() == t)
                .unwrap()
                .style
        };
        assert_eq!(style("24%"), p.bad());
        assert_eq!(style("80%"), p.warn());
    }

    fn with_split(i: &mut Infra) {
        let class = |rule: &'static str, class: &'static str, v| {
            (
                json!({"__name__": rule, "host": "razer-laptop", "class": class}),
                v,
            )
        };
        let host = |rule: &'static str, v| (json!({"__name__": rule, "host": "razer-laptop"}), v);
        i.instant.get_mut("cc").unwrap().extend(series(vec![
            host("cc:host_inventory", "1"),
            class("cc:host_class_cores", "agents", "0.5"),
            class("cc:host_class_reserved_cores", "agents", "4"),
            class("cc:host_class_cores", "free", "1.4"),
            host("cc:host_run_units", "2"),
            host("cc:host_run_units_max", "5"),
        ]));
    }

    #[test]
    fn the_space_section_leads_machines_with_a_row_per_machine_by_class() {
        let mut i = fixture();
        with_split(&mut i);
        let out = tab(&i, "machines", 160);
        assert!(
            has(&out, "SPACE (1)")
                && has(
                    &out,
                    "cores 14.6 of 16 busy, mem no data, disk no data, 1 of 1 machines read"
                ),
            "{out}"
        );
        assert!(has(&out, "other 0% of busy"), "{out}");
        // The class columns are the classes the series name, nothing fixed: agents only here.
        assert!(
            has(&out, "machine cores free runaway agents mem free disk free"),
            "{out}"
        );
        assert!(
            has(&out, "razer-laptop 16 1.4 - 0.5 no data no data"),
            "{out}"
        );
        assert!(has(&out, "agents: run units 2 of 5"), "{out}");
        assert!(
            out.find("SPACE").unwrap() < out.find("MACHINES").unwrap(),
            "Space is above the machines table: {out}"
        );
        // Nine classes, so one folds into other. At 80 columns the machine, what is free, a
        // runaway, memory, other and the busiest class stay.
        let class = |c: &str, v: &str| {
            (
                json!({"__name__": "cc:host_class_cores", "host": "razer-laptop", "class": c}),
                v.to_string(),
            )
        };
        let names = [
            "ci", "apps", "docker", "trader", "hand", "system", "user", "media",
        ];
        let more: Vec<(Value, String)> = names.iter().map(|c| class(c, "0.1")).collect();
        i.instant.get_mut("cc").unwrap().extend(series(
            more.iter().map(|(j, v)| (j.clone(), v.as_str())).collect(),
        ));
        let narrow = tab(&i, "machines", 80);
        let head = narrow
            .lines()
            .find(|l| l.starts_with("machine ") && l.contains("runaway"))
            .unwrap();
        for c in ["free", "runaway", "mem free", "other", "agents"] {
            assert!(head.contains(c), "{c}: {head}");
        }
        let words: Vec<&str> = head.split_whitespace().collect();
        let shown = names.iter().filter(|c| words.contains(c));
        assert!(
            shown.count() < names.len(),
            "a class drops before other: {head}"
        );
        let space = &narrow[narrow.find("SPACE").unwrap()..narrow.find("MACHINES").unwrap()];
        assert!(space.lines().all(|l| crate::fit::len(l) <= 80), "{space}");
    }

    /// A firing runaway reads amber in its cell, the owner and the cores it holds.
    #[test]
    fn a_runaway_owner_is_amber_in_its_cell() {
        let mut i = fixture();
        with_split(&mut i);
        i.instant.get_mut("cc").unwrap().extend(series(vec![(
            json!({"__name__": "cc:host_owner_cores", "host": "razer-laptop", "class": "agents", "owner": "hub"}),
            "0.4",
        )]));
        i.instant.insert(
            "runaway",
            series(vec![(
                json!({"__name__": "ALERTS", "host": "razer-laptop", "class": "agents", "owner": "hub"}),
                "1",
            )]),
        );
        let p = Palette::default();
        let lines = all_lines(&i, p);
        let cell = lines
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.content.trim() == "hub 0.4c")
            .expect("the runaway cell");
        assert_eq!(cell.style, p.warn());
    }

    /// The negative control: no class series reads no data, never a table of zeros.
    #[test]
    fn a_cluster_with_no_split_says_no_data_and_names_each_machine_without_one() {
        let out = tab(&fixture(), "machines", 160);
        assert!(has(&out, "SPACE"), "{out}");
        assert!(has(&out, "0 of 1 machines read"), "{out}");
        assert!(
            has(&out, "no split: razer-laptop (no node inventory there)"),
            "{out}"
        );
        assert!(!has(&out, "cores used"), "{out}");
    }

    #[test]
    fn a_machine_names_the_oldest_waiting_job_its_runners_can_take_as_next() {
        let mut i = fixture();
        for s in i.instant.get_mut("runners").unwrap() {
            s.labels
                .insert("labels".into(), "self-hosted,linux,unity".into());
        }
        i.instant.get_mut("waiting").unwrap().extend(series(vec![(
            json!({"pool": "unity", "repo": "web", "branch": "x", "stuck": "false",
                "labels": "self-hosted,linux,unity", "job_name": "Checks"}),
            "300",
        )]));
        let out = tab(&i, "machines", 220);
        assert!(has(&out, "Checks (web) 5m"), "{out}");
    }

    #[test]
    fn narrowing_the_machines_keeps_booked_cpu_running_and_state_longest() {
        let mut i = fixture();
        with_pods(&mut i);
        let razer = |w| row(&tab(&i, "machines", w), "razer-laptop");
        // Narrower, the columns drop in their order: the machine, booked, what runs, cpu and
        // state stay longest, and no line passes the pane.
        let narrow = razer(60);
        assert!(
            narrow.contains("2.5/4") && narrow.contains("[starting] x2"),
            "{narrow}"
        );
        assert!(!narrow.contains("84C"), "{narrow}");
        let out = tab(&i, "machines", 50);
        assert!(out.lines().all(|l| crate::fit::len(l) <= 50), "{out}");
        assert!(razer(40).contains("[starting]"), "{}", razer(40));
    }

    #[test]
    fn a_narrow_terminal_keeps_each_slots_host_state_and_job_and_nothing_wraps() {
        let out = text(&fixture(), 60);
        assert_line(&out, "razer-laptop busy 1h33m! PlayMode 4");
        let long: Vec<&str> = out.lines().filter(|l| l.chars().count() > 60).collect();
        assert!(long.is_empty(), "{long:#?}");
    }

    #[test]
    fn github_not_answering_and_a_missed_scrape_read_differently_in_alerts_machinery() {
        // The rows Alerts fires on (hub_core::alerts::machinery), on this board's fixture.
        let text = |i: &Infra, _w: usize| hub_core::alerts::machinery(i).join("\n");
        let mut i = fixture();
        i.instant.insert("api", series(vec![(json!({}), "0")]));
        let out = text(&i, 160);
        assert!(has(
            &out,
            "GitHub not answering the exporter: runner rows may be missing"
        ));
        assert!(!out.contains("missed its last scrape"));
        // A scrape that timed out (up 0) or a target gone (absent) is the exporter's, not GitHub's,
        // even when the stale api_ok series is gone too.
        for up in [Some("0"), None] {
            let mut i = fixture();
            match up {
                Some(v) => i
                    .instant
                    .insert("exporter_up", series(vec![(json!({}), v)])),
                None => i.instant.insert("exporter_up", vec![]),
            };
            i.instant.insert("api", vec![]);
            let out = text(&i, 160);
            assert!(
                has(
                    &out,
                    "runner exporter missed its last scrape: runner rows may be missing"
                ),
                "{out}"
            );
            assert!(!out.contains("GitHub not answering"));
        }
        // A spent rate limit says so, ahead of the vaguer GitHub line it causes.
        let mut i = fixture();
        i.instant.insert("api", series(vec![(json!({}), "0")]));
        i.instant
            .insert("rate_left", series(vec![(json!({}), "0")]));
        let out = text(&i, 160);
        assert!(
            has(
                &out,
                "GitHub rate limit spent: runner jobs and history unread until it resets"
            ),
            "{out}"
        );
        assert!(!out.contains("GitHub not answering"));
        // Both answering: neither line.
        let out = text(&fixture(), 160);
        assert!(!out.contains("missed its last scrape") && !out.contains("GitHub not answering"));
    }

    #[test]
    fn the_api_query_reads_only_the_runner_sources() {
        let q: HashMap<_, _> = hub_core::infra::instant_queries().into_iter().collect();
        assert_eq!(
            q["api"],
            r#"min(github_runner_exporter_api_ok{kind="runners"})"#
        );
        assert!(q["exporter_up"].contains(r#"up{job="github-runner-exporter"}"#));
        assert_eq!(q["rate_left"], "min(github_runner_exporter_rate_remaining)");
    }

    #[test]
    fn a_failed_read_shows_the_error_and_no_machine_at_all() {
        let mut i = fixture();
        i.ok = false;
        i.error = Some(hub_core::display::Shown::note(
            "cannot read http://prom.test",
        ));
        let out = text(&i, 160);
        assert!(has(&out, "QUERY FAILED cannot read http://prom.test"));
        assert!(!out.contains("razer-laptop"));
        assert!(!out.contains("OK"));
    }

    #[test]
    fn rules_not_loaded_is_a_failure_not_an_empty_green_board() {
        let mut i = fixture();
        i.instant.insert("cc", vec![]);
        hub_core::infra::judge(&mut i, vec![]);
        assert!(!i.ok);
        assert!(has(&text(&i, 160), "recording rules not loaded"));
    }

    #[test]
    fn a_non_runner_lists_its_local_gates_with_the_repo_and_the_pr_of_its_branch() {
        let mut i = fixture();
        with_gates(&mut i);
        let out = text(&i, 200);
        assert_line(
            &out,
            "workstation - busy gates 36m - PlayMode (local) unity-core-playground#412",
        );
        // No repo label (an older fleet-assess): the branch stands in, and no PR is guessed.
        assert_line(
            &out,
            "workstation - busy gates 45s - EditMode (local) fix/x",
        );
        // Each running gate is one job on the machine, each by its repo, and no unit is
        // invented for it.
        assert!(
            has(
                &out,
                "workstation no data - - - - - - - [gates] unity-core-playground, [gates] unity-core-playground-agent-9"
            ),
            "{out}"
        );
        // The gates running are a pool of their own.
        assert!(tab(&built(&i), "pools", 160).contains("gates"));
    }

    #[test]
    fn the_ledger_and_the_running_gates_read_the_local_gates_like_a_pool() {
        let mut i = fixture();
        with_gates(&mut i);
        with_local_ledger(&mut i);
        let out = text(&i, 200);
        assert!(
            has(
                &out,
                "workstation no data - - - - - - - [gates] unity-core-playground, [gates] unity-core-playground-agent-9"
            ),
            "{out}"
        );
        // No series says how many gates wait: WAITING reads -.
        assert_line(&out, "gates 2 - - - - 14 - 50% workstation 2");
    }

    /// Alerts owns the watches and the Sessions tab the sessions: the tiles count neither.
    #[test]
    fn the_tiles_count_no_watches_and_no_sessions() {
        let out = tab(&fixture(), "machines", 200);
        let tiles = out.lines().next().unwrap_or_default().to_lowercase();
        assert!(
            !tiles.contains("watches") && !tiles.contains("sessions"),
            "{out}"
        );
    }

    #[test]
    fn the_ci_section_lists_no_runs() {
        let ci = tab(&fixture(), "ci", 160);
        assert!(
            !ci.contains("RECENT RUNS") && !ci.contains("Releases"),
            "{ci}"
        );
    }
}
