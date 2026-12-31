# lint-linux-ffi.awk FILE.rs... -> "<file>:<line>:<text>" for each extern "C" declaration of a Linux-only symbol
# that no Linux cfg gates: tests/lint.sh house rule 20. macOS has no such symbol, so the declaration alone fails the
# whole crate's link there, every binary at once: the mac-mini built no fleet tool from 2026-12-28, and its
# git-credential-forgejo answered nothing, for memfd_create and inotify (hc-2515).
#
# A declaration is gated when its file opens with #![cfg(target_os = "linux")], or when a #[cfg(...)] naming
# target_os = "linux" outside a not(...) sits on one of the 3 lines before its extern "C" line (the block's own
# attribute, or the attribute of the block that holds it, as agent-core heap.rs gates mallopt).
BEGIN {
    sym = "memfd_create|inotify_init1?|inotify_add_watch|inotify_rm_watch|epoll_create1?|epoll_ctl|epoll_wait|eventfd|signalfd|timerfd_create|timerfd_settime|pidfd_open|pidfd_send_signal|prctl|mallopt|sched_setaffinity|sched_getaffinity|getrandom|accept4|pipe2|dup3"
    decl = "^[[:space:]]*(pub(\\([a-z]+\\))?[[:space:]]+)?fn[[:space:]]+(" sym ")[[:space:]]*\\("
}
FNR == 1 { file_gate = 0; in_extern = 0; gated = 0; last_cfg = -10 }
/^#!\[cfg\(target_os = "linux"\)\]/ { file_gate = 1 }
/#\[cfg\(/ && /target_os = "linux"/ && !/not\([^)]*target_os = "linux"/ { last_cfg = FNR }
/extern "C"[[:space:]]*\{/ { in_extern = 1; gated = (FNR - last_cfg <= 3); next }
in_extern && /^[[:space:]]*\}/ { in_extern = 0; next }
in_extern && $0 ~ decl && !file_gate && !gated { print FILENAME ":" FNR ":" $0 }
