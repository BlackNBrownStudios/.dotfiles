use super::*;
use std::cell::RefCell;

/// `fleet-bench canary list --by harness,model --json` lines, as fleet-bench prints them.
const CANARY: &str = r#"{"harness":"claude","model":null,"effort":null,"runs":23,"not_run":0,"instrument":0,"tasks":20,"pass_rate":0.826,"pass_ci":{"lo":0.63,"hi":0.93},"claude_pass_rate_same":null,"vs_claude":null,"min_per_run":4.0}
{"harness":"claude","model":"claude-opus-5-5","effort":null,"runs":1,"pass_rate":1,"pass_ci":{"lo":0.21,"hi":1},"claude_pass_rate_same":null,"vs_claude":null}
{"harness":"claude","model":"opus","effort":null,"runs":66,"pass_rate":0.682,"pass_ci":{"lo":0.56,"hi":0.78},"claude_pass_rate_same":null,"vs_claude":null}
{"harness":"codex","model":"sol","effort":"high","runs":162,"not_run":0,"instrument":0,"tasks":40,"pass_rate":0.691,"pass_ci":{"lo":0.62,"hi":0.76},"claude_pass_rate_same":0.65,"claude_same_ci":{"lo":0.57,"hi":0.72},"vs_claude":"overlap","joined":150,"min_per_run":9.5,"turns_per_run":30,"cost_per_run":null,"tokens_per_run":100}
{"harness":"opencode-go","model":"glm","effort":null,"runs":13,"pass_rate":0.077,"pass_ci":{"lo":0.01,"hi":0.33},"claude_pass_rate_same":0.61,"vs_claude":"below"}
"#;

/// `fleet-bench models --json`, cut to the fields the join reads.
const MODELS: &str = r#"{"days":7,"models":[
  {"model":"astra","run_type":"codex","harnesses":["codex"],"done":1,"landed":1,"landed_n":1,"redo":1,"cost_usd":null,"work_usd":null,"priced":0,"source":"-"},
  {"model":"glm","run_type":"opencode","harnesses":["opencode","opencode-go"],"done":0,"landed":0,"landed_n":0,"redo":3,"cost_usd":null,"work_usd":null,"priced":0,"source":"-"},
  {"model":"opus","run_type":"claude","harnesses":["claude","claude-lazer"],"done":10,"landed":6,"landed_n":8,"redo":2,"cost_usd":42.0,"work_usd":30.0,"priced":6,"source":"list"},
  {"model":"sol","run_type":"codex","harnesses":["codex"],"done":4,"landed":3,"landed_n":4,"redo":1,"cost_usd":null,"work_usd":null,"priced":0,"source":"-"},
  {"model":"unrecorded","run_type":"claude","harnesses":["claude"],"done":1,"landed":1,"landed_n":1,"redo":0,"source":"-"}
]}"#;

/// Answers each command from its fixture, or fails the ones named, and counts the runs.
struct Fake {
    canary: Result<&'static str, &'static str>,
    models: Result<&'static str, &'static str>,
    calls: RefCell<usize>,
}

impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        *self.calls.borrow_mut() += 1;
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        let r = match a.as_slice() {
            ["fleet-bench", "canary", "list", "--by", "harness,model", "--json"] => self.canary,
            ["fleet-bench", "models", "--json"] => self.models,
            _ => panic!("unexpected argv {a:?}"),
        };
        r.map(str::to_string).map_err(str::to_string)
    }
}

fn fake(
    canary: Result<&'static str, &'static str>,
    models: Result<&'static str, &'static str>,
) -> Fake {
    Fake {
        canary,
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
fn a_canary_lane_carries_the_real_work_of_its_harness_and_model() {
    let l = gather(&fake(Ok(CANARY), Ok(MODELS)), 100);
    assert!(l.errors.is_empty(), "{:?}", l.errors);
    assert_eq!(l.work_days, Some(7));
    let sol = lane(&l, "codex/sol@high");
    assert_eq!(
        [
            "runs",
            "pass",
            "claude",
            "vs_claude",
            "min_run",
            "items",
            "landed",
            "redo",
            "per_pr"
        ]
        .map(|c| sol.cell(c)),
        [
            "162",
            "69% (62-76)",
            "65%",
            "overlap",
            "9.5",
            "4",
            "75%",
            "1",
            "-"
        ]
    );
    // The full id and the alias are one model to the models read: both lanes carry opus's work.
    for name in ["claude/claude-opus-5-5", "claude/opus"] {
        let o = lane(&l, name);
        assert_eq!(
            (o.items, o.landed, o.per_pr),
            (Some(10), Some(0.75), Some(5.0)),
            "{name}"
        );
    }
}

#[test]
fn a_lane_in_only_one_source_still_shows_and_lacks_the_others_columns() {
    let l = gather(&fake(Ok(CANARY), Ok(MODELS)), 100);
    // Only real work knows astra: its run type's first harness, no canary columns.
    let astra = lane(&l, "codex/astra");
    assert_eq!((astra.runs, astra.items), (None, Some(1)));
    assert_eq!(astra.cell("pass"), "-");
    // Only the canaries know claude's default model: no models row names a blank model.
    let dflt = lane(&l, "claude/default");
    assert_eq!((dflt.runs, dflt.items, dflt.redo), (Some(23), None, None));
    assert_eq!(dflt.cell("landed"), "-");
    // A joined models row is no lane of its own, and `unrecorded` is never one.
    let names: Vec<String> = l.rows.iter().map(Lane::name).collect();
    assert_eq!(
        names,
        [
            "claude/default",
            "claude/claude-opus-5-5",
            "claude/opus",
            "codex/astra",
            "codex/sol@high",
            "opencode-go/glm"
        ]
    );
}

/// fleet-bench keys a lane on its context too: a `minimal` run is a row of its own, named so.
#[test]
fn a_context_lane_is_its_own_row_named_with_its_context() {
    const CTX: &str = r#"{"harness":"claude","model":"opus","effort":null,"runs":66,"pass_rate":0.682}
{"harness":"claude","model":"opus","effort":null,"context":"minimal","runs":1,"pass_rate":1}
"#;
    let l = gather(&fake(Ok(CTX), Ok(MODELS)), 100);
    let names: Vec<String> = l.rows.iter().map(Lane::name).collect();
    assert_eq!(
        names,
        [
            "claude/opus",
            "claude/opus#minimal",
            "codex/astra",
            "codex/sol",
            "opencode/glm"
        ]
    );
    assert_eq!(lane(&l, "claude/opus#minimal").cell("context"), "minimal");
    assert_eq!(lane(&l, "claude/opus").cell("context"), "-");
}

/// Negative control: a lane whose models row has no done items shows `-`, never 0.
#[test]
fn no_real_work_reads_as_a_dash_not_zero() {
    let l = gather(&fake(Ok(CANARY), Ok(MODELS)), 100);
    let glm = lane(&l, "opencode-go/glm");
    assert_eq!(
        (
            glm.cell("items"),
            glm.cell("landed"),
            glm.cell("redo"),
            glm.cell("per_pr")
        ),
        ("-".into(), "-".into(), "-".into(), "-".into())
    );
    assert!(!glm.in_state("work") && glm.in_state("below") && glm.in_state("canary"));
}

#[test]
fn a_failed_source_is_named_and_the_others_rows_still_show() {
    let l = gather(&fake(Err("fleet-bench: not found"), Ok(MODELS)), 100);
    assert_eq!(l.errors.len(), 1);
    assert!(
        l.errors[0].full().starts_with("fleet-bench canary list"),
        "{:?}",
        l.errors
    );
    assert!(l.rows.iter().all(|r| r.runs.is_none()) && !l.rows.is_empty());
    let l = gather(&fake(Ok(CANARY), Ok("not json")), 100);
    assert!(
        l.errors[0].full().starts_with("fleet-bench models"),
        "{:?}",
        l.errors
    );
    assert!(l.rows.iter().all(|r| r.items.is_none()) && l.rows.len() == 5);
}

#[test]
fn the_table_filters_by_its_chips_and_facets() {
    use crate::table::View;
    let l = gather(&fake(Ok(CANARY), Ok(MODELS)), 100);
    let below = View::new::<Lane>("", "below", "", "").apply(&l.rows);
    assert_eq!(
        below.iter().map(|r| r.name()).collect::<Vec<_>>(),
        ["opencode-go/glm"]
    );
    let codex = View::new::<Lane>("harness:codex", "all", "", "").apply(&l.rows);
    assert_eq!(codex.len(), 2);
}

#[test]
fn a_whole_read_is_kept_for_its_window_and_a_partial_one_never() {
    let dir = std::env::temp_dir().join(format!("hub-agent-lanes-{}", std::process::id()));
    let path = dir.join("agent-lanes.json");
    let _ = std::fs::remove_dir_all(&dir);

    let partial = fake(Err("no fleet-bench"), Ok(MODELS));
    assert!(!crate::kept::read_with::<Lanes>(&partial, &path, 1000)
        .errors
        .is_empty());
    assert!(!path.exists(), "a partial read is not kept");

    let ok = fake(Ok(CANARY), Ok(MODELS));
    let keep = <Lanes as crate::kept::Kept>::KEEP_SECS;
    assert_eq!(
        crate::kept::read_with::<Lanes>(&ok, &path, 1000).rows.len(),
        6
    );
    assert_eq!(
        crate::kept::read_with::<Lanes>(&ok, &path, 1000 + keep - 1).at,
        1000
    );
    assert_eq!(
        *ok.calls.borrow(),
        2,
        "a kept read runs neither command again"
    );
    assert_eq!(
        crate::kept::read_with::<Lanes>(&ok, &path, 1000 + keep).at,
        1000 + keep
    );
    assert_eq!(*ok.calls.borrow(), 4, "a stale read runs both again");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_lanes_model_opens_its_harness_and_model_and_no_other_cell_links() {
    let l = gather(&fake(Ok(CANARY), Ok(MODELS)), 100);
    let query = |r: &Lane| match r.link("model") {
        Some(Link::To(Kind::SessionsView, q)) => Some(q),
        _ => None,
    };
    let q = |name: &str| query(lane(&l, name));
    assert_eq!(
        q("codex/sol@high").as_deref(),
        Some("harness:=codex model:=sol")
    );
    assert_eq!(
        q("claude/claude-opus-5-5").as_deref(),
        Some("harness:=claude harness:=claude-lazer model:=opus"),
        "the key a session row carries, and every harness its items count"
    );
    assert_eq!(
        q("opencode-go/glm").as_deref(),
        Some("harness:=opencode-go model:=glm"),
        "no real work counted: its own harness only"
    );
    let default = l
        .rows
        .iter()
        .find(|r| r.harness == "claude" && r.model.is_empty())
        .unwrap();
    assert_eq!(
        query(default).as_deref(),
        Some("harness:=claude"),
        "the default model has no name to filter by"
    );
    for c in Lane::COLUMNS.iter().filter(|c| **c != "model") {
        assert!(lane(&l, "codex/sol@high").link(c).is_none(), "{c}");
    }
}
