#!/usr/bin/env perl
# intake_callers.pl <root>: the files under <root> that run `kblab item add` (or `item plan`), `kblab board add`,
# or the programs behind them (`agent-queue add`, `notes ptask ... add`), one path a line, relative to <root>. tests/unit/agent_queue/queue_doc.bats holds each one to a row of
# agent-queue/docs/doors.md "Doors". A hit is a call, not text about one: a comment, a message in quotes
# and a hint with a <placeholder> argument are skipped, and so is notes-cli, which implements the writer.
#
# intake_callers.pl --exit4 <root>: the `file:line` of each `kblab board add` or `ptask add` that dies on a nonzero exit
# (`|| die`, `|| fail`, `|| exit [N]`, `|| return [N]`, or an `if !` around it, on the add's own line). The writer's exit 4
# means "sent to the outbox", which is filed, so a caller lists the exits it takes (`case $?` or `|| rc=$?`);
# agent-queue/docs/doors.md "Doors" ("a caller reads exit 4 as filed"). There is no escape: every automated writer may get 4.
use strict;
use warnings;
use File::Find;

my $exit4 = @ARGV && $ARGV[0] eq "--exit4" ? shift : 0;
my $root = shift or die "usage: intake_callers.pl [--exit4] <root>\n";
my @dirs = grep { -d "$root/$_" } qw(.local/bin .local/lib .local/src .claude/hooks .claude/skills .config/hunk);
my $skip_file = qr{\.(md|json|jsonl|conf|toml|example|tsv|ya?ml|pyc|lock|svg)$};
my $skip_dir  = qr{(^|/)(notes-cli|target|node_modules|__pycache__|\.git)(/|$)};
my $env  = qr/(?:[A-Za-z_]\w*=(?:"[^"]*"|'[^']*'|\S*)\s+)*/;
my $kblab = qr/kblab\s+(?:item\s+(?:add|plan)|board\s+add)(?![-\w])/;
my $cmd  = qr/(?:$kblab|(?:agent-queue(?:\s+-\S+)*|"?\$AQ"?|_board|notes(?:\s+--profile\s+\S+)?\s+ptask|np\s+\S+|\$BENCH_NOTES_CMD|"?\$NOTES"?\s+ptask|ptask)\b[^;&|#]*?(?<![-\w])add\b)/;
my $sh   = qr/(?:^|[;&|({]|\$\(|\b(?:then|do|else)\b)\s*$env$cmd/;
my $argv = qr/"ptask"[^#]*"add"|argv\(&\["add"|"ptask", &w\.project|"agent-queue"\s*,\s*"add"|"kblab"\s*,\s*(?:"item"\s*,\s*"(?:add|plan)"|"board"\s*,\s*"add")/;

my $ptask = qr/kblab\s+board\s|ptask|_board|\$NOTES|\$BENCH_NOTES_CMD|\bnp\s/;
my $dies  = qr/\|\|\s*(?:die|fail|exit|return)\b(?!\s+0)|^\s*(?:if|elif|while|until)\s+!\s/;

my %seen;
find({ no_chdir => 1, wanted => sub {
    my $f = $File::Find::name;
    return unless -f $f && !-l $f && $f !~ $skip_file && $f !~ $skip_dir;
    open(my $fh, '<', $f) or return;
    while (my $l = <$fh>) {
        next if $l =~ m{^\s*(?:#|//|\*|///)};
        next if $l =~ /<[a-z][a-z0-9 -]*>/;
        if ($exit4) {
            (my $at = "$f:$.") =~ s{^\Q$root\E/}{};
            $seen{$at} = 1 if $l =~ $sh && $l =~ $ptask && $l =~ $dies;
            next;
        }
        if ($l =~ $argv) { $seen{$f} = 1; last }
        while ($l =~ /($sh)/g) {
            if ($1 =~ /^\$\(/) { $seen{$f} = 1; last }
            my $pre = substr($l, 0, $-[1]);
            $pre =~ s/.*\$\(//;
            my $q = () = $pre =~ /(?<!\\)"/g;
            if ($q % 2 == 0) { $seen{$f} = 1; last }
        }
        last if $seen{$f};
    }
    close $fh;
} }, map { "$root/$_" } @dirs);
for (sort keys %seen) { s{^\Q$root\E/}{}; print "$_\n" }
