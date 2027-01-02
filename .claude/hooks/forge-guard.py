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
lists under the project whose `trackers` entry names that slug, else under that repo name. Backticks and
the code a command hands to another shell are checked as code (nested): `bash -c`, `eval`, a heredoc or
here-string a shell reads, and what `ssh` or `fleet-host-run` sends to a host. The command a wrapper runs
(WRAPPERS: sudo, env, timeout, xargs, ...) is found past that wrapper's options and their values. Not covered: `gh api`
writes other than a merge (below), `--git-dir`, a wrapper not in WRAPPERS, `find -exec`, text piped into a shell
by anything but a heredoc, and an unresolvable cd target ($(...)), which allow. Fail-open: any error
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
import json
import os
import re
import shlex
import subprocess
import typing

import hooklib

MARKERS = (".forgejo/workflows/mirror-to-github.yaml", ".forgejo/workflows/mirror-to-github.yml")
SEPARATORS = set(";&|()")
NL = "\x1e"  # newline sentinel: a separator that also ends a comment
KEYWORDS = {"if", "while", "until", "then", "do", "else", "elif", "{", "!"}
OPERATOR = re.compile(r"[<>&|]+|[();]+")
MIXED = re.compile(r"(?=.*[();])(?=.*[<>])[();<>&|]+")
SHELLS = {"bash", "sh", "zsh", "dash"}
DOCS = {}  # {the word a heredoc's body stands as: the body}
# ssh options that take a value as the next word
SSH_OPT_ARG = set("bcDEeFIiJLlmOopQRSWw")


class Wrapper(typing.NamedTuple):
    """How a command that runs another reads its own words, so the one it runs is found."""
    short: str = ""  # its short options that take a value, as getopt writes them: `k:`, or `e::` when only attached
    long: str = ""  # its long options that take the next word as their value
    takes: str = ""  # a regex for the one word it takes before the command (timeout's duration)
    chdir: tuple = ()  # the options that name the directory the command runs in
    code: tuple = ()  # the options whose value is shell code
    joins: bool = False  # it joins its words into shell code, as watch does


WRAPPERS = {
    "builtin": Wrapper(), "command": Wrapper(), "nohup": Wrapper(), "setsid": Wrapper(),
    "chrt": Wrapper("T:P:D:", "sched-runtime sched-period sched-deadline", r"[\d$].*"),
    "doas": Wrapper("C:u:"),
    "env": Wrapper("u:C:S:a:", "unset chdir split-string argv0", chdir=("C", "chdir"), code=("S", "split-string")),
    "exec": Wrapper("a:"),
    "flock": Wrapper("w:E:c:", "timeout wait conflict-exit-code start length command", ".*", code=("c", "command")),
    "ionice": Wrapper("c:n:p:P:u:", "class classdata pid pgid uid"),
    "nice": Wrapper("n:", "adjustment"),
    "pkexec": Wrapper("", "user"),
    "stdbuf": Wrapper("i:o:e:", "input output error"),
    "sudo": Wrapper("C:D:g:h:p:R:r:T:t:U:u:", "close-from chdir group host prompt chroot role command-timeout type other-user user",
                    chdir=("D", "chdir")),
    "systemd-inhibit": Wrapper("", "what who why mode json"),
    "systemd-run": Wrapper("H:M:C:u:p:E:", "host machine capsule unit property description slice expand-environment service-type uid gid "
                           "nice working-directory root-directory setenv output json job-mode background path-property "
                           "socket-property on-active on-boot on-startup on-unit-active on-unit-inactive on-calendar "
                           "timer-property", chdir=("working-directory",)),
    "taskset": Wrapper(takes=".*"),
    "time": Wrapper("f:o:", "format output"),
    "timeout": Wrapper("k:s:", "kill-after signal", ".*"),
    "watch": Wrapper("d::n:q:s:", "interval equexit shotsdir", joins=True),
    "xargs": Wrapper("a:d:E:e::I:i::L:l::n:P:s:", "arg-file delimiter max-args max-procs max-chars process-slot-var"),
    "xvfb-run": Wrapper("e:f:n:p:s:w:", "error-file auth-file server-num xauth-protocol server-args wait"),
}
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


@functools.lru_cache(maxsize=None)
def _poll():
    return hooklib.load("block-poll")


def heredocs(cmd):
    """cmd with its comments cut and each heredoc as a here-string of one word of DOCS, so its body is
    never lexed: segments gives it back as the command's stdin. Text already read this way is unchanged."""
    out = []
    for line, end, m, body in _poll().heredoc_lines(cmd):
        line = line[:end]
        if m:
            word = "\x1d%d" % len(DOCS)
            DOCS[word] = "\n".join(body)
            line = "%s<<< %s %s" % (line[: m.start()], word, line[m.end():])
        out.append(line)
    return "\n".join(out)


class Command(list):
    """A simple command's words. stdin is the text a heredoc or here-string feeds it: its own, down a
    pipe, or through the shell it runs in; None when the hook sees none."""

    def __init__(self, words, stdin=None):
        super().__init__(words)
        self.stdin = stdin


def git(top, *args):
    r = subprocess.run(["git", "-C", top, *args], capture_output=True, text=True, timeout=3)
    return r.stdout.strip() if r.returncode == 0 else ""


def segments(cmd, redirects=False, stdin=None):
    """The command in order: each simple command as a Command (redirections dropped), and each
    separator as its token, so the caller can scope a subshell's cd. Backticks split like `;`.
    With redirects, each output redirection is also a `[">", target]` word list of its own.
    stdin is what the shell that runs cmd reads, so what its commands read with no redirection."""
    text = heredocs(cmd).replace("\\\n", " ").replace("\n", " %s " % NL).replace("`", " ; ")
    lex = shlex.shlex(text, posix=True, punctuation_chars=True)
    lex.whitespace_split = True
    lex.commenters = ""  # shlex ends a word at a mid-word `#` (fix#3); bash does not
    seg, skip, own, feed = [], "", None, stdin
    # shlex reads `)>` and `<(` as one token
    for tok in (t for w in lex for t in (OPERATOR.findall(w) if MIXED.fullmatch(w) else [w])):
        if tok == NL or (tok and set(tok) <= SEPARATORS):
            skip = ""
            if seg:
                yield Command(seg, own or feed)
            if seg or tok not in (NL, "("):  # a pipe still feeds the command on the next line
                feed = (own or feed) if tok in ("|", "|&") else stdin
            seg, own = [], None
            yield tok
        elif skip:
            if redirects and ">" in skip and not (skip.endswith("&") and re.fullmatch(r"\d*-?", tok)):
                yield Command([">", tok])  # `2>&1` names no file
            if skip == "<<<":
                own = DOCS.get(tok, tok)
            skip = ""
        elif tok and set(tok) <= set("<>&|") and ("<" in tok or ">" in tok):
            if seg and seg[-1].isdigit():
                seg.pop()  # the 2 of 2>&1
            skip = tok  # the next token is the redirection target
        else:
            seg.append(tok)
    if seg:
        yield Command(seg, own or feed)


def past_wrapper(argv):
    """(the command argv's wrapper runs, the directory it runs it in or None), read past the wrapper's
    options, their values and the word it takes first. Shell code it is given comes back as `sh -c <code>`."""
    w = WRAPPERS[os.path.basename(argv[0])]
    i, chdir = 1, None
    for takes in (w.takes, ""):  # flock reads its -c after the file it locks
        while i < len(argv) and argv[i].startswith("-"):
            a, opt, value = argv[i], None, ""
            i += 1
            if a == "--":
                break
            if a.startswith("--"):
                name, eq, value = a[2:].partition("=")
                # getopt takes any unambiguous prefix: `--sig KILL`
                opt = next((o for o in w.long.split() if o.startswith(name)), None)
                bare = opt and not eq
            else:
                k = next((k for k, c in enumerate(a) if k and c + ":" in w.short), None)
                opt, value = (a[k], a[k + 1 :]) if k else (None, "")
                bare = opt and not value and opt + "::" not in w.short
            if bare:
                value = argv[i] if i < len(argv) else ""
                i += 1
            if opt in w.chdir:
                chdir = value
            elif opt in w.code:
                return ["sh", "-c", " ".join([value, shlex.join(argv[i:])])], chdir
        if not takes:
            break
        if i < len(argv) and re.fullmatch(takes, argv[i], re.S):
            i += 1
    rest = argv[i:]
    return (["sh", "-c", " ".join(rest)] if w.joins and rest else rest), chdir


def unwrap(argv):
    """(the command argv runs, the variables set for it, the directory a wrapper moves it to or None),
    past VAR=value assignments, shell keywords and WRAPPERS, each read with its own options."""
    stdin, env, chdir = getattr(argv, "stdin", None), {}, None
    while argv:
        a = argv[0]
        if "=" in a and not a.startswith("=") and a.split("=", 1)[0].isidentifier():
            k, v = a.split("=", 1)
            env[k] = v
            argv = argv[1:]
        elif a in KEYWORDS:
            argv = argv[1:]
        elif os.path.basename(a) in WRAPPERS:
            argv, moved = past_wrapper(argv)
            chdir = os.path.join(chdir or "", moved) if moved else chdir
        else:
            break
    return Command(argv, stdin), env, chdir


def shell_code(argv, stdin):
    """(code, what that code reads on stdin) of a shell's argv: its -c payload, or the stdin it reads
    its commands from; (None, None) when it runs a script file or nothing the hook can see."""
    i, c, s = 1, False, False
    while i < len(argv) and argv[i][:1] in ("-", "+") and argv[i] not in ("-", "--"):
        a = argv[i]
        if a in ("--rcfile", "--init-file"):
            i += 1
        elif not a.startswith("--"):
            c, s = c or "c" in a, s or "s" in a
            i += a[-1] in "oO"  # `-o pipefail`, `-euo pipefail`
        i += 1
    i += argv[i : i + 1] in (["-"], ["--"])
    if c:
        return (argv[i], stdin) if i < len(argv) else (None, None)
    return (stdin, None) if s or i >= len(argv) or argv[i] == "/dev/stdin" else (None, None)


def ssh_target(argv):
    """(host, remote words) of an ssh argv; (None, []) when it names no remote command. ssh reads its options after
    the host too (`ssh h -p 22 cmd`, `ssh h -- cmd`), up to a `--` or the command's first word."""
    i, host = 1, None
    while i < len(argv):
        a = argv[i]
        if a == "--":
            if host is not None:
                return host, argv[i + 1:]
        elif a.startswith("-") and len(a) > 1:
            # `-p 22` takes the next word; `-p22` and `-oX=y` carry it; a cluster ends at its option letter
            letters = a[1:]
            k = next((k for k, ch in enumerate(letters) if ch in SSH_OPT_ARG), None)
            if k is not None and k == len(letters) - 1:
                i += 1
        elif host is None:
            host = a
        else:
            return host, argv[i:]
        i += 1
    return host, []


def newlines(word):
    """word with the line breaks segments marks as NL tokens put back."""
    return word.replace(" %s " % NL, "\n")


def nested(argv):
    """(code, stdin, host) of the shell code a simple command hands to another shell: `bash -c`, eval, a
    shell reading a heredoc, a command sent by ssh or fleet-host-run. host is None on this machine;
    stdin is what that shell's own commands read. None when argv hands on no code."""
    head, stdin, host = os.path.basename(argv[0]), getattr(argv, "stdin", None), None
    if head in SHELLS:
        code, stdin = shell_code(argv, stdin)
    elif head == "eval":
        code = " ".join(argv[1:])
    elif head == "ssh":
        host, rest = ssh_target(argv)
        code = " ".join(rest) if host else None
        if host and not rest:
            code, stdin = stdin, None  # the login shell reads it
    elif head == "fleet-host-run" and len(argv) > 2:
        host, code = argv[1], argv[2] if len(argv) == 3 else shlex.join(argv[2:])
    else:
        return None
    return (newlines(code), stdin, host) if code else None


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


def gh_words(argv):
    """gh's command words, without its flags: `gh -R o/r pr merge 1` is a merge too."""
    words, rest = [], iter(argv[1:])
    for a in rest:
        if a in ("-R", "--repo"):
            next(rest, None)
        elif not a.startswith("-"):
            words.append(a)
    return words


def check_gh(cwd, argv, env):
    words = gh_words(argv)
    if words[:1] != ["pr"] or words[1:2] not in (["create"], ["merge"]):
        return None
    slug = env.get("GH_REPO") or os.environ.get("GH_REPO")
    i = argv.index("merge") if "merge" in argv else len(argv)
    pr = next((a for j, a in enumerate(argv[i + 1 :], i + 1) if a.isdigit() and argv[j - 1] not in MERGE_VALUE_FLAGS), "<N>")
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


def reason(cmd, cwd, check=check, redirects=False, remote=None, stdin=None):
    """The first refusal check(head, argv, env, cwd) gives a simple command of cmd, walked in
    order with its directory tracked, into the code each one hands to another shell. remote(host)
    gives the check for what another host runs, or None to leave it; with no remote it is check."""
    subshells, dirs = [], []
    for seg in segments(cmd, redirects, stdin):
        if isinstance(seg, str):
            for ch in seg:
                if ch == "(":
                    subshells.append(cwd)
                elif ch == ")" and subshells:
                    cwd = subshells.pop()
            continue
        argv, env, chdir = unwrap(seg)
        if not argv:
            continue
        head = os.path.basename(argv[0])
        here = resolve(cwd, chdir) if chdir else cwd
        inner = nested(argv)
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
        else:
            r = check(head, argv, env, here)  # a shell too: release-guard reads its script and its variables
        if inner and not r:
            code, fed, host = inner
            there = remote(host) if host and remote else check
            # A remote command starts in the login's home, which every fleet host lays out alike.
            start = os.path.expanduser("~") if host else here
            try:
                r = there and reason(code, start, there, redirects, remote, fed)
            except ValueError:  # an unbalanced quote stops that shell, not the commands after it
                pass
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
