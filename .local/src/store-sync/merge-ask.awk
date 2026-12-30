# merge-ask.awk <base> <ours> <theirs>: an ask in one status on both sides merged by key, to stdout (cmd_merge_ask,
# merge-ask.sh). -v won=<file: which side a stamp picked, for sync.log>. Exit 1 on a repeated key, a line that is not
# `key: value`, or a key set two ways that no stamp settles.
#
# A key only one side changed takes its value. One set two ways takes the side the first stamp of these that differs
# on the two sides picks, each a step agent-ask runs once and that two hosts ran on one copy within a sync window:
# 1. `judged_at:` the later: the pass whose answer went out (its delivery: keys are on that side; 0wfaIb, OKgGJu, ar-9190).
# 2. `closed_at:` the earlier: the close that ended it; the other closed a copy that had not seen it (EedeH2, the human
#    and agent-ask 8 s apart, 2026-12-30, ar-10911). The queue keeps its earlier close the same way (merge-item.awk 2).
# 3. `delivery_at:` the earlier: the delivery that happened (Jlj8QB, resumed on razer-laptop at 08:38:38 and found no
#    session here at 08:39:28, 2026-12-30, ar-10911).
# Two stamps compare only when both end in one offset (`Z` or `[+-]HHMM`) and have one length, so their strings sort by
# time. A two-way `answer:` or `answered_by:` is a real disagreement whatever the stamps say.
# An empty base has no lines, so each file is told by its name.
FILENAME == ARGV[1] { s = 1 }
FILENAME == ARGV[2] { s = 2 }
FILENAME == ARGV[3] { s = 3 }
{
  i = index($0, ":"); k = substr($0, 1, i - 1)
  if (i < 2 || k ~ /[[:space:]]/ || (s, k) in v) { bad = 1; exit }
  v[s, k] = $0
  if (s > 1 && !(k in seen)) { seen[k] = 1; order[++n] = k }
}
function stamp(s, k) { return (s, k) in v ? substr(v[s, k], length(k) + 3) : "" }
function zone(x) { return match(x, /(Z|[+-][0-9][0-9][0-9][0-9])$/) ? substr(x, RSTART) : "" }
END {
  if (bad) exit 1
  split("judged_at later closed_at earlier delivery_at earlier", rule, " ")
  for (r = 1; r < 6 && !e; r += 2) {
    jo = stamp(2, rule[r]); jt = stamp(3, rule[r])
    if (zone(jo) != "" && zone(jo) == zone(jt) && jo != jt && length(jo) == length(jt)) {
      e = ((jo > jt) == (rule[r + 1] == "later")) ? 2 : 3
      print "the " rule[r + 1] " " rule[r] ":, the one " (e == 2 ? "here" : "there") > won
    }
  }
  for (j = 1; j <= n; j++) {
    k = order[j]; b = (1, k) in v ? v[1, k] : SUBSEP
    o = (2, k) in v ? v[2, k] : SUBSEP; t = (3, k) in v ? v[3, k] : SUBSEP
    if (o == t || t == b) x = o; else if (o == b) x = t
    else if (e && k != "answer" && k != "answered_by") x = e == 2 ? o : t; else exit 1
    if (x != SUBSEP) print x
  }
}
