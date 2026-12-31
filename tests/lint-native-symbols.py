#!/usr/bin/env python3
"""A Rust crate declares no Linux-only libc symbol outside a `cfg(target_os = "linux")`: tests/lint.sh rule 19.

An `extern "C"` block names a symbol and trusts the linker to find it. `cargo check` and every Linux test run never
look, so memfd_create in fleet's kept.rs (dotfiles#6729) passed CI for a week while every macOS `cargo build` died at
the link on `Undefined symbols _memfd_create`, and dotfiles-autopull on the mac-mini held main at 952c339d for 919
passes (hc-2521). A declaration of a symbol in LINUX_ONLY must have `#[cfg(target_os = "linux")]` (or an `any(...)` or
`all(...)` that names it) on the declaration or on the `extern` line above it, which is also where its macOS path is
gated off. Add a symbol to LINUX_ONLY when a build on the mini names it as undefined.

Usage: lint-native-symbols.py [FILE...]   (default: every .rs under .local/src; prints file:line: symbol per
       offender; exit 1 when any)
       lint-native-symbols.py --self-test   (the negative control: an ungated symbol must fail, a gated one pass)
"""
import re
import subprocess
import sys

# mechanism: libc functions glibc has and macOS's libSystem does not.
LINUX_ONLY = {
    'memfd_create', 'inotify_init', 'inotify_init1', 'inotify_add_watch', 'inotify_rm_watch',
    'epoll_create', 'epoll_create1', 'epoll_ctl', 'epoll_wait', 'epoll_pwait', 'eventfd', 'signalfd', 'timerfd_create',
    'timerfd_settime', 'pidfd_open', 'pidfd_send_signal', 'sched_setaffinity', 'sched_getaffinity', 'prctl', 'pipe2',
    'accept4', 'splice', 'vmsplice', 'tee', 'copy_file_range', 'fallocate', 'getrandom', 'close_range', 'renameat2',
    'statx', 'mremap', 'syncfs', 'setns', 'unshare', 'sysinfo', 'malloc_usable_size', 'mallopt', 'malloc_trim',
    'gettid', 'memrchr', 'sendfile64', 'fopen64', 'open64', 'lseek64', 'stat64', 'fstat64', 'readdir64',
}
EXTERN = re.compile(r'^\s*(?:unsafe\s+)?extern\s+"C"\s*\{')
DECL = re.compile(r'(?:^|[;{\s])(?:pub(?:\([a-z]+\))?\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(')
GATE = re.compile(r'#\[cfg\((?!.*\bnot\()[^\]]*\btarget_os\s*=\s*"linux"')
ATTR = re.compile(r'^\s*(?:#\[|//|$)')


def gated(lines, at):
    """True when an attribute directly above line `at` (attributes, comments and blanks only) gates it to Linux."""
    k = at - 1
    while k >= 0 and ATTR.match(lines[k]):
        if GATE.search(lines[k]):
            return True
        k -= 1
    return False


def enclosed(lines, at):
    """True when a block that holds line `at` (a less indented line before it, ending in `{`) is gated to Linux."""
    indent = len(lines[at]) - len(lines[at].lstrip())
    for k in range(at - 1, -1, -1):
        cur = len(lines[k]) - len(lines[k].lstrip())
        if lines[k].strip() and not ATTR.match(lines[k]) and cur < indent:
            if lines[k].rstrip().endswith('{') and gated(lines, k):
                return True
            indent = cur
    return False


def offenders(text):
    """(line number, symbol) of each ungated declaration of a LINUX_ONLY symbol in an extern block."""
    lines = text.splitlines()
    out = []
    i = 0
    while i < len(lines):
        if not EXTERN.match(lines[i]):
            i += 1
            continue
        block_gated = gated(lines, i) or enclosed(lines, i)
        depth = lines[i].count('{') - lines[i].count('}')
        j = i
        while j < len(lines):
            line = lines[j] if j > i else lines[j].split('{', 1)[1]
            for m in DECL.finditer(line):
                if m.group(1) in LINUX_ONLY and not block_gated and not gated(lines, j):
                    out.append((j + 1, m.group(1)))
            if j > i:
                depth += lines[j].count('{') - lines[j].count('}')
            if depth <= 0:
                break
            j += 1
        i = j + 1
    return out


def negative_control():
    bad = 'extern "C" {\n    fn memfd_create(name: *const c_char, flags: u32) -> i32;\n}\n'
    gated = 'extern "C" {\n    #[cfg(target_os = "linux")]\n    fn memfd_create(name: *const c_char, flags: u32) -> i32;\n}\n'
    block = '#[cfg(target_os = "linux")]\nextern "C" {\n    fn inotify_init1(flags: i32) -> i32;\n}\n'
    neg = '#[cfg(not(target_os = "linux"))]\nextern "C" {\n    fn memfd_create(n: i32) -> i32;\n}\n'
    neighbour = 'extern "C" {\n    #[cfg(target_os = "linux")]\n    fn inotify_init1(f: i32) -> i32;\n    fn memfd_create(n: i32) -> i32;\n}\n'
    oneline = 'extern "C" { fn memfd_create(n: i32) -> i32; }\n'
    other = 'extern "C" {\n    fn dup2(from: i32, to: i32) -> i32;\n}\n'
    ok = (all(offenders(t) for t in (bad, neg, neighbour, oneline)) and not offenders(gated) and not offenders(block) and not offenders(other))
    if not ok:
        print('lint-native-symbols self-test: the planted ungated symbol passed, or a gated one failed', file=sys.stderr)
    return 0 if ok else 1


def main(argv):
    if argv == ['--self-test']:
        return negative_control()
    files = argv or subprocess.run(['git', 'ls-files', '.local/src/*.rs'], capture_output=True, text=True,
                                   check=True).stdout.split()
    bad = 0
    for f in files:
        with open(f, encoding='utf-8', errors='replace') as fh:
            for n, sym in offenders(fh.read()):
                print(f'{f}:{n}: {sym}')
                bad = 1
    return bad


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
