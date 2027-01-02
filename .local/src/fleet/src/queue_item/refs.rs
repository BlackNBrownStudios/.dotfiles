//! The PRs a piece of text names, each `<owner>/<repo>#<n>`, and those a land headline lands.

/// `pr_list`: the words of `v` (commas are spaces), each forge PR URL written
/// `<owner>/<repo>#<n>`, each word once in its first place.
pub fn pr_list(v: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in v.replace(',', " ").split_whitespace() {
        let w = pr_url(w);
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// One word with its first PR URL (`http[s]://<host>/<owner>/<repo>/pull[s]/<n>...`) written
/// `<owner>/<repo>#<n>`, the rest of the word past the URL dropped.
fn pr_url(w: &str) -> String {
    let mut from = 0;
    while let Some(i) = w[from..].find("http").map(|i| i + from) {
        let rest = &w[i..];
        let tail = rest
            .strip_prefix("https://")
            .or_else(|| rest.strip_prefix("http://"));
        if let Some(r) = tail.and_then(url_ref) {
            return format!("{}{r}", &w[..i]);
        }
        from = i + 4;
    }
    w.to_string()
}

/// `<host>/<owner>/<repo>/pull[s]/<n>...` -> `<owner>/<repo>#<n>`.
fn url_ref(s: &str) -> Option<String> {
    let mut p = s.splitn(5, '/');
    let (host, owner, repo, pull) = (p.next()?, p.next()?, p.next()?, p.next()?);
    let n: String = p.next()?.chars().take_while(char::is_ascii_digit).collect();
    let ok = !host.is_empty() && !owner.is_empty() && !repo.is_empty() && !n.is_empty();
    (ok && (pull == "pull" || pull == "pulls")).then(|| format!("{owner}/{repo}#{n}"))
}

/// The `<owner>/<repo>#<n>` refs in `s`, as `grep -oE '[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+'` finds
/// them: each as a byte range.
fn repo_refs(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let name = |c: u8| c.is_ascii_alphanumeric() || b"_.-".contains(&c);
    let run = |mut i: usize, f: &dyn Fn(u8) -> bool| {
        while i < b.len() && f(b[i]) {
            i += 1;
        }
        i
    };
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let owner = run(i, &name);
        let repo = if owner > i && b.get(owner) == Some(&b'/') {
            run(owner + 1, &name)
        } else {
            0
        };
        let n = if repo > owner + 1 && b.get(repo) == Some(&b'#') {
            run(repo + 1, &|c: u8| c.is_ascii_digit())
        } else {
            0
        };
        if n > repo + 1 && repo > 0 {
            out.push((i, n));
            i = n;
        } else {
            i += 1;
        }
    }
    out
}

/// The PRs a land step lands: its `title` starts with the word land, and they are `pr` and each
/// `<owner>/<repo>#<n>` or forge URL on `line`. None when the title is not the word land, or `line`
/// has a bare `#7`, which names no repo. `Item::lands_pr` reads it for every owner check (the
/// shell asks `owner-check --land-steps`), and `fleet-bench prs` here, so a land step owns its PR there
/// as dispatch counts it, but for one queued behind a review of a PR it only waits for (`Item::awaits`).
pub fn land_step_refs(title: &str, line: &str, pr: &str) -> Vec<String> {
    let word = title
        .strip_prefix("land")
        .or_else(|| title.strip_prefix("Land"));
    if !word.is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_alphabetic())) {
        return Vec::new();
    }
    let listed = pr_list(line).join(" ");
    let found = repo_refs(&listed);
    let mut bare = listed.clone();
    for (a, z) in found.iter().rev() {
        bare.replace_range(a..z, "");
    }
    if bare
        .as_bytes()
        .windows(2)
        .any(|w| w[0] == b'#' && w[1].is_ascii_digit())
    {
        return Vec::new();
    }
    let mut refs = pr_list(pr);
    refs.extend(found.iter().map(|&(a, z)| listed[a..z].to_string()));
    refs
}

/// The PRs a land headline lands, not those it only names: the refs right after the word land, past any
/// "PR", "and" or "+" (`land o/r#1 and o/s#2 once o/t#3 merges` lands the first two). A review of one of
/// these never holds the step (hold.rs unmerged_review), or it would wait on its own merge.
pub fn land_objects(head: &str) -> Vec<String> {
    let mut out = Vec::new();
    if land_step_refs(head, head, "").is_empty() {
        return out;
    }
    let listed = pr_list(head).join(" ");
    for w in listed.split(' ').skip(1) {
        match repo_refs(w).first() {
            Some(&(0, z)) => {
                out.push(w[..z].to_string());
                if z < w.len() {
                    break;
                }
            }
            _ if ["pr", "prs", "and", "+", "&"].contains(&w.to_ascii_lowercase().as_str()) => {}
            _ => break,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // ar-1228
    #[test]
    fn pr_list_writes_each_url_as_its_ref_once() {
        assert_eq!(
            pr_list("o/r#1,https://github.com/o/r/pull/1 http://forge.x/a/b/pulls/9/files"),
            ["o/r#1", "a/b#9"]
        );
        assert_eq!(pr_list("(https://h/o/r/pull/3)"), ["(o/r#3"]);
        assert_eq!(
            pr_list("https://h/o/issues/3 x"),
            ["https://h/o/issues/3", "x"]
        );
    }

    #[test]
    fn land_step_refs_are_the_prs_a_land_headline_names() {
        assert_eq!(
            land_step_refs("Land PR o/r#1 (branch b)", "Land PR o/r#1 (branch b)", ""),
            ["o/r#1"]
        );
        assert_eq!(
            land_step_refs("land: the fix", "land https://git.h/o/r/pulls/3", "o/r#2"),
            ["o/r#2", "o/r#3"]
        );
        assert!(land_step_refs("landing o/r#1", "landing o/r#1", "").is_empty());
        assert!(land_step_refs("land #7 o/r#1", "land #7 o/r#1", "").is_empty());
    }

    #[test]
    fn land_objects_are_the_prs_landed_and_not_those_waited_for() {
        let at = |h: &str| land_objects(h).join(" ");
        assert_eq!(at("Land PR o/r#1 (branch b) once o/s#2 merges"), "o/r#1");
        assert_eq!(
            at("land: https://h/o/r/pull/1, o/s#2 and o/t#3 after o/u#4"),
            "o/r#1 o/s#2 o/t#3"
        );
        assert_eq!(at("land o/r#1: o/s#2 merges first"), "o/r#1");
        assert_eq!(at("land o/r#12"), "o/r#12");
        // NEGATIVE CONTROLS: a PR named after other words, a bare number and no land step.
        for h in [
            "land the private half once o/r#1 merges",
            "land #7 o/r#1",
            "landing o/r#1",
            "land",
            "",
        ] {
            assert_eq!(at(h), "", "{h}");
        }
    }

    #[test]
    fn repo_refs_find_what_grep_finds() {
        let s = "a o/r#1 x/y#2z w/#3 /q#4 o.k/r-s_t#55";
        let got: Vec<&str> = repo_refs(s).iter().map(|&(a, z)| &s[a..z]).collect();
        assert_eq!(got, ["o/r#1", "x/y#2", "o.k/r-s_t#55"]);
    }
}
