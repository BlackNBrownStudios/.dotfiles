#!/usr/bin/env python3
"""The small helpers of the fleet's Rust each have one home (epic ar-10964, P11): a raw epoch read of the system clock,
a second `days_from_civil` or `stdout_of`, a `$HOME` read that falls back to empty, a `status(..)` read only for success
and a fn that prints `<tool>: <msg>` and gives an exit code each live in one module, and the rest of .local/src calls it. A copy outside the home fails here, so the next change cannot add a sixth one.

  lint-helpers.py               print each offence as `path:line: what`, exit 1 when there is one
  lint-helpers.py --self-test   the negative control: a planted copy of each must fail, a clean tree must pass

The homes: the clock is agent-core `now`/`now_secs` and fleet-base `clock::since_epoch` (whole seconds `clock::now`);
`days_from_civil` is agent-core's lib.rs; `stdout_of` is agent-core's cmd.rs and fleet-base's lib.rs (the same rule, the
second with the test seam); `$HOME` is agent-core's `paths::home_or_empty` (`home_or_empty_string`) and `session::home`;
"it ran and exited 0" is fleet-base's `succeeds`; the message and exit code is fleet's `die(tool, code, msg)`.
A mtime read (`t.duration_since(UNIX_EPOCH)` on a file's time) is no clock read and is not matched.

Test builders (epic ar-12361, P10): a hub-core fn or closure that makes a queue `Item` from its default or from `parse` is
hub-core's `queue/fixture.rs`; fleet's owner-item builders and queue item file writers belong in
fleet's `queue/fixture.rs` (`item_file`). A helper that calls the fixture is fine; another crate's `Item` is listed.
"""
import glob
import os
import re
import sys
import tempfile

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path[:0] = [HERE]  # python3 -I drops the script dir
from rust_text import ROOT, rust_code  # noqa: E402  (tests/rust_text.py, beside this script)

CLOCK = re.compile(r'SystemTime\s*::\s*now\s*\(\s*\)\s*\.\s*duration_since\s*\(\s*(?:\w+\s*::\s*)*UNIX_EPOCH')
DAYS = re.compile(r'\bfn\s+days_from_civil\b')
STDOUT = re.compile(r'\bfn\s+stdout_of\b')
HOME = re.compile(r'env\s*::\s*var(?:_os)?\s*\(\s*"HOME"\s*\)\s*\.\s*unwrap_or_default')
QITEM = re.compile(r'\bfn\s+\w+\s*\([^)]*\)\s*->\s*(?:crate\s*::\s*)?(?:queue\s*::\s*)?Item\s*\{\s*'
                   r'(?:Item\s*\{[^{}]*\.\.\s*(?:Item|Default)\s*::\s*default\s*\(\s*\)|(?:crate\s*::\s*)?(?:queue\s*::\s*)?parse\s*\()')
QCLOSURE = re.compile(r'\|[^|\n]*\|\s*(?:\{\s*(?:let\s+(?:mut\s+)?\w+\s*=\s*)?)?'
                      r'(?:crate\s*::\s*)?(?:(?:queue|owners)\s*::\s*)?Item\s*\{[^{}]*\.\.\s*'
                      r'(?:(?:(?:crate\s*::\s*)?(?:(?:queue|owners)\s*::\s*)?Item|Default)\s*::\s*)default\s*\(\s*\)')
QPARSECLOSURE = re.compile(r'\|[^|\n]*\|\s*(?:\{\s*)?(?:owners\s*::\s*)?Item\s*::\s*parse\s*\('
                           r'[^,]+,\s*&?\s*format!\s*\(')
QFILE = re.compile(r'\b(?:write|file)\s*\([^;]*?"slug: (?:\{\w+\}|[^\s\\"]+)\\n[^";]*?---')
QTEXT = re.compile(r'\blet\s+\w+\s*=\s*format!\s*\(\s*"slug: [^";]*?---')
QOWNER = re.compile(r'(?m)^(?P<indent>[ \t]*)fn\s+\w+\s*\([^)]*\)\s*->\s*(?:owners\s*::\s*)?Item\s*\{'
                    r'(?:(?!\n(?P=indent)\}).)*?(?:Item\s*::\s*parse\s*\(|Item\s*::\s*default\s*\()', re.S)
STATUS = re.compile(r'\b(?:fleet_base\s*::\s*|crate\s*::\s*)?(?<![.\w])status\s*\(')


def _reads(name, bang=''):
    """A closure that reads `.success()` of its one argument, its regex group called `name`."""
    return rf'\|\s*(?P<{name}>\w+)\s*\|\s*{bang}(?P={name})\s*\.\s*success\s*\(\s*\)\s*,?\s*'


# Each form where a failed start reads as a failure, as `succeeds` has it; `map_or(true, |s| s.success())` is another rule.
SUCCESS = re.compile(r'\s*(?:' + '|'.join((
    r'\.\s*is_ok_and\s*\(\s*' + _reads('a') + r'\)',
    r'\.\s*map_or\s*\(\s*false\s*,\s*' + _reads('b') + r'\)',
    r'\.\s*map_or\s*\(\s*true\s*,\s*' + _reads('c', '!') + r'\)',
    r'\.\s*map\s*\(\s*' + _reads('d') + r'\)\s*\.\s*unwrap_or(?:\s*\(\s*false\s*\)|_default\s*\(\s*\))',
    r'\.\s*map\s*\(\s*' + _reads('e', '!') + r'\)\s*\.\s*unwrap_or\s*\(\s*true\s*\)',
    r'\{\s*Ok\s*\(\s*(?P<f>\w+)\s*\)\s*if\s+(?P=f)\s*\.\s*success\s*\(\s*\)\s*=>[^{};]*?,\s*_\s*=>',
)) + ')')
HELD = re.compile(r'\blet\s+(\w+)\s*(?::[^=;]+)?=\s*\Z')
DIE = re.compile(r'\bfn\s+\w+\s*\([^)]*\)\s*->\s*i32\s*\{\s*eprintln!\s*\(\s*"(?:[^"{}]+|\{\w+\}): \{\w+\}"\s*,?\s*\)\s*;'
                 r'\s*\w+(?:\s*::\s*\w+)*\s*\}')


class Succeeds:
    """A `status(..)` call, its parentheses balanced, read only by a SUCCESS form: at once, or through the
    `let` that holds it when that is the name's one use in its block."""

    @staticmethod
    def finditer(code):
        for m in STATUS.finditer(code):
            depth, i = 1, m.end()
            while depth and i < len(code):
                depth += {'(': 1, ')': -1}.get(code[i], 0)
                i += 1
            if depth:
                continue
            held = HELD.search(code[max(0, m.start() - 200):m.start()])
            if SUCCESS.match(code, i) or held and Succeeds.one_read(code, i, held[1]):
                yield m

    @staticmethod
    def one_read(code, i, name):
        """The `let` ends at `i`, and the rest of its block names `name` once, to read its success."""
        if not re.compile(r'\s*;').match(code, i):
            return False
        depth, end = 1, i
        while depth and end < len(code):
            depth += {'{': 1, '}': -1}.get(code[end], 0)
            end += 1
        uses = list(re.compile(rf'(?<![.\w]){name}\b').finditer(code, i, end))
        return len(uses) == 1 and bool(SUCCESS.match(code, uses[0].end()))


# the fleet modules that build or read a queue item file: the ledger's and the Item's own
FLEET_QUEUE = ('fleet/src/queue/', 'fleet/src/queue_item/')
# rule name, pattern, the files that may hold it, what to say, the subtree it reads (None: all of .local/src)
RULES = (
    ('clock', CLOCK, {'agent-core/src/lib.rs', 'fleet-base/src/clock.rs'},
     'a raw epoch read of the system clock: call agent_core::now / now_secs, or fleet_base::clock::since_epoch for a fraction', None),
    ('days_from_civil', DAYS, {'agent-core/src/lib.rs'}, 'a second days_from_civil: call agent_core::days_from_civil', None),
    ('stdout_of', STDOUT, {'agent-core/src/cmd.rs', 'fleet-base/src/lib.rs'},
     'a second stdout_of: call fleet_base::stdout_of (agent_core::cmd::stdout_of below fleet-base), or name the other rule in the fn name', None),
    ('home', HOME, {'agent-core/src/paths.rs'},
     '$HOME read and emptied again: call agent_core::paths::home_or_empty or home_or_empty_string', None),
    # releases/page/flags.rs builds app_flags::Item, another type of that name.
    ('queue-item', QITEM, {'hub-core/src/queue/fixture.rs', 'hub-core/src/releases/page/flags.rs'},
     'a queue item builder of its own: build it with crate::queue::fixture::item (or parsed)', 'hub-core/src/'),
    # outbound.rs and project_lists.rs build outbound::Item, release_lists.rs app_flags::Item.
    ('queue-item-closure', QCLOSURE,
     {'hub-core/src/queue/fixture.rs', 'hub-core/src/releases/page/flags.rs', 'hub-core/src/project_lists.rs',
      'hub-core/src/release_lists.rs', 'hub-core/src/outbound.rs'},
     'a queue item builder closure of its own: build it with crate::queue::fixture::item and its setters', 'hub-core/src/'),
    ('queue-owner-item', QOWNER, {'fleet/src/queue/fixture.rs'},
     'a queue item builder of its own: use crate::queue::fixture::owned or parsed', FLEET_QUEUE),
    ('queue-owner-closure', QCLOSURE, {'fleet/src/queue/fixture.rs'},
     'a queue item builder closure of its own: use crate::queue::fixture::owned', FLEET_QUEUE),
    ('queue-owner-parse-closure', QPARSECLOSURE, {'fleet/src/queue/fixture.rs'},
     'a queue item parser closure of its own: use crate::queue::fixture::parsed', FLEET_QUEUE),
    ('queue-item-text', QTEXT, {'fleet/src/queue/fixture.rs'},
     'an item text builder of its own: use crate::queue::fixture::text', FLEET_QUEUE),
    ('queue-item-file', QFILE, {'fleet/src/queue/fixture.rs'},
     'an item file written by hand: write it with crate::queue::fixture::item_file (or item)', FLEET_QUEUE),
    ('succeeds', Succeeds, {'fleet-base/src/lib.rs'}, 'status(..) read only for success: call fleet_base::succeeds', None),
    ('die', DIE, {'fleet/src/lib.rs'}, 'a second die: call crate::die(tool, code, msg)', None),
)


def scan(root):
    """`path:line: what` per offence under root/*/src."""
    hits = []
    for path in sorted(glob.glob(os.path.join(root, '*', 'src', '**', '*.rs'), recursive=True)):
        rel = os.path.relpath(path, root)
        text = open(path, encoding='utf-8').read()
        code, words = rust_code(text)[:2]  # words: comments blanked, strings kept, for the patterns that read one
        for name, pat, homes, why, scope in RULES:
            if rel in homes or (scope and not rel.startswith(scope)):
                continue
            body = words if name in ('home', 'die', 'queue-item-file', 'queue-item-text') else code
            for m in pat.finditer(body):
                hits.append(f'{path}:{body.count(chr(10), 0, m.start()) + 1}: {why}')
    return hits


def run_controls():
    """A clean tree passes, and each planted copy outside its home fails by name."""
    lib = 'tool/src/lib.rs'
    plants = {
        'clock': (lib, 'fn f() -> u64 { std::time::SystemTime::now()\n    .duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }\n'),
        'days_from_civil': (lib, 'fn days_from_civil(y: i64, m: i64, d: i64) -> i64 { y + m + d }\n'),
        'stdout_of': (lib, 'fn stdout_of(c: &mut Command) -> Option<String> { None }\n'),
        'home': (lib, 'fn h() -> String { std::env::var("HOME").unwrap_or_default() }\n'),
        'queue-item': ('hub-core/src/x/tests.rs',
                       'fn item(slug: &str) -> Item {\n    Item {\n        slug: slug.into(),\n        ..Item::default()\n    }\n}\n'),
        'queue-item-closure': ('hub-core/src/x/tests.rs',
                               'fn t() { let item = |tags: &str| queue::Item {\n        tags: tags.into(),\n        ..Default::default()\n    }; }\n'),
        'queue-item-closure-typed': ('hub-core/src/y/tests.rs',
                                     'fn t() { let on = |s: &str| Item { slug: s.into(), ..Item::default() }; }\n'),
        'queue-item-map': ('hub-core/src/x/tests.rs',
                           'fn t() { rows.into_iter().map(|(state, slug)| Item { slug: slug.into(), state, ..Item::default() }).collect(); }\n'),
        'queue-item-closure-block': ('hub-core/src/x/tests.rs',
                                     'fn t() { let item = |slug: &str, set: fn(&mut Item)| { let mut i = Item { slug: slug.into(), ..Item::default() }; set(&mut i); i }; }\n'),
        'queue-item-closure-dyn': ('hub-core/src/x/tests.rs',
                                   'fn t() { let item = |state: State, f: &dyn Fn(&mut Item)| { let mut i = Item { state, ..Item::default() }; f(&mut i); i }; }\n'),
        'queue-item-text': ('fleet/src/queue/x.rs',
                            'fn item(slug: &str) { let head = format!("slug: {slug}\\nstatus: ok\\n---\\nx\\n"); write(p, head); }\n'),
        'queue-owner-default': ('fleet/src/queue/x.rs',
                                'fn item(slug: &str) -> owners::Item { owners::Item { slug: slug.into(), ..owners::Item::default() } }\n'),
        'queue-owner-closure': ('fleet/src/queue/x.rs',
                                'fn t() { let item = |slug: &str| owners::Item { slug: slug.into(), ..owners::Item::default() }; }\n'),
        'queue-owner-closure-block': ('fleet/src/queue/x.rs',
                                      'fn t() { let held = |task: &str| { let it = Item { task: task.into(), ..Item::default() }; it.holds_plan("/p") }; }\n'),
        'queue-owner-parse-closure': ('fleet/src/queue/x.rs',
                                     'fn t() { let it = |st: &str, head: &str| owners::Item::parse(st, &format!("{head}\\n---\\nt")).unwrap(); }\n'),
        'queue-item-literal': ('fleet/src/queue/x.rs',
                               'fn item(p: &Path) { std::fs::write(p, "slug: a\\n---\\nx\\n"); }\n'),
        'queue-item-renamed': ('fleet/src/queue/x.rs',
                               'fn item(p: &Path, step: &str) { file(p, &format!("slug: {step}\\n---\\nx\\n")); }\n'),
        'queue-owner-item': ('fleet/src/queue/x.rs',
                             'fn item(head: &str) -> Item { Item::parse("running", head).unwrap() }\n'),
        'queue-owner-item-own-module': ('fleet/src/queue_item/x.rs',
                                        'fn item(head: &str) -> Item { Item::parse("queued", head).unwrap() }\n'),
        'queue-item-file': ('fleet/src/queue/x.rs',
                            'fn item(p: &Path, slug: &str, head: &str) {\n    write(p, &format!("slug: {slug}\\n{head}---\\nt\\n"));\n}\n'),
        'succeeds': (lib, 'fn s(c: &mut Command) -> bool {\n    fleet_base::status(c.arg(f(")")))\n        .is_ok_and(|s| s.success())\n}\n'),
        'succeeds, held by a let': (lib, 'fn s(c: &mut Command) -> i32 {\n    let ok = fleet_base::status(c.arg("x"));\n'
                                   '    if !ok.is_ok_and(|s| s.success()) {\n        return 1;\n    }\n    0\n}\n'),
        'succeeds, by map_or': (lib, 'fn s(c: &mut Command) -> bool { status(c).map_or(false, |s| s.success()) }\n'),
        'succeeds, negated map_or': (lib, 'fn s(c: &mut Command) -> bool { status(c).map_or(true, |s| !s.success()) }\n'),
        'succeeds, by map': (lib, 'fn s(c: &mut Command) -> bool { status(c).map(|s| s.success()).unwrap_or(false) }\n'),
        'succeeds, negated map': (lib, 'fn s(c: &mut Command) -> bool {\n    fleet_base::status(c.arg("x"))\n'
                                 '        .map(|st| !st.success())\n        .unwrap_or(true)\n}\n'),
        'succeeds, by match': (lib, 'fn s(c: &mut Command) -> Result<(), String> {\n    match fleet_base::status(c) {\n'
                              '        Ok(s) if s.success() => Ok(()),\n        _ => Err("no".into()),\n    }\n}\n'),
        'die, its code a path': (lib, 'fn usage(why: &str) -> i32 {\n    eprintln!("{ME}: {why}");\n    fleet_base::EX_USAGE\n}\n'),
        'die': (lib, 'fn fail(msg: &str) -> i32 {\n    eprintln!("tool: {msg}");\n    1\n}\n'),
    }
    clean = ('// SystemTime::now().duration_since(UNIX_EPOCH) in a comment\n'
             'fn f(t: std::time::SystemTime) { t.duration_since(std::time::UNIX_EPOCH).ok(); }\n'
             '// std::env::var("HOME").unwrap_or_default()\n'
             # a helper over the fixture builds no item of its own
             'fn held(slug: &str) -> Item {\n    Item {\n        tags: "x".into(),\n        ..item(slug, State::Queued)\n    }\n}\n'
             'fn c() { let it = |s: &str| fixture::item(s, State::Queued).tags("x"); }\n'
             'fn e() { rows.into_iter().map(|(state, slug)| fixture::item(slug, state).project("p")).collect(); }\n'
             'fn f() { let it = |s: &str, set: fn(&mut Item)| { let mut i = fixture::item(s, State::Review); set(&mut i); i }; }\n'
             'fn g() { let held = |task: &str| { let it = Item { task: task.into(), ..fixture::owned("", "") }; it.holds_plan("/p") }; }\n'
             'fn d(p: &Path, slug: &str) { fixture::item_file(p, slug, "status: ok\\n", ""); }\n'
             'fn g(c: &mut Command) -> bool { fleet_base::status(c).inspect_err(|_| note()).is_ok_and(|s| s.success()) }\n'
             'fn h(c: &mut Command) -> i32 { let st = status(c); if st.as_ref().is_ok_and(|s| s.success()) { 0 } else { rc(st) } }\n'
             'fn k(c: &mut Command) -> i32 { let st = status(c); note(&st); i32::from(st.is_ok_and(|s| s.success())) }\n'
             'fn m(c: &mut Command) -> bool { status(c).map_or(true, |s| s.success()) }\n'
             'fn n(c: &mut Command) -> i32 { match status(c) { Ok(s) if s.success() => 0, Ok(_) => 1, Err(e) => rc(&e) } }\n'
             'fn die(msg: &str) -> i32 { crate::die("tool", 1, msg) }\n')
    bad = []
    with tempfile.TemporaryDirectory() as d:
        paths = sorted({rel for rel, _ in plants.values()})
        for rel in paths:
            os.makedirs(os.path.dirname(os.path.join(d, rel)), exist_ok=True)
            with open(os.path.join(d, rel), 'w') as f:
                f.write(clean)
        if scan(d):
            bad.append(f'the clean tree failed: {scan(d)}')
        for name, (rel, code) in plants.items():
            with open(os.path.join(d, rel), 'w') as f:
                f.write(clean + code)
            got = scan(d)
            if len(got) != 1:
                bad.append(f'a planted {name} gave {got}')
            with open(os.path.join(d, rel), 'w') as f:
                f.write(clean)
    for b in bad:
        print(f'lint-helpers self-test: {b}', file=sys.stderr)
    return not bad


def main(argv):
    if argv == ['--self-test']:
        return 0 if run_controls() else 1
    hits = scan(ROOT)
    print('\n'.join(hits))
    return 1 if hits else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
