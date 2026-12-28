#!/usr/bin/env bash
# skill-drift lib: path, command, knob and line-reference checks over a doc.
# Functions only, sourced by .local/bin/skill-drift, which owns the globals they read and the modes
# that call them. No top-level side effect, so the sourcing order does not matter.

# expand_home <path> -> HOME_PATH, with a leading ~/ or $HOME/ resolved (no subshell: it runs per path).
expand_home() { HOME_PATH="${1/#\~\//$HOME/}"; HOME_PATH="${HOME_PATH/#\$HOME\//$HOME/}"; }

# A path with a space is one path only inside a backtick span; bare prose cuts at the
# space. The token regex stops at the space, so when the cut token is missing, try the
# span that starts with it, whole and then one trailing word shorter at a time
# (`~/Library/Application Support/x --flag`).
spaced_path_exists() {
  local span cand c
  while IFS= read -r span; do
    span="${span#\`}"; span="${span%\`}"
    case "$span" in "$2 "*) ;; *) continue ;; esac
    cand="$span"
    while :; do
      c="${cand/#\~\//$HOME/}"; c="${c/#\$HOME\//$HOME/}"; c="${c%/}"
      [ -e "$c" ] && return 0
      case "$cand" in *' '*) cand="${cand% *}" ;; *) break ;; esac
    done
  done < <(grep -v 'skill-drift: ignore' "$1" | grep -oE '`(~|\$HOME)/[^`]* [^`]*`')
  return 1
}

# Pull every ~/... or $HOME/... token out of the prose and test it. A path is
# only CHECKABLE if it is concrete: placeholders (<repo>, {project}, *.md, ...)
# describe a shape, not a file, and testing them would produce pure noise.
#
# The token keeps its < > { } * ? so the placeholder test below can see them:
# `~/.cache/x/p<N>/` cut at the < read as a missing `~/.cache/x/p`; now it is
# checked as `~/.cache/x`.
#
# A trailing - or . means the regex stopped mid-template (`.../briefs/YYYY-MM-DD-`,
# `.../2026-04-30-<slug>`), not that a file is missing. Capitalised sanitisation
# stand-ins (AcmeCorp, YYYY) are the same story as *.example.internal.
check_paths() {
  local skill="$1" f="$2" p orig
  while IFS= read -r p; do
    [ -n "$p" ] || continue
    orig="$p"
    case "$p" in
      *'...'*) continue ;;
      # ~/Library is the macOS home tree: on any other host it names the agent machine's files.
      '~/Library'|'$HOME/Library'|'~/Library/'*|'$HOME/Library/'*) [ "$(uname -s)" = Darwin ] || continue ;;
      # A placeholder or brace list: only the concrete directory before it is
      # checkable (`~/.openclaw/{a,b}` names a dead ~/.openclaw).
      *'<'*|*'>'*|*'{'*|*'}'*|*'*'*|*'?'*)
        p="${p%%[\<\>\{\}\*\?]*}"; p="${p%/*}"
        case "$p" in '~'|'$HOME'|'') continue ;; esac ;;
      *'example.internal'*|*AcmeCorp*|*YYYY*|*vX.Y.Z*) continue ;;
      *-|*.) continue ;;
      *'$'*) case "$p" in '$HOME/'*) : ;; *) continue ;; esac ;;
    esac
    expand_home "$p"; p="$HOME_PATH"
    p="${p%/}"
    [ -e "$p" ] || spaced_path_exists "$f" "$orig" || add DEADPATH "$skill" "${p/#$HOME/\~}" "path does not exist$(at_line "$f" "$orig")"
  done < <(
    # An scp-style `host:~/x` (a lowercase hostname right before the colon) is another
    # host's file, so it is dropped first; `PATH=$HOME/a:~/b` keeps both paths.
    grep -v 'skill-drift: ignore' "$f" \
      | sed -E 's/(^|[[:space:]`(])[a-z0-9][a-z0-9.@-]*:~\/[A-Za-z0-9._~\/<>{}*?@-]*/\1/g' \
      | grep -oE '(~|\$HOME)/[A-Za-z0-9._~/<>{}*?@-]*[A-Za-z0-9._>}*?@-]' \
      | sort -u
  )
  return 0
}

# In --docs mode a finding carries the doc's first line naming it, since a doc
# has no SKILL.md-sized scope and the fixer needs to land on it. Off for skills:
# the detail string is part of the baseline key, so adding it would mark every
# baselined skill finding NEW.
at_line() {
  [ "$MODE" = docs ] || return 0
  local n
  n=$(grep -m1 -nF -- "$2" "$1" | cut -d: -f1)
  [ -n "$n" ] && printf ' (line %s)' "$n"
  return 0
}

# The first token of a COMMAND line inside a ```bash fence. Two filters keep this
# from reading prose as shell, which is the whole difficulty: a continuation line
# (previous line ended in \ | && ||) has no command in first position, and a line
# with no flag, path, assignment, pipe or quote in it is English, not a command.
# Without those, `bump the version` reports a missing tool called "bump".
check_cmds() {
  local skill="$1" f="$2" c defined
  # A shell function a shell fence of the doc defines (`mem0() {`, `function mem0 {`) is
  # called by the steps after it, not looked up on PATH.
  defined=$(awk '
      /^[[:space:]]*```(bash|sh|shell|console)[[:space:]]*$/ { inblock=1; next }
      /^[[:space:]]*```/ { inblock=0; next }
      inblock && match($0, /^[[:space:]]*(function[[:space:]]+[a-z][a-z0-9_-]*|[a-z][a-z0-9_-]*[[:space:]]*\(\))/) {
        d = substr($0, RSTART, RLENGTH); sub(/^[[:space:]]*(function[[:space:]]+)?/, "", d); sub(/[[:space:]]*\(\)$/, "", d); print d
      }' "$f")
  while IFS= read -r c; do
    [ -n "$c" ] || continue
    is_common "$c" && continue
    grep -qxF -- "$c" <<<"$defined" && continue
    command -v "$c" >/dev/null 2>&1 && continue
    add NOCMD "$skill" "$c" "command not found on PATH$(at_line "$f" "$c")"
  done < <(
    awk '
      /^[[:space:]]*```(bash|sh|shell|console)[[:space:]]*$/ { inblock=1; cont=0; inq=0; hd=""; next }
      /^[[:space:]]*```/ { inblock=0; next }
      !inblock || /skill-drift: ignore/ { next }
      {
        line = $0
        sub(/^[[:space:]]+/, "", line)
        # Data, not commands: a heredoc body, and the lines of a single-quoted
        # string that spans lines (a GraphQL or jq program). Their first words
        # ("number", "from") are not tools.
        if (hd != "") { if (line == hd) hd = ""; next }
        # Count the quotes that are not inside "..." or a trailing # comment, so
        # an apostrophe in a "..." string or a trailing comment opens no string.
        tmp = line; gsub(/"[^"]*"/, "", tmp); sub(/(^|[[:space:]])#.*$/, "", tmp)
        nq = gsub(/\047/, "", tmp)
        if (inq) { if (nq % 2) inq = 0; next }
        if (line ~ /^#/) next                   # a comment, not a root prompt
        if (nq % 2) inq = 1
        if (match(tmp, /<<-?[[:space:]]*["\047]?[A-Za-z_][A-Za-z0-9_]*/)) {
          hd = substr(tmp, RSTART, RLENGTH); sub(/^<<-?[[:space:]]*["\047]?/, "", hd)
        }
        sub(/^[$][[:space:]]+/, "", line)
        was_cont = cont
        cont = (line ~ /(\\|\||&&|\|\|)[[:space:]]*$/)
        if (was_cont) next                      # continuation: no command here
        # A command line carries a flag, a path, a pipe/redirect, or is a bare
        # invocation. Prose ("bump the version", "crash-free rate > 99.5%")
        # carries none of those. Precision over recall: a noisy report is an
        # ignored report, and DEADPATH already does the heavy lifting.
        if (line ~ /(^| )--?[A-Za-z]/)      { print line; next }   # flag
        if (line ~ /(^| )[~\/]|[a-z]\//)    { print line; next }   # path
        if (line ~ /\||>|\$\(/)             { print line; next }   # pipe/subshell
        if (line ~ /^[a-z][a-z0-9_-]*$/)    { print line; next }   # bare invocation
      }
    ' "$f" \
      | awk '{print $1}' \
      | grep -xE '[a-z][a-z0-9_-]*' \
      | sort -u
  )
  return 0
}

# knob_pairs [each]: "NAME N" per line, and "NAME" alone for a name with two values; with
# `each`, every setting counts, so two confs at one number are two values.
knob_pairs() {
  sed -E 's/^[^A-Z]*([A-Z][A-Z0-9_]*)[^0-9]*([0-9]+).*/\1 \2/' \
    | awk -v each="${1:-}" '{ n[$1] += (each != "" || !seen[$0]++); v[$1] = $2 }
        END { for (k in n) print k, (n[k] == 1 ? v[k] : "") }'
}

load_knobs() {
  [ "$KNOBS_LOADED" = 1 ] && return 0
  KNOBS_LOADED=1
  local k v
  while read -r k v; do KNOB_DEF[$k]="$v"; done \
    < <(d=$(dirname "$(readlink -f "$0")"); grep -rshoE --exclude-dir=target --exclude-dir=node_modules --exclude-dir=.git '^[[:space:]]*: "\$\{[A-Z][A-Z0-9_]*:=[0-9]+\}"' "$d" "$d"/../src/*/*.sh "$d"/../src/*/lib "$d"/../src/*/[a-z]* | knob_pairs)
  while read -r k v; do KNOB_CONF[$k]="$v"; done \
    < <(find -L "$AGENTCTL_DIR" -name '*.conf' -type f -exec grep -hoE '^[[:space:]]*(export[[:space:]]+)?[A-Z][A-Z0-9_]*=[0-9]+([[:space:]#]|$)' {} + 2>/dev/null | knob_pairs each)
}

check_knob() {
  local hit frag k v m e msg at
  grep -qE "$KNOB_RE" "$2" || return 0
  load_knobs
  while IFS= read -r hit; do
    frag="${hit#*:}"; k="${frag%%[^A-Z0-9_]*}"
    e="${KNOB_CONF[$k]-${KNOB_DEF[$k]-}}"
    [ -n "$e" ] && [[ "$frag" =~ ^$KNOB_RE ]] || continue
    v="${BASH_REMATCH[4]}" m="${BASH_REMATCH[6]}"
    if [ -n "$m" ]; then
      [ "$v" = "${KNOB_DEF[$k]-}" ] && [ "$m" = "$e" ] && continue
    else
      [ "$v" = "$e" ] && continue
    fi
    msg="states $v"; [ -z "$m" ] || msg="states $v with the conf at $m"
    at=""; [ "$MODE" != docs ] || at=" (line ${hit%%:*})"
    add KNOB "$1" "$k" "$msg, the effective value is $e (default ${KNOB_DEF[$k]:-none})$at"
  # An ignored line is blanked, not dropped, so grep -n numbers the doc's own lines.
  done < <(sed 's/.*skill-drift: ignore.*//' "$2" \
    | grep -noE "(^|[^A-Za-z0-9_])$KNOB_RE(\.([^0-9A-Za-z]|\$)|[^0-9A-Za-z.:/-]|\$)" \
    | sed -E 's/^([0-9]+):[^A-Z]?/\1:/')
  return 0
}

check_lineref() {
  local tok p n hi file top="" ln
  grep -qE "$LINEREF_RE" "$2" || return 0
  while IFS= read -r tok; do
    p="${tok%:*}" n="${tok##*:}" hi="${n#*-}"
    case "$p" in
      '~/'*|'$HOME/'*) expand_home "$p"; file="$HOME_PATH" ;;
      *) [ -n "$top" ] || top=$(git -C "$(dirname "$(readlink -f "$2")")" rev-parse --show-toplevel 2>/dev/null) || top=/nonexistent
         file="$top/$p" ;;
    esac
    [ -f "$file" ] || continue
    # grep -I counts a binary file as 0 lines, so it is skipped with an empty one.
    [ -n "${LINE_COUNT[$file]+x}" ] || LINE_COUNT[$file]=$(grep -Ic '' "$file")
    ln="${LINE_COUNT[$file]}"
    [ "$ln" -gt 0 ] || continue
    [ "$hi" -le "$ln" ] || add LINEREF "$1" "$tok" "line $hi is past the end of ${p##*/} ($ln lines)$(at_line "$2" "$tok")"
  done < <(grep -v 'skill-drift: ignore' "$2" \
    | grep -oE "(^|[[:space:]\`(])$LINEREF_RE" \
    | sed -E 's/^[[:space:]`(]//' | sort -u)
  return 0
}

# WORDS: the Words section of $AGENTCTL_DIR/ARCHITECTURE.md is the one home of the work flow's
# vocabulary. An entry that ends in `code: <spans>; not: <spans>.` names its entry points (which
# must exist) and the words retired for it (which no prose in the docs set uses). The checker
# keeps no list of its own, so a new word is one doc edit, enforced the same night.
# WORD_NOT[phrase]=word, WORD_CODE[word]=entry points one per line, WORD_LINE[word]=its line.
# WORDS_STATE: ok, absent (no file or no Words section) or empty (no entry carries code:/not:).
load_words() {
  [ "$WORDS_LOADED" = 1 ] && return 0
  WORDS_LOADED=1 WORDS_STATE=absent
  local doc="$AGENTCTL_DIR/ARCHITECTURE.md" n line w code nots s
  [ -f "$doc" ] || return 0
  local re_word='^- `([^`]+)`:' re_cn=' code: ([^;]*); not: (.*)\.$'
  while IFS=$'\t' read -r n line; do
    [ "$WORDS_STATE" = absent ] && WORDS_STATE=empty
    [[ "$line" =~ $re_word ]] || continue
    w="${BASH_REMATCH[1]}"
    if ! [[ "$line" =~ $re_cn ]]; then
      [[ "$line" =~ \ (code|not):\  ]] && WORD_BAD+=("$w|line $n names code: or not: but does not end in \`code: <spans>; not: <spans>.\`, so it is not enforced")
      continue
    fi
    code="${BASH_REMATCH[1]}" nots="${BASH_REMATCH[2]}"
    WORDS_STATE=ok WORD_LINE[$w]=$n WORD_CODE[$w]=""
    while IFS= read -r s; do [ -n "$s" ] && WORD_CODE[$w]+="${s//\`/}"$'\n'; done < <(grep -o '`[^`]*`' <<<"$code")
    while IFS= read -r s; do
      [ -n "$s" ] || continue
      s="${s//\`/}"
      [ -z "${WORD_NOT[$s]:-}" ] || WORD_BAD+=("$w|line $n retires \`$s\`, which \`${WORD_NOT[$s]}\` already retires, so one replacement is lost")
      WORD_NOT[$s]="$w"
    done < <(grep -o '`[^`]*`' <<<"$nots")
  done < <(awk '/^## /{ on = ($0 == "## Words") } on && /^- `/ { print NR "\t" $0 }' "$doc")
  return 0
}

# words_code_missing <entry point>: prints why it does not exist, nothing when it does. A path is
# read from the agentctl dir unless it starts with ~/ or /. A command must be on PATH, and its
# subcommand (a lowercase word after it) must be a case label or a cmd_ function in the script
# or the src tree beside it; a binary has no text to read, so only its name is checked.
words_code_missing() {
  local first sub path dir fn
  read -r first sub _ <<<"$1"
  if [[ "$first" == */* ]]; then
    expand_home "$first"; path="$HOME_PATH"
    if [[ "$path" != /* ]]; then
      # An agentctl file, else one in the public checkout (.local/lib/x.sh).
      path="$AGENTCTL_DIR/$path"; [ -e "$path" ] || path="${PUB:-/nonexistent}/$first"
    fi
    [ -e "$path" ] || echo "no file $first"
    return 0
  fi
  path=$(command -v "$first" 2>/dev/null) || { echo "no command $first"; return 0; }
  [[ "$sub" =~ ^[a-z][a-z-]*$ ]] || return 0
  path=$(readlink -f "$path")
  grep -Iq . "$path" 2>/dev/null || return 0
  dir=$(dirname "$path")
  # A script under bin/ keeps its code beside it in src/<name>/ (an arm may be a multi-label one: a|b)).
  if [ "$(basename "$dir")" = bin ]; then dir="$path"; [ -d "$dir/../src/$first" ] && dir="$dir/../src/$first"; fi
  fn="${sub//-/_}"
  grep -rIsqE "(^|[[:space:]|(;\"])${sub}[[:space:]]*[|)]|cmd_$fn\(\)|^$sub\(\)" "$dir" || echo "no subcommand $first $sub"
  return 0
}

# Once per run: every entry point a Words entry names exists.
check_words_defs() {
  local w s why b label="${AGENTCTL_DIR/#$HOME/\~}/ARCHITECTURE.md"
  load_words
  if [ "$WORDS_STATE" != ok ]; then
    # A fixture run (DRIFT_DOCS) has no Words section by design; a real run reading none is a fault.
    [ -z "${DRIFT_DOCS:-}" ] && add WORDS "$label" Words "no Words entry with code: and not: was read, so no word is checked (see ARCHITECTURE.md Words)"
    return 0
  fi
  for b in ${WORD_BAD[@]+"${WORD_BAD[@]}"}; do add WORDS "$label" "${b%%|*}" "${b#*|}"; done
  for w in "${!WORD_CODE[@]}"; do
    while IFS= read -r s; do
      [ -n "$s" ] || continue
      why=$(words_code_missing "$s")
      [ -n "$why" ] && add WORDS "$label" "$w" "code: \`$s\` of \`$w\` does not exist ($why), line ${WORD_LINE[$w]}"
    done <<<"${WORD_CODE[$w]}"
  done
  return 0
}

# A retired word in a doc's prose. Code spans, fenced blocks, file names (ingest.jsonl), setting
# keys and a hyphenated or path word are exempt, and so are lessons, anchors and memory, which
# are history and quote what was said. `skill-drift: ignore` on a line exempts it.
check_words() {
  local prose phrase hits n
  load_words
  [ ${#WORD_NOT[@]} -gt 0 ] || return 0
  case "$2" in */.agent/lessons/*|*/.agent/anchors/*|*/memory/*) return 0 ;; esac
  prose=$(awk '/^[[:space:]]*```/ { fence = !fence; next }
    !fence && !/skill-drift: ignore/ { gsub(/`[^`]*`/, ""); print NR ": " $0 }' "$2")
  for phrase in "${!WORD_NOT[@]}"; do
    hits=$(grep -iP "(?<![\\w/.-])\\Q$phrase\\E(?![\\w-]|\\.\\w)" <<<"$prose" | cut -d: -f1) || true
    [ -n "$hits" ] || continue
    n=$(wc -l <<<"$hits")
    add WORDS "$1" "$phrase" "retired: say \`${WORD_NOT[$phrase]}\` (ARCHITECTURE.md Words), $n line(s), first at line $(head -1 <<<"$hits")"
  done
  return 0
}

# The retired names of $RETIRED_LIST (.config/skill-drift/retired, whose header is the format): the
# identifiers code removed, checked in every tracked file, where the Words phrases above are prose only.
# NAME_SAY[name]=what to say instead, NAME_EXEMPT=exclude pathspecs, NAME_BAD=lines that do not parse.
load_names() {
  [ "$NAMES_LOADED" = 1 ] && return 0
  NAMES_LOADED=1
  local line name say n=0
  [ -f "$RETIRED_LIST" ] || return 0
  while IFS= read -r line; do
    n=$((n + 1))
    case "$line" in ''|'#'*) continue ;; 'exempt: '*) NAME_EXEMPT+=(":(top,exclude,glob)${line#exempt: }"); continue ;; esac
    IFS='|' read -r name say _ <<<"$line"
    name="${name#"${name%%[! ]*}"}" name="${name%"${name##*[! ]}"}"
    say="${say#"${say%%[! ]*}"}" say="${say%"${say##*[! ]}"}"
    if ! [[ "$line" == *'|'*'|'* && "$name" =~ ^[A-Za-z0-9_.-]+( [A-Za-z0-9_.-]+)*$ && -n "$say" ]]; then
      NAME_BAD+=("line $n|is not \`name | say instead | when and why\`, so it is not enforced")
    elif [ -n "${NAME_SAY[$name]+x}" ]; then
      NAME_BAD+=("$name|line $n lists it a second time")
    else
      NAME_SAY[$name]="$say"
    fi
  done <"$RETIRED_LIST"
  return 0
}

# check_names <checkout>: a retired name in any file git tracks there, code, tests and confs alike. A
# line with `skill-drift: ignore` and an `exempt:` file are skipped. A grep that cannot run (no git
# checkout, a git without PCRE) is a finding, never a clean tree.
check_names() {
  local dir="$1" label="${1/#$HOME/\~}" list="${RETIRED_LIST/#$HOME/\~}" b alts re hits err rc name say file n first
  load_names
  # The list's own faults once per run, not once per checkout: reported, then cleared.
  for b in ${NAME_BAD[@]+"${NAME_BAD[@]}"}; do add WORDS "$list" "${b%%|*}" "${b#*|}"; done
  NAME_BAD=()
  [ ${#NAME_SAY[@]} -gt 0 ] || return 0
  alts=$(printf '\\Q%s\\E|' "${!NAME_SAY[@]}")
  re="(?<![\\w-])(?:${alts%|})(?![\\w-])"
  hits=$(git -C "$dir" grep -nIP -e "$re" -- . ${NAME_EXEMPT[@]+"${NAME_EXEMPT[@]}"} 2>/dev/null)
  rc=$?
  if [ "$rc" -gt 1 ]; then
    # Only a failed scan needs its message, so it runs again to read stderr rather than keep a file.
    err=$(git -C "$dir" grep -nIP -e "$re" -- . ${NAME_EXEMPT[@]+"${NAME_EXEMPT[@]}"} 2>&1)
    add WORDS "$label" "git grep" "the retired-name scan did not run (status $rc): ${err%%$'\n'*}"; return 0
  fi
  hits=$(grep -v 'skill-drift: ignore' <<<"$hits") && [ -n "$hits" ] || return 0
  # One pass: -o prints each hit's file:line: prefix, then each name the same match found on that line.
  while IFS=$'\t' read -r file name n first; do
    say="say \`${NAME_SAY[$name]}\`"; [ "${NAME_SAY[$name]}" = - ] && say="remove it, nothing replaces it"
    add WORDS "$label/$file" "$name" "retired: $say ($list), $n line(s), first at line $first"
  done < <(grep -oP "^[^:]+:\\d+:|$re" <<<"$hits" | awk '
    /:[0-9]+:$/ { sub(/:$/, ""); i = match($0, /:[0-9]+$/); f = substr($0, 1, i - 1); l = substr($0, i + 1); next }
    { k = f "\t" $0; if (!(k in n)) first[k] = l; if (seen[k] != l) n[k]++; seen[k] = l }
    END { for (k in n) print k "\t" n[k] "\t" first[k] }' | sort)
  return 0
}
# Rust or bash: Rust: over the 40-line limit for glue | carried by: ar-11698 | system: notes
