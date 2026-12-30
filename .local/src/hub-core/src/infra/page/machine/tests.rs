use super::*;
use crate::host_history::HostHistory;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

fn page() -> MachinePage {
    MachinePage {
        host: "workstation".into(),
        slots: vec![
            SlotUse {
                slot: "ms-a2-unity-1".into(),
                state: "off".into(),
                ..SlotUse::default()
            },
            SlotUse {
                slot: "free".into(),
                cores: Some(9.0),
                mem: Some(4.0 * GIB),
                ..SlotUse::default()
            },
        ],
        history: Some(HostHistory::default()),
        live: Some(HostNow {
            devices: vec![
                Device {
                    device: "cpu".into(),
                    hottest: Some(96.0),
                    ..Device::default()
                },
                Device {
                    device: "gpu".into(),
                    hottest: Some(50.0),
                    ..Device::default()
                },
            ],
            inventory: true,
            services: vec!["nfs-server".into()],
            ..HostNow::default()
        }),
        ..MachinePage::default()
    }
}

fn table<'s>(page: &'s [Section], id: &str) -> &'s Table {
    let s = page.iter().find(|s| s.id == id).expect(id);
    match &s.parts[0] {
        Part::Table(t) => t,
        p => panic!("{id}: {p:?}"),
    }
}

fn says(t: &Table) -> (&str, Tone) {
    let h = t.head.as_ref().expect("a head");
    (h.says.as_ref().map_or("", |s| s.full()), h.tone)
}

#[test]
fn every_list_is_one_table_under_its_own_keys_in_the_page_order() {
    let p = machine_page_of(&page(), &MachineOpts::default(), 0);
    let ids: Vec<&str> = p.iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        [
            "devices",
            "slots",
            "running",
            "pods",
            "containers",
            "processes",
            "sessions",
            "services",
            "down",
            "recent",
            "alerts"
        ]
    );
    for (name, pre) in MACHINE_TABLES {
        let t = table(&p, name);
        assert_eq!((t.pre, t.id), (pre, &*format!("infra-{pre}")), "{name}");
    }
}

#[test]
fn a_hot_sensor_ambers_the_head_whatever_rows_the_view_leaves() {
    let mut o = MachineOpts::default();
    o.views[0] = View::new::<Device>("gpu", "", "", "");
    let p = machine_page_of(&page(), &o, 0);
    let t = table(&p, "devices");
    assert_eq!(t.rows.len(), 1);
    assert_eq!(says(t), ("amber at 85C", Tone::Warn));
}

#[test]
fn a_part_not_read_or_not_collected_says_why_never_an_empty_list() {
    let mut m = page();
    m.live = None;
    m.history = None;
    let p = machine_page_of(&m, &MachineOpts::default(), 0);
    assert_eq!(says(table(&p, "devices")), (NOT_READ, Tone::Warn));
    assert_eq!(says(table(&p, "down")), (NOT_READ, Tone::Warn));
    assert!(
        !p.iter().any(|s| s.id == "pods"),
        "no live reading, no pods"
    );

    let mut m = page();
    let live = m.live.as_mut().unwrap();
    live.unread.insert("pods".into(), "prometheus down".into());
    live.inventory = false;
    let p = machine_page_of(&m, &MachineOpts::default(), 0);
    let (pods, _) = says(table(&p, "pods"));
    assert_eq!(pods, "not read: prometheus down");
    assert!(table(&p, "pods").empty.is_none());
    let (inv, _) = says(table(&p, "inventory"));
    assert!(
        inv.starts_with("not collected: no node_inventory.prom"),
        "{inv}"
    );
    assert!(!p.iter().any(|s| s.id == "containers"));
}

#[test]
fn a_class_row_has_no_state_or_job_and_an_off_runner_is_amber() {
    let p = machine_page_of(&page(), &MachineOpts::default(), 0);
    let t = table(&p, "slots");
    let off = &t.rows[0].cells;
    assert_eq!((off[1].value.as_str(), off[1].tone), ("off", Tone::Warn));
    assert_eq!(off[3].value, "", "a fixed runner requests no cores");
    let class = &t.rows[1].cells;
    assert_eq!(class[0].tone, Tone::Dim);
    assert_eq!((class[1].value.as_str(), class[2].value.as_str()), ("", ""));
    assert_eq!(
        (class[3].value.as_str(), class[4].value.as_str()),
        ("9.0", "4.0G")
    );
}

#[test]
fn a_web_list_keeps_the_page_its_keys_ask_for() {
    let mut m = page();
    let live = m.live.as_mut().unwrap();
    let n = crate::layout::page_rows("infra/pods") + 10;
    live.pods = (0..n)
        .map(|i| Pod {
            pod: format!("p{i}"),
            ..Pod::default()
        })
        .collect();
    let q = [("hppg".to_string(), "2".to_string())].into();
    let p = machine_page_of(&m, &MachineOpts::of(&q), 0);
    let t = table(&p, "pods");
    assert_eq!(t.rows.len(), 10);
    assert_eq!(
        t.view
            .as_ref()
            .and_then(|v| v.pager.as_ref())
            .map(|p| p.page),
        Some(2)
    );
    let whole = machine_page_of(&m, &MachineOpts::default(), 0);
    assert_eq!(
        table(&whole, "pods").rows.len(),
        n,
        "the terminal pages none"
    );
}

#[test]
fn a_state_column_is_a_pill_and_a_cancel_reads_amber() {
    let mut p = page();
    p.recent = ["failure", "cancelled", "", "skipped"]
        .iter()
        .enumerate()
        .map(|(i, c)| RecentJob {
            id: i as u64,
            result: (*c).into(),
            ..RecentJob::default()
        })
        .collect();
    let lists = machine_page_of(&p, &MachineOpts::default(), 0);
    let t = table(&lists, "recent");
    let at = t.cols.iter().position(|c| c.key == "conclusion").unwrap();
    assert!(t.cols[at].pill);
    let got: Vec<(&str, Tone)> = t
        .rows
        .iter()
        .map(|r| (r.cells[at].value.as_str(), r.cells[at].tone))
        .collect();
    assert_eq!(
        got,
        [
            ("failure", Tone::Bad),
            ("cancelled", Tone::Warn),
            ("running", Tone::Dim),
            ("skipped", Tone::Dim)
        ]
    );
    for (id, key) in [("slots", "now"), ("alerts", "sev"), ("alerts", "state")] {
        assert!(
            table(&lists, id)
                .cols
                .iter()
                .any(|c| c.key == key && c.pill),
            "{id} {key}"
        );
    }
}
