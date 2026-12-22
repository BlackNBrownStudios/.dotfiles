#!/usr/bin/env bats
# skill-drift --docs: DEADPATH, NOCMD, ADMIT, KNOB, LINEREF and WORDS over the global doc set (and --words, WORDS over one checkout's tracked files), the deterministic
# baseline the nightly docs-cleanup pass starts from. Each test builds a doc with a
# real and a dead reference and asserts only the dead one is reported.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  DRIFT="$REPO_ROOT/.local/bin/skill-drift"
  mkdir -p "$HOME/real"
}

@test "a dead path is reported with its doc and line, a live one is not" {
  printf '# doc\nSee ~/real for it.\nAnd ~/gone/file.md too.\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs
  assert_failure 1
  assert_output --partial '~/gone/file.md'
  assert_output --partial '(line 3)'
  refute_output --partial '~/real '
  assert_output --partial '1 finding(s) across 1 doc(s)'
}

@test "a command missing from PATH inside a bash fence is NOCMD" {
  printf '```bash\nno-such-tool-xyz --flag\nls -la\n```\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  assert_failure 1
  run jq -r '.findings[] | "\(.type) \(.item)"' <<< "$output"
  assert_output 'NOCMD no-such-tool-xyz'
}

@test "a clean doc set exits 0 and json names the doc count" {
  printf 'Only ~/real here.\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  assert_success
  run jq -r '"\(.docs) \(.drift)"' <<< "$output"
  assert_output '1 0'
}

@test "an empty doc set refuses to report success" {
  DRIFT_DOCS="$HOME/missing.md" run "$DRIFT" --docs
  assert_failure 2
}

@test "a placeholder path is checked by its concrete directory only" {
  # Cut at the <, `p<N>/` read as a missing `~/real/p`; a brace list still
  # names its dead directory.
  printf 'Save to `~/real/p<N>/`, `~/real/{a,b}.md` and `~/gone/{a,b}.md`.\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  run jq -r '.findings[] | .item' <<< "$output"
  assert_output '~/gone'
}

@test "comments, heredoc bodies and multi-line quoted strings in a fence are not commands" {
  printf '%s\n' '```bash' \
    '# invert a binding / swap two verbs' \
    "gh api graphql -f query='" \
    '  number' \
    "'" \
    "cat <<'EOF' > ~/x" \
    'changelog -- not a tool' \
    'EOF' \
    'no-such-tool-xyz --flag' \
    '```' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  run jq -r '.findings[] | select(.type == "NOCMD") | .item' <<< "$output"
  # negative control: the real missing tool after them is still found
  assert_output 'no-such-tool-xyz'
}

@test "a shell function the doc defines is not NOCMD, a missing tool beside it is" {
  printf '%s\n' '```bash' \
    'mem0() { curl -fsS "$@"; }' \
    'mem0 -X POST "$URL/search"' \
    'function ui-bounds { :; }' \
    'ui-bounds --text x' \
    'no-such-tool-xyz --flag' \
    'deploy-xyz --now' \
    '```' \
    '```js' \
    'deploy-xyz() { }' \
    '```' \
    'Prose naming lint-xyz() is not a definition either.' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  run jq -r '[.findings[] | select(.type == "NOCMD") | .item] | sort | join(" ")' <<< "$output"
  # a definition in a js fence does not excuse deploy-xyz in the bash fence
  assert_output 'deploy-xyz no-such-tool-xyz'
}

@test "an @ is part of a path (agentctl@.service), a dead one keeps it in the report" {
  touch "$HOME/real/agentctl@.service"
  printf 'Unit `~/real/agentctl@.service` and `~/real/gone@.service`.\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  run jq -r '.findings[] | .item' <<< "$output"
  # negative control: the missing unit is still found, whole
  assert_output '~/real/gone@.service'
}

@test "a space is part of a path inside backticks only" {
  mkdir -p "$HOME/real/App Support"
  touch "$HOME/real/App Support/x.md"; mkdir -p "$HOME/real/Bare Dir"; touch "$HOME/real/Bare Dir/z.md"
  printf '%s\n' \
    'In ticks `~/real/App Support/x.md` and `~/real/App Support/x.md --flag`.' \
    'Bare ~/real/Bare Dir/z.md is cut at the space.' \
    'Dead in ticks `~/real/Nope Dir/y.md`.' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  run jq -r '[.findings[] | .item] | sort | join(" ")' <<< "$output"
  # the live spans pass; the bare line and the dead span are still reported
  assert_output '~/real/Bare ~/real/Nope'
}

@test "a spaced backtick path works in the \$HOME form and with several trailing words" {
  mkdir -p "$HOME/real/App Support"
  touch "$HOME/real/App Support/x.md"
  printf '%s\n' \
    'Home form `$HOME/real/App Support/x.md` and `~/real/App Support/x.md then more words`.' \
    'Dead with words `$HOME/real/Nope Dir/y.md and more`.' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  run jq -r '[.findings[] | .item] | join(" ")' <<< "$output"
  assert_output '~/real/Nope'
}

@test "another host's path is not a dead path: scp-style host:~/ and ~/Library off macOS" {
  [ "$(uname -s)" != Darwin ] || skip "~/Library is checked on macOS"
  printf 'Token at `mac-mini:~/gone/token`.\nOpen ~/Library/Application Support/X.\nBut ~/gone/here is dead.\nPATH=$HOME/gone/a:~/gone/b\nFiles:~/gone/c\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  assert_failure 1
  run jq -r '.findings[] | "\(.type) \(.item)"' <<< "$output"
  assert_output "$(printf 'DEADPATH ~/gone/a\nDEADPATH ~/gone/b\nDEADPATH ~/gone/c\nDEADPATH ~/gone/here')"
}

# KNOB reads the defaults from the scripts beside skill-drift, so the test takes the
# real default from the script rather than restating it.
knob_default() { grep -oE "^: \"\\\$\\{$1:=[0-9]+" "$REPO_ROOT/.local/src/fleet-dispatch/fleet-dispatch" | grep -oE '[0-9]+$'; }

@test "KNOB: a number that is not the knob's effective value is reported, the right one is not" {
  def=$(knob_default DISPATCH_CANARY_IDLE_MIN)
  [ -n "$def" ]
  mkdir -p "$HOME/.config/agentctl/agents"
  printf 'DISPATCH_STARVED_MIN=30\n' > "$HOME/.config/agentctl/agents/fleet-dispatch.conf"
  printf '%s\n' \
    'Page at `DISPATCH_STARVED_MIN` (50) while here.' \
    'A canary hold lasts `DISPATCH_CANARY_IDLE_MIN` ('"$def"').' \
    'A canary hold lasts DISPATCH_CANARY_IDLE_MIN (default '"$((def + 1))"').' \
    'Present wait is DISPATCH_STARVED_MIN is 30.' \
    'At night `DISPATCH_STARVED_MIN` is 40.' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  run jq -r '[.findings[] | select(.type == "KNOB") | "\(.item) \(.detail)"] | join("\n")' <<< "$output"
  # a conf-only knob reads the conf (fleet-dispatch holds no default for its tuning), a default-only knob
  # uses its default, and a number that ends the sentence is still read
  assert_output "$(printf 'DISPATCH_STARVED_MIN states 50, the effective value is 30 (default none) (line 1)\nDISPATCH_CANARY_IDLE_MIN states %s, the effective value is %s (default %s) (line 3)\nDISPATCH_STARVED_MIN states 40, the effective value is 30 (default none) (line 5)' "$((def + 1))" "$def" "$def")"
}

@test "KNOB: a bare name, a unit, a per-lane knob and a claim naming the conf pass" {
  def=$(knob_default DISPATCH_CANARY_IDLE_MIN)
  mkdir -p "$HOME/.config/agentctl/agents"
  printf 'DISPATCH_CANARY_IDLE_MIN=30\nLANE_CAP_XYZ=2\nSAME_CAP_XYZ=2\n' > "$HOME/.config/agentctl/agents/a.conf"
  printf 'LANE_CAP_XYZ=8\nSAME_CAP_XYZ=2\n' > "$HOME/.config/agentctl/agents/b.conf"
  printf '%s\n' \
    'Set `DISPATCH_CANARY_IDLE_MIN` to taste.' \
    'Held `DISPATCH_CANARY_IDLE_MIN` (30m) is a duration.' \
    'Each lane sets `LANE_CAP_XYZ` (8).' \
    'Two lanes set `SAME_CAP_XYZ` (5), one number each.' \
    'A fraction `DISPATCH_CANARY_IDLE_MIN` is 30.5 here.' \
    '`DISPATCH_CANARY_IDLE_MIN` ('"$def"'; the conf sets 30) live.' \
    '`DISPATCH_CANARY_IDLE_MIN` ('"$def"'; the conf sets 31) is wrong.' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  run jq -r '[.findings[] | select(.type == "KNOB") | .detail] | join("\n")' <<< "$output"
  # negative control: the claim with the wrong conf value is still caught
  assert_output "states $def with the conf at 31, the effective value is 30 (default $def) (line 7)"
}

@test "LINEREF: a path:N past the end of a real file is reported, by ~/ and by repo path" {
  printf 'a\nb\nc\n' > "$HOME/real/f.txt"
  mkdir -p "$HOME/repo/bin"
  git -C "$HOME/repo" init -q
  printf 'x\ny\n' > "$HOME/repo/bin/tool"
  printf '%s\n' \
    'See `~/real/f.txt:3` and `~/real/f.txt:4`.' \
    'A range ~/real/f.txt:2-9 and ~/real/f.txt:1-3.' \
    'Gone ~/gone/f.txt:9 is a dead path, not a line ref.' \
    'In repo `bin/tool:2` and `bin/tool:5`, another repo `src/x.ts:400`.' > "$HOME/repo/doc.md"
  DRIFT_DOCS="$HOME/repo/doc.md" run "$DRIFT" --docs --json
  run jq -r '[.findings[] | select(.type == "LINEREF") | .item] | sort | join(" ")' <<< "$output"
  assert_output 'bin/tool:5 ~/real/f.txt:2-9 ~/real/f.txt:4'
}

@test "ADMIT: a --from add with no --running is board-only, the passing forms are not" {
  printf '%s\n' \
    'Queue it: `agent-queue add --priority high --from board:p:<owner row> --slug x "t"`.' \
    'Take it: `agent-queue add --running --from board:p:1 "t"`.' \
    'Promote: `AGENT_QUEUE_PULL=dispatch agent-queue add --from board:p:2 "t"`: an env var admits nothing.' \
    'By hand: `agent-queue add --from human "t"`, or `agent-queue add --from <src> "t"`.' \
    'Shepherd: `agent-queue add --from shepherd "t"` files a board row (exit 5).' \
    '```bash' \
    'agent-queue add --project p \' \
    '  --from auto:x "t"' \
    '```' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  assert_failure 1
  run jq -r '[.findings[] | select(.type == "ADMIT") | "\(.item) \(.detail | split("`")[1])"] | join("\n")' <<< "$output"
  assert_output "$(printf 'doc.md:1 --from board:p:<owner row>\ndoc.md:3 --from board:p:2\ndoc.md:7 --from auto:x')"
}

# WORDS reads the Words section of $AGENTCTL_CONF/ARCHITECTURE.md; the fixture has two entries.
words_fixture() {
  mkdir -p "$HOME/ac/agents" "$HOME/bin"
  : > "$HOME/ac/agents/runner.conf"
  printf '#!/usr/bin/env bash\ncase "$1" in\n  fill|promote) echo ok ;;\nesac\n' > "$HOME/bin/flow-tool"
  chmod +x "$HOME/bin/flow-tool"
  printf '%s\n' '# Arch' '' '## Words' '' \
    '- `board`: the ranked list of rows. code: `flow-tool promote`; not: `backlog`, `ingest record`.' \
    '- `intake`: inbox to row. code: `agents/runner.conf`; not: -.' \
    '- `lane`: a kind of work, no code or not fields.' '' '## Related' \
    '- `x`: after the section. code: `no-such-tool`; not: `zzword`.' > "$HOME/ac/ARCHITECTURE.md"
  export AGENTCTL_CONF="$HOME/ac" PATH="$HOME/bin:$PATH"
}

@test "WORDS: a clean doc and live entry points report nothing" {
  words_fixture
  printf 'The board holds rows. `backlog` in a span and ingest.jsonl and ingest-prs are exempt.\n```\nbacklog in a fence\n```\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  assert_success
  run jq -r '.drift' <<< "$output"
  assert_output 0
}

@test "WORDS: a retired word in prose is reported with its replacement and first line (negative control)" {
  words_fixture
  printf '# doc\nThe Backlog is long.\nAn ingest record was written.\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  assert_failure 1
  run jq -r '.findings[] | select(.type == "WORDS") | "\(.item)|\(.detail)"' <<< "$output"
  assert_line 'backlog|retired: say `board` (ARCHITECTURE.md Words), 1 line(s), first at line 2'
  assert_line 'ingest record|retired: say `board` (ARCHITECTURE.md Words), 1 line(s), first at line 3'
}

@test "WORDS: a retired word in a lesson, or on an ignored line, is not reported" {
  words_fixture
  mkdir -p "$HOME/.agent/lessons"
  printf 'the backlog\n' > "$HOME/.agent/lessons/p.md"
  printf 'the backlog row skill-drift: ignore\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md
$HOME/.agent/lessons/p.md" run "$DRIFT" --docs
  assert_success
}

@test "WORDS: a code: entry point that does not exist is reported, a live one is not (negative control)" {
  words_fixture
  sed -i 's/flow-tool promote/flow-tool promot/; s#agents/runner.conf#agents/gone.conf#' "$HOME/ac/ARCHITECTURE.md"
  printf 'clean\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  assert_failure 1
  run jq -r '.findings[] | select(.type == "WORDS") | .item + ": " + .detail' <<< "$output"
  assert_line --partial 'board: code: `flow-tool promot` of `board` does not exist (no subcommand flow-tool promot)'
  assert_line --partial 'intake: code: `agents/gone.conf` of `intake` does not exist (no file agents/gone.conf)'
  refute_output --partial 'no-such-tool'
}

@test "WORDS: a real run that reads no Words entry is a finding, a fixture run is not" {
  mkdir -p "$HOME/ac"; printf '# Arch\n' > "$HOME/ac/ARCHITECTURE.md"
  printf 'clean\n' > "$HOME/doc.md"
  AGENTCTL_CONF="$HOME/ac" DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs
  assert_success
  AGENTCTL_CONF="$HOME/ac" DRIFT_DOCS= HOME="$HOME" run "$DRIFT" --docs
  assert_output --partial 'no Words entry with code: and not: was read'
}

@test "WORDS: a malformed entry and a phrase two entries retire are findings, not silence" {
  words_fixture
  sed -i '/^## Related/,$d' "$HOME/ac/ARCHITECTURE.md"
  printf '%s\n' '- `lane`: work. code: `agents/runner.conf`; not: `backlog` (see QUEUE.md)' \
    '- `chain`: runs. code: `agents/runner.conf`; not: `ingest record`.' >> "$HOME/ac/ARCHITECTURE.md"
  printf 'clean\n' > "$HOME/doc.md"
  DRIFT_DOCS="$HOME/doc.md" run "$DRIFT" --docs --json
  assert_failure 1
  run jq -r '.findings[] | select(.type == "WORDS") | .item + ": " + .detail' <<< "$output"
  assert_line --partial 'lane: line '
  assert_line --partial 'so it is not enforced'
  assert_line --partial 'which `board` already retires'
}

# The retired-name list --words and a real --docs run read: two names, an exempt changelog.
names_fixture() {
  printf '%s\n' '# a comment' 'exempt: **/CHANGELOG*' '' 'gone-tool | new-tool | 2026-12-05, test' \
    'OLD_KNOB | - | 2026-12-05, test' > "$HOME/retired"
  export SKILL_RETIRED="$HOME/retired"
  REPO="$HOME/repo"; mkdir -p "$REPO/lib"
  git -C "$REPO" init -q
}

@test "WORDS --words: a retired name in a code file is reported with its replacement (negative control)" {
  names_fixture
  printf '%s\n' 'x=1' 'run ~/.local/bin/gone-tool --now' 'gone-tool again' 'echo "${OLD_KNOB:-3}"' > "$REPO/lib/code.sh"
  git -C "$REPO" add -A
  run "$DRIFT" --words "$REPO"
  assert_failure 1
  assert_output --regexp 'lib/code\.sh +gone-tool +retired: say `new-tool` \(.*retired\), 2 line\(s\), first at line 2'
  assert_output --regexp 'lib/code\.sh +OLD_KNOB +retired: remove it, nothing replaces it .*1 line\(s\), first at line 4'
  assert_output --partial '2 finding(s), 2 retired name(s)'
}

@test "WORDS --words: a retired command with its flags is matched whole, the command alone is not" {
  names_fixture
  printf '%s\n' 'kb item add --plan | kb item plan | 2026-12-21, test' >> "$HOME/retired"
  printf '%s\n' 'kb item add --plan p.md' 'kb item add project=p' 'kb item add --planner' > "$REPO/lib/doc.md"
  git -C "$REPO" add -A
  run "$DRIFT" --words "$REPO"
  assert_failure 1
  assert_output --regexp 'lib/doc\.md +kb item add --plan +retired: say `kb item plan` .*1 line\(s\), first at line 1'
  refute_output --partial 'not enforced'
}

@test "WORDS --words: a longer name, an ignored line, an exempt file and an untracked file pass" {
  names_fixture
  printf '%s\n' 'gone-tool-two my-gone-tool OLD_KNOB_X' 'gone-tool # skill-drift: ignore' > "$REPO/lib/code.sh"
  printf 'gone-tool retired\n' > "$REPO/lib/CHANGELOG.md"
  git -C "$REPO" add -A
  printf 'gone-tool\n' > "$REPO/untracked.sh"
  run "$DRIFT" --words "$REPO"
  assert_success
  assert_output --partial '0 finding(s), 2 retired name(s)'
}

@test "WORDS --words: an empty list exits 2, no checkout and a bad list line are findings, not silence" {
  names_fixture
  printf '# nothing\n' > "$HOME/retired"
  run "$DRIFT" --words "$REPO"
  assert_failure 2
  assert_output --partial 'no retired name read'
  printf '%s\n' 'gone-tool | new-tool | x' 'gone-tool | other | y' 'half | line' > "$HOME/retired"
  mkdir -p "$HOME/plain"
  run "$DRIFT" --words "$HOME/plain"
  assert_failure 1
  assert_output --partial 'the retired-name scan did not run'
  assert_output --partial 'line 2 lists it a second time'
  assert_output --partial 'is not `name | say instead | when and why`'
}

@test "WORDS: a real --docs run also scans the public checkout's tracked files for retired names" {
  names_fixture
  printf 'gone-tool\n' > "$REPO/lib/code.sh"; git -C "$REPO" add -A
  mkdir -p "$HOME/.local/src/docs"; printf 'clean\n' > "$HOME/.local/src/docs/a.md"
  DRIFT_DOCS= DOTFILES="$REPO" DOTFILES_PRIVATE="$HOME/none" run "$DRIFT" --docs --json
  run jq -r '.findings[] | select(.type == "WORDS" and .item == "gone-tool") | .doc' <<< "$output"
  assert_output '~/repo/lib/code.sh'
}
