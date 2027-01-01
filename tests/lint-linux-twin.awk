# lint-linux-twin.awk FILE.rs... -> "<file>:<line>:<text>" for a crate source whose Linux-only code has no macOS side:
# tests/lint.sh house rule 19. The whole file is gated, or an item is and no cfg in the file names not(... "linux").
# Its callers build everywhere, so one ungated call fails the whole crate on macOS, and a Mac's checkout stays behind.
# It counts per file: one not(linux) cfg clears every gated item in it.
# An extern "C" block is lint-linux-ffi.awk's, and a file's tests (from its #[cfg(test)] mod on) call nothing outside it.
function flush() { if (at && !twin) print at }
FNR == 1 { flush(); at = ""; held = ""; twin = 0; tests = 0; was_test = 0 }
held { if (!at && $0 !~ /^[[:space:]]*extern "C"/) at = held; held = "" }
was_test && /^(pub )?mod [a-z_]+ \{/ { tests = 1 }
{ was_test = /^#\[cfg\(test\)\]/ }
tests { next }
/^#!\[cfg\(target_os = "linux"\)\]/ { print FILENAME ":" FNR ":" $0; next }
/^[[:space:]]*#\[cfg\(.*target_os = "linux"/ {
    if ($0 ~ /not\(.*target_os = "linux"/) twin = 1
    else held = FILENAME ":" FNR ":" $0
}
END { flush() }
