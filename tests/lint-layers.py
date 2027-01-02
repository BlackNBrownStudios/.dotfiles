#!/usr/bin/env python3
"""A fleet tool's Rust imports no tool in a higher layer, runs no fleet tool's binary and sources no bash lib, and
fleet and fleet-base run no program for what std and their own modules do: tests/lint.sh rule 18.

The layers are .config/shape-grow/coupling.conf's (stores < actors < observers). A tool's Rust is the module its `module <tool> <dir>...` line names under .local/src/fleet/src/
(`<dir>/` and `<dir>.rs`), its test code left out (a `#[cfg(test)] mod` block or file). Three edges are read:

- import: every `crate::<dir>` path in it, a `use` or an inline path, and each name in a `crate::{...}` group, that
  names another tool's module. One of a tool in the same layer or one below passes; one up a layer fails, unless an
  `upward <from> <to> <max> <row>` line covers the pair and the pair has at most <max> such paths.
- spawn: a string literal that is another layered tool's binary name where a program name goes: the argument of
  `Command::new(`, the first word of an argv array (`["agent-queue", ...]`) or a `.join(` onto a bin dir, or the
  first word (past a `timeout <n>`) of a command default after its env name (`("BENCH_X_CMD", "agent-queue stats")`,
  `cmd_or("BENCH_X_CMD", "agent-queue")`); only a
  tool with a `module` line counts, as only those are built from the crate. Any direction fails: a tool in the crate calls the code, and up a layer it is the import
  above by another road. A `spawn <from> <to> <max> <row>` line holds the known ones.
- self: a call of `own_exe(` in a tool's module: the tool running its own binary, which an op or a function of the
  same crate answers without one. A `self <tool> <max> <row>` line holds the known ones, so a detached refresh or a
  child that must outlive its caller is a counted line, not a free call. A statement that turns the path into a
  sibling's (`with_file_name(`) names another binary and is no self run.
- sourced: a string literal that sources a file (`. "$1"`, `source ~/x.sh`, `. {lib};` in a `format!`) where a shell
  command starts (its start, a new line, after `;`, `&`, `|`, `{`, `(`, `then`, `do` or `else`): the Rust running a
  bash lib's function. A `sourced <tool> <max> <row>` line holds the known ones.

A fourth check reads every file of fleet and fleet-base, a tool's or not: a program IN_CRATE names (`sleep`, `date`, `uname`,
`hostname`, `jq`) where a program name goes fails, with the function to call instead. `jq` stays in the files JQ_DATA
names, whose filter is data written in jq's own language. Why: each run is an exec and a second reading of a time or a
record the crate already reads, and `date -d` is GNU's alone, so the mac-mini read no time at all (ar-11094).

A fifth check reads every top module of fleet (a dir or file under .local/src/fleet/src/, a tool's or not): two or more
that import each other in a circle fail, each edge of the circle named with its count and first site. Test code is left
out, and no conf line allows one. Why: a circle inside one layer passes the import check, and Cargo builds no crate
split out of one (ar-12927: queue, acct and 11 more, and bench with triage). A path through a function or `pub use` of lib.rs
(`crate::print_lines`) names no module, so an edge behind one is a known gap.

With --base <ref> the conf is the base's, which the head may only tighten (`stricter`), so a PR cannot loosen its own
check; a spawn or sourced line counts only once the base names its kind on a `ratchet` line. Why: once each tool is
its own crate (epic ar-10964) an import up a layer is a dependency cycle Cargo cannot build, and a spawn or a sourced
lib is the same coupling the crate check cannot see (plan are-we-positivel-all-glittery-sutherland).

Comments are blanked first (tests/rust_text.py), so a doc comment naming `crate::ask` or `agent-queue` is no edge. A
`super::` path that climbs out of its tool is not read: every cross-tool import in the crate today goes by `crate::`.
A tool name used as data (`tool == "agent-land"`) or passed in a later argv slot is not read as a spawn, nor is a
command line built at run time (`format!`) or a default with no `_CMD` env name before it: those are known gaps.

Usage: lint-layers.py [-C <dir>] [--base <ref>]   (prints file:line: text per edge over its cap, and each conf error;
       exit 1 when any)
       lint-layers.py --self-test   (the negative control: planted edges must fail, a clean tree pass)
"""
import os
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path[:0] = [HERE, os.path.join(HERE, '..', '.local', 'lib')]  # python3 -I drops the script dir
from rust_tests import CFG_TEST  # noqa: E402  (.local/lib/rust_tests.py)
from rust_text import rust_code, rust_strings  # noqa: E402  (tests/rust_text.py, beside this script)
from shape_conf import COUPLING_CONF, parse_coupling_conf  # noqa: E402

SRC = '.local/src/fleet/src'
BASE_SRC = '.local/src/fleet-base/src'  # what every tool's crate shares: no tool's module, so only program_runs reads it
PATH = re.compile(r'\bcrate\s*::\s*(\w+|\{)')


def group_names(code, start):
    """The first name of each top-level item of the `{...}` group that opens at code[start]."""
    depth, item, names = 0, '', []
    for c in code[start:]:
        if c == '{':
            depth += 1
            if depth == 1:
                continue
        elif c == '}':
            depth -= 1
            if depth == 0:
                break
        if depth == 1 and c == ',':
            names.append(item)
            item = ''
        else:
            item += c
    names.append(item)
    return [m.group(1) for s in names if (m := re.match(r'\s*(\w+)', s))]


def imports(code):
    """(line number, module name) per `crate::` path in the blanked code."""
    for m in PATH.finditer(code):
        line = code.count('\n', 0, m.start()) + 1
        if m.group(1) == '{':
            for name in group_names(code, m.end() - 1):
                yield line, name
        else:
            yield line, m.group(1)


# a program -> what the crate calls instead of it
IN_CRATE = {'sleep': 'std::thread::sleep', 'date': 'fleet_base::clock', 'uname': 'crate::hosts::host_name',
            'hostname': 'crate::hosts::host_name', 'jq': 'fleet_base::json'}
# a file under SRC that runs jq -> the data its filter is, so jq is the filter's own interpreter
JQ_DATA = {'runtypes/mod.rs': "a run type's item_match, from the profile",
           'runtypes/check.rs': "a run type's item_match, which the check compiles",
           'session_outcomes/reads/metrics.rs': "a lesson's sig regexes, which jq's test() reads",
           'session_outcomes/lessons/effect.rs': "a lesson's sig regex, which jq's test() reads",
           'dispatch/runend.rs': 'the .local/lib/*.jq files bash runs too',
           'forge_pr/view.rs': "the caller's filter on a Forgejo PR, as gh pr view -q reads it",
           'checks/provider_status/mod.rs': "a provider's relevance test, the roster's jq column"}
KEYS_AT = re.compile(r'\.(?:join\s*\(|(?:fields|dig)\s*\(\s*&\s*\[)$')  # a file's name, or the first key of a record
OWN_EXE = re.compile(r'\bown_exe\s*\(')  # the path of this tool's own binary: a spawn of itself
SPAWN_AT = re.compile(r'(?:Command\s*::\s*new\s*\(|\[|\.join\s*\()$')
# A `{}` operand counts only when a shell separator follows it: `". {age} ago"` is prose.
SOURCES = re.compile(r'(?:^|\\n|[\n;&|{(]|\b(?:then|do|else)\b)\s*(?:\.|source)\s+\\?["\']?'
                     r'(?:[$~/]|\{[^}]*\}\\?["\']?\s*(?:[;&|\n]|\\n))')
CMD_KEY = re.compile(r'"[A-Z][A-Z0-9_]*_CMD"\s*,\s*$')  # the default after an env name: ("X_CMD", "<cmd>")
TIMEOUT = re.compile(r'^timeout\s+\S+\s+')
BRACE = re.compile(r'[{}]')  # brace matching jumps brace to brace, not byte to byte (ar-12203)
# rust_tests' test cfgs as rust_code leaves them, the feature's name blanked: test_spans reads blanked code.
TEST_MOD = re.compile('(?:' + '|'.join(re.escape(rust_code(c)[0]) for c in CFG_TEST) + r')\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*([;{])')


def test_spans(code):
    """(start, end) of each `#[cfg(test)] mod x { ... }` block (or its `fixtures` form) in the blanked code, and the names of the
    `#[cfg(test)] mod x;` files it declares."""
    spans, files = [], set()
    for m in TEST_MOD.finditer(code):
        if m.group(2) == ';':
            files.add(m.group(1))
            continue
        depth, i = 0, len(code)
        for b in BRACE.finditer(code, m.end() - 1):
            depth += 1 if b.group() == '{' else -1
            if depth == 0:
                i = b.start()
                break
        spans.append((m.start(), i + 1))
    return spans, files


def edges(text, bins, me=None):
    """(kind, line number, target, code before it) per spawn of a binary in bins ({name: tool}) and per sourced lib in a tool file's
    non-test code; kind is 'spawn', 'sourced' or 'self', target the spawned tool or ''. With `me` (the file's own tool), a call of
    `own_exe(` is a 'self' edge of `me`: a tool that runs its own binary for what a function call answers."""
    code = rust_code(text)[0]
    spans, _ = test_spans(code)
    for m in OWN_EXE.finditer(code) if me else ():
        sibling = '.with_file_name(' in code[m.end():].split(';', 1)[0]
        if not sibling and not any(a <= m.start() < b for a, b in spans):
            yield 'self', code.count('\n', 0, m.start()) + 1, me, ''
    for at, body in rust_strings(text):
        if any(a <= at < b for a, b in spans):
            continue
        line = text.count('\n', 0, at) + 1
        first = (TIMEOUT.sub('', body).split() or [''])[0]
        if body in bins and SPAWN_AT.search(code[:at].rstrip()):
            yield 'spawn', line, bins[body], code[:at].rstrip()
        elif first in bins and CMD_KEY.search(text[max(0, at - 200):at]):
            yield 'spawn', line, bins[first], ''
        elif SOURCES.search(body):
            yield 'sourced', line, '', ''


def program_runs(root):
    """The problems as lines to print: each run of an IN_CRATE program in the non-test code of fleet and fleet-base."""
    files = tool_files(root, '') + tool_files(root, '', BASE_SRC)
    skip, problems = test_files(files), []
    for path in files:
        rel = os.path.relpath(path, os.path.join(root, SRC))
        bins = {p: p for p in IN_CRATE if p != 'jq' or rel not in JQ_DATA}
        if path in skip:
            continue
        with open(path, encoding='utf-8', errors='replace') as f:
            text = f.read()
        problems += [f'{os.path.relpath(path, root)}:{n}: runs {dst}: call {IN_CRATE[dst]}'
                     for kind, n, dst, before in edges(text, bins) if kind == 'spawn' and not KEYS_AT.search(before)]
    return problems


def module_imports(root):
    """{module: {imported module: [site]}} over fleet's top modules, test code left out."""
    files = tool_files(root, '')
    top = {path: os.path.relpath(path, os.path.join(root, SRC)).split(os.sep)[0].removesuffix('.rs') for path in files}
    for entry in ('lib', 'main', 'bin'):
        top = {path: mod for path, mod in top.items() if mod != entry}
    mods, skip, graph = set(top.values()), test_files(files), {}
    for path, mod in top.items():
        if path in skip:
            continue
        with open(path, encoding='utf-8', errors='replace') as f:
            text = f.read()
        code = rust_code(text)[0]
        lines = text.split('\n')
        tests = [(code.count('\n', 0, a) + 1, code.count('\n', 0, b) + 1) for a, b in test_spans(code)[0]]
        for n, name in imports(code):
            if name in mods and name != mod and not any(a <= n <= b for a, b in tests):
                graph.setdefault(mod, {}).setdefault(name, []).append(
                    f'{os.path.relpath(path, root)}:{n}: {lines[n - 1].strip()}')
    return graph


def module_circles(root):
    """The problems as lines to print: each set of top modules that reach each other, then each import between them."""
    graph = module_imports(root)

    def reach(start):
        seen, todo = set(), [start]
        while todo:
            new = set(graph.get(todo.pop(), ())) - seen
            seen |= new
            todo += new
        return seen
    reached = {mod: reach(mod) for mod in graph}
    circles = {tuple(sorted(m for m in reached[mod] if mod in reached.get(m, ()))) for mod in graph if mod in reached[mod]}
    problems = []
    for circle in sorted(circles):
        problems.append(f'{", ".join(circle)}: these modules import each other in a circle')
        problems += [f'  {src} -> {dst} ({len(sites)}): {sites[0]}' for src in circle
                     for dst, sites in sorted(graph[src].items()) if dst in circle]
    return problems


def tool_files(root, mod, src=SRC):
    """The .rs files of the module dir <mod>: `<mod>.rs` and everything under `<mod>/`, sorted; the crate's for ''."""
    base = os.path.join(root, src, mod).rstrip(os.sep)
    found = [base + '.rs'] if os.path.isfile(base + '.rs') else []
    for d, _, files in os.walk(base):
        found += [os.path.join(d, f) for f in files if f.endswith('.rs')]
    return sorted(found)


def test_files(files):
    """The files of a module that `#[cfg(test)] mod x;` declares: `x.rs` or `x/mod.rs` beside the declaring file
    (`mod.rs`) or in its own dir, and everything under such a dir."""
    tests = set()
    for path in files:
        with open(path, encoding='utf-8', errors='replace') as f:
            _, names = test_spans(rust_code(f.read())[0])
        here = os.path.dirname(path) if os.path.basename(path) in ('mod.rs', 'lib.rs') else path[:-3]
        for name in names:
            tests.update(p for p in files if p in (os.path.join(here, name + '.rs'), os.path.join(here, name, 'mod.rs'))
                         or p.startswith(os.path.join(here, name) + os.sep))
    return tests


def base_conf(root, base):
    """The base's parsed conf, or None when the base has no conf, a conf this reader refuses, or no module line yet."""
    try:
        text = subprocess.run(['git', '-C', root, 'show', f'{base}:{COUPLING_CONF}'], capture_output=True, text=True,
                              check=True).stdout
        conf = parse_coupling_conf(text)
    except (subprocess.CalledProcessError, ValueError):
        return None
    return conf if conf['module'] else None


def stricter(head, old):
    """The conf a change is checked against: the base's, which the head may only tighten, so a PR cannot loosen its
    own check. A tool keeps its base layer and modules (the head adds tools and modules the base lacks); an upward pair
    counts only when the base has it, at the smaller max, and at 0 when the head deleted its line. Spawn, sourced and self
    lines do the same once the base's `ratchet` line names their kind; before that (the PR that adds the kind) the
    head's lines hold."""
    if old is not None:
        old = {'spawn': {}, 'sourced': {}, 'self': {}, 'ratchet': set(), **old}
    if old is None:
        return head
    layer = {**head['layer'], **old['layer']}
    module = {t: sorted({*head['module'].get(t, []), *old['module'].get(t, [])}) for t in {**head['module'], **old['module']}}
    def tight(kind):
        return {key: (min(cap, head[kind].get(key, (0, row))[0]), row) for key, (cap, row) in old[kind].items()}
    held = {kind: tight(kind) if kind in old['ratchet'] else head[kind] for kind in ('spawn', 'sourced', 'self')}
    return {**head, 'layer': layer, 'module': module, 'upward': tight('upward'), **held,
            'ratchet': head['ratchet'] | old['ratchet']}


def upward_imports(root, base=None):
    """The problems as lines to print: each upward import over its cap, each conf error, each run
    of a program the crate replaces and each circle of modules."""
    try:
        with open(os.path.join(root, COUPLING_CONF)) as f:
            conf = parse_coupling_conf(f.read())
    except (OSError, ValueError) as e:
        return [f'{COUPLING_CONF}: {e}']
    conf = stricter(conf, base_conf(root, base) if base else None)
    layer, module = conf['layer'], conf['module']
    if not module:
        return [f'{COUPLING_CONF}: no module line, so no Rust is checked']
    tool_of = {mod: tool for tool, mods in module.items() for mod in mods}
    problems, sites = [], {}
    for src, mod in sorted((tool, mod) for mod, tool in tool_of.items()):
        files = tool_files(root, mod)
        if not files:
            problems.append(f'{COUPLING_CONF}: module {src} {mod}: no {SRC}/{mod}/ or {mod}.rs, so nothing of it is checked')
        bins = {t: t for t in module if t != src}
        skip = test_files(files)
        for path in files:
            with open(path, encoding='utf-8', errors='replace') as f:
                text = f.read()
            lines = text.split('\n')
            where = lambda n: f'{os.path.relpath(path, root)}:{n}: {lines[n - 1].strip()}'
            for n, name in imports(rust_code(text)[0]):
                dst = tool_of.get(name)
                if dst and dst != src and layer[dst] > layer[src]:
                    sites.setdefault(('upward', src, dst), []).append(where(n))
            if path in skip:
                continue
            for kind, n, dst, _ in edges(text, bins, src):
                sites.setdefault((kind, src, dst), []).append(where(n))
    for (kind, src, dst), found in sorted(sites.items()):
        cap, row = conf[kind].get(src if kind in ('sourced', 'self') else (src, dst), (0, None))
        if len(found) <= cap:
            continue
        what = (f'{src} (layer {layer[src]}) imports {dst} (layer {layer[dst]})' if kind == 'upward' else
                f'{src} runs itself as a program (own_exe)' if kind == 'self' else
                f'{src} runs {dst}, a tool in the crate, as a program' if kind == 'spawn' else
                f'{src} sources a bash lib from its Rust')
        why = (f'{len(found)} sites against the {cap} its {kind} line allows (row {row})' if row
               else f'no {kind} line covers it')
        problems.append(f'{what}: {why}')
        problems += [f'  {s}' for s in found]
    return problems + program_runs(root) + module_circles(root)


def write_tree(root, files):
    """Writes {relative path: text} under root."""
    for rel, body in files.items():
        os.makedirs(os.path.dirname(os.path.join(root, rel)), exist_ok=True)
        with open(os.path.join(root, rel), 'w') as f:
            f.write(body)


def planted_controls():
    """The planted controls. Imports: an upward one, one of a tool's second dir, one inside a multi-line group, and a cap overrun each fail.
    Spawns: a `Command::new`, an argv array's first word and a bin-dir `.join` of another tool's binary each fail, so
    does a `("X_CMD", "timeout <n> <tool> ...")` command default, and
    so does a cap overrun. Sourced libs: a raw and an escaped `. "$1"`, one on its own line, one after `then`, a
    literal path and a `. {} &&` each fail. The same tree passes with them
    blanked into comments and strings, a sideways and a downward import, a tool's own name, a tool name as data, in
    a later argv slot or after an env name that is no `_CMD`, a non-tool command default, a `jq . "$1"`, a `. {age} ago`, and edges in a `#[cfg(test)] mod` block or file.
    Programs the crate replaces: a `Command::new("sleep")` in a tool, a `["date", ...]` argv in a file of no tool and a
    `jq` outside JQ_DATA each fail, as does one in fleet-base and one in a module under a cfg that is no test's; a `jq` in it, a `date` in a test or a `fixtures` module, one as a record's key and a file of the name pass.
    Circles: two modules of one layer, and three of no tool through a submodule, a path and a group, each fail; one that closes
    only through a `#[cfg(test)] mod` block or file passes. Against a base, a head conf
    that drops the importer's module line, moves the imported tool down a layer, raises a max or drops the ratchet line
    still fails its planted edge, and a head adding the spawn kind with its debt passes over a base without it."""
    conf = ('layer 1 agent-queue fleet-store\nlayer 2 agent-ask claude-acct\nlayer 3 fleet-bench\n'
            'module agent-queue queue\nmodule fleet-store store\nmodule agent-ask ask\nmodule claude-acct acct\nmodule fleet-bench bench report\n'
            'upward agent-queue agent-ask 1 ar-0\nspawn claude-acct agent-queue 1 ar-0\nsourced fleet-bench 1 ar-0\nself fleet-bench 1 ar-0\n'
            'ratchet spawn sourced self\n')
    clean = {'queue/a.rs': 'use crate::ask::set;\n// use crate::bench::x;\nconst S: &str = "crate::acct";\n'
             'const R: &str = r#"crate::bench"#;\nconst C: char = \'"\';\n/* crate::bench /* nested */ crate::acct */\n',
             'queue/self.rs': 'fn s() { // own_exe()\n}\n#[cfg(test)]\nmod tests {\n    fn t() { let e = own_exe(); }\n}\n',
             'queue/sib.rs': 'fn s() { let f = own_exe()\n        .map_or_else(|_| x(), |e| e.with_file_name("fleet-forge")); }\n',
             'queue/own.rs': 'fn s() { Command::new("agent-queue"); if t == "agent-ask" {} let w = ["--by", "fleet-bench"];\n'
             '    // Command::new("claude-acct")\n    let j = "jq -r . \\"$1\\""; let d = cmd_or("Q_CMD", "notes board");\n'
             '    let n = ("Q_NAME", "agent-ask list"); s += &format!(". {age} ago"); }\n',
             'ask/b.rs': 'use crate::{clock, acct::x};\nuse crate::store::y;\n',
             'ask/mod.rs': '#[cfg(test)]\nmod tests;\n', 'ask/tests.rs': 'use crate::queue::y;\nfn t() { Command::new("agent-queue"); }\n',
             'store/mod.rs': 'use crate::clock::now;\n',
             'runtypes/mod.rs': 'fn m() { run(&["jq", "-e", f]); let d = r.fields(&["date"]).at("date"); p.join("jq"); }\n'
             '#[cfg(test)]\nmod tests {\n    fn t() { Command::new("date"); }\n}\n',
             '../../fleet-base/src/lib.rs': '#[cfg(any(test, feature = "fixtures"))]\npub mod test_util {\n    fn t() { Command::new("date"); }\n}\n'
             '#[cfg(any(test, feature = "fixtures"))]\npub mod lent;\n',
             '../../fleet-base/src/lent.rs': 'fn t() { Command::new("sleep"); }\n',
             'acct/c.rs': 'use crate::store::item;\nfn q() { Command::new("agent-queue"); }\n#[cfg(test)]\nmod tests {\n    use crate::ask::x;\n}\n',
             'report/mod.rs': 'use crate::bench::f;\n',
             'bench.rs': 'fn f() { crate::queue::z(); crate::ask::w(); }\nconst L: &str = r#". "$1" && f"#;\n'
             '#[cfg(test)]\nmod tests {\n    fn t() { Command::new("agent-queue"); let s = r#". "$1" && g"#; }\n}\n'}
    planted = {'up': ({'queue/c.rs': 'fn g() { crate::bench::x(); }\n'}, 'agent-queue (layer 1) imports'),
               'group': ({'queue/d.rs': 'use crate::{\n    clock,\n    acct::{p, q},\n};\n'}, 'agent-queue (layer 1) imports'),
               'cap': ({'queue/e/f.rs': 'use crate::ask::other;\n'}, 'agent-queue (layer 1) imports'),
               'store-up': ({'store/write.rs': 'use crate::ask::answer;\n'}, 'fleet-store (layer 1) imports'),
               'second-dir': ({'report/s.rs': 'fn s() { Command::new("claude-acct"); }\n'}, 'fleet-bench runs claude-acct'),
               'to-second-dir': ({'queue/k.rs': 'use crate::report::x;\n'}, 'agent-queue (layer 1) imports'),
               'spawn': ({'store/s.rs': 'fn s() { let c = Command::new("claude-acct"); }\n'}, 'fleet-store runs claude-acct'),
               'spawn-argv': ({'bench/s.rs': 'fn s() { run(&[\n    "agent-ask",\n    "x",\n]); }\n'}, 'fleet-bench runs agent-ask'),
               'spawn-join': ({'queue/j.rs': 'fn s() { dir.join("agent-ask"); }\n'}, 'agent-queue runs agent-ask'),
               'spawn-default': ({'store/d.rs': 'const D: &[(&str, &str)] = &[\n    (\n        "STORE_X_CMD",\n        "timeout 9 agent-ask list",\n    ),\n];\n'}, 'fleet-store runs agent-ask'),
               'self': ({'queue/me.rs': 'fn s() { let e = crate::front::own_exe()?; Command::new(e); }\n'}, 'agent-queue runs itself'),
               'spawn-cap': ({'acct/s.rs': 'fn s() { Command::new("agent-queue"); }\n'}, 'claude-acct runs agent-queue'),
               'program': ({'ask/w.rs': 'fn w() { Command::new("sleep").arg("5"); }\n'}, f'{SRC}/ask/w.rs:1: runs sleep'),
               'program-argv': ({'clock.rs': 'fn d() { run(&[\n    "date",\n    "-d",\n]); }\n'}, f'{SRC}/clock.rs:2: runs date'),
               'program-jq': ({'json.rs': 'fn j() { Command::new("jq"); }\n'}, f'{SRC}/json.rs:1: runs jq'),
               'program-base': ({'../../fleet-base/src/clock.rs': 'fn d() { Command::new("date"); }\n'}, f'{BASE_SRC}/clock.rs:1: runs date'),
               'program-cfg': ({'../../fleet-base/src/sha1.rs': '#[cfg(unix)]\nmod x {\n    fn d() { Command::new("date"); }\n}\n'}, f'{BASE_SRC}/sha1.rs:3: runs date'),
               'circle': ({'acct/z.rs': 'use crate::ask::x;\n'}, 'acct, ask: these modules import each other'),
               'circle-long': ({'wa.rs': 'use crate::wb::x;\n', 'wb/mod.rs': 'mod y;\n', 'wb/y.rs': 'fn f() { crate::wc::z(); }\n',
                                'wc.rs': 'use crate::{clock, wa::x};\n'}, 'wa, wb, wc: these modules import each other'),
               'sourced': ({'ask/so.rs': 'const S: &str = r#"set -u; . "$1" && f"#;\n'}, 'agent-ask sources'),
               'sourced-line': ({'ask/so.rs': 'const S: &str = "set -u\\n. \\"$1\\"";\n'}, 'agent-ask sources'),
               'sourced-then': ({'ask/so.rs': 'const S: &str = r#"if x; then . "$1"; fi"#;\n'}, 'agent-ask sources'),
               'sourced-path': ({'acct/so.rs': 'const S: &str = ". ~/.config/x.sh && f";\n'}, 'claude-acct sources'),
               'sourced-format': ({'acct/so.rs': 'fn s() { format!(". {} && f", p); }\n'}, 'claude-acct sources'),
               'sourced-escaped': ({'acct/so.rs': 'fn s() { format!(". \\"$1\\" && {f}"); }\n'}, 'claude-acct sources')}
    loosened = {'no-module': ('up', conf.replace('module agent-queue queue\n', '')),
                'layer-down': ('up', conf.replace('layer 3 fleet-bench', 'layer 1 fleet-bench')),
                'max-up': ('cap', conf.replace('agent-ask 1 ar-0', 'agent-ask 9 ar-0')),
                'spawn-max-up': ('spawn-cap', conf.replace('agent-queue 1 ar-0', 'agent-queue 9 ar-0')),
                'no-ratchet': ('spawn-cap', conf.replace('agent-queue 1 ar-0', 'agent-queue 9 ar-0').replace('ratchet spawn sourced self\n', '')),
                'self-added': ('self', conf + 'self agent-queue 9 ar-0\n')}
    before = conf.replace('spawn claude-acct agent-queue 1 ar-0\nsourced fleet-bench 1 ar-0\nself fleet-bench 1 ar-0\nratchet spawn sourced self\n', '')
    cases = [('clean', {}, None, None, None), ('clean-base', {}, conf, conf, None),
             ('bootstrap', planted['spawn-cap'][0], before, conf.replace('agent-queue 1 ar-0', 'agent-queue 2 ar-0'), None)]
    cases += [(k, v, None, None, want) for k, (v, want) in planted.items()]
    cases += [(k, planted[p][0], conf, head, planted[p][1]) for k, (p, head) in loosened.items()]
    ok = True
    for name, extra, base, head, want in cases:
        with tempfile.TemporaryDirectory() as root:
            write_tree(root, {COUPLING_CONF: base or conf, **{f'{SRC}/{k}': v for k, v in clean.items()}})
            if base is not None:
                git = ['git', '-C', root, '-c', 'user.name=t', '-c', 'user.email=t@t']
                for cmd in (['init', '-q'], ['add', '-A'], ['commit', '-qm', 'base']):
                    subprocess.run(git + cmd, check=True, capture_output=True)
                write_tree(root, {COUPLING_CONF: head})
            write_tree(root, {f'{SRC}/{k}': v for k, v in extra.items()})
            got = upward_imports(root, 'HEAD' if base is not None else None)
        if (got != []) if want is None else not (got and got[0].startswith(want)):
            print(f'lint-layers self-test: the {name} tree {"failed" if got else "passed"}: {got}', file=sys.stderr)
            ok = False
    return 0 if ok else 1


def main(argv):
    root, base = '.', None
    if argv == ['--self-test']:
        return planted_controls()
    while argv:
        if argv[0] == '-C' and len(argv) > 1:
            root, argv = argv[1], argv[2:]
        elif argv[0] == '--base' and len(argv) > 1:
            base, argv = argv[1], argv[2:]
        else:
            print(__doc__.split('\n\n')[-1], file=sys.stderr)
            return 2
    problems = upward_imports(root, base)
    for p in problems:
        print(p)
    return 1 if problems else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
