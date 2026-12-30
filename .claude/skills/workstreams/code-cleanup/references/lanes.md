# code-cleanup: lanes

Per lane: where candidates come from, the proof a row needs, and what is not a finding. Tools per language are in `~/.claude/skills/stack-review/references/tools.md`. Use only what the repo already has.

## dead

- Find: the repo's own dead-code check first (dotfiles: `tests/lint-dead-code.py`, with what it keeps on purpose in `tests/dead-code.baseline`), else the language's tool.
- Proof: no caller of any kind. Check code, tests, timers and units, key binds, menus, CI workflows, hooks, skills and docs, both dotfiles repos, and hosts that run it over ssh. Code that only its own test calls is dead, and the test goes too. A verb or flag a person could type is the features lane, even with no caller in code.
- Not a finding: an entry point the platform calls by name, or a line the baseline keeps with a reason that still holds.

## copies

- Find: `shape-grow --stock [<dir>...]` for textual copies and `shape-grow --bodies [<dir>]` for one body under two names, then `stack-review` 3b for the same job in other words.
- Proof: a diff of the copies, saying whether they have drifted. A drifted copy is a bug: find which one is right before folding, and test that case.
- Fix: every caller uses the one owner, and the other copies are deleted in the same PR. In dotfiles the owner is the fact's row in the Owners table (`~/.local/src/docs/fleet-states.md`).
- Not a finding: look-alikes that change for different reasons.

## refactor

- Find: files and functions over the repo's size cap (`.config/shape-grow/size.conf` where there is one), files that mix input, logic and output, and import cycles.
- Proof: the existing tests cover the behaviour and pass with their assertions unedited. Where they do not cover it, a test that pins today's behaviour lands first.
- Order: by how often the file changes (`git log --since='90 days ago' --name-only --format= | sort | uniq -c | sort -rn`), then size. A large file nobody touches costs little.
- Not a finding: a file under the cap that reads fine.

## guards

- Find: every hook in `settings.json` and every check behind it (`~/.claude/hooks/README.md` is the map), plus lint rules and gates that refuse work.
- Count, over 14 days: blocks per guard. `claude-recall stats --kind denied --top 0` covers only the rows skills declare in `metadata.replaces`; for the rest, count the deny messages in the transcripts and say in the report that you did.
- Proof: read a sample of its blocks, 20 or all of them when there are fewer, and mark each right (it stopped a real mistake) or wrong (it stopped good work). Give both numbers.
- Picks: mostly wrong, narrow it or delete it; two guards on one mistake, merge them; the fault it stopped can no longer happen, delete it. A low count alone is never the reason: a guard against a rare loss is meant to be quiet.
- Never listed: a rule marked invariant (`fleet-bench rules`), and anything protecting logins, secrets, releases or data.

## settings

- Find: the repo's settings registry and env defaults. In dotfiles, `kblab setting list` lists them and `kblab setting history` shows which were ever set by hand.
- Proof: one value on every host and project, never changed by hand, and no test that needs another value.
- Fix: fold it to a constant, and delete its registry row, docs, fixtures and the code for the values nobody picks.

## features

- Find: verbs, flags, views, panels, reports and timers inside a tool, with little or no use. Start with the ones `--help` lists and no caller uses.
- Count, over 30 days: runs by sessions, by the human (shell history, read only), by timers and by other scripts, and who reads the output. A timer that writes a file nobody opens is not use.
- Session runs of a whole tool: `claude-recall tool-output --days 30 --by command --top 0` (it takes minutes; run it once, in the background). It counts only the first command of a Bash call. For a verb or flag, search the transcripts (`claude-recall roots` names the dirs) for the tool and verb together, and read the hits: a mention is not a run. Not `stats --kind script`, which sees only scripts inside skills.
- Say what the count misses, and never write 0 for a use no command could see. A key press or a page view is not logged, so a feature reached only that way is a question for the human.
- Fix: delete the feature with its tests, docs, settings, watch and data store in one PR.
