# A test helper written again in Rust test code, `-v rule=` naming which: `scratch`, an `impl Drop for` whose drop
# removes a dir or file (the one guard is agent_core::scratch::Scratch, tests/lint.sh rule 20); `git`, a raw
# `Command::new("git")` (the one throwaway repo builder is agent_core::git_fixture, rule 22); `exec`, an exec mode
# set by hand, `from_mode(0o7..)` (the one fake program writer is agent_core::exec_stub::write_exec, rule 24). Test code is a file
# under tests/, a *_tests.rs, tests.rs or test_*.rs, or the body after `#[cfg(test)]` opens a `mod x {` (a
# `#[cfg(test)] mod x;` line or a test-only fn does not make the rest of the file a test).
FNR == 1 { t = (FILENAME ~ /(^|\/)(tests\/|[a-z_0-9]*_tests\.rs$|tests\.rs$|test_[a-z_0-9]*\.rs$)/); look = 0; pend = 0 }
pend && !/^[[:space:]]*#\[/ {
  if ($0 ~ /^[[:space:]]*(pub(\([a-z ]+\))? )?mod [a-z_0-9]+ *\{/) t = 1
  pend = 0
}
/#\[cfg\(test\)\]/ { pend = 1 }
rule == "git" && t && /Command::new\("git"\)/ { line = $0; sub(/^[[:space:]]+/, "", line); print FILENAME ":" FNR ": " line }
rule == "exec" && t && /from_mode\(0o7/ { line = $0; sub(/^[[:space:]]+/, "", line); print FILENAME ":" FNR ": " line }
rule == "scratch" && t && /impl Drop for / { look = 8; at = FNR; ty = $0; sub(/^[[:space:]]+/, "", ty) }
look > 0 {
  if ($0 ~ /remove_dir_all|remove_file/) { print FILENAME ":" at ": " ty; look = 0 } else look--
}
