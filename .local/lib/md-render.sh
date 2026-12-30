# shellcheck shell=bash
# This file is SOURCED, never executed, so it carries a shell directive rather
# than a shebang (SC2148).
#
# md-render.sh - md_ascii, the one Unicode-to-ASCII fold for text shown in a terminal or
# pasted into a prompt (agentctl-inbox-plan; notes inbox-triage folds the same in triage/model.rs clean).
#
# Usage:
#   . "$HOME/.local/lib/md-render.sh"
#   md_ascii < in > out

# md_ascii -- stdin to stdout, Unicode punctuation folded to ASCII.
#
# The mapping is the one notes-version-summary's `sanitize()` (fleet `version_notes/summary.rs`)
# applies, the shell's one copy of it. iconv is the BACKSTOP, not the strategy: on its own it
# drops an em dash to NOTHING, joining the two words it separated. The named substitutions must run first.
md_ascii() {
  sed -E \
    -e 's/\xE2\x80\x94/ - /g' -e 's/\xE2\x80\x93/-/g' \
    -e "s/\xE2\x80\x98/'/g" -e "s/\xE2\x80\x99/'/g" \
    -e 's/\xE2\x80\x9C/"/g' -e 's/\xE2\x80\x9D/"/g' \
    -e 's/\xE2\x80\xA6/.../g' -e 's/\xE2\x86\x92/->/g' -e 's/\xE2\x86\x90/<-/g' \
    -e 's/\xE2\x80\xA2/-/g' -e 's/\xC2\xB7/-/g' -e 's/\xC2\xA0/ /g' |
    { iconv -c -f UTF-8 -t ASCII 2>/dev/null || cat; }
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: notes
