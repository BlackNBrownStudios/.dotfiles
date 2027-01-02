//! agent-queue's store core: the lock and its miss report, finding an item, its state, moving it, and
//! the native add verb (add), which runs an add's steps in order.
//! Every verb runs in process (front); the bash tools that read the queue reach it through `agent-queue store <op>` (cli). The queue order (rank, row priorities, aging, the class mix) is item-list --order (order). Beside
//! it, the pure decisions the gates and intake make: an ask's state (asks), what it asks of the ask tool (asktool), the hold tags and their
//! board gates (tags, glob), whether a queued item may start (hold), who may add (admission) and the rest of intake admission (admit, its ops admitops), and who already holds a piece of work (owners), with the checks an add makes of it (addcheck, its ops addops) and the steps of an add that need no other program (additem: guards, cwd project, priority, the item write; its ops addops) and the resolve and admit steps of an add (addsteps: the project, credit, weight and slug, and its gates), and the story row an add files or links (story, storyfile, storyprio, its ops storyops), with the rows an item takes, its board row's run or start mark, a row's shape signature and slugify (takes), and backfill-briefs, which gives a row its item's brief and a row-less item its row (brief, its verb briefops). A plan's Phases checklist as add --plan reads it, and add --plan itself, which queues each phase as an add of its own (planadd): its wait markers, row ids and groups (plan), with the refusal of an (after ...) that names a PR, a row or a phase in a form it cannot read (planafter), the needs and start tags of a phase line carried onto its item or refused (plantags), the plan file's own lines it reads and writes, its epic, rows:, phase titles and taken rows (crate::plans, its ops planfile), the plan lines that follow a board row a merge renumbered (planfollow), an open row briefed again when its plan line was edited (planrefresh), an item's phases: and after: kept to the plan lines that carry its row's id (phaseresolve), and the un-start of a board row a close refused for its open children (rowparent). The pure parts of the set verbs (a field's check, the order place writes, who an attribution credits, the items a return takes along) are store ops (setops), the set verbs comment, bump, attribute, credit-of and grant-names run native (setverbs), and so do set and link (setlink), and so do place, edit and rehome (rowverbs), with the board-row writes that follow an item off a row (setrows: unstart_row, unstart_takes, repoint_row, clear_shaping_row; and their ops). The gate verb and the writers that put a hold on a row or an item (board, gate, writers) are store ops (gateops) the front calls with the hold world, and so are release-waiting, which moves a Waiting row whose gates all cleared onto its sheet's Tasks, and held-tasks, which fails on a Tasks row an after, at or ask gate still holds (waiting). The read verbs that run native, mine, ask-holds and lock-miss, are reads (reads), and so is human-work (humanwork), whose matchers for a cancel (the cancel word, a cancel answer, an ask that names a slug or offers a cancel) are shared with the cancel guard (cancel). drop (plain or with evidence) and drop-evidence run native, with the drop guard, a cancel's close and the dead cause of an item (cancelverbs); restore puts a dropped item back in the queue (restore). return and reclose run native (returnverbs), with a return's chain close and its rows back (returnchain), and so does settle-after, which settles the queued items after a failed close or a dead ask hold (settleafter). An item file read as the JSON object every reader of the queue takes, and a listing read as one array, is the items engine (items), and the read verbs run native over it: `list`, `next` and `show` (lists), `stats` (stats), and `mix`, `admission`, `overlaps` and `owner-check` (tallies). The landing verdict a close stamps on a done item (`outcome:`), and backfill-outcome, which stamps the done items that lack it, is outcome. The fix tries a board row has left are rowtries. What the queue asks dispatch to do now, a start or a pull, is an event file dispatch takes (events). The checks a close ok passes and what a close writes past its status (a cancel's record, a failed close's reason, a close ok's kind and why) are close; the red item's watch and cause checks before a close ok are redclose, and the board rows a close ok closes (its own row, a finished plan's rows:) are closerows. reopen and start run native (reopen), with unland_pr and the returned readers. When an open item should land, the `lands` field `list --json` gives it, is landing, its method and the nightly score fleet-bench writes.
//! The factory definition a start stamps on an item as `factory:` is factorystamp. Where each filed task is and what is wrong with how it was filed is whereis. The human's urgent requests, a plan chain as one row, are requests. The account and model an own claim stamps on an item are ownstamps. The handoff notes a handoff leaves behind age out of the handoffs store each night (handoffprune).

pub mod add;
pub mod addcheck;
pub mod additem;
pub mod addops;
pub mod addrun;
pub mod addsteps;
pub mod admission;
pub mod admit;
pub mod admitops;
pub mod asks;
pub mod asktool;
pub mod backs;
pub mod board;
pub mod brief;
pub mod briefops;
pub mod built;
pub mod calls;
pub mod cancel;
pub mod cancelverbs;
pub mod cistate;
pub mod cli;
pub mod close;
pub mod closerows;
pub mod codexstop;
pub mod epicplans;
pub mod events;
pub mod factorystamp;
pub mod firstedit;
#[cfg(test)]
pub(crate) mod fixture;
pub mod front;
pub mod gate;
pub mod gateops;
pub mod gatetag;
pub mod glob;
pub mod glue;
pub mod handoffprune;
pub mod handplan;
pub mod handverbs;
pub mod heldrows;
pub mod hold;
#[cfg(test)]
mod hold_desk_tests;
#[cfg(test)]
mod hold_tests;
pub mod hub;
pub mod humanwork;
pub mod itemevent;
pub mod items;
pub mod landing;
pub mod lists;
pub mod lock;
pub mod miss;
pub mod moveverbs;
mod openpr;
pub mod order;
pub mod outcome;
pub mod owners;
pub mod ownstamps;
pub mod phaseresolve;
pub mod plan;
pub mod planadd;
mod planafter;
pub mod planapproved;
mod plandrop;
pub mod planepic;
pub mod planepicanswer;
pub mod planfile;
pub(crate) mod planfollow;
pub(crate) mod planheld;
pub mod planhold;
pub mod planlinkops;
mod planrefresh;
pub mod planrun;
pub mod planscan;
pub mod planseq;
mod plansplit;
pub mod planstamp;
pub mod planstandard;
mod plantags;
pub mod plantakes;
pub mod plantick;
pub mod reads;
pub mod redclose;
pub mod reopen;
pub mod requests;
pub mod restore;
pub mod returnchain;
pub mod returned;
pub mod returnverbs;
pub mod rowbrief;
pub mod rowparent;
pub mod rowtries;
pub mod rowverbs;
pub mod setlink;
pub mod setmarks;
pub mod setops;
pub mod setrows;
pub mod settleafter;
pub mod setverbs;
pub mod stats;
pub mod store;
pub mod story;
pub mod storyfile;
pub mod storyops;
pub mod storyprio;
#[cfg(test)]
mod storytest;

/// agent-queue, for a tool of this crate to call in its own process.
pub const TOOL: crate::kept::Tool = crate::kept::Tool::new("agent-queue", front::main);
pub mod tags;
pub mod tagverb;
pub mod takes;
pub mod tallies;
pub mod waiting;
pub(crate) mod waitpath;
pub(crate) mod whereis;
pub mod writers;
