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

/// Every section this module says it describes is in the Machines inner tab's layout, so a hub
/// that passes that tab's sections gets each one, and no other.
#[test]
fn each_section_described_is_one_the_layout_names() {
    let tab = crate::layout::inner_tab(
        crate::layout::resolve("infra").expect("infra"),
        Some("machines"),
    )
    .expect("the machines inner tab");
    let s = page_of(&infra(), &Opts::default(), 0, tab.sections);
    let ids: Vec<&str> = s.iter().map(|x| x.id).collect();
    assert_eq!(ids, SECTIONS, "{:?}", tab.sections);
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
