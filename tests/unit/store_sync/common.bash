# shellcheck shell=bash
# store-sync: every machine is a peer clone of the agent store, and each write reaches origin at
# once, or backup while origin is down. The remotes here are local bare repos (file paths, so no
# network), each "machine" is a clone under the sandbox, and every sync runs in the foreground.
# One file of the setup and fixtures every tests/unit/store_sync/*.bats file loads; the old tests/unit/store_sync.bats is split by concern so CI shards can spread it.

setup() {
  bats_require_minimum_version 1.5.0
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init
  BIN="$REPO_ROOT/.local/bin/store-sync"
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
  export STORE_SYNC_SSH_KEY=/nonexistent
  R="$SANDBOX/remotes"
  ORIGIN="$R/origin.git" BACKUP="$R/backup.git"
  mkdir -p "$R"
  git init -q --bare -b master "$ORIGIN"
  git init -q --bare -b master "$BACKUP"
  local seed="$SANDBOX/seed"
  git init -q -b master "$seed"
  mkdir -p "$seed/lessons/_archive" "$seed/queue" "$seed/bench" "$seed/daylog" "$seed/anchors" "$seed/shepherd" "$seed/dispatch"
  printf 'due 0\n' > "$seed/shepherd/.due"
  printf '# P Lessons\n\n- **2026-11-01** base\n' > "$seed/lessons/p.md"
  cp "$seed/lessons/p.md" "$seed/lessons/_archive/p-evidence.md"
  cp "$seed/lessons/p.md" "$seed/shepherd/orders.md"
  printf '{"could_start":0}\n' > "$seed/dispatch/headroom.json"
  printf '0\n' > "$seed/bench/findings.last"
  printf '{"as_of":0}\n' > "$seed/bench/prs.json"
  printf '0\nk=0\n' > "$seed/bench/chain.0.counts"
  printf '0\nk=0\n' > "$seed/bench/chain.1796.counts"
  printf '0\n' > "$seed/bench/chain.orphans.tsv"
  printf '0\n' > "$seed/bench/chain.ready.tsv"
  printf 'id: 0\n' > "$seed/shepherd/0bb7fbc0"
  printf '## pass 0\n' > "$seed/shepherd/log.md"
  printf 'state: open\n' > "$seed/queue/item.md"
  printf '{"n":0}\n' > "$seed/queue/events.jsonl"
  : > "$seed/bench/.keep"
  printf '{\n "head": 0,\n "x": 1,\n "y": 1,\n "z": 1,\n "w": 1,\n "tail": 0\n}\n' > "$seed/daylog/d.json"
  printf '# p\n\n## Decisions\n- d1\n\n## Notes\nhand\n<!-- AUTO:START -->\ngen 0\n<!-- AUTO:END -->\n' > "$seed/anchors/p.md"
  printf '*.jsonl merge=union\nsessions/*/*-wind-down.md merge=union\ndaylog/*.json merge=derived\nanchors/*.md merge=derived\n' > "$seed/.gitattributes"
  printf '.sync/\n' > "$seed/.gitignore"
  git -C "$seed" add -A && git -C "$seed" commit -q -m seed
  git -C "$seed" push -q "$ORIGIN" master
  git -C "$seed" push -q "$BACKUP" master
  export STORE_SYNC_CONF="$SANDBOX/store.env"
  conf "$ORIGIN"
}

# conf <origin url>: the machine-wide store.env every clone reads.
conf() { printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$1" "$BACKUP" > "$STORE_SYNC_CONF"; }

# peer <name>: a joined clone at $SANDBOX/<name>.
peer() {
  git clone -q "$ORIGIN" "$SANDBOX/$1"
  AGENT_STORE_DIR="$SANDBOX/$1" "$BIN" join >/dev/null
}

# on <name> <args...>: run store-sync as that machine.
on() { local m="$1"; shift; AGENT_STORE_DIR="$SANDBOX/$m" "$BIN" "$@"; }

show() { git -C "$1" show "master:$2"; }

# close_item <machine> <status> -- the machine closes queue item x: queue/done/<day>/x.md, as agent-queue
# writes it, with a merged: line for an ok close that had a PR.
close_item() {
  local d="$SANDBOX/$1/queue/done/2026-11-20"
  mkdir -p "$d"
  { printf 'slug: x\nstatus: %s\n' "$2"
    [ "$2" != ok ] || printf 'merged: abc123\n'
    printf 'note: closed on %s\n---\ntask\n' "$1"; } > "$d/x.md"
}

# ask <machine> <status> [key: value lines]: rewrite the ask asks/p/A1.md on that machine.
ask() {
  local m="$1" st="$2"; shift 2
  mkdir -p "$SANDBOX/$m/asks/p"
  { printf 'id: A1\nproject: p\nstatus: %s\nquestion: ship it?\n' "$st"; printf '%s\n' "$@"; } > "$SANDBOX/$m/asks/p/A1.md"
}

# Helpers the clone and backup files share.
tip() { git -C "$1" rev-parse master; }

# snap <remote>: the tree of backup's snapshot branch; on_snap <remote> <path> prints a file of it.
snap() { git -C "$1" rev-parse -q --verify 'snapshot^{tree}'; }
on_snap() { git -C "$1" show "snapshot:$2"; }

# master_tree <remote>: the tree of its master, which a snapshot of the same HEAD matches.
master_tree() { git -C "$1" rev-parse 'master^{tree}'; }

# notes_clone <name>: a ~/.notes clone with both remotes, as notes-sync-bootstrap.sh leaves it.
notes_clone() {
  git clone -q "$ORIGIN" "$SANDBOX/$1"
  git -C "$SANDBOX/$1" remote add backup "$BACKUP"
}

# notes_on <name> <args...>: run the notes store's sync as that machine, with its own state dir.
notes_on() { local m="$1"; shift; HOME="$SANDBOX/home-$m" NOTES_DIR="$SANDBOX/$m" "$BIN" --store notes "$@"; }

pages() { grep -c '^agent-notify' "$NOTES_FIXTURE/calls.log" 2>/dev/null || true; }

# run_item <machine> <slug>: a running item with a run header, as a worker's start writes it. The body
# is load-bearing: it keeps a requeued copy above git's 50% rename similarity, so the driver sees one item.
run_item() {
  mkdir -p "$SANDBOX/$1/queue/running"
  { printf 'slug: %s\nproject: p\nagent: ocfree\nqueued: 2026-11-23T21:19:07Z\nowner: agent\n' "$2"
    printf 'session: lab:w-29\naccount: ocfree\norigin: run\nmodel: beam\nhost: b\nstarted: 2026-11-23T21:38:06Z\n'
    printf 'sessions: ses_1\nlane_run: caff\n---\nfix(x): a task title long enough to read as one item\n'
    printf 'The body of the item, so a requeue that drops the run header is still the same file to git rename detection.\n'; } > "$SANDBOX/$1/queue/running/$2.md"
  on "$1" --now >/dev/null
}
