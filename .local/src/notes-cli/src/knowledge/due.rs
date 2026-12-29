//! `notes knowledge due`: the articles the nightly curate pass restructures, oversize ones first

use super::*;
use std::cmp::Reverse;

/// How `due` orders a page: fits the limit, outside core, smaller (oversize only), `reviewed`, path.
type Rank = (bool, bool, Reverse<usize>, String, PathBuf);

/// The `n` articles that most need a whole-article review. A page over [`PAGE_MAX`] comes first,
/// so the curate pass splits it (the schema's "Size" rule): core domains before the rest, the
/// largest first, and its line names its size. Oversize pages take at most `n - 1` slots (all of
/// one), so a split apply keeps refusing never stops the rotation. Then oldest `reviewed` first, a
/// missing one counting as oldest, ties by path. Vault-relative paths.
pub fn due(p: &Profile, n: usize) -> Result<Vec<String>> {
    let reg = registry::load(p)?;
    let mut rows: Vec<(Rank, String)> = articles(p)
        .into_iter()
        .map(|f| {
            let content = fs::read_to_string(&f).unwrap_or_default();
            let reviewed = frontmatter(&content)
                .and_then(|fm| fm.get("reviewed").cloned())
                .unwrap_or_default();
            let bytes = content.len();
            let over = bytes > PAGE_MAX;
            let core = over
                && reg
                    .as_ref()
                    .and_then(|r| r.find(&p.knowledge, &f))
                    .is_some_and(|d| d.kind() == Kind::Core);
            let rel = format!("{}.md", config::wikilink(&p.root, &f));
            let line = match over {
                true => format!("{rel} ({bytes} bytes, over the {PAGE_MAX}-byte page limit)"),
                false => rel,
            };
            let size = Reverse(if over { bytes } else { 0 });
            ((!over, !core, size, reviewed, f), line)
        })
        .collect();
    rows.sort();
    let (over, rest): (Vec<_>, Vec<_>) = rows.into_iter().partition(|((fits, ..), _)| !fits);
    Ok(pick(over, rest, n))
}

/// The first `n` of `over` then `rest`, each already in order, with `over` held to `n - 1` (all
/// of one) while `rest` has rows left to fill the slot.
fn pick<T>(over: Vec<(T, String)>, rest: Vec<(T, String)>, n: usize) -> Vec<String> {
    let cap = n.saturating_sub(1).max(1);
    let spare = n.saturating_sub(over.len().min(cap) + rest.len());
    let take = over.len().min(cap + spare);
    let over = over.into_iter().take(take);
    over.chain(rest).take(n).map(|(_, line)| line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("notes-kdue-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("knowledge")).unwrap();
        dir
    }

    fn profile(root: &Path) -> Profile {
        config::test_profile(root.to_str().unwrap())
    }

    #[test]
    fn due_puts_never_reviewed_first_and_skips_logs_and_schema() {
        let root = vault("due");
        let k = root.join("knowledge");
        fs::write(k.join("SCHEMA.md"), SCHEMA_TEMPLATE).unwrap();
        fs::create_dir_all(k.join("_log/2026/10")).unwrap();
        fs::write(k.join("_log/2026/10/2026-10-13.md"), "x").unwrap();
        fs::write(
            k.join("old.md"),
            "---\ntitle: o\nreviewed: 2026-01-01\n---\n",
        )
        .unwrap();
        fs::write(
            k.join("new.md"),
            "---\ntitle: n\nreviewed: 2026-10-01\n---\n",
        )
        .unwrap();
        fs::write(k.join("never.md"), "# never\n").unwrap();
        assert_eq!(
            due(&profile(&root), 5).unwrap(),
            vec!["knowledge/never.md", "knowledge/old.md", "knowledge/new.md"]
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn due_lists_oversize_pages_first_core_then_largest_with_their_size() {
        let root = vault("due-oversize");
        let k = root.join("knowledge");
        fs::write(
            k.join("domains.toml"),
            "[[domain]]\nid = \"core/ops\"\nis = \"how we ship\"\n\n[[domain]]\nid = \"subjects/x\"\nis = \"x\"\n",
        )
        .unwrap();
        for d in ["core/ops", "subjects/x"] {
            fs::create_dir_all(k.join(d)).unwrap();
        }
        let page = |reviewed: &str, extra: usize| {
            let head = format!("---\ntitle: t\nreviewed: {reviewed}\n---\n");
            format!("{head}{}", "z".repeat(PAGE_MAX + extra - head.len()))
        };
        // Never reviewed, but under the limit: it waits behind every oversize page.
        fs::write(k.join("never.md"), "# never\n").unwrap();
        // Exactly at the limit is not oversize (negative control).
        fs::write(k.join("subjects/x/at.md"), page("2026-01-01", 0)).unwrap();
        fs::write(k.join("subjects/x/big.md"), page("2026-01-01", 900)).unwrap();
        fs::write(k.join("core/ops/small.md"), page("2026-10-01", 1)).unwrap();
        fs::write(k.join("core/ops/large.md"), page("2026-10-01", 500)).unwrap();
        let got = due(&profile(&root), 5).unwrap();
        let paths: Vec<&str> = got.iter().map(|l| l.split(' ').next().unwrap()).collect();
        assert_eq!(
            paths,
            vec![
                "knowledge/core/ops/large.md",
                "knowledge/core/ops/small.md",
                "knowledge/subjects/x/big.md",
                "knowledge/never.md",
                "knowledge/subjects/x/at.md",
            ]
        );
        assert_eq!(
            got[0],
            format!(
                "knowledge/core/ops/large.md ({} bytes, over the {PAGE_MAX}-byte page limit)",
                PAGE_MAX + 500
            )
        );
        assert_eq!(got[3], "knowledge/never.md");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn oversize_pages_leave_one_slot_to_the_rotation_unless_nothing_else_is_left() {
        let rows = |names: &[&str]| -> Vec<((), String)> {
            names.iter().map(|n| ((), n.to_string())).collect()
        };
        let got = pick(rows(&["o1", "o2", "o3"]), rows(&["r1", "r2"]), 3);
        assert_eq!(got, vec!["o1", "o2", "r1"]);
        // n = 1 is the split's slot.
        assert_eq!(pick(rows(&["o1", "o2"]), rows(&["r1"]), 1), vec!["o1"]);
        // Nothing else to review: oversize pages fill every slot.
        let got = pick(rows(&["o1", "o2", "o3"]), rows(&[]), 3);
        assert_eq!(got, vec!["o1", "o2", "o3"]);
        let got = pick(rows(&["o1", "o2", "o3"]), rows(&["r1"]), 4);
        assert_eq!(got, vec!["o1", "o2", "o3", "r1"]);
    }
}
