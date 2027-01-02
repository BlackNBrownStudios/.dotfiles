# What queue_doc.bats and queue_doc_overlay.bats both read: the queue's docs, and a repo's doors into it.

# doc_section <file> <heading>: the body under `## <heading>` or `### <heading>`, up to the next heading of its level or higher.
doc_section() {
  awk -v h="$2" '/^##+ / {n = index($0, " ") - 1; if (f && n <= l) exit; if (substr($0, n + 2) == h) {f = 1; l = n; next}} f' "$1"
}

# doc_refs_broken <repo>: each `agent-queue/docs/<file>.md "<Heading>"` reference in <repo>, `"<A>" and "<B>"` too,
# whose heading that file does not have; 1 when there is one. A quote may be escaped (a Rust or JSON string).
doc_refs_broken() {
  local refs at doc head bad=0
  refs=$(cd "$1" && grep -rIoE --exclude-dir={.git,target,node_modules,vendor} \
    'agent-queue/docs/[a-z-]+\.md`?\)?,? \\?"[A-Z][^"\]+\\?"((,| and|, and) \\?"[A-Z][^"\]+\\?")*' . |
    perl -ne 'next unless m{^\./(.*?):agent-queue/docs/([a-z-]+\.md)(.*)}; my ($f, $d, $r) = ($1, $2, $3); print "$f\t$d\t$1\n" while $r =~ /"([A-Z][^"\\]+)/g' | sort -u)
  [ -n "$refs" ] || { echo "no reference to a queue doc's heading found in $1: the pattern this check reads moved"; return 1; }
  while IFS=$'\t' read -r at doc head; do
    grep -qE '^##+ ' "$1/.local/src/agent-queue/docs/$doc" 2>/dev/null &&
      sed -nE 's/^##+ //p' "$1/.local/src/agent-queue/docs/$doc" | grep -qxF -- "$head" ||
      { echo "$at names $doc \"$head\", a heading it does not have"; bad=1; }
  done <<<"$refs"
  return "$bad"
}

# rust_const <NAME>: the value of fleet-lease's `const NAME: <type> = <value>;` ($FL).
rust_const() {
  sed -nE "s/^const $1: [^=]+ = (.*);( *\/\/.*)?$/\1/p" "$FL"
}

# door_files <doc>: the files the first column of its Doors tables names, one path a line. A path starts with a dot
# and has a slash, so a command in a backtick (`agent-queue add`) and a route (`/api/send`) are not one.
door_files() {
  doc_section "$1" Doors | grep -E '^\| ' | awk -F' [|] ' '{print $1}' | grep -oE '`\.[A-Za-z0-9_./-]+/[A-Za-z0-9_./-]+`' | tr -d '`' | sort -u
}

# doors_missing <repo> <doc>: each file of <repo> that files work, and has no row in <doc>; 1 when there is one.
doors_missing() {
  local found f bad=0
  found=$(perl "$PUB/tests/helpers/intake_callers.pl" "$1" | sort -u)
  [ -n "$found" ] || { echo "intake_callers.pl found no caller in $1"; return 1; }
  for f in $found; do
    grep -qxF "$f" <<<"$(door_files "$2")" || { echo "no Doors row: $f (add it to $2)"; bad=1; }
  done
  return "$bad"
}

# doors_gone <repo> <doc>: each file <doc>'s Doors names that <repo> does not have; 1 when there is one.
doors_gone() {
  local files f bad=0
  files=$(door_files "$2")
  [ -n "$files" ] || { echo "$2 names no file in its Doors tables"; return 1; }
  # -L too: a tracked link into a crate build (.local/bin/agent-queue) is in the repo while it dangles.
  for f in $files; do
    [ -e "$1/$f" ] || [ -L "$1/$f" ] || { echo "$2 Doors names a file that is gone: $f"; bad=1; }
  done
  return "$bad"
}

# job_runners <jobs.md>: each runner Job items names (`<runner>` (`agentctl-...`), one a line.
job_runners() {
  doc_section "$1" 'Job items' | grep -oE '`[a-z0-9-]+` \(`agentctl-[a-z0-9-]+' | sed -E 's/^`([^`]+)`.*/\1/' | sort -u
}
