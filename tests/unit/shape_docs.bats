#!/usr/bin/env bats
# shape-grow's doc caps (.local/lib/shape_docs.py): a Markdown doc over its docs.conf cap may shrink and
# never grow, in words or in the words of its over-long paragraphs, and a new doc must fit.

bats_require_minimum_version 1.5.0

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
SG="$ROOT/.local/bin/shape-grow"

setup() {
  R="$BATS_TEST_TMPDIR/r"
  git init -q "$R"
  git -C "$R" config user.email t@t
  git -C "$R" config user.name t
  mkdir -p "$R/.config/shape-grow" "$R/tests"
  printf 'skip tests/*\ndocs 100 20 *.md\n' >"$R/.config/shape-grow/docs.conf"
}

commit() { git -C "$R" add -A && git -C "$R" commit -qm c --allow-empty; git -C "$R" rev-parse HEAD; }
# doc <file> <items> [words each] -> a list of <items> bullets, the dash counted as a word
doc() { local i j; for i in $(seq "$2"); do printf -- '-'; for j in $(seq $((${3:-10} - 1))); do printf ' w%s' "$j"; done; printf '\n'; done >"$R/$1"; }
grow() { run --separate-stderr "$SG" -C "$R" "$1" "$2"; }

@test "a doc over its word cap that grows is refused, and one that shrinks or keeps its length passes" {
  doc a.md 12; a=$(commit)
  doc a.md 13; b=$(commit)
  grow "$a" "$b"
  assert_failure 1
  assert_output --partial 'a.md doc 120->130 words, over 100'
  grow "$b" "$a"
  assert_success
  sed -i '1s/w1/v1/' "$R/a.md"; c=$(commit)
  grow "$b" "$c"
  assert_success
}

@test "a new doc must fit its cap: 110 words is refused, 100 passes" {
  a=$(commit)
  doc new.md 11; b=$(commit)
  grow "$a" "$b"
  assert_failure 1
  assert_output --partial 'new.md doc 0->110 words, over 100'
  doc new.md 10; c=$(commit)
  grow "$a" "$c"
  assert_success
}

@test "a paragraph past its cap is refused beside a longer one already there, and a split one passes" {
  doc a.md 1 40; a=$(commit)
  { doc b.md 1 30; cat "$R/b.md" >>"$R/a.md"; rm "$R/b.md"; }; b=$(commit)
  grow "$a" "$b"
  assert_failure 1
  assert_output --partial 'a.md:1 doc 20->30 words in paragraphs past 20'
  doc a.md 4 15; c=$(commit)
  grow "$a" "$c"
  assert_success
}

@test "headings, tables and fenced code are no paragraph" {
  a=$(commit)
  { printf '| '; printf 'w %.0s' $(seq 30); printf '|\n```\n'; printf 'w %.0s' $(seq 30); printf '\n```\n'; } >"$R/a.md"; b=$(commit)
  grow "$a" "$b"
  assert_success
}

@test "a skipped doc, a file that is no Markdown and a repo with no docs.conf are held to no cap" {
  a=$(commit)
  doc tests/a.md 20; doc a.txt 20; b=$(commit)
  grow "$a" "$b"
  assert_success
  rm "$R/.config/shape-grow/docs.conf"; c=$(commit)
  doc a.md 20; d=$(commit)
  grow "$c" "$d"
  assert_success
}

@test "the caps are read at the base: a change cannot raise its own" {
  doc a.md 12; a=$(commit)
  printf 'docs 9000 900 *.md\n' >"$R/.config/shape-grow/docs.conf"; doc a.md 13; b=$(commit)
  grow "$a" "$b"
  assert_failure 1
}

@test "a renamed doc is measured against its old path" {
  doc a.md 12; a=$(commit)
  mv "$R/a.md" "$R/b.md"; b=$(commit)
  grow "$a" "$b"
  assert_success
}

@test "a docs.conf line that does not parse is an error, never a pass" {
  printf 'docs many 20 *.md\n' >"$R/.config/shape-grow/docs.conf"; a=$(commit)
  doc a.md 1; b=$(commit)
  grow "$a" "$b"
  assert_failure 2
}

@test "--docs lists each doc over a cap, longest first, and --stock counts them" {
  doc a.md 12; doc b.md 20; doc c.md 2; doc d.md 1 30; commit >/dev/null
  run "$SG" --docs "$R"
  assert_success
  assert_output $'200 0 b.md\n120 0 a.md\n30 10 d.md'
  run "$SG" --stock --name r "$R"
  assert_line 'r_docs_over_cap=3'
}

@test "this repo's docs.conf parses and holds every doc but the tests' and the changelog" {
  run python3 -c "
import sys; sys.path.insert(0, '$ROOT/.local/lib')
from shape_docs import DOCS_CONF, doc_caps, parse_docs_conf
conf = parse_docs_conf(open('$ROOT/' + DOCS_CONF).read())
print(doc_caps(conf, '.local/src/docs/ci.md'), doc_caps(conf, 'tests/fixtures/a.md'), doc_caps(conf, 'CHANGELOG.md'))"
  assert_success
  assert_output '(3000, 150) None None'
}
