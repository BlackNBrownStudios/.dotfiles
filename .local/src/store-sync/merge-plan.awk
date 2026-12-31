# merge-plan.awk: store-sync's `plan` merge driver (cmd_merge_plan) over `git merge-file --diff3
# --marker-size=40` output: each conflicted hunk settles on its own, the rest prints as it is.
# In a hunk, a base phase line (`- [ ]`, `- [-]`, `- [x]`) pairs with this side's and the other side's
# copy of the same phase: the same leading `P<n>` token, else one text after the box starting with the
# other's at a word boundary. A pair prints once at the furthest tick ([x] > [-] > [ ]), with the text
# of the side that changed it from the base, so a phase one host reworded (shorter or not) keeps the
# rewording when the other only ticked it. When both changed the text, the furthest tick's line wins,
# then the longer, then the greater, so either host's merge reads the same. An untick loses to the
# other side's tick, and a phase with no `P<n>` reworded past its prefix no longer pairs, so it merges
# as the lines below do (the other side's tick of it is lost). The other lines merge as
# merge-lesson's do: a line the other side removed goes, a line it added follows this side's with the
# blank line before it, and a line both sides added alike prints once. A line's row mark, `<!-- row:<id> -->`
# (agent-queue add --plan writes it), is no part of its text: a side that only gained one changed nothing, a mark
# one line of each side holds pairs those lines first (unless a side moved it to another phase's line), and the pair prints with the mark a side changed from the
# base, else the one either has. Exits 1 on an unclosed hunk; a
# CRLF file's lines pair and close a hunk with their CR, which the output keeps. `-v board=1`, the `board`
# driver's (cmd_merge_board): no phase pairing, and a row's indented lines go with a row line one side
# removed, so an outbox line one host consumed stays gone and an archived row leaves no note behind (ar-8531).
function live(l) { return l ~ /[^[:space:]]/ }
function box(l) { return match(l, /^[[:space:]]*[-*+] \[[ xX-]\]/) ? substr(l, RLENGTH - 1, 1) : "" }
function rank(l, b) { b = box(l); return b == " " ? 0 : b == "-" ? 1 : 2 }
# mark <line>: its row mark, "" for none, with MS and ML its place: the last on the line outside a code span, as
# row_mark reads it (.local/src/fleet-store/src/plans.rs). The board driver's lines have none.
function mark(l,   at, s, n, pre, post, m) {
  MS = ML = at = 0; m = ""
  while (!board && match(substr(l, at + 1), /<!-- row:[a-z][a-z0-9]*-[0-9]+ -->/)) {
    s = at + RSTART; n = RLENGTH; at = s + n - 1
    pre = substr(l, 1, s - 1); post = substr(l, s + n)
    if (gsub(/`/, "", pre) % 2 && index(post, "`")) continue
    MS = s; ML = n; m = substr(l, s, n)
  }
  return m
}
function bare(l,   pre) {
  if (mark(l) == "") return l
  pre = substr(l, 1, MS - 1); sub(/ +$/, "", pre)
  return pre substr(l, MS + ML)
}
function text(l) { l = bare(l); sub(/^[[:space:]]*[-*+] \[[ xX-]\][[:space:]]*/, "", l); sub(/\r$/, "", l); return l }
function key(l) { l = text(l); return match(l, /^P[0-9]+[A-Za-z]?/) && substr(l, RLENGTH + 1, 1) !~ /[A-Za-z0-9]/ ? substr(l, 1, RLENGTH) : "" }
function same(a, b,   t) {
  if (key(a) != "" || key(b) != "") return key(a) == key(b)
  a = text(a); b = text(b)
  if (length(a) > length(b)) { t = a; a = b; b = t }
  return a != "" && index(b, a) == 1 && substr(b, length(a) + 1, 1) !~ /[A-Za-z0-9]/
}
function out(l) { print l; prev = l }
# orphan <line> <removed>: in board mode, whether the line is an indented line of a row line this hunk removed.
function orphan(l, removed) {
  if (!board) return 0
  if (l ~ /^[ \t]/ && live(l)) return dead
  dead = live(l) && removed
  return 0
}
function head(l) { return match(l, /^[[:space:]]*[-*+] \[[ xX-]\][[:space:]]*/) ? substr(l, 1, RLENGTH) : "" }
# moved <a> <b> <c>: the mark a pair prints: the one that differs from the base's, else the one either has.
function moved(a, b, c) {
  if (a == b || b == "" || (b == c && a != "")) return a
  if (a == "" || a == c || length(a) < length(b)) return b
  return length(a) > length(b) || a > b ? a : b
}
function better(a, b, c,   l, m) {
  m = moved(mark(a), mark(b), mark(c)); l = wording(bare(a), bare(b), bare(c))
  if (m == "") return l
  if (b > a) { c = a; a = b; b = c }
  if (bare(a) == l && mark(a) == m) return a
  if (bare(b) == l && mark(b) == m) return b
  return l ~ /\r$/ ? substr(l, 1, length(l) - 1) " " m "\r" : l " " m
}
function wording(a, b, c,   w, l) {
  if (rank(a) == rank(b)) {
    if (a == c || b == c) return a == c ? b : a
    if (length(a) != length(b)) return length(a) > length(b) ? a : b
    return a > b ? a : b
  }
  w = rank(a) > rank(b) ? a : b; l = w == a ? b : a
  return text(w) == text(c) && text(l) != text(c) ? head(w) text(l) (l ~ /\r$/ ? "\r" : "") : w
}
# bymark <line> <lines> <n> <at>: the one of the <n> phase lines at <at> that holds the mark of <line>, 0 for none or two.
function bymark(l, a, n, at,   m, k, f) {
  if ((m = mark(l)) == "") return 0
  for (k = 1; k <= n; k++) if (mark(a[at[k]]) == m) { if (f) return 0; f = at[k] }
  return f
}
# strayed <base line> <its place> <side line> <its place> <side> <n> <at> <nbp> <bp>: the side put the base line's mark on
# another phase: that line's text is another base line's, or the side still has the base line's text on a line of its own.
function strayed(l, x, r, y, a, n, at, nbp, bp,   k) {
  if (text(l) == text(r)) return 0
  for (k = 1; k <= n; k++) if (at[k] != y && text(a[at[k]]) == text(l)) return 1
  for (k = 1; k <= nbp; k++) if (bp[k] != x && text(b[bp[k]]) == text(r)) return 1
  return 0
}
function settle(   i, j, k, m, bo, bt, uo, ut, nop, nbp, ntp, op, bp, tp, pair, pb, used, cb, co, ct, del, add) {
  nop = nbp = ntp = 0
  for (i = 1; i <= no; i++) if (box(o[i]) != "") op[++nop] = i
  for (i = 1; i <= nb; i++) if (box(b[i]) != "") bp[++nbp] = i
  for (i = 1; i <= nt; i++) if (box(t[i]) != "") tp[++ntp] = i
  for (k = 1; !board && k <= nbp; k++) {
    if (!bymark(b[bp[k]], b, nbp, bp)) continue
    if ((i = bymark(b[bp[k]], o, nop, op)) && !strayed(b[bp[k]], bp[k], o[i], i, o, nop, op, nbp, bp)) { bo[k] = i; uo[i] = 1 }
    if ((j = bymark(b[bp[k]], t, ntp, tp)) && !strayed(b[bp[k]], bp[k], t[j], j, t, ntp, tp, nbp, bp)) { bt[k] = j; ut[j] = 1 }
  }
  for (k = 1; !board && k <= nbp; k++) {
    i = bo[k]; j = bt[k]
    for (m = 1; m <= nop && !i; m++) if (!(op[m] in pair) && !(op[m] in uo) && same(b[bp[k]], o[op[m]])) i = op[m]
    for (m = 1; m <= ntp && !j; m++) if (!(tp[m] in used) && !(tp[m] in ut) && same(b[bp[k]], t[tp[m]])) j = tp[m]
    if (i && j) { pair[i] = j; pb[i] = bp[k]; used[j] = 1 }
  }
  for (i = 1; i <= nb; i++) if (live(b[i])) cb[bare(b[i])]++
  for (i = 1; i <= no; i++) if (live(o[i])) co[bare(o[i])]++
  for (i = 1; i <= nt; i++) if (live(t[i]) && !(i in used)) ct[bare(t[i])]++
  for (k in cb) { m = cb[k] - ct[k]; if (m > co[k]) m = co[k]; if (m > 0) del[k] = m }
  for (k in ct) { m = cb[k] > co[k] ? cb[k] : co[k]; if (ct[k] > m) add[k] = ct[k] - m }
  dead = 0
  for (i = 1; i <= no; i++) {
    if (i in pair) { out(better(o[i], t[pair[i]], b[pb[i]])); continue }
    k = bare(o[i]); m = live(k) && del[k] > 0
    if (orphan(o[i], m) || m) { if (m) del[k]--; continue }
    out(o[i])
  }
  dead = 0
  for (i = 1; i <= nt; i++) {
    k = bare(t[i])
    if (!orphan(t[i], cb[k] > co[k]) && !(i in used) && live(k) && add[k] > 0) {
      add[k]--
      if (live(prev) && (t[i] ~ /^#/ || (i > 1 && !live(t[i - 1])))) out("")
      out(t[i])
    }
  }
  no = nb = nt = 0
}
BEGIN { M = sprintf("%40s", ""); lt = M; gsub(/ /, "<", lt); bar = M; gsub(/ /, "|", bar)
        eq = M; gsub(/ /, "=", eq); gt = M; gsub(/ /, ">", gt) }
s == 0 && index($0, lt) == 1 { s = 1; next }
s == 1 && index($0, bar) == 1 { s = 2; next }
(s == 1 || s == 2) && ($0 == eq || $0 == eq "\r") { s = 3; next }
s == 3 && index($0, gt) == 1 { settle(); s = 0; next }
s == 1 { o[++no] = $0; next }
s == 2 { b[++nb] = $0; next }
s == 3 { t[++nt] = $0; next }
{ out($0) }
END { if (s) exit 1 }
