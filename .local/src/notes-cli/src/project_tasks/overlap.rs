//! Whether a new row overlaps work a live agent-queue item holds (ar-7421): two sessions that
//! filed the same work in other words (ar-7418 against ar-7410..ar-7412, 2026-12-02) ran it twice.
//! The filer reports the overlap and the queue acts on it (agent-queue `add`); nothing here refuses.

use super::*;

/// The agent-queue a filer asks which live items hold its candidate rows (`agent-queue overlaps`).
pub(crate) const QUEUE_BIN: &str = "agent-queue";

/// The agent-queue a close asks whether a live item holds a parent ([`super::close_spent_parents`]):
/// [`QUEUE_BIN`], and in a test the stand-in its thread set ([`QUEUE`]), none by default.
#[cfg(not(test))]
pub(super) fn queue_bin() -> String {
    QUEUE_BIN.to_string()
}

#[cfg(test)]
pub(super) fn queue_bin() -> String {
    QUEUE.with(|q| q.borrow().clone())
}

#[cfg(test)]
thread_local! {
    /// This test thread's agent-queue: a path that does not exist (a queue that holds nothing)
    /// until the test sets a stand-in.
    pub(crate) static QUEUE: std::cell::RefCell<String> =
        std::cell::RefCell::new("/nonexistent/agent-queue".to_string());
}

/// The least [`share`] of title words that reads as the same work. Calibrated on the 951 agent rows
/// filed 2026-12-01 and 12-02: the rewrite ar-7418 shares 30% with the phase row ar-7411 it
/// duplicated, and no unrelated row came within 10% of it. Under [`MIN_SIMILAR`]'s floor of 20, a
/// templated row (a watch, a stranded PR) matched its siblings by their shared template.
// mechanism: pinned by the controls in this file's tests, so a change is a PR that re-runs them
pub(super) const OVERLAP_MIN: usize = 25;

/// The least number of title words two rows share to overlap: a short title meets [`OVERLAP_MIN`]
/// on one or two common words.
pub(super) const OVERLAP_WORDS: usize = 3; // mechanism: part of what alike means, with OVERLAP_MIN

/// The most candidate rows the queue is asked about, best first.
pub(super) const OVERLAP_TOP: usize = 10; // mechanism: bounds one argv to agent-queue

/// A row's [`names`], less phase markers (`p1`, `p12`, and the ordinals `pass 9`, `phase 2`): one
/// plan's phases are told apart by them, and a rewrite of a phase names none.
fn bare_names(line: &str) -> Words {
    names(line)
        .into_iter()
        .filter(|n| {
            !(n.len() > 1 && n.starts_with('p') && n[1..].bytes().all(|b| b.is_ascii_digit()))
                && !n.split_once(' ').is_some_and(|(w, _)| SERIES.contains(&w))
        })
        .collect()
}

/// The repo a row's work lands in, from the `(<repo> PR)` a plan phase's title carries (`(platform
/// PR)`, `(unity-core-playground PR)`), lower-cased; none when the title names no PR. Plans for two
/// repos share most title words (platform and ucp copy-stock-zero, ar-8658), and a plain repo name
/// like `platform` is no [`names`] unit, so the repo is read here: the last word before `PR` in the last such
/// group, so `(the platform PR)` reads as `platform`. A row naming no repo is never told apart by this.
fn target_repo(line: &str) -> Option<String> {
    let title = projects::row_title(line).to_lowercase();
    title.rsplit('(').find_map(|part| {
        let group = part.split(')').next()?;
        let repo = group.strip_suffix(" pr")?.split_whitespace().next_back()?;
        Some(repo.to_string())
    })
}

/// The open rows (on any of `lanes`) with an id that `text` overlaps, best first, each with its
/// [`share`]: at or above [`OVERLAP_MIN`], [`OVERLAP_WORDS`] title words in common, no names
/// that differ (both rows naming units, ids or dates, neither set within the other, are two rows of
/// one template, as [`near_twin`] reads them; a rewrite that names one more is the same work), and
/// no two target repos ([`target_repo`]): the same words filed against another repo are other work.
pub(super) fn candidates(lanes: &[(Lane, String)], text: &str) -> Vec<(usize, String)> {
    let line = format!("- [ ] {text}");
    let (_, want) = title_words(&line);
    let own = bare_names(&line);
    let own_repo = target_repo(&line);
    let mut hits: Vec<(usize, String)> = lanes
        .iter()
        .flat_map(|(_, content)| sheet::open_rows(content))
        .filter_map(|(_, l)| {
            let id = md::row_id(l)?;
            let (_, have) = title_words(l);
            let pct = share(&want, &have);
            let theirs = bare_names(l);
            let other_names = !own.is_empty()
                && !theirs.is_empty()
                && !own.is_subset(&theirs)
                && !theirs.is_subset(&own);
            (pct >= OVERLAP_MIN
                && want.intersection(&have).count() >= OVERLAP_WORDS
                && !other_names
                && !matches!((&own_repo, target_repo(l)), (Some(a), Some(b)) if *a != b))
            .then_some((pct, id))
        })
        .collect();
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    hits.truncate(OVERLAP_TOP);
    hits
}

/// `<bin> <args>` run once: its exit code and stdout when the code is one of `ok`, else why not
/// (the last line of its stderr, or why it could not start). Every question notes asks agent-queue.
pub(super) fn ask_queue(bin: &str, args: &[String], ok: &[i32]) -> Result<(i32, String)> {
    let out = std::process::Command::new(bin).args(args).output()?;
    match out.status.code().filter(|c| ok.contains(c)) {
        Some(c) => Ok((c, String::from_utf8_lossy(&out.stdout).into_owned())),
        None => {
            let err = String::from_utf8_lossy(&out.stderr);
            bail!("{}", err.trim().lines().last().unwrap_or("no output"))
        }
    }
}

/// `<bin> overlaps [--self <item>] <id>...`: each `<id><TAB><slug>` a live item other than the
/// writer's own (and its plan's) holds.
pub(super) fn holders(
    bin: &str,
    own: Option<&str>,
    ids: &[String],
) -> Result<Vec<(String, String)>> {
    let mut args = vec!["overlaps".to_string()];
    if let Some(o) = own {
        args.extend(["--self".to_string(), o.to_string()]);
    }
    args.extend(ids.iter().cloned());
    let (_, said) = ask_queue(bin, &args, &[0])?;
    Ok(said
        .lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            Some((f.next()?.to_string(), f.next()?.to_string()))
        })
        .collect())
}

/// The live item whose row `text` overlaps, best candidate first ([`candidates`]), reported on
/// stderr as `overlaps <slug> (row <id>, N% alike)`, the line agent-queue's `file_story` reads.
/// None when the writer names no queue, no row is alike, or no live item holds one; a queue that
/// cannot be asked is warned about and the row files without the check.
pub(super) fn overlap(p: &Profile, name: &str, text: &str, writer: &Writer) -> Option<String> {
    let bin = writer.queue.as_deref()?;
    let hits = match both_lanes(p, name) {
        Ok(lanes) => candidates(&lanes, text),
        Err(e) => {
            eprintln!("could not read {name}'s rows for overlapping live work: {e}");
            return None;
        }
    };
    if hits.is_empty() {
        return None;
    }
    let ids: Vec<String> = hits.iter().map(|(_, id)| id.clone()).collect();
    let held = match holders(bin, writer.from.as_deref(), &ids) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("could not ask {bin} whether live work holds a row like this one ({e}), so it was not checked");
            return None;
        }
    };
    hits.iter().find_map(|(pct, id)| {
        let (_, slug) = held.iter().find(|(i, _)| i == id)?;
        eprintln!("overlaps {slug} (row {id}, {pct}% alike)");
        Some(slug.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(rows: &[&str]) -> Vec<(Lane, String)> {
        let body: String = rows.iter().map(|r| format!("{r}\n")).collect();
        vec![(Lane::Agent, format!("# B\n\n## Tasks\n\n{body}"))]
    }

    const PHASES: [&str; 3] = [
        "- [ ] feat(hub): dropdowns open again (root cause in dotfiles-chips plugin state); work pod (P1) <!-- id:ar-7410 -->",
        "- [ ] feat(hub): old tables back in the chain dropdowns; Projects chip restored beside In (P2) <!-- id:ar-7411 -->",
        "- [ ] feat(hub): Board shows agent and human rows across every org, split per org in its (P3) <!-- id:ar-7412 -->",
    ];

    #[test]
    fn a_rewrite_of_a_phase_overlaps_its_row() {
        let text = "feat(hub): Projects chip with agent+human rows per org, Board merged in, tables back in chain dropdowns, chip icons, tighter spacing";
        let hits = candidates(&board(&PHASES), text);
        assert_eq!(hits.first().map(|h| h.1.as_str()), Some("ar-7411"));
        assert!(hits.iter().all(|h| h.1 != "ar-7410"), "{hits:?}");
        // An ordinal is a twin's name (ar-9798) but no phase marker here: the next pass still overlaps.
        let rows = ["- [/] chore(usage): usage-cleanup pass 9: run the usage-cleanup skill on the baseline <!-- id:ar-8266 -->"];
        let text =
            "chore(usage): usage-cleanup pass 10: run the usage-cleanup skill on the baseline";
        assert_eq!(
            candidates(&board(&rows), text)
                .first()
                .map(|h| h.1.as_str()),
            Some("ar-8266")
        );
    }

    #[test]
    fn unrelated_words_overlap_nothing() {
        let text = "fix(ci): the nightly bats job reads its timings from the new runner";
        assert!(candidates(&board(&PHASES), text).is_empty());
    }

    #[test]
    fn rows_of_one_template_naming_other_units_do_not_overlap() {
        let rows = ["- [ ] fix(watch): agentctl@inbox-plan.service failed 3 times since boot today <!-- id:ar-1 -->"];
        let text = "fix(watch): agentctl@nightly-measure.service failed 3 times since boot today";
        assert!(candidates(&board(&rows), text).is_empty());
    }

    #[test]
    fn a_rewrite_naming_one_more_unit_overlaps() {
        let rows = ["- [ ] fix(watch): agentctl@inbox-plan.service failed 3 times since boot today <!-- id:ar-1 -->"];
        let text = "fix(watch): agentctl@inbox-plan.service failed 3 times since boot today, as did agentctl@nightly-measure.service";
        assert_eq!(
            candidates(&board(&rows), text)
                .first()
                .map(|h| h.1.as_str()),
            Some("ar-1")
        );
    }

    #[test]
    fn a_row_with_no_id_is_no_candidate() {
        let rows =
            ["- [ ] feat(hub): old tables back in the chain dropdowns; Projects chip restored"];
        assert!(candidates(
            &board(&rows),
            "feat(hub): old tables back in the chain dropdowns"
        )
        .is_empty());
    }

    #[test]
    fn phases_of_plans_for_two_repos_do_not_overlap() {
        let rows = [
            "- [ ] remove the copies of the shared page scaffolding (unity-core-playground PR), pages and helpers (P4) <!-- id:ar-1 -->",
            "- [ ] lower the copy-stock baseline to the measured count (dotfiles-private PR), four lines (P2) <!-- id:ar-2 -->",
        ];
        let platform = "remove the copies of the shared page scaffolding (platform PR), pages and helpers (P4)";
        assert!(candidates(&board(&rows), platform).is_empty());
        // NEGATIVE CONTROL: the same words against the same repo are the same work, and a row that
        // names no repo is not told apart by one.
        let same = "remove the copies of the shared page scaffolding (unity-core-playground PR), pages and helpers (P4)";
        assert_eq!(
            candidates(&board(&rows), same)
                .first()
                .map(|h| h.1.as_str()),
            Some("ar-1")
        );
        let bare = "remove the copies of the shared page scaffolding, pages and helpers";
        assert_eq!(
            candidates(&board(&rows), bare)
                .first()
                .map(|h| h.1.as_str()),
            Some("ar-1")
        );
    }

    #[test]
    fn the_target_repo_is_the_pr_group_of_the_title() {
        let row =
            "- [ ] fix(x): remove the copies (dotfiles-private PR) (P2) #size/s <!-- id:ar-1 -->";
        assert_eq!(target_repo(row).as_deref(), Some("dotfiles-private"));
        assert_eq!(target_repo("- [ ] fix(x): the copies (P2) and (a b)"), None);
        let worded = "- [ ] fix(x): the copies (the platform PR)";
        assert_eq!(target_repo(worded).as_deref(), Some("platform"));
    }
}
