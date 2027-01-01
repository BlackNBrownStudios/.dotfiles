#!/usr/bin/env python3
"""Lint: no Rust under .local/src loses a file's content without saying so (epic ar-12361). Two faults, in shipped code only
(test modules and files are not read):

  write      a file write whose failure is dropped: `let _ = fs::write(..);`, `fs::write(..).ok();`, and the same for
             files::replace*, files::append, File::create, any fn of ours that takes a path first, is named
             write/append/replace/save* and returns a Result, and a write!/writeln!/write_all on a file opened in the
             same fn. Pass it on with `?`, or report it: `agent_core::files::report_write(&path, <the write>)`.
  overwrite  a fn that takes a failed read for an empty file (`.unwrap_or_default()`, `.unwrap_or(..)`, `.ok()`, `if let
             Ok(..)`) and then writes what it read back to the same path: one bad byte, and the old content is gone.
             Read through `files::read_or_empty` and stop on its error (fleet: `store::read_back`, `read_or_set_aside`).

A loss that is harmless says why on a `// lossy: <why>` comment on or above the statement, for either fault.

`overwrite` follows the read's value through the fn's own `let`, `if let`, `for`, `=`, `.push*`, `.extend*` and
`.insert*`, by name and block. A write of a fresh value over a file that was only compared (a stamp, a cache) is none.
Not seen: a read or a write in another fn (bar a fn that is only such a read), and a path spelled two ways. A write to a
child's stdin or to our own stdout is not a file's.

  lint-lost-io.py               print each fault as `path:line: what`, exit 1 when there is one
  lint-lost-io.py --count       what it read: files, writes and reads seen, `// lossy:` reasons given
  lint-lost-io.py --self-test   the controls: each planted fault must be found, each planted good form must pass
"""
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path[:0] = [HERE, os.path.join(HERE, '..', '.local', 'lib')]  # python3 -I drops the script dir
from rust_tests import is_rust_test_file  # noqa: E402  (.local/lib/rust_tests.py)
from rust_text import FILE_TEST, ROOT, rust_code, strip_test_items, test_module_paths  # noqa: E402  (beside this script)

BRACKET = re.compile(r'[()\[\]{}]')
FN = re.compile(r'\bfn\s+(\w+)')
# A writer of ours, by its signature: a path first, a Result back.
WRITER = re.compile(r'\bfn\s+((?:write|append|replace|save)\w*)\s*(?:<[^>]*>)?\s*'
                    r'\(\s*\w+\s*:\s*(?:&\s*(?:[\w:]+::)?Path\b|impl\s+AsRef<\s*(?:[\w:]+::)?Path\s*>)[^{;]*?->\s*(?:\w+::)*Result\b')
# A fn that is only a swallowed read of its one path: `fn read(p: &Path) -> String { fs::read_to_string(p).unwrap_or_default() }`.
READER = re.compile(r'\bfn\s+(\w+)\s*\(\s*(\w+)\s*:\s*&\s*(?:[\w:]+::)?Path\s*\)\s*->\s*[^{;]*\{\s*(?:\w+::)*(?:fs::read(?:_to_string)?|read_text|read_or_empty)\s*'
                    r'\(\s*(\w+)\s*\)\s*(?:\.\s*map\s*\([^{};]*?\)\s*)?\.\s*(?:unwrap_or_default\(\s*\)|unwrap_or\w*\([^{}]*\)|ok\(\s*\))\s*\}')
OPENED = re.compile(r'\b(?:OpenOptions::new|File::(?:create|options|create_new))\s*\(')
RENAME = re.compile(r'\bfs::rename\s*\(')
# What a dropped Result looks like after the call, and what a swallowed read does.
DROPPED = re.compile(r'\s*(?:\.\s*\w+\s*\([^;{}]*\)\s*)*\.\s*(?:ok|unwrap_or_default|unwrap_or)\s*\(\s*(?:\(\s*\))?\s*\)\s*;')
SWALLOWED = re.compile(r'\s*(?:\.\s*(?:map|as_deref|map_err)\s*\([^;{}]*?\)\s*)*\.\s*(?:ok\s*\(\s*\)(?!\s*\?)|unwrap_or_default\s*\(|unwrap_or\s*\(|unwrap_or_else\s*\(\s*\|\s*_|map_or\w*\s*\()')
BIND = re.compile(r'\b(?:(?P<let>let)\s+(?P<pat>[^=;{}]+?)\s*=(?!=)|for\s+(?P<each>[^;{}]+?)\s+in\b'
                  r'|(?P<set>\w+)\s*\+?=(?![=>])|(?P<into>\w+)\s*\.\s*(?:push|extend|insert)\w*\s*\()')
NAME = re.compile(r'\b[a-z_]\w*\b')
NOT_BOUND = {'mut', 'ref', 'else', 'if', '_'}
REASON = re.compile(r'//.*\blossy:\s*\S')
TO_FILE = re.compile(r'\bwrite(?:ln)?!\s*\(\s*(?:&mut\s+)?(\w+)|\b(\w+)\s*\.\s*write_all\s*\(')
# What may stand after a read and the calls chained on it.
LINK = re.compile(r'\s*\.\s*\w+\s*(?:::\s*<[^()]*>\s*)?\(')
BLOCK = re.compile(r'\s*\{')
ENDS_FN = re.compile(r'\s*(?:\?|else\s*\{)')
EMPTY_ARM = re.compile(r'(?:\bErr\s*\(\s*_\w*\s*\)|\b_)\s*=>\s*(?:String::new|Vec::new|vec!|None\b|[\w:]*default\()')


def close(code, i):
    """The offset of the bracket that closes the one at i, the end of the code when none does."""
    depth = 0
    for b in BRACKET.finditer(code, i):
        depth += 1 if b.group() in '([{' else -1
        if depth == 0:
            return b.start()
    return len(code)


def until(code, i, stops):
    """The offset of the first of stops at i's own depth, or of the bracket that closes the block i is in."""
    depth = 0
    for b in re.compile(r'[()\[\]{};]').finditer(code, i):
        c = b.group()
        if depth == 0 and c in stops:
            return b.start()
        if c in ')]}':
            if depth == 0:
                return b.start()
            depth -= 1
        elif c in '([{':
            depth += 1
    return len(code)


def statement(code, i):
    """Where the statement i is in starts, past the blanks before it."""
    at = max(code.rfind(c, 0, i) for c in ';{}') + 1
    return at + len(code[at:i]) - len(code[at:i].lstrip())


def path_arg(code, words, i):
    """The first argument of the call whose ( is at i, as written less what names the same path; and where it ends."""
    depth, end = 0, close(code, i)
    for c in re.compile(r'[()\[\]{},]').finditer(code, i + 1, end):
        if c.group() == ',' and depth == 0:
            end = c.start()
            break
        depth += {'(': 1, '[': 1, '{': 1, ',': 0}.get(c.group(), -1)
    return same_path(words[i + 1:end]), end


def same_path(text):
    return re.sub(r'^&(?:mut)?|\.(?:clone|as_path|to_path_buf)\(\)$', '', re.sub(r'\s+', '', text))


def module(path):
    """The module name a file's items are called by: `store/mod.rs` and `store.rs` are both `store`."""
    d, base = os.path.split(path)
    return os.path.basename(d) if base in ('mod.rs', 'lib.rs', 'main.rs') else base[:-3]


class File:
    """One file's shipped code, and the faults in it."""

    def __init__(self, path, text, code, words, writer, readers):
        self.path, self.code, self.words = path, code, words
        self.raw, self.kept = text.split('\n'), words.split('\n')
        self.writer = writer
        own = [n for m, n in readers if m == module(path) and re.search(rf'\bfn\s+{n}\b', code)]
        other = [rf'{m}\s*::\s*{n}' for m, n in readers]
        self.reader = re.compile(r'(?<![.\w:])(?:\w+\s*::\s*)*(?:(?P<fs>fs::read_to_string|fs::read|read_text|read_or_empty)' + ''.join(f'|{n}' for n in own + other) + r')\s*\(')
        self.hits, self.seen, self.reasons = set(), {'write': 0, 'read': 0}, 0

    def line(self, i):
        return self.code.count('\n', 0, i) + 1

    def excused(self, start, end):
        """Whether a `// lossy: <why>` comment is on the statement's lines or in the comment block right above it."""
        top, last = self.line(start) - 1, self.line(end)
        while top > 0 and self.raw[top - 1].lstrip().startswith('//'):
            top -= 1
        if any(REASON.search(self.raw[n]) and 'lossy:' not in self.kept[n] for n in range(top, min(last, len(self.raw)))):
            self.reasons += 1
            return True
        return False

    def dropped(self, head, end):
        """Whether the Result of a call closed at end, with head before it in its statement, goes nowhere."""
        if 'report_write' in head or re.match(r'\s*\?', self.code[end + 1:end + 40]):
            return False
        if re.match(r'let\s+_\s*(?::[^=]*)?=|(?:\w+\s*::\s*)*drop\s*\(', head):
            return True
        return bool(DROPPED.match(self.code, end + 1)) and not re.search(r'=|\breturn\b', head)

    def check_write(self, call, end, what):
        self.seen['write'] += 1
        start = statement(self.code, call)
        if self.dropped(self.code[start:call], end) and not self.excused(start, until(self.code, end + 1, ';')):
            self.hits.add((self.line(start), f'write: {what} is dropped when it fails: pass it on, or report it '
                                             '(agent_core::files::report_write), or say why on a `// lossy:` comment'))

    def binds(self, lo, hi):
        """(names, start, end, match) per binding in the code between: the names it sets and the span of the value."""
        for m in BIND.finditer(self.code, lo, hi):
            if m['into']:
                end = close(self.code, m.end() - 1)
            else:
                head = m['each'] or re.search(r'(?:\bif|\bwhile|&&)\s*$', self.code[max(lo, m.start() - 12):m.start()])
                end = until(self.code, m.end(), '{' if head else ';')
            names = [m['set'] or m['into']] if m['set'] or m['into'] else NAME.findall((m['pat'] or m['each']).split(':')[0])
            yield set(names) - NOT_BOUND, m.end(), min(end, hi), m

    def uses(self, names, start, end):
        """Whether the code between reads a name that holds the value there, in the code or as a `{name}` in a format."""
        said = {m.group(1) for m in re.finditer(r'(?<![.\w])([a-z_]\w*)\b', self.code[start:end])}
        said |= set(re.findall(r'\{([a-z_]\w*)[:}]', self.words[start:end]))
        return any(holds[-1] for n in said & names.keys() if (holds := [h for at, to, h in names[n] if at <= start < to]))

    def holders(self, read, binds):
        """name -> [(from, to, whether it holds the read's value)], the innermost binding last: a `let` lasts to the end of its
        block, an `if let` or `for` one for the block it heads, and a push or an `=` of the value as long as the name does."""
        names = {}
        for bound, at, to, b in binds:
            holds = at <= read < to or self.uses(names, at, to)
            for n in bound:
                if b['set'] or b['into']:
                    if holds:
                        last = [end for start, end, _ in names.get(n, []) if start <= at < end]
                        names.setdefault(n, []).append((to, last[-1] if last else len(self.code), True))
                elif self.code[to:to + 1] == '{':
                    names.setdefault(n, []).append((to, close(self.code, to), holds))
                else:
                    names.setdefault(n, []).append((to, until(self.code, to + 1, ''), holds))
        return names

    def check_fn(self, lo, hi):
        """The faults in one fn body: a write through a file it opened, and a swallowed read it writes back."""
        reads, calls = list(self.reader.finditer(self.code, lo, hi)), list(self.writer.finditer(self.code, lo, hi))
        self.seen['read'] += len(reads)
        if not (reads and calls or OPENED.search(self.code, lo, hi)):
            return  # most fns: nothing below can find a fault, so their names are not followed
        opened, made, binds = set(), {}, list(self.binds(lo, hi))
        for names, start, end, _ in binds:
            if m := OPENED.search(self.code, start, end):
                opened |= names
                if m.group().startswith('File::create'):
                    made.update(dict.fromkeys(names, path_arg(self.code, self.words, m.end() - 1)[0]))
        writes = []  # (call, path, the span of what it writes)
        for m in calls:
            path, at = path_arg(self.code, self.words, m.end() - 1)
            if not re.search(r'append\w*\s*\($', m.group()):
                writes.append((m.start(), path, at, close(self.code, m.end() - 1)))
        for m in TO_FILE.finditer(self.code, lo, hi):
            name, call = m[1] or m[2], m.start()
            end = close(self.code, self.code.index('(', call))
            if name in opened:
                self.check_write(call, end, 'a write to a file opened here')
            if name in made:
                writes.append((call, made[name], m.end(), end))
        for m in RENAME.finditer(self.code, lo, hi):
            tmp, at = path_arg(self.code, self.words, m.end() - 1)
            to = same_path(self.words[at + 1:close(self.code, m.end() - 1)].rstrip().rstrip(','))
            writes += [(m.start(), to, s, e) for _, p, s, e in writes if p == tmp]
        for m in reads:
            self.check_read(m, writes, binds)

    def swallowed_from(self, m, head, end):
        """Where the code that holds the read at m, closed at end, as if it were good starts; None when a failed one is handled."""
        block = BLOCK.match(self.code, end)
        if block and re.search(r'\bif\s+let\s+Ok\b', head):
            return close(self.code, block.end() - 1)  # the block runs on a good read only
        if block and re.search(r'\bmatch\s*$', head):
            return end if EMPTY_ARM.search(self.code, end, close(self.code, block.end() - 1)) else None
        swallowed = SWALLOWED.match(self.code, end)
        if not swallowed:
            return None
        if not re.search(r'\.\s*ok\s*\(\s*\)$', swallowed.group()):
            return end
        chain = end
        while link := LINK.match(self.code, chain):
            chain = close(self.code, link.end() - 1) + 1
        if ENDS_FN.match(self.code, chain):
            return None
        block = BLOCK.match(self.code, chain)
        return close(self.code, block.end() - 1) if block and re.search(r'\bif\s+let\s+Some\b', head) else end

    def check_read(self, m, writes, binds):
        path, _ = path_arg(self.code, self.words, m.end() - 1)
        end = close(self.code, m.end() - 1) + 1
        start = statement(self.code, m.start())
        after = self.swallowed_from(m, self.code[start:m.start()], end) if m['fs'] else end
        if after is None:
            return
        names = self.holders(m.start(), binds)
        for call, to, s, e in writes:
            if to != path or not (s <= m.start() < e or call > after and self.uses(names, s, e)):
                continue
            if not self.excused(start, until(self.code, end, ';{')):
                self.hits.add((self.line(m.start()), f'overwrite: a failed read of `{path}` passes for an empty file, and line '
                                                     f'{self.line(call)} writes it back: read through files::read_or_empty and stop '
                                                     'on its error, or say why on a `// lossy:` comment'))
            return

    def check(self):
        for m in self.writer.finditer(self.code):
            self.check_write(m.start(), close(self.code, m.end() - 1), f'`{re.sub(chr(92) + "s+", "", m.group())}..)`')
        for m in FN.finditer(self.code):
            body = until(self.code, m.end(), '{;')
            if self.code[body:body + 1] == '{':
                self.check_fn(body + 1, close(self.code, body))


def check_all(texts):
    """Each shipped file of texts ({path: text}), checked."""
    shipped, tests = {}, []
    for path, text in texts.items():
        if is_rust_test_file(path) or '/tests/' in path or FILE_TEST.search(text):
            continue
        code, words, mods = strip_test_items(*rust_code(text))
        shipped[path] = (text, code, words)
        tests += test_module_paths(path, mods)
    shipped = {p: v for p, v in shipped.items() if not any(p == t + '.rs' or p.startswith(t + '/') for t in tests)}
    names = {n for _, code, _ in shipped.values() for n in WRITER.findall(code)}
    writer = re.compile(r'(?<![.\w:])(?:\w+\s*::\s*)*(?:fs::write|File::create' + ''.join(f'|{n}' for n in sorted(names)) + r')\s*\(')
    readers = {(module(p), m[1]) for p, (_, code, _) in shipped.items() for m in READER.finditer(code) if m[2] == m[3]}
    out = []
    for path, (text, code, words) in sorted(shipped.items()):
        f = File(path, text, code, words, writer, readers)
        f.check()
        out.append(f)
    return out


# The controls. Each is the body of a fn with a `p: &Path`, or whole items when it holds a `fn` of its own, beside FILES.
FILES = 'pub fn replace(path: &Path, text: impl AsRef<[u8]>) -> std::io::Result<()> { write_new(path, text)?; Ok(()) }'
FAULTS = {
    'write': {
        'let _ =': 'let _ = std::fs::write(p, "x");',
        'typed let _': 'let _: std::io::Result<()> = fs::write(p, "x");',
        'drop': 'drop(fs::write(p, "x"));',
        '.ok()': 'agent_core::files::replace(p, "x").ok();',
        '.unwrap_or_default()': 'fs::write(p, "x").unwrap_or_default();',
        'over lines': 'let _ = fs::create_dir_all(d)\n    .and_then(|()| fs::write(p, "x"));',
        'an opened file': 'if let Ok(mut f) = OpenOptions::new().append(true).open(p) {\n    let _ = writeln!(f, "x");\n}',
        'write_all': 'let mut f = File::create(p)?;\nlet _ = f.write_all(b"x");',
        'a writer of ours': 'fn save_it(f: &Path, s: &str) -> std::io::Result<()> { fs::write(f, s) }\nfn a(p: &Path) { let _ = save_it(p, "x"); }',
        'a lossy with no reason': '// lossy:\nlet _ = fs::write(p, "x");',
        'a lossy in a string': 'let _ = fs::write(p, "// lossy: x");',
    },
    'overwrite': {
        'push and write': 'let mut s = fs::read_to_string(p).unwrap_or_default();\ns.push_str("x");\nfs::write(p, s)?;',
        'if let Ok': 'let mut s = String::new();\nif let Ok(t) = fs::read_to_string(p) {\n    s.push_str(&t);\n}\ns.push_str("x");\nfs::write(p, s)?;',
        'match Err': 'let s = match fs::read_to_string(p) {\n    Ok(t) => t,\n    Err(_) => String::new(),\n};\nfs::write(p, format!("{s}x"))?;',
        'through a name': 'let old = fs::read(p).unwrap_or_default();\nlet all = [old, b"x".to_vec()].concat();\nagent_core::files::replace(p, all)?;',
        'nested': 'fs::write(p, fs::read_to_string(p).unwrap_or_default() + "x")?;',
        'a tmp and a rename': 'let s = fs::read_to_string(p).unwrap_or_default();\nfs::write(&tmp, format!("{s}x"))?;\nfs::rename(&tmp, p)?;',
        'a created file': 'let s = fs::read_to_string(p).unwrap_or_default();\nlet mut f = File::create(p)?;\nf.write_all(s.as_bytes())?;',
        'a checked read dropped': 'let s = agent_core::files::read_or_empty(p).unwrap_or_default();\nfs::write(p, format!("{s}x"))?;',
        'a reader of ours': 'fn slurp(f: &Path) -> String { fs::read_to_string(f).unwrap_or_default() }\nfn a(p: &Path) { let s = slurp(p); fs::write(p, s + "x")?; }',
        'a lossy reader': 'fn slurp(f: &Path) -> String { fs::read(f).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default() }\n'
                          'fn a(p: &Path) { let s = slurp(p); fs::write(p, s + "x")?; }',
    },
}
GOOD = {
    'passed on': 'fs::write(p, "x")?;',
    'returned': 'fs::write(p, "x")',
    'reported': 'agent_core::files::report_write(p, fs::write(p, "x"));',
    'looked at': 'if let Err(e) = fs::write(p, "x") {\n    eprintln!("{e}");\n}',
    'a reason above': '// lossy: a cache, read again next time.\nlet _ = fs::write(p, "x");',
    'a reason beside': 'let _ = fs::write(p, "x"); // lossy: a cache',
    'no content': 'let _ = fs::remove_file(p);\nlet _ = fs::create_dir_all(p);',
    "a child's stdin": 'let _ = child.stdin.take().unwrap().write_all(b"x");\nlet _ = writeln!(out, "x");',
    'only a string': 'say("let _ = fs::write(p, x);"); // let _ = fs::write(p, x);',
    'a test': '#[cfg(test)]\nmod tests { fn a(p: &Path) { let _ = fs::write(p, "x"); } }',
    'a checked read': 'let s = agent_core::files::read_or_empty(p)?;\nfs::write(p, s + "x")?;',
    'a read passed on': 'let s = fs::read_to_string(p)?;\nfs::write(p, s + "x")?;',
    'a failed read ends the fn': 'let Ok(s) = fs::read_to_string(p) else { return };\nfs::write(p, s + "x")?;',
    'a write of a good read only': 'if let Ok(s) = fs::read_to_string(p) {\n    fs::write(p, s + "x")?;\n}',
    'a stamp compared': 'let was = fs::read_to_string(p).unwrap_or_default();\nif was != now {\n    fs::write(p, now)?;\n}',
    'a cache rebuilt': 'if let Ok(t) = fs::read_to_string(p) {\n    return t;\n}\nlet t = build();\nfs::write(p, &t)?;',
    'another file': 'let s = fs::read_to_string(p).unwrap_or_default();\nfs::write(q, s)?;',
    'a read with a reason': '// lossy: lasts one menu.\nlet s = fs::read_to_string(p).unwrap_or_default();\nfs::write(p, s + "x")?;',
}


def controls_hold():
    """Whether each planted fault is found, as its own kind and nothing else, and each planted good form passes."""
    def kinds(body):
        text = body if re.search(r'\bfn\b', body) else 'fn a(p: &Path) {\n' + body + '\n}'
        return [what.split(':')[0] for f in check_all({'src/files.rs': FILES, 'src/control.rs': text}) for _, what in f.hits]
    bad = [f'{kind}, {name}: wanted one, found {found}' for kind, cases in FAULTS.items() for name, body in cases.items()
           if (found := kinds(body)) != [kind]]
    bad += [f'good, {name}: found {found}' for name, body in GOOD.items() if (found := kinds(body))]
    for b in bad:
        print(f'lint-lost-io self-test: {b}', file=sys.stderr)
    return not bad


def main(argv):
    if argv == ['--self-test']:
        return 0 if controls_hold() else 1
    if argv not in ([], ['--count']):
        print(__doc__, file=sys.stderr)
        return 2
    files = subprocess.run(['git', 'ls-files', '-z', '--', f'{ROOT}/*.rs'], stdout=subprocess.PIPE, check=True).stdout.decode().split('\0')
    texts = {}
    for path in filter(os.path.isfile, files):
        with open(path, encoding='utf-8') as f:
            texts[path] = f.read()
    seen = check_all(texts)
    if not seen:
        print(f'lint-lost-io: no Rust file read under {ROOT}', file=sys.stderr)
        return 1
    for f in seen:
        for line, what in sorted(f.hits):
            print(f'{f.path}:{line}: {what}')
    if argv:
        print(f"{len(seen)} files, {sum(f.seen['write'] for f in seen)} writes, {sum(f.seen['read'] for f in seen)} reads, "
              f"{sum(f.reasons for f in seen)} lossy reasons, {sum(len(f.hits) for f in seen)} faults")
    return 1 if any(f.hits for f in seen) else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
