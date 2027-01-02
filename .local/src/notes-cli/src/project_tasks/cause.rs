//! A machine-filed row's cause: the stable key of the fault it is about, in the row's marker
//! (`<!-- id:ar-142 cause:<id> origin:<writer> -->`), where no title edit reaches it. `ptask add
//! --cause` stamps it, intake twins a row by it before its title, and `ptask retire` closes the
//! rows of one writer whose cause left that writer's live set (notes-cli docs/board.md, "The task row", cause).

use super::*;
use crate::admission;
use agent_core::day;

/// The marker key of a row's cause.
pub(crate) const CAUSE: &str = "cause:";

/// The marker key of the writer that filed a caused row: the one `ptask retire --origin` reads.
pub(crate) const ORIGIN: &str = "origin:";

/// The origin fleet-triage files a red's row under (`WRITER` in fleet src/triage/mod.rs).
/// fleet-triage's retire (fleet src/triage/retire.rs) closes the row once the red clears.
pub(super) const ORIGIN_RED: &str = "fleet-bench";

/// The program that files [`ORIGIN_RED`]'s rows, so it vouches for that name as well as its own.
pub(super) const RED_TOOL: &str = "fleet-triage";

/// The causes the retro files under the same origin: work to do once, no red, and its
/// `retire` skips a started row, so these rows close with their last child.
const RETRO_CAUSES: [&str; 2] = ["check.lesson:", "kpi:"];

/// The origins whose rows another record owns, so they carry no cause: each passes the cause door
/// only while its admission row is active. The ask's name is agent-ask's own `--origin`; a landed
/// PR's record row is its item's, and agent-land closes it in the same landing.
const OWNED_ORIGINS: [(&str, &str); 6] = [
    (ORIGIN_PLAN, admission::CAUSE_PLAN),
    (crate::ingest::ORIGIN_STORY, admission::CAUSE_STORY),
    ("agent-ask", admission::CAUSE_ASK),
    ("project-stage-check", admission::CAUSE_STAGE),
    ("comms", admission::CAUSE_MAIL),
    (ORIGIN_LANDED, admission::ADMIT_LANDED),
];

/// The longest cause id taken: a hash, a unit or a watch name fits well inside it.
// limit(size): one word in a row's marker; no work waits on it
const MAX_LEN: usize = 128;

/// A row's cause and the writer that keyed it.
#[derive(Clone, Debug, PartialEq)]
pub struct Cause {
    pub(crate) id: String,
    pub(crate) origin: String,
}

impl Cause {
    /// The cause a row or an outbox line carries in its marker, when it carries both tokens.
    pub(crate) fn of(line: &str) -> Option<Cause> {
        Some(Cause {
            id: md::marker_token(line, CAUSE)?.to_string(),
            origin: md::marker_token(line, ORIGIN)?.to_string(),
        })
    }

    /// Is this the row of a red: open until triage reads the red clear.
    pub(crate) fn is_red(&self) -> bool {
        self.origin == ORIGIN_RED && !RETRO_CAUSES.iter().any(|c| self.id.starts_with(c))
    }

    /// The marker tokens this cause stamps.
    pub(crate) fn tokens(&self) -> [String; 2] {
        [
            format!("{CAUSE}{}", self.id),
            format!("{ORIGIN}{}", self.origin),
        ]
    }

    /// `line` with this cause in its marker, unless it already names a cause.
    pub(crate) fn stamp(&self, line: &str) -> String {
        if md::marker_token(line, CAUSE).is_some() {
            return line.to_string();
        }
        self.tokens()
            .iter()
            .fold(line.to_string(), |l, t| md::add_marker(&l, t))
    }
}

/// A `--cause` id or the writer name stamped beside it, as a marker token takes it: one word of
/// letters, digits and `._:/@+=-`, at most [`MAX_LEN`] long, so it can neither split the marker
/// nor close it, and reads back as written.
pub(crate) fn marker_word(raw: &str, flag: &str) -> Result<String> {
    let w = raw.trim();
    let ok = |c: char| c.is_ascii_alphanumeric() || "._:/@+=-".contains(c);
    if w.is_empty() || w.len() > MAX_LEN || !w.chars().all(ok) || w.contains("--") {
        bail!("{flag} '{raw}' is not a cause key word (one word of letters, digits and ._:/@+=-, at most {MAX_LEN} long, no `--`), so nothing was added");
    }
    Ok(w.to_string())
}

/// Refuse a `cause:` or `origin:` marker token in a caller's text: only [`Writer::caused`] stamps
/// one, for a named writer, so no typed line can file a row as another writer's cause.
pub(crate) fn refuse_carried_cause(text: &str) -> Result<()> {
    if md::marker_token(text, CAUSE).is_some() || md::marker_token(text, ORIGIN).is_some() {
        bail!("cause: and origin: are the marker notes writes for `--cause`, never a caller's text, so nothing was added");
    }
    Ok(())
}

/// The open row of `content` with cause `c`: the same id from the same writer, since two writers'
/// ids are two namespaces.
pub(super) fn cause_twin<'a>(content: &'a str, c: &Cause) -> Option<&'a str> {
    sheet::identity_rows(content)
        .into_iter()
        .map(|(_, l)| l)
        .find(|l| Cause::of(l).as_ref() == Some(c))
}

/// `content` without the open rows keyed by a cause other than `c`: a row keyed by another
/// cause is another fault, however alike its title, so no title twin check may name it.
pub(super) fn other_causes_out(content: &str, c: &Cause) -> String {
    let mut out: String = content
        .lines()
        .filter(|l| !(md::is_open_task(l) && Cause::of(l).is_some_and(|o| &o != c)))
        .collect::<Vec<_>>()
        .join("\n");
    if content.ends_with('\n') {
        out.push('\n');
    }
    out
}

impl Writer {
    /// This writer, keying its row by the cause `id` (`ptask add --cause`). Only a named writer
    /// may: `ptask retire` closes a row by the writer that filed it, so a row no writer owns
    /// would never close.
    pub fn caused(self, id: Option<&str>) -> Result<Writer> {
        let Some(raw) = id else {
            return Ok(self);
        };
        let id = marker_word(raw, "--cause")?;
        let Some(name) = self.name.as_deref() else {
            bail!("--cause needs a named writer (a runner, or an --origin this process vouches for): `ptask retire` closes a row by the writer that filed it, so nothing was added");
        };
        let origin = marker_word(name, "--origin")?;
        Ok(self.with_cause(Some(Cause { id, origin })))
    }

    /// The cause door (agent-queue/docs/admission.md "Machine rows and causes"): a machine writer that names itself by a vouched
    /// `--origin` files a fault, so its row carries `--cause`, by which intake twins it, the queue's
    /// owner check refuses it and its writer retires it. One that names none is refused, so a
    /// writer nobody listed is caught too. A person, a session's unvouched origin and the origins
    /// whose rows another record owns ([`OWNED_ORIGINS`], each an admission row) pass.
    pub fn cause_door(self, origin: Option<&str>) -> Result<Writer> {
        let Some(o) = origin.map(str::trim).filter(|o| !o.is_empty()) else {
            return Ok(self);
        };
        if !self.automated || self.refused.is_some() || self.cause.is_some() {
            return Ok(self);
        }
        if let Some((_, id)) = OWNED_ORIGINS.iter().find(|(name, _)| *name == o) {
            if admission::exempt(id) {
                return Ok(self);
            }
            bail!("admission row {id} is off, and --origin {o} files a row another record owns only while it is on, so nothing was added");
        }
        bail!("--origin {o} files a machine row, and a machine row carries --cause <id> (agent-queue/docs/admission.md \"Machine rows and causes\"): intake twins it, the queue's owner check refuses it and `ptask retire` closes it by that cause, so nothing was added");
    }

    /// This writer carrying `cause` as it was stamped already (an outbox line's marker).
    pub(crate) fn with_cause(self, cause: Option<Cause>) -> Writer {
        Writer { cause, ..self }
    }
}

/// `line` with `cause` in its marker, as it was when there is none. An outbox or Inbox line carries
/// its cause this way, so the filing that puts it on the board stamps it ([`stamp_first_row`]).
pub(super) fn stamped(cause: Option<&Cause>, line: String) -> String {
    match cause {
        Some(c) => c.stamp(&line),
        None => line,
    }
}

/// `block` with `cause` in the marker of its first open row, the one that carries the fault; as
/// it was when there is none.
pub(super) fn stamp_first_row(mut block: Vec<String>, cause: Option<&Cause>) -> Vec<String> {
    if let (Some(c), Some(row)) = (cause, block.iter_mut().find(|l| md::is_open_task(l))) {
        *row = c.stamp(row);
    }
    block
}

/// The line of `have` (a sheet's Inbox) that `first` would repeat: the same text, or for a caused
/// line the one with its cause, whatever its title says (a watch's since-date moves daily).
pub(super) fn inbox_twin(have: Vec<sheet::InboxLine>, first: &str) -> Option<sheet::InboxLine> {
    let cause = Cause::of(first);
    have.into_iter()
        .find(|l| l.raw == first || (cause.is_some() && Cause::of(&l.raw) == cause))
}

/// The id of the open row of `base` with the cause `line` carries, whatever either title says.
pub(super) fn caused_row(base: &str, line: &sheet::InboxLine) -> Option<String> {
    Cause::of(&line.raw)
        .and_then(|c| cause_twin(base, &c))
        .and_then(md::row_id)
}

/// The arguments of `ptask retire`: `origin`'s open rows whose cause is not in `keep` close, with
/// `proof` stamped on each (`run:<origin>-<day>` when none is given).
#[derive(clap::Args)]
pub struct RetireArgs {
    /// The writer whose rows these are (its runner name, or an --origin it vouches for)
    #[arg(long, value_name = "NAME")]
    pub origin: String,
    /// The causes still live: their rows stay. Required, so an empty live set is said out loud
    #[arg(long, value_name = "CAUSE", num_args = 0.., required = true)]
    pub keep: Vec<String>,
    /// Only causes that start with this prefix: the one namespace of this writer's that the read
    /// covered, when one process files several kinds of row (fleet-bench's triage and retro)
    #[arg(long, value_name = "PREFIX")]
    pub within: Option<String>,
    /// The proof stamped on each close (default `run:<origin>-<today>`)
    #[arg(long, value_name = "REF")]
    pub proof: Option<String>,
    /// Print `would retire <id> (cause <c>)` for each row and close nothing
    #[arg(long)]
    pub dry_run: bool,
}

/// `notes ptask <name> retire --origin <writer> --keep <cause>...`: close each open row on the lane
/// that `origin` filed with a cause (its `origin:` and `cause:` marker) whose cause is not kept, so
/// a writer that read its whole source closes the rows whose fault cleared. `--within` narrows it to
/// the causes under one prefix: a process that files several kinds of row read only one source, and
/// the other kinds' causes are not in its live set. Only that writer may
/// ([`Writer::caused`]'s name), so no other process closes its rows. A started row (`- [/]`) is in
/// someone's hands and stays; a row a close refuses (open children) is said and stays. The caller
/// passes `--keep` only after a complete read: on an unreadable source it does not call retire.
pub fn retire(
    p: &Profile,
    log: &Logger,
    name: &str,
    lane: Lane,
    r: &RetireArgs,
    writer: &Writer,
) -> Result<i32> {
    if writer.name.as_deref() != Some(r.origin.as_str()) {
        bail!(
            "only {} itself retires its rows (this process is {}), so nothing was closed",
            r.origin,
            writer.name.as_deref().unwrap_or("no named writer")
        );
    }
    let Some((_, content)) = sheet_and_content(p, name)? else {
        return Ok(0);
    };
    let keep: HashSet<&str> = r.keep.iter().map(|k| k.trim()).collect();
    let gone: Vec<(&str, Cause)> = sheet::identity_rows(&content)
        .into_iter()
        .filter(|(_, l)| !md::is_in_progress(l))
        .filter_map(|(_, l)| Cause::of(l).map(|c| (l, c)))
        .filter(|(_, c)| c.origin == r.origin && !keep.contains(c.id.as_str()))
        .filter(|(_, c)| r.within.as_deref().is_none_or(|w| c.id.starts_with(w)))
        .collect();
    let day = day::today();
    let proof = r
        .proof
        .clone()
        .unwrap_or_else(|| format!("run:{}-{day}", r.origin));
    let mut failed = 0;
    for (row, Cause { id: cause, .. }) in &gone {
        let what = md::row_id(row).unwrap_or_else(|| md::task_text(row));
        if r.dry_run {
            println!("would retire {what} (cause {cause})");
            continue;
        }
        let pick = Pick::Exact(row.trim_end().to_string());
        match done(
            RowEdit::new(p, log, name, &pick, lane),
            Some(&proof),
            None,
            None,
            None,
        ) {
            Ok(0) => println!("retired {what} (cause {cause})"),
            Ok(rc) => {
                eprintln!("retire: {what} not closed (exit {rc})");
                failed += 1;
            }
            Err(e) => {
                eprintln!("retire: {what} not closed: {e}");
                failed += 1;
            }
        }
    }
    Ok(i32::from(failed > 0))
}

/// `notes ptask <name> edit <row> --cause <id> --origin <writer>`: stamp `origin`'s cause `id` on
/// an open row filed before its writer stamped causes, so that writer matches and retires it by
/// marker from then on (the one-time backfill of a writer that moves to `--cause`). Only that
/// writer may, as only it retires ([`retire`]); a row that names a cause keeps it, unchanged.
pub fn stamp_cause(e: RowEdit, id: &str, origin: &str, writer: Writer) -> Result<i32> {
    if writer.name.as_deref() != Some(origin) {
        bail!(
            "only {origin} itself stamps its causes (this process is {}), so nothing was edited",
            writer.name.as_deref().unwrap_or("no named writer")
        );
    }
    let Some(c) = writer.caused(Some(id))?.cause else {
        unreachable!("caused(Some) stamps a cause or bails")
    };
    let stamp = |l: &str| {
        let had = md::marker_token(l, CAUSE);
        if had.is_some() && Cause::of(l).as_ref() != Some(&c) {
            eprintln!(
                "the row keeps its cause {}, so --cause {} was not stamped",
                had.unwrap_or_default(),
                c.id
            );
        }
        had.is_none().then(|| c.stamp(l))
    };
    Ok(edit(e, "edited", None, stamp)?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_row_is_its_causes_twin() {
        let c = Cause::of("<!-- cause:w1 origin:watch -->").unwrap();
        let sheet =
            "## Waiting\n- [ ] fix: w1 trips <!-- id:ar-1 cause:w1 origin:watch -->\n\n## Tasks\n";
        assert!(cause_twin(sheet, &c).is_some_and(|l| l.contains("id:ar-1")));
    }
}
