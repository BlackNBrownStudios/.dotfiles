---
name: blind-review
description: >-
  Independent second plan from a fresh agent that never sees plan X: frozen repo snapshot, banned paths, leak audit, side by side for the human. Use for "independent review", "fresh eyes", "blind plan", "compare to plan X". Own-code research: deep-research-code.
metadata:
  category: research
  tags: [research, review, planning, subagent]
  system: [any]
  reviewed: "2026-11-11"
---

# blind-review

Get a second answer to a question that already has one (plan X) from an agent that has never seen X, then lay the two side by side for the human to pick. The value is the lack of anchoring: an agent that reads X first, or is briefed by someone who did, returns X with edits. So the blind agent gets only the original ask, a copy of the repo from before X existed, and read-only data, and its transcript is checked afterwards to prove it stayed blind.

## Scope and triggers

- "Do your own independent research and compare it to plan X", "fresh eyes on this", "a blind plan", "a second opinion that has not seen the plan".
- Before committing to a costly or hard-to-reverse plan, when one alternative from a clean context is cheap insurance.

Not for investigating with everything in view: `deep-research-code`. Not for reviewing a diff for defects: `code-review`.

## Steps

Every command below is `agent-core blind <verb>` (`.local/src/fleet/src/core_cli/blind.rs`).

1. **Freeze.** Pick the commit before X landed (`git log` it yourself, here, not in the brief), or HEAD when X is unlanded. `agent-core blind snapshot <repo> <sha>` prints the path of a history-free copy under `~/.cache/blind-review/$CLAUDE_CODE_SESSION_ID/`. It is `git archive`, so submodules are absent, LFS files are pointers and `export-ignore` paths are dropped; name what is missing in the brief. <!-- skill-drift: ignore (the session directory is made on use) -->
2. **Brief.** Fill `assets/brief.md` with the original ask in the human's words, the snapshot path, the read-only data sources and the live checkout path to forbid. Leave out X, its owner's reasoning and your own view. If you have already read X, write the ask from the human's message, not from memory of X.
3. **Check what the agent inherits.** A subagent starts in your working directory, so it may load the live repo's CLAUDE.md, its auto-memory `MEMORY.md` and the recent commit subjects, and the audit cannot see any of that. Grep those for X's name, slug or PR number first. If one names X, run the blind agent from a session whose working directory is not that repo.
4. **Run.** One fresh Agent (`general-purpose` or `claude`; never `fork`, which inherits your context). Note the agent ID it returns.
5. **Audit.** `agent-core blind audit <agent-id> <live checkout path>` exits 1 and prints the matched span of each call when the agent read a plan, `~/.agent`, `~/.notes`, the live checkout or git history. A leak voids the run: fix the brief and run it again. Read the span before voiding: a live path that is only data and never opened (say, code rewriting `rules.jsonl` source paths onto the snapshot) is not a read; a span that opens, lists, reads or cds into it is a leak. Exit 2 means the transcript could not be checked, which is not a pass.
6. **Verify.** Re-check the blind answer's numbers and load-bearing claims against the live system before anyone acts on them. An independent answer is not a correct one.
7. **Compare.** One table, X beside blind: approach, cost, risks, what each missed. Add your recommendation and leave the pick to the human. When X belongs to a live session, send the differences the human keeps to that session as amendments (fleet-comms, "Reviewing a peer's plan"), citing the live repo rather than the snapshot, and before step 8 deletes it.
8. **Clean.** `agent-core blind clean` deletes this session's snapshots.

## Do NOT

- Hand the blind answer to X's owner, or file it on an agent-ask the judge auto-answers, before the human picks. Why: the owner or the judge adopts it before anyone has judged whether it is any good.
- Change X because of the blind answer before the human has chosen.
- Use a git worktree as the snapshot. Why: it carries the history and the commits that made X.
