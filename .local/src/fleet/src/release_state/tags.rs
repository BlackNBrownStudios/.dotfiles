//! The tag reads release-state's native verbs, fleet-bench's release link and `agent-core project`
//! make, and the `agent-core git-release` verbs the shell reads them by (core_cli/git_release.rs). The
//! rules here have no shell twin since git-release.sh left bash; tests/unit/release_state*.bats pin
//! the verbs' output against fixtures of the same shape as the tests here.

use fleet_base::ere::{glob, Ere};
use std::path::Path;
use std::process::{Command, Stdio};

/// A tag that is a prerelease (`-rc1`, `-beta`, a game build on a core).
pub const PRERELEASE: &str = r"(^|-)v[0-9]+(\.[0-9]+)+-|-(rc|beta|alpha|pre|dev|snapshot)";

/// Whether `tag` is a prerelease by [`PRERELEASE`].
pub fn prerelease(tag: &str) -> bool {
    Ere::new(PRERELEASE).is_match(tag)
}

/// `vX.Y.Z` and nothing more: a release, not a prerelease or a build tag.
pub fn release(v: &str) -> bool {
    let parts: Vec<&str> = v.strip_prefix('v').unwrap_or("").split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Whether `repo` is a checkout of its own, which every git-release read needs: its `.git` is a
/// directory, or a submodule's file naming its git dir under the parent's `.git/modules/`. A
/// worktree's `.git` file names `.git/worktrees/` and is none. The shell asks it by
/// `agent-core git-release checkout`.
pub fn has_git(repo: &str) -> bool {
    if repo.is_empty() {
        return false;
    }
    let dot = Path::new(repo).join(".git");
    dot.is_dir()
        || std::fs::read_to_string(dot).is_ok_and(|s| {
            s.strip_prefix("gitdir: ")
                .is_some_and(|d| d.contains(".git/modules/") && !d.contains("/worktrees/"))
        })
}

/// `git -C repo <args>`'s stdout and whether it succeeded; stderr dropped, stdin closed.
pub fn git(repo: &str, args: &[&str]) -> (bool, String) {
    match fleet_base::output(
        Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    ) {
        Ok(o) => (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (false, String::new()),
    }
}

/// `branch_ref <dir> <branch>`: `<remote>/<branch>`, the remote the branch tracks, else origin.
pub fn branch_ref(repo: &str, branch: &str) -> String {
    let (_, r) = git(
        repo,
        &["config", "--get", &format!("branch.{branch}.remote")],
    );
    let r = r.trim_end_matches('\n');
    let r = if r.is_empty() || r == "." {
        "origin"
    } else {
        r
    };
    format!("{r}/{branch}")
}

/// The branch of the checkout's default ref (merge_proof_branch), empty when it has none.
pub fn default_branch(repo: &str) -> String {
    agent_core::merge_proof::merge_proof_branch(
        repo,
        &agent_core::merge_proof::env_remote(),
        &agent_core::merge_proof::env_branch(),
    )
    .unwrap_or_default()
}

/// How long a probe of an outside service or remote may take.
pub const PROBE_TIMEOUT: &str = "20"; // mechanism: a guard on each external call

/// `timeout <PROBE_TIMEOUT> <prog>`, its stdin closed and its stderr dropped.
pub fn probe(prog: &str) -> Command {
    let mut c = Command::new("timeout");
    c.args([PROBE_TIMEOUT, prog])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    c
}

/// Whether `git -C repo fetch -q <args>` answered inside the probe's time.
pub fn fetch(repo: &str, args: &[&str]) -> bool {
    let mut c = probe("git");
    c.args(["-C", repo, "fetch", "-q"])
        .args(args)
        .stdout(Stdio::null());
    fleet_base::status(&mut c).is_ok_and(|s| s.success())
}

/// The non-empty lines of `text`.
fn lines(text: &str) -> Vec<String> {
    text.split('\n')
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

/// The version a tag names, its product prefix (`<name>-v`, `<name>-web-v`)
/// and its `v` dropped: `shop-web-v1.4.0` is `1.4.0`.
pub fn tag_version(tag: &str) -> &str {
    let digit = |s: &str| s.as_bytes().first().is_some_and(u8::is_ascii_digit);
    let mut v = tag;
    while !digit(v) && !(v.starts_with('v') && digit(&v[1..])) {
        match v.find("-v") {
            Some(i) => v = &v[i + 2..],
            None => break,
        }
    }
    v.strip_prefix('v').unwrap_or(v)
}

/// `vX.Y.Z` exactly, the shape a release tag names.
pub fn release(v: &str) -> bool {
    Ere::new(r"^v[0-9]+\.[0-9]+\.[0-9]+$").is_match(v)
}

/// Whether a's version is b's or above, by GNU `sort -V` (the last line of the two
/// sorted is a's), ties of the version order broken as sort breaks them, by the locale's collation.
pub fn version_ge(a: &str, b: &str) -> bool {
    sort_v(tag_version(a), tag_version(b)).is_ge()
}

/// GNU `sort -V`'s order of two lines: `filevercmp`, ties broken by the locale's collation.
pub fn sort_v(a: &str, b: &str) -> std::cmp::Ordering {
    filevercmp(a.as_bytes(), b.as_bytes()).then_with(|| fleet_base::ere::collate(a, b))
}

/// Whether `v` is above `shipped` and a version the project could ship next,
/// the same major at most one minor up, or the next major at minor 0. The fields are read as the
/// shell reads them: a minor is the second dot field (the whole version with no dot), and one that
/// is no number is no next version.
pub fn version_next_ok(shipped: &str, v: &str) -> bool {
    let (s, v) = (tag_version(shipped), tag_version(v));
    if s == v || !version_ge(v, s) {
        return false;
    }
    let major = |x: &str| x.split('.').next().unwrap_or_default().to_string();
    let minor = |x: &str| x.split('.').nth(1).unwrap_or(x).to_string();
    let num = |x: &str| x.parse::<u64>().ok();
    let (sa, va, vb) = (major(s), major(v), minor(v));
    let near = match (num(&vb), num(&minor(s))) {
        (Some(b), Some(shipped)) => b <= shipped + 1,
        _ => false,
    };
    (va == sa && near) || (vb == "0" && num(&sa).is_some_and(|a| va == (a + 1).to_string()))
}

/// gnulib's `filevercmp`, the order `sort -V` sorts by: the empty string first, then a leading
/// `.`, then the names without their file suffix by `verrevcmp`, then whole.
fn filevercmp(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    if a == b {
        return Equal;
    }
    match (a.is_empty(), b.is_empty()) {
        (true, _) => return Less,
        (_, true) => return Greater,
        _ => {}
    }
    match (a[0] == b'.', b[0] == b'.') {
        (true, false) => return Less,
        (false, true) => return Greater,
        (true, true) => {
            let rank = |s: &[u8]| match s {
                b"." => 0,
                b".." => 1,
                _ => 2,
            };
            let (ra, rb) = (rank(a), rank(b));
            if ra != 2 || rb != 2 {
                return ra.cmp(&rb);
            }
        }
        _ => {}
    }
    let (pa, pb) = (prefix_len(a), prefix_len(b));
    let r = verrevcmp(&a[..pa], &b[..pb]);
    if r != 0 || (pa == a.len() && pb == b.len()) {
        return r.cmp(&0);
    }
    verrevcmp(a, b).cmp(&0)
}

/// The length of `s` without its file suffix: the trailing run of `.<alpha or ~><alnum or ~>*`
/// (gnulib's `file_prefixlen`; the first byte is never part of it).
fn prefix_len(s: &[u8]) -> usize {
    let n = s.len();
    let mut prefix = 0;
    let mut i = 0;
    loop {
        if i == n {
            return prefix;
        }
        i += 1;
        prefix = i;
        while i + 1 < n && s[i] == b'.' && (s[i + 1].is_ascii_alphabetic() || s[i + 1] == b'~') {
            i += 2;
            while i < n && (s[i].is_ascii_alphanumeric() || s[i] == b'~') {
                i += 1;
            }
        }
    }
}

/// gnulib's `verrevcmp`: Debian's version order, runs of non-digits by `order`, runs of digits by
/// their value, leading zeros aside.
fn verrevcmp(a: &[u8], b: &[u8]) -> i32 {
    let order = |s: &[u8], i: usize| -> i32 {
        match s.get(i) {
            None => 0,
            Some(c) if c.is_ascii_digit() => 0,
            Some(c) if c.is_ascii_alphabetic() => *c as i32,
            Some(b'~') => -1,
            Some(c) => *c as i32 + 256,
        }
    };
    let digit = |s: &[u8], i: usize| s.get(i).is_some_and(u8::is_ascii_digit);
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        let mut first_diff = 0;
        while (i < a.len() && !digit(a, i)) || (j < b.len() && !digit(b, j)) {
            let (x, y) = (order(a, i), order(b, j));
            if x != y {
                return x - y;
            }
            i += 1;
            j += 1;
        }
        while a.get(i) == Some(&b'0') {
            i += 1;
        }
        while b.get(j) == Some(&b'0') {
            j += 1;
        }
        while digit(a, i) && digit(b, j) {
            if first_diff == 0 {
                first_diff = a[i] as i32 - b[j] as i32;
            }
            i += 1;
            j += 1;
        }
        if digit(a, i) {
            return 1;
        }
        if digit(b, j) {
            return -1;
        }
        if first_diff != 0 {
            return first_diff;
        }
    }
    0
}

/// `_gr_pats`: a glob string split on blanks, `!<glob>` words the tags to leave out.
struct Pats<'a> {
    pos: Vec<&'a str>,
    not: Vec<&'a str>,
}

fn pats(g: &str) -> Pats<'_> {
    let (not, pos): (Vec<&str>, Vec<&str>) = g.split_whitespace().partition(|w| w.starts_with('!'));
    Pats {
        pos,
        not: not.into_iter().map(|w| &w[1..]).collect(),
    }
}

/// `_gr_tags`: `git tag --list <globs> <opts>`, a line whose first word an `!` glob matches left
/// out; empty with no positive glob, None when git fails.
fn tag_lines(repo: &str, p: &Pats, opts: &[&str]) -> Option<Vec<String>> {
    if p.pos.is_empty() {
        return Some(Vec::new());
    }
    let mut args = vec!["-c", "versionsort.suffix=-", "tag", "--list"];
    args.extend(&p.pos);
    args.extend_from_slice(opts);
    let (ok, out) = git(repo, &args);
    ok.then(|| {
        lines(&out)
            .into_iter()
            .filter(|l| {
                let first = l.split(' ').next().unwrap_or_default();
                !p.not.iter().any(|n| glob(n, first))
            })
            .collect()
    })
}

/// `_gr_glob`: the glob a project's tags go by, the given one as it is, else the first of the
/// ladder with a tag (scoped: `<n>-v*`, `<n>-web-v*`, `<n>-*-v*`; a repo of its own: `<n>-v*`,
/// `v*`); empty when none has one.
pub fn tag_glob(repo: &str, name: &str, scoped: bool, given: &str) -> String {
    if !given.is_empty() {
        return given.to_string();
    }
    let ladder = if scoped {
        vec![
            format!("{name}-v*"),
            format!("{name}-web-v*"),
            format!("{name}-*-v*"),
        ]
    } else {
        vec![format!("{name}-v*"), "v*".to_string()]
    };
    ladder
        .into_iter()
        .find(|g| !git(repo, &["tag", "--list", g]).1.trim().is_empty())
        .unwrap_or_default()
}

/// `git_tags`: the project's tags newest version first.
pub fn tags(repo: &str, name: &str, scoped: bool, given: &str) -> Vec<String> {
    if !has_git(repo) {
        return Vec::new();
    }
    let g = tag_glob(repo, name, scoped, given);
    tag_lines(repo, &pats(&g), &["--sort=-v:refname"]).unwrap_or_default()
}

/// `git_tags_since`: every tag of the project's line whose creatordate day is `since` (YYYY-MM-DD)
/// or later, lowest version first: the tags a release note must exist for.
pub fn tags_since(repo: &str, name: &str, scoped: bool, given: &str, since: &str) -> Vec<String> {
    if !has_git(repo) || since.is_empty() {
        return Vec::new();
    }
    let g = tag_glob(repo, name, scoped, given);
    let fmt = [
        "--sort=v:refname",
        "--format=%(refname:short) %(creatordate:short)",
    ];
    let rows = tag_lines(repo, &pats(&g), &fmt).unwrap_or_default();
    rows.iter()
        .filter_map(|l| l.split_once(' ').or(Some((l, ""))))
        .filter(|(_, day)| *day >= since)
        .map(|(t, _)| t.to_string())
        .collect()
}

/// `git_latest_tag` (a repo of its own) and `git_product_tag` (`scoped`): the highest tag of the
/// project's line that is no prerelease, else the highest prerelease; empty when it has shipped
/// nothing. A repo of its own with no tag on the ladder and no glob given takes `git describe`'s.
pub fn latest_tag(repo: &str, name: &str, scoped: bool, given: &str) -> String {
    if !has_git(repo) {
        return String::new();
    }
    let g = tag_glob(repo, name, scoped, given);
    if g.is_empty() {
        if scoped {
            return String::new();
        }
        let (_, out) = git(repo, &["describe", "--tags", "--abbrev=0"]);
        return out.trim_end_matches('\n').to_string();
    }
    let all = tags(repo, name, scoped, &g);
    newest(&all).cloned().unwrap_or_default()
}

/// The newest release of a project's [`tags`]: the first that is no prerelease, else the first.
pub fn newest(all: &[String]) -> Option<&String> {
    all.iter().find(|t| !prerelease(t)).or(all.first())
}

/// The newest of the project's tags merged into `tag`'s parent, a prerelease
/// only when `tag` is one; empty for the first.
pub fn prev_tag(repo: &str, name: &str, scoped: bool, given: &str, tag: &str) -> String {
    if !has_git(repo) || tag.is_empty() {
        return String::new();
    }
    let g = tag_glob(repo, name, scoped, given);
    let parent = format!("{tag}^");
    let all =
        tag_lines(repo, &pats(&g), &["--merged", &parent, "--sort=-v:refname"]).unwrap_or_default();
    let keep_pre = prerelease(tag);
    all.into_iter()
        .find(|t| keep_pre || !prerelease(t))
        .unwrap_or_default()
}

/// `<commit> <creatordate epoch>[ <tagger>]` of one tag; empty when there is none.
pub fn tag_at(repo: &str, tag: &str) -> String {
    if !has_git(repo) || tag.is_empty() {
        return String::new();
    }
    let r = format!("refs/tags/{tag}");
    let out = git(
        repo,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(if)%(*objectname)%(then)%(*objectname)%(else)%(objectname)%(end) %(creatordate:unix)%(if)%(taggername)%(then) %(taggername)%(end)",
            &r,
        ],
    )
    .1;
    out.trim_end_matches('\n').to_string()
}

/// `cut -s -d' ' -f3-` of a [`tag_at`] line: the tagger, empty for a lightweight tag.
pub fn tagger(at: &str) -> &str {
    at.splitn(3, ' ').nth(2).unwrap_or_default()
}

/// Field `n` of a [`tag_at`] line (0 the commit, 1 the epoch), empty when it has none.
pub fn at_field(at: &str, n: usize) -> &str {
    at.split(' ').nth(n).unwrap_or_default()
}

/// The tag that shipped exactly `version` (notes-roll's guard, provenance): with a glob, the first
/// of the glob's tags (git's order) whose version is `version`'s, its `v` aside; with none, the first
/// of `<product>-<version>`, `<product>-web-<version>` and `<version>` that is a tag, else the first
/// `<product>-*-<version>`. Empty when none is.
pub fn tag_for_version(repo: &str, product: &str, version: &str, given: &str) -> String {
    if product.is_empty() || version.is_empty() || !has_git(repo) {
        return String::new();
    }
    if given.is_empty() {
        return ladder_tag(repo, product, version);
    }
    let want = version.strip_prefix('v').unwrap_or(version);
    tag_lines(repo, &pats(given), &[])
        .unwrap_or_default()
        .into_iter()
        .find(|t| tag_version(t) == want)
        .unwrap_or_default()
}

/// [`tag_for_version`] with no glob: the literal names, then the `<product>-*-<version>` listing,
/// which a glob ending in `-<version>` keeps from matching `-<version>-rc1`.
fn ladder_tag(repo: &str, product: &str, version: &str) -> String {
    let literal = [
        format!("{product}-{version}"),
        format!("{product}-web-{version}"),
        version.to_string(),
    ];
    if let Some(t) = literal.into_iter().find(|t| {
        git(
            repo,
            &["rev-parse", "-q", "--verify", &format!("refs/tags/{t}")],
        )
        .0
    }) {
        return t;
    }
    let end = format!("-{version}");
    lines(&git(repo, &["tag", "--list", &format!("{product}-*{end}")]).1)
        .into_iter()
        .find(|t| t.ends_with(&end))
        .unwrap_or_default()
}

/// The squash subjects (`... (#N)`) of `git log <range> -- <pf or .>`, merges and
/// release or deploy branches left out, at most `limit`, newest first.
pub fn subjects(
    repo: &str,
    range: &str,
    pf: &str,
    limit: usize,
    since: Option<&str>,
) -> Vec<String> {
    let since = since.map(|d| format!("--since={d}"));
    let mut args = vec!["log"];
    args.extend(since.as_deref());
    args.extend([
        range,
        "--pretty=%s",
        "--",
        if pf.is_empty() { "." } else { pf },
    ]);
    let pr = Ere::new(r"\(#[0-9]+\)");
    lines(&git(repo, &args).1)
        .into_iter()
        .filter(|s| {
            pr.is_match(s)
                && !(s.starts_with("Merge ") || s.contains("release/") || s.contains("deploy/"))
        })
        .take(limit)
        .collect()
}

/// [`subjects`] over `<prev>..<tag>` (all of `tag`'s history with no prev).
pub fn tag_changes(repo: &str, prev: &str, tag: &str, pf: &str, limit: usize) -> Vec<String> {
    if !has_git(repo) || tag.is_empty() {
        return Vec::new();
    }
    subjects(repo, &range(prev, tag), pf, limit, None)
}

/// What waits to ship: [`subjects`] over `<tag>..origin/<branch>` (the local branch when the
/// remote has none), so a checkout behind its remote still sees what merged there. Empty with no
/// checkout, no tag, or no such branch.
pub fn shipping_next(repo: &str, tag: &str, branch: &str, pf: &str, limit: usize) -> Vec<String> {
    if !has_git(repo) || tag.is_empty() {
        return Vec::new();
    }
    let known = |r: &str| git(repo, &["rev-parse", "--verify", "-q", r]).0;
    let remote = format!("origin/{branch}");
    let to = if known(&remote) {
        remote.as_str()
    } else {
        branch
    };
    if !known(to) {
        return Vec::new();
    }
    subjects(repo, &format!("{tag}..{to}"), pf, limit, None)
}

/// The day (`YYYY-MM-DD`) of `tag`'s creatordate; empty with no checkout or no such tag.
pub fn tag_date(repo: &str, tag: &str) -> String {
    if !has_git(repo) || tag.is_empty() {
        return String::new();
    }
    let rf = format!("refs/tags/{tag}");
    let (_, out) = git(
        repo,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(creatordate:short)",
            &rf,
        ],
    );
    out.trim_end().to_string()
}

/// The highest of `lines` by [`sort_v`] on each line less one leading `v`, as given; blanks skipped,
/// ties broken by the whole line as `sort` breaks them.
pub fn version_max<'a>(lines: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    lines.into_iter().filter(|l| !l.is_empty()).max_by(|a, b| {
        let key = |l: &'a str| l.strip_prefix('v').unwrap_or(l);
        sort_v(key(a), key(b)).then_with(|| crate::ere::collate(a, b))
    })
}

/// The range a tag shipped: `<prev>..<tag>`, all of `tag`'s history with no prev.
pub fn range(prev: &str, tag: &str) -> String {
    if prev.is_empty() {
        tag.to_string()
    } else {
        format!("{prev}..{tag}")
    }
}

/// Per full commit id, the oldest tag of the project's line (by creatordate) that holds it and that
/// tag's epoch; None for an id that is not a full one or a walk git fails.
pub fn first_tags(
    repo: &str,
    name: &str,
    scoped: bool,
    given: &str,
    commits: &[String],
) -> Option<std::collections::HashMap<String, (String, String)>> {
    let full = Ere::new("^[0-9a-f]{40,64}$");
    if !has_git(repo) || !commits.iter().all(|c| full.is_match(c)) {
        return None;
    }
    let mut left: std::collections::HashSet<&str> = commits.iter().map(String::as_str).collect();
    let mut first = std::collections::HashMap::new();
    let g = tag_glob(repo, name, scoped, given);
    let list = tag_lines(
        repo,
        &pats(&g),
        &[
            "--sort=creatordate",
            "--format=%(refname:short) %(refname) %(if)%(*objecttype)%(then)%(*objecttype)%(else)%(objecttype)%(end) %(creatordate:unix)",
        ],
    )?;
    let mut not: Vec<String> = Vec::new();
    for line in list {
        if left.is_empty() {
            break;
        }
        let mut w = line.split_whitespace();
        let (short, rf, kind) = (
            w.next().unwrap_or_default(),
            w.next().unwrap_or_default(),
            w.next().unwrap_or_default(),
        );
        let at = w.next().unwrap_or_default();
        if short.is_empty() || kind == "tree" || kind == "blob" {
            continue;
        }
        let head = format!("{rf}^{{commit}}");
        let mut args = vec!["rev-list", head.as_str(), "--not"];
        args.extend(not.iter().map(String::as_str));
        let (ok, out) = git(repo, &args);
        if !ok {
            return None;
        }
        for c in out.split('\n') {
            if left.remove(c) {
                first.insert(c.to_string(), (short.to_string(), at.to_string()));
            }
        }
        not.push(head);
    }
    Some(first)
}

/// Each `<sha>^{commit}` resolved to its full id in one `cat-file --batch-check`, None for a name
/// the checkout lacks or that is ambiguous. No lazy fetch: in a partial clone each missing commit
/// asked the promisor remote, about 8 s apiece, and a read must not write to the checkout.
pub fn resolve(repo: &str, shas: &[&str]) -> Vec<Option<String>> {
    use std::io::Write;
    let input: String = shas.iter().map(|s| format!("{s}^{{commit}}\n")).collect();
    let child = fleet_base::spawn(
        Command::new("git")
            .env("GIT_NO_LAZY_FETCH", "1")
            .arg("-C")
            .arg(repo)
            .args(["cat-file", "--batch-check=%(objectname)"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    );
    let out = child.ok().and_then(|mut c| {
        let mut stdin = c.stdin.take()?;
        // Written from a thread: a long list fills the pipe both ways before git exits.
        let feed = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
        let out = c.wait_with_output().ok()?;
        let _ = feed.join();
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    });
    let res: Vec<&str> = out.as_deref().unwrap_or_default().split('\n').collect();
    let full = Ere::new("^[0-9a-f]{40,64}$");
    (0..shas.len())
        .map(|i| {
            res.get(i)
                .filter(|r| full.is_match(r))
                .map(|r| r.to_string())
        })
        .collect()
}

/// `git show <ref>:<file>` piped through changelog_section's reading: the body of `ver`'s section
/// (a heading at any level, `[1.2.3]`, `v1.2.3` or bare, then the end or one of `] ),:(` or a tab,
/// up to the next heading of its level or above), its blank lines at either end trimmed. Headings
/// inside a code fence are not headings. Empty when the file or the section is missing.
pub fn changelog_section(repo: &str, rf: &str, file: &str, ver: &str) -> String {
    let (_, text) = git(repo, &["show", &format!("{rf}:{file}")]);
    section(&text, ver)
}

fn section(text: &str, ver: &str) -> String {
    let blank = |l: &str| l.chars().all(|c| c == ' ' || c == '\t');
    let mut body = text.split('\n').collect::<Vec<_>>();
    if text.ends_with('\n') {
        body.pop();
    }
    let (mut fence, mut on, mut seen, mut top) = (false, false, false, 0);
    let mut buf: Vec<&str> = Vec::new();
    let mut last = 0;
    for l in body {
        if l.starts_with("```") || l.starts_with("~~~") {
            fence = !fence;
        }
        let lvl = l.bytes().take_while(|b| *b == b'#').count();
        if !fence && lvl > 0 && matches!(l.as_bytes().get(lvl), Some(b' ' | b'\t')) {
            let h = l[lvl..].trim_start_matches([' ', '\t']);
            let h = h.strip_prefix('[').unwrap_or(h);
            let h = h
                .strip_prefix('v')
                .or_else(|| h.strip_prefix('V'))
                .unwrap_or(h);
            if on && lvl <= top {
                break;
            }
            if !on && !ver.is_empty() && h.starts_with(ver) {
                let c = h[ver.len()..].chars().next();
                if c.is_none_or(|c| "] ),:(\t".contains(c)) {
                    on = true;
                    top = lvl;
                    continue;
                }
            }
        }
        if on {
            if !seen && blank(l) {
                continue;
            }
            seen = true;
            buf.push(l);
            if !blank(l) {
                last = buf.len();
            }
        }
    }
    buf[..last].join("\n")
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// `git -C dir <args>` as a test user with no global config, a tag's creation time `at` when given.
    pub(in crate::release_state) fn sh(
        dir: &std::path::Path,
        at: Option<u64>,
        args: &[&str],
    ) -> String {
        let mut c = Command::new("git");
        c.arg("-C")
            .arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        if let Some(t) = at {
            c.env("GIT_COMMITTER_DATE", format!("@{t} +0000"));
        }
        let out = fleet_base::output(&mut c).unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A tag line for first_tags: app tags out of version order by
    /// creation, a sibling product's tag, a side line, a tree tag. Returns (base, sha, side, late).
    fn tag_line(r: &std::path::Path) -> (String, String, String, String) {
        let commit = |m: &str| {
            sh(r, None, &["commit", "-q", "--allow-empty", "-m", m]);
            sh(r, None, &["rev-parse", "HEAD"])
        };
        let tag = |at: u64, t: &str| {
            sh(r, Some(at), &["tag", "-a", "-m", t, t]);
        };
        sh(r, None, &["init", "-q"]);
        let base = commit("a");
        tag(1000, "app-v1.0.0");
        let sha = commit("b");
        tag(2000, "other-v9.0.0");
        // a side line tagged before the main line's next release holds only its own commit
        sh(r, None, &["checkout", "-qb", "side", &base]);
        let side = commit("s");
        tag(2500, "app-v1.0.1-hotfix");
        sh(r, None, &["checkout", "-q", "-"]);
        commit("c");
        tag(3000, "app-v1.1.0-rc1");
        tag(4000, "app-v1.1.0");
        // a tag naming a tree holds no commit, and must not fail the walk
        let tree = sh(r, None, &["rev-parse", "HEAD^{tree}"]);
        sh(r, None, &["tag", "app-v0.0.0-tree", &tree]);
        let late = commit("d");
        (base, sha, side, late)
    }

    #[test]
    fn a_submodule_is_a_checkout_and_a_worktree_is_not() {
        let d = std::env::temp_dir().join(format!("has-git-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let has = |git_file: &str| {
            std::fs::write(d.join(".git"), git_file).unwrap();
            has_git(d.to_str().unwrap())
        };
        assert!(has("gitdir: ../../.git/modules/src/app\n"));
        // NEGATIVE CONTROL: a worktree, of a repo or of a submodule, and a file that names nothing
        assert!(!has("gitdir: /r/.git/worktrees/app\n"));
        assert!(!has("gitdir: /r/.git/modules/src/app/worktrees/x\n"));
        assert!(!has(""));
        assert!(!has_git(""));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn first_tags_is_each_commits_oldest_tag_of_the_line_by_creation() {
        let s = fleet_base::test_util::Scratch::new("first-tags");
        let r = s.0.as_path();
        let (base, sha, side, late) = tag_line(r);
        let repo = r.to_str().unwrap();
        let ids = |v: &[&String]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let hit = |m: &std::collections::HashMap<String, (String, String)>, c: &String| {
            m.get(c).map(|(t, at)| format!("{t} {at}"))
        };

        let got = first_tags(repo, "app", true, "", &ids(&[&sha, &late, &base, &side])).unwrap();
        assert_eq!(hit(&got, &sha).as_deref(), Some("app-v1.1.0-rc1 3000"));
        assert_eq!(hit(&got, &base).as_deref(), Some("app-v1.0.0 1000"));
        assert_eq!(hit(&got, &side).as_deref(), Some("app-v1.0.1-hotfix 2500"));
        // no tag holds the newest commit yet
        assert_eq!(hit(&got, &late), None);
        // NEGATIVE CONTROL: a sibling product's tag that holds it first is not this line's release
        assert!(got.values().all(|(t, _)| !t.starts_with("other-")));
        // a subtracted tag is not the line's, so the next one holds the commit
        let sub = first_tags(repo, "app", true, "app-v* !app-v1.1.0-rc1", &ids(&[&sha])).unwrap();
        assert_eq!(hit(&sub, &sha).as_deref(), Some("app-v1.1.0 4000"));
        // a project with no tag line yet holds nothing
        assert!(first_tags(repo, "nosuch", true, "", &ids(&[&sha]))
            .unwrap()
            .is_empty());
        // a short sha or no checkout is a failed read, never "not released"
        assert_eq!(
            first_tags(repo, "app", true, "", &[sha[..12].to_string()]),
            None
        );
        let none = s.0.join("none");
        assert_eq!(
            first_tags(none.to_str().unwrap(), "app", true, "", &ids(&[&sha])),
            None
        );
    }

    #[test]
    fn a_version_with_no_glob_takes_the_product_ladder_and_never_a_prerelease() {
        let s = fleet_base::test_util::Scratch::new("tag-ladder");
        let r = s.0.as_path();
        tag_line(r);
        sh(r, None, &["tag", "shop-web-v2.0.0"]);
        sh(r, None, &["tag", "shop-api-v3.0.0"]);
        sh(r, None, &["tag", "shop-api-v3.1.0-rc1"]);
        let repo = r.to_str().unwrap();
        let tfv = |p: &str, v: &str| tag_for_version(repo, p, v, "");
        assert_eq!(tfv("app", "v1.0.0"), "app-v1.0.0");
        assert_eq!(tfv("shop", "v2.0.0"), "shop-web-v2.0.0");
        assert_eq!(tfv("shop", "v3.0.0"), "shop-api-v3.0.0");
        // NEGATIVE CONTROL: a prerelease or another version's tag ships nothing of this one
        assert_eq!(tfv("shop", "v3.1.0"), "");
        assert_eq!(tfv("app", "v1.2.0"), "");
        // a glob given is the only family read: its exact version, never a prerelease
        sh(r, None, &["tag", "folio-v1.6.4"]);
        sh(r, None, &["tag", "folio-v1.7.0-rc1"]);
        assert_eq!(
            tag_for_version(repo, "app", "v1.6.4", "folio-v*"),
            "folio-v1.6.4"
        );
        assert_eq!(tag_for_version(repo, "app", "v1.7.0", "folio-v*"), "");
        assert_eq!(tag_for_version(repo, "app", "v1.0.0", "other-v*"), "");
    }

    #[test]
    fn shipping_next_is_the_pr_subjects_on_the_remote_branch_since_the_tag() {
        let s = crate::test_util::Scratch::new("shipping-next");
        let (r, repo) = (&s.0, s.0.to_str().unwrap());
        let commit = |m: &str, path: &str| {
            let f = r.join(path);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, m).unwrap();
            sh(r, None, &["add", "-A"]);
            sh(r, None, &["commit", "-qm", m]);
        };
        sh(r, None, &["init", "-q", "-b", "develop"]);
        commit("base", "f");
        sh(r, None, &["tag", "v1.0.0"]);
        commit("chore: no pr number here", "f");
        commit("Merge branch release/1.1 (#20)", "f");
        commit("feat: in scope (#41)", "apps/alpha/x");
        commit("feat: out of scope (#42)", "apps/beta/y");
        assert_eq!(
            shipping_next(repo, "v1.0.0", "develop", "", 6),
            ["feat: out of scope (#42)", "feat: in scope (#41)"]
        );
        assert_eq!(
            shipping_next(repo, "v1.0.0", "develop", "apps/alpha", 6),
            ["feat: in scope (#41)"]
        );
        assert_eq!(shipping_next(repo, "v1.0.0", "develop", "", 1).len(), 1);
        assert!(shipping_next(repo, "", "develop", "", 6).is_empty());
        assert!(shipping_next(repo, "v1.0.0", "nobranch", "", 6).is_empty());
        // NEGATIVE CONTROL for a `..HEAD` read: the checkout falls behind origin/develop, which
        // still holds the PR
        let bare = s.0.join("bare.git");
        sh(r, None, &["init", "-q", "--bare", bare.to_str().unwrap()]);
        sh(
            r,
            None,
            &["remote", "add", "origin", bare.to_str().unwrap()],
        );
        commit("feat: pushed (#30)", "f");
        sh(r, None, &["push", "-q", "origin", "develop"]);
        sh(r, None, &["reset", "-q", "--hard", "HEAD~1"]);
        assert_eq!(
            shipping_next(repo, "v1.0.0", "develop", "", 1),
            ["feat: pushed (#30)"]
        );
        assert_eq!(
            sh(r, None, &["log", "-1", "--pretty=%s"]),
            "feat: out of scope (#42)"
        );
    }

    #[test]
    fn tag_date_is_the_day_of_its_creatordate_and_a_missing_tag_has_none() {
        let s = crate::test_util::Scratch::new("tag-date");
        let (r, repo) = (&s.0, s.0.to_str().unwrap());
        sh(r, None, &["init", "-q"]);
        sh(r, None, &["commit", "-q", "--allow-empty", "-m", "a"]);
        sh(r, Some(86_400), &["tag", "-a", "-m", "v1.0.0", "v1.0.0"]);
        assert_eq!(tag_date(repo, "v1.0.0"), "1970-01-02");
        assert_eq!(tag_date(repo, "v9.9.9"), "");
        assert_eq!(tag_date("/nonexistent/repo", "v1.0.0"), "");
    }

    #[test]
    fn version_max_is_the_highest_as_given_with_blanks_skipped() {
        assert_eq!(
            version_max(["v1.9.3", "", "v1.10.0", "v1.2.0"]),
            Some("v1.10.0")
        );
        assert_eq!(version_max(["0.9.0", "v0.10.0"]), Some("v0.10.0"));
        assert_eq!(version_max([""]), None);
        assert_eq!(version_max([]), None);
    }

    #[test]
    fn a_tag_version_drops_its_product_prefix_and_v() {
        for (t, v) in [
            ("v1.2.3", "1.2.3"),
            ("1.2.3", "1.2.3"),
            ("shop-v1.4.0", "1.4.0"),
            ("shop-web-v1.4.0", "1.4.0"),
            ("v0.5.3-dodginballs5", "0.5.3-dodginballs5"),
            ("game-v0.5.4-dodginballs1", "0.5.4-dodginballs1"),
        ] {
            assert_eq!(tag_version(t), v, "{t}");
        }
        // NEGATIVE CONTROL: a name with no -v keeps itself
        assert_eq!(tag_version("latest"), "latest");
    }

    #[test]
    fn version_ge_orders_as_sort_v() {
        assert!(version_ge("v1.10.0", "v1.9.0"));
        assert!(version_ge("web-v1.0.0", "v1.0.0"));
        assert!(
            version_ge("1.0.0-rc1", "1.0.0"),
            "sort -V puts a suffix after the bare"
        );
        assert!(version_ge("v1.0.1", "v1.0.0"));
        // NEGATIVE CONTROL: a lower version is not ge
        assert!(!version_ge("v0.9.9", "v1.0.0"));
        assert!(!version_ge("v1.9.0", "v1.10.0"));
    }

    #[test]
    fn version_next_ok_is_a_patch_a_minor_or_the_next_major() {
        // the table tests/fixtures/version-next-ok.tsv, read here and
        // not embedded, so it is no input of the release binary
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/version-next-ok.tsv"
        );
        let table = std::fs::read_to_string(path).expect(path);
        let rows: Vec<Vec<&str>> = table
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| l.split('\t').collect())
            .collect();
        for want in ["yes", "no"] {
            assert!(rows.iter().any(|r| r[0] == want), "no {want} row");
        }
        for r in rows {
            assert_eq!(version_next_ok(r[1], r[2]), r[0] == "yes", "{r:?}");
        }
        // NEGATIVE CONTROL: a sheet with no version
        assert!(!version_next_ok("v1.2.3", ""));
    }

    #[test]
    fn tags_since_is_the_lines_tags_from_the_day_lowest_version_first() {
        let s = crate::test_util::Scratch::new("tags-since");
        let repo = s.0.to_str().unwrap();
        // 2026-11-10, -11 and -12 at noon UTC
        let day = |d: u64| Some(1_794_268_800 + 43_200 + d * 86_400);
        let at = |d, t: &str| sh(&s.0, day(d), &["tag", "-a", "-m", t, t]);
        sh(&s.0, None, &["init", "-q"]);
        sh(&s.0, None, &["commit", "-q", "--allow-empty", "-m", "a"]);
        at(0, "v1.9.0");
        sh(&s.0, None, &["commit", "-q", "--allow-empty", "-m", "b"]);
        at(2, "v1.10.0");
        at(1, "v1.9.1");
        at(2, "v1.10.0-shapecity1");
        let glob = "v* !v*-shapecity*";
        assert_eq!(
            tags_since(repo, "app", false, glob, "2026-11-11"),
            ["v1.9.1", "v1.10.0"]
        );
        // NEGATIVE CONTROL: an earlier day takes in the older tag too
        assert_eq!(
            tags_since(repo, "app", false, glob, "2026-11-01"),
            ["v1.9.0", "v1.9.1", "v1.10.0"]
        );
        assert!(
            tags_since(repo, "app", false, glob, "").is_empty(),
            "no day, no tags"
        );
    }

    #[test]
    fn latest_tag_is_the_highest_release_of_the_projects_own_line() {
        let s = fleet_base::test_util::Scratch::new("latest-tag");
        let repo = s.0.to_str().unwrap();
        sh(&s.0, None, &["init", "-q"]);
        sh(&s.0, None, &["commit", "-q", "--allow-empty", "-m", "a"]);
        assert_eq!(latest_tag(repo, "app", false, ""), "", "no tag at all");
        // off the ladder: only a repo of its own falls to describe
        sh(&s.0, None, &["tag", "build-7"]);
        assert_eq!(latest_tag(repo, "app", false, ""), "build-7");
        assert_eq!(latest_tag(repo, "app", true, ""), "");
        assert_eq!(latest_tag(repo, "app", false, "v*"), "", "a glob is final");
        // every match a prerelease: the highest one, then its release wins over it
        sh(&s.0, None, &["tag", "v1.10.0-rc1"]);
        assert_eq!(latest_tag(repo, "app", false, ""), "v1.10.0-rc1");
        sh(&s.0, None, &["tag", "v1.9.0"]);
        assert_eq!(latest_tag(repo, "app", false, ""), "v1.9.0");
        sh(&s.0, None, &["tag", "v1.10.0"]);
        assert_eq!(latest_tag(repo, "app", false, ""), "v1.10.0");
        // NEGATIVE CONTROL: a product in the repo never takes the bare line's tag
        assert_eq!(latest_tag(repo, "app", true, ""), "");
        sh(&s.0, None, &["tag", "app-web-v0.2.0"]);
        assert_eq!(latest_tag(repo, "app", true, ""), "app-web-v0.2.0");
    }

    #[test]
    fn prerelease_reads_the_shell_ere() {
        assert!(prerelease("v1.0.0-rc1"));
        assert!(prerelease("v0.5.3-dodginballs5"));
        assert!(prerelease("game-v1.2.3-beta"));
        // NEGATIVE CONTROL
        assert!(!prerelease("v1.0.0"));
        assert!(!prerelease("shop-web-v1.0.0"));
    }

    #[test]
    fn a_section_runs_to_the_next_heading_of_its_level_outside_fences() {
        let md = "# Changelog\n\n## [1.2.0] - 2026\n\n### Added\n- a\n```\n## 1.1.0 in a fence\n```\n- b\n\n\n## 1.1.0\n- old\n";
        assert_eq!(
            section(md, "1.2.0"),
            "### Added\n- a\n```\n## 1.1.0 in a fence\n```\n- b"
        );
        assert_eq!(section(md, "1.1.0"), "- old");
        // NEGATIVE CONTROL: a prefix of another version is not its heading
        assert_eq!(section(md, "1.2"), "");
        assert_eq!(section("## 1.2.0x\n- no\n", "1.2.0"), "");
    }

    /// A commit of `file` (a fresh line in it) with subject `m`, in the repo `sh` set up.
    pub(in crate::release_state) fn commit(r: &std::path::Path, m: &str, file: &str) {
        let f = r.join(file);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let had = std::fs::read_to_string(&f).unwrap_or_default();
        std::fs::write(&f, format!("{had}{m}\n")).unwrap();
        sh(r, None, &["add", file]);
        sh(r, None, &["commit", "-q", "-m", m]);
    }

    #[test]
    fn prev_tag_skips_a_releases_own_candidates_and_honours_a_subtraction() {
        let s = fleet_base::test_util::Scratch::new("prev-tag");
        let r = s.0.as_path();
        let repo = r.to_str().unwrap();
        sh(r, None, &["init", "-q", "-b", "main"]);
        for (m, t) in [("a", "v1.9.0"), ("b", "v1.10.0-rc1"), ("c", "v1.10.0")] {
            commit(r, m, "f.txt");
            sh(r, None, &["tag", t]);
        }
        assert_eq!(prev_tag(repo, "proj", false, "", "v1.10.0"), "v1.9.0");
        // a candidate follows what came before it, never another candidate of its own release
        assert_eq!(prev_tag(repo, "proj", false, "", "v1.10.0-rc1"), "v1.9.0");
        assert_eq!(prev_tag(repo, "proj", false, "", "v1.9.0"), "");
        // a ! entry subtracts its matches, so nothing is left before v1.10.0
        assert_eq!(prev_tag(repo, "proj", false, "v* !v1.9*", "v1.10.0"), "");
    }

    #[test]
    fn tag_at_is_the_tagged_commit_creatordate_and_tagger() {
        let s = fleet_base::test_util::Scratch::new("tag-at");
        let r = s.0.as_path();
        let repo = r.to_str().unwrap();
        sh(r, None, &["init", "-q"]);
        commit(r, "a", "f.txt");
        sh(r, Some(86400), &["tag", "-a", "-m", "v1.0.0", "v1.0.0"]);
        let head = sh(r, None, &["rev-parse", "HEAD"]);
        assert_eq!(tag_at(repo, "v1.0.0"), format!("{head} 86400 t"));
        // a lightweight tag has no tagger: the line ends at the commit date
        sh(r, None, &["tag", "v1.0.1"]);
        let ct = sh(r, None, &["log", "-1", "--format=%ct"]);
        assert_eq!(tag_at(repo, "v1.0.1"), format!("{head} {ct}"));
        // NEGATIVE CONTROL: a missing tag is empty
        assert_eq!(tag_at(repo, "v9.9.9"), "");
    }

    #[test]
    fn tag_changes_lists_pr_subjects_between_two_tags_under_a_path_filter() {
        let s = fleet_base::test_util::Scratch::new("tag-changes");
        let r = s.0.as_path();
        let repo = r.to_str().unwrap();
        sh(r, None, &["init", "-q"]);
        commit(r, "base", "f.txt");
        sh(r, None, &["tag", "v1.0.0"]);
        commit(r, "web change (#1)", "apps/web/f.txt");
        commit(r, "api change (#2)", "apps/api/f.txt");
        commit(r, "Merge pull request #3", "apps/web/g.txt");
        sh(r, None, &["tag", "v1.1.0"]);
        let both = ["api change (#2)", "web change (#1)"];
        assert_eq!(tag_changes(repo, "v1.0.0", "v1.1.0", "", 100), both);
        assert_eq!(
            tag_changes(repo, "v1.0.0", "v1.1.0", "apps/web", 100),
            ["web change (#1)"]
        );
        // NEGATIVE CONTROL: no previous tag means the whole history, not nothing
        assert_eq!(tag_changes(repo, "", "v1.1.0", "", 100), both);
    }
}
