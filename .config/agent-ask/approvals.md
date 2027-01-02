# Who answers an approval

An `approval` with a `--recommend` is judged like a question. The judge answers it with that recommendation or leaves it to the human; when its own pick differs, the ask stays with the human under rule `gate`.

These approvals are the human's own whatever the judge thinks (`human_approval` in fleet's `ask/judge.rs`). The judge scores their level only, and they read `judge: human`, rule `gate`:

- One posted with `--human-yes`: what reads the answer acts only on the human's own, such as a PR merge, a parked item or a decision sheet. Without the flag a judge's yes there would leave the work asking again on every pass.
- One whose context names a `capability: <key>`: the act is theirs alone. Every approval a session files names one (README, "Ask or act").
- An audit of the judge (`--audit-of`).
- One with no recommendation.

An approval the judge left to the human stays theirs: a later pass, `sweep --all` included, keeps that verdict, so an ask filed before `--human-yes` existed is never answered by it.

An ask that names the judge's own authority is the human's too, by the human floor (README, "The answer judge").

Why: the human takes the recommendation on about 90% of asks, and said to go by it (2027-01-02, "go off your recs").
