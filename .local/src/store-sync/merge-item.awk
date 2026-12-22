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
# 5. `landed_by:` and `sessions:`, append-only lists, keep both sides' entries, this side's first (ucp-4732, ar-10030).
# Else this side's value stands and the key is named in <clash>. The stamps are now_utc's fixed-width UTC, so their
# strings sort by time; equal ones pick no side.

function val(s, k) { return (s, k) in v ? v[s, k] : SUBSEP }
function moved(s, k) { return (s, k) in v && v[s, k] != val(1, k) }
function list_union(k, o, t,   x, i, m, had, out) {
  if ((k != "landed_by" && k != "sessions") || o == SUBSEP || t == SUBSEP) return ""
  sub(/^[^:]*:[[:space:]]*/, "", o); sub(/^[^:]*:[[:space:]]*/, "", t); m = split(o " " t, x, " ")
  for (i = 1; i <= m; i++) if (!(x[i] in had)) { had[x[i]] = 1; out = out (out == "" ? "" : " ") x[i] }
  un = un " " k ":"; return k ": " out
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
  for (j = 1; j <= n; j++) {
    k = order[j]; b = val(1, k); o = val(2, k); t = val(3, k)
    if (o == t || t == b) r = o
    else if (o == b) r = t
    else if (e || ro != rt) { r = (e ? e == 2 : ro) ? o : t; if (by != "") took = took " " k ":" }
    else if ((r = list_union(k, o, t)) == "") { r = o; lost = lost " " k ":" }
    if (r != SUBSEP) print r
  }
  if (took != "") print "moved " (ro ? "here" : "there") " (" by ":) and edited on the other side; kept the move's" took > won
  if (un != "") print "set" un " two ways; kept every entry of both sides" > won
  if (lost != "") printf "%s", lost > clash
}
