"""The readers of .config/shape-grow's confs that more than one check shares: `conf_lines` for every conf,
`parse_copy_conf` for copy.conf, `parse_size_conf` for size.conf, `read_baseline` for a `key=N` baseline, and
`parse_coupling_conf` for coupling.conf, read by shape-grow (the call edges between the fleet tools' bash) and
tests/lint-layers.py (the imports between their Rust modules), so both read one table one way."""

import fnmatch
import re

COPY_CONF = '.config/shape-grow/copy.conf'
COUPLING_CONF = '.config/shape-grow/coupling.conf'
SIZE_CONF = '.config/shape-grow/size.conf'


def conf_lines(text):
    """(line number, raw line, words) per line of a conf that has words; `#` starts a comment."""
    for n, raw in enumerate(text.split('\n'), 1):
        line = raw.split('#', 1)[0].split()
        if line:
            yield n, raw, line


def parse_coupling_conf(text):
    """COUPLING_CONF -> {'layer': {tool: n}, 'allow': {(from, to)}, 'conf_load': {function}, 'module': {tool: [dir]},
    'upward'|'spawn': {(from, to): (max, row)}, 'sourced'|'self': {tool: (max, row)}, 'ratchet': {kind}}. A line is `layer <n>
    <tool>...`, `allow <from> <to>`, `conf-load <function>...`, `module <tool> <dir>...`, `upward|spawn <from> <to> <max>
    <row>`, `sourced|self <tool> <max> <row>` or `ratchet spawn|sourced|self...`; `#` starts a comment. An allow line names two
    layered tools, the caller in the higher layer: the table only points down. An upward line is the other way round,
    a known import up a layer that row <row> removes; a spawn line is a known run of another tool's binary and a
    sourced line a known bash lib sourced from a tool's Rust, a self line a known run of a tool's own binary (`own_exe`), each until row <row> removes them; a ratchet line names
    the kinds a base conf holds to its caps; a module line names a layered tool."""
    conf = {'layer': {}, 'allow': set(), 'conf_load': set(), 'module': {}, 'upward': {}, 'spawn': {}, 'sourced': {}, 'self': {},
            'ratchet': set()}
    for n, raw, line in conf_lines(text):
        if line[0] == 'layer' and len(line) >= 3 and line[1].isdigit():
            conf['layer'].update((t, int(line[1])) for t in line[2:])
        elif line[0] == 'allow' and len(line) == 3:
            conf['allow'].add((line[1], line[2]))
        elif line[0] == 'conf-load' and len(line) >= 2:
            conf['conf_load'].update(line[1:])
        elif line[0] == 'module' and len(line) >= 3:
            conf['module'][line[1]] = line[2:]
        elif line[0] in ('upward', 'spawn') and len(line) == 5 and line[3].isdigit():
            conf[line[0]][(line[1], line[2])] = (int(line[3]), line[4])
        elif line[0] in ('sourced', 'self') and len(line) == 4 and line[2].isdigit():
            conf[line[0]][line[1]] = (int(line[2]), line[3])
        elif line[0] == 'ratchet' and len(line) >= 2 and set(line[1:]) <= {'spawn', 'sourced', 'self'}:
            conf['ratchet'].update(line[1:])
        else:
            raise ValueError(f'{COUPLING_CONF}:{n}: not "layer <n> <tool>...", "allow <from> <to>", '
                             f'"conf-load <function>...", "module <tool> <dir>...", "upward|spawn <from> <to> <max> <row>", '
                             f'"sourced|self <tool> <max> <row>" or "ratchet spawn|sourced|self...": '
                             f'{raw.strip()}')
    lay = conf['layer']
    for src, dst in sorted(conf['allow']):
        if src not in lay or dst not in lay or lay[src] <= lay[dst]:
            raise ValueError(f'{COUPLING_CONF}: allow {src} {dst}: both must have a layer, the caller\'s above the callee\'s')
    for src, dst in sorted(conf['upward']):
        if src not in lay or dst not in lay or lay[src] >= lay[dst]:
            raise ValueError(f'{COUPLING_CONF}: upward {src} {dst}: both must have a layer, the importer\'s below the imported\'s')
    for src, dst in sorted(conf['spawn']):
        if src not in lay or dst not in lay or src == dst:
            raise ValueError(f'{COUPLING_CONF}: spawn {src} {dst}: both must have a layer and be two tools')
    for kind in ('sourced', 'self'):
        for tool in sorted(conf[kind]):
            if tool not in lay:
                raise ValueError(f'{COUPLING_CONF}: {kind} {tool}: the tool has no layer')
    for tool in sorted(conf['module']):
        if tool not in lay:
            raise ValueError(f'{COUPLING_CONF}: module {tool}: the tool has no layer')
    return conf


def parse_copy_conf(text):
    """COPY_CONF -> {'names': [glob], 'skip': [path glob], 'test': [path glob], 'block': int}. A line is
    `name <glob>...` (a function or constant name every tool may define), `skip <path glob>` (never indexed),
    `test <path glob>` (test code, held to test_copies' rule) or `block-lines <n>`; `#` starts a comment."""
    conf = {'names': [], 'skip': [], 'test': [], 'block': 6}
    for n, raw, line in conf_lines(text):
        key, vals = line[0], line[1:]
        if key == 'name' and vals:
            conf['names'] += vals
        elif key in ('skip', 'test') and len(vals) == 1:
            conf[key].append(vals[0])
        elif key == 'block-lines' and len(vals) == 1 and vals[0].isdigit() and int(vals[0]) >= 2:
            conf['block'] = int(vals[0])
        else:
            raise ValueError(f'{COPY_CONF}:{n}: not "name <glob>...", "skip <glob>", "test <glob>" or "block-lines <n>": {raw.strip()}')
    return conf


def parse_size_conf(text):
    """SIZE_CONF -> {'files': [(cap, [glob])], 'functions': [(cap, [glob])]}, in file order."""
    conf = {'files': [], 'functions': []}
    for n, raw, line in conf_lines(text):
        if line[0] in conf and len(line) >= 3 and line[1].isdigit() and int(line[1]) > 0:
            conf[line[0]].append((int(line[1]), line[2:]))
        else:
            raise ValueError(f'{SIZE_CONF}:{n}: not "files <n> <glob>..." or "functions <n> <glob>...": {raw.strip()}')
    return conf


def cap_for(rules, path, default=None):
    """The cap of the first rule with a glob matching path, else default."""
    return next((n for n, globs in rules if any(fnmatch.fnmatchcase(path, g) for g in globs)), default)


def read_baseline(path):
    out = {}
    with open(path, encoding='utf-8') as f:
        for raw in f:
            m = re.match(r'^([a-z0-9_]+)=(\d+)\s*$', raw.split('#', 1)[0].strip() + '\n')
            if m:
                out[m.group(1)] = int(m.group(2))
    return out
