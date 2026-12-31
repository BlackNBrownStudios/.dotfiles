use super::*;
use crate::ci::Slot;
use crate::jobpods::Booked;
use crate::links::{Kind, Link};
use crate::machines::Seat;

fn infra() -> Infra {
    let mut i = Infra {
        ok: true,
        ..Infra::default()
    };
    i.machines = vec![
        Machine {
            host: "razer".into(),
            state: "up".into(),
            cpu: Some(0.95),
            cores: Some(16.0),
            load: Some(3.0),
            booked: Some(Booked {
                cpu: 8.0,
                cpu_alloc: 16.0,
                mem: 0.0,
                mem_alloc: 0.0,
                other: 0.0,
            }),
            off: 1,
            ..Machine::default()
        },
        Machine {
            host: "mac-mini".into(),
            state: NO_DATA.into(),
            ..Machine::default()
        },
    ];
    i.pools = vec![Pool {
        pool: "unity".into(),
        waiting: Some(3.0),
        machines: vec![Seat {
            host: "razer".into(),
            running: 2,
            link: Link::to(Kind::Machine, "razer"),
        }],
        ..Pool::default()
    }];
    i
}

fn table<'a>(s: &'a [Section], id: &str, t: &str) -> &'a Table {
    s.iter()
        .find(|x| x.id == id)
        .and_then(|x| {
            x.parts.iter().find_map(|p| match p {
                Part::Table(b) if b.id == t => Some(b.as_ref()),
                _ => None,
            })
        })
        .unwrap_or_else(|| panic!("no table {t} in {id}"))
}

/// Every section this module says it describes is one Infra's layout names, in its order, so a
/// hub that passes the layout's sections gets each one, and no other.
#[test]
fn each_section_described_is_one_the_layout_names() {
    let layout = crate::layout::resolve("infra").expect("infra");
    let s = page_of(&infra(), &Opts::default(), 0, layout.sections);
    let ids: Vec<&str> = s.iter().map(|x| x.id).collect();
    assert_eq!(ids, SECTIONS, "{:?}", layout.sections);
    assert!(page_of(&infra(), &Opts::default(), 0, &["runs", "jobs"]).is_empty());
}

/// Local Unity is one tile, its failed gates' count linking to the Jobs view of them, and a ledger
/// not read yet is a dash in the colour of a failed read, never 0.
#[test]
fn local_unity_is_one_tile_linking_its_failures_and_an_unread_ledger_never_zero() {
    let local = |i: &Infra| {
        let s = page_of(i, &Opts::default(), 0, &["local"]);
        assert!(s[0].head.is_none(), "the tile names it, no head repeats it");
        let [p] = &s[0].parts[..] else {
            panic!("one part: {:?}", s[0].parts)
        };
        tiles_of(p).expect("a tile row")
    };
    let href = Link::to(Kind::JobsView, crate::jobs::UNITY_FAILED).href();
    let mut i = infra();
    i.ci.local = Some(crate::count_line::CountLine::new(
        "Local Unity",
        3,
        "failed in 24h",
        crate::vocab::Level::Bad,
        Link::to(Kind::JobsView, crate::jobs::UNITY_FAILED),
    ));
    assert_eq!(
        local(&i),
        [(
            "Local Unity".into(),
            "3".into(),
            Tone::Bad,
            Some(href.clone())
        )]
    );
    assert_eq!(
        local(&infra()),
        [("Local Unity".into(), "-".into(), Tone::Warn, Some(href))]
    );
}

/// A machine row: its name links to its page, what is booked has its meter and its pods off, a
/// hot CPU is amber and no reading is muted.
#[test]
fn a_machine_row_links_its_page_and_marks_what_is_hot() {
    let s = page_of(&infra(), &Opts::default(), 0, &SECTIONS);
    let t = table(&s, "machines", "infra-m");
    assert_eq!(t.head.as_ref().map(|h| h.name.full()), Some("Machines"));
    let at = |k: &str| t.cols.iter().position(|c| c.key == k).expect(k);
    let razer = &t.rows[0].cells;
    assert_eq!(razer[at("machine")].value, "razer");
    assert_eq!(
        razer[at("machine")].href.as_deref(),
        Some(Link::to(Kind::Machine, "razer").href().as_str())
    );
    assert!(
        razer[at("booked")].value.ends_with(" +1 off"),
        "{}",
        razer[at("booked")].value
    );
    assert_eq!(
        razer[at("booked")].meter.as_ref().map(|m| m.frac),
        Some(0.5)
    );
    assert_eq!(
        (razer[at("cpu")].value.as_str(), razer[at("cpu")].tone),
        ("95%", Tone::Warn)
    );
    assert_eq!(razer[at("load")].value, "3.0/16");
    let mini = &t.rows[1].cells;
    assert_eq!(
        (mini[at("state")].value.as_str(), mini[at("state")].tone),
        (NO_DATA, Tone::Dim)
    );
    assert_eq!(mini[at("cpu")].value, "-");
}

/// A kind with jobs waiting is amber there, and its machines say what each runs.
#[test]
fn a_job_kind_waiting_is_amber_and_names_its_machines() {
    let s = page_of(&infra(), &Opts::default(), 0, &SECTIONS);
    let t = table(&s, "pools", "infra-p");
    let at = |k: &str| t.cols.iter().position(|c| c.key == k).expect(k);
    let r = &t.rows[0].cells;
    assert_eq!(
        (r[at("waiting")].value.as_str(), r[at("waiting")].tone),
        ("3", Tone::Warn)
    );
    assert_eq!(r[at("machines")].value, "razer 2");
    assert!(r[at("pool")].href.is_some());
    assert_eq!(
        (r[at("state")].value.as_str(), r[at("state")].tone),
        ("waiting", Tone::Warn)
    );
}

fn queued(job: &str, n: u32) -> Queued {
    Queued {
        job: job.into(),
        pool: "unity".into(),
        repo: "kb/game".into(),
        pr: "7".into(),
        n,
        wait: 90,
        labels: vec!["unity".into()],
        at: "razer".into(),
        ..Queued::default()
    }
}

/// A waiting job nobody can take is red, one a runner can take says when it starts, and the head
/// counts the workflows and the jobs in them.
#[test]
fn a_waiting_job_nobody_can_take_is_red_and_the_head_counts_jobs() {
    let mut i = infra();
    i.ci.queue = vec![
        Queued {
            stuck: true,
            ..queued("Tests", 2)
        },
        Queued {
            starts: Some(30),
            can: vec![],
            hosted: true,
            ..queued("Build", 5)
        },
    ];
    let s = page_of(&i, &Opts::default(), 0, &SECTIONS);
    let t = table(&s, "waiting", "infra-w");
    let h = t.head.as_ref().expect("head");
    assert_eq!(h.name.full(), "Waiting for a runner");
    assert_eq!(h.count.as_deref(), Some("2 workflows, 7 jobs"));
    let at = |k: &str| t.cols.iter().position(|c| c.key == k).expect(k);
    let stuck = &t
        .rows
        .iter()
        .find(|r| r.cells[at("job")].value == "Tests")
        .unwrap()
        .cells;
    assert_eq!(
        (stuck[at("can")].value.as_str(), stuck[at("can")].tone),
        ("nobody", Tone::Bad)
    );
    assert_eq!(stuck[at("ref")].value, "kb/game#7");
    assert_eq!(
        stuck[at("pool")].href.as_deref(),
        Some(Link::to(Kind::Pool, "unity").href().as_str())
    );
    let free = &t
        .rows
        .iter()
        .find(|r| r.cells[at("job")].value == "Build")
        .unwrap()
        .cells;
    assert_eq!(free[at("starts")].value, "in 30s razer");
    assert_eq!(free[at("can")].value, "GitHub");
}

/// A view that hides workflows says how many of how many, and no job count.
#[test]
fn a_filtered_waiting_table_counts_workflows_of_all() {
    let mut i = infra();
    i.ci.queue = vec![queued("Tests", 2), queued("Build", 5)];
    let o = Opts {
        queued: View {
            q: "build".into(),
            ..View::default()
        },
        ..Opts::default()
    };
    let s = page_of(&i, &o, 0, &SECTIONS);
    let t = table(&s, "waiting", "infra-w");
    assert_eq!(
        t.head.as_ref().and_then(|h| h.count.as_deref()),
        Some("1 of 2 workflows")
    );
}

/// A pool page's two tables are the tab's, under the page's own keys and ids.
#[test]
fn a_pool_page_draws_the_tabs_tables_under_its_own_keys() {
    let i = infra();
    let q = [queued("Tests", 1)];
    let s = pool_page_of(&i.machines, &q, &PoolOpts::default(), 0);
    let m = table(&s, "machines", "infra-om");
    let w = table(&s, "waiting", "infra-ow");
    assert_eq!((m.pre, w.pre), ("om", "ow"));
    assert_eq!(m.head.as_ref().map(|h| h.name.full()), Some("Machines"));
    assert_eq!(w.head.as_ref().map(|h| h.name.full()), Some("Waiting"));
    assert_eq!(m.rows.len(), i.machines.len());
    assert_eq!(w.rows.len(), 1);
}

fn ci_section(i: &Infra, o: &Opts) -> Section {
    page_of(i, o, 0, &["ci"]).pop().expect("ci")
}

fn line_text(p: &Part) -> Option<(String, Tone, Option<String>)> {
    match p {
        Part::Line { runs } => Some((
            runs.iter()
                .map(|r| r.text.full())
                .collect::<Vec<_>>()
                .join(" "),
            runs[0].tone,
            runs[0].href.clone(),
        )),
        _ => None,
    }
}

/// A tile as label, value, tone and link.
type Drawn = (String, String, Tone, Option<String>);

/// A tile row's tiles, each as `Drawn`.
fn tiles_of(p: &Part) -> Option<Vec<Drawn>> {
    match p {
        Part::Tiles { tiles } => Some(
            tiles
                .iter()
                .map(|t| {
                    let (l, v) = (t.label.full().to_string(), t.value.full().to_string());
                    (l, v, t.tone, t.href.clone())
                })
                .collect(),
        ),
        _ => None,
    }
}

fn slot(host: &str, late: bool) -> Slot {
    Slot {
        host: host.into(),
        slot: "1".into(),
        pool: "unity".into(),
        state: "busy".into(),
        job: "PlayMode".into(),
        repo: "game".into(),
        pr: "7".into(),
        ran: Some(5_600),
        usual: Some(1_800),
        late,
        ..Slot::default()
    }
}

/// The CI head says the glance, amber after a red run in a day, red over a job no runner can
/// take; the failed runs are a tile that opens Runs on its red chip.
#[test]
fn the_ci_head_says_the_glance_and_the_red_runs_link_to_runs() {
    let mut i = infra();
    i.ci.glance.head = Shown::note_kept("3 running, 1 queued");
    let o = Opts {
        failed: Some(2),
        ..Opts::default()
    };
    let s = ci_section(&i, &o);
    let h = s.head.as_ref().expect("head");
    assert_eq!(h.name.full(), "CI runners");
    assert_eq!(
        h.says.as_ref().map(Shown::full),
        Some("3 running, 1 queued")
    );
    assert_eq!(h.tone, Tone::Warn);
    assert_eq!(
        tiles_of(&s.parts[0]).unwrap()[0],
        (
            "failed 24h".into(),
            "2".into(),
            Tone::Warn,
            Some("#infra/runs?bs=red".into())
        )
    );
    i.ci.red = vec![Shown::note_kept("no runner takes macos")];
    let s = ci_section(&i, &o);
    assert_eq!(s.head.as_ref().map(|h| h.tone), Some(Tone::Bad));
    assert_eq!(
        line_text(&s.parts[1]).map(|l| (l.0, l.1)),
        Some(("no runner takes macos".into(), Tone::Bad))
    );
}

/// A quiet CI with the runs read in is a green tile; before that read lands there is none.
#[test]
fn a_quiet_ci_is_a_green_tile_once_the_runs_read_lands() {
    let mut i = infra();
    i.ci.local = Some(crate::count_line::CountLine::new(
        "Local Unity",
        0,
        "failed",
        Level::Ok,
        Link::to(Kind::Tab, "infra"),
    ));
    let green = |failed| {
        let o = Opts {
            failed,
            ..Opts::default()
        };
        tiles_of(&ci_section(&i, &o).parts[0]).map(|t| (t[0].1.clone(), t[0].2))
    };
    assert_eq!(green(Some(0)), Some(("0".into(), Tone::Ok)));
    assert_eq!(green(None), None);
}

/// The pool: its figures as tiles, then TAKEN BY with each kind's share metered, the free row
/// muted.
#[test]
fn the_pool_block_meters_each_kinds_share_and_mutes_free() {
    let mut i = infra();
    i.ci.glance.units = Some(crate::jobpods::Units {
        total: 16.0,
        taken: 8.0,
        by: vec![crate::jobpods::Taken {
            kind: "ci-build-slot".into(),
            pods: Some(2),
            each: Some(4.0),
            units: 8.0,
        }],
        free: 8.0,
        rows: vec![
            ["ci-build-slot", "2", "4.00", "8.0", "50%"]
                .map(String::from)
                .to_vec(),
            ["free", "", "", "8.0", "50%"].map(String::from).to_vec(),
        ],
        ..Default::default()
    });
    let s = ci_section(&i, &Opts::default());
    let tiles = tiles_of(&s.parts[0]).expect("the pool's tiles");
    let figures: Vec<(&str, &str)> = tiles.iter().map(|t| (t.0.as_str(), t.1.as_str())).collect();
    assert_eq!(
        figures,
        [
            ("CI pool", "16"),
            ("taken", "8.0"),
            ("free", "8.0"),
            ("real use", "-")
        ]
    );
    let Part::Table(t) = &s.parts[1] else {
        panic!("no TAKEN BY table")
    };
    let keys: Vec<&str> = t.cols.iter().map(|c| c.name).collect();
    assert_eq!(keys, crate::jobpods::TAKEN_BY);
    // A phone card per kind (ar-12713): the kind leads, its pods, units and share are its facts.
    let roles: Vec<&str> = t.cols.iter().map(|c| c.role).collect();
    assert_eq!(roles, ["lead", "glance", "", "glance", "glance"]);
    assert_eq!(t.rows[0].cells[4].meter.as_ref().map(|m| m.frac), Some(0.5));
    assert_eq!(t.rows[1].cells[0].tone, Tone::Dim);
    assert!(t.rows[1].cells[4].meter.is_none());
}

/// One row per CI machine, the fullest first, linked to its page; a machine with no CI is left out.
#[test]
fn the_ci_machines_table_rows_each_ci_machine_fullest_first() {
    let mut i = infra();
    i.machines[0].running = vec![Shown::note_kept("unity 2")];
    i.machines[0].busy = 2;
    let s = ci_section(&i, &Opts::default());
    let t = s
        .parts
        .iter()
        .find_map(|p| match p {
            Part::Table(t)
                if t.head
                    .as_ref()
                    .is_some_and(|h| h.name.full() == "CI machines") =>
            {
                Some(t)
            }
            _ => None,
        })
        .expect("CI machines");
    assert_eq!(t.rows.len(), 1, "mac-mini carries no CI");
    // A phone card per machine (ar-12713): the machine, its state, then units taken, real and jobs.
    let roles: Vec<(&str, &str)> = t.cols.iter().map(|c| (c.key, c.role)).collect();
    assert_eq!(
        roles,
        [
            ("machine", "lead"),
            ("state", "status"),
            ("units", ""),
            ("taken", "glance"),
            ("real", "glance"),
            ("mem", ""),
            ("jobs", "glance"),
            ("running", "")
        ]
    );
    let c: Vec<&str> = t.rows[0].cells.iter().map(|c| c.value.as_str()).collect();
    assert_eq!(c[0], "razer");
    assert_eq!(c[2], "16");
    assert_eq!(c[6..], ["2", "unity 2"]);
    assert_eq!(
        t.rows[0].cells[0].href,
        Some(Link::to(Kind::Machine, "razer").href())
    );
}

/// The runners are folded under their count until `e`; a late job is amber; none is one line.
#[test]
fn the_runners_fold_under_their_count_until_e() {
    let mut i = infra();
    let s = ci_section(&i, &Opts::default());
    assert_eq!(
        s.parts.last().and_then(line_text).map(|l| l.0),
        Some("No runner is running a job.".into())
    );
    i.ci.rows = vec![slot("razer", true), slot("razer", false)];
    let s = ci_section(&i, &Opts::default());
    let Some(Part::Fold { fold, name, parts }) = s.parts.last() else {
        panic!("no fold")
    };
    assert_eq!((fold.key, fold.hotkey), (PODS, Some('e')));
    assert_eq!(name.full(), "2 jobs running, one per pod");
    let Part::Table(t) = &parts[0] else {
        panic!("no table")
    };
    assert_eq!(t.id, "infra-r");
    assert_eq!(t.rows[0].cells[4].value, "1h33m!");
    assert_eq!(t.rows[0].cells[4].tone, Tone::Warn);
    assert_eq!(t.rows[0].cells[7].value, "game#7");
}
