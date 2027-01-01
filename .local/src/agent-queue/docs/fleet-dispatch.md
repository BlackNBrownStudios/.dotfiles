# Starting validate items

A validate item records the PR it reviews in `review_pr:`. Before starting a queued validate item, dispatch reads that PR from its forge. A merged review PR closes the item with `status: cancelled` and `cancel_as: moot`, with no session or headless landing started. The author item stays as it was. An open, closed-unmerged, unreadable or absent review PR does not prove the review moot.

| Symptom | Check and resolution |
|---|---|
| A queued validate item refers to a PR already merged | `kblab item show <slug> --json` names `review_pr:`. Dispatch checks that PR before launching; a confirmed merge cancels the review as moot. |

