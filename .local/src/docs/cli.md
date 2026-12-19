# The CLI grammar

Every command a person or agent runs against the agent system goes through one front door, `kblab` (`.local/src/kblab`), in one grammar. The rows of `hub_core::action_table` are its leaves, so a verb runs the same from a terminal, the hub TUI and agent-web. Tools not yet folded into the table sit in the tree as backends: `kblab` maps the tool's own word onto the grammar (`kblab session show` runs `fleet-sessions explain`) and passes every other argument as given, until a later phase moves each one onto rows.

## Rules

1. A command reads `kblab <noun> <verb> [target] [key=value ...] [--yes] [--json] [--dry-run]`. Why: one shape means one help, one completion and one audit line for every verb.
2. The standard verbs are `list show add set drop start stop hold release open`; a new verb uses one of them, and a word outside them needs its reason in the PR. Why: a verb per tool is what made five CLIs.
3. A row sits in the tree at its audit `noun` and `verb` (`hub_core::audit` logs `noun.verb`), less any `<noun>-` prefix on the verb; two rows on one pair take their row names less the prefix, and a row named for its noun keeps its verb. Why: the word typed and the line logged then agree.
4. A new verb is a row in `action_table`, or a backend leaf in the `kblab` crate (`tree.rs`; the fleet nouns in `fleet.rs`; board, inbox, work, ops and site in `lab.rs`); nothing else adds a command. Why: the tree is data, and help and completion come from it.
5. `kblab help`, `kblab <noun>`, `kblab <noun> <verb> --help`, `kblab completion zsh` and `kblab gaps` are generated from the tree, never written by hand. Why: hand-written help drifts from what runs.
6. Exit 0 is ok, 1 is a failed run, 2 is usage: an unknown noun lists the nouns, an unknown verb lists that noun's verbs. A backend exits as its tool does. Why: a caller tells "fix the command" from "the work failed" without parsing words.
7. `--json` on a row prints `{"action", "ok", "output" or "error"}`; every `list` and `show` takes `--json`. A backend leaf declares what its tool does with it (`Json` in `tree.rs`: passed through, swapped for the tool's JSON verb, always JSON, or a gap); `--json` on a gap exits 2, and `kblab gaps` lists the gaps, the list the port closes. Why: agents read the JSON, people the text.
8. A row or backend leaf that asks for a confirm runs only with `--yes` or a typed `y` (twice for a `Confirm::Twice` one; `kblab ops power` and `ops drain` ask twice); a `do` row is audited, a `view` row is not. Why: the same confirm and audit as the hub and agent-web.
9. `--dry-run` prints the row and its arguments, or the backend command line, and runs nothing. Why: an agent checks where a command lands before it acts.
10. The crate's tree test fails on a leaf that names a missing row or a backend subcommand its tool lacks, on a `list` or `show` backend with no `--json` declared, and on a row the tree leaves out. Why: a dead leaf then fails CI before anyone types it.
11. `agentctl` runs only its own subcommands; a word it does not own dies naming `kblab`, never falling through to another CLI. Why: two doors to one row was the drift this replaces.
12. A backend leaf names a command on PATH, or `<repo>:<path>` for a script that stays in another repo (home-config's `scripts/hosts`), found at run time in the checkout project-map lists for that repo; a tool that takes its target before its verb (`notes ptask <project> list`) puts `{target}` in its argv, filled by the first word after the verb. Why: the script keeps its one home, and kblab never copies or guesses a path.
