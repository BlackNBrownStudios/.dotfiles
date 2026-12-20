#!/usr/bin/env bats
# A part of pick.bats (see its header): a change under tests/helpers outside the shared harness picks
# the tests it reaches, not the tier (ar-10251). Each case is a fixture repo, so the real committed
# diff is read and a pick takes a second, not the 20-50 s of one over the repo's test files.
# shard-seconds: 15 (five fixture picks of about 2 s each; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0
load 'pick'

# fixture: a repo with the picker, a shared harness, a stub, two helpers, scripts that run the stub,
# and one test file per way a test can reach a change; FIX is its root, committed as the base.
fixture() {
  FIX="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$FIX/tests/unit/tool" "$FIX/tests/helpers/stubs" "$FIX/.local/lib" "$FIX/.local/bin"
  cp "$SUBJECT" "$FIX/tests/pick.sh"
  picker_libs "$FIX" crate-links
  printf 'unit/broad.bats\n' >"$FIX/tests/broad.txt"
  printf 'sandbox_init() { :; }\n' >"$FIX/tests/helpers/sandbox.bash"
  printf '#!/usr/bin/env bash\necho stub\n' >"$FIX/tests/helpers/stubs/svcctl"
  # A helper function that runs the stub, and one that calls it: both are the stub's aliases.
  printf 'svc_script() {\n  printf "%%s\\n" "$1" >"$F/svcctl.script"\n  svcctl --reload\n}\nsvc_answer() { svc_script "echo $1"; }\n' >"$FIX/tests/helpers/svc.bash"
  printf 'panel_bind() { :; }\n' >"$FIX/tests/helpers/panel.bash"
  # hypr.bash runs dump.lua, so a dump.lua change reaches the tests that load hypr.
  printf 'hypr_dump() { lua "$TESTS_DIR/helpers/dump.lua"; }\n' >"$FIX/tests/helpers/hypr.bash"
  printf 'print(1)\n' >"$FIX/tests/helpers/dump.lua"
  # A lib with one function that runs the stub and one that only prints its name, and a script that
  # sources it and calls each: only the first runs the stub.
  printf 'with_svc() {\n  svcctl --user start x\n}\nsay_svc() {\n  echo "run svcctl --user stop x to end it"\n}\n' >"$FIX/.local/lib/svc.sh"
  printf '#!/usr/bin/env bash\n. "$HOME/.local/lib/svc.sh"\nwith_svc\n' >"$FIX/.local/bin/alpha-tool"
  printf '#!/usr/bin/env bash\n. "$HOME/.local/lib/svc.sh"\nsay_svc\n' >"$FIX/.local/bin/beta-tool"
  chmod +x "$FIX/.local/bin/"{alpha,beta}-tool "$FIX/tests/helpers/stubs/svcctl"
  t() { printf '%s\n@test "t" {\n  %s\n}\n' "$2" "$3" >"$FIX/tests/unit/$1.bats"; }
  t direct "load '../helpers/sandbox'" 'run svcctl status'
  t stubs "load '../helpers/sandbox'" "stub svcctl 'exit 1'"
  t alias "load '../helpers/svc'" 'svc_answer active'
  t runs_alpha "load '../helpers/sandbox'" 'run alpha-tool'
  t runs_beta "load '../helpers/sandbox'" 'run beta-tool'
  t panel "load '../helpers/panel'" 'run panel_bind'
  t hypr "load '../helpers/hypr'" 'run hypr_dump'
  t broad "load '../helpers/sandbox'" 'run true'
  t none "load '../helpers/sandbox'" 'run true'
  printf "load '../../helpers/panel'\n@test \"t\" {\n  run true\n}\n" >"$FIX/tests/unit/tool/deep.bats"
  git -C "$FIX" init -q -b main
  git -C "$FIX" add -A
  git -C "$FIX" -c user.name=t -c user.email=t@t commit -qm base
}

# change <path> <line>: append a line to the fixture file and commit it.
change() { echo "$2" >>"$FIX/$1" && git -C "$FIX" -c user.name=t -c user.email=t@t commit -qam "$1"; }


@test "a stub change picks the tests that run, stub or name it, directly, through a helper function or a script" {
  fixture
  change tests/helpers/stubs/svcctl 'echo more'
  run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  # beta-tool sources the lib too, but only prints the stub's name: it runs no stub.
  assert_output "$(printf 'unit/%s.bats\n' alias broad direct runs_alpha stubs)"
  [[ "$stderr" == *"unit: picked 5 of 10 files"* ]]
}


@test "a picker agent-core that cannot read the source graph runs the whole tier, never an empty read (P199, P212)" {
  fixture
  change tests/helpers/stubs/svcctl 'echo more'
  ln -sfn /bin/false "$FIX/.local/bin/agent-core"
  run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  [ "${#lines[@]}" -eq 10 ]
  [[ "$stderr" == *"full: the picker's agent-core ("*"/.local/lib/../bin/agent-core) cannot read the source graph (pick joined)"* ]]
}


@test "a helper change picks the files that load it, and those that load a helper which runs it" {
  fixture
  change tests/helpers/panel.bash 'panel_two() { :; }'
  run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_output "$(printf 'unit/%s.bats\n' broad panel tool/deep)"
  change tests/helpers/dump.lua 'print(2)'
  run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_output "$(printf 'unit/%s.bats\n' broad hypr)"
}


@test "a broad.txt change picks the files its lines name, not the tier" {
  fixture
  change tests/broad.txt 'unit/none.bats'
  run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  assert_output "$(printf 'unit/%s.bats\n' broad none)"
}


@test "a change to what every test loads, or to a helper it runs, still runs the whole tier" {
  fixture
  change tests/helpers/sandbox.bash 'sandbox_two() { :; }'
  run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  assert_success
  [ "${#lines[@]}" -eq 10 ]
  [[ "$stderr" == *"full: the change touches the test harness"* ]]
  # The shared harness runs panel.bash: a change to it reaches every test.
  change tests/helpers/sandbox.bash '. "$TESTS_DIR/helpers/panel.bash"'
  change tests/helpers/panel.bash 'panel_three() { :; }'
  run --separate-stderr "$FIX/tests/pick.sh" unit HEAD~1
  [ "${#lines[@]}" -eq 10 ]
  [[ "$stderr" == *"full: the change touches a helper the test harness runs"* ]]
}
