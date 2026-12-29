use super::*;
use std::cell::RefCell;

/// `fleet-bench models --json`, cut to the fields the lanes read.
const MODELS: &str = r#"{"days":7,"models":[
  {"model":"astra","run_type":"codex","harnesses":["codex"],"done":1,"landed":1,"landed_n":1,"redo":1,"cost_usd":null,"work_usd":null,"priced":0,"source":"-"},
  {"model":"glm","run_type":"opencode","harnesses":["opencode","opencode-go"],"done":0,"landed":0,"landed_n":0,"redo":3,"cost_usd":null,"work_usd":null,"priced":0,"source":"-"},
  {"model":"opus","run_type":"claude","harnesses":["claude","claude-lazer"],"done":10,"landed":6,"landed_n":8,"redo":2,"cost_usd":42.0,"work_usd":30.0,"priced":6,"source":"list"},
  {"model":"sol","run_type":"codex","harnesses":["codex"],"done":4,"landed":3,"landed_n":4,"redo":1,"cost_usd":null,"work_usd":null,"priced":0,"source":"-"},
  {"model":"unrecorded","run_type":"claude","harnesses":["claude"],"done":1,"landed":1,"landed_n":1,"redo":0,"source":"-"}
]}"#;

/// Answers the models command from its fixture, or fails it, and counts the runs.
struct Fake {
    models: Result<&'static str, &'static str>,
    calls: RefCell<usize>,
}

impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        *self.calls.borrow_mut() += 1;
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        let r = match a.as_slice() {
            ["fleet-bench", "models", "--json"] => self.models,
            _ => panic!("unexpected argv {a:?}"),
        };
        r.map(str::to_string).map_err(str::to_string)
    }
}

fn fake(models: Result<&'static str, &'static str>) -> Fake {
    Fake {
        models,
        calls: RefCell::new(0),
    }
}

fn lane<'a>(l: &'a Lanes, name: &str) -> &'a Lane {
    l.rows.iter().find(|r| r.name() == name).unwrap_or_else(|| {
        panic!(
            "no lane {name}: {:?}",
            l.rows.iter().map(Lane::name).collect::<Vec<_>>()
        )
    })
}

#[test]
fn each_models_row_is_a_lane_with_its_real_work() {
    let l = gather(&fake(Ok(MODELS)), 100);
    assert!(l.errors.is_empty(), "{:?}", l.errors);
    assert_eq!(l.work_days, Some(7));
    let sol = lane(&l, "codex/sol");
    assert_eq!(
        Lane::COLUMNS
            .iter()
            .map(|c| sol.cell(c))
            .collect::<Vec<_>>(),
        ["codex", "sol", "4", "75%", "1", "-"]
    );
    let opus = lane(&l, "claude/opus");
    assert_eq!(
        (opus.items, opus.landed, opus.per_pr),
        (Some(10), Some(0.75), Some(5.0))
    );
    // `unrecorded` is never a lane, and each lane sits under its run type's first harness.
    let names: Vec<String> = l.rows.iter().map(Lane::name).collect();
    assert_eq!(
        names,
        ["claude/opus", "codex/astra", "codex/sol", "opencode/glm"]
    );
}

/// Negative control: a lane whose models row has no done items shows `-`, never 0.
#[test]
fn no_real_work_reads_as_a_dash_not_zero() {
    let l = gather(&fake(Ok(MODELS)), 100);
    let glm = lane(&l, "opencode/glm");
    assert_eq!(
        (
            glm.cell("items"),
            glm.cell("landed"),
            glm.cell("redo"),
            glm.cell("per_pr")
        ),
        ("-".into(), "-".into(), "-".into(), "-".into())
    );
    assert!(!glm.in_state("work"));
}

#[test]
fn a_failed_read_is_named_and_draws_no_lanes() {
    let l = gather(&fake(Ok("not json")), 100);
    assert!(
        l.errors[0].full().starts_with("fleet-bench models"),
        "{:?}",
        l.errors
    );
    assert!(l.rows.is_empty());
}

#[test]
fn the_table_filters_by_its_chips_and_facets() {
    use crate::table::View;
    let l = gather(&fake(Ok(MODELS)), 100);
    let work = View::new::<Lane>("", "work", "", "").apply(&l.rows);
    assert_eq!(work.len(), 3);
    let codex = View::new::<Lane>("harness:codex", "all", "", "").apply(&l.rows);
    assert_eq!(codex.len(), 2);
}

#[test]
fn a_whole_read_is_kept_for_its_window_and_a_failed_one_never() {
    let dir = std::env::temp_dir().join(format!("hub-agent-lanes-{}", std::process::id()));
    let path = dir.join("agent-lanes.json");
    let _ = std::fs::remove_dir_all(&dir);

    let failed = fake(Err("no fleet-bench"));
    assert!(!crate::kept::read_with::<Lanes>(&failed, &path, 1000)
        .errors
        .is_empty());
    assert!(!path.exists(), "a failed read is not kept");

    let ok = fake(Ok(MODELS));
    let keep = <Lanes as crate::kept::Kept>::KEEP_SECS;
    assert_eq!(
        crate::kept::read_with::<Lanes>(&ok, &path, 1000).rows.len(),
        4
    );
    assert_eq!(
        crate::kept::read_with::<Lanes>(&ok, &path, 1000 + keep - 1).at,
        1000
    );
    assert_eq!(*ok.calls.borrow(), 1, "a kept read runs no command again");
    assert_eq!(
        crate::kept::read_with::<Lanes>(&ok, &path, 1000 + keep).at,
        1000 + keep
    );
    assert_eq!(*ok.calls.borrow(), 2, "a stale read runs it again");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_lanes_model_opens_its_harness_and_model_and_no_other_cell_links() {
    let l = gather(&fake(Ok(MODELS)), 100);
    let query = |r: &Lane| match r.link("model") {
        Some(Link::To(Kind::SessionsView, q)) => Some(q),
        _ => None,
    };
    let q = |name: &str| query(lane(&l, name));
    assert_eq!(q("codex/sol").as_deref(), Some("harness:=codex model:=sol"));
    assert_eq!(
        q("claude/opus").as_deref(),
        Some("harness:=claude harness:=claude-lazer model:=opus"),
        "every harness its items count"
    );
    assert_eq!(
        q("opencode/glm").as_deref(),
        Some("harness:=opencode model:=glm"),
        "no real work counted: its own harness only"
    );
    let default = Lane {
        harness: "claude".into(),
        ..Lane::default()
    };
    assert_eq!(
        query(&default).as_deref(),
        Some("harness:=claude"),
        "the default model has no name to filter by"
    );
    for c in Lane::COLUMNS.iter().filter(|c| **c != "model") {
        assert!(lane(&l, "codex/sol").link(c).is_none(), "{c}");
    }
}
