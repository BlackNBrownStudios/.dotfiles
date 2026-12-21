#!/usr/bin/env python3
"""A fleet tool's Rust imports no tool in a higher layer: tests/lint.sh rule 18.

The layers are .config/shape-grow/coupling.conf's (stores < actors < observers), the same table shape-grow holds the
bash call edges to. A tool's Rust is the module its `module <tool> <dir>` line names under .local/src/fleet/src/
(`<dir>/` and `<dir>.rs`). Every `crate::<dir>` path in it, a `use` or an inline path, and each name in a
`crate::{...}` group, that names another tool's module is an import of that tool. An import of a tool in the same
layer or one below passes; one up a layer fails, unless an `upward <from> <to> <max> <row>` line covers the pair and
the pair has at most <max> such paths. With --base <ref>, a max the base's conf also has counts as the smaller of the
two, so a PR cannot raise its own cap. Why: once each tool is its own crate (epic ar-10964), an import up a layer is a
dependency cycle Cargo cannot build, and the queue (layer 1) importing ask and acct (layer 2) is what P3 removes.

Comments, string and char literals are blanked first, so a doc comment naming `crate::ask` imports nothing. A
`super::` path that climbs out of its tool is not read: every cross-tool import in the crate today goes by `crate::`.

Usage: lint-layers.py [-C <dir>] [--base <ref>]   (prints file:line: text per upward import, and each conf error;
       exit 1 when any)
       lint-layers.py --self-test   (the negative control: a planted upward import must fail, a clean tree pass)
"""
import os
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.join(os.path.dirname(os.path.realpath(__file__)), '..', '.local', 'lib'))
from shape_conf import COUPLING_CONF, parse_coupling_conf  # noqa: E402

SRC = '.local/src/fleet/src'
PATH = re.compile(r'\bcrate\s*::\s*(\w+|\{)')
RAW_STR = re.compile(r'b?r(#*)"')
CHAR = re.compile(r"b?'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|.)|[^\\'\n])'")


def blank(text):
    """The text with comments and string and char literals turned to spaces, newlines kept, so a line number
    still points at the source line. Block comments nest, as Rust's do."""
    out, i, n = [], 0, len(text)
    while i < n:
        c, two = text[i], text[i:i + 2]
        if two == '//':
            j = text.find('\n', i)
            j = n if j < 0 else j
        elif two == '/*':
            depth, j = 1, i + 2
            while j < n and depth:
                if text.startswith('/*', j):
                    depth, j = depth + 1, j + 2
                elif text.startswith('*/', j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
        elif (m := RAW_STR.match(text, i)) and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == '_')):
            end = '"' + m.group(1)
            j = text.find(end, m.end())
            j = n if j < 0 else j + len(end)
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == '\\' else 1
            j += 1
        elif c == "'" and (m := CHAR.match(text, i)):
            j = m.end()
        else:
            out.append(c)
            i += 1
            continue
        out.append(''.join(ch if ch == '\n' else ' ' for ch in text[i:j]))
        i = j
    return ''.join(out)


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


def tool_files(root, mod):
    """The .rs files of the module dir <mod>: `<mod>.rs` and everything under `<mod>/`, sorted."""
    base = os.path.join(root, SRC, mod)
    found = [base + '.rs'] if os.path.isfile(base + '.rs') else []
    for d, _, files in os.walk(base):
        found += [os.path.join(d, f) for f in files if f.endswith('.rs')]
    return sorted(found)


def base_caps(root, base):
    """(from, to) -> max of the base's upward lines; empty when the base has no conf or a conf this reader refuses."""
    try:
        text = subprocess.run(['git', '-C', root, 'show', f'{base}:{COUPLING_CONF}'], capture_output=True, text=True,
                              check=True).stdout
        return {pair: cap for pair, (cap, _) in parse_coupling_conf(text)['upward'].items()}
    except (subprocess.CalledProcessError, ValueError):
        return {}


def check(root, base=None):
    """The problems as lines to print: each upward import over its cap, and each conf error."""
    try:
        with open(os.path.join(root, COUPLING_CONF)) as f:
            conf = parse_coupling_conf(f.read())
    except (OSError, ValueError) as e:
        return [f'{COUPLING_CONF}: {e}']
    layer, module = conf['layer'], conf['module']
    if not module:
        return [f'{COUPLING_CONF}: no module line, so no Rust is checked']
    tool_of = {mod: tool for tool, mod in module.items()}
    old = base_caps(root, base) if base else {}
    caps = {pair: (min(cap, old.get(pair, cap)), row) for pair, (cap, row) in conf['upward'].items()}
    problems, sites = [], {}
    for src, mod in sorted(module.items()):
        files = tool_files(root, mod)
        if not files:
            problems.append(f'{COUPLING_CONF}: module {src} {mod}: no {SRC}/{mod}/ or {mod}.rs, so nothing of it is checked')
        for path in files:
            with open(path, encoding='utf-8', errors='replace') as f:
                text = f.read()
            lines = text.split('\n')
            for n, name in imports(blank(text)):
                dst = tool_of.get(name)
                if dst and dst != src and layer[dst] > layer[src]:
                    sites.setdefault((src, dst), []).append(f'{os.path.relpath(path, root)}:{n}: {lines[n - 1].strip()}')
    for (src, dst), found in sorted(sites.items()):
        cap, row = caps.get((src, dst), (0, None))
        if len(found) <= cap:
            continue
        why = (f'{len(found)} paths against the {cap} its upward line allows (row {row})' if row
               else 'no upward line covers the pair')
        problems.append(f'{src} (layer {layer[src]}) imports {dst} (layer {layer[dst]}): {why}')
        problems += [f'  {s}' for s in found]
    return problems


def self_test():
    """The planted controls: an upward import, one inside a multi-line group, and a cap overrun each fail; the same
    tree with them blanked into comments and strings, a sideways and a downward import passes."""
    conf = ('layer 1 agent-queue\nlayer 2 agent-ask claude-acct\nlayer 3 fleet-bench\n'
            'module agent-queue queue\nmodule agent-ask ask\nmodule claude-acct acct\nmodule fleet-bench bench\n'
            'upward agent-queue agent-ask 1 ar-0\n')
    clean = {'queue/a.rs': 'use crate::ask::set;\n// use crate::bench::x;\nconst S: &str = "crate::acct";\n'
             'const R: &str = r#"crate::bench"#;\nconst C: char = \'"\';\n/* crate::bench /* nested */ crate::acct */\n',
             'ask/b.rs': 'use crate::{clock, acct::x};\nuse crate::queue::y;\n',
             'acct/c.rs': 'use crate::queue::item;\n', 'bench.rs': 'fn f() { crate::queue::z(); crate::ask::w(); }\n'}
    planted = {'up': {'queue/c.rs': 'fn g() { crate::bench::x(); }\n'},
               'group': {'queue/d.rs': 'use crate::{\n    clock,\n    acct::{p, q},\n};\n'},
               'cap': {'queue/e/f.rs': 'use crate::ask::other;\n'}}
    ok = True
    for name, extra in [('clean', {})] + list(planted.items()):
        with tempfile.TemporaryDirectory() as root:
            for rel, body in [(COUPLING_CONF, conf)] + [(f'{SRC}/{k}', v) for k, v in {**clean, **extra}.items()]:
                os.makedirs(os.path.dirname(os.path.join(root, rel)), exist_ok=True)
                with open(os.path.join(root, rel), 'w') as f:
                    f.write(body)
            got = check(root)
        if (got != []) if name == 'clean' else not (got and got[0].startswith('agent-queue (layer 1) imports')):
            print(f'lint-layers self-test: the {name} tree {"failed" if got else "passed"}: {got}', file=sys.stderr)
            ok = False
    return 0 if ok else 1


def main(argv):
    root, base = '.', None
    if argv == ['--self-test']:
        return self_test()
    while argv:
        if argv[0] == '-C' and len(argv) > 1:
            root, argv = argv[1], argv[2:]
        elif argv[0] == '--base' and len(argv) > 1:
            base, argv = argv[1], argv[2:]
        else:
            print(__doc__.split('\n\n')[-1], file=sys.stderr)
            return 2
    problems = check(root, base)
    for p in problems:
        print(p)
    return 1 if problems else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
