//! One machine's page in place of Infra's Machines tab, drawn from the page `hub_core` reads for
//! both surfaces (`hub_core::machine_page`): its parts, its lists as hub-core describes them
//! (`hub_core::infra::page::machine_page_of`, drawn by `pagedraw`) and, before its downtime, its
//! last days of CPU and temperature. agent-web draws the same page at `#infra/machines/<host>`.

use hub_core::host_history::{HostHistory, Hour, DAYS};
use hub_core::host_now::HOT_C;
use hub_core::infra::page::{machine_page_of, MachineOpts};
use hub_core::machine_page::MachinePage;
use ratatui::text::Line;

use crate::controls::page_field;
use crate::fit::clip_line;
use crate::fmt::{clock, heading, history_head, page_head, Palette};
use crate::pagedraw::Draw;

/// The page's own keys, as its heading says them.
pub const PAGE_KEYS: &str = "[Esc all machines  o Grafana]";

/// The temperature chart's empty block, degrees C: an idle CPU sits above it, so the chart
/// spends its eight blocks on the range a machine works in.
const TEMP_FLOOR: f64 = 30.0;

/// The CPU chart's rows, one character a bucket of hours; a pool's page draws with them too.
pub(crate) const BLOCKS: [char; 9] = [
    ' ', '\u{2581}', '\u{2582}', '\u{2583}', '\u{2584}', '\u{2585}', '\u{2586}', '\u{2587}',
    '\u{2588}',
];

/// The block for a 0 to 1 share: the lowest one at least, so a reading never looks like none.
pub(crate) fn block(v: f64) -> char {
    BLOCKS[((v.clamp(0.0, 1.0) * 8.0).round() as usize).max(1)]
}

/// The page for `host`: reading, why it could not be read, or each of its parts.
pub fn page(
    host: &str,
    r: Option<&Result<MachinePage, String>>,
    p: Palette,
    now: i64,
    w: usize,
) -> Vec<Line<'static>> {
    let page = match r {
        None => return vec![Line::styled(format!("Reading {host}..."), p.dim())],
        Some(Err(e)) => {
            return vec![
                clip_line(Line::styled(e.clone(), p.warn()), w),
                Line::styled(format!("  {PAGE_KEYS}"), p.dim()),
            ]
        }
        Some(Ok(m)) => m,
    };
    let mut out = vec![clip_line(
        page_head(&page.host, &page.head, page.at as i64, PAGE_KEYS, now, p),
        w,
    )];
    for e in &page.errors {
        out.push(clip_line(Line::styled(format!("  {e}"), p.warn()), w));
    }
    for part in &page.parts {
        out.push(page_field(part, p, w));
    }
    out.push(Line::raw(""));
    // The lists are hub-core's (`machine_page_of`), the 7-day charts this page's own, before
    // the downtime records they lead into.
    let lists = machine_page_of(page, &MachineOpts::default(), now);
    let down = lists.iter().position(|s| s.id == "down");
    let (before, after) = lists.split_at(down.unwrap_or(lists.len()));
    let draw = Draw::plain(p, w);
    for s in before {
        draw.section(s, &mut out);
    }
    match &page.history {
        Some(h) => out.extend(history(h, p, now, w)),
        None => out.push(heading(
            &format!("{DAYS} DAYS"),
            format!("  {}", hub_core::reading::NOT_READ),
            p,
        )),
    }
    out.push(Line::raw(""));
    for s in after {
        draw.section(s, &mut out);
    }
    out.into_iter().map(|l| clip_line(l, w)).collect()
}

/// Its CPU over the window, one block per bucket of hours, an empty hour a `.`.
fn history(h: &HostHistory, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let mut out = history_head(
        (h.from, h.to),
        h.readings,
        "cpu by hour",
        h.hours.is_empty(),
        now,
        p,
    );
    if h.hours.is_empty() {
        return out;
    }
    // One column per bucket of hours, so the whole window fits the width.
    let room = w.saturating_sub(9).max(1);
    let per = h.hours.len().div_ceil(room).max(1);
    out.push(Line::raw(format!(
        "  cpu  {}",
        chart(&h.hours, per, |c| {
            let read: Vec<f64> = c.iter().filter_map(|x| x.cpu).collect();
            (!read.is_empty()).then(|| read.iter().sum::<f64>() / read.len() as f64)
        })
    )));
    let hottest = h
        .hours
        .iter()
        .filter_map(|x| x.temp.map(|t| (t, x.at)))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((peak, at)) = hottest {
        // A column's hottest hour, from `TEMP_FLOOR` (an empty block) to 100C (a full one).
        out.push(Line::raw(format!(
            "  temp {}",
            chart(&h.hours, per, |c| {
                c.iter()
                    .filter_map(|x| x.temp)
                    .reduce(f64::max)
                    .map(|t| (t - TEMP_FLOOR) / (100.0 - TEMP_FLOOR))
            })
        )));
        let style = if peak >= HOT_C { p.warn() } else { p.dim() };
        out.push(Line::styled(
            format!(
                "  temp {TEMP_FLOOR:.0} to 100C; hottest {peak:.0}C, the hour from {}",
                clock(at as i64, now)
            ),
            style,
        ));
    }
    let gaps = h.hours.iter().filter(|x| x.seen < 1.0).count();
    out.push(Line::styled(
        format!(
            "  {} hours a column; {gaps} of {} hours had a gap",
            per,
            h.hours.len()
        ),
        p.dim(),
    ));
    out
}

/// One block per `per` hours, each `f` of those hours (a 0 to 1 share), an hour with none a `.`.
fn chart(hours: &[Hour], per: usize, f: impl Fn(&[Hour]) -> Option<f64>) -> String {
    hours
        .chunks(per)
        .map(|c| match f(c) {
            None => '.',
            Some(v) => block(v),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrapage::InfraPage;
    use hub_core::ci::Slot;
    use hub_core::host_history::{Down, Hour};
    use hub_core::host_now::{Device, HostNow, Pod, Proc, Session};
    use hub_core::links::Link;
    use hub_core::machine_page::{RecentJob, SlotUse};

    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    use hub_core::session_page::Part;

    use crate::fit::{self, plain_text as text};

    fn fixture() -> MachinePage {
        MachinePage {
            host: "workstation".into(),
            head: hub_core::display::Shown::sub("workstation, local, up"),
            parts: vec![
                Part::new("Now", "cpu 62%, load 12.0 of 24 cores"),
                Part::new("Grafana", "its fleet board").link(Link::Url(
                    "https://g/d/kb-fleet?var-host=workstation".into(),
                )),
            ],
            cores: Some(24.0),
            slots_head: hub_core::display::Shown::note("1 of 2 runners busy, 2 pods"),
            slots: vec![
                SlotUse {
                    slot: "ms-a2-unity-1".into(),
                    state: "busy".into(),
                    job: "playground / test PlayMode".into(),
                    ..SlotUse::default()
                },
                SlotUse {
                    slot: "arc-org-light".into(),
                    state: "busy".into(),
                    job: "2 pods".into(),
                    cores: Some(2.8),
                    mem: Some(11.2 * GIB),
                },
                SlotUse {
                    slot: "ms-a2-unity-2".into(),
                    state: "idle".into(),
                    ..SlotUse::default()
                },
                SlotUse {
                    slot: "free".into(),
                    cores: Some(9.0),
                    ..SlotUse::default()
                },
            ],
            running: vec![Slot {
                host: "workstation".into(),
                slot: "1".into(),
                pool: "unity".into(),
                state: "busy".into(),
                job: "EditMode".into(),
                ran: Some(300),
                ..Slot::default()
            }],
            history: Some(HostHistory {
                host: "workstation".into(),
                from: 0,
                to: 7 * 86_400,
                hours: (0..168)
                    .map(|i| Hour {
                        at: i * 3600,
                        cpu: (i % 10 != 0).then_some(0.5),
                        seen: if i % 10 == 0 { 0.0 } else { 1.0 },
                        temp: (i % 10 != 0).then_some(if i == 101 { 97.0 } else { 60.0 }),
                        ..Hour::default()
                    })
                    .collect(),
                down: vec![Down {
                    from: 3600,
                    to: 7200,
                    id: "workstation@1970-01-01T01:00:00Z".into(),
                    down_cause: "power".into(),
                    why: hub_core::display::Shown::note("13 hosts rebooted"),
                }],
                ..HostHistory::default()
            }),
            live: Some(HostNow {
                devices: vec![Device {
                    device: "cpu".into(),
                    driver: "k10temp".into(),
                    hottest: Some(96.0),
                    temps: vec![("Tctl".into(), 96.0), ("Tccd1".into(), 91.0)],
                    fans: vec![],
                }],
                pods: vec![Pod {
                    namespace: "frigate".into(),
                    pod: "frigate-0".into(),
                    cpu: Some(0.7),
                    mem: Some(2.5 * 1024.0 * 1024.0 * 1024.0),
                }],
                services: vec!["nfs-server".into(), "tailscaled".into()],
                containers: vec![Proc {
                    process: "mailpit".into(),
                    image: "axllent/mailpit".into(),
                    cpu: Some(0.01),
                    mem: Some(30e6),
                    count: None,
                }],
                processes: vec![Proc {
                    process: "Unity".into(),
                    cpu: Some(3.5),
                    mem: Some(8e9),
                    count: Some(2.0),
                    ..Proc::default()
                }],
                processes_total: Some(612.0),
                sessions: vec![Session {
                    project: "dotfiles".into(),
                    queue_item: "ar-4859".into(),
                    cpu: Some(1.5),
                    mem: Some(2e9),
                    tests: hub_core::display::Shown::note("bats 1.20"),
                }],
                inventory: true,
                unread: Default::default(),
            }),
            recent: vec![RecentJob {
                run_id: 7,
                repo: "dotfiles".into(),
                job: "bats".into(),
                runner: "workstation-1".into(),
                result: "failure".into(),
                ..RecentJob::default()
            }],
            ..MachinePage::default()
        }
    }

    #[test]
    fn the_page_draws_every_part_from_the_one_reader() {
        let page = fixture();
        let t = text(&page_lines(&page));
        for want in [
            "WORKSTATION",
            "workstation, local, up",
            "cpu 62%",
            "var-host=workstation",
            "SLOTS (4)  1 of 2 runners busy, 2 pods",
            "2 pods",
            "2.8",
            "11.2G",
            "RUNNING",
            "EditMode",
            "7 DAYS",
            "DOWNTIME",
            "13 hosts rebooted",
            "SENSORS",
            "Tctl 96C  Tccd1 91C",
            "PODS",
            "frigate-0",
            "2.5G",
            "CONTAINERS",
            "axllent/mailpit",
            "PROCESSES",
            "of 612 processes",
            "Unity",
            "AGENT SESSIONS",
            "ar-4859",
            "bats 1.20",
            "SERVICES",
            "nfs-server tailscaled",
            "temp ",
            "hottest 97C",
            "RECENT CI JOBS",
            "bats",
            "failure",
            "ALERTS",
            "Nothing firing names it.",
        ] {
            assert!(t.contains(want), "{want} in:\n{t}");
        }
        assert_eq!(
            InfraPage::Machine(String::new(), Some(Ok(page)))
                .grafana()
                .as_deref(),
            Some("https://g/d/kb-fleet?var-host=workstation")
        );
    }

    #[test]
    fn downtime_records_not_read_say_why_and_never_the_empty_text() {
        let mut page = fixture();
        let h = page.history.as_mut().unwrap();
        h.down.clear();
        let empty = text(&page_lines(&page));
        assert!(
            empty
                .contains("No downtime record in the window. One is written once a downtime ends."),
            "{empty}"
        );
        page.history.as_mut().unwrap().down_unread =
            Some(hub_core::display::Shown::note("Loki answer 503"));
        let unread = text(&page_lines(&page));
        assert!(
            unread.contains("DOWNTIME  not read: Loki answer 503"),
            "{unread}"
        );
        assert!(!unread.contains("No downtime record"), "{unread}");
    }

    #[test]
    fn an_unknown_host_says_so_and_a_page_not_read_yet_says_reading() {
        let p = Palette::from_env();
        let err = Err("no machine named nope".to_string());
        let t = text(&page("nope", Some(&err), p, 0, 120));
        assert!(t.contains("no machine named nope"), "{t}");
        assert!(text(&page("nope", None, p, 0, 120)).contains("Reading nope..."));
    }

    #[test]
    fn a_machine_with_no_reading_shows_why_and_no_slots() {
        let page = MachinePage {
            host: "mac-mini".into(),
            parts: vec![Part::new(
                "Now",
                "no data: Prometheus has no node exporter series for it",
            )
            .warn(true)],
            ..MachinePage::default()
        };
        let t = text(&page_lines(&page));
        assert!(
            t.contains("no data: Prometheus has no node exporter series"),
            "{t}"
        );
        assert!(
            t.contains("SLOTS (0)\nNo runner and no core reading."),
            "{t}"
        );
        assert!(t.contains("not read"), "no history read: {t}");
        assert!(t.contains("SENSORS  not read"), "{t}");
    }

    /// At 80 columns every column fits; a fixed runner requests nothing and says nothing, never 0.
    #[test]
    fn slots_fit_80_columns_and_a_fixed_runner_says_no_cores() {
        let page = fixture();
        let lines = super::page(
            &page.host,
            Some(&Ok(page.clone())),
            Palette::from_env(),
            7 * 86_400,
            80,
        );
        let t = text(&lines);
        let row = t
            .lines()
            .find(|l| l.contains("ms-a2-unity-2"))
            .expect("its row");
        assert!(!row.contains(" 0"), "{row}");
        assert!(t.lines().all(|l| fit::len(l) <= 80), "{t}");
        let head = t
            .lines()
            .find(|l| l.starts_with("slot "))
            .expect("its header");
        for col in ["now", "job", "cores", "mem"] {
            assert!(head.contains(col), "{col}: {head}");
        }
    }

    #[test]
    fn a_machine_without_the_inventory_collector_says_not_collected_not_none() {
        let page = MachinePage {
            host: "mac-mini".into(),
            live: Some(HostNow::default()),
            ..MachinePage::default()
        };
        let t = text(&page_lines(&page));
        assert!(
            t.contains("SENSORS (0)\nIts node exporter publishes no hwmon reading."),
            "{t}"
        );
        assert!(t.contains("PODS (0)\nNo Kubernetes pod runs here."), "{t}");
        assert!(t.contains("not collected: no node_inventory.prom"), "{t}");
        assert!(!t.contains("SERVICES  0"), "{t}");
    }

    #[test]
    fn a_part_prometheus_failed_says_not_read_not_none() {
        let why = |p: &str| (p.to_string(), "prometheus down".to_string());
        let page = MachinePage {
            host: "workstation".into(),
            live: Some(HostNow {
                unread: [why("sensors"), why("pods"), why("inventory")].into(),
                ..HostNow::default()
            }),
            ..MachinePage::default()
        };
        let t = text(&page_lines(&page));
        for h in [
            "SENSORS",
            "PODS",
            "CONTAINERS, PROCESSES, AGENT SESSIONS, SERVICES",
        ] {
            assert!(
                t.contains(&format!("{h}  not read: prometheus down")),
                "{h}: {t}"
            );
        }
        assert!(!t.contains("not collected"), "{t}");
        assert!(!t.contains("none:"), "{t}");
    }

    fn page_lines(m: &MachinePage) -> Vec<Line<'static>> {
        page(
            &m.host,
            Some(&Ok(m.clone())),
            Palette::from_env(),
            7 * 86_400,
            200,
        )
    }
}
