//! The skills and landed ops (skills.rs, landed.rs), over the done items of a window:
//!
//! - `skills-json --days N --items FILE --outcomes-dir DIR --reds FILE [--no-reds] --ci FILE
//!   [--moved JSON] --skills-dir DIR`: skills_json's object, compact. items are the done items (the
//!   values `bench_read` printed), reds the rows `fleet-bench reds` printed (`--no-reds`: they could
//!   not be read), ci `pr-ci.jsonl`, moved ci_moved's map (each PR joins under the slug its repo
//!   moved to), skills-dir the skills a slash command may name.
//! - `landed-json --project P --days N --now EPOCH --items FILE --outcomes-dir DIR --reds FILE
//!   [--no-reds] --effect FILE --ingest FILE`: landed_json's object, compact; effect is
//!   `effect.jsonl`, ingest the chain event log (the lease holder's, as ingest_path reads it).
//! - `skills-table` and `landed-table`: that object, read on stdin, as the verb's text.

use super::{flags_only, moved, need, print, stdin_value, values_of, whole, Call, Fail};
use crate::bench::{items, landed, live, skills};
use fleet_base::json::Value;
use std::collections::HashMap;
use std::path::Path;

const COMMON: [&str; 5] = ["--days", "--items", "--outcomes-dir", "--reds", "--no-reds"];

/// The skills and landed ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    let j = match c.op.as_str() {
        "skills-table" | "landed-table" => return table(c).map(|()| true),
        "skills-json" => skills_json(c)?,
        "landed-json" => landed_json(c)?,
        _ => return Ok(false),
    };
    print(&(j.map_err(Fail::Read)?.to_json() + "\n"))?;
    Ok(true)
}

/// skills-table and landed-table: the report on stdin as its verb's text.
fn table(c: &Call) -> Result<(), Fail> {
    flags_only(c, &[])?;
    let j = stdin_value()?;
    print(&if c.op == "skills-table" {
        skills::table(&j)
    } else {
        landed::table(&j)
    })
}

/// What both reports read: the window, the done items, the outcome store and the reds.
struct Common {
    days: i64,
    items: Vec<Value>,
    outcomes: items::Outcomes,
    reds: HashMap<String, Value>,
    reds_read: bool,
}

fn common(c: &Call, extra: &[&str]) -> Result<Common, Fail> {
    flags_only(c, &[&COMMON[..], extra].concat())?;
    let outcomes =
        items::Outcomes::load(Path::new(need(c, "--outcomes-dir")?)).map_err(Fail::Read)?;
    // `--no-reds`: none could be read
    let (reds, reds_read) = match c.flag("--no-reds") {
        Some(_) => (HashMap::new(), false),
        None => (items::reds_by_slug(&values_of(c, "--reds")?), true),
    };
    Ok(Common {
        days: whole(c, "--days")?,
        items: values_of(c, "--items")?,
        outcomes,
        reds,
        reds_read,
    })
}

fn skills_json(c: &Call) -> Result<Result<Value, String>, Fail> {
    let m = common(c, &["--ci", "--moved", "--skills-dir"])?;
    let moved = moved(c)?;
    let ci = live::prefix(Path::new(need(c, "--ci")?));
    Ok(skills::report(&skills::Inputs {
        days: m.days,
        names: skills::names(Path::new(need(c, "--skills-dir")?)),
        items: &m.items,
        outcomes: &m.outcomes,
        reds: m.reds,
        reds_read: m.reds_read,
        ci: &ci,
        moved: &moved,
    }))
}

fn landed_json(c: &Call) -> Result<Result<Value, String>, Fail> {
    let m = common(c, &["--project", "--now", "--effect", "--ingest"])?;
    let log = crate::outcomes::read(Path::new(need(c, "--ingest")?)).map_err(Fail::Read)?;
    let (ev, effect) = (
        landed::events(&log),
        live::prefix(Path::new(need(c, "--effect")?)),
    );
    Ok(landed::report(&landed::Inputs {
        project: need(c, "--project")?,
        days: m.days,
        now: whole(c, "--now")?,
        items: &m.items,
        events: &ev,
        outcomes: &m.outcomes,
        effect: &effect,
        reds: m.reds,
        reds_read: m.reds_read,
    }))
}
