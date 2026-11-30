# claude-acct

Starts each `cl` session on the Claude account whose week is cheapest to spend from, and parks and moves sessions between accounts. Usage is the header of `claude-acct` here; the sources and their caps are `~/.config/claude-acct/sources` (its header is the format); the source a lane's Codex runs spend from is the `SOURCE` key in `~/.config/agentctl/README.md#schema`; burn and pace are the `usage-cleanup` and `fleet-pace` skills.
