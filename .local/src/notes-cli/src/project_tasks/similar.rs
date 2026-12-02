//! twins, shortlists and similar rows

use super::*;

/// The id of the open row on `content` that `text` twins (the same words, a near twin, or the
/// row that already lands the PR it names): what [`refuse_twin`] refuses, as the row to join.
/// None for an epic (`epic_new` has its own twin check); a twin with no id yet is skipped for the next kind.
/// `from` is the session line `text` was written for: its [`sibling`] rows are no near twins.
pub(super) fn twin_id(content: &str, text: &str, from: Option<&str>) -> Option<String> {
    if text.trim_start().starts_with("epic(") {
        return None;
    }
    open_twin(content, text)
        .and_then(md::row_id)
        .or_else(|| near_twin(content, text, from).and_then(md::row_id))
        .or_else(|| pr_twin(content, text).and_then(|(l, _)| md::row_id(l)))
}

/// Put `#requested` on the open row of `content` that `text` twins (the row [`refuse_twin`] just
/// named), so a `--want` that joins it is not lost, and record the join as a `dup` event carrying the
/// channel, as `--dup` does: dispatch reads whose words the mark is from that record (`asker_map`).
/// No-op when the row has no id. Callers treat a failure as a warning: the add still exits 3.
pub(super) fn stamp_twin_requested(
    p: &Profile,
    path: &Path,
    content: &str,
    text: &str,
    name: &str,
    lane: Lane,
    want: Option<&str>,
) -> Result<()> {
    let Some(id) = twin_id(content, text, Some(text)) else {
        return Ok(());
    };
    let mut twin = None;
    let new: String = content
        .split_inclusive('\n')
        .map(|raw| {
            let line = raw.trim_end_matches('\n');
            let open =
                line.trim_start().starts_with("- [ ]") || line.trim_start().starts_with("- [/]");
            if twin.is_none() && open && md::row_id(line).as_deref() == Some(id.as_str()) {
                twin = Some(line.to_string());
                return format!("{}{}", md::add_tag(line, WANT_TAG), &raw[line.len()..]);
            }
            raw.to_string()
        })
        .collect();
    let Some(twin) = twin else {
        return Ok(());
    };
    if new != content {
        write_sheet(path, &new)?;
    }
    let mut ev = crate::ingest::Event::row("dup", name, "", lane.name(), &twin);
    ev.want = want.map(str::to_string);
    crate::ingest::record(p, &ev);
    Ok(())
}

/// Does `text` twin an open row of `content` (the sheet at `path`): the same words, a near twin, or a
/// row that already lands the PR it names. Each says which row on stderr; the add exits 3. A filer
/// that keys its rows (`--key`, [`Writer::key`]) finds its own row by that key, so a near twin is
/// only one under the same key: fleet-bench's rows for two alerts, or one alert on two hosts, share
/// every word but the alert and host, and the second was refused and never filed (ar-4296).
pub(super) fn refuse_twin(path: &Path, content: &str, text: &str, key: Option<&str>) -> bool {
    let near = || {
        near_twin(content, text, Some(text)).filter(|l| {
            key.is_none_or(|k| {
                md::task_text(l)
                    .to_lowercase()
                    .starts_with(&k.to_lowercase())
            })
        })
    };
    if let Some(open) = open_twin(content, text) {
        eprintln!("already open on {}: {}", path.display(), open.trim());
    } else if let Some(near) = near() {
        eprintln!(
            "near-duplicate of an open row on {}: {}",
            path.display(),
            near.trim()
        );
    } else if let Some((open, pr)) = pr_twin(content, text) {
        eprintln!(
            "already open on {}: {} already lands PR #{pr}: {}",
            path.display(),
            md::row_id(open).unwrap_or_else(|| "a row".into()),
            open.trim()
        );
    } else {
        return false;
    }
    true
}

/// An `--origin` the process did not vouch for, said on stderr with where the row goes instead.
pub(super) fn note_refused(writer: &Writer, inbox: bool) {
    if let Some(o) = &writer.refused {
        let then = if inbox {
            "the row goes to the outbox"
        } else if writer.self_files() && !writer.self_checks() {
            "the row is filed under triage's gate and cap (inbox-triage is off)"
        } else {
            "the session checks the row itself"
        };
        eprintln!("--origin {o} is neither this runner's AGENTCTL_NAME nor the script that ran notes, so {then}");
    }
}

/// What `ptask add` exits with when a hand session's add has a shortlist entry it has not named
/// in `--checked`: no row was written, and the shortlist is on stdout.
pub const EXIT_SHORTLIST: i32 = 5;

/// The `why` of a row a hand session filed after its own [`self_check`].
pub(super) const SELF_CHECK: &str = "self-check";

/// The `why` of a row a runner filed itself while inbox-triage was off ([`Writer::self_files`]).
pub(super) const TRIAGE_OFF: &str = "triage-off";

/// How many rows the shortlist shows, as many as triage shows its model.
pub(super) const SHORTLIST_TOP: usize = 5;

/// A feature epic, `epic(<system>): <outcome>`, names one of the project's systems
/// (`project-stage-check <p> --list`, the check `epic_new` ran in bash). A standing epic
/// (`... to standard`) is the system's to file and passes here; [`self_check`] refuses it a hand
/// session. With no systems command (the second pass of [`add_via`]) there is nothing to check.
pub(super) fn refuse_unknown_system(text: &str, canon: &str, systems: Option<&str>) -> Result<()> {
    let line = format!("- [ ] {text}");
    let Some(bin) = systems.filter(|_| crate::epics::is_epic(&line) && !standing_title(&line))
    else {
        return Ok(());
    };
    let area = projects::row_type_area(&line).map_or(String::new(), |(_, a)| a);
    let ids: Vec<String> = crate::standing::list(bin, canon)
        .map_err(|e| {
            anyhow::anyhow!("{e}: an epic names one of {canon}'s systems, so nothing was added")
        })?
        .into_iter()
        .map(|s| s.id)
        .collect();
    if ids.contains(&area) {
        return Ok(());
    }
    bail!(
        "epic({area}) names no system of {canon} (`{bin} {canon} --list`: {}), so nothing was added",
        if ids.is_empty() { "none".into() } else { ids.join(", ") }
    )
}

/// Is `line` an epic titled `... to standard`, the form a standing epic takes.
pub(super) fn standing_title(line: &str) -> bool {
    projects::row_title(line)
        .to_lowercase()
        .ends_with(" to standard")
}

/// Triage's checks, run by a hand session on its own add before it writes; the twin refusals and
/// [`projects::row_findings`] ran already. The row, unless it is an epic, carries a priority (triage's priority rubric, `~/.config/inbox-triage/rules/priority.md`
/// judges which), a hand session files no standing epic, and every open row on either lane that
/// [`similar`] lists for it is one the session named in `checked`. Ok(the ids shown) to write;
/// Err([`EXIT_SHORTLIST`]) with the shortlist printed when one is not named.
pub(super) fn self_check(
    p: &Profile,
    name: &str,
    text: &str,
    row: &str,
    checked: &[String],
) -> Result<std::result::Result<Vec<String>, i32>> {
    // An epic carries none: it ranks as its most urgent open row (`projects::row_findings` refuses one).
    if md::task_priority(row).is_none() && !crate::epics::is_epic(row) {
        bail!("a row from a session carries #urgent, #high, #normal or #low, judged by triage's priority rubric (~/.config/inbox-triage/rules/priority.md), so nothing was added");
    }
    if crate::epics::is_epic(row) && standing_title(row) {
        bail!("a standing epic (`<system> to standard`) is filed by notes and project-stage-check, never by a session, so nothing was added");
    }
    let lanes = both_lanes(p, name)?;
    let plans = epic_plans(p, name, row, &lanes)?;
    let hits = shortlist(&lanes, &plans, text);
    let mut shown: Vec<String> = Vec::new();
    for id in hits.iter().filter_map(|h| h.id.clone()) {
        if !shown.contains(&id) {
            shown.push(id);
        }
    }
    let missing: Vec<&String> = shown.iter().filter(|id| !checked.contains(id)).collect();
    if missing.is_empty() {
        return Ok(Ok(shown));
    }
    let what = if crate::epics::is_epic(row) {
        "the open rows, epics and live plans most like it"
    } else {
        "similar open rows"
    };
    eprintln!(
        "{what} on {name}: read each, then join the one that is this work, or rerun with --checked {} when none is",
        shown.join(",")
    );
    print_hits(&hits);
    Ok(Err(EXIT_SHORTLIST))
}

/// Each lane's sheet text, human first (empty with no sheet): what [`shortlist`] reads.
pub(super) fn both_lanes(p: &Profile, name: &str) -> Result<Vec<(Lane, String)>> {
    [Lane::Human, Lane::Agent]
        .into_iter()
        .map(|l| {
            let c = sheet_and_content(p, name, l)?.map(|(_, c)| c);
            Ok((l, c.unwrap_or_default()))
        })
        .collect()
}

/// The live plans an epic `row`'s shortlist reads: [`crate::live_plans::read`] for the board's
/// own name, of the plans serving one of its open feature epics ([`feature_epic`]); none for any
/// other row.
pub(super) fn epic_plans(
    p: &Profile,
    name: &str,
    row: &str,
    lanes: &[(Lane, String)],
) -> Result<Vec<crate::live_plans::LivePlan>> {
    if !crate::epics::is_epic(row) {
        return Ok(Vec::new());
    }
    let dir = projects::project_dir(p, name)?;
    let board = dir.file_name().map_or(name.into(), |n| n.to_string_lossy());
    let epics: HashSet<String> = lanes
        .iter()
        .flat_map(|(_, c)| c.lines())
        .filter(|r| md::is_open_task(r) && feature_epic(r))
        .filter_map(md::row_id)
        .collect();
    Ok(crate::live_plans::read(
        &crate::live_plans::root(),
        &board,
        &epics,
        &crate::live_plans::lib(),
    ))
}

/// An epic that is a feature, not a system's standing (`... to standard`) catch-all: what an
/// epic's shortlist slots list, since a standing epic is never a feature's twin.
pub(super) fn feature_epic(line: &str) -> bool {
    crate::epics::is_epic(line) && !standing_title(line)
}

/// How many open epics, and how many live plans, an epic's shortlist adds beside its
/// [`SHORTLIST_TOP`] rows: slots of their own, so ordinary rows cannot crowd out a twin epic
/// (2026-11-24: ar-5349 copied ar-4724, and its shortlist of rows never showed ar-4724).
pub(super) const EPIC_SHORTLIST_TOP: usize = 3;

/// What a shortlist entry is: an open row, an open epic in an epic's own slots, or a live plan.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Row,
    Epic,
    Plan,
}

impl Kind {
    pub(super) fn name(self) -> &'static str {
        match self {
            Kind::Row => "row",
            Kind::Epic => "epic",
            Kind::Plan => "plan",
        }
    }
}

/// One shortlist entry: its [`share`] with the text, what it is, the lane of its row (a plan's:
/// its epic's), the id a session names on `--checked` (a plan's: its epic's) and its text.
pub(super) struct Hit {
    pub(super) pct: usize,
    pub(super) kind: Kind,
    pub(super) lane: Lane,
    pub(super) id: Option<String>,
    pub(super) text: String,
}

impl Hit {
    pub(super) fn of(pct: usize, kind: Kind, lane: Lane, line: &str) -> Hit {
        Hit {
            pct,
            kind,
            lane,
            id: md::row_id(line),
            text: md::task_text(line),
        }
    }
}

/// The shortlist a hand session's add of `text` is checked against, from each lane's sheet text:
/// the [`SHORTLIST_TOP`] open rows of both lanes most like it, best first. An epic gets slots of
/// its own after them, which rows cannot crowd out: the [`EPIC_SHORTLIST_TOP`] open epics most
/// like it that the rows did not list, then as many of `plans` that serve an open epic, ranked by
/// their title. A standing (`... to standard`) epic is a system's catch-all, never a feature's
/// twin, so neither slot lists one.
pub(super) fn shortlist(
    lanes: &[(Lane, String)],
    plans: &[crate::live_plans::LivePlan],
    text: &str,
) -> Vec<Hit> {
    let best = |mut v: Vec<Hit>, top: usize| {
        v.sort_by_key(|h| std::cmp::Reverse(h.pct));
        v.truncate(top);
        v
    };
    let rows = lanes
        .iter()
        .flat_map(|(l, c)| {
            similar(c, text, SHORTLIST_TOP)
                .into_iter()
                .map(|(pct, r)| Hit::of(pct, Kind::Row, *l, r))
        })
        .collect();
    let mut hits = best(rows, SHORTLIST_TOP);
    if !crate::epics::is_epic(&format!("- [ ] {text}")) {
        return hits;
    }
    let feature = feature_epic;
    let listed: HashSet<String> = hits.iter().filter_map(|h| h.id.clone()).collect();
    let epics = lanes
        .iter()
        .flat_map(|(l, c)| {
            similar_where(c, text, usize::MAX, EPIC_MIN_SIMILAR, feature)
                .into_iter()
                .map(|(pct, r)| Hit::of(pct, Kind::Epic, *l, r))
        })
        .filter(|h| h.id.as_ref().is_none_or(|id| !listed.contains(id)))
        .collect();
    hits.extend(best(epics, EPIC_SHORTLIST_TOP));
    let open: std::collections::HashMap<String, Lane> = lanes
        .iter()
        .flat_map(|(l, c)| {
            c.lines()
                .filter(|r| md::is_open_task(r) && feature(r))
                .filter_map(|r| md::row_id(r).map(|id| (id, *l)))
        })
        .collect();
    let want = title_words(&format!("- [ ] {text}")).1;
    let served = plans
        .iter()
        .filter_map(|p| {
            let lane = *open.get(&p.epic)?;
            let pct = share(&want, &title_words(&format!("- [ ] {}", p.title)).1);
            (pct >= EPIC_MIN_SIMILAR).then(|| Hit {
                pct,
                kind: Kind::Plan,
                lane,
                id: Some(p.epic.clone()),
                text: format!("plan {} serves {}: {}", p.file, p.epic, p.title),
            })
        })
        .collect();
    hits.extend(best(served, EPIC_SHORTLIST_TOP));
    hits
}

/// The shortlist as `add` prints it on exit 5: `id<TAB>percent<TAB>lane<TAB>text`, `-` for a row
/// with no id yet.
pub(super) fn print_hits(hits: &[Hit]) {
    for h in hits {
        println!(
            "{}\t{}\t{}\t{}",
            h.id.as_deref().unwrap_or("-"),
            h.pct,
            h.lane.name(),
            h.text
        );
    }
}

/// The open row on `content` that `text` would duplicate: same [`md::task_key`], the key
/// `notes doctor` reports twins by, so a twin is refused at the writer instead of found later.
pub(super) fn open_twin<'a>(content: &'a str, text: &str) -> Option<&'a str> {
    let key = md::task_key(&format!("- [ ] {text}"));
    sheet::open_rows(content)
        .into_iter()
        .map(|(_, l)| l)
        .find(|l| md::task_key(l) == key)
}

/// The open row on `content` that `text` nearly duplicates: the same type and title words
/// (hashtags, stamps and words under 3 letters aside, order ignored) of which at least
/// [`NEAR_DUP`] are shared, each title having 3 or more, and the same [`names`]: templated rows
/// that differ by one unit, watch, id or date (`agentctl@inbox-plan.service` and
/// `agentctl@nightly-measure.service` failed) are two rows however many words they share. The
/// area does not count: inbox-triage rewrites a filed row's area, so a filer that files the same
/// words again would miss its own row (research-pick's `research(roster):` row, re-scoped to
/// `research(notes):`, filed nightly). Deterministic, and strict on purpose: a refused near-dup
/// exits 3, which callers read as already filed, so a false twin would drop a row. A [`sibling`]
/// of the session line `from` is never one: one session's follow-ups that differ only in a short
/// group word (`CI` against `notes`) share 87% of their words (ar-5824).
pub(super) fn near_twin<'a>(content: &'a str, text: &str, from: Option<&str>) -> Option<&'a str> {
    let line = format!("- [ ] {text}");
    let (kind, want) = title_words(&line);
    if want.len() < 3 {
        return None;
    }
    let own = names(&line);
    let lines: Vec<&str> = content.lines().collect();
    sheet::open_rows(content)
        .into_iter()
        .find(|&(n, l)| {
            let (k, have) = title_words(l);
            row_type(&k) == row_type(&kind)
                && have.len() >= 3
                && share(&want, &have) >= NEAR_DUP
                && names(l) == own
                && !from.is_some_and(|f| sibling(&lines, n - 1, f))
        })
        .map(|(_, l)| l)
}

/// The item a session's follow-up came from: its `#from/<item>`, lower-cased.
pub(crate) fn origin_item(text: &str) -> Option<String> {
    md::find_hashtags(text)
        .into_iter()
        .find_map(|t| t.strip_prefix("from/").map(str::to_lowercase))
        .filter(|o| !o.is_empty())
}

/// Whether the row at index `i` of `lines` is a sibling of the session line `from`: it came from
/// the same `#from/` item (on the row or a `was:` line under it), and from other words, since no
/// `was:` line is `from` again, tags aside. One session wrote both as separate lines (a plan
/// phase split into its passes), so they are never near twins. A line sent again is no sibling:
/// a filer re-sending its words still finds the row triage re-scoped. An exact twin
/// ([`open_twin`]) and a near one from any other item are twins as before.
pub(super) fn sibling(lines: &[&str], i: usize, from: &str) -> bool {
    let Some(item) = origin_item(from) else {
        return false;
    };
    let was: Vec<String> = md::row_details(lines, i)
        .into_iter()
        .filter_map(|d| d.strip_prefix("was: ").map(str::to_string))
        .collect();
    let words = |t: &str| crate::propose::bare_words(t).to_lowercase();
    let said = words(from);
    std::iter::once(lines[i])
        .chain(was.iter().map(String::as_str))
        .any(|l| origin_item(l).as_deref() == Some(item.as_str()))
        && !was.iter().any(|w| words(w) == said)
}

/// A row title's name-like tokens, lower-cased with edge punctuation trimmed: a word led by a
/// letter that also holds a digit, `_`, `@`, `/`, `:`, `-` or `.` (a unit, a watch, a lane, a
/// build), or an ISO date, so a dated template files one row per date. A token led by a digit or
/// a sign is a count or reading (`2 checks`, `7d 0.3`, `3/5`, `-3`), so a row whose numbers moved
/// is still the row.
pub(super) fn names(line: &str) -> Words {
    projects::row_title(line)
        .to_lowercase()
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| ",;:.()[]\"'`".contains(c)))
        .filter(|w| {
            let date = w.len() == 10
                && w.bytes().enumerate().all(|(i, b)| match i {
                    4 | 7 => b == b'-',
                    _ => b.is_ascii_digit(),
                });
            let named = w.chars().next().is_some_and(char::is_alphabetic)
                && w.chars()
                    .any(|c| c.is_ascii_digit() || "_@/:-.".contains(c));
            date || named
        })
        .map(str::to_string)
        .collect()
}

/// The type half of a row's `type(area)`.
pub(super) fn row_type(kind: &Option<(String, String)>) -> Option<&str> {
    kind.as_ref().map(|(t, _)| t.as_str())
}

pub(super) type Words = std::collections::BTreeSet<String>;

/// A row line's `type(area)` and its title words, lower-cased and trimmed of punctuation, words
/// under 3 letters aside: the one reading [`near_twin`] and [`similar`] both score by.
pub(super) fn title_words(line: &str) -> (Option<(String, String)>, Words) {
    let title = projects::row_title(line).to_lowercase();
    let set = title
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|w| w.len() >= 3)
        .map(str::to_string)
        .collect();
    (projects::row_type_area(line), set)
}

/// The percent of both titles' words that the two sets share.
pub(super) fn share(a: &Words, b: &Words) -> usize {
    let union = a.union(b).count();
    if union == 0 {
        return 0;
    }
    a.intersection(b).count() * 100 / union
}

/// The open rows of `content` closest to `text`, best first, at most `top`, each with its
/// [`share`] (under [`MIN_SIMILAR`] is no match: one shared `the` makes none). A tie goes to the row of the
/// same `type(area)`, then to the one higher on the sheet. The same share as [`near_twin`], so
/// every row the writer would refuse is listed; the writer also needs the same [`names`], and only
/// this tie-break reads the area. A [`sibling`] of the line's own `#from/` item is not listed.
pub(super) fn similar<'a>(content: &'a str, text: &str, top: usize) -> Vec<(usize, &'a str)> {
    similar_where(content, text, top, MIN_SIMILAR, |_| true)
}

/// [`similar`] over only the open rows `keep` takes, at or above `floor`.
pub(super) fn similar_where<'a>(
    content: &'a str,
    text: &str,
    top: usize,
    floor: usize,
    keep: impl Fn(&str) -> bool,
) -> Vec<(usize, &'a str)> {
    let (kind, want) = title_words(&format!("- [ ] {text}"));
    let lines: Vec<&str> = content.lines().collect();
    let mut hits: Vec<(usize, bool, &str)> = lines
        .iter()
        .enumerate()
        .filter(|&(_, l)| md::is_open_task(l) && keep(l))
        .filter_map(|(i, &l)| {
            let (k, have) = title_words(l);
            let pct = share(&want, &have);
            (pct >= floor && !sibling(&lines, i, text)).then_some((pct, k == kind, l))
        })
        .collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    hits.into_iter().take(top).map(|(p, _, l)| (p, l)).collect()
}

/// `notes ptask <name> similar <text> [--top N] [--json]`: the open rows closest to `text`, TSV
/// `id<TAB>percent<TAB>row text` (`-` for a row with no id yet), or one JSON array of
/// `{id, percent, text, kind, lane}`. Reads only: the triager shows a model these few rows, not
/// the board. With `epic` it is the [`shortlist`] `add` checks a hand session's row against, on
/// both lanes whatever `lane` is, printed as `add` prints it ([`print_hits`]): for an epic, the
/// open epics and live plans most like it too, which plan-standard.sh holds an `epic: new` to.
/// The arguments of `ptask similar`.
#[derive(clap::Args)]
pub struct SimilarArgs {
    /// How many rows at most
    #[arg(long, default_value_t = 10)]
    pub(super) top: usize,
    /// One JSON array of `{id, percent, text, kind, lane}` instead
    #[arg(long)]
    pub(super) json: bool,
    /// The shortlist `add` checks a session's row against instead: the rows of both lanes,
    /// and for an epic the open epics and live plans most like it (kind epic or plan)
    #[arg(long, conflicts_with = "top")]
    pub(super) epic: bool,
    #[arg(required = true, num_args = 1.., allow_hyphen_values = true)]
    pub(super) text: Vec<String>,
}

pub fn similar_rows(p: &Profile, name: &str, a: &SimilarArgs, lane: Lane) -> Result<i32> {
    let (text, top, json, epic) = (&a.text.join(" "), a.top, a.json, a.epic);
    let hits = if epic {
        let row = format!("- [ ] {text}");
        let lanes = both_lanes(p, name)?;
        let plans = epic_plans(p, name, &row, &lanes)?;
        shortlist(&lanes, &plans, text)
    } else {
        let content = sheet_and_content(p, name, lane)?
            .map(|(_, c)| c)
            .unwrap_or_default();
        similar(&content, text, top)
            .into_iter()
            .map(|(pct, l)| Hit::of(pct, Kind::Row, lane, l))
            .collect()
    };
    if json {
        let out: Vec<serde_json::Value> = hits
            .iter()
            .map(|h| {
                serde_json::json!({
                    "id": h.id.clone().unwrap_or_default(),
                    "percent": h.pct,
                    "text": h.text,
                    "kind": h.kind.name(),
                    "lane": h.lane.name(),
                })
            })
            .collect();
        println!("{}", serde_json::Value::Array(out));
    } else if epic {
        print_hits(&hits);
    } else {
        for h in hits {
            println!("{}\t{}\t{}", h.id.as_deref().unwrap_or("-"), h.pct, h.text);
        }
    }
    Ok(0)
}

/// The least share, in percent, at which [`similar`] lists a row. Provisional: revisit when a
/// session line's real twin is missing from the rows it is shown.
pub(super) const MIN_SIMILAR: usize = 20;

/// The least share at which an epic's own slots list an epic or a plan, half [`MIN_SIMILAR`]: a
/// twin epic is worded as a new outcome. Provisional: ar-5349's title shared 14 with the title of
/// ar-4724's live plan and under 10 with the epic's own.
pub(super) const EPIC_MIN_SIMILAR: usize = 10;

/// The share of title words, in percent of both titles' words, that makes a near-duplicate.
pub(super) const NEAR_DUP: usize = 80;

/// The open row on `content` that lands the same PR as `text`, with that PR's number. Two
/// rows that land one PR are one piece of work whatever their type, area or wording
/// (unity-core-playground PR #2539 had four open rows, #2827 two). A row lands a PR when its
/// title says so ([`landed_pr`]); a row that only cites a PR, or is gated on one by a
/// `#pr/` tag (agent-queue's gate form), never matches. The qualifier must be equal too, so
/// `land platform PR #1594` and `land PR #1594` stay two rows: a false twin exits 3, which
/// callers read as already filed, and so drops a row.
pub(super) fn pr_twin<'a>(content: &'a str, text: &str) -> Option<(&'a str, u64)> {
    let want = landed_pr(&format!("- [ ] {text}"))?;
    sheet::open_rows(content)
        .into_iter()
        .map(|(_, l)| l)
        .find(|l| landed_pr(l).as_ref() == Some(&want))
        .map(|l| (l, want.1))
}

/// The PR a row's title lands, `(qualifier, number)`: a landing verb (`land`, `re-land`,
/// `reland`, `re-gate`, `regate`), an optional `pr` or `train`, then `#N`, `PR#N`, `repo#N`,
/// `owner/repo#N`, or a bare number after `pr`. The qualifier is the ref's repo, or the one
/// word between the verb and `pr` (`land platform PR #1594`), lower-cased; None when neither.
pub(super) fn landed_pr(line: &str) -> Option<(Option<String>, u64)> {
    const VERBS: [&str; 5] = ["land", "re-land", "reland", "re-gate", "regate"];
    let text = md::task_text(line).to_lowercase();
    let title = projects::row_prefix(&text).map_or(text.as_str(), |(_, _, t)| t);
    let words: Vec<&str> = title
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ':' | ';' | '.')))
        .collect();
    let at = |j: usize| words.get(j).copied().unwrap_or("");
    words.iter().enumerate().find_map(|(i, w)| {
        if !VERBS.contains(w) {
            return None;
        }
        let mut j = i + 1;
        let mut qual = None;
        if at(j + 1) == "pr" && at(j) != "pr" {
            qual = Some(at(j).to_string());
            j += 1;
        }
        let pr = at(j) == "pr";
        if pr || at(j) == "train" {
            j += 1;
        }
        let w = at(j);
        if let Some((repo, n)) = w.split_once('#') {
            let repo = repo
                .rsplit('/')
                .next()
                .filter(|r| !r.is_empty() && *r != "pr");
            return Some((repo.map(str::to_string).or(qual), n.parse().ok()?));
        }
        pr.then(|| w.parse().ok().map(|n| (qual, n))).flatten()
    })
}
