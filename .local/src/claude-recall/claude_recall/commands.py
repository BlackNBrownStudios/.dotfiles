"""claude-recall, reading a Bash call: its command heads, shell structure and the file a read names.

A part of claude-recall (entry: .local/src/claude-recall/claude-recall, which keeps `main` and the argument parser); a part imports only the parts listed before it in the entry's usage text.
"""

import os
import re
import shlex


# --- tool-output: where the tokens go ---------------------------------------
USAGE_FIELDS = ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens",
                "output_tokens")


SUBCMD_HEADS = ("git", "gh", "notes", "agent-queue", "cargo", "npm", "kubectl")


SEGMENTS = re.compile(r"\s*(?:&&|;|\|\||\|)\s*")  # one Bash call split into its commands


def seg_words(seg):
    """The words of one command segment (a string, or its words), past env assignments and timeout,
    sudo, env, time."""
    w = seg.split() if isinstance(seg, str) else list(seg)
    while w and (("=" in w[0] and not w[0].startswith("-")) or w[0] in ("timeout", "sudo", "env", "time")):
        w = w[1:]
        while w and w[0] and (w[0][0].isdigit() or w[0].startswith("-")):
            w = w[1:]  # timeout 30, env -i
    return w


HEREDOC_RE = re.compile(r"(?<!<)<<-?\s*['\"]?\w")


DQUOTE_RE = re.compile(r'(?<!\\)"')


def bash_commands(cmd):
    """The words of every command a Bash call runs, one list per segment and line. A heredoc body
    and the inner lines of a multi-line double-quoted string are text, not commands."""
    quoted = False
    for line in cmd.splitlines():
        if not quoted:
            yield from (w for w in map(seg_words, SEGMENTS.split(line.strip())) if w)
        if HEREDOC_RE.search(line):
            break
        quoted ^= len(DQUOTE_RE.findall(line)) % 2 == 1


def bash_heads(cmd):
    """The basename of every command a Bash call runs (bash_commands)."""
    return {os.path.basename(w[0]) for w in bash_commands(cmd)}


LINES = re.compile(r"\s*(?:&&|;|\|\||\||\n)\s*")  # SEGMENTS, and a new line ends a command too


SHELL_HEADERS = ("for", "while", "until", "if", "elif", "case", "select")


SHELL_CONDITIONS = ("while", "until", "if", "elif")  # the rest of the line is a command


SHELL_TESTS = ("[", "[[", "test", "true", "false", ":", "read")  # a condition that runs nothing


SHELL_OPENERS = ("do", "then", "else", "{", "(")  # a body that starts on the same line


SHELL_CLOSERS = ("done", "fi", "esac", "}", ")")


PYTHON_RE = re.compile(r"python[\d.]*")


def head_flavor(head, w):
    """sed -n or sed -i, python3 -c, python3 -m <module> or python3 <script>: the kind of call a
    head made, where one head covers reads, edits and scripts alike."""
    flags = [x for x in w[1:] if x.startswith("-")]
    if head == "sed":
        short = "".join(x[1:] for x in flags if not x.startswith("--"))
        if "i" in short or any(x.startswith("--in-place") for x in flags):
            return "sed -i"
        return "sed -n" if "n" in short or {"--quiet", "--silent"} & set(flags) else head
    if PYTHON_RE.fullmatch(head):
        rest = w[1:]
        while rest and rest[0].startswith("-") and rest[0] not in ("-c", "-m", "-"):
            rest = rest[2:] if rest[0] in ("-W", "-X") else rest[1:]  # -I, -u; -W error
        if rest[:1] == ["-m"] and len(rest) > 1:
            return f"{head} -m {rest[1]}"
        if rest[:1] in (["-c"], ["-"]):
            return f"{head} {rest[0]}"
        if not rest or rest[0].startswith("<"):
            return f"{head} -"  # a heredoc or a redirect: the script came on stdin
        return f"{head} {os.path.basename(rest[0])}"
    return head


def bash_head(cmd):
    """grep, sed -n, git show: the first real command of a Bash call, past env, cd, comments and
    wrappers; an if, while or until is its condition's command unless the condition is a test or
    read, else the first command of its body, as a for, case or select is (the loop itself when
    the body has none)."""
    lead = None
    for seg in LINES.split(cmd.strip()):
        w = seg_words(seg)
        while w and w[0] in SHELL_OPENERS:
            w = seg_words(w[1:])
        if w and w[0] in SHELL_HEADERS:
            lead = lead or w[0]
            w = seg_words(w[1:]) if w[0] in SHELL_CONDITIONS else []
            if w[:1] == ["!"]:
                w = w[1:]
            if w[:1] and w[0] in SHELL_TESTS:
                w = []
        if not w or w[0] == "cd" or w[0].startswith("#") or w[0] in SHELL_CLOSERS:
            continue
        head = os.path.basename(w[0])
        if head in SUBCMD_HEADS:
            rest = [x for x in w[1:] if not x.startswith("-")]
            if head == "git" and w[1:2] == ["-C"]:
                rest = rest[1:]
            if rest:
                head += " " + rest[0]
        return head_flavor(head, w)
    return lead or "?"


READ_HEADS = {"sed", "cat", "head", "tail", "less", "nl", "bat"}


FILE_CLASS = {
    "code": "cs py rs go ts tsx js jsx mjs cjs lua sh bash zsh bats swift kt java c h cc cpp hpp "
            "rb php sql shader hlsl cginc compute gd vue svelte css scss",
    "prose": "md txt rst org adoc",
    "config": "json yaml yml toml ini conf cfg xml uxml uss csproj asmdef plist env service timer lock",
    "output": "output log out",
    "data": "jsonl csv tsv",
}


EXT_CLASS = {e: k for k, v in FILE_CLASS.items() for e in v.split()}


def read_target(name, inp):
    """'code .cs': the class and extension of the file a Read, or a sed/cat/head/tail call, read."""
    if name == "Read":
        path = inp.get("file_path") or ""
    elif name == "Bash":
        path = ""
        for seg in SEGMENTS.split((inp.get("command") or "").strip()):
            try:
                w = shlex.split(seg)
            except ValueError:
                w = seg.split()
            if not w or os.path.basename(w[0]) not in READ_HEADS or any(x.startswith((">", "<<")) for x in w):
                continue
            args = [x for x in w[1:] if not x.startswith("-") and ("." in x or "/" in x)]
            if args:
                path = args[-1]
                break
    else:
        return None
    if not path:
        return None
    ext = os.path.splitext(path)[1].lstrip(".").lower()
    return f"{EXT_CLASS.get(ext, 'other')} .{ext}" if ext else "other (none)"
