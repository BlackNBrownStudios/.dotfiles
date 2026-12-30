use super::*;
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
    assert!(page_of(&infra(), &Opts::default(), 0, &["ci", "runs"]).is_empty());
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
    assert_eq!(razer[at("booked")].meter.map(|m| m.frac), Some(0.5));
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
