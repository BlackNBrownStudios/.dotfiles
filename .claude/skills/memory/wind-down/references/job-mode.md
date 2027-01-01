# wind-down: job mode (a work machine)

A work machine (`~/.config/dotfiles/machine.env` sets `DOTFILES_ROLE=work`) carries no agent fleet and no `~/.agent` store: the session's record goes to the job's notes, in the profile `notes` resolves from the host (`.config/notes/config.toml` `hostname_map`). The steps of `../SKILL.md` not named here run unchanged, except the teardown: the work settings (`.claude/settings.json`) carry no Stop hook, so nothing fires `wind-down arm` and the window stays open.

- **Step 0.** "The human asked" closes at once, as there; skip the `fleet-sessions label` call. In `auto`, the three checks are: every phase in the plan file is ticked and each PR it names reads MERGED (`gh pr view <N> --json state`), with the tree clean; the last message to the human asked them nothing; and they did not tell you to keep the window open. Any one failing: say which in one line and stop without arming.
- **Step 1.** The note keeps its shape (Done, Doing, Next, Needs you, Verification, Files touched) and goes to the job's inbox as a report, not to `~/.agent/sessions`:
  ```bash
  notes report add --title "<project>: <what the session did>" --summary "<1-5 lines>" --body <draft> [--needs-you]
  ```
  It prints the path, under `<profile root>/inbox/<date>/`. Pass `--needs-you` when the Needs you section is not "Nothing." Skip `comms-lint`.
- **Step 1b.** Skip: a job has no lab bus.
- **Step 1c.** A follow-up goes on the job's sheet for the repo's project (`notes projects`): `notes ptask <project> --agent add "<type(area): next action> #low"`, or `kblab board add <project> "<action>"` when only the human can do it. `inboxed` with exit 4 means it was sent. No project for the repo: leave it in the report's Next.
