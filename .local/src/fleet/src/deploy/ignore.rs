//! stow's ignore rules, as `stow --no-folding` applies them to one repo: the top-level
//! `.stow-local-ignore` (stow's built-in list when there is none), each line an ERE. A pattern with
//! a `/` matches the path from the repo root, written `/<prefix>`; any other matches one component.
//! A directory that matches prunes everything under it. The ignore file itself is always ignored.

use fleet_base::ere::Ere;
use std::collections::HashMap;

/// stow's built-in list, for a repo with no `.stow-local-ignore`.
const STOW_DEFAULT_IGNORE: [&str; 16] = [
    "RCS",
    ".+,v",
    "CVS",
    r"\.\#.+",
    r"\.cvsignore",
    r"\.svn",
    "_darcs",
    r"\.hg",
    r"\.git",
    r"\.gitignore",
    r"\.gitmodules",
    ".+~",
    r"\#.*\#",
    "^/README.*",
    "^/LICENSE.*",
    "^/COPYING",
];

/// One repo's compiled ignore rules and the per-prefix answers already worked out.
pub struct Ignore {
    path: Option<Ere>,
    comp: Option<Ere>,
    memo: HashMap<String, bool>,
}

impl Ignore {
    /// The rules of the repo at `repo`.
    pub fn load(repo: &str) -> Ignore {
        let pats: Vec<String> = match std::fs::read(format!("{repo}/.stow-local-ignore")) {
            Err(_) => STOW_DEFAULT_IGNORE.iter().map(|s| s.to_string()).collect(),
            Ok(b) => String::from_utf8_lossy(&b)
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(str::to_string)
                .collect(),
        };
        Ignore::from_patterns(&pats)
    }

    /// The rules of these lines. A pattern stow anchors itself (`^...$`) is stripped of its anchors
    /// before the whole is anchored; one that does not compile is dropped, as stow's own regex
    /// would reject it rather than ignore everything.
    pub fn from_patterns(pats: &[String]) -> Ignore {
        let (mut path, mut comp) = (Vec::new(), Vec::new());
        for p in pats {
            let p = p.strip_prefix('^').unwrap_or(p);
            let p = p.strip_suffix('$').unwrap_or(p);
            if !Ere::new(&format!("^({p})$")).ok() {
                continue;
            }
            if p.contains('/') {
                path.push(format!("({p})"));
            } else {
                comp.push(format!("({p})"));
            }
        }
        let join =
            |v: Vec<String>| (!v.is_empty()).then(|| Ere::new(&format!("^({})$", v.join("|"))));
        Ignore {
            path: join(path),
            comp: join(comp),
            memo: HashMap::new(),
        }
    }

    /// `path` (repo-relative) is ignored by stow: it, or a directory above it, matches.
    pub fn ignored(&mut self, path: &str) -> bool {
        if path == ".stow-local-ignore" {
            return true;
        }
        let mut prefix = String::new();
        for comp in path.split('/').filter(|c| !c.is_empty()) {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(comp);
            let key = format!("/{prefix}");
            let hit = match self.memo.get(&key) {
                Some(h) => *h,
                None => {
                    let h = self.path.as_ref().is_some_and(|re| re.is_match(&key))
                        || self.comp.as_ref().is_some_and(|re| re.is_match(comp));
                    self.memo.insert(key, h);
                    h
                }
            };
            if hit {
                return true;
            }
        }
        false
    }
}
