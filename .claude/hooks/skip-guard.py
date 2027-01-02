#!/usr/bin/env python3
"""PreToolUse(Bash) guard: a session does not skip a gate on its own word.

Plan everything-should-wondrous-snail P2 (ar-5448): every check binds only if no path around it is
open to the agent. Three paths were open, each refused only by a prose rule (`ci.md` "--no-verify
is never used", the global "if on the default branch, branch first"):

- `--no-verify` on a git command (commit, push, merge, ...) and `git commit -n`, also in a short
  flag cluster (`-nm msg`): they skip the committed pre-commit leak scan and the pre-push checks.
- core.hooksPath moved: for one hooked command (`git -c core.hooksPath=...`, `--config-env`, a
  GIT_CONFIG_PARAMETERS or GIT_CONFIG_KEY_<n> prefix) or written by `git config` (its whole section removed
  or renamed, or another renamed to it, too), which points git at a directory with no hooks. Reading it passes, and so does a one-command move on a read-only
  verb (NO_HOOK: log, status, diff, fetch, stash...), which runs no hook, or to the repo's own
  `.githooks`, which still runs the committed hooks (ar-11899).
- Neither rule applies to a command that writes only a scratch repo (hooklib.scratch_repo: a repo
  whose common git dir is under /tmp or ~/.cache): its hooks guard nothing another session shares.
  A push (it reaches a real remote), a --global, --system or --file config write, and a command
  pointed at another repo (--git-dir, --work-tree, GIT_DIR) are still checked (ar-11899). The global config that sets it is dropped the
  same way, so a hooked verb under a GIT_CONFIG_GLOBAL, GIT_CONFIG_SYSTEM, GIT_CONFIG_NOSYSTEM,
  HOME or XDG_CONFIG_HOME prefix is denied, and so is `git config --edit`.
- a `git push` to origin (or the remote origin/HEAD names, forgejo in home-config), by name or
  URL, whose destination is the repo's default branch (`agent-core merge-proof branch`, the one reader, as
  checkout-guard reads it): by refspec (`main`, `HEAD:main`, `+x:refs/heads/main`, `:main`),
  `--all`/`--branches`/`--mirror`/`:`, or a bare push that writes it (from that branch, from a
  branch tracking it under push.default=upstream, any branch under matching, or a
  remote.<name>.push refspec). Such a push lands with no PR, so no required check runs first. A
  dry run and a push to another remote pass.
- applying gate-guard's human-only label (`gate-guard label`, P3): `gh pr|issue edit --add-label`,
  `gh pr|issue create --label`/`-l`, or a `gh api` call on a labels path that names it. The label
  lets a PR that loosens a gate pass the gate-guard check, so only the human applies it.
- posting agent-land's `review` commit status (REVIEW_CONTEXT in agent-core's pr_ci/defaults.conf, P4): a `gh api` write on a statuses
  path whose context field is it, or whose body comes from a file or stdin. That status is the
  second agent's verdict agent-land merges on, so only `agent-land --verdict`, run by the validate
  item's session, posts it.

Not covered: git calls inside a script (store-sync and fleet-lease commit to their own stores with
`-c core.hooksPath=/dev/null`), an `export` of GIT_CONFIG_* or HOME earlier in the command, `env -i`,
a hand edit of .git/config or ~/.gitconfig, a label applied or a status posted by id (a GraphQL mutation), by curl or
by a variable the shell expands, and a repo with no default branch on origin (the notes and agent stores push to `backup`), which allow. The human runs a
bypass by hand when one is meant. It walks the command with forge-guard's walker. Fail-open: any
error allows the command.
"""
import os

import hooklib

HOOKED = {"commit", "push", "merge", "pull", "am", "rebase", "cherry-pick", "revert"}
# Verbs that run no hook, so a core.hooksPath moved for one of them skips nothing. Any other verb may
# (checkout, switch, worktree and clone run post-checkout), so a move on it is denied.
NO_HOOK = {"stash", "log", "status", "diff", "show", "rev-parse", "rev-list", "ls-files", "ls-tree", "ls-remote",
             "cat-file", "grep", "blame", "describe", "for-each-ref", "show-ref", "merge-base", "name-rev",
             "shortlog", "reflog", "fetch", "config", "check-ignore", "diff-tree", "version", "help", "var"}
# git commit's flags that take a value: a short one ends its cluster, so `-mn` is a message "n".
COMMIT_SHORT_VALUE = set("mFCct")
COMMIT_SHORT_OPTIONAL = set("uS")  # take only an attached value: `-uno` is not -n
COMMIT_LONG_VALUE = {"--message", "--file", "--reuse-message", "--reedit-message", "--fixup", "--squash", "--author",
                     "--date", "--template", "--trailer", "--cleanup", "--pathspec-from-file"}
# Each hooked verb's flags that take the next word as a value, so `rebase -x '--no-verify'` is a
# command, not the flag. commit's short ones are COMMIT_SHORT_VALUE; push's are FORGE.PUSH_OPT_ARG.
STRATEGY = {"-s", "--strategy", "-X", "--strategy-option"}
VERB_VALUE = {
    "commit": COMMIT_LONG_VALUE,
    "rebase": STRATEGY | {"-x", "--exec", "--onto"},
    "merge": STRATEGY | {"-m", "-F", "--file"},
    "pull": STRATEGY,
    "cherry-pick": STRATEGY | {"-m", "--mainline"},
    "revert": STRATEGY | {"-m", "--mainline"},
}
# Prefixes that drop the global or system config, where the hook dispatcher's core.hooksPath lives.
CONFIG_ENV = {"GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM", "GIT_CONFIG_NOSYSTEM", "HOME", "XDG_CONFIG_HOME"}
PUSH_ALL = {"--all", "--branches", "--mirror"}
KEY = "core.hookspath"  # git config keys are case-insensitive

VERIFY_MSG = (
    "skip-guard: {what} skips the repo's committed hooks (the pre-commit leak scan, the pre-push "
    "checks). Fix what the hook refused; a hook that is wrong is fixed in its `.githooks/` file by "
    "PR. Only the human bypasses a hook, by hand."
)
HOOKSPATH_MSG = (
    "skip-guard: {what} moves core.hooksPath, so git runs none of the repo's committed hooks. The "
    "hooks come from the one global dispatcher (`~/.config/git/hooks`, docs/operations/git-hooks.md), "
    "set in the global config, so a prefix that drops that config moves it too; fix what a hook "
    "refused instead. Only the human changes it, by hand."
)
PUSH_MSG = (
    "skip-guard: {what} writes {branch}, the default branch of {top}, with no PR, so no required "
    "check runs before it lands. Push a branch from a worktree cut off origin/{branch} (`wt new`), "
    "open a PR, and land it with `agent-land <N> --item <slug>`."
)

LABEL_MSG = (
    "skip-guard: {what} applies `{label}`, the label only the human applies: it passes a PR that "
    "loosens a gate (a listed gate file, a raised baseline, a dropped CI job) through gate-guard. "
    "Ask the human to review the PR and apply it (`agent-ask post`), or keep the gate as it was."
)

STATUS_MSG = (
    "skip-guard: {what} posts a `{context}` commit status, the second agent's verdict agent-land "
    "merges a reviewed PR on. Only that agent posts it, from its validate item's session: "
    "`agent-land <N> --item <author> --verdict pass|fail --note \"...\"` (fleet-dispatch validate_task)."
)

FORGE = None  # set by walker-guards.py, else loaded in decide
CHECKOUT = None
_LABEL = None
_CONTEXT = None


def gate_label():
    """The label's one home, LABEL in .local/bin/gate-guard beside this repo's hooks."""
    global _LABEL
    if _LABEL is None:
        import importlib.machinery
        import importlib.util
        here = os.path.dirname(os.path.realpath(__file__))
        path = os.path.join(here, "..", "..", ".local", "bin", "gate-guard")
        loader = importlib.machinery.SourceFileLoader("gate_guard", path)
        mod = importlib.util.module_from_spec(importlib.util.spec_from_loader("gate_guard", loader))
        loader.exec_module(mod)
        _LABEL = mod.LABEL
    return _LABEL


def review_context():
    """The status context's one home, REVIEW_CONTEXT in agent-core's pr_ci/defaults.conf beside this repo's hooks."""
    global _CONTEXT
    if _CONTEXT is None:
        here = os.path.dirname(os.path.realpath(__file__))
        with open(os.path.join(here, "..", "..", ".local", "src", "fleet", "src", "pr_ci", "defaults.conf")) as f:
            _CONTEXT = next(line.split("=", 1)[1].strip() for line in f if line.startswith("REVIEW_CONTEXT="))
    return _CONTEXT


def api_write(argv, rest, path, named):
    """True when a `gh api` argv is a write (any method but GET or HEAD) on a path holding `path`
    whose fields name the target (named(rest), called only for such a path) or come from a file or
    stdin (`--input`, `-F x=@file`), which this cannot read. rest is argv[2:], as the caller matches it."""
    if FORGE.gh_words(argv)[:1] != ["api"] or not any(path in a for a in rest):
        return False
    unread = "--input" in rest or any("=@" in a for a in rest)
    return (unread or named(rest)) and FORGE.request_method("gh api", argv) not in (None, "GET", "HEAD")


def posts_status(argv):
    """True when a `gh api` write on a statuses path sets the context field to review_context(), in any case
    (`-f context=review`, `-Fcontext=review`, `--raw-field=context=review`) or reads its body
    unseen (api_write). The context is read only for a statuses path, so no other gh command needs
    the conf beside it."""
    def named(rest):
        field = "context=" + review_context().casefold()
        return any(a == field or a.endswith(("=" + field, "-f" + field)) for a in rest)  # -F casefolds to -f
    return api_write(argv, [a.casefold() for a in argv[2:]], "statuses/", named)


def applies_label(argv, label):
    """True when a gh argv applies label (any case: GitHub label names are case-insensitive): an
    edit's --add-label, a create's --label or -l (also attached, `-lname`), or a `gh api` write on a
    labels path that names it or reads its body unseen (api_write)."""
    words, label = FORGE.gh_words(argv), label.casefold()
    if words[:1] == ["api"]:
        return api_write(argv, [a.casefold() for a in argv[2:]], "labels", lambda rest: any(label in a for a in rest))
    if words[:1] not in (["pr"], ["issue"]) or words[1:2] not in (["edit"], ["create"]):
        return False
    flags = ("--add-label",) if words[1] == "edit" else ("--label", "-l")
    it = iter(argv[1:])
    for a in it:
        if a in flags:
            value = next(it, "")
        elif a.startswith(tuple(f + "=" for f in flags)):
            value = a.split("=", 1)[1]
        elif "-l" in flags and a.startswith("-l") and not a.startswith("--"):
            value = a[2:]
        else:
            continue
        if label in (v.strip().casefold() for v in value.split(",")):
            return True
    return False


def hookspaths(env, opts):
    """The values one command's inline GIT_CONFIG_* assignments and git options (before the verb: -c,
    --config-env) give core.hooksPath; None for one the hook cannot read (GIT_CONFIG_PARAMETERS, an
    env var --config-env names)."""
    out = []
    for k, v in env.items():
        if k == "GIT_CONFIG_PARAMETERS" and KEY in v.lower():
            out.append(None)
        if k.startswith("GIT_CONFIG_KEY_") and v.strip().lower() == KEY:
            out.append(env.get("GIT_CONFIG_VALUE_" + k.removeprefix("GIT_CONFIG_KEY_")))
    for j, a in enumerate(opts):
        env_form = a == "--config-env" or a.startswith("--config-env=")
        val = opts[j + 1] if a in ("-c", "--config-env") and j + 1 < len(opts) else a.split("=", 1)[1] if a.startswith("--config-env=") else ""
        key, _, v = val.partition("=")
        if key.strip().lower() == KEY:
            out.append(None if env_form else v)
    return out


def own_hooks(d, val):
    """True when val points core.hooksPath at the repo's committed `.githooks`: git reads a relative
    one from the top of the working tree."""
    top = FORGE.git(d, "rev-parse", "--show-toplevel") if val and d and os.path.isdir(d) else ""
    return bool(top) and os.path.realpath(os.path.join(top, os.path.expanduser(val))) == os.path.realpath(os.path.join(top, ".githooks"))


def skips_verify(verb, args):
    """`--no-verify`, or for commit a -n, before any `--`; a flag's value is never read as one."""
    skip = False
    for a in args:
        if skip:
            skip = False
            continue
        if a == "--":
            return False
        if len(a) >= len("--no-veri") and "--no-verify".startswith(a):
            return True  # git takes an unambiguous prefix; --no-ver could be --no-verbose
        if a in VERB_VALUE.get(verb, FORGE.PUSH_OPT_ARG if verb == "push" else ()):
            skip = True
        elif verb == "commit" and a[:1] == "-" and a[:2] != "--":
            for j, c in enumerate(a[1:], 2):
                if c == "n":
                    return True
                if c in COMMIT_SHORT_VALUE:
                    skip = j == len(a)  # a bare -m takes the next word
                    break
                if c in COMMIT_SHORT_OPTIONAL:
                    break
    return False


def push_dests(top, args, remote):
    """The branch names a `git push <args>` to `remote` writes, None for a dry run, ["*"] for every
    branch."""
    _, specs, flags = FORGE.push_argv(args)
    if "-n" in flags or "--dry-run" in flags:
        return None
    if any(a in PUSH_ALL for a in flags):
        return ["*"]
    branch = FORGE.git(top, "symbolic-ref", "--short", "-q", "HEAD")
    if not specs:
        specs = FORGE.git(top, "config", "--get-all", "remote.%s.push" % remote).split()
    if not specs:
        # push.default simple (git's default) and current write the branch's own name; simple
        # refuses an upstream of another name. upstream (or tracking) writes the upstream, and
        # matching every branch the remote has.
        mode = FORGE.git(top, "config", "--get", "push.default")
        if mode == "matching":
            return ["*"]
        if branch and mode in ("upstream", "tracking"):
            return [FORGE.git(top, "config", "--get", "branch.%s.merge" % branch).removeprefix("refs/heads/")]
        return [branch] if branch else []
    out = []
    for s in specs:
        s = s.lstrip("+")
        if s == ":":
            return ["*"]
        dst = s.split(":", 1)[1] if ":" in s else s
        if dst in ("HEAD", "@"):
            dst = branch
        if dst.startswith("refs/heads/"):
            dst = dst[len("refs/heads/") :]
        elif dst.startswith("refs/"):
            continue
        if dst:
            out.append(dst)
    return out


def canonical_remote(top, target, default_remote):
    """True when a push target (a remote name or URL) is origin, or the remote origin's default
    branch lives on (`agent-core merge-proof ref`: forgejo in home-config)."""
    names = {"origin", default_remote} - {""}
    if target in names:
        return True
    urls = {FORGE.git(top, "remote", "get-url", n) for n in names} - {""}
    return target.rstrip("/").removesuffix(".git") in {u.rstrip("/").removesuffix(".git") for u in urls}


def hook_skip(d, verb, args, opts, env):
    """Why a git command with these args, git options and env skips the repo's hooks, or None."""
    if verb not in NO_HOOK and not all(own_hooks(d, v) for v in hookspaths(env, opts)):
        return HOOKSPATH_MSG.format(what="`git %s%s`" % ("".join(o + " " for o in opts), verb))
    dropped = sorted(CONFIG_ENV & env.keys())
    if verb in HOOKED and dropped:
        return HOOKSPATH_MSG.format(what="`%s=... git %s`" % (dropped[0], verb))
    w = hooklib.config_write(args) if verb == "config" else None
    if w and (w[1] == "edit" or w[0] == KEY or (w[1] == "section" and KEY.split(".")[0] in w[0].split())):
        return HOOKSPATH_MSG.format(what="`git config %s`" % " ".join(args[:3]))
    if verb in HOOKED and skips_verify(verb, args):
        return VERIFY_MSG.format(what="`git %s`" % " ".join([verb] + args[:3]))
    return None


def scratch_only(d, verb, args, opts, env):
    """True when the command writes nothing but the scratch repo at d: not a push (it reaches a real
    remote), not a config write outside the repo (--global, --system, --file), and not one that points
    git at another repo (--git-dir, --work-tree, GIT_DIR, GIT_WORK_TREE)."""
    if verb == "push" or {"GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"} & env.keys():
        return False
    if any(o.startswith(("--git-dir", "--work-tree")) for o in opts):
        return False
    if verb == "config" and any(a in ("--global", "--system", "-f", "--file") or a.startswith("--file=") for a in args):
        return False
    return hooklib.scratch_repo(d)


def check(head, argv, env, cwd):
    if head == "gh":
        if posts_status(argv):
            return STATUS_MSG.format(what="`%s`" % " ".join(argv[:3]), context=review_context())
        label = gate_label()
        if applies_label(argv, label):
            return LABEL_MSG.format(what="`%s`" % " ".join(argv[:4]), label=label)
        return None
    if head != "git":
        return None
    d, i = FORGE.git_verb(cwd, argv)
    if i >= len(argv):
        return None
    verb, args = argv[i], argv[i + 1 :]
    r = hook_skip(d, verb, args, argv[1:i], env)
    if r:
        # read only once a rule fires: it runs git, and this hook sees every git call
        return None if scratch_only(d, verb, args, argv[1:i], env) else r
    if verb != "push" or not d or not os.path.isdir(d):
        return None
    top = FORGE.git(d, "rev-parse", "--show-toplevel")
    global CHECKOUT
    CHECKOUT = CHECKOUT or hooklib.load("checkout-guard")
    default_remote, _, default = CHECKOUT.default_ref(top).partition("/") if top else ("", "", "")
    remote = FORGE.push_target(top, args) if default else ""
    dests = push_dests(top, args, remote) if remote and canonical_remote(top, remote, default_remote) else None
    if dests and (default in dests or "*" in dests):
        return PUSH_MSG.format(what="`git %s`" % " ".join(argv[i : i + 5]), branch=default, top=top)
    return None


def decide(data):
    # gate: hook-skip-guard
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    cmd = hooklib.bash_command(data, ("git", "gh"))
    return None if cmd is None else hooklib.forge_reason(globals(), cmd, data)


if __name__ == "__main__":
    hooklib.run(decide)
