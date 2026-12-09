//! the status note and the stage, prio and target fields

use super::*;

/// First real line of the summary's `<!-- STATUS:START --> … <!-- STATUS:END -->`
/// block — the agent-written "where we are" note. Skips blank / comment / italic
/// placeholder (`_(…)_`) lines. `None` when the block is absent or unwritten.
pub(super) fn status_line(content: &str) -> Option<String> {
    let s = status_note(content);
    (!s.headline.is_empty()).then_some(s.headline)
}

/// The STATUS block read as its parts: a headline, then one value per labelled line.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct StatusNote {
    /// What comes before the first label, `_YYYY-MM-DD_` date included.
    pub(super) headline: String,
    pub(super) done: String,
    pub(super) doing: String,
    pub(super) next: String,
    pub(super) needs: String,
}

/// The labelled lines of a STATUS block, as `--stats --json` sends them.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub(super) struct StatusParts {
    pub(super) done: String,
    pub(super) doing: String,
    pub(super) next: String,
    pub(super) needs: String,
}

impl StatusNote {
    pub(super) fn parts(self) -> StatusParts {
        StatusParts {
            done: self.done,
            doing: self.doing,
            next: self.next,
            needs: self.needs,
        }
    }
}

/// The labels a STATUS block carries, in the order they are written, and where each lands.
pub(super) const STATUS_LABELS: [&str; 4] = ["Done:", "Doing:", "Next:", "Needs you:"];

/// What opens the numbers the lab-status writer used to paste after `Needs you:`; the page
/// data owns them, so a note that still carries them is read without them.
pub(super) const STATUS_NUMBERS: [&str; 6] = [
    "State:",
    "Waves:",
    "On time:",
    "Gate to beta:",
    "Playtests waiting:",
    "Upkeep only:",
];

/// Read the block in either shape: the headline on line 1 and each label on its own line, or
/// the old single run-on line (`headline. Done: x. Doing: y. Next: z. Needs you: w. State:
/// ...`). A label counts at the start of the block or after whitespace; the old line's numbers
/// are dropped. A block with no label is all headline.
pub(super) fn status_note(content: &str) -> StatusNote {
    let mut in_block = false;
    let mut body = String::new();
    for line in content.lines() {
        let t = line.trim();
        if t.contains("STATUS:START") {
            in_block = true;
            continue;
        }
        if t.contains("STATUS:END") {
            break;
        }
        if !in_block || t.is_empty() || is_comment(t) || is_placeholder(t) {
            continue;
        }
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str(&t.replace('\t', " "));
    }
    // The old shape is one line, its labels inline after a space; the new one opens each label
    // at the start of its own line, so a label word inside a value is only a word.
    let legacy = !body.contains('\n');
    let at = |text: &str, label: &str| {
        text.match_indices(label).map(|(i, _)| i).find(|&i| {
            i == 0
                || text[..i].ends_with(if legacy {
                    char::is_whitespace
                } else {
                    |c| c == '\n'
                })
        })
    };
    // The pasted numbers only ever followed `Needs you:` on the old line.
    let end = if legacy {
        at(&body, "Needs you:").and_then(|n| {
            STATUS_NUMBERS
                .iter()
                .filter_map(|l| at(&body[n..], l).map(|i| i + n))
                .min()
        })
    } else {
        None
    }
    .unwrap_or(body.len());
    let body = &body[..end];
    let mut marks: Vec<(usize, usize)> = STATUS_LABELS
        .iter()
        .enumerate()
        .filter_map(|(k, l)| Some((at(body, l)?, k)))
        .collect();
    marks.sort();
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut note = StatusNote {
        headline: one_line(&body[..marks.first().map_or(body.len(), |m| m.0)]),
        ..StatusNote::default()
    };
    for (n, &(i, k)) in marks.iter().enumerate() {
        let stop = marks.get(n + 1).map_or(body.len(), |m| m.0);
        let v = one_line(&body[i + STATUS_LABELS[k].len()..stop]);
        match k {
            0 => note.done = v,
            1 => note.doing = v,
            2 => note.next = v,
            _ => note.needs = v,
        }
    }
    note
}

pub(super) fn is_comment(t: &str) -> bool {
    t.starts_with("<!--")
}

/// An italic placeholder like `_(no status yet)_` or `_(nothing yet)_`.
pub(super) fn is_placeholder(t: &str) -> bool {
    t.starts_with('_') && t.ends_with('_')
}

// -- wiring lives in the registry ---------------------------------------------
//
// A project's WIRING (lab profile, type, repo, path, branch, tracker ids, release epic, tag
// glob) is a field of its `trackers.<name>` entry in project-map.json, read with
// `project_field`. The `<!-- cockpit: -->` marker that used to carry it in `summary.md` is
// retired: it was a second registry that six scripts grepped and nothing checked.
//
// What a person CHANGES does not belong in an HTML comment either. See the stage/group
// section below: that is a hashtag on the sheet, where every other per-project fact is.

/// The maturity ladder, least to most real: the ONE definition. Shell readers ask for it
/// with `notes projects --stages` rather than keeping a copy, and what each rung requires is
/// `~/.local/src/docs/stages.md`.
///
/// This is a JUDGEMENT, not a derivation: a toy app and a load-bearing one both ship real
/// git tags at similar version numbers, and only a human knows that breaking one is a
/// shrug and breaking the other is an incident. What IS checkable is the floor: a project
/// claiming the top rung while nothing has ever shipped. `project-map-doctor` checks that
/// against git, and leaves the ranking alone.
pub(crate) const STAGES: [&str; 5] = ["draft", "dev", "alpha", "beta", "prod"];

/// Where a stage sits on the ladder, `None` for anything that is not a stage.
pub(crate) fn stage_rank(stage: &str) -> Option<usize> {
    STAGES.iter().position(|s| *s == stage)
}

/// `notes projects --stages`: the ladder, least to most real, one line.
pub fn stages() {
    println!("{}", STAGES.join(" "));
}

/// The one project tag left of the retired project priority ladder: `#prio/focus` turns a
/// project's release windows into sprints (`window::runs_sprints`) for as long as its
/// `Focus until:` says. It ranks nothing: what starts next is the row's own priority
/// (`priority.md`), and a project's share of starts is its `#dispatch/share/<percent>` tag. The `prio/` prefix keeps it apart from a row's priority words.
pub(crate) const PRIOS: [&str; 1] = ["prio/focus"];

/// The head tag of a project whose board takes no new agent row (`notes projects --intake`): the
/// gate's `cap_refusal` reads it, so it is the daily cap at 0 for one board and no second gate.
pub(crate) const INTAKES: [&str; 1] = ["intake/paused"];

/// The head tag of a project whose `## Inbox` inbox-triage leaves alone (`notes projects --inbox`).
pub(crate) const INBOXES: [&str; 1] = ["inbox/off"];

/// The head tags of a project's dispatch switch (`notes projects --dispatch`): `off` starts none of
/// its rows, `core` only its core rows (a kind `kinds.json` marks `core`, under a standing epic or one
/// tagged `#core`), `backfill` starts them only once no other board has a row that qualifies.
pub(crate) const DISPATCHES: [&str; 3] = ["dispatch/off", "dispatch/core", "dispatch/backfill"];

/// A project's share of dispatch starts is `#dispatch/share/<percent>` (`notes projects --share`).
const SHARE_PREFIX: &str = "dispatch/share/";

/// What a `--prio` write strips from the head: the focus, and the retired ladder's words, so a
/// page still carrying `#prio/high` or `#prio/low` loses it on its next set, and `--set normal`
/// clears one. Nothing reads them.
pub(super) const PRIO_STRIP: [&str; 4] = ["prio/focus", "prio/high", "prio/normal", "prio/low"];

// -- stage and group: hashtags on the project's front page --------------------
//
// A project's maturity is a HASHTAG on its sheet (`#prod`, `#alpha`), in the head above
// the first `##` heading, exactly like the `#high` / `#v0.0.2` tags already on every
// row. Editing the tag moves the project between lanes on the index; there is nothing else
// to run.
//
// This is not the `<!-- canonical: NAME -->` mistake repeated. That field drifted because
// NOTHING checked it, not because a human could type it. `project-map-doctor` checks this
// one against a closed vocabulary, and both it and `--stage --set` run
// `project-stage-check`, which holds a stage to its rows in `~/.local/src/docs/stages.md`.

/// The lines above the first `##` heading: a project's front page, where a fact about the
/// project as a whole belongs. Scanning the whole file would pick up a `#prod` written
/// inside a task row, which is a fact about that TASK.
pub(super) fn head_lines(content: &str) -> impl Iterator<Item = &str> {
    content
        .lines()
        .take_while(|l| !l.trim_start().starts_with("## "))
}

/// The first head hashtag drawn from `vocab`, without its `#`. `None` when none is present.
pub(super) fn head_tag(content: &str, vocab: &[&str]) -> Option<String> {
    head_lines(content).find_map(|line| {
        md::find_hashtags(line)
            .into_iter()
            .map(|t| t.trim_start_matches('#').to_string())
            .find(|t| vocab.contains(&t.as_str()))
    })
}

/// The file a project declares itself on: its working sheet, else its summary. A
/// summary-only project (a prose brief, an archived stub) still gets to carry a tag.
/// `notes projects --front-page` prints it, so the shell's head-tag readers never keep a copy.
pub(crate) fn front_page(dir: &Path) -> PathBuf {
    editable_sheet(dir).unwrap_or_else(|| dir.join("summary.md"))
}

/// `notes projects --stages` or `--front-page <dir>`, the reads that print one answer and end the
/// command; false when neither was asked. The dir is made absolute first, so `.` or a trailing
/// slash still names the project dir the registry looks up by name.
pub fn ladder_read(stages: bool, front: Option<&Path>) -> Result<bool> {
    if stages {
        self::stages();
        return Ok(true);
    }
    let Some(d) = front else {
        return Ok(false);
    };
    let Ok(dir) = fs::canonicalize(d) else {
        bail!("--front-page: no project dir {}", d.display());
    };
    println!("{}", front_page(&dir).display());
    Ok(true)
}

/// A project's declared maturity, or `None` when it has not declared one.
pub(crate) fn stage_of(dir: &Path) -> Option<String> {
    let content = fs::read_to_string(front_page(dir)).ok()?;
    head_tag(&content, &STAGES)
}

/// Replace (or add) the vocabulary tag in the head, keeping every other tag on the line.
///
/// The tag lands on the `Version:` line when there is one, because that is already the
/// head's machine-read line and it puts the two facts you scan for side by side. Otherwise
/// it goes on the title.
pub(super) fn set_head_tag(content: &str, vocab: &[&str], value: &str) -> Result<String> {
    replace_head_tag(content, vocab, Some(value))
}

/// [`set_head_tag`], or with `None` only drop the vocabulary's tag (a cleared priority).
pub(super) fn replace_head_tag(
    content: &str,
    vocab: &[&str],
    value: Option<&str>,
) -> Result<String> {
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();
    let head_len = head_lines(content).count();

    // Drop any existing tag from this vocabulary, wherever in the head it sits, so a move
    // can never leave the project declaring two stages at once.
    //
    // Filters whole TOKENS rather than doing a substring replace: `find_hashtags` yields a
    // tag without its `#`, so replacing the name alone leaves a bare `#` behind and the
    // line grows one every time the stage is changed. Only a line that actually carries
    // such a tag is rebuilt, so prose spacing elsewhere in the head is left alone.
    let is_vocab_tag = |t: &str| {
        t.strip_prefix('#')
            .is_some_and(|n| vocab.contains(&n.to_lowercase().as_str()))
    };
    for line in lines.iter_mut().take(head_len) {
        if !line.split_whitespace().any(is_vocab_tag) {
            continue;
        }
        *line = line
            .split_whitespace()
            .filter(|t| !is_vocab_tag(t))
            .collect::<Vec<_>>()
            .join(" ");
    }

    let target = lines
        .iter()
        .take(head_len)
        .position(|l| l.trim_start().starts_with("Version:"))
        .or_else(|| {
            lines
                .iter()
                .take(head_len)
                .position(|l| l.trim_start().starts_with("# "))
        });
    if let Some(value) = value {
        let Some(i) = target else {
            bail!("no `Version:` or `# title` line to tag in the project's head");
        };
        lines[i] = format!("{} #{value}", lines[i].trim_end());
    }

    let mut out = lines.join("\n");
    if content.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// Read or write a head tag on a project, resolving the name across orgs.
pub(super) fn tag_verb(
    p: &Profile,
    log: &Logger,
    name: &str,
    vocab: &[&str],
    value: Option<&str>,
) -> Result<()> {
    let dir = project_dir(p, name)?;
    let page = front_page(&dir);
    let content =
        fs::read_to_string(&page).map_err(|e| anyhow::anyhow!("{}: {e}", page.display()))?;

    let Some(value) = value else {
        println!("{}", head_tag(&content, vocab).unwrap_or_default());
        return Ok(());
    };

    let updated = set_head_tag(&content, vocab, value)?;
    if updated != content {
        fs::write(&page, &updated)?;
        log.info("projects", &format!("{name}: #{value}"));
    }
    println!("{} #{value}", page.display());
    Ok(())
}

/// `notes projects --stage <name> [--set <value>]`: read a project's maturity, or move it.
///
/// A move up the ladder runs the stage gate first and refuses when it blocks; a move down or
/// sideways never does, since a project claiming less than it meets is no risk. A move up that
/// lands then files the new stage's work: `project-stage-check <name> --file` opens the next
/// stage's epic and one row listing its failing rows, so the work arrives the moment the stage
/// does. A hand edit of the tag skips both, and the nightly project-index pass files it.
pub fn stage(p: &Profile, log: &Logger, name: &str, value: Option<&str>) -> Result<()> {
    stage_via(p, log, name, value, STAGE_GATE_BIN)
}

/// `stage` with the gate command named, so a test can point it at a stub.
pub(super) fn stage_via(
    p: &Profile,
    log: &Logger,
    name: &str,
    value: Option<&str>,
    gate: &str,
) -> Result<()> {
    let mut moved_up = None;
    if let Some(v) = value {
        let Some(to) = stage_rank(v) else {
            bail!("unknown stage '{v}' (want: {})", STAGES.join(", "));
        };
        let dir = project_dir(p, name)?;
        if stage_of(&dir)
            .and_then(|s| stage_rank(&s))
            .is_none_or(|f| to > f)
        {
            // The dir's name is the canonical project name; an alias would miss the map.
            let canon = dir.file_name().map_or(name.into(), |n| n.to_string_lossy());
            stage_gate(gate, &canon, v)?;
            moved_up = Some(canon.into_owned());
        }
    }
    tag_verb(p, log, name, &STAGES, value)?;
    if let Some(canon) = moved_up {
        stage_file(gate, &canon);
    }
    Ok(())
}

/// Run `project-stage-check <name> --file` after a move up: its report goes to stderr, and a
/// run that fails only says so, since the move already landed and the nightly pass files again.
pub(super) fn stage_file(bin: &str, name: &str) {
    match std::process::Command::new(bin)
        .args([name, "--file"])
        .output()
    {
        Ok(o) => {
            eprint!("{}", String::from_utf8_lossy(&o.stdout));
            if !o.status.success() {
                eprintln!(
                    "stage work not filed ({bin} --file exited {}: {})",
                    o.status,
                    String::from_utf8_lossy(&o.stderr).trim()
                );
            }
        }
        Err(e) => eprintln!("stage work not filed ({bin}: {e})"),
    }
}

pub(super) const STAGE_GATE_BIN: &str = "project-stage-check";

/// Run `project-stage-check <name> --stage <stage>`. Exit 0 passes (its report goes to
/// stderr, since stdout is the `--set` result scripts read), 1 refuses with the report, and
/// anything else (missing script, unknown project, 2) says no gate ran and lets the move go:
/// the gate lives in the dotfiles, and a machine without them still has to move a tag.
pub(super) fn stage_gate(bin: &str, name: &str, stage: &str) -> Result<()> {
    match std::process::Command::new(bin)
        .args([name, "--stage", stage])
        .output()
    {
        Ok(o) if o.status.success() => {
            eprint!("{}", String::from_utf8_lossy(&o.stdout));
            Ok(())
        }
        Ok(o) if o.status.code() == Some(1) => bail!(
            "{name} does not meet #{stage}; the stage is unchanged\n{}",
            String::from_utf8_lossy(&o.stdout).trim_end()
        ),
        Ok(o) => {
            eprintln!(
                "no stage gate ran ({bin} exited {}: {})",
                o.status,
                String::from_utf8_lossy(&o.stderr).trim()
            );
            Ok(())
        }
        Err(e) => {
            eprintln!("no stage gate ran ({bin}: {e})");
            Ok(())
        }
    }
}

/// `notes projects --group <name> [--set <value>]`: read or set a project's index group.
///
/// The vocabulary is the configured profile names plus `tooling`, none of which is a stage
/// name, so a group tag never reads as a stage. An unrecognised hashtag in the head is ignored
/// rather than guessed at, which is what keeps a `#urgent` in the prose from inventing a
/// section on the index.
pub fn group(p: &Profile, log: &Logger, name: &str, value: Option<&str>) -> Result<()> {
    let vocab = group_vocab();
    let refs: Vec<&str> = vocab.iter().map(String::as_str).collect();
    if let Some(v) = value {
        if !refs.contains(&v) {
            bail!("unknown group '{v}' (want: {})", refs.join(", "));
        }
    }
    tag_verb(p, log, name, &refs, value)
}

/// The head line a focus ends on: `Focus until: YYYY-MM-DD HH:MM +ZZZZ`, local time with its
/// offset, so a host in another zone reading the synced vault sees the same end.
pub(super) const FOCUS_UNTIL: &str = "Focus until:";
/// How long a focus lasts when `--hours` is not given, and the most it may be set for. A focus
/// is a short push, never a standing state: past its end the project is off focus.
pub(super) const FOCUS_HOURS: f64 = 4.0;
pub(super) const FOCUS_MAX_HOURS: f64 = 24.0;
pub(super) const FOCUS_FMT: &str = "%Y-%m-%d %H:%M %z";

/// When the head's focus ends; `None` with no line or a malformed one, which reads as ended.
pub(super) fn focus_until_of(content: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    head_field(content, FOCUS_UNTIL)
        .and_then(|t| chrono::DateTime::parse_from_str(t, FOCUS_FMT).ok())
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// `end` as a `Focus until:` value, in this host's zone.
pub(super) fn fmt_focus(end: chrono::DateTime<chrono::Utc>) -> String {
    end.with_timezone(&chrono::Local)
        .format(FOCUS_FMT)
        .to_string()
}

/// A locked sprint on a focus project keeps the focus at least to its cut: a sprint is a time box
/// the human set, and its row freeze reads the focus (`window::runs_sprints`). A project whose tag
/// is not focus is left alone; the caller warns that it runs no sprint.
pub(super) fn extend_focus(dir: &Path, cut: chrono::NaiveDateTime) -> Result<()> {
    let page = front_page(dir);
    let content = fs::read_to_string(&page)?;
    let Some(cut) = cut.and_local_timezone(chrono::Local).earliest() else {
        return Ok(());
    };
    let cut = cut.with_timezone(&chrono::Utc);
    if head_tag(&content, &PRIOS).as_deref() != Some("prio/focus")
        || focus_until_of(&content).is_some_and(|end| end >= cut)
    {
        return Ok(());
    }
    md::write_atomic(
        &page,
        &set_head_line(&content, FOCUS_UNTIL, Some(fmt_focus(cut)))?,
    )?;
    Ok(())
}

/// `notes projects --prio <name> [--set focus|normal] [--hours H]`: read, set or clear a
/// project's focus. `normal` clears the tag and its `Focus until:` line. Focus lasts `--hours`
/// (default [`FOCUS_HOURS`], at most [`FOCUS_MAX_HOURS`]) and records its end on that head
/// line. Reading prints `focus` while it is live, empty otherwise.
pub fn prio(
    p: &Profile,
    log: &Logger,
    name: &str,
    value: Option<&str>,
    hours: Option<f64>,
) -> Result<()> {
    let dir = project_dir(p, name)?;
    let page = front_page(&dir);
    let content =
        fs::read_to_string(&page).map_err(|e| anyhow::anyhow!("{}: {e}", page.display()))?;
    let Some(v) = value else {
        if hours.is_some() {
            bail!("--hours goes with --set focus only");
        }
        println!("{}", prio_of_str(&content));
        return Ok(());
    };
    let tag = match v {
        "focus" => Some("prio/focus".to_string()),
        "normal" => None,
        "high" | "low" => bail!(
            "project priority '{v}' is retired: a row's own priority orders work (priority.md), \
             and a project's share of starts is its #dispatch/share/<percent> tag, `notes projects --share` (want: focus, normal)"
        ),
        _ => bail!("unknown value '{v}' (want: focus, normal)"),
    };
    let until = if v == "focus" {
        let h = hours.unwrap_or(FOCUS_HOURS);
        let minutes = (h * 60.0).round();
        if !(minutes >= 1.0 && h <= FOCUS_MAX_HOURS) {
            bail!("a focus lasts at least a minute and at most {FOCUS_MAX_HOURS} hours, not {h}");
        }
        Some(fmt_focus(
            chrono::Utc::now() + chrono::Duration::minutes(minutes as i64),
        ))
    } else {
        if hours.is_some() {
            bail!("--hours goes with --set focus only");
        }
        None
    };
    let tagged = replace_head_tag(&content, &PRIO_STRIP, tag.as_deref())?;
    let updated = set_head_line(&tagged, FOCUS_UNTIL, until.clone())?;
    if updated != content {
        md::write_atomic(&page, &updated)?;
        log.info("projects", &format!("{name}: prio {v}"));
    }
    match until {
        Some(u) => println!("{} prio focus until {u}", page.display()),
        None => println!("{} prio {v}", page.display()),
    }
    Ok(())
}

/// `notes projects --intake <name> [--set paused|open]`: read, pause or reopen a project's intake.
/// `paused` tags the project page head `#intake/paused`; `open` drops the tag. Reading prints
/// `paused` or `open`. Dispatch keeps working the rows already on the board.
pub fn intake(p: &Profile, log: &Logger, name: &str, value: Option<&str>) -> Result<()> {
    let dir = project_dir(p, name)?;
    let page = front_page(&dir);
    let content =
        fs::read_to_string(&page).map_err(|e| anyhow::anyhow!("{}: {e}", page.display()))?;
    let Some(v) = value else {
        println!("{}", intake_word(&content));
        return Ok(());
    };
    let tag = match v {
        "paused" => Some("intake/paused"),
        "open" => None,
        _ => bail!("unknown value '{v}' (want: paused, open)"),
    };
    let updated = replace_head_tag(&content, &INTAKES, tag)?;
    if updated != content {
        md::write_atomic(&page, &updated)?;
        log.info("projects", &format!("{name}: intake {v}"));
    }
    println!("{} intake {v}", page.display());
    Ok(())
}

/// `paused` while the head carries `#intake/paused`, else `open`.
pub(super) fn intake_word(content: &str) -> &'static str {
    if head_tag(content, &INTAKES).is_some() {
        "paused"
    } else {
        "open"
    }
}

/// `paused` or `open`, by the project's front page; a project with none reads open.
pub(crate) fn intake_of(dir: &Path) -> &'static str {
    fs::read_to_string(front_page(dir))
        .map(|c| intake_word(&c))
        .unwrap_or("open")
}

/// Whether the named project's intake is paused. A name that is no project reads open.
pub(crate) fn intake_paused(p: &Profile, name: &str) -> bool {
    project_dir(p, name).is_ok_and(|d| intake_of(&d) == "paused")
}

/// `notes projects --inbox <name> [--set on|off]`: read, turn off or turn back on inbox-triage's
/// sweep of a project's `## Inbox`. `off` tags the head `#inbox/off`; lines already in the inbox
/// wait, nothing is dropped. Reading prints `on` or `off`.
pub fn inbox(p: &Profile, log: &Logger, name: &str, value: Option<&str>) -> Result<()> {
    switch(p, log, name, value, "inbox", &INBOXES, &ON_OFF)
}

/// `notes projects --dispatch <name> [--set on|core|backfill|off]`: read or set whether dispatch starts the
/// project's rows. `off` tags the head `#dispatch/off` (the rows stay with the human), `core`
/// `#dispatch/core` (only core rows start, the rest wait parked until it is set back), `backfill`
/// `#dispatch/backfill` (dispatch takes them once no other board has a row that qualifies), `on`
/// drops either tag.
pub fn dispatch(p: &Profile, log: &Logger, name: &str, value: Option<&str>) -> Result<()> {
    switch(
        p,
        log,
        name,
        value,
        "dispatch",
        &DISPATCHES,
        &DISPATCH_WORDS,
    )
}

/// A project's front page and its text, for a switch that reads or rewrites one head tag.
fn read_page(p: &Profile, name: &str) -> Result<(PathBuf, String)> {
    let page = front_page(&project_dir(p, name)?);
    let content =
        fs::read_to_string(&page).map_err(|e| anyhow::anyhow!("{}: {e}", page.display()))?;
    Ok((page, content))
}

/// The words of a two-state switch: `on` is no tag, `off` its one tag.
const ON_OFF: [&str; 2] = ["on", "off"];
/// The dispatch switch's words, `on` then one per `DISPATCHES` tag in its order.
const DISPATCH_WORDS: [&str; 4] = ["on", "off", "core", "backfill"];

/// One switch's read and set: `words[0]` is the value with none of `vocab`'s tags on the head, and
/// each later word sets the tag at its index less one, replacing the others. Reading prints the word.
fn switch(
    p: &Profile,
    log: &Logger,
    name: &str,
    value: Option<&str>,
    field: &str,
    vocab: &[&str],
    words: &[&str],
) -> Result<()> {
    let (page, content) = read_page(p, name)?;
    let Some(v) = value else {
        println!("{}", switch_word(&content, vocab, words));
        return Ok(());
    };
    let Some(i) = words.iter().position(|w| *w == v) else {
        bail!("unknown value '{v}' (want: {})", words.join(", "));
    };
    let updated = replace_head_tag(&content, vocab, i.checked_sub(1).map(|j| vocab[j]))?;
    if updated != content {
        md::write_atomic(&page, &updated)?;
        log.info("projects", &format!("{name}: {field} {v}"));
    }
    println!("{} {field} {v}", page.display());
    Ok(())
}

/// The switch's word by the head: the word of the first `vocab` tag it carries (so `#dispatch/off`
/// wins over `#dispatch/backfill`), else `words[0]`.
fn switch_word<'a>(content: &str, vocab: &[&str], words: &[&'a str]) -> &'a str {
    vocab
        .iter()
        .position(|t| head_tag(content, &[t]).is_some())
        .map_or(words[0], |j| words[j + 1])
}

/// The percent in the head's `#dispatch/share/<percent>` tag (1 to 100), `None` with no such tag.
pub(super) fn share_word(content: &str) -> Option<u32> {
    head_lines(content)
        .flat_map(md::find_hashtags)
        .find_map(|t| {
            t.trim_start_matches('#')
                .strip_prefix(SHARE_PREFIX)?
                .parse::<u32>()
                .ok()
                .filter(|n| (1..=100).contains(n))
        })
}

/// `notes projects --share <name> [--set <percent>|none]`: read, cap or uncap a project's share of
/// dispatch starts in its window. `--set 30` tags the head `#dispatch/share/30` (a whole percent, 1
/// to 100), `none` drops the tag and the cap. Reading prints the percent, empty with no cap.
pub fn share(p: &Profile, log: &Logger, name: &str, value: Option<&str>) -> Result<()> {
    let (page, content) = read_page(p, name)?;
    let Some(v) = value else {
        println!(
            "{}",
            share_word(&content).map_or(String::new(), |n| n.to_string())
        );
        return Ok(());
    };
    let tag = match v {
        "none" => None,
        _ => match v.parse::<u32>() {
            Ok(n) if (1..=100).contains(&n) => Some(format!("{SHARE_PREFIX}{n}")),
            _ => bail!("unknown share '{v}' (want a whole percent from 1 to 100, or none)"),
        },
    };
    // Every `dispatch/share/*` tag in the head goes, a hand-written `/0` or `/150` included.
    let mut all: Vec<String> = (1..=100).map(|n| format!("{SHARE_PREFIX}{n}")).collect();
    all.extend(
        head_lines(&content)
            .flat_map(str::split_whitespace)
            .filter_map(|t| t.strip_prefix('#'))
            .map(str::to_lowercase)
            .filter(|t| t.starts_with(SHARE_PREFIX)),
    );
    let vocab: Vec<&str> = all.iter().map(String::as_str).collect();
    let updated = replace_head_tag(&content, &vocab, tag.as_deref())?;
    if updated != content {
        md::write_atomic(&page, &updated)?;
        log.info("projects", &format!("{name}: share {v}"));
    }
    println!("{} share {v}", page.display());
    Ok(())
}

/// `inbox`, `dispatch` and `share` as a front page's head says them: `on`, `on` and no cap by default.
pub(crate) fn switches_of(dir: &Path) -> (&'static str, &'static str, Option<u32>) {
    let content = fs::read_to_string(front_page(dir)).unwrap_or_default();
    (
        switch_word(&content, &INBOXES, &ON_OFF),
        switch_word(&content, &DISPATCHES, &DISPATCH_WORDS),
        share_word(&content),
    )
}

/// `notes projects --switches`: every profile's indexed projects with a switch off its default, one
/// `project<TAB>field<TAB>value` line each (`intake paused`, `inbox off`, `dispatch off`, `dispatch
/// core`, `dispatch backfill`, `share 30`). The one cheap read fleet-dispatch (its off list and shares) and inbox-triage take, so
/// neither keeps the list in a conf; it reads only each front page's head.
pub fn switches() -> Result<()> {
    each_indexed(|name, dir| {
        let (inbox, dispatch, share) = switches_of(dir);
        if intake_of(dir) == "paused" {
            println!("{name}\tintake\tpaused");
        }
        if inbox == "off" {
            println!("{name}\tinbox\toff");
        }
        if dispatch != "on" {
            println!("{name}\tdispatch\t{dispatch}");
        }
        if let Some(n) = share {
            println!("{name}\tshare\t{n}");
        }
    })
}

/// `f(name, dir)` for every indexed project of every profile: the walk the cheap one-line-a-project
/// reads (`--prios`, `--switches`) share.
fn each_indexed(mut f: impl FnMut(&str, &Path)) -> Result<()> {
    for profile in config::all_profile_names()? {
        let Ok(p) = config::resolve(Some(&profile)) else {
            continue;
        };
        for (name, summary) in indexed(&p) {
            if let Some(dir) = summary.parent() {
                f(&name, dir);
            }
        }
    }
    Ok(())
}

/// `notes projects --prios`: every profile's indexed projects on a live focus, as
/// `name<TAB>focus`, one a line. The cheap read `fleet-dispatch` takes for its focus line: it
/// reads only each front page's head, where `--stats` counts every sheet.
pub fn prios() -> Result<()> {
    each_indexed(|name, dir| {
        let v = prio_of(dir);
        if !v.is_empty() {
            println!("{name}\t{v}");
        }
    })
}

/// `focus` while the head's focus is live, else empty. A focus whose `Focus until:` has
/// passed, or that has none, reads empty: focus never stays on by itself.
pub(super) fn prio_of_str(content: &str) -> String {
    prio_at(content, chrono::Utc::now())
}

pub(super) fn prio_at(content: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let word = head_tag(content, &PRIOS)
        .and_then(|t| t.strip_prefix("prio/").map(str::to_string))
        .unwrap_or_default();
    if word == "focus" && focus_until_of(content).is_none_or(|end| end <= now) {
        return String::new();
    }
    word
}

/// When a live focus ends (`YYYY-MM-DD HH:MM +ZZZZ`, this host's zone), `None` when the
/// project is not on focus now.
pub(crate) fn focus_until(dir: &Path) -> Option<String> {
    let content = fs::read_to_string(front_page(dir)).ok()?;
    (prio_of_str(&content) == "focus")
        .then(|| focus_until_of(&content).map(fmt_focus))
        .flatten()
}

/// `focus` while the project's focus is live, else empty.
pub(crate) fn prio_of(dir: &Path) -> String {
    fs::read_to_string(front_page(dir))
        .map(|c| prio_of_str(&c))
        .unwrap_or_default()
}

/// The head line a project's release promise sits on: `Target: vX.Y.Z YYYY-MM-DD`, under
/// `Version:`. The human sets it; for the open version it brings the auto-cut day forward when it is
/// earlier than the cadence's (`window::due_on`).
pub(super) const TARGET: &str = "Target:";

/// A targeted version and the day it is promised for.
pub(crate) type Target = (V, chrono::NaiveDate);

/// Parse `vX.Y.Z YYYY-MM-DD`, refusing anything else: the one grammar `--set` and the head
/// line share.
pub(super) fn parse_target(value: &str) -> Result<Target> {
    let mut it = value.split_whitespace();
    let (Some(v), Some(d), None) = (it.next(), it.next(), it.next()) else {
        bail!("want 'vX.Y.Z YYYY-MM-DD', got '{value}'");
    };
    let Some(ver) = parse_version(v) else {
        bail!("'{v}' is not a version (want vX.Y.Z)");
    };
    let Ok(on) = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d") else {
        bail!("'{d}' is not a date (want YYYY-MM-DD)");
    };
    Ok((ver, on))
}

/// `vX.Y.Z YYYY-MM-DD`, the one form a target is written and printed in.
pub(super) fn fmt_target((v, on): Target) -> String {
    format!("{} {on}", fmt_version(v))
}

/// The text after `key` (`Goal:`, `Target:`) on the first head line that starts with it,
/// trimmed; `None` when the head has no such line.
pub(super) fn head_field<'a>(content: &'a str, key: &str) -> Option<&'a str> {
    head_lines(content)
        .find_map(|l| l.trim().strip_prefix(key))
        .map(str::trim)
}

/// The head's `Target:` text, raw; `None` when the head has no such line.
pub(super) fn target_raw(content: &str) -> Option<&str> {
    head_field(content, TARGET)
}

/// The head's target, parsed. A malformed line reads as no target here and as a finding in
/// `notes doctor --projects`, so a hand edit gone wrong is seen, not guessed at.
pub(crate) fn target_of(content: &str) -> Option<Target> {
    target_raw(content).and_then(|t| parse_target(t).ok())
}

/// Replace the head's `Target:` line with `target`, or drop it for `None`. It goes directly
/// under `Version:`, so a sheet never carries two and the promise sits beside the version.
pub(super) fn set_target_line(content: &str, target: Option<Target>) -> Result<String> {
    set_head_line(content, TARGET, target.map(fmt_target))
}

/// Replace the head line that starts with `key` with `key value`, or drop it for `None`. A new
/// line goes directly under `Version:`, else under the title; one already set keeps its slot.
pub(super) fn set_head_line(content: &str, key: &str, value: Option<String>) -> Result<String> {
    let head_len = head_lines(content).count();
    let is_key = |i: usize, l: &str| i < head_len && l.trim_start().starts_with(key);
    // A line already set keeps its slot: the board's `Agents:` and `Docs:` lines also go
    // under `Version:` (`agent_sheet::with_head`), so re-inserting at `Version:`+1 would
    // swap the two writers' lines on every call.
    let kept = content.lines().enumerate().position(|(i, l)| is_key(i, l));
    let mut lines: Vec<String> = content
        .lines()
        .enumerate()
        .filter(|(i, l)| !is_key(*i, l))
        .map(|(_, l)| l.to_string())
        .collect();
    if let Some(v) = value {
        let at = match kept {
            Some(at) => at,
            None => {
                lines
                    .iter()
                    .take(head_len)
                    .position(|l| l.trim_start().starts_with("Version:"))
                    .unwrap_or(0)
                    + 1
            }
        };
        lines.insert(at, format!("{key} {v}"));
    }
    let mut out = lines.join("\n");
    if content.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// `notes projects --target <name> [--set 'vX.Y.Z YYYY-MM-DD'|none]`: read or set the version
/// a project promises and the day it promises it for. Reading prints `vX.Y.Z YYYY-MM-DD`,
/// empty when none is set. A version below the open one already shipped, so it is refused; a
/// past date is not, since a promise can be late.
pub fn target(p: &Profile, log: &Logger, name: &str, value: Option<&str>) -> Result<()> {
    let dir = project_dir(p, name)?;
    let Some(page) = sheet_path(&dir) else {
        bail!("{name} has no working sheet (no README.md with a `Version: vX.Y.Z` line)");
    };
    let content =
        fs::read_to_string(&page).map_err(|e| anyhow::anyhow!("{}: {e}", page.display()))?;
    let Some(v) = value else {
        println!(
            "{}",
            target_of(&content).map(fmt_target).unwrap_or_default()
        );
        return Ok(());
    };
    let target = if v == "none" {
        None
    } else {
        let t = parse_target(v)?;
        if let Some(open) = sheet_version(&content).filter(|open| t.0 < *open) {
            bail!(
                "{} is below the open version {}: it already shipped",
                fmt_version(t.0),
                fmt_version(open)
            );
        }
        Some(t)
    };
    let shown = target.map_or_else(|| "none".to_string(), fmt_target);
    let updated = set_target_line(&content, target)?;
    if updated != content {
        md::write_atomic(&page, &updated)?;
        log.info("projects", &format!("{name}: target {shown}"));
    }
    println!("{} target {shown}", page.display());
    Ok(())
}

/// Every name that may act as an index group: the configured orgs, plus the `tooling` lane for
/// tools that belong to no org. It was `dev` until `dev` became a stage.
pub(crate) fn group_vocab() -> Vec<String> {
    let mut v = config::all_profile_names().unwrap_or_default();
    v.push("tooling".to_string());
    v
}

/// `notes projects <name>` — print `"<path>\t<label>"` for each note file in the
/// project (summary first, then version notes / changelog / others by label). The
/// name match is case-insensitive.
pub fn show(p: &Profile, name: &str) -> Result<()> {
    let want = name.to_lowercase();
    let Some((_, summary)) = indexed(p)
        .into_iter()
        .find(|(n, _)| n.to_lowercase() == want)
    else {
        eprintln!("no indexed project named '{name}'");
        return Ok(());
    };
    let Some(dir) = summary.parent() else {
        return Ok(());
    };

    let mut files: Vec<(PathBuf, String)> = Vec::new();
    collect_project_files(dir, &mut files);
    // `summary` floats to the top; the rest sort by label.
    files.sort_by(|a, b| (a.1 != "summary", &a.1).cmp(&(b.1 != "summary", &b.1)));
    for (path, label) in files {
        println!("{}\t{}", path.display(), label);
    }
    Ok(())
}

// ── lifecycle: create / archive / restore ───────────────────────────────────
//
// A project is a DIR holding `summary.md` plus an entry in the matching lane of the
// project index (`lab/projects/index.md`). The index's own note says "move a project
// between the lanes to change its status", so these verbs keep the two in lockstep:
// `current/<name>` <-> `## Current` and `archived/<name>` <-> `## Archived`.
