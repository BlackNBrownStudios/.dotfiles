//! The store ops of an add's resolve and admit steps (addsteps.rs): what lib/add.sh's add_resolve and
//! add_admit call, and the project and weight reads other verbs share (project_resolve, weight_of).
//! Each takes its values as flags (a title may start with `-`), the task text on stdin (it can pass
//! the 128 KiB one argument may hold); add-admit also reads the hold world (`cli::HOLD_WORLD`).
//!
//! Exit: 0 done (a record `<field>\x1f...\x1e` on stdout, or one word); 1 the op's own no (a project
//! nothing resolves); 64 a call, or a refusal printed as `agent-queue: <why>`, which store_rc ends
//! the add on as die did.

use super::addops::{map, sh};
use super::addsteps::{self, Admit, Resolve};
use super::admitops::v;
use super::cli::{hold_world, only_world, EX_NO};
use super::{additem, admission};
use crate::call::Call;
use agent_core::admission::Table;
use project_map::Registry;
use std::io::{Read, Write};
use std::path::PathBuf;

/// The ops, each with whether it reads the hold world, and its own flags.
const OPS: [(&str, bool, &[&str]); 4] = [
    (
        "add-resolve",
        false,
        &[
            "--map",
            "--project",
            "--from",
            "--row",
            "--epic",
            "--want",
            "--plan",
            "--title",
            "--slug",
            "--weight",
            "--mode",
            "--phases",
        ],
    ),
    (
        "add-admit",
        true,
        &[
            "--slug",
            "--running",
            "--after",
            "--tags",
            "--mode",
            "--from",
            "--from-given",
            "--title",
            "--line",
            "--pr",
            "--caller-item",
            "--pull",
            "--pulled",
            "--rows-filed",
            "--keep-after",
            "--own-pr-set",
        ],
    ),
    ("project-resolve", false, &["--map"]),
    (
        "add-weight",
        false,
        &["--map", "--project", "--mode", "--phases"],
    ),
];

/// The map file `--map` names (the entry's AQ_MAP), else the one every reader finds.
fn map_file(c: &Call) -> PathBuf {
    match v(c, "--map") {
        "" => project_map::map_path(),
        m => m.into(),
    }
}

fn stdin_text(op: &str) -> Result<String, String> {
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| format!("{op}: the task text on stdin: {e}"))?;
    Ok(text)
}

/// One record: the fields joined by `\x1f`, ended by `\x1e` (a field may hold a newline).
fn record(fields: &[&str]) {
    let _ = std::io::stdout()
        .lock()
        .write_all(format!("{}\x1e", fields.join("\x1f")).as_bytes());
}

fn flag(b: bool) -> &'static str {
    if b {
        "1"
    } else {
        ""
    }
}

/// `add-resolve`: `project\x1fresolved\x1fnamed\x1fnamed_project\x1fweight\x1fslug\x1fslug_from_text\x1e`.
fn op_add_resolve(c: &Call) -> Result<i32, String> {
    let text = stdin_text("add-resolve")?;
    let (file, reg) = (map_file(c), map(c));
    let r = Resolve {
        project: v(c, "--project"),
        from: v(c, "--from"),
        row: v(c, "--row"),
        epic: v(c, "--epic"),
        want: v(c, "--want"),
        plan: v(c, "--plan"),
        title: v(c, "--title"),
        slug: v(c, "--slug"),
        weight: v(c, "--weight"),
        mode: v(c, "--mode"),
        phases: v(c, "--phases"),
        text: &text,
    };
    let got = addsteps::resolve(&file, reg.as_ref(), &r, || {
        additem::cwd_project(reg.as_ref(), &sh)
    })?;
    record(&[
        &got.project,
        &got.resolved,
        &got.named,
        &got.named_project,
        &got.weight,
        &got.slug,
        flag(got.slug_from_text),
    ]);
    Ok(0)
}

/// `add-admit`: `from\x1fafter\x1funder_way\x1frows\x1fhold\x1fgates\x1e`, `after` being the item
/// slugs it waits on.
fn op_add_admit(c: &Call) -> Result<i32, String> {
    let text = stdin_text("add-admit")?;
    let w = hold_world(c)?;
    let on = |k| !v(c, k).is_empty();
    let a = Admit {
        slug: c.need("--slug")?,
        running: on("--running"),
        after: v(c, "--after"),
        tags: v(c, "--tags"),
        mode: v(c, "--mode"),
        from: v(c, "--from"),
        from_given: on("--from-given"),
        title: v(c, "--title"),
        line: v(c, "--line"),
        pr: v(c, "--pr"),
        text: &text,
        caller_item: v(c, "--caller-item"),
        pull: on("--pull"),
        pulled: on("--pulled"),
        rows_filed: v(c, "--rows-filed"),
        keep_after: v(c, "--keep-after"),
        own_pr_set: v(c, "--own-pr-set"),
    };
    let land_pull = || admission::pull_ok(&Table::load_or_none(), &["land-step"]).unwrap_or(false);
    let got = addsteps::admit(&w, &a, land_pull)?;
    record(&[
        &got.from,
        &got.after,
        flag(got.under_way),
        &got.rows,
        &got.hold,
        &got.gates,
    ]);
    Ok(0)
}

/// `project-resolve <name>`: the project an item under that name is filed under, exit 1 for none.
fn op_project_resolve(c: &Call) -> Result<i32, String> {
    let reg: Option<Registry> = map(c);
    Ok(
        match addsteps::project_resolve(&map_file(c), reg.as_ref(), c.word(0, "a project")?) {
            Some(p) => {
                println!("{p}");
                0
            }
            None => EX_NO,
        },
    )
}

/// The op `c` names, none when it is not one of these.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    let (_, world, own) = OPS.iter().find(|(o, _, _)| *o == c.op)?;
    let flags = if *world {
        only_world(c, own)
    } else {
        c.only(own)
    };
    if let Err(e) = flags {
        return Some(Err(e));
    }
    Some(match c.op.as_str() {
        "add-resolve" => op_add_resolve(c),
        "add-admit" => op_add_admit(c),
        "project-resolve" => op_project_resolve(c),
        "add-weight" => {
            let reg = map(c);
            println!(
                "{}",
                addsteps::weight_of(
                    reg.as_ref(),
                    v(c, "--project"),
                    v(c, "--mode"),
                    v(c, "--phases")
                )
            );
            Ok(0)
        }
        _ => unreachable!("OPS lists every op"),
    })
}
