# Ask file schema

The fields of one ask file, `~/.agent/asks/{project}/{id}.md`, as `agent-ask` writes them. The design behind them: `README.md` in this folder.

```
id: 4r8tR1
project: bnb-platform
profile: work
session: <session_id>
agent: kb-coordinator
task: <task-key|ticket>
kind: question            # question | gate | approval
created: 2026-07-24T13:47:04-0700
status: pending           # pending | answered | cancelled (stale in files from before 2026-11-05)
question: which auth provider should ledger use?
options: oauth|magic
option_notes: hosted, SSO later|email links, nothing to run   # optional, aligned with options
context: the login screen is blocked on this                   # optional, the card's why: line
recommend: oauth          # optional, one of options
recommend_why: SSO is on the roadmap and oauth gets it free     # optional, the card's because: line
human_yes: yes            # optional, an approval only the human answers (approvals.md)
answer:                   # filled by `answer`
answered_at:
answered_by:              # human | judge | shepherd | agent | hold (a routed action's sheet row or the board row it waits on closed, `agent-ask released`; on a record written before 2026-11-24, the hold that settled it)
answer_note:              # how it was answered: the session's words, or the row whose close answered it
routed_row:               # set when routed to the human's sheet: the ask id its open row carries (its own, or the one it joined); the row's close answers it
waits_row:                # set at post when one option's note names one open board row: that row's close answers waits_option
waits_option:             # the option the close of waits_row answers
routed_cancelled:         # a routed ask was cancelled: the close of its row answers nothing
judge:                    # the answer judge: human | take-recommend | answer:<text> | error
judge_rule:               # what decided it: the criterion that sent it to the human, else its type
judge_type:               # the kind of question, from the policy's list, on every model verdict
judge_met:                # the criteria that held, space separated
judge_reason:
judge_evidence:           # the quote behind judge_rule; for an answerable verdict, what grounded it
judge_call:               # the call's line in calls.jsonl
judge_level:              # how far a wrong answer reaches: self | repo | fleet
judge_level_evidence:     # the quote behind it, or the floor name the ask carries
judge_level_raised:       # true when judge_level is above what the judge rated
judge_human_only:         # true when external or takes-away is met or reversible is not (a human-stop rule, never a level), else absent
judge_human_only_evidence: # the quote behind it
judge_settled_by:         # ask:<id> when the judge says an older ask asks the same
judge_human_said:         # <n> lines of what the human already said, from the last pass with any (human_fact)
judged_at:
judge_live_retried:       # set by `assume-due` when it re-judged a live wait-0 verdict left pending: its one retry
judge_override:           # on a live answer: kept (the human named the judge's option), the other option named, or none (silence)
judge_override_note:      # that message
judge_override_at:
human_answer:             # the human's latest answer over the judge's or a hold's, empty when they kept it; it outlives the delivery, and `decision --brief` reads it
resume: /bug-bash resume
parked_until:             # set by agent-web's Park button (or `expire`'s idle park): UTC, the ask is off the boards until then
parked_at:
parked_by:                # idle when `expire` parked it (its next idle return cancels it), batch on an ask the retired batch park took; a hand park drops it
about_pr:                 # the one PR the question names: the session on it reads NEEDS until answered
repo:                     # the repo it was posted from, when the question has a `#`
blocker:                  # set by post --blocker: <owner/repo>:<cause>, shared by every session it stops
claude_session:           # one line per waiting session, the asker first (a shared blocker adds the rest)
reopen:                   # one line per session reopen-on-answer restarts
```
