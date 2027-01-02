#!/usr/bin/env python3
"""PreToolUse(Bash) guard: in a checkout whose canonical forge is Forgejo, deny the GitHub writes.

A repo says Forgejo is canonical by committing `.forgejo/workflows/mirror-to-github.yaml` (or
.yml): Forgejo pushes to GitHub, so the GitHub copy is a passive mirror (home-config docs/gitops.md
"Canonical Remote"). A remote alone does not decide it: personal-sites has a Forgejo remote and
runs its CI on GitHub.

2026-11-06: home-config GitHub PR 62 was pushed to `origin` (the mirror), opened with `gh pr create`
and merged with `gh pr merge` 22 seconds later, from a dotfiles session that had `cd`'d into a
home-config worktree, so the home-config lessons never loaded. The mirror's reject-pull-requests
workflow closes a PR only after it opens, too late to stop that merge.

`agent-core forge failover on <repo>` writes a state file under ~/.local/state/forge/ (FORGE_STATE_DIR) that turns
the guard off for that repo while Forgejo is down: GitHub is where it lands until `agent-core forge failover off`.

Denied in such a checkout: `gh pr create`, `gh pr merge`, and `git push` to a github.com remote
(an ssh Host alias is resolved with `ssh -G`). The checkout is the one each segment runs in: the
payload cwd, moved by `cd`/`pushd` earlier in the command (a subshell's cd stays in it), then
`git -C <dir>`; for `gh -R <owner>/<repo>`, GH_REPO or a PR URL, the clone project-map.json `paths`
lists under the project whose `trackers` entry names that slug, else under that repo name. `bash -c`
and `eval` payloads and backticks are checked as code. Not covered: `gh api` writes other than a
merge (below), `--git-dir`, and an unresolvable cd target ($(...)), which allow. Fail-open: any error
allows the command.

A checkout counts when its working tree commits the marker, or a fetched default branch of one of its
non-GitHub remotes does (origin-repo.sh forge_marked is the same rule). 2026-11-30: gungan-speak
GitHub PR 16 came from a branch cut off the GitHub copy, which the mirror had not reached since the
flip, so its tree had no marker; and `gh pr create -R Kblack0610/gungan-speak` found no clone, since
the map lists it as `gungan` (hc-1694).

Anywhere else, `gh pr merge` is denied too, naming `agent-land`: a GitHub PR lands through
agent-land, the one writer of a queue item's pr:, so the work ledger can credit it. 2026-11-09: of
the 62 merged PRs since 11-07 that no item named (fleet-bench untracked_merged_prs), 41 were merged by a
bare `gh pr merge` in a session that had an item (ar-1153).

A merge through a forge's PR API (`curl -X POST .../pulls/N/merge`, `gh api -X PUT .../pulls/N/merge`)
is denied too, naming `agent-land`, which lands a Forgejo PR through that API and records it: 12 of
those 62 were home-config and bnb-game-servers PRs merged by a raw Forgejo call (ar-1213).
"""
import functools
import itertools
import json
import os
import re
import shlex
import subprocess

import hooklib

MARKERS = (".forgejo/workflows/mirror-to-github.yaml", ".forgejo/workflows/mirror-to-github.yml")
SEPARATORS = set(";&|()")
NL = "\x1e"  # newline sentinel: a separator that also ends a comment
PREFIXES = {"env", "command", "builtin", "exec", "time", "nohup", "sudo", "if", "while", "until", "then", "do", "else", "elif", "{", "!"}
SHELLS = {"bash", "sh", "zsh", "dash"}
GIT_OPT_ARG = {"-c", "--git-dir", "--work-tree", "--namespace", "--exec-path", "--config-env"}
PUSH_OPT_ARG = {"-o", "--push-option", "--receive-pack", "--exec"}
# git push's long options (`git push -h`, git 2.56). git takes any unambiguous prefix, so push_argv
# reads `--tag` as --tags and `--rep=x` as --repo=x.
PUSH_LONG = ("all", "branches", "mirror", "delete", "tags", "follow-tags", "dry-run", "porcelain", "force",
             "force-with-lease", "force-if-includes", "atomic", "prune", "progress", "quiet", "verbose",
             "receive-pack", "exec", "push-option", "repo", "set-upstream", "signed", "thin",
             "recurse-submodules", "verify", "ipv4", "ipv6")
# gh pr merge flags that take a value, so a digit after one is not the PR number
MERGE_VALUE_FLAGS = {"-R", "--repo", "--match-head-commit", "-t", "--subject", "-b", "--body", "-F", "--body-file", "-A", "--author-email"}

MSG = (
    "forge-guard: {top} is a Forgejo-canonical checkout (it commits {marker}), so GitHub is a "
    "passive mirror: {what} lands on the mirror, where Flux never sees it and the next mirror push "
    "erases it. Push to the Forgejo remote ({forgejo}), open the PR through the forgejo-ops "
    "skill's PR API, and land it with `agent-land <N>`, which merges and records it through the "
    "Forgejo API there. Read that repo's CLAUDE.md \"Canonical Remote\" first."
)

LAND_MSG = (
    "forge-guard: `gh pr merge` records the PR on no queue item, so the work ledger never credits it "
    "(fleet-bench untracked_merged_prs). From the PR's own checkout, run `agent-land {pr}{repo} --item <slug>` with this session's "
    "queue item: it adds the \"Item: <slug>\" line, waits for the checks, merges, and records the PR "
    "on the item (--partial on every PR of a task but its last). A PR already merged: "
    "the same command records it. No item yet: `agent-queue add --running` first."
)

API_MSG = (
    "forge-guard: {what} merges through the forge's PR API and records the PR on no queue item, so "
    "the work ledger never credits it (fleet-bench untracked_merged_prs; ar-1213). From the PR's own "
    "checkout, run `agent-land {pr} --item <slug>` with this session's queue item: on a Forgejo repo "
    "it merges through that API, pinned to the head, and records the PR on the item. A PR already "
    "merged: the same command records it."
)
API_MERGE = re.compile(r"/pulls/([^/\s]+)/merge/?(?=\?|$)")
# The flags that give a request a body, which makes it a POST unless -X says otherwise.
CURL_BODY = ("-d", "--data", "--data-raw", "--data-binary", "--data-urlencode", "--data-ascii", "--json", "-F", "--form", "-T", "--upload-file")
GH_BODY = ("-f", "--raw-field", "-F", "--field", "--input")
# Short flags of curl and gh api that take a value: in a cluster, the rest of the token is that value.
SHORT_VALUE = set("AbcCDeEHKmoPqQrtuUwxyYz")

# gh's short options that take no value, by command (`gh <command> --help`, gh 2.105). Any other letter
# takes one, so gh_args reads the rest of its token, or the next token, as that value.
GH_SWITCHES = {"api": "i", "issue create": "ew", "pr create": "defw", "pr merge": "dmrs", "release create": "dp",
               "secret set": "u", "secret delete": "u", "secret remove": "u"}
GH_DEPTH = {"api": 1, "repo deploy-key": 3}  # how many words name a gh command, where it is not 2


@functools.lru_cache(maxsize=None)
def _strip_heredocs():
    return hooklib.load("block-poll").strip_heredocs


def git(top, *args):
    r = subprocess.run(["git", "-C", top, *args], capture_output=True, text=True, timeout=3)
    return r.stdout.strip() if r.returncode == 0 else ""


def segments(cmd, redirects=False):
    """The command in order: each simple command as a word list (redirections dropped), and each
    separator as its token, so the caller can scope a subshell's cd. Backticks split like `;`.
    With redirects, each output redirection is also a `[">", target]` word list of its own."""
    text = cmd.replace("\\\n", " ").replace("\n", " %s " % NL).replace("`", " ; ")
    lex = shlex.shlex(text, posix=True, punctuation_chars=True)
    lex.whitespace_split = True
    lex.commenters = ""  # shlex ends a word at a mid-word `#` (fix#3); bash does not
    seg, comment, skip = [], False, False
    for tok in lex:
        if tok == NL or (tok and set(tok) <= SEPARATORS):
            comment = skip = False
            if seg:
                yield seg
            seg = []
            yield tok
        elif comment:
            continue
        elif skip:
            if redirects and ">" in skip:
                yield [">", tok]
            skip = False
        elif tok.startswith("#"):
            comment = True
        elif tok and set(tok) <= set("<>&|") and ("<" in tok or ">" in tok):
            if seg and seg[-1].isdigit():
                seg.pop()  # the 2 of 2>&1
            skip = tok  # the next token is the redirection target
        else:
            seg.append(tok)
    if seg:
        yield seg


def unwrap(argv):
    """Drop leading VAR=value assignments, keywords and wrappers (env -i, sudo, then, ...)."""
    env, wrapped = {}, False
    while argv:
        a = argv[0]
        if "=" in a and not a.startswith("=") and a.split("=", 1)[0].isidentifier():
            k, v = a.split("=", 1)
            env[k] = v
        elif a in PREFIXES:
            wrapped = True
        elif wrapped and a.startswith("-"):
            pass
        else:
            break
        argv = argv[1:]
    return argv, env


def resolve(base, path):
    """base/path, or None when either is unknown (an unset variable, a $(...))."""
    path = os.path.expandvars(os.path.expanduser(path))
    if "$" in path or (base is None and not os.path.isabs(path)):
        return None
    return os.path.normpath(os.path.join(base or "/", path))


def failover_on(top):
    """True while `agent-core forge failover on` has the repo landing on GitHub: its state file exists. The key is
    the repo's GitHub name, origin-repo.sh's forge_repo_name."""
    state = os.environ.get("FORGE_STATE_DIR") or os.path.expanduser("~/.local/state/forge")
    if not (os.path.isdir(state) and os.listdir(state)):
        return False
    name = ""
    for rn in git(top, "remote").split():
        url = git(top, "remote", "get-url", "--push", rn)
        if is_github(url):
            name = re.sub(r"\.git$", "", url.rstrip("/")).replace(":", "/").split("/")[-1]
            break
    if not name:
        common = git(top, "rev-parse", "--path-format=absolute", "--git-common-dir")
        name = os.path.basename(os.path.dirname(common))
    return os.path.isfile(os.path.join(state, name))


def remote_marker(top):
    """"<ref>:<marker>" when a fetched default branch of a non-GitHub remote commits the marker. The
    working tree can lack it: a branch cut from a GitHub copy the mirror has not reached."""
    for rn in git(top, "remote").split():
        heads = ["refs/remotes/%s/%s" % (rn, b) for b in ("HEAD", "main", "master")]
        refs = git(top, "for-each-ref", "--format=%(refname)", *heads).split()
        try:
            if not refs or is_github(git(top, "remote", "get-url", "--push", rn)):
                continue
        except (OSError, subprocess.SubprocessError):
            continue  # an ssh alias ssh -G cannot answer: the other remotes still decide
        for ref in refs:
            found = git(top, "ls-tree", "--name-only", ref, "--", *MARKERS).split()
            if found:
                return "%s:%s" % (ref.removeprefix("refs/remotes/"), found[0])
    return None


def canonical(d):
    """(toplevel, marker) when directory d is inside a Forgejo-canonical checkout, else None. A repo in
    failover is not canonical: it lands on GitHub."""
    if not d or not os.path.isdir(d):
        return None
    top = git(d, "rev-parse", "--show-toplevel")
    if not top:
        return None
    marker = next((m for m in MARKERS if os.path.isfile(os.path.join(top, m))), None) or remote_marker(top)
    if not marker or failover_on(top):
        return None
    return top, marker


def host(url):
    m = re.match(r"^[a-z+]+://(?:[^@/]*@)?([^/:]+)", url) or re.match(r"^(?:[^@/]*@)?([^/:]+):", url)
    if not m:
        return ""
    h = m.group(1).lower()
    if "." not in h:  # an ssh Host alias: ask ssh what it names
        r = subprocess.run(["ssh", "-G", h], capture_output=True, text=True, timeout=2)
        h = next((l.split()[1] for l in r.stdout.splitlines() if l.startswith("hostname ")), h)
    return h


def is_github(url):
    h = host(url)
    return h == "github.com" or h.endswith(".github.com")


def forgejo_remote(top):
    names = git(top, "remote").split()
    good = [n for n in names if not is_github(git(top, "remote", "get-url", "--push", n))]
    return "`git push %s <branch>`" % good[0] if good else "the Forgejo remote"


def clone_for(slug):
    """The local clone project-map.json lists under the repo name in <owner>/<repo>, or under the
    project whose `trackers` entry names <owner>/<repo> as its github or forgejo slug (gungan-speak is
    the project `gungan`)."""
    owner_repo = "/".join(slug.rstrip("/").removesuffix(".git").split("/")[-2:]).lower()
    name = owner_repo.split("/")[-1]
    path = os.environ.get("PROJECT_MAP_FILE") or os.path.expanduser("~/.config/shared-hooks/project-map.json")
    try:
        with open(path) as f:
            data = json.load(f)
        paths = data.get("paths") or {}
        trackers = data.get("trackers") or {}
        keys = {k for k, t in trackers.items() if isinstance(t, dict) and owner_repo in (str(t.get("github")).lower(), str(t.get("forgejo")).lower())}
    except (OSError, ValueError, AttributeError):
        return None
    by_slug = [p for p, n in paths.items() if n in keys]
    by_name = [p for p, n in paths.items() if n.lower() == name or os.path.basename(p.rstrip("/")).lower() == name]
    return os.path.expanduser((by_slug or by_name)[0]) if by_slug or by_name else None


def push_long(word):
    """A `--name[=value]` push option with its name spelled out as git resolves it: an exact name, or
    the one option the name is a prefix of, after any `no-`. Left as given when git would refuse it."""
    name, eq, value = word[2:].partition("=")
    neg = "no-" if name.startswith("no-") and name != "no-" else ""
    base = name[len(neg):]
    hits = [o for o in PUSH_LONG if o.startswith(base)] if base else []
    full = base if base in PUSH_LONG else hits[0] if len(hits) == 1 else None
    return "--" + neg + full + eq + value if full else word


def push_argv(args):
    """(remote, refspecs, flags) of `git push <args>` as git reads them: the first positional is the
    remote and the rest are refspecs; `--repo` names the remote only when no positional does
    (git-push(1): "the command-line argument takes precedence", probed on git 2.56, ar-8660). remote
    is None when neither names one. flags are the options that take no value, long ones spelled
    out (push_long) and short clusters split (`-nf` is -n, -f), with `-o`'s value dropped, attached
    or not. The one push parser: forge-guard, skip-guard and release-guard all read a push through it."""
    pos, flags, repo, i = [], [], None, 0
    while i < len(args):
        a = args[i]
        if a == "--":
            pos.extend(args[i + 1 :])
            break
        if a.startswith("--"):
            a = push_long(a)
            name, eq, value = a.partition("=")
            if name == "--repo":
                repo = value if eq else args[i + 1] if i + 1 < len(args) else None
                i += not eq
            elif name in PUSH_OPT_ARG:
                i += not eq
            else:
                flags.append(a)
        elif a.startswith("-") and len(a) > 1:
            for k, c in enumerate(a[1:], 2):
                if c == "o":
                    i += k == len(a)  # a bare -o takes the next word; -ofoo carries its own
                    break
                flags.append("-" + c)
        else:
            pos.append(a)
        i += 1
    return (pos[0] if pos else repo), pos[1:], flags


def push_target(top, args):
    """The remote (name or URL) a `git push <args>` writes to."""
    remote = push_argv(args)[0]
    if remote:
        return remote
    branch = git(top, "symbolic-ref", "--short", "-q", "HEAD")
    keys = ["branch.%s.pushRemote" % branch, "remote.pushDefault", "branch.%s.remote" % branch] if branch else ["remote.pushDefault"]
    for key in keys:
        v = git(top, "config", "--get", key)
        if v:
            return v
    return "origin"


def git_verb(cwd, argv):
    """(directory, index of the subcommand) of a git argv, past -C and git's own options."""
    d, i = cwd, 1
    while i < len(argv):
        a = argv[i]
        if a == "-C" and i + 1 < len(argv):
            d = resolve(d, argv[i + 1])
            i += 2
        elif a in GIT_OPT_ARG:
            i += 2
        elif a.startswith("-"):
            i += 1
        else:
            break
    return d, i


def check_git(cwd, argv):
    d, i = git_verb(cwd, argv)
    if i >= len(argv) or argv[i] != "push":
        return None
    hit = canonical(d)
    if not hit:
        return None
    top, marker = hit
    target = push_target(top, argv[i + 1 :])
    url = git(top, "remote", "get-url", "--push", target) or target
    if not is_github(url):
        return None
    return MSG.format(top=top, marker=marker, what="`git push %s` (%s)" % (target, url), forgejo=forgejo_remote(top))


def gh_command(argv):
    """(words, args) of a gh argv: the command it names and every other word, found as gh finds it. Until
    the command is named, a `-x` or `--name` takes the next word (`gh -e prod secret set X` is a secret
    set) and an attached value (`-eprod`) takes none."""
    words, args, rest = [], [], iter(argv[1:])
    for a in rest:
        if a.startswith("-"):
            args.append(a)
            if "=" not in a and (len(a) == 2 or a.startswith("--")):
                args += itertools.islice(rest, 1)
            continue
        words.append(a)
        if len(words) >= GH_DEPTH.get(" ".join(words), 2):
            break
    return words, [*args, *rest]


def gh_words(argv):
    """gh's command words, without its flags: `gh -R o/r pr merge 1` is a merge too."""
    return gh_command(argv)[0]


def gh_args(argv):
    """A gh argv with its command words first and each short option apart from its value, as gh's flag
    parser reads it: `-eprod`, `-e=prod` and `-e prod` are all `-e`, `prod`, and a cluster splits (`-dRo/r`
    is `-d`, `-R`, `o/r`). A value is never split. forge-guard, skip-guard and release-guard match a gh
    command's options on this (ar-4040, ar-13593); request_method reads a `gh api` method, as it does curl's."""
    words, args = gh_command(argv)
    switches = GH_SWITCHES.get(" ".join(words), "")
    out, rest = [argv[0], *words], iter(args)
    for a in rest:
        if a == "--":
            return out + [a, *rest]
        if len(a) < 2 or a[0] != "-" or a[1] == "-":
            out.append(a)
            continue
        for k, c in enumerate(a[1:], 2):
            tail = a[k:]
            if c in switches and not tail.startswith("="):
                out.append("-" + c)
                continue
            if c in switches:
                out.append("-" + c + tail)  # -d=false
            else:
                value = tail.removeprefix("=") if len(tail) > 1 else tail
                out += ["-" + c, *([value] if value else itertools.islice(rest, 1))]
            break
    return out


def gh_operands(args, valued):
    """The words of a gh_args argv that are neither an option nor the value of one in valued, the
    command's own words first."""
    out, rest = [], iter(args[1:])
    for a in rest:
        if a in valued:
            next(rest, None)
        elif not a.startswith("-"):
            out.append(a)
    return out


def check_gh(cwd, argv, env):
    words = gh_words(argv)
    if words[:1] != ["pr"] or words[1:2] not in (["create"], ["merge"]):
        return None
    slug = env.get("GH_REPO") or os.environ.get("GH_REPO")
    argv = gh_args(argv)
    pr = next((a for a in gh_operands(argv, MERGE_VALUE_FLAGS) if a.isdigit()), "<N>")
    for j, a in enumerate(argv):
        url = re.search(r"github\.com/([^/\s]+/[^/\s]+)/pull/([0-9]+)", a)
        if url:
            slug, pr = url.group(1), url.group(2)
        elif a in ("-R", "--repo") and j + 1 < len(argv):
            slug = argv[j + 1]
        elif a.startswith("--repo="):
            slug = a.split("=", 1)[1]
    hit = canonical(clone_for(slug) if slug else cwd)
    if hit:
        top, marker = hit
        return MSG.format(top=top, marker=marker, what="`gh pr %s`" % words[1], forgejo=forgejo_remote(top))
    if words[1] == "merge":
        return LAND_MSG.format(pr=pr, repo=" --repo %s" % slug if slug else "")
    return None


def request_method(head, argv):
    """The HTTP method a curl or `gh api` argv sends, None for a plain GET: an explicit method, or
    a body flag, which makes both send a POST. A short-flag cluster counts too: -X takes the rest of
    its token or the next one (`-sXPOST`, `-XPUT`), and a body flag with its value attached
    (`-d{...}`) is a body. release-guard.py reads it too."""
    body = CURL_BODY if head == "curl" else GH_BODY
    method, i = None, 1
    while i < len(argv):
        a, nxt = argv[i], argv[i + 1] if i + 1 < len(argv) else ""
        if a in ("--request", "--method"):
            method, i = nxt.upper(), i + 1
        elif a.startswith(("--request=", "--method=")):
            method = a.split("=", 1)[1].upper()
        elif a in body or a.startswith(tuple(f + "=" for f in body if f.startswith("--"))):
            method = method or "POST"
        elif a.startswith("-") and not a.startswith("--"):
            for j, c in enumerate(a[1:], 2):
                if c == "X":
                    method = (a[j:] or nxt).upper()
                    i += 0 if a[j:] else 1
                    break
                if "-" + c in body:
                    method = method or "POST"
                    break
                if c in SHORT_VALUE:
                    break
        i += 1
    return method


def api_merge(head, argv):
    """API_MSG when argv writes to a PR's merge endpoint, any method but GET or HEAD. A GET there
    only asks whether the PR merged."""
    m = next(filter(None, map(API_MERGE.search, argv[1:])), None)
    if not m or request_method(head, argv) in (None, "GET", "HEAD"):
        return None
    pr = m.group(1) if m.group(1).isdigit() else "<N>"
    return API_MSG.format(what="`%s ... %s`" % (head, m.group(0)), pr=pr)


def check(head, argv, env, cwd):
    if head == "git":
        return check_git(cwd, argv)
    if head == "gh":
        return api_merge("gh api", argv) if gh_words(argv)[:1] == ["api"] else check_gh(cwd, argv, env)
    if head == "curl":
        return api_merge(head, argv)
    return None


def reason(cmd, cwd, check=check, redirects=False):
    """The first refusal check(head, argv, env, cwd) gives a simple command of cmd, walked in
    order with its directory tracked. checkout-guard.py walks with its own check."""
    subshells, dirs = [], []
    for seg in segments(_strip_heredocs()(cmd), redirects):
        if isinstance(seg, str):
            for ch in seg:
                if ch == "(":
                    subshells.append(cwd)
                elif ch == ")" and subshells:
                    cwd = subshells.pop()
            continue
        argv, env = unwrap(seg)
        if not argv:
            continue
        head = os.path.basename(argv[0])
        r = None
        if head in ("cd", "pushd"):
            args = [a for a in argv[1:] if a == "-" or not a.startswith("-")]
            target = args[0] if args else "~"
            if target != "-":
                if head == "pushd":
                    dirs.append(cwd)
                cwd = resolve(cwd, target)
        elif head == "popd" and dirs:
            cwd = dirs.pop()
        elif head in SHELLS:
            c = next((j for j, a in enumerate(argv[1:], 1) if re.fullmatch(r"-[a-z]*c[a-z]*", a)), None)
            if c is not None and c + 1 < len(argv):
                r = reason(argv[c + 1], cwd, check, redirects)
            else:
                r = check(head, argv, env, cwd)  # `bash <script>`: release-guard reads the script
        elif head == "eval":
            r = reason(" ".join(argv[1:]), cwd, check, redirects)
        else:
            r = check(head, argv, env, cwd)
        if r:
            return r
    return None


def decide(data):
    # gate: hook-forge-guard
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    cmd = hooklib.bash_command(data, ("push", "gh", "/merge"))
    return None if cmd is None else reason(cmd, hooklib.cwd_of(data))


if __name__ == "__main__":
    hooklib.run(decide)
