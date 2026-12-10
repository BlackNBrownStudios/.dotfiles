#!/usr/bin/env bats
# .termux/termux.properties, the phone terminal profile termux-style deploys, loads the way Termux
# reads it. Termux skips a property it does not know and drops the whole extra-keys row on a parse
# error, so a typo leaves the phone on stock keys with nothing failing (nc-163, docs/phone.md).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  PROFILE="$ROOT/.termux/termux.properties"
}

# Prints one line per problem and exits 1 on any. Property names, ranges and key names are the ones
# termux-shared reads (TermuxPropertyConstants, ExtraKeysConstants).
load_profile() {
  python3 -I - "$1" <<'PY'
import json, re, sys

KNOWN = {
    "allow-external-apps", "back-key", "bell-character", "ctrl-space-workaround",
    "default-working-directory", "delete-tmpdir-files-older-than-x-days-on-exit",
    "disable-file-share-receiver", "disable-file-view-receiver", "disable-hardware-keyboard-shortcuts",
    "disable-terminal-margin-adjustment", "disable-terminal-session-change-toast",
    "enforce-char-based-input", "extra-keys", "extra-keys-style", "extra-keys-text-all-caps",
    "fullscreen", "hide-soft-keyboard-on-startup", "night-mode", "run-termux-am-socket-server",
    "soft-keyboard-toggle-behaviour", "terminal-cursor-blink-rate", "terminal-cursor-style",
    "terminal-margin-horizontal", "terminal-margin-vertical", "terminal-onclick-url-open",
    "terminal-toolbar-height", "terminal-transcript-rows", "use-black-ui", "use-fullscreen-workaround",
    "volume-keys",
}
BOOL = {k for k in KNOWN if k.startswith(("allow-", "ctrl-", "disable-", "enforce-", "hide-", "run-",
        "use-", "terminal-onclick", "extra-keys-text"))} | {"fullscreen"}
ENUM = {"terminal-cursor-style": {"block", "underline", "bar"}, "bell-character": {"vibrate", "beep", "ignore"},
        "back-key": {"back", "escape"}, "volume-keys": {"virtual", "volume"},
        "extra-keys-style": {"default", "arrows-only", "arrows-all", "all", "none"},
        "night-mode": {"true", "false", "system"},
        "soft-keyboard-toggle-behaviour": {"show/hide", "enable/disable"}}
RANGE = {"terminal-margin-horizontal": (0, 100), "terminal-margin-vertical": (0, 100),
         "terminal-toolbar-height": (0.4, 3), "terminal-transcript-rows": (100, 50000)}
KEYS = {"ESC", "ESCAPE", "TAB", "CTRL", "CONTROL", "ALT", "SHIFT", "FN", "DRAWER", "KEYBOARD",
        "PAGEUP", "PGUP", "PAGEDOWN", "PGDN", "HOME", "END", "LEFT", "RIGHT", "UP", "DOWN", "DEL",
        "DELETE", "BKSP", "BACKSPACE", "INS", "INSERT", "SPACE", "ENTER", "RETURN", "PASTE",
        "SCROLL", "LT", "GT", "TILDE", "BACKSLASH"} | {f"F{n}" for n in range(1, 13)}

errors = []
props = {}
for n, line in enumerate(open(sys.argv[1], encoding="utf-8"), 1):
    line = line.strip()
    if not line or line[0] in "#!":
        continue
    m = re.fullmatch(r"([A-Za-z0-9._-]+)\s*[=:]\s*(.*)", line)
    if not m:
        errors.append(f"line {n}: not a key = value line: {line}")
        continue
    key, val = m.groups()
    if key in props:
        errors.append(f"line {n}: {key} set twice")
    props[key] = val
    if key not in KNOWN and not key.startswith("shortcut."):
        errors.append(f"line {n}: Termux reads no property {key}")
    elif key in BOOL and val not in ("true", "false"):
        errors.append(f"line {n}: {key} wants true or false, has {val}")
    elif key in ENUM and val not in ENUM[key]:
        errors.append(f"line {n}: {key} wants one of {sorted(ENUM[key])}, has {val}")
    elif key in RANGE:
        lo, hi = RANGE[key]
        try:
            ok = lo <= float(val) <= hi
        except ValueError:
            ok = False
        if not ok:
            errors.append(f"line {n}: {key} wants a number in {lo}..{hi}, has {val}")
    elif key == "terminal-cursor-blink-rate" and not (val == "0" or val.isdigit() and 100 <= int(val) <= 2000):
        errors.append(f"line {n}: {key} wants 0 or 100..2000, has {val}")

def check_key(spec, where):
    if isinstance(spec, str):
        if spec not in KEYS and len(spec) != 1:
            errors.append(f"extra-keys {where}: {spec!r} is neither a Termux key nor one character")
        return
    if not isinstance(spec, dict) or ("key" in spec) == ("macro" in spec):
        errors.append(f"extra-keys {where}: wants a key name or an object with one of key or macro")
        return
    if "key" in spec:
        check_key(spec["key"], where)
    elif not isinstance(spec["macro"], str) or not spec["macro"].split():
        errors.append(f"extra-keys {where}: empty macro")
    unknown = set(spec) - {"key", "macro", "display", "popup"}
    if unknown:
        errors.append(f"extra-keys {where}: unknown fields {sorted(unknown)}")
    if "popup" in spec:
        check_key(spec["popup"], where + " popup")

if "extra-keys" in props:
    # Termux parses the value with org.json, which takes single quotes and unquoted field names.
    strict = re.sub(r"([{,]\s*)([A-Za-z_]+)\s*:", r'\1"\2":', props["extra-keys"].replace("'", '"'))
    try:
        rows = json.loads(strict)
    except json.JSONDecodeError as e:
        errors.append(f"extra-keys does not parse: {e}")
        rows = []
    if not isinstance(rows, list) or not rows or not all(isinstance(r, list) and r for r in rows):
        errors.append("extra-keys wants a non-empty array of non-empty rows")
        rows = []
    for i, row in enumerate(rows, 1):
        for j, spec in enumerate(row, 1):
            check_key(spec, f"row {i} key {j}")

print("\n".join(errors))
sys.exit(1 if errors else 0)
PY
}

@test "the phone profile loads with every property and extra key one Termux reads" {
  [ -f "$PROFILE" ]
  run load_profile "$PROFILE"
  assert_success
  assert_output ''
}

@test "a misspelled property or a broken extra-keys row fails to load" {
  bad="$BATS_TEST_TMPDIR/termux.properties"
  sed -e 's/^fullscreen = true/fulscreen = true/' -e '/^extra-keys = /s/]]$/]/' "$PROFILE" > "$bad"
  run load_profile "$bad"
  assert_failure
  assert_output --partial 'Termux reads no property fulscreen'
  assert_output --partial 'extra-keys does not parse'
}

@test "an extra key Termux does not know fails to load" {
  bad="$BATS_TEST_TMPDIR/termux.properties"
  sed "/^extra-keys = /s/'ESC'/'ESCC'/" "$PROFILE" > "$bad"
  run load_profile "$bad"
  assert_failure
  assert_output --partial "'ESCC' is neither a Termux key nor one character"
}
