# merge-plan.awk: store-sync's `plan` merge driver (cmd_merge_plan) over `git merge-file --diff3
# --marker-size=40` output: each conflicted hunk settles on its own, the rest prints as it is.
# In a hunk, a base phase line (`- [ ]`, `- [-]`, `- [x]`) pairs with this side's and the other side's
# copy of the same phase: the same leading `P<n>` token, else one text after the box starting with the
# other's at a word boundary. A pair prints once, the furthest tick ([x] > [-] > [ ]), then the longer,
# then the greater line, so either host's merge reads the same. The other lines merge as merge-lesson's
# do: a line the other side removed goes, a line it added follows this side's with the blank line before
# it, and a line both sides added alike prints once. Exits 1 on an unclosed hunk.
function live(l) { return l ~ /[^[:space:]]/ }
function box(l) { return match(l, /^[[:space:]]*[-*+] \[[ xX-]\]/) ? substr(l, RLENGTH - 1, 1) : "" }
function rank(l, b) { b = box(l); return b == " " ? 0 : b == "-" ? 1 : 2 }
function text(l) { sub(/^[[:space:]]*[-*+] \[[ xX-]\][[:space:]]*/, "", l); return l }
function key(l) { l = text(l); return match(l, /^P[0-9]+[A-Za-z]?/) && substr(l, RLENGTH + 1, 1) !~ /[A-Za-z0-9]/ ? substr(l, 1, RLENGTH) : "" }
function same(a, b,   t) {
  if (key(a) != "" || key(b) != "") return key(a) == key(b)
  a = text(a); b = text(b)
  if (length(a) > length(b)) { t = a; a = b; b = t }
  return a != "" && index(b, a) == 1 && substr(b, length(a) + 1, 1) !~ /[A-Za-z0-9]/
}
function out(l) { print l; prev = l }
function better(a, b) {
  if (rank(a) != rank(b)) return rank(a) > rank(b) ? a : b
  if (length(a) != length(b)) return length(a) > length(b) ? a : b
  return a > b ? a : b
}
function settle(   i, j, k, m, nop, nbp, ntp, op, bp, tp, pair, used, cb, co, ct, del, add) {
  nop = nbp = ntp = 0
  for (i = 1; i <= no; i++) if (box(o[i]) != "") op[++nop] = i
  for (i = 1; i <= nb; i++) if (box(b[i]) != "") bp[++nbp] = i
  for (i = 1; i <= nt; i++) if (box(t[i]) != "") tp[++ntp] = i
  for (k = 1; k <= nbp; k++) {
    i = j = 0
    for (m = 1; m <= nop && !i; m++) if (!(op[m] in pair) && same(b[bp[k]], o[op[m]])) i = op[m]
    for (m = 1; m <= ntp && !j; m++) if (!(tp[m] in used) && same(b[bp[k]], t[tp[m]])) j = tp[m]
    if (i && j) { pair[i] = j; used[j] = 1 }
  }
  for (i = 1; i <= nb; i++) if (live(b[i])) cb[b[i]]++
  for (i = 1; i <= no; i++) if (live(o[i])) co[o[i]]++
  for (i = 1; i <= nt; i++) if (live(t[i]) && !(i in used)) ct[t[i]]++
  for (k in cb) { m = cb[k] - ct[k]; if (m > co[k]) m = co[k]; if (m > 0) del[k] = m }
  for (k in ct) { m = cb[k] > co[k] ? cb[k] : co[k]; if (ct[k] > m) add[k] = ct[k] - m }
  for (i = 1; i <= no; i++) {
    if (i in pair) { out(better(o[i], t[pair[i]])); continue }
    if (live(o[i]) && del[o[i]] > 0) { del[o[i]]--; continue }
    out(o[i])
  }
  for (i = 1; i <= nt; i++)
    if (!(i in used) && live(t[i]) && add[t[i]] > 0) {
      add[t[i]]--
      if (live(prev) && (t[i] ~ /^#/ || (i > 1 && !live(t[i - 1])))) out("")
      out(t[i])
    }
  no = nb = nt = 0
}
BEGIN { M = sprintf("%40s", ""); lt = M; gsub(/ /, "<", lt); bar = M; gsub(/ /, "|", bar)
        eq = M; gsub(/ /, "=", eq); gt = M; gsub(/ /, ">", gt) }
s == 0 && index($0, lt) == 1 { s = 1; next }
s == 1 && index($0, bar) == 1 { s = 2; next }
(s == 1 || s == 2) && $0 == eq { s = 3; next }
s == 3 && index($0, gt) == 1 { settle(); s = 0; next }
s == 1 { o[++no] = $0; next }
s == 2 { b[++nb] = $0; next }
s == 3 { t[++nt] = $0; next }
{ out($0) }
END { if (s) exit 1 }
