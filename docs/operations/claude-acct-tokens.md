# Claude account tokens (claude-acct setup-token)

Each Claude account in `~/.config/claude-acct/accounts` holds one long-lived token (about a year) from `claude setup-token`, and a session on that account gets it as `CLAUDE_CODE_OAUTH_TOKEN`. That token is the only way an account is signed in: there is no /login, and nothing reads `.credentials.json`. The decision is ask czbM4Z (2026-11-17): tokens in rbw, no passwords stored, no browser driven by an agent.

## Set up (once per account, then once a year)

1. `rbw unlock`, and make sure `ANTHROPIC_API_KEY` and `ANTHROPIC_AUTH_TOKEN` are not set in that shell.
2. `claude-acct setup-token` walks every account in the file; `claude-acct setup-token alt` does one. For each it prints the email to sign in as.
3. `claude setup-token` runs on a scratch config dir (no account dir is touched), opens the browser, and prints the token. The script reads it off the screen; if it cannot, it asks you to paste it (hidden).
4. It then runs one `haiku` call on the token (billed to the subscription), probes the usage endpoint with it, and stores it in rbw as `claude-oauth-<account>`: the token is the password, the notes carry `email`, `minted`, `expires` and `usage_endpoint`.
5. An account that already has a token is skipped; `--renew` replaces it. A token that does not answer the verify call is refused and nothing is stored. The tool cannot tell which email the browser was signed in as, so read the email it prints before you approve.

## How a session gets its token

- `claude-acct run` / `cl` / plain `claude` typed in a shell (`--resume` included; `.ai-rc`) / the picker: exports the chosen account's token and unsets any inherited one (a parent session's token belongs to another account).
- `fleet-dispatch start` and `claude-acct move/unpark`: the launch line carries `CLAUDE_CODE_OAUTH_TOKEN="$(claude-acct token <dir>)"`, which the pane's shell runs at launch. The token is never typed into a pane, an argument list or a file. The launch env (`agent-core telemetry`, `LAUNCH_PREFIX`) drops any inherited token first.
- `agentctl-run` (timer runners): `route_account` sets the chosen account's token after the scrub.
- An account with no entry, or a locked rbw on a machine with no pushed copy (one stderr line naming the fix), starts with no token and stops on "Not logged in". rbw stays unlocked for its `lock_timeout` after `rbw unlock` (`rbw config show`), and a reboot locks it at once, so an unattended start needs an unlock since the last boot or a pushed copy. The same lock makes `check tokens` exit 2 with an `unreadable:` line, so the `claude-acct-tokens` watch reads UNKNOWN, and ERROR (a low page) once that outlasts `SENTINEL_UNKNOWN_HOLD`, until someone unlocks it. While rbw stays locked no token expiry is checked, so that low page is the only signal.
- A cloud session (`claude-cloud-run`) gets no token: `claude --cloud` needs a full claude.ai sign-in, which a setup token (inference scope only) does not carry, so cloud runs are outside this scheme.

## Usage reads

`claude-acct status`, `room` and `check usage` read each account's usage with its setup token, never `.credentials.json`. The usage endpoint refuses a setup token (HTTP 403, recorded by `setup-token` in the entry's `usage_endpoint:` note), so `fetch` makes one 1-token Haiku call and reads the plan's windows from its `anthropic-ratelimit-unified-7d-*` and `-5h-*` headers. The call carries Claude Code's system line and user agent; without them the API answers 429 with no headers. Each answer is cached `CLAUDE_ACCT_TTL` seconds (300), so the fleet pays about 12 such calls an hour per account. An account with no token, or a locked rbw with no pushed copy, reads unread. `check usage` is the exception: it skips the cache and reads every account live, so a failing fetch trips the `claude-acct-usage` watch on its next 15-minute run even while an earlier success is cached. An unread account is named in the `status` fleet line ("bnb unread since 08:30, its 27 working sessions not in the burn"), since its sessions are in no burn figure; "since" is the age of its last good cached read.

## Expiry

`token-expiry` is the one reader of expiry: it walks every rbw entry, takes the `expires: YYYY-MM-DD` line of its notes, and prints one line per token that is expired or within 30 days (`TOKEN_WARN_DAYS` in `.local/src/fleet/src/checks/token_expiry.rs`), naming the token, its date and the renew command, then exits 1. It exits 2 (`unreadable:`) when rbw cannot be read, and `expires: never` is skipped. The renew command per entry-name prefix is the data file `.config/token-expiry/renew`.

`claude-acct check tokens` calls the same check in-process and adds the Claude fact it cannot know: every account in the accounts file must hold a token (`no token: claude-oauth-<account>`), since the token is the account's only sign-in. The `claude-acct-tokens` Sentinel watch runs that hourly, so one watch covers every tracked token. Renew a Claude account with `claude-acct setup-token --renew <account>`.

Tracked today: the four Claude setup tokens, the only entries whose rbw notes carry a date. The gh PATs and the Forgejo token carry none and no vendor read gives their date, so they are not covered until an expiry source exists (ar-3936, 2026-11-30). To track another token, put `expires: YYYY-MM-DD` in its notes and add a row to the renew file.

## Other machines

Claude may run on any of the human's machines (the 2026-11-12 "no Claude on any worker machine" ruling was lifted 2026-11-17). A machine with rbw unlocked reads the tokens from rbw. A fleet worker has none (headless, and nobody unlocks it after a reboot), so it reads a 0600 copy in `~/.config/claude-acct/tokens/<account>`, written by `claude-acct token push <host...>` from a machine whose rbw is unlocked. The push sends each token over ssh stdin (for `localhost` or the machine's own name it writes the copy here, with no ssh) and asks the host's own `claude-acct` to read it back, so a host whose dotfiles predate the copy fails by name. Re-run it after `setup-token --renew`. Revoke a leaked copy on claude.ai and renew.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| `setup-token: rbw is locked` | `rbw unlock`, re-run. |
| `ANTHROPIC_API_KEY ... would not bill the subscription` | Unset both variables in that shell and re-run; the verify call must spend the plan. |
| `token not read from the screen; paste it` | The screen capture found no `sk-ant-oat` text. Paste the token claude printed. |
| `the token did not run a call; nothing stored` | The token was cut off or the account has no plan. Re-run, signed in to an account with a plan. |
| `rbw is locked and this machine has no pushed copy, so <acct> starts with no setup token` | The unattended start found rbw locked. `rbw unlock`, or `claude-acct token push <host>` from a machine where it is unlocked; running sessions are not affected. |
| Session still stops with a login error | The account has no entry (`claude-acct check tokens` names it) or the token expired; run `setup-token --renew`. |
| A session you started by hand says `Login reached its time limit` | It started with no token: a shell opened before plain `claude` went through `claude-acct run`, or the binary run by its path. Exit, open a new shell, and run `cl --resume <id>`; no /login is needed while `claude-acct check tokens` is good. |
| A child `claude -p` fails with `this login reached its time limit` or `Run claude auth login` | It was started as the bare binary, and Claude keeps the token out of the shells it opens. Start it with `claude-acct run -p`; no sign-in is needed while `claude-acct check tokens` is good. |
| `claude-oauth-<acct> carries no expires date` or `has an unreadable expiry` | The rbw entry's notes lack a line `expires: YYYY-MM-DD` (or it holds another text). Add it to the notes; a token whose note says `expires: never` or has no note is not tracked, so a token that does expire needs the date. |
| `check tokens` exits 2 (`unreadable:`) | rbw is missing or locked on this machine, usually since a reboot: `rbw unlock`. |
| `token push: <host>: <acct> failed` | ssh to the host failed, or its dotfiles are too old to read the copy: pull them there, re-run. |
| An account reads unread (`fetch failed` in `status`, "usage unreadable" on the Costs tab) | It has no token (`claude-acct check tokens`), or rbw is locked with no pushed copy; `rbw unlock`. If both are fine, the probe call was refused without rate-limit headers: check the probe's model id, harnesses.json `models.claude.haiku` (a file without it reads "names no models.claude.haiku for the probe"). |
