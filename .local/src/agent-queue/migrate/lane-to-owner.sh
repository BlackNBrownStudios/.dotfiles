#!/usr/bin/env bash
# lane-to-owner.sh [--queue <dir>] [--verdicts <file>] -- the one data pass of ar-7683 P7: a board row's
# `lane` became its `owner`, so the records that kept it take the new key.
#   - each queue item's head (the lines before its first `---`): `lane: agent|human` becomes `owner: ...`;
#     a free-text `owner:` already there becomes `owner_note:` first, and a free-text `lane:` becomes
#     `lane_note:`, so no reader takes prose for an owner. The item keeps its mtime (`mine --newest` reads it).
#   - each fleet-dispatch verdict line: its `lane` key becomes `owner`, in place in the object.
# Idempotent: a second run changes nothing. The queue rewrite holds the queue lock (.lock, as agent-queue
# writers take it). The verdicts file has no lock of its own (every writer appends), so the rewrite reads
# to its last whole line, converts, and re-reads any lines appended meanwhile before the swap.
set -euo pipefail

# shellcheck source=../../../lib/agent-store.sh
. "$(dirname "$(readlink -f "$0")")/../../../lib/agent-store.sh"   # store_dir: each store by its registry name
queue="${AGENT_QUEUE_DIR:-$(store_dir queue)}"
verdicts="${FLEET_DISPATCH_DIR:-$(store_dir dispatch)}/verdicts.jsonl"
while [ $# -gt 0 ]; do
  case "$1" in
    --queue) queue="${2:?--queue needs a dir}"; shift 2 ;;
    --verdicts) verdicts="${2:?--verdicts needs a file}"; shift 2 ;;
    *) echo "usage: lane-to-owner.sh [--queue <dir>] [--verdicts <file>]" >&2; exit 2 ;;
  esac
done

# The head rewrite of every item under <queue> in one process, printing how many it rewrote. One process,
# not a tool per item: queue writers give up on the lock after LOCK_WAIT (10 s), and a per-item awk, cmp,
# touch and mv held it 36 s over the live queue (15128 items, measured 2026-12-18). A file's bytes are kept
# outside the lines it renames (no newline added), and its mode and mtime are kept.
# shellcheck disable=SC2016 # perl source, not shell
HEAD_PL='use File::Find; my $n = 0;
  find({ no_chdir => 1, wanted => sub {
    my $f = $_;
    return unless $f =~ /\.md\z/ && -f $f && !-l $f;
    open(my $in, "<", $f) or return; my $s = do { local $/; <$in> }; close $in;
    my @l = split /(?<=\n)/, $s;
    for (@l) {
      my ($b, $nl) = /\A(.*?)(\n?)\z/s;
      last if $b eq "---";
      if ($b =~ /\Aowner: (.*)\z/s) { $b = "owner_note: $1" if $1 ne "agent" && $1 ne "human" }
      elsif ($b =~ /\Alane: (.*)\z/s) { $b = (($1 eq "agent" || $1 eq "human") ? "owner: " : "lane_note: ") . $1 }
      $_ = $b . $nl;
    }
    my $t = join "", @l;
    return if $t eq $s;
    my @st = stat $f; my $tmp = "$f.owner.$$";
    open(my $out, ">", $tmp) or die "lane-to-owner: $tmp: $!\n"; print $out $t; close $out or die "lane-to-owner: $tmp: $!\n";
    chmod $st[2] & 07777, $tmp; utime $st[8], $st[9], $tmp; rename $tmp, $f or die "lane-to-owner: $f: $!\n";
    $n++;
  } }, $ARGV[0]);
  print "$n\n";'

items=0
if [ -d "$queue" ]; then
  exec 8>"$queue/.lock"
  flock -w 60 8 || { echo "lane-to-owner: the queue lock stayed busy 60 s; nothing changed, run it again" >&2; exit 1; }
  items=$(perl -e "$HEAD_PL" "$(readlink -f "$queue")")   # resolved: find() does not descend a symlinked top dir
  exec 8>&-
fi

# shellcheck disable=SC2016 # jq source, not shell
VERDICT_JQ='. as $l | (fromjson? // null) as $o
  | if ($o | type) == "object" and ($o | has("lane")) and ($o | has("owner") | not)
    then $o | with_entries(if .key == "lane" then .key = "owner" else . end) | tojson
    else $l end'

# whole_upto <file> <bytes> -> the byte count of its lines that end within the first <bytes>, so a read
# never cuts a line a writer is still appending.
whole_upto() { head -c "$2" "$1" | perl -e 'local $/; my $s = <STDIN> // ""; print rindex($s, "\n") + 1'; }

lines=0
if [ -f "$verdicts" ]; then
  tmp="$verdicts.owner.$$"
  n=$(whole_upto "$verdicts" "$(stat -c %s "$verdicts")")
  head -c "$n" "$verdicts" | jq -rR "$VERDICT_JQ" >"$tmp"
  # Lines appended during the pass, converted the same way, until no whole line is left unread.
  while m=$(whole_upto "$verdicts" "$(stat -c %s "$verdicts")"); [ "$m" -gt "$n" ]; do
    dd if="$verdicts" iflag=skip_bytes,count_bytes skip="$n" count="$((m - n))" status=none | jq -rR "$VERDICT_JQ" >>"$tmp"
    n=$m
  done
  tail -c +"$((n + 1))" "$verdicts" >>"$tmp"   # a torn last line stays as it was
  if cmp -s "$verdicts" "$tmp"; then rm -f "$tmp"
  else
    lines=$(diff "$verdicts" "$tmp" | grep -c '^>' || true)
    mv "$tmp" "$verdicts"
  fi
fi

echo "lane-to-owner: $items queue items, $lines verdict lines rewritten"
