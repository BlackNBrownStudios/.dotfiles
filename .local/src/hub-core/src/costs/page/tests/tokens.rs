//! Where the tokens go, and what Langfuse sees.

use super::*;
use crate::tokens::{Langfuse, LangfuseView, LfModel, LfTool, Share as ToolShare, Split, Tokens};

fn tool(name: &str, slot: Option<usize>, parts: Vec<ToolShare>) -> ToolShare {
    ToolShare {
        tool: name.into(),
        calls: 3,
        chars: 2000,
        share: 0.25,
        carried_tokens: 4000,
        slot,
        parts,
        ..ToolShare::default()
    }
}

/// Bash (two parts), Read (none) and an Other row that holds one.
fn split() -> Split {
    Split {
        tools: vec![
            tool(
                "Bash",
                Some(1),
                vec![tool("sed", Some(3), vec![]), tool("grep", None, vec![])],
            ),
            tool("Read", None, vec![]),
            ToolShare {
                other: true,
                ..tool("Other (4 tools)", Some(0), vec![tool("Edit", None, vec![])])
            },
        ],
        table: Some(summary()),
        ..Split::default()
    }
}

fn opened(paths: &[&str]) -> Box<Table> {
    let open: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
    let Part::Table(t) = tool_table(&split(), &open) else {
        panic!("a table");
    };
    t
}

fn first_cells(t: &Table) -> Vec<&str> {
    t.rows.iter().map(|r| r.cells[0].value.as_str()).collect()
}

#[test]
fn a_duration_turns_to_seconds_at_one_second() {
    assert_eq!((ms(999), ms(1000)), ("999ms".into(), "1.0s".into()));
    assert_eq!(ms(17_500), "17.5s");
}

#[test]
fn a_tool_row_opens_to_its_parts_by_its_path() {
    let t = opened(&[]);
    is_searchable(&t, "t", "costs-tok");
    assert!(t.empty.is_some());
    assert_eq!(first_cells(&t), ["Bash", "Read", "Other (4 tools)"]);
    assert_eq!(cells(&t)[0], "Bash | 3 | 2k ch | 25.0% | 4k | - | -");
    let opens: Vec<Option<bool>> = t.rows.iter().map(|r| r.opens).collect();
    assert_eq!(opens, [Some(false), None, Some(false)]);

    let t = opened(&["Bash", "Read", "Other"]);
    assert_eq!(
        first_cells(&t),
        ["Bash", "sed", "grep", "Read", "Other (4 tools)", "Edit"]
    );
    let depths: Vec<usize> = t.rows.iter().map(|r| r.depth).collect();
    assert_eq!(depths, [0, 1, 1, 0, 0, 1]);
    assert_eq!((t.rows[0].kind, t.rows[0].opens), (Kind::Sel, Some(true)));
    assert_eq!(
        t.rows[3].kind,
        Kind::Plain,
        "a row with no part never opens"
    );
    let picks: Vec<Option<&str>> = t
        .rows
        .iter()
        .map(|r| r.go.as_ref().map(|g| g.pick.as_str()))
        .collect();
    assert_eq!(
        picks,
        [Some("Bash"), None, None, None, Some("Other"), None],
        "the Other row's count is not in its key"
    );
}

#[test]
fn a_tool_keeps_its_slots_colour_and_a_part_takes_its_place() {
    let t = opened(&["Bash"]);
    let hues: Vec<&str> = t
        .rows
        .iter()
        .map(|r| r.cells[3].meter.unwrap().hue.unwrap())
        .collect();
    assert_eq!(hues, ["c2", "c1", "c2", OTHER, OTHER]);
    assert_eq!(t.rows[0].cells[3].meter.unwrap().frac, 0.25);
}

#[test]
fn a_tools_time_is_its_total_and_its_average_call() {
    let time = |ms, timed| {
        let mut s = split();
        s.tools.truncate(1);
        (s.tools[0].ms, s.tools[0].timed) = (ms, timed);
        let Part::Table(t) = tool_table(&s, &[]) else {
            panic!("a table");
        };
        format!("{} {}", t.rows[0].cells[5].value, t.rows[0].cells[6].value)
    };
    assert_eq!(time(500, 0), "- -", "no call was timed");
    assert_eq!(time(900, 2), "900ms 450ms");
    assert_eq!(time(90_000, 3), "1m 30.0s");
}

fn seen(langfuse: LangfuseView, stale: bool) -> Built {
    langfuse_of(Some(Tokens {
        date: "2027-01-14".into(),
        stale,
        langfuse,
        ..Tokens::default()
    }))
    .expect("a snapshot has the section")
}

fn langfuse_of(tokens: Option<Tokens>) -> Option<Built> {
    langfuse(&Board {
        tokens,
        ..fixture()
    })
}

fn read() -> Langfuse {
    Langfuse {
        tools: vec![LfTool {
            tool: "Bash".into(),
            calls: 9,
            p50_ms: 40,
            p95_ms: 2000,
            total_s: 120,
        }],
        tool_error_share: Some(0.05),
        gateway_cost_usd: 12.0,
        gateway_models: vec![LfModel {
            model: "opus".into(),
            cost_usd: 12.0,
            ..LfModel::default()
        }],
        ..Langfuse::default()
    }
}

#[test]
fn langfuse_shows_the_slowest_tools_and_dates_a_stale_read() {
    assert!(langfuse_of(None).is_none());
    let view = || LangfuseView {
        figures: Some(read()),
        table: Some(summary()),
        ..LangfuseView::default()
    };
    let cost = usd_opt(Some(12.0));
    let says = format!("tool errors 5.0%, gateway errors -, gateway cost {cost}");
    let (h, parts) = seen(view(), false);
    let h = h.unwrap();
    assert_eq!(h.tone, Tone::Plain);
    assert_eq!(h.says.unwrap().full(), says);
    assert_eq!(h.fold.unwrap().key, "langfuse");
    let t = only_table(&parts);
    is_searchable(t, "l", "costs-slow");
    assert_eq!(cells(t), ["Bash | 9 | 40ms | 2.0s | 2m"]);

    let h = seen(view(), true).0.unwrap();
    assert_eq!(h.tone, Tone::Warn);
    assert_eq!(h.says.unwrap().full(), format!("stale 2027-01-14: {says}"));
}

#[test]
fn a_snapshot_with_no_langfuse_figures_says_why() {
    let why = |w: Option<&str>| {
        let view = LangfuseView {
            why: w.map(Shown::note),
            ..LangfuseView::default()
        };
        let (h, parts) = seen(view, false);
        assert_eq!(h.unwrap().tone, Tone::Warn);
        let Part::Tiles { tiles } = &parts[0] else {
            panic!("a tile");
        };
        tiles[0].sub[0].text.full().to_string()
    };
    assert_eq!(why(Some("no key")), "no key");
    assert_eq!(why(None), NO_LANGFUSE);
}

#[test]
fn the_gateway_line_names_its_dearest_models_and_counts_the_rest() {
    let dearest = |f: &Langfuse| {
        let parts = [langfuse_errors(f)];
        let line = said(&parts).last().unwrap().to_string();
        line.rsplit_once("dearest: ").unwrap().1.to_string()
    };
    let opus = format!("opus {}", usd_opt(Some(12.0)));
    assert_eq!(dearest(&read()), opus);
    let f = Langfuse {
        gateway_other_models: 2,
        ..read()
    };
    assert_eq!(dearest(&f), format!("{opus}, 2 more"));
    assert_eq!(dearest(&Langfuse::default()), "none");
}

#[test]
fn partial_error_classes_are_warned() {
    let warned = |truncated| {
        let Part::Fold { parts, .. } = langfuse_errors(&Langfuse {
            truncated,
            ..read()
        }) else {
            panic!("a fold");
        };
        let Part::Line { runs } = &parts[0] else {
            panic!("a line");
        };
        runs.iter().any(|r| r.tone == Tone::Warn)
    };
    assert!(warned(true) && !warned(false));
}
