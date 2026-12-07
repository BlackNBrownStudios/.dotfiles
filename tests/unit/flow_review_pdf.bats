#!/usr/bin/env bats
# flow-review skill: scripts/to-pdf.py render() turns the template's markdown into the report's HTML.
# The head (context line, title, lede, meta grid, tally pills), the surface bands and the numbered
# step heads are what make the PDF scannable, so each is checked here on the worked example
# (references/example.md), the template itself and a README with no tally. No Chromium: render()
# alone, the part that knows the template's shape.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  FR="$ROOT/.claude/skills/authoring/flow-review"
}

# render FILE -> render()'s HTML on stdout, one block a line
render() {
  python3 -I - "$FR/scripts/to-pdf.py" "$1" <<'PY'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("to_pdf", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
print(mod.render(open(sys.argv[2], encoding="utf-8").read()))
PY
}

@test "example: one report head, context line above the title, lede below it" {
  run render "$FR/references/example.md"
  assert_success
  [ "$(grep -c '^<header class="head">' <<<"$output")" -eq 1 ]
  head=$(sed -n '/^<header class="head">/,/^<\/header>/p' <<<"$output")
  assert_equal "$(sed -n 2p <<<"$head")" '<p class="ctx">&lt;product&gt; - payment flow review - preview env</p>'
  assert_equal "$(sed -n 3p <<<"$head")" '<h1>Paying a facility, start to finish</h1>'
  grep -q '^<p class="lede">A family account pays' <<<"$head"
  # the preamble above the --- is not a report head: a plain h1, then the rule
  assert_line '<h1>Worked example (excerpt)</h1>'
  assert_line '<hr>'
}

@test "example: the tally is one pill per severity with the README's counts" {
  run render "$FR/references/example.md"
  assert_success
  pills=$(grep '^<div class="tally">' <<<"$output" | grep -o '<span class="sev [A-Za-z]*"><b>[0-9]*</b>' | sed -E 's/.*sev ([A-Za-z]*)"><b>([0-9]*).*/\1 \2/')
  assert_equal "$pills" $'FIX 10\nPOLISH 5\nVERIFY 1'
  refute_line --regexp '^<p>.*to fix'
}

@test "example: every ### step is numbered, in the README's own numbers, and each ## is a band" {
  run render "$FR/references/example.md"
  assert_success
  steps=$(grep -c '^### ' "$FR/references/example.md")
  [ "$steps" -gt 0 ]
  [ "$(grep -c '^<h3' <<<"$output")" -eq "$steps" ]
  nums=$(sed -n 's|^<h3 class="step"><span class="num">\([0-9]*\)</span>.*|\1|p' <<<"$output" | paste -sd' ')
  assert_equal "$nums" "$(sed -n 's/^### \([0-9]*\)\. .*/\1/p' "$FR/references/example.md" | paste -sd' ')"
  assert_line '<h3 class="step"><span class="num">2</span>Checkout</h3>'
  assert_line '<h2>Web</h2>'
  # a severity note keeps its badge
  assert_line --regexp '^<li><span class="sev OK">OK</span> The strongest screen'
}

@test "template: its meta bullets become the grid, and its placeholder tally stays a line" {
  run render "$FR/assets/template.md"
  assert_success
  assert_line '<dl class="meta"><dt>Web</dt><dd>&lt;url&gt;</dd><dt>App</dt><dd>&lt;url or build&gt;</dd><dt>Commit</dt><dd>&lt;sha&gt;</dd></dl>'
  assert_line '<p class="ctx">&lt;project&gt; - &lt;flow&gt; review - &lt;env&gt;</p>'
  assert_line '<h3 class="step"><span class="num">1</span>&lt;Step name&gt;</h3>'
  # the severity notes under a step are a list, never meta
  assert_line --regexp '^<li><span class="sev FIX">FIX</span>'
}

@test "a README without a tally still renders its head, escaped; one with neither renders plain" {
  f="$BATS_TEST_TMPDIR/README.md"
  printf '# A & B <x>\n\nlede only\n\n- **Web** [site](https://e.x)\n\n## Web\n\n### Not numbered\n' > "$f"
  run render "$f"
  assert_success
  assert_line '<h1>A &amp; B &lt;x&gt;</h1>'
  assert_line '<p class="lede">lede only</p>'
  refute_line --partial 'class="ctx"'
  refute_line --partial 'class="tally"'
  assert_line '<dl class="meta"><dt>Web</dt><dd><a href="https://e.x">site</a></dd></dl>'
  assert_line '<h3>Not numbered</h3>'
  # two lede paragraphs and no context line: neither is printed as one
  printf '# T\n\nThe first lede paragraph, a sentence.\n\nThe second one.\n\n- **Web**: https://e.x\n' > "$f"
  run render "$f"
  assert_success
  refute_line --partial 'class="ctx"'
  assert_line '<p class="lede">The first lede paragraph, a sentence.</p>'
  assert_line '<dl class="meta"><dt>Web</dt><dd>https://e.x</dd></dl>'
  printf '# Notes\n\nOne line.\n' > "$f"
  run render "$f"
  assert_success
  assert_output $'<h1>Notes</h1>\n<p>One line.</p>'
}

@test "a tally pill takes the first severity word of its part, and a wrapped bullet stays one item" {
  f="$BATS_TEST_TMPDIR/README.md"
  printf '# T\n\n**2 fix - 1 to verify the fix - 3 okay looking - 4 ok**\n\n## Web\n\n### 1. Step\n\n- **FIX** one\n  wrapped\n- **OK** two\n' > "$f"
  run render "$f"
  assert_success
  pills=$(grep '^<div class="tally">' <<<"$output" | grep -o '<span class="sev [A-Za-z]*"><b>[0-9]*</b>' | sed -E 's/.*sev ([A-Za-z]*)"><b>([0-9]*).*/\1 \2/')
  assert_equal "$pills" $'FIX 2\nVERIFY 1\nother 3\nOK 4'
  assert_line '<li><span class="sev FIX">FIX</span> one wrapped</li>'
  [ "$(grep -c '^<ul>' <<<"$output")" -eq 1 ]
  refute_line '<p>  wrapped</p>'
}
