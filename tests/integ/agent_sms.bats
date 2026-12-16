#!/usr/bin/env bats
# agent-sms: prints the code in the newest matching text on an allowlisted phone. adb and ssh are
# stubs: adb answers `devices`, `getprop` and the SMS `content query` from per-serial row files
# (honouring the query's date> filter, as the phone does), and ssh runs its remote command here.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../../.local/bin/agent-sms"
  STUB="$BATS_TEST_TMPDIR/stub"
  mkdir -p "$STUB/bin" "$STUB/rows"
  export STUB AGENT_SMS_PHONES="$STUB/phones" AGENT_SMS_HOST=local AGENT_SMS_POLL_SECS=0
  PATH="$STUB/bin:$PATH"
  printf '%s\n' '# comment line' 'S21SERIAL s21' 'ONEPLUS oneplus   # trailing comment' > "$AGENT_SMS_PHONES"
  : > "$STUB/rows/S21SERIAL"; : > "$STUB/rows/ONEPLUS"
  NOW_MS=$(( $(date +%s) * 1000 ))

  cat > "$STUB/bin/adb" <<'EOF'
#!/usr/bin/env bash
echo "adb $*" >> "$STUB/calls"
if [ "$1" = devices ]; then
  echo "List of devices attached"
  for s in ${ADB_ATTACHED:-}; do printf '%s\tdevice\n' "$s"; done
  exit 0
fi
serial=$2; cmd=$4
case " ${ADB_DEAD:-} " in *" $serial "*) echo "error: device '$serial' not found" >&2; exit 1 ;; esac
case "$cmd" in
  getprop*) echo "${SIM_STATE:-READY}"; exit 0 ;;
  "content query"*)
    # ADB_NOISE: adb's own chatter on stdout before the answer, as a cold adb server prints it.
    [ -z "${ADB_NOISE:-}" ] || printf '* daemon not running; starting now at tcp:5037\n* daemon started successfully\n'
    case " ${ADB_DENY:-} " in *" $serial "*) echo "Error while accessing provider:sms"; echo "java.lang.SecurityException: Permission Denial"; exit 0 ;; esac
    n=$(( $(cat "$STUB/reads.$serial" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$STUB/reads.$serial"
    # The first FLAKY_READS reads of each phone fail, as a USB or adb blip does.
    if [ "$n" -le "${FLAKY_READS:-0}" ]; then echo "error: device offline" >&2; exit 1; fi
    # LATE_SMS arrives on this phone after its first read: a text that comes while --timeout waits.
    if [ "$n" -eq 2 ] && [ -n "${LATE_SMS:-}" ]; then
      printf 'Row: 0 date=%s000, body=%s\n' "$(date +%s)" "$LATE_SMS" >> "$STUB/rows/$serial"
    fi
    since=$(grep -oE "date>[0-9]+" <<< "$cmd" | tr -cd '0-9')
    out=$(awk -v s="$since" '/^Row: / { split($0, a, /date=|,/); keep = (a[2] + 0 > s + 0) } keep' "$STUB/rows/$serial")
    if [ -n "$out" ]; then printf '%s\r\n' "$out"; else echo "No result found."; fi ;;
esac
EOF
  cat > "$STUB/bin/ssh" <<'EOF'
#!/usr/bin/env bash
while [ "${1#-}" != "$1" ]; do case "$1" in -o) shift 2 ;; *) shift ;; esac; done
echo "ssh $1" >> "$STUB/calls"
shift; eval "$*"
EOF
  chmod +x "$STUB/bin/adb" "$STUB/bin/ssh"
}

# sms <serial> <seconds-ago> <body>: a text in that phone's inbox
sms() { printf 'Row: 0 date=%s, body=%s\n' "$(( NOW_MS - $2 * 1000 ))" "$3" >> "$STUB/rows/$1"; }

@test "the newest code across the listed phones wins" {
  sms S21SERIAL 120 "Acme code 111111"
  sms ONEPLUS 30 "Your Globex verification code is 482913. Do not share it."
  run "$SUBJECT" --since 5m
  assert_success
  assert_output "482913"
}

@test "a 6-digit run beats a 4-digit year, and a phone number is not a code" {
  sms S21SERIAL 10 "(c) 2026 Acme. Call 18005551212. Code: 734001"
  run "$SUBJECT"
  assert_output "734001"
}

@test "a body split over lines still yields its code" {
  printf 'Row: 0 date=%s, body=Initech sign-in\nyour code: 905512\n' "$(( NOW_MS - 5000 ))" >> "$STUB/rows/ONEPLUS"
  run "$SUBJECT" --match initech
  assert_success
  assert_output "905512"
}

@test "--match skips a newer text from another sender" {
  sms S21SERIAL 60 "Acme: 222333 is your code"
  sms S21SERIAL 5 "Globex: 444555 is your code"
  run "$SUBJECT" --match acme
  assert_output "222333"
  run "$SUBJECT" --match globex
  assert_output "444555"
}

@test "--since leaves out an older text; a wider window finds it" {
  sms S21SERIAL 600 "code 482913"
  run "$SUBJECT" --since 2m
  assert_failure 1
  assert_output ""
  run "$SUBJECT" --since 1h
  assert_output "482913"
}

@test "an empty inbox exits 1, also when --timeout waits" {
  run "$SUBJECT"
  assert_failure 1
  run "$SUBJECT" --timeout 0
  assert_failure 1
}

@test "--timeout returns a text that arrives while it waits" {
  LATE_SMS="Acme code 615243" run "$SUBJECT" --timeout 30 --match acme
  assert_success
  assert_output "615243"
  assert_equal "$(cat "$STUB/reads.S21SERIAL")" "2"
}

@test "--timeout with no --since skips a code from an earlier request" {
  sms S21SERIAL 180 "Acme code 111111"
  run "$SUBJECT" --timeout 0 --match acme
  assert_failure 1
  run "$SUBJECT" --match acme
  assert_output "111111"
}

@test "a number after the word code beats a year when no 6-digit run exists" {
  sms S21SERIAL 10 "(c) 2026 Acme. Your code is 12345"
  run "$SUBJECT"
  assert_output "12345"
}

@test "a newer text with no code is passed over" {
  sms S21SERIAL 60 "Acme code 482913"
  sms S21SERIAL 5 "Acme: reply STOP to opt out"
  run "$SUBJECT" --match acme
  assert_output "482913"
}

@test "a phone not on the allowlist is never read" {
  printf 'Row: 0 date=%s, body=personal code 999999\n' "$NOW_MS" > "$STUB/rows/S25SERIAL"
  export ADB_ATTACHED="S21SERIAL ONEPLUS S25SERIAL"
  AGENT_SMS_HOST=mac-mini run "$SUBJECT"
  assert_failure 1
  run grep -c "S25SERIAL" "$STUB/calls"
  assert_output "0"
}

@test "with no listed phone attached here it reads them over ssh to the host" {
  sms ONEPLUS 5 "code 482913"
  AGENT_SMS_HOST=mini-host run "$SUBJECT"
  assert_success
  assert_output "482913"
  run grep -c "^ssh mini-host$" "$STUB/calls"
  assert_output "2"
}

@test "a listed phone not attached here is read over ssh, an attached one locally" {
  sms ONEPLUS 5 "code 482913"
  ADB_ATTACHED="S21SERIAL" AGENT_SMS_HOST=mini-host run "$SUBJECT"
  assert_output "482913"
  run grep -c "^ssh mini-host$" "$STUB/calls"
  assert_output "1"
}

@test "a read the provider refuses is an error, not an empty inbox" {
  ADB_DENY="S21SERIAL ONEPLUS" run "$SUBJECT"
  assert_failure 3
  assert_output --partial "SecurityException"
}

@test "no listed phone answering exits 3; one answering is enough" {
  sms ONEPLUS 5 "code 482913"
  ADB_DEAD="S21SERIAL ONEPLUS" run "$SUBJECT"
  assert_failure 3
  ADB_DEAD="S21SERIAL" run "$SUBJECT"
  assert_output "482913"
}

@test "--status names each phone, its SIM state, and exits 3 when one is missing" {
  SIM_STATE="ABSENT,NOT_READY" ADB_DEAD="ONEPLUS" run "$SUBJECT" --status
  assert_failure 3
  assert_line "s21 S21SERIAL adb=ok sim=ABSENT,NOT_READY sms=ok"
  assert_line "oneplus ONEPLUS adb=missing (error: device 'ONEPLUS' not found)"
}

@test "--status reports a phone whose SMS read is refused and exits 3" {
  ADB_DENY="ONEPLUS" run "$SUBJECT" --status
  assert_failure 3
  assert_line "s21 S21SERIAL adb=ok sim=READY sms=ok"
  assert_line "oneplus ONEPLUS adb=ok sim=READY sms=denied (java.lang.SecurityException: Permission Denial)"
}

@test "a code split in two groups of three is printed joined, not a later year or phone number" {
  sms S21SERIAL 10 "Your Acme code is 123 456. Valid until 2026"
  run "$SUBJECT" --match acme
  assert_output "123456"
  sms S21SERIAL 5 "Globex code is 654-321. Call 1-800-555-1212"
  run "$SUBJECT" --match globex
  assert_output "654321"
}

@test "digit groups with no keyword before them are not joined into a code" {
  sms S21SERIAL 5 "Acme 4821. Call 1-800-555-1212"
  run "$SUBJECT"
  assert_output "4821"
  sms S21SERIAL 2 "Globex ref 4821: call 800 555 1212 to verify"
  run "$SUBJECT" --match globex
  assert_output "4821"
}

@test "a keyword inside a longer word is not a keyword" {
  sms S21SERIAL 5 "Shipping 2026 update. Verification code 4821"
  run "$SUBJECT"
  assert_output "4821"
}

@test "--timeout retries a poll no phone answered instead of giving up" {
  sms S21SERIAL 5 "Acme code 482913"
  FLAKY_READS=1 run "$SUBJECT" --since 1m --timeout 30
  assert_success
  assert_output "482913"
}

@test "--timeout exits 3 when no poll in the wait is answered, and 1 when the inbox answered empty" {
  FLAKY_READS=1000000 run "$SUBJECT" --timeout 1
  assert_failure 3
  assert_output --partial "s21 did not answer: error: device offline"
  rm -f "$STUB"/reads.*
  run "$SUBJECT" --timeout 1
  assert_failure 1
}

@test "a refused read fails at once instead of waiting out --timeout" {
  ADB_DENY="S21SERIAL ONEPLUS" run "$SUBJECT" --timeout 30
  assert_failure 3
  assert_output --partial "refused"
  run grep -c "content query" "$STUB/calls"
  assert_output "2"
}

@test "--status names an SMS read that failed in transport as unreadable" {
  FLAKY_READS=1 run "$SUBJECT" --status
  assert_failure 3
  assert_line "s21 S21SERIAL adb=ok sim=READY sms=unreadable (error: device offline)"
}

@test "a missing or empty allowlist refuses to read anything" {
  AGENT_SMS_PHONES="$STUB/none" run "$SUBJECT"
  assert_failure 2
  echo "# nothing" > "$AGENT_SMS_PHONES"
  run "$SUBJECT"
  assert_failure 2
  [ ! -e "$STUB/calls" ]
}

@test "a bad --since, a missing value or a broken --match regex is a usage error" {
  run "$SUBJECT" --since soon
  assert_failure 2
  run "$SUBJECT" --since
  assert_failure 2
  run "$SUBJECT" --match '(acme'
  assert_failure 2
  [ ! -e "$STUB/calls" ]
}

@test "a refused or unreachable phone is not masked by one that answers empty" {
  ADB_DENY="ONEPLUS" run "$SUBJECT"
  assert_failure 3
  assert_output --partial "oneplus refused the SMS read: java.lang.SecurityException"
  ADB_DEAD="ONEPLUS" run "$SUBJECT" --timeout 0
  assert_failure 3
  assert_output --partial "oneplus did not answer"
  sms S21SERIAL 5 "Acme code 482913"
  ADB_DEAD="ONEPLUS" run "$SUBJECT"
  assert_success
  assert_output "482913"
}

@test "--timeout keeps polling the phone that reads while another refuses" {
  ADB_DENY="ONEPLUS" LATE_SMS="Acme code 615243" run "$SUBJECT" --timeout 30 --match acme
  assert_success
  assert_output "615243"
}

@test "adb chatter on stdout before the answer is not a refusal" {
  sms S21SERIAL 5 "Acme code 482913"
  ADB_NOISE=1 run "$SUBJECT"
  assert_success
  assert_output "482913"
  : > "$STUB/rows/S21SERIAL"
  ADB_NOISE=1 run "$SUBJECT"
  assert_failure 1
  ADB_NOISE=1 run "$SUBJECT" --status
  assert_success
  assert_line "s21 S21SERIAL adb=ok sim=READY sms=ok"
  ADB_NOISE=1 ADB_DENY="ONEPLUS" run "$SUBJECT"
  assert_failure 3
  assert_output --partial "oneplus refused the SMS read"
}

@test "a newer code-less text with a phone number does not yield its last digits" {
  sms S21SERIAL 60 "Acme code 482913"
  sms S21SERIAL 5 "Acme: questions? Call 1-800-555-1212"
  run "$SUBJECT" --match acme
  assert_success
  assert_output "482913"
  sms S21SERIAL 2 "Acme support 800 555 1212 or 800.555.1212"
  run "$SUBJECT" --match acme
  assert_success
  assert_output "482913"
  sms S21SERIAL 1 "Globex login 735104 800-555-1212 or 12 Main St 4210"
  run "$SUBJECT" --match globex
  assert_success
  assert_output "735104"
}

@test "each failing phone keeps its own error in the message" {
  ADB_DEAD="S21SERIAL ONEPLUS" run "$SUBJECT"
  assert_failure 3
  assert_output --partial "s21 did not answer: error: device 'S21SERIAL' not found"
  assert_output --partial "oneplus did not answer: error: device 'ONEPLUS' not found"
  ADB_DEAD="S21SERIAL" ADB_DENY="ONEPLUS" run "$SUBJECT"
  assert_failure 3
  assert_output --partial "s21 did not answer: error: device 'S21SERIAL' not found"
  assert_output --partial "oneplus refused the SMS read"
}
