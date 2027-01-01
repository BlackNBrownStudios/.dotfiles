//! The lab nouns' backend leaves: the board and its inbox (notes ptask, board, outbox), the
//! compiled knowledge pages (notes knowledge), work trackers and client updates (ticket,
//! work-update, work-deploy), the home lab's hosts and cluster (home-config's scripts, found
//! through project-map) and the kblab sites (kblab-app, kblab-menu). As in `fleet.rs`, each maps the tool's own word onto the grammar, no word repeats
//! an action row's (the outbox's drop and move are `intake` rows), and each goes when its verb
//! becomes a row or the tool is ported in process.
//!
//! The journal (`notes today`, zettel, meeting) stays out: `notes` is its own product, and only
//! its board, inbox and knowledge-reading verbs are lab operations.

use hub_core::action_table::Confirm;

use crate::tree::{backend as b, Backend, Json, TARGET as T};

/// home-config's host and cluster scripts, by path inside its checkout.
const POWER: &str = "home-config:scripts/hosts/host-power.py";
const DRAIN: &str = "home-config:scripts/hosts/host-drain.py";
const HEADROOM: &str = "home-config:scripts/hosts/host-headroom.py";
const QUALIFY: &str = "home-config:scripts/hosts/host-qualify.py";
const POSTMORTEM: &str = "home-config:scripts/hosts/host-postmortem.py";
const ORPHANS: &str = "home-config:scripts/cluster/audit-orphans.sh";
const PVC_MOVE: &str = "home-config:scripts/cluster/move-local-path-pvc.sh";

#[rustfmt::skip]
pub const LAB: &[Backend] = &[
    // board: a project's sheet through `notes ptask <project> <verb>`, the whole board through
    // `notes board`. `--owner agent` picks the agent lane on any of them.
    b("board", "list", "notes", &["ptask", T, "list"], "<project> [--owner agent] [--version v | --all]", "A project's open rows, one TSV line each.", Json::Gap),
    b("board", "show", "notes", &["board", "--json"], "[--id ID]... [--dropped] [--epics] [--later] [--waiting] [--done-days N]", "Every open row of every project, or the rows --id names, as JSON: the feed the board views read.", Json::Always),
    b("board", "epics", "notes", &["ptask", T, "epics"], "<project>", "A project's open epics, one TSV line each.", Json::Gap),
    b("board", "open", "notes", &["board"], "", "Write the board page from every sheet and print its path.", Json::No),
    b("board", "add", "notes", &["ptask", T, "add"], "<project> [--owner agent] [--to vX.Y.Z] \"<row>\"", "Add a row to a project's open version; a near twin exits 3 and writes nothing.", Json::No),
    b("board", "set", "notes", &["ptask", T, "edit"], "<project> <query...> --text \"<row>\"", "Change an open row's text in place, its dates, sizing and parent kept.", Json::No),
    b("board", "done", "notes", &["ptask", T, "done"], "<project> <query...> (--proof <kind:ref> | --unverified)", "Check off an open row, with evidence.", Json::No),
    b("board", "drop", "notes", &["ptask", T, "drop"], "<project> <query...> (--why <text> | --dup <id>)", "Close an open row undelivered, the reason in its marker.", Json::No),
    b("board", "start", "notes", &["ptask", T, "start"], "<project> <query...>", "Mark an open row in progress.", Json::No),
    b("board", "stop", "notes", &["ptask", T, "unstart"], "<project> <query...>", "Put an in-progress row back to todo.", Json::No),
    b("board", "release", "notes", &["ptask", T, "release"], "<project> <id>", "Move a row out of Waiting onto Tasks once its gates read clear.", Json::No),
    b("board", "move", "notes", &["ptask", T, "move"], "<project> <query...> (--to vX.Y.Z | --project P)", "Aim a row at another release, or move it to another project's sheet.", Json::No),
    b("board", "owner", "notes", &["ptask", T, "owner"], "<project> <id> <human|agent>", "Set who does an open row.", Json::No),
    b("board", "reopen", "notes", &["ptask", T, "reopen"], "<project> <id>", "Undo a false close: the row back to todo.", Json::No),
    // inbox: a project's `## Inbox`, and the outbox the sweep routes to each one.
    b("inbox", "list", "notes", &["ptask", T, "inbox"], "<project> [--json]", "The lines waiting in a project's Inbox, oldest first.", Json::Pass),
    b("inbox", "add", "notes", &["outbox", "add"], "\"<line>\"", "Drop a line in the outbox; the inbox sweep routes it to its project's Inbox.", Json::No),
    b("inbox", "outbox", "notes", &["outbox", "list"], "[--json]", "The outbox lines waiting for the sweep, oldest first.", Json::Pass),
    b("inbox", "file", "notes", &["ptask", T, "file"], "<project> <query...> (--as \"<row>\"... | --dup <id>)", "File an Inbox line onto the board as typed rows, or into the row it repeats.", Json::No),
    b("inbox", "split", "notes", &["ptask", T, "split"], "<project> [<id> --as \"<row>\"...]", "Turn each list in the Inbox into one line per ask, or split an open row.", Json::No),
    b("inbox", "tags", "notes", &["outbox", "tags"], "[--json]", "The intake tags a line may carry and what each does.", Json::Pass),
    // knowledge: the compiled pages under ~/.notes/knowledge, read only (`notes knowledge apply` is
    // their one writer).
    b("knowledge", "list", "notes", &["knowledge", "list"], "[domain] [--json]", "The knowledge domains with their page counts, or one domain's pages with sizes and summaries.", Json::Pass),
    b("knowledge", "search", "notes", &["knowledge", "search"], "<words...> [-n N] [--json]", "The compiled knowledge pages that answer the words, best first.", Json::Pass),
    b("knowledge", "show", "notes", &["knowledge", "show"], "<page> [--section <heading>] [--match <words>] [--json]", "A knowledge page, or the headings of one over 16 KB; --section and --match print a part.", Json::Pass),
    // work: the repo's own tracker through ticket, a client EOD or weekly through work-update,
    // and a work machine's links through work-deploy.
    b("work", "tracker", "ticket", &["system"], "", "Which tracker this repo files to (project-map trackers).", Json::Gap),
    b("work", "epic", "ticket", &["resolve-epic"], "<shorthand>", "The tracker's id for an epic shorthand.", Json::Gap),
    b("work", "add", "ticket", &["create"], "<epic> <title> [--labels=a,b]", "File a ticket under an epic; prints its PR-body line.", Json::No),
    b("work", "start", "ticket", &["claim"], "<id>", "Claim a ticket: assign it and mark it in progress.", Json::No),
    b("work", "done", "ticket", &["done"], "<id> [--evidence <sha>] [--ref <r>] [--repo <dir>]", "Close a ticket with its evidence.", Json::No),
    b("work", "line", "ticket", &["pr-line"], "<id>", "The PR-body line that links a PR to a ticket.", Json::Gap),
    b("work", "facts", "work-update", &["facts"], "<job> eod|weekly [--date D]", "What a client EOD or weekly is written from: PRs, items with minutes, notes.", Json::Gap),
    b("work", "config", "work-update", &["config"], "<job>", "A job's merged config.", Json::Always),
    b("work", "save", "work-update", &["save"], "<job> eod|weekly [--date D] <file|->", "Lint a draft on the job's channel and save it; never sends.", Json::No),
    b("work", "kept", "work-update", &["kept"], "<job> eod|weekly [--date D] <file|->", "Save the text that was sent and record how much of the draft changed.", Json::No),
    b("work", "report", "work-update", &["report"], "[--since 30d]", "Per job: drafts, kept, median edit size.", Json::Gap),
    b("work", "deploy", "work-deploy", &[], "[--apply] [--quiet]", "A work machine's links from its manifest; without --apply, what would change.", Json::No),
    // ops: home-config's host and cluster scripts, run from its checkout on this machine.
    // Powering or draining a host asks twice (the plan's default for the human's decision).
    b("ops", "power", POWER, &[], "<host> off|reboot --why <text> [--for 3h] [--control-plane]", "Power a host off or reboot it as planned work: mark it, drain it, then act.", Json::No).asks(Confirm::Twice),
    b("ops", "drain", DRAIN, &[], "<node> --for <3h> --reason <text>", "Drain a node for planned work and mark its downtime planned.", Json::No).asks(Confirm::Twice),
    b("ops", "headroom", HEADROOM, &[], "<host> | --all", "What a host can still take, from 7 days of its own metrics.", Json::Gap),
    b("ops", "qualify", QUALIFY, &[], "<host> [--no-burn-in] [--burn-in 10m]", "Qualify a host for a tier and write its record.", Json::No),
    b("ops", "postmortem", POSTMORTEM, &[], "<host> <time|now> [--before 60m] [--after 15m]", "What happened to a host around a time: metrics, kernel faults, its last words.", Json::Gap),
    b("ops", "orphans", ORPHANS, &[], "[--context=home-k3s]", "The Flux orphan check; exit 1 when it finds any.", Json::Gap),
    b("ops", "pvc-move", PVC_MOVE, &[], "<namespace> <pvc> <deployment|-> <target-node>", "Move a Deployment's local-path PVC to another node, keeping its data (suspend Flux first).", Json::No).asks(Confirm::Once),
    // site: the kblab sites in the Hyprland panel.
    b("site", "list", "kblab-app", &["sections"], "", "The panel's sections, one name and URL each.", Json::Gap),
    b("site", "open", "kblab-app", &["section"], "<section>", "Open a section in the panel, or focus its window.", Json::No),
    b("site", "url", "kblab-app", &["open"], "<url>", "Open any URL's window in the panel, or focus it.", Json::No),
    b("site", "pick", "kblab-menu", &[], "", "Fuzzy-pick any home-lab site and open it in the panel.", Json::No),
    b("site", "home", "kblab-app", &["home"], "", "Open the front door.", Json::No),
    b("site", "toggle", "kblab-app", &["toggle"], "", "Show or hide the panel.", Json::No),
    b("site", "view", "kblab-app", &["view"], "side|wide|full|cycle", "Set the panel's geometry.", Json::No),
];
