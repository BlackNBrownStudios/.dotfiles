"""claude-recall, the `tool-calls` command: what tool calls cost in responses, and the read discipline that prices a wasted read.

A part of claude-recall (entry: .local/src/claude-recall/claude-recall, which keeps `main` and the argument parser); a part imports only the parts listed before it in the entry's usage text.
"""

import functools
import json
import math
import os
import re
import shlex
from collections import deque
from datetime import datetime
from pathlib import Path
from types import SimpleNamespace

from .base import BOLD, c, days_ago, DIM, HOME, iter_files, parse_line, project_of, result_text, window_bound
from .commands import bash_commands, bash_head, EXT_CLASS, HEREDOC_RE, READ_HEADS, seg_words, SEGMENTS, USAGE_FIELDS
from .classify import BODY_RE, edit_tools, hook_module, human_prompt, session_kind, stats_repo, user_text


# --- tool-calls: what each call costs in responses ---------------------------
# A response pays for the whole context, so a call's real price is the response after it. Each
# count below carries `ctx`: the context tokens of the responses that pattern caused.
FAIL_CLASSES = (
    ("denied", re.compile(r"^(The user doesn't want to proceed|Permission (to use|for this)|User rejected)")),
    ("hook", re.compile(r"^(<tool_use_error>)?\w*(Pre|Post)ToolUse\S* hook error")),
    ("no-tool", re.compile(r"No such tool available")),
    ("bad-input", re.compile(r"InputValidationError")),
    ("not-read", re.compile(r"has not been read yet|modified since read")),
    ("edit-miss", re.compile(r"String to replace not found|Found \d+ matches")),
    ("no-file", re.compile(r"File does not exist|EISDIR|Path does not exist")),
    ("zsh", re.compile(r"\(eval\):\d+: (no matches found|defining function based on alias|parse error|bad math|= not found)")),
    ("exit-empty", re.compile(r"^Exit code \d+\s*$")),
    ("exit", re.compile(r"^Exit code \d+")),
)


READONLY_HEADS = set("sed cat head tail ls rg grep find wc cut sort uniq jq awk stat file tree du df which pwd "
                     "echo printf nl diff readlink basename dirname date tr fd less bat".split())


READONLY_SUB = re.compile(r"^(git (status|log|show|diff|branch|rev-parse|rev-list|grep|ls-files|blame|worktree|remote"
                          r"|cat-file|merge-base|describe|shortlog)|gh (pr|run|issue|repo|api|release) ?(view|list|"
                          r"checks|diff|status)?$|agent-queue list|notes (list|show|board|ptask)|claude-recall .*)")


TASK_DONE = re.compile(r"<tool-use-id>(toolu_\w+)</tool-use-id>")


TASK_ID = re.compile(r"<task-id>([\w.-]+)</task-id>")


BG_OUTPUT = re.compile(r"/tasks/([\w.-]+)\.output")


WORD = re.compile(r"[\w./~@:-]{5,}")


# A guard names itself first in its deny reason; same capture as the guards count of fleet src/session_outcomes.
GUARD_DENY = re.compile(r"^PreToolUse:\w+ hook error: (?:([a-z][a-z0-9-]+): )?")


def wait_loop(cmd):
    # block-poll.py from this checkout, so the loop count and the guard agree on what a wait loop is.
    mod = hook_module("block-poll")
    return any(mod.polls(t) for t in mod.code_texts(mod.strip_heredocs(cmd)))


def readonly_call(name, inp):
    if name in ("Read", "Grep", "Glob", "WebFetch", "WebSearch", "ToolSearch"):
        return True
    if name != "Bash" or inp.get("run_in_background"):
        return False
    cmd = inp.get("command") or ""
    if re.search(r"(?<![0-9&])>(?!&)|\btee\b|sed -i|-delete|-exec|<<", cmd):
        return False
    for seg in SEGMENTS.split(cmd.strip()):
        h = bash_head(seg)
        if h == "sed -i" or h != "?" and h.split(" ", 1)[0] not in READONLY_HEADS and not READONLY_SUB.match(h):
            return False
    return True


def fail_class(text):
    for name, pat in FAIL_CLASSES:
        if pat.search(text[:300]):
            return name
    return "other"


# Read discipline: the responses a file read costs beyond itself. A read of lines within
# LOCATE_CONTEXT of a numbered hit that a grep or rg in an earlier response of the last
# LOCATE_WINDOW calls printed in that same file paid a response one call would have saved
# (`rg -n -C 40`), so it is priced as the read's own response. A whole-file read or a range far
# from every hit is the reader asking for more than any -C gives, and no pair. A list-only or
# unnumbered grep, a name only in the pattern or the call's description, a grep in the same
# response as the read, and a hit printed before a write to the file are no pair. A read of lines this
# stretch already read, with no write to the file between, paid one for nothing. Logs,
# transcripts and /tmp captures grow while a session runs, so reading one again is never a repeat.
LOCATE_WINDOW = 8


LOCATE_CONTEXT = 40  # the widest -C a pair is held to: one call printing 81 lines


LOCATE_TEXT = 20000  # chars of a call's result kept to find its hits in


LOCATE_HEADS = {"grep", "rg", "rgs", "ugrep", "ag"}  # rgs: .local/bin/rgs, rg that always prints line numbers


# grep and rg flags whose value is the next word, so the word is neither pattern nor path
LOCATE_VALUE_FLAGS = {"-e", "-f", "-g", "-t", "-T", "-A", "-B", "-C", "-m", "-M", "-j", "--glob", "--iglob",
                      "--type", "--type-not", "--regexp", "--file", "--max-count", "--include", "--exclude",
                      "-d", "--max-depth", "--exclude-dir", "--context", "--after-context", "--before-context"}


RG_VALUE_FLAGS = {"-r", "-E", "--replace", "--encoding", "--color", "--colors", "--sort", "--sortr",
                  "--max-columns", "--max-filesize", "--threads", "--pre"}  # grep -r and -E take none


NUMBERED_FLAG = re.compile(r"^(?:--line-number|-[a-zA-Z]*n)")  # -n, -rn, -inw: grep prints N:


NUMBERED_LINE = re.compile(r"(?m)^(\d+)[:-]")  # a one-file grep -n hit or -C context line


SHELL_TOKEN = re.compile(r"""'[^']*'|"(?:\\.|[^"\\])*"|\\.|&&|\|\||[|;]|[^'"\\|;&]+|&""")


SED_RANGE = re.compile(r"^(\d+)(?:,(\d+))?p$")


REDIRECT = re.compile(r"^\d*[<>]")  # 2>/dev/null, 2>&1


REDIRECT_OP = re.compile(r"\d*[<>]+&?")  # a bare 2> or >>, whose target is the next word


VOLATILE = {"output", "data"}


# Docs a rule tells every session to read (lessons, the fleet map, plans, the plan standard,
# shepherd orders): their reads are the rules' price.
RULE_DOC = re.compile(os.environ.get("RECALL_RULE_DOC_RE",
                      r"/\.agent/lessons/|/agentctl/ARCHITECTURE\.md$|/\.(?:claude|agent)/plans/"
                      r"|/docs/planning\.md$|/shepherd/orders\.md$"))


# A hub open: a read of a compiled knowledge page, or its show verb. Counted once per work session
# (hand or dispatched; a subagent or runner is not deciding what to read), the fleet-bench KPI
# hub_open_share.
KNOWLEDGE_DIR = str(HOME / ".notes" / "knowledge") + "/"
HUB_HEADS = ("kblab", "notes")
WORK_KINDS = ("hand", "dispatched")


def hub_open(name, inp, cwd):
    """Whether a call opened a knowledge hub page."""
    if name == "Bash" and any(os.path.basename(w[0]) in HUB_HEADS and w[1:3] == ["knowledge", "show"]
                              for w in bash_commands(inp.get("command") or "")):
        return True  # the verb run as a command; a grep or echo of its words opens nothing
    return any(p.startswith(KNOWLEDGE_DIR) for p, _, _ in read_spans(name, inp, cwd))


# The class of file a read cause is cut by, first match wins; a path none match falls to its extension's class.
CAUSE_CLASS = (("skill", re.compile(r"/SKILL\.md$")), ("lesson", re.compile(r"/\.agent/lessons/")),
               ("plan", re.compile(r"/\.(?:claude|agent)/plans/")))


NO_SKILL = "(no skill)"  # the cause row for reads that ran in no skill's span


# The measures the cause rows cut, and the dimensions each is cut by (a re-read has no locating call).
CAUSE_DIMS = {"locate_then_read": ("kind", "located_by", "read_shape", "file_class", "skill"),
              "reread_same_lines": ("read_shape", "file_class", "skill")}


NUDGE_PREFIX = "locate-read-nudge:"  # how .claude/hooks/locate-read-nudge.py's NUDGE starts


NUDGE_SPAN = 20  # reads before and after a nudge whose pair rate says whether it changed the next calls


def nudge_fire(line):
    """The tool_use id a locate-read-nudge fire named, else None. The hook's additionalContext lands as an
    attachment of type hook_additional_context whose toolUseID is the read it fired on, in the
    transcript that made the call (a subagent's own)."""
    if "hook_additional_context" not in line or NUDGE_PREFIX not in line:
        return None
    a = (parse_line(line) or {}).get("attachment") or {}
    texts = a.get("content") if isinstance(a.get("content"), list) else [a.get("content")]
    if a.get("type") == "hook_additional_context" and any(str(t or "").startswith(NUDGE_PREFIX) for t in texts):
        return a.get("toolUseID")
    return None


def norm_path(p, cwd):
    p = os.path.expanduser(p)
    if not os.path.isabs(p) and cwd:
        p = os.path.join(cwd, p)
    return os.path.normpath(p)


def path_class(p):
    return EXT_CLASS.get(os.path.splitext(p)[1].lstrip(".").lower(), "other")


def read_spans(name, inp, cwd):
    """[(path, lo, hi)]: the files a Read or a sed/cat/head/tail call printed; hi None is to the end."""
    if name == "Read":
        p = inp.get("file_path")
        if not p:
            return []
        lo = int(inp.get("offset") or 1)
        return [(norm_path(p, cwd), lo, lo + int(inp["limit"]) - 1 if inp.get("limit") else None)]
    if name != "Bash":
        return []
    for seg in SEGMENTS.split((inp.get("command") or "").strip()):
        try:
            w = shlex.split(seg)
        except ValueError:
            w = seg.split()
        if w[:1] == ["cd"] and len(w) > 1:
            cwd = norm_path(w[1], cwd)
            continue
        if not w or os.path.basename(w[0]) not in READ_HEADS \
                or any(x.startswith((">", "<<", "-i")) for x in w[1:]):
            continue
        head = os.path.basename(w[0])
        args = [x for i, x in enumerate(w[1:]) if not REDIRECT.match(x) and not REDIRECT_OP.fullmatch(w[i])]
        if head == "sed" and not any(x in ("-e", "-f") or x.startswith("--expr") for x in args):
            args = [x for x in args if x.startswith("-")] + [x for x in args if not x.startswith("-")][1:]
        paths = [x for x in args if not x.startswith("-") and ("." in x or "/" in x)
                 and not SED_RANGE.match(x) and not x.startswith(("/dev/", "/proc/"))]
        if not paths:
            continue
        lo, hi = 1, None
        if head == "sed":
            m = next(filter(None, map(SED_RANGE.match, w[1:])), None)
            if m:
                lo, hi = int(m.group(1)), int(m.group(2) or m.group(1))
            paths = paths[-1:]
        elif head == "head":
            n = next((w[i + 1] for i, x in enumerate(w[:-1]) if x == "-n"), None) \
                or next((x[1:] for x in w if re.fullmatch(r"-\d+", x)), "10")
            hi = int(n) if str(n).isdigit() else None
            paths = paths[-1:]
        elif head == "tail":
            paths = paths[-1:]
        return [(norm_path(p, cwd), lo, hi) for p in paths]
    return []


def read_shape(name, inp, p):
    """Read, sed -n, head, tail, cat: the kind of call that read file p, from the first read
    command whose words name p."""
    if name == "Read":
        return "Read"
    for seg in SEGMENTS.split((inp.get("command") or "").strip()):
        w = seg_words(seg)
        head = os.path.basename(w[0]) if w else ""
        if head in READ_HEADS and os.path.basename(p) in seg:  # a sed that prints a line range is the read, whatever else its flags say
            return "sed -n" if head == "sed" and any(SED_RANGE.match(x) for x in w[1:]) else head
    return "?"


def file_class(p):
    """skill (a SKILL.md), lesson, plan, else the extension's class: code, doc, config, log, data, other."""
    for cls, rx in CAUSE_CLASS:
        if rx.search(p):
            return cls
    return {"prose": "doc", "output": "log"}.get(path_class(p), path_class(p))


def write_paths(name, inp, cwd):
    """The files a call wrote: edit-tool targets, sed -i files and shell redirects."""
    if name in edit_tools():
        p = inp.get("file_path") or inp.get("notebook_path")
        return [norm_path(p, cwd)] if p else []
    if name != "Bash":
        return []
    cmd = inp.get("command") or ""
    out = []
    for seg in SEGMENTS.split(cmd.strip()):
        w = seg.split()
        if w[:1] == ["cd"] and len(w) > 1:
            cwd = norm_path(w[1].strip("'\""), cwd)
        out += [norm_path(p, cwd) for p in re.findall(r"(?<![0-9&<>])>>?\s*([^\s;&|<>()]+)", seg)]
        if w and os.path.basename(w[0]) == "sed" and any(x.startswith("-i") for x in w[1:]):
            out += [norm_path(x.strip("'\""), cwd)
                    for x in w[1:] if not x.startswith("-") and ("." in x or "/" in x)][1:]
    return [p for p in out if p != "/dev/null" and "&" not in p]


def shell_commands(line):
    """One shell line split at |, ||, &&, ; and & outside quotes, each command as its words."""
    segs, cur = [], ""
    for t in SHELL_TOKEN.findall(line):
        if t in ("|", "||", "&&", ";", "&"):
            segs.append(cur)
            cur = ""
        else:
            cur += t
    out = []
    for seg in segs + [cur]:
        try:
            out.append(shlex.split(seg))
        except ValueError:
            out.append(seg.split())
    return out


def locate_call(name, inp):
    """(shape, paths) of a grep call that prints line numbers, (None, None) when it prints none. The
    shape is "Grep tool" or "Bash rg" (the first numbered grep head); the paths are the Grep tool's
    `path` in content mode, or for a Bash grep or rg with -n, or rgs, the words after the pattern, read only
    up to a heredoc, whose body is text."""
    if name == "Grep":
        numbered = inp.get("output_mode") == "content" and inp.get("-n", True) is not False
        return ("Grep tool", [inp.get("path") or ""]) if numbered else (None, None)
    if name != "Bash":
        return None, None
    cmd, paths, found, shape = inp.get("command") or "", [], False, None
    for line in cmd.splitlines():
        for words in shell_commands(line.strip()):
            w = seg_words(words)
            head = os.path.basename(w[0]) if w else ""
            if head not in LOCATE_HEADS:
                continue
            values = LOCATE_VALUE_FLAGS | (RG_VALUE_FLAGS if head in ("rg", "rgs") else set())
            pos, skip, explicit, numbered = [], False, False, head in ("ag", "rgs")
            for x in w[1:]:
                if skip:
                    skip = False
                elif x in values:
                    skip, explicit = True, explicit or x in ("-e", "--regexp", "-f", "--file")
                elif x.startswith("-"):
                    numbered = numbered or bool(NUMBERED_FLAG.match(x))
                elif not REDIRECT.match(x):
                    pos.append(x)
            if numbered:
                found, shape = True, shape or f"Bash {head}"
                paths += pos if explicit else pos[1:]
        if HEREDOC_RE.search(line):
            break
    return (shape, paths) if found else (None, None)


def same_file(p, printed):
    """True when a path a grep printed or was given names the absolute read path p."""
    printed = printed.rstrip("/")
    while printed.startswith("./"):
        printed = printed[2:]
    return bool(printed) and (p == printed or p.endswith("/" + printed))


def located_by(p, lo, hi, recent, seg, i, since):
    """The shape of the call (locate_call's, "Bash rg") when a grep in an earlier response of this stretch, after the last write to p (index
    since), printed a numbered hit in p (a `path:N:` line, or an `N:` line from a grep that named
    p as its one path) and the read's lines lo..hi all sit within LOCATE_CONTEXT of one hit; else None."""
    if hi is None:
        return None
    hit = re.compile(r"(?m)^(\S*?" + re.escape(os.path.basename(p)) + r")[:-](\d+)[:-]")
    for s, ri, paths, text, shape in recent:
        if s != seg or ri >= i or ri <= since or paths is None:
            continue
        lines = [int(n) for f, n in hit.findall(text) if same_file(p, f)]
        if len(paths) == 1 and same_file(p, paths[0]):
            lines += [int(n) for n in NUMBERED_LINE.findall(text)]
        if any(n - LOCATE_CONTEXT <= lo and hi <= n + LOCATE_CONTEXT for n in lines):
            return shape
    return None


def _recent_entry(r, i, name, inp, text):
    """What the read-discipline window keeps of one call: (seg, response index, the paths a numbered
    grep named or None, its result's head, the grep's shape), the tuple located_by reads."""
    shape, paths = locate_call(name, inp)
    return r["seg"], i, paths, text[:LOCATE_TEXT], shape


LOCATE_TAIL = 4 << 20  # transcript bytes locate_pair and reread_pair read: LOCATE_WINDOW calls back, large results included


@functools.lru_cache(maxsize=1)
def _tail_calls(transcript):
    """(resps, results) of the transcript's last LOCATE_TAIL bytes, so a pair older than that is missed.
    Kept for the one call the hook asks both pair tests about, so the tail is parsed once."""
    with open(transcript, "rb") as f:
        size = f.seek(0, os.SEEK_END)
        f.seek(max(0, size - LOCATE_TAIL))
        lines = f.read().decode(errors="replace").split("\n")[1 if size > LOCATE_TAIL else 0:]  # \n only, as a file reads
    return _scan_transcript(Path(transcript), set(), lines)[:2]


def forget_written(spans, written, i, name, inp, cwd):
    """A call's writes: drop the spans of each file it wrote and stamp it written at response i; a run
    that is not read-only can rewrite any generated file, so it drops every non-code span (code changes by edit)."""
    for p in write_paths(name, inp, cwd):
        spans.pop(p, None)
        written[p] = i
    if name == "Bash" and not readonly_call(name, inp):
        for p in [p for p in spans if path_class(p) != "code"]:
            del spans[p]


def reread_of(spans, p, lo, hi, seg):
    """The earlier (seg, lo, hi, call) span of p in stretch seg whose lines a read of lo..hi repeats, the
    rule `reread_same_lines` counts; else None. Logs, data and /tmp grow, so they never repeat."""
    if path_class(p) in VOLATILE or p.startswith("/tmp/"):
        return None
    return next((s for s in spans.get(p, ()) if s[0] == seg and repeats_lines(lo, hi, s[1], s[2])), None)


def locate_pair(transcript, tool_use_id, name, inp, cwd):
    """For locate-read-nudge.py while call tool_use_id runs: the path it reads that an earlier grep
    located, by the rule `locate_then_read` counts (located_by over the same LOCATE_WINDOW calls and
    writes), or None. Reads only the transcript's last LOCATE_TAIL bytes."""
    spans = [s for s in read_spans(name, inp, cwd) if s[2] is not None]
    if not spans or not tool_use_id:
        return None
    resps, results = _tail_calls(transcript)
    recent, written = deque(maxlen=LOCATE_WINDOW), {}
    for i, r in enumerate(resps):
        for tid, n, x in r["calls"]:
            if tid == tool_use_id:
                return next((p for p, lo, hi in spans
                             if located_by(p, lo, hi, recent, r["seg"], i, written.get(p, -1))), None)
            for p in write_paths(n, x, r["cwd"]):
                written[p] = i
            recent.append(_recent_entry(r, i, n, x, results.get(tid, ("", False))[0]))
    return None


def reread_pair(transcript, tool_use_id, name, inp, cwd):
    """For locate-read-nudge.py while call tool_use_id runs: (path, earlier span) when it prints lines
    an earlier call printed in this stretch with no write between, by the rule `reread_same_lines`
    counts (reread_of over the spans forget_written keeps); the span is (seg, lo, hi, (tool, input)). Else
    None. Reads only the transcript's last LOCATE_TAIL bytes, so an earlier print older than that is missed."""
    if not tool_use_id or not read_spans(name, inp, cwd):
        return None
    resps, results = _tail_calls(transcript)
    spans = {}
    for i, r in enumerate(resps):
        for tid, n, x in r["calls"]:
            forget_written(spans, {}, i, n, x, r["cwd"])
            if tid == tool_use_id:
                return next(((p, s) for p, lo, hi in read_spans(n, x, r["cwd"])
                             for s in [reread_of(spans, p, lo, hi, r["seg"])] if s), None)
            for p, lo, hi in ([] if results.get(tid, ("", False))[1] else read_spans(n, x, r["cwd"])):
                spans.setdefault(p, []).append((r["seg"], lo, hi, (n, x)))
    return None


def _task_notice(line, seg, n_resps, notified, noticed, reports):
    """Record a task-notification line: when a task finished, its first notice, an Agent's report."""
    rec = parse_line(line)
    body = json.dumps(rec.get("message") or rec.get("content") or "") if rec else ""
    m = TASK_DONE.search(body)
    if m and rec.get("timestamp"):
        notified.setdefault(m.group(1), (str(rec.get("timestamp") or ""), n_resps))
    t = TASK_ID.search(body)
    if t:
        noticed.setdefault(t.group(1), n_resps)
    if "<summary>Agent " in body:
        reports.append((n_resps, seg, body[:50000]))


def _take_results(msg, results):
    """Collect a user line's tool results into results: tool_use_id -> (text, is_error)."""
    for b in msg.get("content") or [] if isinstance(msg.get("content"), list) else []:
        if isinstance(b, dict) and b.get("type") == "tool_result":
            results[b.get("tool_use_id")] = (result_text(b), bool(b.get("is_error")))


def _take_response(rec, msg, seg, seen_msgs, by_mid, resps, skill):
    """Add an assistant line to its response in resps (streamed chunks share a message id); the
    response carries the skill that was active when it began."""
    mid = msg.get("id")
    if not mid or (mid in seen_msgs and mid not in by_mid):
        return
    r = by_mid.get(mid)
    if r is None:
        seen_msgs.add(mid)
        u = msg.get("usage") or {}
        r = by_mid[mid] = {"ts": str(rec.get("timestamp") or ""), "seg": seg, "calls": [], "cwd": rec.get("cwd"),
                           "ctx": sum(int(u.get(f) or 0) for f in USAGE_FIELDS[:3]), "skill": skill}
        resps.append(r)
    for b in msg.get("content") or []:
        if isinstance(b, dict) and b.get("type") == "tool_use":
            r["calls"].append((b.get("id"), b.get("name") or "?", b.get("input") or {}))


def _scan_transcript(path, seen_msgs, lines=None):
    """Read one transcript, or lines of it -> (resps, results, entry, prompt, project, notified, noticed, reports, nudged)."""
    resps, results, seg, entry, prompt, project = [], {}, 0, None, None, None
    skill = None  # the skill span open: a Skill call or a loaded body opens one, a typed prompt closes it
    opened = {}  # Skill tool_use id -> the span it replaced, restored when the call fails
    spans = lines is None  # locate_pair (the nudge hook) needs no skill, and must not load the prompt classifier
    by_mid, notified, noticed = {}, {}, {}  # noticed: task id -> index of the first response after its notice
    reports = []  # (index of the first response after it, seg, text): a background Agent's report
    nudged = set()  # tool_use ids locate-read-nudge fired on
    for line in path.open(errors="replace") if lines is None else lines:
        fired = nudge_fire(line)
        if fired:
            nudged.add(fired)
            continue
        if '"compact_boundary"' in line:
            seg += 1
            continue
        if "<task-notification>" in line and '"tool_result"' not in line:
            _task_notice(line, seg, len(resps), notified, noticed, reports)
            continue
        if '"type":"assistant"' not in line and '"type":"user"' not in line:
            continue
        rec = parse_line(line)
        if not rec:
            continue
        if project is None and rec.get("cwd"):
            project = stats_repo(project_of(rec, path))
        msg = rec.get("message") or {}
        if rec.get("type") == "user":
            if prompt is None and not rec.get("isMeta"):
                entry, prompt = rec.get("entrypoint"), user_text(rec) or None
            _take_results(msg, results)
            for tid, prev in list(opened.items()):
                if tid in results:
                    del opened[tid]
                    skill = prev if results[tid][1] else skill
            text = user_text(rec) if spans else None
            if text is not None:
                body = BODY_RE.match(text)
                if body:
                    skill = body.group(1).rstrip("/").rsplit("/", 1)[-1]
                elif "subagents" not in path.parts and human_prompt(rec, text):
                    skill = None
        elif rec.get("type") == "assistant":
            _take_response(rec, msg, seg, seen_msgs, by_mid, resps, skill)
            for b in msg.get("content") or [] if spans else []:
                if isinstance(b, dict) and b.get("type") == "tool_use" and b.get("name") == "Skill" \
                        and (b.get("input") or {}).get("skill"):
                    opened[b.get("id")] = skill
                    skill = str(b["input"]["skill"]).lstrip("/").rsplit(":", 1)[-1]
    return resps, results, entry, prompt, project, notified, noticed, reports, nudged


def _repeat_prior(w, r, name, inp):
    """The (seg, edits) a Bash, Read, Grep or Glob call with this exact input last ran at; records this one."""
    key = None
    if name == "Bash":
        key = ("Bash", inp.get("command"))
    elif name == "Read":
        key = ("Read", inp.get("file_path"), inp.get("offset"), inp.get("limit"))
    elif name in ("Grep", "Glob"):
        key = (name, json.dumps(inp, sort_keys=True))
    prior = w.repeats.get(key) if key else None
    if key:
        w.repeats[key] = (r["seg"], w.edits)
    return prior


def _emit_causes(w, r, measure, ctx, p, name, inp, located):
    """One cause row per dimension of a located read or a re-read: what located it, what read it,
    the file's class, the skill active then."""
    keys = {"kind": w.kind, "located_by": located, "read_shape": read_shape(name, inp, p), "file_class": file_class(p),
            "skill": r.get("skill") or NO_SKILL}
    for dim in CAUSE_DIMS[measure]:
        w.emit("cause", w.project, measure, dim, keys[dim], ctx)


def repeats_lines(lo, hi, l, h):
    """Whether a read of lo..hi repeats lines an earlier read of l..h printed (hi, h None: to the end): more
    than the one line two pages share (sed -n 1,40p, then 40,80p), or a read that printed nothing new."""
    hi, h = math.inf if hi is None else hi, math.inf if h is None else h
    shared = min(hi, h) - max(lo, l) + 1
    return shared > 1 or shared == 1 and l <= lo and hi <= h


def _walk_reads(w, r, i, win, tid, name, inp, nctx, err):
    """Track the spans a call read and, in the window, emit the read-discipline counts they price."""
    emit, kind, project = w.emit, w.kind, w.project
    first = len(w.pairs)
    for p, lo, hi in ([] if err else read_spans(name, inp, r["cwd"])):
        again = reread_of(w.spans, p, lo, hi, r["seg"]) is not None
        found = located_by(p, lo, hi, w.recent, r["seg"], i, w.written.get(p, -1))
        segs = {s[0] for s in w.spans.get(p, ())}
        fresh = r["seg"] not in segs  # first read of p in this stretch
        tail = "/".join(p.split("/")[-2:])
        w.spans.setdefault(p, []).append((r["seg"], lo, hi, None))
        w.pairs.append(bool(found))
        if win:
            emit("n", kind, project, "reads", 1, nctx)
            if found:  # priced as the read's own response, the one a single call would have saved
                emit("n", kind, project, "locate_then_read", 1, r["ctx"])
                _emit_causes(w, r, "locate_then_read", r["ctx"], p, name, inp, found)
                if tid not in w.nudged:  # the hook was off, not yet shipped, missed the pair or failed open
                    emit("n", kind, project, "locate_unnudged", 1, r["ctx"])
            if again:
                emit("n", kind, project, "reread_same_lines", 1, nctx)
                _emit_causes(w, r, "reread_same_lines", nctx, p, name, inp, None)
                if tid not in w.nudged:  # as locate_unnudged: the hook off, not yet shipped, missed or failed open
                    emit("n", kind, project, "reread_unnudged", 1, nctx)
            if fresh and any(s < r["seg"] for s in segs):
                emit("n", kind, project, "read_after_compaction", 1, nctx)
            if fresh and any(s == r["seg"] and tail in t for s, t in w.agent_texts):
                emit("n", kind, project, "read_after_subagent", 1, nctx)
            if RULE_DOC.search(p):
                emit("n", kind, project, "read_rule_doc", 1, nctx)
            w.hot[p] = w.hot.get(p, 0) + nctx
    if win and tid in w.nudged:
        emit("n", kind, project, "nudge_fires", 1, nctx)
        if len(w.pairs) > first:  # a fire on a call this walk reads no span of has no place among the reads
            w.fires.append((first, len(w.pairs)))


def _emit_nudge_effect(w):
    """Per nudge fire, the located reads among the NUDGE_SPAN reads before the fired call and the
    NUDGE_SPAN after it in the same transcript, so the before and after pair rates compare."""
    for first, end in w.fires:
        for side, span in (("before", w.pairs[max(0, first - NUDGE_SPAN):first]), ("after", w.pairs[end:end + NUDGE_SPAN])):
            w.emit("n", w.kind, w.project, f"nudge_{side}_reads", len(span), 0)
            w.emit("n", w.kind, w.project, f"nudge_{side}_pairs", sum(span), 0)


def _emit_background(w, r, i, call, nctx, head, later):
    """Emit the background-run groups of one call: started runs, their waits, polls and wait loops."""
    emit = w.emit
    tid, name, inp, text, err = call
    # A call a guard denied never ran: it started nothing, polled nothing and read nothing.
    denied = GUARD_DENY.match(text) if err else None
    if name == "Bash" and inp.get("run_in_background") and not denied:
        emit("group", "background", "started", 1, 0, nctx)
        done = w.notified.get(tid)
        if done:
            secs = (datetime.fromisoformat(done[0].replace("Z", "+00:00"))
                    - datetime.fromisoformat(r["ts"].replace("Z", "+00:00"))).total_seconds()
            busy = done[1] - i - 2  # responses beyond the start's ack
            wake = w.resps[done[1]]["ctx"] if done[1] < len(w.resps) else 0
            band = "under 2m" if secs < 120 else "2-10m" if secs < 600 else "over 10m"
            state = "worked meanwhile" if busy > 0 else "idle"
            emit("group", "bg_wait", f"{band}, {state}", 1, 0, wake + nctx)
            if band != "over 10m" and busy <= 0:
                emit("group", "bg_short_idle", head, 1, 0, wake + nctx)
        else:
            emit("group", "bg_wait", "no notification", 1, 0, nctx)
    elif name == "Bash" and "moved to the background" in text[:400]:
        emit("group", "background", "timed out into background", 1, 0, nctx)
    cmd = str(inp.get("command") or inp.get("file_path") or "")
    out = BG_OUTPUT.search(cmd)
    if denied:
        guard = denied.group(1) or "an unnamed guard"
        if out or guard == "block-poll":
            emit("group", "background", f"denied by {guard}", 1, 0, nctx)
    elif out:
        # Before its notice a read is polling a run still going; after it, the read is how
        # the session sees the output, which the notice does not carry.
        n = w.noticed.get(out.group(1))
        when = "after its notice" if n is not None and n <= i else "before its notice"
        emit("group", "background", f"read task output {when}", 1, len(text) * later, nctx)
    elif name == "Bash" and re.search(r"\bsleep\b", cmd) and wait_loop(cmd):
        # In the background a loop wakes the session once; in the foreground it holds the turn.
        key = "background wait loop" if inp.get("run_in_background") else "sleep or until loop"
        emit("group", "background", key, 1, len(text) * later, nctx)
    elif name in ("Monitor", "TaskOutput"):
        emit("group", "background", name, 1, 0, nctx)


def _emit_call(w, r, i, nxt, later, call, ro, prior, nctx):
    """Emit what one in-window call cost: its result, repeats, failures, Agent and background use."""
    emit, kind, project = w.emit, w.kind, w.project
    tid, name, inp, text, err = call
    head = bash_head(inp.get("command") or "") if name == "Bash" else name
    emit("tool", name, len(text), len(text) * later, nctx)
    emit("n", kind, project, "calls", 1, nctx)
    if name.startswith("mcp__"):
        emit("group", "mcp", name.split("__")[1], 1, len(text) * later, nctx)
    if prior and prior[0] == r["seg"] and ro:
        emit("n", kind, project, "repeat_calls", 1, nctx)
        emit("group", "repeat", head, 1, len(text) * later, nctx)
        if prior[1] == w.edits:
            emit("n", kind, project, "repeat_unchanged", 1, nctx)
    if err:
        fc = fail_class(text)
        emit("n", kind, project, "failed", 1, nctx)
        emit("group", "fail", fc, 1, len(text) * later, nctx)
        deny = GUARD_DENY.match(text)
        if deny:
            emit("guard", kind, project, deny.group(1) or "an unnamed guard", w.sid, nctx)
        emit("group", "fail_tool", "__".join(name.split("__")[:2]) if name.startswith("mcp__") else name, 1, len(text) * later, nctx)
        masked = re.sub(r"\d+", "N", re.sub(r"^Exit code \d+\s*", "", text)[:56]).replace("\n", " ")
        emit("group", "fail_text", f"{fc}: {head}: {masked}", 1, 0, nctx)
        if nxt and any(n == name for _, n, _ in nxt["calls"]):
            same = any(n == name and x == inp for _, n, x in nxt["calls"])
            emit("group", "retry", "same input" if same else "changed input", 1, 0, nctx)
    if name == "ToolSearch":
        emit("n", kind, project, "toolsearch", 1, nctx)
    if name == "Agent":
        emit("group", "agent", inp.get("subagent_type") or "general-purpose", 1,
             len(text) * later, nctx)
    _emit_background(w, r, i, call, nctx, head, later)


def _walk_call(w, r, i, nxt, later, win, call):
    """Walk one tool call: update the repeat, write and read state, emit its cost in the window -> whether it was read-only."""
    tid, name, inp = call
    text, err = w.results.get(tid, ("", False))
    ro = readonly_call(name, inp)
    w.seen_words.update(WORD.findall(json.dumps(inp)))
    prior = _repeat_prior(w, r, name, inp)
    nctx = nxt["ctx"] if nxt else 0
    forget_written(w.spans, w.written, i, name, inp, r["cwd"])
    _walk_reads(w, r, i, win, tid, name, inp, nctx, err)
    w.recent.append(_recent_entry(r, i, name, inp, text))
    if name == "Agent" and text:
        w.agent_texts.append((r["seg"], text[:50000]))
    if win:
        _emit_call(w, r, i, nxt, later, (tid, name, inp, text, err), ro, prior, nctx)
        w.hub = w.hub or (not err and hub_open(name, inp, r["cwd"]))
    return ro


def _emit_serial(w, nxt, r):
    """Emit the serial_batchable count and group when this response and the next could have been one."""
    # Serial: this response and the next were read-only, none of this one's calls failed and
    # the next used nothing new from their results, so one response could have carried both.
    # An upper bound: a model can pick its next look from a result without quoting it.
    results = w.results
    if nxt and r["calls"] and nxt["calls"] \
            and all(readonly_call(n, x) for _, n, x in r["calls"] + nxt["calls"]) \
            and not any(results.get(t, ("", False))[1] for t, _, _ in r["calls"]):
        shown = " ".join(results.get(t, ("", False))[0] for t, _, _ in r["calls"])
        words = {w_ for _, _, x in nxt["calls"] for w_ in WORD.findall(json.dumps(x))} - w.seen_words
        if not any(x in shown for x in words):
            w.emit("n", w.kind, w.project, "serial_batchable", 1, nxt["ctx"])
            w.emit("group", "serial", bash_head(nxt["calls"][0][2].get("command") or "")
                   if nxt["calls"][0][1] == "Bash" else nxt["calls"][0][1], 1, 0, nxt["ctx"])


def tool_calls_file(path, since, until, seen_msgs, emit):
    """Stream one transcript into responses and results, then emit('stat', key, n) per measure."""
    resps, results, entry, prompt, project, notified, noticed, reports, nudged = _scan_transcript(path, seen_msgs)
    kind = session_kind(path, entry, prompt)
    project = project or "?"
    emit("session", kind, project)
    w = SimpleNamespace(
        emit=emit, kind=kind, project=project, sid=str(path), resps=resps, results=results, notified=notified, noticed=noticed,
        seen_words=set(), repeats={}, edits=0,
        spans={}, recent=deque(maxlen=LOCATE_WINDOW), hot={},  # read discipline: path -> [(seg, lo, hi, call)]
        written={},  # path -> the response index of its last write, older grep hits are stale
        nudged=nudged, pairs=[], fires=[],  # pairs: per read in order, whether it was located; fires: (first, end) in pairs
        agent_texts=[],  # (seg, report): what an Agent handed back, for reads that re-check it
        hub=False)  # opened a knowledge hub page in the window
    last_in_seg = {}
    for i, r in enumerate(resps):
        last_in_seg[r["seg"]] = i
    for i, r in enumerate(resps):
        while reports and reports[0][0] <= i:
            w.agent_texts.append(reports.pop(0)[1:])
        nxt = resps[i + 1] if i + 1 < len(resps) and resps[i + 1]["seg"] == r["seg"] else None
        later = last_in_seg[r["seg"]] - i
        win = since <= r["ts"] < until
        if win:
            emit("n", kind, project, "responses", 1, r["ctx"])
            if r["calls"]:
                emit("n", kind, project, "tool_responses", 1, r["ctx"])
            if len(r["calls"]) > 1:
                emit("n", kind, project, "parallel_responses", 1, r["ctx"])
        mutated = False
        for call in r["calls"]:
            ro = _walk_call(w, r, i, nxt, later, win, call)
            mutated = mutated or not ro
        if win:
            _emit_serial(w, nxt, r)
        w.edits += mutated
    _emit_nudge_effect(w)
    if kind in WORK_KINDS and any(since <= r["ts"] < until for r in resps):
        emit("n", kind, project, "work_sessions", 1, 0)
        if w.hub:
            emit("n", kind, project, "hub_open_sessions", 1, 0)
    for p, ctx in w.hot.items():  # one per session, so a target's calls are the sessions that read it
        emit("group", "hot_target", p.replace(str(HOME), "~", 1), 1, 0, ctx)


def add_guard(guards, kind, guard, sid, ctx):
    """Count one guard denial under its session kind and under all: calls, the sessions it denied in, ctx after."""
    for k in (f"kind:{kind}", "all"):
        g = guards.setdefault(k, {}).setdefault(guard, {"key": guard, "denials": 0, "sessions": set(), "ctx": 0})
        g["denials"] += 1
        g["sessions"].add(sid)
        g["ctx"] += ctx


def guard_report(guards, top):
    """Each kind's denials, distinct sessions and per-guard rows (most denials first) -> the JSON `guards` block."""
    return {k: {"denials": sum(g["denials"] for g in v.values()),
                "sessions": len(set().union(*(g["sessions"] for g in v.values()))),
                "rows": sorted(({**g, "sessions": len(g["sessions"])} for g in v.values()),
                               key=lambda g: (-g["denials"], g["key"]))[:top or None]}
            for k, v in guards.items()}


def cause_report(causes, top):
    """Each measure's total and, per dimension, the rows most calls first, each with its share of
    the total (calls) and of its ctx -> the JSON `causes` block."""
    out = {}
    for measure, dims in causes.items():
        total = {d: sum(r["calls"] for r in rows.values()) for d, rows in dims.items()}
        tctx = {d: sum(r["ctx"] for r in rows.values()) for d, rows in dims.items()}
        out[measure] = {"total": max(total.values()), "by": {
            d: [{**r, "share": round(r["calls"] / total[d], 3), "ctx_share": round(r["ctx"] / max(tctx[d], 1), 3)}
                for r in sorted(rows.values(), key=lambda r: (-r["calls"], -r["ctx"], r["key"]))[:top or None]]
            for d, rows in dims.items()}}
    return out


def read_summary(al):
    """The text report's read lines from the all bucket: located and re-read shares, read triggers, and
    the locate-read-nudge line (fires, located reads it missed, the located share before and after a fire)."""
    reads = al.get("reads", 0)
    share = {k: 100 * al.get(k, 0) / max(reads, 1) for k in ("locate_then_read", "reread_same_lines", "read_after_compaction",
                                                              "read_after_subagent", "read_rule_doc")}
    rate = {side: f"{100 * al[f'nudge_{side}_pairs'] / al[f'nudge_{side}_reads']:.1f}%" if al.get(f"nudge_{side}_reads") else "n/a"
            for side in ("before", "after")}
    return (f"  {reads:,} file reads: {share['locate_then_read']:.1f}% read lines near a numbered hit an earlier grep printed "
            f"(one rgs call could do both), {share['reread_same_lines']:.1f}% read lines already read with no write between\n"
            f"  read triggers: {share['read_after_compaction']:.1f}% first re-read after a compaction, "
            f"{share['read_after_subagent']:.1f}% a file an Agent report named, {share['read_rule_doc']:.1f}% a doc a rule says to read\n"
            f"  locate-read-nudge: {al.get('nudge_fires', 0):,} fires; {al.get('locate_unnudged', 0):,} of "
            f"{al.get('locate_then_read', 0):,} located reads drew none (hook off, not shipped yet, or missed); located share of the "
            f"{NUDGE_SPAN} reads before a fire {rate['before']}, of the {NUDGE_SPAN} after {rate['after']}; "
            f"{al.get('reread_unnudged', 0):,} of {al.get('reread_same_lines', 0):,} re-reads drew none\n")


def kind_rate(buckets, dim, row):
    """For a row of the kind cut, its located reads per read of that kind; else nothing."""
    b = buckets.get(f"kind:{row['key']}", {}) if dim == "kind" else {}
    return f", {row['calls'] / max(b.get('reads', 0), 1):.3f} located per read of its {b.get('reads', 0):,}" if b else ""


def print_tool_calls(a, out):
    """Print the text report of `tool-calls` from its JSON result -> exit code."""
    buckets, sessions = out["buckets"], out["sessions"]
    al = buckets.get("all", {})
    resp, ctx = al.get("responses", 0), al.get("responses_ctx", 0)
    print(c(BOLD, f"since {out['since']}: {sessions.get('all', 0):,} sessions, {resp:,} responses, "
                  f"{al.get('calls', 0):,} tool calls"))
    print(f"  {ctx // max(resp, 1):,} context tokens per response, {ctx:,} in all; "
          f"{100 * al.get('parallel_responses', 0) / max(al.get('tool_responses', 0), 1):.1f}% of "
          f"tool responses carried more than one call")
    print(read_summary(al))
    head = f"  {'sessions':>8} {'responses':>9} {'calls':>8} {'ctx/resp':>8} {'parallel':>8} {'serial':>7} {'failed':>7} {'repeat':>6} {'search':>6}  bucket"
    print(c(DIM, head))
    rows = sorted((k for k in buckets if k != "all"), key=lambda k: (k[0] != "k", -buckets[k].get("responses_ctx", 0)))
    for k in [x for x in rows if x.startswith("kind:")] + [x for x in rows if x.startswith("project:")][:a.top or None]:
        b = buckets[k]
        print(f"  {sessions.get(k, 0):>8,} {b.get('responses', 0):>9,} {b.get('calls', 0):>8,} "
              f"{b.get('responses_ctx', 0) // max(b.get('responses', 0), 1):>8,} {b.get('parallel_responses', 0):>8,} "
              f"{b.get('serial_batchable', 0):>7,} {b.get('failed', 0):>7,} {b.get('repeat_calls', 0):>6,} "
              f"{b.get('toolsearch', 0):>6,}  {k}")
    print(c(DIM, f"\n  {'calls':>8} {'ctx tokens':>14} {'carried~tok':>12}  tool, by the response after it"))
    for t in out["tools"]:
        print(f"  {t['calls']:>8,} {t['next_ctx']:>14,} {t['carried'] // 4:>12,}  {t['key']}")
    titles = (("serial", "serial reads one response could have carried (upper bound), by the later call"),
              ("repeat", "exact repeats in one stretch, by call"), ("fail", "failed calls, by class"),
              ("fail_tool", "failed calls, by tool (MCP by server)"),
              ("fail_text", "failed calls, by message"), ("retry", "the response after a failure"),
              ("background", "background shells and how they are waited on"),
              ("bg_wait", "background shells by run time; ctx is the start ack plus the wake"),
              ("bg_short_idle", "background runs under 10m with nothing else done, by command"),
              ("agent", "Agent spawns; carried is the parent's cost of the report"),
              ("mcp", "MCP calls by server"),
              ("hot_target", "files by the responses their reads caused; calls are the sessions that read each"))
    for g, title in titles:
        if out["groups"].get(g):
            print(c(DIM, f"\n  {'calls':>8} {'ctx tokens':>14} {'carried~tok':>12}  {title}"))
            for r in out["groups"][g]:
                print(f"  {r['calls']:>8,} {r['ctx']:>14,} {r['carried'] // 4:>12,}  {r['key']}")
    for measure, title in (("locate_then_read", "located reads"), ("reread_same_lines", "re-reads")):
        for dim, rows in out["causes"].get(measure, {}).get("by", {}).items():
            print(c(DIM, f"\n  {'calls':>8} {'share':>6} {'ctx tokens':>14}  {title} of {out['causes'][measure]['total']:,}, by {dim.replace('_', ' ')}"))
            for r in rows:
                print(f"  {r['calls']:>8,} {100 * r['share']:>5.1f}% {r['ctx']:>14,}  {r['key']}{kind_rate(buckets, dim, r)}")
    gd = out["guards"].get("kind:hand")
    if gd:
        print(c(DIM, f"\n  {'denials':>8} {'sessions':>8} {'ctx tokens':>14}  hook denials in hand sessions: "
                     f"{gd['denials']:,} in {gd['sessions']:,} sessions, by guard"))
        for g in gd["rows"]:
            print(f"  {g['denials']:>8,} {g['sessions']:>8,} {g['ctx']:>14,}  {g['key']}")
    return 0


def cmd_tool_calls(a):
    since = window_bound(a.since or days_ago(a.days))
    until = window_bound(a.until)[0] if a.until else "9999"
    buckets, groups, tools, sessions, guards, causes = {}, {}, {}, {}, {}, {}

    def emit(what, *v):
        if what == "session":
            if not a.project or a.project in v[1]:
                for k in (f"kind:{v[0]}", f"project:{v[1]}", "all"):
                    sessions[k] = sessions.get(k, 0) + 1
        elif what == "n":
            kind, project, field, n, ctx = v
            if a.project and a.project not in project:
                return
            for k in (f"kind:{kind}", f"project:{project}", "all"):
                b = buckets.setdefault(k, {})
                b[field] = b.get(field, 0) + n
                b[field + "_ctx"] = b.get(field + "_ctx", 0) + ctx
        elif what == "guard":
            if not a.project or a.project in v[1]:
                add_guard(guards, v[0], *v[2:])
        elif what == "cause":
            project, measure, dim, key, ctx = v
            if not a.project or a.project in project:
                row = causes.setdefault(measure, {}).setdefault(dim, {}).setdefault(key, {"key": key, "calls": 0, "ctx": 0})
                row["calls"] += 1
                row["ctx"] += ctx
        elif what == "tool":
            name, chars, carried, nctx = v
            t = tools.setdefault(name, {"key": name, "calls": 0, "chars": 0, "carried": 0, "next_ctx": 0})
            t["calls"] += 1
            t["chars"] += chars
            t["carried"] += carried
            t["next_ctx"] += nctx
        else:
            group, key, n, carried, ctx = v
            g = groups.setdefault(group, {}).setdefault(key, {"key": key, "calls": 0, "carried": 0, "ctx": 0})
            g["calls"] += n
            g["carried"] += carried
            g["ctx"] += ctx

    seen, seen_msgs = set(), set()
    for f in iter_files():
        try:
            real = f.resolve()
            if real in seen or real.stat().st_mtime < since[1]:
                continue
        except OSError:
            continue
        seen.add(real)
        tool_calls_file(real, since[0], until, seen_msgs, emit)
    out = {"since": since[0], "until": a.until and until, "sessions": sessions, "buckets": buckets, "guards": guard_report(guards, a.top),
           "causes": cause_report(causes, a.top),
           "tools": sorted(tools.values(), key=lambda t: -t["next_ctx"])[:a.top or None],
           "groups": {g: sorted(v.values(), key=lambda r: -r["ctx"])[:a.top or None]
                      for g, v in groups.items()}}
    if a.json:
        print(json.dumps(out, indent=1))
        return 0
    return print_tool_calls(a, out)
