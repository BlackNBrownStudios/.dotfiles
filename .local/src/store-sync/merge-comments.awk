# merge-comments.awk <base> <ours> <theirs>: a queue item's body (from its `---` on) where both sides only added
# lines after the base's own, to stdout (cmd_merge_item, merge-item.sh): the base, then both sides' new lines merged
# in order, this side's first on a tie and a line both added once. Exit 1 unless the base has a `## Comments` line and
# each side starts with every base line, so a body edit stays a clash.
# The new lines are `agent-queue comment` lines, `<UTC time> <author>: <text>` appended under that block
# (setverbs.rs with_comment), whose fixed-width UTC stamps sort by time. Why: a coordinator and the item's session
# each commented on ar-12318 within 11 s on two hosts, and the text merge kept one as a lost copy (2026-12-30, ar-10911).
FILENAME == ARGV[1] { s = 1 }
FILENAME == ARGV[2] { s = 2 }
FILENAME == ARGV[3] { s = 3 }
{ n[s]++; l[s, n[s]] = $0; if (s == 1 && $0 == "## Comments") block = 1 }
END {
  if (!block) exit 1
  for (s = 2; s <= 3; s++) for (i = 1; i <= n[1]; i++) if (!((s, i) in l) || l[s, i] "" != l[1, i] "") exit 1
  for (i = 1; i <= n[1]; i++) print l[1, i]
  o = n[1] + 1; t = n[1] + 1
  while (o <= n[2] || t <= n[3]) {
    if (t > n[3] || (o <= n[2] && l[2, o] "" <= l[3, t] "")) { x = l[2, o++]; if (t <= n[3] && l[3, t] == x) t++ }
    else x = l[3, t++]
    print x
  }
}
