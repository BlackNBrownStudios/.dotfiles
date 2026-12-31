#!/usr/bin/env python3
"""The small helpers of the fleet's Rust each have one home (epic ar-10964, P11): a raw epoch read of the system clock,
a second `days_from_civil` or `stdout_of`, and a `$HOME` read that falls back to empty each live in one module, and
the rest of .local/src calls it. A copy outside the home fails here, so the next change cannot add a sixth one.

  lint-helpers.py               print each offence as `path:line: what`, exit 1 when there is one
  lint-helpers.py --self-test   the negative control: a planted copy of each must fail, a clean tree must pass

The homes: the clock is agent-core `now`/`now_secs` and fleet-base `clock::since_epoch` (whole seconds `clock::now`);
`days_from_civil` is agent-core's lib.rs; `stdout_of` is agent-core's cmd.rs and fleet-base's lib.rs (the same rule, the
second with the test seam); `$HOME` is agent-core's `paths::home_or_empty` (`home_or_empty_string`) and `session::home`.
A mtime read (`t.duration_since(UNIX_EPOCH)` on a file's time) is no clock read and is not matched.
"""
import glob
import os
import re
import sys
import tempfile

HERE = os.path.dirname(os.path.realpath(__file__))
sys.path[:0] = [HERE]  # python3 -I drops the script dir
from rust_text import rust_code  # noqa: E402  (tests/rust_text.py, beside this script)

ROOT = '.local/src'
CLOCK = re.compile(r'SystemTime\s*::\s*now\s*\(\s*\)\s*\.\s*duration_since\s*\(\s*(?:std\s*::\s*time\s*::\s*)?(?:SystemTime\s*::\s*)?UNIX_EPOCH')
DAYS = re.compile(r'\bfn\s+days_from_civil\b')
STDOUT = re.compile(r'\bfn\s+stdout_of\b')
HOME = re.compile(r'env\s*::\s*var(?:_os)?\s*\(\s*"HOME"\s*\)\s*\.\s*unwrap_or_default')

# rule name, pattern, the files that may hold it, what to say
RULES = (
    ('clock', CLOCK, {'agent-core/src/lib.rs', 'fleet-base/src/clock.rs'},
     'a raw epoch read of the system clock: call agent_core::now / now_secs, or fleet_base::clock::since_epoch for a fraction'),
    ('days_from_civil', DAYS, {'agent-core/src/lib.rs'}, 'a second days_from_civil: call agent_core::days_from_civil'),
    ('stdout_of', STDOUT, {'agent-core/src/cmd.rs', 'fleet-base/src/lib.rs'},
     'a second stdout_of: call fleet_base::stdout_of (agent_core::cmd::stdout_of below fleet-base), or name the other rule in the fn name'),
    ('home', HOME, {'agent-core/src/paths.rs'},
     '$HOME read and emptied again: call agent_core::paths::home_or_empty or home_or_empty_string'),
)


def scan(root):
    """`path:line: what` per offence under root/*/src."""
    hits = []
    for path in sorted(glob.glob(os.path.join(root, '*', 'src', '**', '*.rs'), recursive=True)):
        rel = os.path.relpath(path, root)
        text = open(path, encoding='utf-8').read()
        # the HOME pattern holds a string, which rust_code blanks; the others hold none, so the blanked text drops a comment's mention
        for name, pat, homes, why in RULES:
            if rel in homes:
                continue
            body = text if name == 'home' else rust_code(text)[0]
            for m in pat.finditer(body):
                line = body.count('\n', 0, m.start()) + 1
                if name == 'home' and text[text.rfind('\n', 0, m.start()) + 1:m.start()].lstrip().startswith('//'):
                    continue
                hits.append(f'{path}:{line}: {why}')
    return hits


def run_controls():
    """A clean tree passes, and each planted copy outside its home fails by name."""
    plants = {
        'clock': 'fn f() -> u64 { std::time::SystemTime::now()\n    .duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }\n',
        'days_from_civil': 'fn days_from_civil(y: i64, m: i64, d: i64) -> i64 { y + m + d }\n',
        'stdout_of': 'fn stdout_of(c: &mut Command) -> Option<String> { None }\n',
        'home': 'fn h() -> String { std::env::var("HOME").unwrap_or_default() }\n',
    }
    clean = ('// SystemTime::now().duration_since(UNIX_EPOCH) in a comment\n'
             'fn f(t: std::time::SystemTime) { t.duration_since(std::time::UNIX_EPOCH).ok(); }\n'
             '// std::env::var("HOME").unwrap_or_default()\n')
    bad = []
    with tempfile.TemporaryDirectory() as d:
        os.makedirs(os.path.join(d, 'tool', 'src'))
        with open(os.path.join(d, 'tool', 'src', 'lib.rs'), 'w') as f:
            f.write(clean)
        if scan(d):
            bad.append(f'the clean tree failed: {scan(d)}')
        for name, code in plants.items():
            with open(os.path.join(d, 'tool', 'src', 'lib.rs'), 'w') as f:
                f.write(clean + code)
            got = scan(d)
            if len(got) != 1:
                bad.append(f'a planted {name} gave {got}')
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
