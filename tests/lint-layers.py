#!/usr/bin/env python3
"""A fleet tool's Rust imports no tool in a higher layer: tests/lint.sh rule 18.

The layers are .config/shape-grow/coupling.conf's (stores < actors < observers), the same table shape-grow holds the
bash call edges to. A tool's Rust is the module its `module <tool> <dir>` line names under .local/src/fleet/src/
(`<dir>/` and `<dir>.rs`). Every `crate::<dir>` path in it, a `use` or an inline path, and each name in a
`crate::{...}` group, that names another tool's module is an import of that tool. An import of a tool in the same
layer or one below passes; one up a layer fails, unless an `upward <from> <to> <max> <row>` line covers the pair and
the pair has at most <max> such paths. With --base <ref> the conf is the base's, which the head may only tighten
(`stricter`), so a PR cannot loosen its own check. Why: once each tool is its own crate (epic ar-10964), an import up a layer is a
dependency cycle Cargo cannot build, and the queue (layer 1) importing ask and acct (layer 2) is what P3 removes.

Comments, string and char literals are blanked first (tests/rust_text.py), so a doc comment naming `crate::ask`
imports nothing. A `super::` path that climbs out of its tool is not read: every cross-tool import in the crate today
goes by `crate::`.

Usage: lint-layers.py [-C <dir>] [--base <ref>]   (prints file:line: text per upward import, and each conf error;
       exit 1 when any)
       lint-layers.py --self-test   (the negative control: a planted upward import must fail, a clean tree pass)
"""
import os
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path[:0] = [HERE, os.path.join(HERE, '..', '.local', 'lib')]  # python3 -I drops the script dir
from rust_text import rust_code  # noqa: E402  (tests/rust_text.py, beside this script)
from shape_conf import COUPLING_CONF, parse_coupling_conf  # noqa: E402

SRC = '.local/src/fleet/src'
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


def tool_files(root, mod):
    """The .rs files of the module dir <mod>: `<mod>.rs` and everything under `<mod>/`, sorted."""
    base = os.path.join(root, SRC, mod)
    found = [base + '.rs'] if os.path.isfile(base + '.rs') else []
    for d, _, files in os.walk(base):
        found += [os.path.join(d, f) for f in files if f.endswith('.rs')]
    return sorted(found)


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
    own check. A tool keeps its base layer and module (the head adds tools and modules the base lacks); an upward pair
    counts only when the base has it, at the smaller max, and at 0 when the head deleted its line."""
    if old is None:
        return head
    layer = {**head['layer'], **old['layer']}
    module = {**head['module'], **old['module']}
    upward = {pair: (min(cap, head['upward'].get(pair, (0, row))[0]), row) for pair, (cap, row) in old['upward'].items()}
    return {**head, 'layer': layer, 'module': module, 'upward': upward}


def upward_imports(root, base=None):
    """The problems as lines to print: each upward import over its cap, and each conf error."""
    try:
        with open(os.path.join(root, COUPLING_CONF)) as f:
            conf = parse_coupling_conf(f.read())
    except (OSError, ValueError) as e:
        return [f'{COUPLING_CONF}: {e}']
    conf = stricter(conf, base_conf(root, base) if base else None)
    layer, module, caps = conf['layer'], conf['module'], conf['upward']
    if not module:
        return [f'{COUPLING_CONF}: no module line, so no Rust is checked']
    tool_of = {mod: tool for tool, mod in module.items()}
    problems, sites = [], {}
    for src, mod in sorted(module.items()):
        files = tool_files(root, mod)
        if not files:
            problems.append(f'{COUPLING_CONF}: module {src} {mod}: no {SRC}/{mod}/ or {mod}.rs, so nothing of it is checked')
        for path in files:
            with open(path, encoding='utf-8', errors='replace') as f:
                text = f.read()
            lines = text.split('\n')
            for n, name in imports(rust_code(text)[0]):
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


def write_tree(root, files):
    """Writes {relative path: text} under root."""
    for rel, body in files.items():
        os.makedirs(os.path.dirname(os.path.join(root, rel)), exist_ok=True)
        with open(os.path.join(root, rel), 'w') as f:
            f.write(body)


def planted_controls():
    """The planted controls: an upward import, one inside a multi-line group, and a cap overrun each fail; the same
    tree with them blanked into comments and strings, a sideways and a downward import passes. Against a base, a head
    conf that drops the importer's module line, moves the imported tool down a layer or raises the max still fails its planted import."""
    conf = ('layer 1 agent-queue fleet-store\nlayer 2 agent-ask claude-acct\nlayer 3 fleet-bench\n'
            'module agent-queue queue\nmodule fleet-store store\nmodule agent-ask ask\nmodule claude-acct acct\nmodule fleet-bench bench\n'
            'upward agent-queue agent-ask 1 ar-0\n')
    clean = {'queue/a.rs': 'use crate::ask::set;\n// use crate::bench::x;\nconst S: &str = "crate::acct";\n'
             'const R: &str = r#"crate::bench"#;\nconst C: char = \'"\';\n/* crate::bench /* nested */ crate::acct */\n',
             'ask/b.rs': 'use crate::{clock, acct::x};\nuse crate::queue::y;\n',
             'store/mod.rs': 'use crate::queue::item;\n',
             'acct/c.rs': 'use crate::queue::item;\n', 'bench.rs': 'fn f() { crate::queue::z(); crate::ask::w(); }\n'}
    planted = {'up': {'queue/c.rs': 'fn g() { crate::bench::x(); }\n'},
               'group': {'queue/d.rs': 'use crate::{\n    clock,\n    acct::{p, q},\n};\n'},
               'cap': {'queue/e/f.rs': 'use crate::ask::other;\n'},
               'store-up': {'store/write.rs': 'use crate::ask::answer;\n'}}
    loosened = {'no-module': conf.replace('module agent-queue queue\n', ''),
                'layer-down': conf.replace('layer 3 fleet-bench', 'layer 1 fleet-bench'),
                'max-up': conf.replace('agent-ask 1 ar-0', 'agent-ask 9 ar-0')}
    cases = [('clean', {}, None), ('clean-base', {}, conf)] + [(k, v, None) for k, v in planted.items()]
    cases += [(k, planted['cap' if k == 'max-up' else 'up'], v) for k, v in loosened.items()]
    ok = True
    for name, extra, head in cases:
        with tempfile.TemporaryDirectory() as root:
            write_tree(root, {COUPLING_CONF: conf, **{f'{SRC}/{k}': v for k, v in clean.items()}})
            if head is not None:
                git = ['git', '-C', root, '-c', 'user.name=t', '-c', 'user.email=t@t']
                for cmd in (['init', '-q'], ['add', '-A'], ['commit', '-qm', 'base']):
                    subprocess.run(git + cmd, check=True, capture_output=True)
                write_tree(root, {COUPLING_CONF: head})
            write_tree(root, {f'{SRC}/{k}': v for k, v in extra.items()})
            got = upward_imports(root, 'HEAD' if head is not None else None)
        if (got != []) if name.startswith('clean') else not (got and got[0].startswith(('fleet-store' if name == 'store-up' else 'agent-queue') + ' (layer 1) imports')):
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
