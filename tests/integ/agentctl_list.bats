#!/usr/bin/env bats
# `agentctl list` must print every configured runner, whatever systemd prints.
#
# unit_next_run piped `systemctl list-timers` into an awk that exited on its first match.
# Once list-timers output outgrew the pipe buffer, systemctl took SIGPIPE, pipefail failed
# the pipeline, and set -e killed `list` after the first row - silently, rc 141.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # `list --json` asks agentctl-run what each runner takes.
  sandbox_agentctl_run
  mkdir -p "$HOME/.config/agentctl/agents"
  for n in alpha beta; do
    printf 'NAME=%s\nKIND=oneshot\nLANE=observe\nDESCRIPTION=\047purpose of %s\047\nEFFECT=none\nCOMMAND=true\nSCHEDULE=daily\n' "$n" "$n" \
      > "$HOME/.config/agentctl/agents/$n.conf"
  done
  # The matches come first, then far more than a pipe buffer of other timers.
  {
    echo 'Fri 2026-10-23 01:00:00 PDT 5h - - agentctl-alpha.timer agentctl@alpha.service'
    echo 'Fri 2026-10-23 02:00:00 PDT 6h - - agentctl-beta.timer agentctl@beta.service'
    for i in $(seq 1 4000); do
      echo "Fri 2026-10-23 03:00:00 PDT 7h - - filler-$i-padding-padding-padding.timer filler-$i.service"
    done
  } > "$NOTES_FIXTURE/systemctl.list-timers"
}

@test "list survives a large list-timers output and shows every runner with its next run" {
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --regexp '^  alpha +idle +- +Fri 01:00:00 +purpose of alpha$'
  assert_line --regexp '^  beta +idle +- +Fri 02:00:00 +purpose of beta$'
}

@test "list groups runners under their lane, in lane order, with the last verdict" {
  sed -i 's/^LANE=observe/LANE=deliver/' "$HOME/.config/agentctl/agents/beta.conf"
  mkdir -p "$AGENTCTL_STATE_DIR/alpha"
  printf WORKED > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --index 1 'deliver'
  assert_line --index 2 --regexp '^  beta '
  assert_line --index 3 'observe'
  assert_line --index 4 --regexp '^  alpha +idle +WORKED [0-9]+s +Fri 01:00:00 '
  refute_line 'learn'
}

@test "off the lease holder a singleton's row is the holder's, an every-node row this machine's; a holder that does not answer reads unread (ar-7982)" {
  # The workstation listed its own last tenure's verdicts for razer-laptop's lanes, days old.
  printf 'SCOPE=every-node\n' >> "$HOME/.config/agentctl/agents/beta.conf"
  mkdir -p "$AGENTCTL_STATE_DIR/alpha"
  printf WORKED > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  printf '#!/bin/sh\ncase "$1" in held) exit 1 ;; holder) echo razer ;; esac\n' > "$SANDBOX/bin/fleet-lease"
  printf '#!/bin/sh\necho "$*" >> "%s/hostrun.args"\n[ -z "$HOSTRUN_FAIL" ] || exit 255\nprintf "alpha\\trunning\\tOK 3m\\tSat 09:00:00\\nbeta\\tidle\\tOK 1d\\t-\\n"\n' "$SANDBOX" > "$SANDBOX/bin/fleet-host-run"
  chmod +x "$SANDBOX/bin/fleet-lease" "$SANDBOX/bin/fleet-host-run"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line 'fleet lease: its singleton lanes run on razer; their rows are read there'
  assert_line --regexp '^  alpha +running +OK 3m +Sat 09:00:00 +purpose of alpha$'
  assert_line --regexp '^  beta +idle +- +Fri 02:00:00 +purpose of beta$'
  assert_equal "$(cat "$SANDBOX/hostrun.args")" 'razer agentctl list --rows'
  # Negative control: the holder does not answer, and the stale local verdict is not shown.
  HOSTRUN_FAIL=1 run "$AGENTCTL_BIN" list
  assert_success
  assert_line 'fleet lease: razer holds it and gave no rows (no answer, or an agentctl with no list --rows), so its singleton lanes read unread'
  assert_line --regexp '^  alpha +unread +- +- +purpose of alpha$'
  refute_output --partial WORKED
  # A holder whose agentctl has no --rows prints its table, with no tab: no rows read, none claimed.
  printf '#!/bin/sh\necho "  alpha  running"\n' > "$SANDBOX/bin/fleet-host-run"
  run "$AGENTCTL_BIN" list
  assert_line --partial 'razer holds it and gave no rows'
  assert_line --regexp '^  alpha +unread +- +- +purpose of alpha$'
  # No holder known, or a holder named for this machine: this machine's rows, under a line saying so.
  printf '#!/bin/sh\ncase "$1" in held) exit 1 ;; holder) echo box ;; esac\n' > "$SANDBOX/bin/fleet-lease"
  FLEET_HOST=box run "$AGENTCTL_BIN" list
  assert_line "fleet lease: no holder known (fleet-lease status --lease fleet), so its singleton lanes show this machine's own rows"
  assert_line --regexp '^  alpha +idle +WORKED '
}

@test "list --rows is this machine's own rows, tab separated, with no lead or header" {
  mkdir -p "$AGENTCTL_STATE_DIR/alpha"
  printf WORKED > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  run "$AGENTCTL_BIN" list --rows
  assert_success
  assert_line --index 0 --regexp $'^alpha\tidle\tWORKED [0-9]+s\tFri 01:00:00$'
  assert_line --index 1 $'beta\tidle\t-\tFri 02:00:00'
  assert_equal "${#lines[@]}" 2
}

@test "a runner on the coordinate lane is listed under it, not invalid" {
  sed -i 's/^LANE=observe/LANE=coordinate/' "$HOME/.config/agentctl/agents/beta.conf"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --index 1 'coordinate'
  assert_line --index 2 --regexp '^  beta +idle '
  assert_line --index 3 'observe'
  refute_line 'invalid (reload skips these)'
}

@test "a conf with no LANE, or one outside the lanes, is listed as invalid with the reason (negative control)" {
  sed -i '/^LANE=/d' "$HOME/.config/agentctl/agents/alpha.conf"
  sed -i 's/^LANE=observe/LANE=misc/' "$HOME/.config/agentctl/agents/beta.conf"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line 'invalid (reload skips these)'
  assert_line --regexp '^  alpha +.*missing LANE'
  assert_line --regexp '^  beta +invalid LANE=misc'
}

@test "the lanes come from lanes.tsv: a new lane yes row is accepted and listed, a kind that is no lane is not" {
  printf 'triage\tsorts inboxes\tlabels\tyes\n' >> "$AGENTCTL_LANES_FILE"
  sed -i 's/^LANE=observe/LANE=triage/' "$HOME/.config/agentctl/agents/beta.conf"
  sed -i 's/^LANE=observe/LANE=session/' "$HOME/.config/agentctl/agents/alpha.conf"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line 'triage'
  assert_line --regexp '^  beta +idle '
  assert_line --regexp '^  alpha +invalid LANE=session \(coordinate deliver observe learn maintain triage\)'
}

@test "no lanes.tsv leaves no lane, and the reason names the file (negative control)" {
  rm "$AGENTCTL_LANES_FILE"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --regexp "^  alpha +invalid LANE=observe \(no lanes.tsv rows with lane yes at $AGENTCTL_LANES_FILE\)"
}

@test "a conf with no DESCRIPTION is invalid (negative control)" {
  sed -i '/^DESCRIPTION=/d' "$HOME/.config/agentctl/agents/alpha.conf"
  run "$AGENTCTL_BIN" list
  assert_line --regexp '^  alpha +.*missing DESCRIPTION'
}

@test "a KIND=call agent is listed as call and needs no COMMAND; its caller starts it, never agentctl" {
  printf 'NAME=judge\nKIND=call\nLANE=observe\nROLE=observe\nPRIORITY=low\nDESCRIPTION=\047a judge\047\nEFFECT=shadow\n' \
    > "$HOME/.config/agentctl/agents/judge.conf"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --regexp '^  judge +call +- +- +a judge$'
  run "$AGENTCTL_BIN" start judge
  assert_failure
  assert_output --partial 'agentctl-run --agent judge'
}

@test "a KIND=call agent's LAST is its newest calls.jsonl row by at, never a last-outcome no call writes (ar-7877)" {
  for n in judge other quiet off; do
    printf 'NAME=%s\nKIND=call\nLANE=observe\nROLE=observe\nPRIORITY=low\nDESCRIPTION=\047a judge\047\nEFFECT=shadow\n' "$n" \
      > "$HOME/.config/agentctl/agents/$n.conf"
  done
  # A stale verdict from before the agent was a call: list must not read it.
  mkdir -p "$AGENTCTL_STATE_DIR/judge" "$AGENTCTL_STATE_DIR/quiet"
  printf BLOCKED > "$AGENTCTL_STATE_DIR/judge/last-outcome"
  printf BLOCKED > "$AGENTCTL_STATE_DIR/quiet/last-outcome"
  # a disabled call agent reads off, and its LAST still comes from calls.jsonl
  printf 'ENABLED=no\n' >> "$HOME/.config/agentctl/agents/off.conf"
  mkdir -p "$AGENTCTL_STATE_DIR/off"
  printf BLOCKED > "$AGENTCTL_STATE_DIR/off/last-outcome"
  export AGENTCTL_CALLS="$BATS_TEST_TMPDIR/calls.jsonl"
  local new old
  new=$(date -Iseconds -d '-5 minutes'); old=$(date -Iseconds -d '-3 days')
  {
    printf '{"agent":"judge","at":"%s","exit":0,"is_error":false}\n' "$new"
    echo 'torn {line'
    # appended later but started earlier: `at` decides, not file order
    printf '{"agent":"judge","at":"%s","exit":1}\n' "$old"
    printf '{"agent":"other","at":"%s","exit":143}\n' "$new"
    printf '{"agent":"off","at":"%s","exit":0,"is_error":true}\n' "$new"
  } > "$AGENTCTL_CALLS"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --regexp '^  judge +call +OK [0-9]+m[0-9]+s +- +a judge$'
  assert_line --regexp '^  other +call +EXIT 143 [0-9]+m[0-9]+s +- +a judge$'
  assert_line --regexp '^  off +off +ERROR [0-9]+m[0-9]+s +- +a judge$'
  # negative control: no calls.jsonl row reads -, not the stale last-outcome
  assert_line --regexp '^  quiet +call +- +- +a judge$'
  refute_output --partial BLOCKED
  # a runner that is not a call still reads its last-outcome
  mkdir -p "$AGENTCTL_STATE_DIR/alpha"
  printf WORKED > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  run "$AGENTCTL_BIN" list
  assert_line --regexp '^  alpha +idle +WORKED '
}

@test "a conf with a ROLE and no PRIORITY is must; one outside must|low (off included) is invalid" {
  printf 'NAME=judge\nKIND=call\nLANE=observe\nROLE=observe\nDESCRIPTION=j\nEFFECT=shadow\n' \
    > "$HOME/.config/agentctl/agents/judge.conf"
  run "$AGENTCTL_BIN" list --json
  assert_success
  assert_equal "$(jq -r '.[] | select(.name == "judge") | .priority' <<<"$output")" must
  printf 'PRIORITY=high\n' >> "$HOME/.config/agentctl/agents/judge.conf"
  run "$AGENTCTL_BIN" list
  assert_line --regexp '^  judge +.*invalid PRIORITY=high'
  sed -i 's/^PRIORITY=high$/PRIORITY=off/' "$HOME/.config/agentctl/agents/judge.conf"
  run "$AGENTCTL_BIN" list
  assert_line --regexp '^  judge +.*invalid PRIORITY=off'
  sed -i 's/^PRIORITY=off$/PRIORITY=low/' "$HOME/.config/agentctl/agents/judge.conf"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --regexp '^  judge +call +- +- +j$'
  run "$AGENTCTL_BIN" list --json
  assert_equal "$(jq -r '.[] | select(.name == "judge") | .priority' <<<"$output")" low
}

@test "a conf with no ROLE that sets a PRIORITY is invalid: it launches no model, so nothing reads it" {
  printf 'PRIORITY=low\n' >> "$HOME/.config/agentctl/agents/alpha.conf"
  run "$AGENTCTL_BIN" list
  assert_line --regexp '^  alpha +.*invalid PRIORITY=low on a conf with no ROLE'
  sed -i '/^PRIORITY=/d' "$HOME/.config/agentctl/agents/alpha.conf"
  run "$AGENTCTL_BIN" list
  refute_line --partial 'invalid PRIORITY'
}

@test "a KIND=call agent with a SCHEDULE or no ROLE is invalid (negative control)" {
  printf 'NAME=judge\nKIND=call\nLANE=observe\nROLE=observe\nPRIORITY=low\nSCHEDULE=daily\nDESCRIPTION=x\n' \
    > "$HOME/.config/agentctl/agents/judge.conf"
  printf 'NAME=judge2\nKIND=call\nLANE=observe\nDESCRIPTION=x\n' > "$HOME/.config/agentctl/agents/judge2.conf"
  run "$AGENTCTL_BIN" list
  assert_line --partial 'no SCHEDULE or AUTOSTART'
  assert_line --partial 'missing ROLE'
  refute_line --regexp '^  judge2? +call'
}

@test "a conf with no EFFECT, or one outside the four, is invalid (negative control)" {
  sed -i '/^EFFECT=/d' "$HOME/.config/agentctl/agents/alpha.conf"
  sed -i 's/^EFFECT=none/EFFECT=maybe/' "$HOME/.config/agentctl/agents/beta.conf"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --regexp '^  alpha +.*missing EFFECT'
  assert_line --regexp '^  beta +invalid EFFECT=maybe'
}

@test "list --md is the catalog: one row per runner from the confs, model shown only when a model runs" {
  printf 'NAME=judge\nKIND=call\nLANE=deliver\nROLE=distill\nPRIORITY=low\nMODEL=m1\nDESCRIPTION=\047a | judge\047\nEFFECT=shadow\n' \
    > "$HOME/.config/agentctl/agents/judge.conf"
  printf 'NAME=writer\nKIND=oneshot\nLANE=learn\nROLE=curate\nPRIORITY=low\nCOMMAND=true\nSCHEDULE=daily\nENABLED=no\nDESCRIPTION=w\nEFFECT=acts\n' \
    > "$HOME/.config/agentctl/agents/writer.conf"
  printf 'NAME=mover\nKIND=oneshot\nLANE=deliver\nCOMMAND=true\nSCHEDULE=daily\nDESCRIPTION=m\nEFFECT=acts\nMODEL=x\nROUTE=r\n' \
    > "$HOME/.config/agentctl/agents/mover.conf"
  run "$AGENTCTL_BIN" list --md
  assert_success
  assert_line --index 0 '| Runner | Lane | Trigger | Role | Priority | Skill | Model | Effect | Purpose |'
  assert_line --index 2 '| judge | deliver | called by its caller | distill | low | - | m1 | shadow | a \| judge |'
  assert_line '| alpha | observe | `daily` | - | - | - | - | none | purpose of alpha |'
  assert_line '| writer | learn | `daily` (disabled) | curate | low | - | not in conf | acts | w |'
  # no ROLE launches no model, so an acting runner without one shows none, whatever MODEL or ROUTE say (ar-358)
  assert_line '| mover | deliver | `daily` | - | - | - | - | acts | m |'
}

# SKILL names the skill or command that owns a runner's job. The roots are fixtures, so the
# test needs neither the host's skills nor a private one.
skill_fixture() {
  export AGENTCTL_SKILLS_DIR="$BATS_TEST_TMPDIR/skills" AGENTCTL_COMMANDS_DIR="$BATS_TEST_TMPDIR/commands"
  mkdir -p "$AGENTCTL_SKILLS_DIR/dream" "$AGENTCTL_COMMANDS_DIR/my"
  : > "$AGENTCTL_SKILLS_DIR/dream/SKILL.md"
  : > "$AGENTCTL_COMMANDS_DIR/my/autopilot.md"
  : > "$AGENTCTL_COMMANDS_DIR/remember.md"
}

@test "SKILL resolving to a skill dir, a command or a namespaced command shows in the Skill column" {
  skill_fixture
  sed -i '/^NAME=/a SKILL=dream' "$HOME/.config/agentctl/agents/alpha.conf"
  sed -i '/^NAME=/a SKILL=my:autopilot' "$HOME/.config/agentctl/agents/beta.conf"
  printf 'NAME=gamma\nKIND=oneshot\nLANE=learn\nCOMMAND=true\nDESCRIPTION=g\nEFFECT=none\nSKILL=remember\n' \
    > "$HOME/.config/agentctl/agents/gamma.conf"
  run "$AGENTCTL_BIN" list --md
  assert_success
  assert_line '| alpha | observe | `daily` | - | - | dream | - | none | purpose of alpha |'
  assert_line '| beta | observe | `daily` | - | - | my:autopilot | - | none | purpose of beta |'
  assert_line --regexp '^\| gamma \| learn .* \| remember \|'
  refute_output --partial 'Invalid'
}

@test "a SKILL that resolves to nothing is flagged, and the runner stays valid (negative control)" {
  skill_fixture
  sed -i '/^NAME=/a SKILL=no-such-skill' "$HOME/.config/agentctl/agents/alpha.conf"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line 'skill not found (the runner still runs)'
  assert_line --regexp '^  alpha +SKILL=no-such-skill$'
  refute_line 'invalid (reload skips these)'
  run "$AGENTCTL_BIN" list --md
  assert_success
  assert_line '| alpha | observe | `daily` | - | - | no-such-skill (not found) | - | none | purpose of alpha |'
  refute_output --partial 'Invalid'
}

@test "a SKILL that is a path, a doubled colon or an empty directory is not found, a blank or unset SKILL is not flagged" {
  skill_fixture
  mkdir -p "$AGENTCTL_SKILLS_DIR/hollow"
  sed -i '/^NAME=/a SKILL=../skills/dream' "$HOME/.config/agentctl/agents/alpha.conf"
  sed -i '/^NAME=/a SKILL=my::autopilot' "$HOME/.config/agentctl/agents/beta.conf"
  printf 'NAME=gamma\nKIND=oneshot\nLANE=learn\nCOMMAND=true\nDESCRIPTION=g\nEFFECT=none\nSKILL=hollow\n' \
    > "$HOME/.config/agentctl/agents/gamma.conf"
  printf 'NAME=delta\nKIND=oneshot\nLANE=learn\nCOMMAND=true\nDESCRIPTION=d\nEFFECT=none\nSKILL=\n' \
    > "$HOME/.config/agentctl/agents/delta.conf"
  run "$AGENTCTL_BIN" list
  assert_success
  assert_line --regexp '^  alpha +SKILL=\.\./skills/dream$'
  assert_line --regexp '^  beta +SKILL=my::autopilot$'
  assert_line --regexp '^  gamma +SKILL=hollow$'
  refute_line --regexp '^  delta +SKILL='
}

@test "a SKILL in the caller's environment is not inherited by a conf that sets none" {
  skill_fixture
  SKILL=dream run "$AGENTCTL_BIN" list --md
  assert_success
  assert_line '| alpha | observe | `daily` | - | - | - | - | none | purpose of alpha |'
}

@test "an AUTOSTART or MODEL in the caller's environment is not inherited by a conf that sets none" {
  printf 'NAME=caller\nKIND=call\nLANE=learn\nROLE=judge\nPRIORITY=low\nDESCRIPTION=c\nEFFECT=none\n' > "$HOME/.config/agentctl/agents/caller.conf"
  AUTOSTART=yes SCHEDULE=daily MODEL=leaked run "$AGENTCTL_BIN" list --md
  assert_success
  refute_output --partial 'invalid conf'
  refute_output --partial 'KIND=call is started by its caller'
  refute_output --partial 'leaked'
}

@test "agentctl skill prints the conf's SKILL, and --dangling lists the ones that resolve to nothing" {
  skill_fixture
  sed -i '/^NAME=/a SKILL=dream' "$HOME/.config/agentctl/agents/alpha.conf"
  run "$AGENTCTL_BIN" skill alpha
  assert_success
  assert_output dream
  run "$AGENTCTL_BIN" skill beta
  assert_success
  assert_output ''
  run "$AGENTCTL_BIN" skill --dangling
  assert_success
  assert_output ''
  sed -i 's/^SKILL=.*/SKILL=no-such-skill/' "$HOME/.config/agentctl/agents/alpha.conf"
  run "$AGENTCTL_BIN" skill --dangling
  assert_failure
  assert_output 'alpha SKILL=no-such-skill'
  run "$AGENTCTL_BIN" skill no-such-agent
  assert_failure
}

@test "AGENTCTL_CONF_DIR points agentctl at another conf dir" {
  mkdir -p "$BATS_TEST_TMPDIR/other"
  printf 'NAME=zed\nKIND=oneshot\nLANE=learn\nCOMMAND=true\nDESCRIPTION=z\nEFFECT=none\n' > "$BATS_TEST_TMPDIR/other/zed.conf"
  AGENTCTL_CONF_DIR="$BATS_TEST_TMPDIR/other" run "$AGENTCTL_BIN" list --md
  assert_success
  assert_line --regexp '^\| zed \|'
  refute_output --partial '| alpha |'
}

@test "list --json gives each runner its priority, route and source, and an invalid conf only its name" {
  # A PRIORITY needs a ROLE; this one pins nothing, so each route is its harness's default.
  mkdir -p "$HOME/.config/agentctl/roles"
  printf 'ROLE_WRITE=no\nROLE_TASK=no\nROLE_BASH=no\nROLE_MCP=""\nROLE_MCP_DENY=""\nROLE_APPROVE=""\n' \
    > "$HOME/.config/agentctl/roles/plain.role"
  printf 'ROLE=plain\nPRIORITY=must\nHARNESS=codex\nMODEL=gpt-x\n' >> "$HOME/.config/agentctl/agents/alpha.conf"
  printf 'ROLE=plain\nPRIORITY=low\nSOURCE=codex-core\n' >> "$HOME/.config/agentctl/agents/beta.conf"
  printf 'NAME=gamma\nKIND=oneshot\n' > "$HOME/.config/agentctl/agents/gamma.conf"
  run "$AGENTCTL_BIN" list --json
  assert_success
  run jq -c '.[] | [.name, .priority, .harness, .route, .source, .route_transport, .invalid]' <<< "$output"
  assert_line '["alpha","must","codex","chatgpt","codex","openai-native",null]'
  assert_line '["beta","low","claude","subscription","codex-core","anthropic-native",null]'
  assert_line '["gamma",null,null,null,null,null,true]'
}

@test "list --json takes a role's model and route pins as agentctl-run does, and names a role that does not load" {
  mkdir -p "$HOME/.config/agentctl/roles"
  printf 'ROLE_WRITE=no\nROLE_TASK=no\nROLE_BASH=no\nROLE_MCP=""\nROLE_MCP_DENY=""\nROLE_APPROVE=""\nROLE_MODEL="pinned-model"\nROLE_ROUTE=role-route\n' \
    > "$HOME/.config/agentctl/roles/pinned.role"
  printf 'ROLE=pinned\nMODEL=conf-model\nPRIORITY=must\n' >> "$HOME/.config/agentctl/agents/alpha.conf"
  # A conf's own ROUTE still beats the role's default route; the role's model pin beats the conf's.
  printf 'ROLE=pinned\nROUTE=conf-route\nPRIORITY=low\n' >> "$HOME/.config/agentctl/agents/beta.conf"
  printf 'NAME=gamma\nKIND=oneshot\nLANE=observe\nDESCRIPTION=g\nEFFECT=none\nCOMMAND=true\nSCHEDULE=daily\nROLE=broken\nMODEL=conf-model\nPRIORITY=low\n' \
    > "$HOME/.config/agentctl/agents/gamma.conf"
  printf 'ROLE_WRITE=no\nROLE_MODEL=never-used\n' > "$HOME/.config/agentctl/roles/broken.role"
  run "$AGENTCTL_BIN" list --json
  assert_success
  run jq -c '.[] | [.name, .model, .route, (.role_error != null)]' <<< "$output"
  assert_line '["alpha","pinned-model","role-route",false]'
  assert_line '["beta","pinned-model","conf-route",false]'
  # negative control: a role that does not load pins nothing, and says why
  assert_line '["gamma","conf-model","subscription",true]'
}

@test "list --json names a failed agentctl-run resolve in resolve_error, apart from a run that pins nothing (ar-12222)" {
  # resolve HARNESS ROLE MODEL ROUTE: beta's role fails; alpha's prints a run that pins nothing.
  stub_bin agentctl-run 'case "$3" in
    broken) echo "agentctl-run: harnesses.json unreadable" >&2; exit 3 ;;
    *) echo "{\"model\":null,\"route\":null}" ;;
  esac'
  printf 'ROLE=fine\nPRIORITY=must\n' >> "$HOME/.config/agentctl/agents/alpha.conf"
  printf 'ROLE=broken\nPRIORITY=low\n' >> "$HOME/.config/agentctl/agents/beta.conf"
  run "$AGENTCTL_BIN" list --json
  assert_success
  run jq -c '.[] | [.name, .route, .resolve_error]' <<< "$output"
  assert_line '["beta",null,"exit 3: agentctl-run: harnesses.json unreadable"]'
  # negative control: a resolve that succeeds with nothing set carries no resolve_error
  assert_line '["alpha",null,null]'
}
