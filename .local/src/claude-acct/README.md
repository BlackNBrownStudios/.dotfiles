# claude-acct

Starts each `cl` session on the Claude account whose week is cheapest to spend from, and parks and moves sessions between accounts. Usage is the header of `claude-acct` here; the sources and their caps are `~/.config/claude-acct/sources` (its header is the format); the source a lane's Codex runs spend from is the `SOURCE` key in `~/.config/agentctl/README.md#schema`; burn and pace are the `usage-cleanup` and `fleet-pace` skills.

## A room read in a dispatch round

`room --json` reads in two halves (`lib/usage.sh`). The inputs are what no start of a round changes: each row's usage read (`fetch`, `fetch_source`), its session rate, an account's email, state and read time, the live claudes (`live_of`) and the running queue items' harnesses (`running_agents`). The verdict lays the round's picks not yet launched on them and decides: `CLAUDE_ACCT_PENDING` (`<harness> TAB <config dir>` a line, set by fleet-dispatch) counts each as a live, working session on its account or source, then `store usage-row`, `fold` and `room` give the answer.

`CLAUDE_ACCT_BASE` names a file the inputs are shared through. A whole `nospend` read (`room --json`) with no file there reads the inputs live and writes them to it (a temp file and a rename); with the file there, it reads them from it and reads nothing live. `room --source` and a read with spend never touch the file. The file is tagged lines (US-separated): `agents`, `live`, `row`, and last `read` with the seconds the live read took. fleet-dispatch names one in each round of picks (`start_round_pick`) and removes it when a park frees an account and when the round ends, so the picks of a round make one input read, not one each (ar-10060: 0.5 s a read on razer, 1.0 s warm on the workstation over 15 rows).
