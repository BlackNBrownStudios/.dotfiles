//! The dups gate's view of a doc move across the two dotfiles repos. skill-drift reads the pair repo from its stowed
//! checkout, which holds main: the text the item's other PR deletes is still there, so the half that adds it to this repo
//! read as a restatement, and the other half could not land first either (the links it leaves point at files only this half
//! has). .dotfiles#8073 and .dotfiles-private#914 each waited on the other (ar-13163). So a pair is spared when its other
//! side is a line an open PR of the pair repo, naming the same item, deletes and does not add back. Only an exact deletion
//! spares: a line that PR keeps still stops this landing, and one it rewords is an added line its own landing scores. The
//! split gate refuses a full landing while that PR is open, so the item stays open until the deletion lands.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use super::ctx::{git, word, Ctx};
use super::split;
use super::tree::Hit;

/// The doc lines one PR deletes, by path in its repo, less any it adds back to a doc of that repo.
type Cut = HashMap<String, HashSet<String>>;

/// The pair repo of a dotfiles PR: its stowed checkout, resolved as skill-drift prints its files.
pub(super) struct Pair<'a> {
    c: &'a Ctx,
    repo: &'static str,
    dir: String,
}

impl<'a> Pair<'a> {
    /// The pair of the repo named ME, None when it is not stowed here.
    pub(super) fn of(c: &'a Ctx, me: &str) -> Option<Self> {
        let (repo, dir) = match me {
            ".dotfiles" => (".dotfiles-private", &c.stowed[1]),
            ".dotfiles-private" => (".dotfiles", &c.stowed[0]),
            _ => return None,
        };
        let dir = std::fs::canonicalize(dir).ok()?;
        let dir = dir.to_string_lossy().into_owned();
        Some(Self { c, repo, dir })
    }

    /// FILE's path in the pair checkout, None when it is not in it.
    fn rel<'f>(&self, file: &'f str) -> Option<&'f str> {
        file.strip_prefix(&self.dir)?.strip_prefix('/')
    }

    /// HITS less each whose other side the item's open pair PRs delete. The forge is read only when a hit's other side
    /// is in the pair checkout.
    pub(super) fn spare(&self, hits: Vec<Hit>) -> Result<Vec<Hit>, String> {
        self.spare_by(hits, || split::item_prs(self.c, self.repo))
    }

    fn spare_by(
        &self,
        hits: Vec<Hit>,
        open: impl FnOnce() -> Result<Vec<String>, String>,
    ) -> Result<Vec<Hit>, String> {
        if self.c.item.is_empty() || !hits.iter().any(|h| self.rel(&h.theirs.0).is_some()) {
            return Ok(hits);
        }
        let prs = open()?;
        let cuts = prs
            .iter()
            .map(|n| self.cut(n))
            .collect::<Result<Vec<_>, _>>()?;
        let gone = |(file, line): &(String, String)| {
            let Some((rel, text)) = self.rel(file).zip(line_of(file, line)) else {
                return false;
            };
            cuts.iter()
                .any(|c| c.get(rel).is_some_and(|l| l.contains(text.trim())))
        };
        let all = hits.len();
        let left: Vec<_> = hits.into_iter().filter(|h| !gone(&h.theirs)).collect();
        if left.len() < all {
            let of: Vec<_> = prs.iter().map(|n| format!("{}#{n}", self.repo)).collect();
            println!(
                "dups: {} restated line(s) are deleted by the item's open pair PR {}, so they do not count",
                all - left.len(),
                of.join(" ")
            );
        }
        Ok(left)
    }

    /// What the pair repo's PR N deletes, from its head on the checkout's origin.
    fn cut(&self, n: &str) -> Result<Cut, String> {
        let at = |args: &[&str]| git(&[&["-C", self.dir.as_str()][..], args].concat());
        let head = format!("refs/pull/{n}/head");
        let listed = at(&["ls-remote", "origin", &head])?;
        let oid = word(&listed, 0);
        if oid.is_empty() {
            return Err(format!("{}'s origin has no {head}", self.dir));
        }
        self.c.fetch(&self.dir, &["origin", "main", &head])?;
        let mb = at(&["merge-base", oid, "origin/main"])?;
        // --no-renames: a doc moved inside the pair repo deletes its old lines and adds them back elsewhere.
        let diff = at(&[
            "-c",
            "core.quotePath=false",
            "diff",
            "-U0",
            "--no-renames",
            &mb,
            oid,
            "--",
            "*.md",
            "*.role",
        ])?;
        Ok(cut_in(&diff))
    }
}

/// The text of FILE's line LINE (from 1).
fn line_of(file: &str, line: &str) -> Option<String> {
    let n: usize = line.parse().ok()?;
    let text = std::fs::read(Path::new(file)).ok()?;
    let text = String::from_utf8_lossy(&text);
    text.lines().nth(n.checked_sub(1)?).map(str::to_string)
}

/// The lines a -U0 diff deletes, trimmed. A hunk's header counts its lines, so a deleted "-- x" never reads as a file name.
fn cut_in(diff: &str) -> Cut {
    let count = |w: &str| match w.split_once(',') {
        Some((_, n)) => n.parse().unwrap_or(0),
        None => 1,
    };
    let (mut file, mut cut, mut back) = (String::new(), Cut::new(), HashSet::new());
    let (mut dels, mut adds) = (0usize, 0usize);
    for l in diff.lines() {
        if let Some(t) = l.strip_prefix('-').filter(|_| dels > 0) {
            dels -= 1;
            let lines = cut.entry(file.clone()).or_default();
            lines.insert(t.trim().to_string());
        } else if let Some(t) = l.strip_prefix('+').filter(|_| adds > 0) {
            adds -= 1;
            back.insert(t.trim().to_string());
        } else if let Some(f) = l.strip_prefix("--- a/") {
            // git ends a name with a space in it with a tab.
            file = f.strip_suffix('\t').unwrap_or(f).to_string();
        } else if l.starts_with("@@ ") {
            (dels, adds) = (count(word(l, 1)), count(word(l, 2)));
        }
    }
    for lines in cut.values_mut() {
        lines.retain(|t| !back.contains(t));
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_is_each_line_deleted_and_not_added_back() {
        let diff = "--- a/x y.md\t\n+++ b/x y.md\t\n@@ -3,3 +3 @@ # h\n-gone\n--- a/not a file\n-moved\n+a link\n--- a/old.md\n+++ /dev/null\n@@ -1 +0,0 @@\n-  whole doc \n--- /dev/null\n+++ b/new.md\n@@ -0,0 +1 @@\n+moved\n";
        let cut = cut_in(diff);
        let of = |f: &str| {
            let mut l: Vec<_> = cut[f].iter().map(String::as_str).collect();
            l.sort_unstable();
            l
        };
        assert_eq!(of("x y.md"), ["-- a/not a file", "gone"]);
        assert_eq!(of("old.md"), ["whole doc"]);
        assert_eq!(cut.len(), 2);
    }

    fn in_repo(dir: &str, args: &[&str]) {
        let who = ["-C", dir, "-c", "user.name=t", "-c", "user.email=t@t"];
        git(&[&who[..], args].concat()).unwrap();
    }

    /// The doc move of .dotfiles#8073 and .dotfiles-private#914: a public PR adds to a doc the lines a private doc holds,
    /// and private PR 7 deletes the first of its three. Real git: the private checkout, on main, and its origin.
    fn split_move(name: &str) -> (fleet_base::test_util::Scratch, Ctx) {
        let s = fleet_base::test_util::Scratch::new(name);
        let at = |d: &str| s.0.join(d).to_string_lossy().into_owned();
        let (origin, private, public) = (at("origin.git"), at("private"), at("public"));
        std::fs::create_dir(&public).unwrap();
        git(&["init", "-q", "--bare", "-b", "main", &origin]).unwrap();
        git(&["init", "-q", "-b", "main", &private]).unwrap();
        in_repo(&private, &["remote", "add", "origin", &origin]);
        let doc = format!("{private}/QUEUE.md");
        std::fs::write(&doc, "moved line\nkept line\nlast line\n").unwrap();
        in_repo(&private, &["add", "-A"]);
        in_repo(&private, &["commit", "-qm", "base"]);
        in_repo(&private, &["push", "-q", "origin", "main"]);
        in_repo(&private, &["checkout", "-q", "--detach"]);
        std::fs::write(&doc, "kept line\nlast line\n").unwrap();
        in_repo(&private, &["commit", "-qam", "cut"]);
        in_repo(&private, &["push", "-q", "origin", "HEAD:refs/pull/7/head"]);
        in_repo(&private, &["checkout", "-q", "main"]);
        let c = Ctx {
            item: "ar-x".into(),
            stowed: [public, private],
            ..Ctx::default()
        };
        (s, c)
    }

    /// The public PR's line N restating line N of FILE in the pair checkout.
    fn hit(pair: &Pair, file: &str, n: usize) -> Hit {
        Hit {
            mine: ("/pub/store.md".into(), n.to_string()),
            theirs: (format!("{}/{file}", pair.dir), n.to_string()),
        }
    }

    #[test]
    fn a_doc_move_lands_its_first_half_and_a_line_the_pair_pr_keeps_still_counts() {
        let (_s, c) = split_move("gate-pair-cut");
        let pair = Pair::of(&c, ".dotfiles").unwrap();
        let both = || vec![hit(&pair, "QUEUE.md", 1), hit(&pair, "QUEUE.md", 2)];
        let open = |n: &str| Ok(vec![n.to_string()]);
        assert_eq!(
            pair.spare_by(vec![hit(&pair, "QUEUE.md", 1)], || open("7")),
            Ok(vec![])
        );
        // NEGATIVE CONTROLS: the kept line counts, and with no open PR of the item both do
        assert_eq!(
            pair.spare_by(both(), || open("7")),
            Ok(vec![hit(&pair, "QUEUE.md", 2)])
        );
        assert_eq!(pair.spare_by(both(), || Ok(vec![])), Ok(both()));
        // A forge or a head that cannot be read is an error, never a spared line.
        let down = pair.spare_by(both(), || Err("down".into()));
        assert_eq!(down, Err("down".into()));
        let gone = pair.spare_by(both(), || open("8")).unwrap_err();
        assert!(gone.ends_with("has no refs/pull/8/head"), "{gone}");
    }

    #[test]
    fn a_hit_outside_the_pair_checkout_asks_no_forge() {
        let (_s, c) = split_move("gate-pair-own");
        let pair = Pair::of(&c, ".dotfiles").unwrap();
        let own = || {
            vec![Hit {
                mine: ("/pub/a.md".into(), "1".into()),
                theirs: ("/pub/b.md".into(), "1".into()),
            }]
        };
        let asked = || panic!("the forge was asked");
        assert_eq!(pair.spare_by(own(), asked), Ok(own()));
    }
}
