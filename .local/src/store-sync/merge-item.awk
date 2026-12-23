# merge-item.awk <base> <ours> <theirs>: a queue item's header merged by key, to stdout (cmd_merge_item, merge-item.sh).
# -v mk=<the state's move stamp key> -v won=<file: what sync.log says of a rule's pick> -v clash=<file: the keys none settled>.
# Exit 1 on a repeated key or a line that is not `key: value`.
#
# A key one side changed takes that value. One set two ways takes a side's, by the first rule that picks one:
# 1. Requeue: the side that alone changed `requeued:`, since a requeue ends the run the other edit was about (ar-3010);
#    of two requeues the later stamp, the return to the queue in force (p59, ar-3439).
# 2. Close: the side that alone changed `status:` (ar-4219); of two closes to one status the earlier `finished:`, the
#    item's real close, as the later one re-recorded a landing (hc-1128, ucp-4472, ar-3439).
# 3. Two moves to one state: the later move stamp (`started:` in running/, `review:` in review/), the run now in force
#    (ar-9053, ar-9190).
# 4. One move: the side that alone set `review:`, else `started:`, else `session:`. It ran the item; the other edited
#    the copy that run had left. Why: dispatch started canary-bnb-money-thousands with its model: while the worker set
#    model: on the queued copy, the shape of every lost copy in the 7 days to 2026-12-22 (ar-11239).
# 5. `landed_by:` and `sessions:`, append-only lists, keep both sides' entries, this side's first, where rules 1 to 3
#    pick no side (ucp-4732, ar-10030).
# 6. `open_pr:` cleared on one side and pointed at another PR on the other keeps the PR, where no rule above picks a side:
#    the clear says the old PR landed (ar-11381, a lost copy on 2026-12-22, ar-11511). The clear stands when its side's
#    `pr:` or `landed_by:` names that PR: a landing clears the key only once no PR it lists is open.
# `pr:` and `merged:` pair by position, so when either is set two ways both come from one side, the picked one or this
# one: a key each would name a PR beside another PR's commit. A `merged:` dropped so is a clash when it holds a
# commit the kept side does not, since it records work that landed.
# Else this side's value stands and the key is named in <clash>. The stamps are now_utc's fixed-width UTC, so their
# strings sort by time; equal ones pick no side.

function val(s, k) { return (s, k) in v ? v[s, k] : SUBSEP }
function moved(s, k) { return (s, k) in v && v[s, k] != val(1, k) }
function twoway(k) { return moved(2, k) + moved(3, k) == 2 && v[2, k] != v[3, k] }
function blank(x) { return x == SUBSEP || x ~ /^[^:]*:[[:space:]]*$/ }
# lists(s, ref): side s records PR ref in pr: (`<ref> <ref>`) or landed_by: (`<session>=<ref> ...`).
function lists(s, ref) { return index(val(s, "pr") " ", " " ref " ") || index(val(s, "landed_by") " ", "=" ref " ") }
function lacks(k, from, into,   x, i, m) {
  m = split(val(from, k), x, " ")
  for (i = 2; i <= m; i++) if (index(val(into, k) " ", " " x[i] " ") == 0) return 1
  return 0
}
function list_union(k, o, t,   x, i, m, had, out) {
  if ((k != "landed_by" && k != "sessions") || o == SUBSEP || t == SUBSEP) return ""
  sub(/^[^:]*:[[:space:]]*/, "", o); sub(/^[^:]*:[[:space:]]*/, "", t); m = split(o " " t, x, " ")
  for (i = 1; i <= m; i++) if (!(x[i] in had)) { had[x[i]] = 1; out = out (out == "" ? "" : " ") x[i] }
  return k ": " out
}

# An empty base has no lines, so each file is told by its name.
FILENAME == ARGV[1] { s = 1 }
FILENAME == ARGV[2] { s = 2 }
FILENAME == ARGV[3] { s = 3 }
end[s] { next }
$0 == "---" { end[s] = 1; next }
{ i = index($0, ":"); k = substr($0, 1, i - 1)
  if (i < 2 || k ~ /[[:space:]]/ || (s, k) in v) { bad = 1; exit }
  v[s, k] = $0
  if (s > 1 && !(k in seen)) { seen[k] = 1; order[++n] = k } }

END {
  if (bad) exit 1
  ro = moved(2, "requeued"); rt = moved(3, "requeued"); o = val(2, "requeued"); t = val(3, "requeued")
  if (ro && rt && o != t && o ~ /Z$/ && t ~ /Z$/ && length(o) == length(t)) {
    e = o > t ? 2 : 3; print "requeued on two hosts; kept the later requeued: stamp's keys, the one " (e == 2 ? "here" : "there") > won }
  if (!ro && !rt) {
    ro = moved(2, "status"); rt = moved(3, "status"); o = val(2, "finished"); t = val(3, "finished")
    if (ro && rt && val(2, "status") == val(3, "status") && o != SUBSEP && t != SUBSEP && o != t) e = o < t ? 2 : 3
  }
  if (!ro && !rt && mk != "" && (2, mk) in v && (3, mk) in v && v[2, mk] != v[3, mk]) {
    e = v[2, mk] > v[3, mk] ? 2 : 3
    print "moved to one state on two hosts; kept the later " mk ": stamp's keys, the one " (e == 2 ? "here" : "there") > won }
  m = split("review started session", run, " ")
  for (j = 1; j <= m && !e && ro == rt; j++) if (moved(2, run[j]) != moved(3, run[j])) { ro = moved(2, run[j]); rt = !ro; by = run[j] }
  picked = e || ro != rt; side = !picked || (e ? e == 2 : ro) ? 2 : 3; pair = twoway("pr") || twoway("merged")
  for (j = 1; j <= n; j++) {
    k = order[j]; b = val(1, k); o = val(2, k); t = val(3, k)
    if (pair && (k == "pr" || k == "merged")) {
      r = val(side, k)
      if (moved(5 - side, k) && lacks(k, 5 - side, side) && (!picked || k == "merged")) lost = lost " " k ":"
    }
    else if (o == t || t == b) r = o
    else if (o == b) r = t
    else if ((!picked || by != "") && (r = list_union(k, o, t)) != "") un = un " " k ":"
    else if (picked) { r = val(side, k); if (by != "") took = took " " k ":" }
    else if (k == "open_pr" && blank(o) != blank(t)) {
      c = blank(o) ? 2 : 3; r = val(5 - c, k); ref = r; sub(/^[^:]*:[[:space:]]*/, "", ref); sub(/[[:space:]]+$/, "", ref)
      if (lists(c, ref)) { r = val(c, k); ref = "the clear, as that side landed " ref }
      print "open_pr: cleared " (c == 2 ? "here" : "there") " and set on the other side; kept " ref > won }
    else { r = o; lost = lost " " k ":" }
    if (r != SUBSEP) print r
  }
  if (took != "") print "moved " (ro ? "here" : "there") " (" by ":) and edited on the other side; kept the move's" took > won
  if (un != "") print "set" un " two ways; kept every entry of both sides" > won
  if (lost != "") printf "%s", lost > clash
}
