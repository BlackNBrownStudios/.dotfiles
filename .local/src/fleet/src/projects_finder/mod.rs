//! projects-finder: Prefix+p, every profile's projects in one short list, main ones first, each with
//! its stage and open count; the selected project's card and open rows show on the right (the hub
//! Projects tab's own text, `hub --once`, so the popup and the hub cannot disagree). Every write is
//! a `notes` CLI call, so the CLI stays the only writer of a sheet or an index.

use crate::panel::{self, shell_word};
use std::process::{Command, Stdio};

/// The layout file's name, the one projects.sh kept, so a saved layout carries over.
const PANEL: &str = "projects";
const USAGE: &str = "\
projects-finder - Prefix+p, the projects finder. Every profile's projects in one short list,
main ones first, each with its stage and open count; the selected project's card and open
rows show on the right. Enter opens the project's sheet in the hub notes editor and puts the
hub's Projects tab on that project without going there; b goes to that tab instead.
a, g and c reach the repo the project lives in (project-map.json): its agents in the agent
panel, its session, or a new Claude in a fresh worktree of it.

Usage: projects-finder [verb]

Verbs:
  (no verb)              open the switcher
  --list [--drafts]      the project rows, TSV `profile name sheet label counts`. Sorted prod,
                         beta, alpha, unstaged, then by open count. Drafts only with --drafts.
  --preview <prof> <name>  the project's card over its open rows (`hub --once`)
  --open <prof> <name> <sheet>  the sheet in the hub notes editor, the hub Projects tab
                         set to the project behind it
  --board <prof> <name>  show the hub Projects tab on one project and go to its window
  --repo <name>          the checkout the project lives in, or exit 1 for a notes-only one
  --key <view> <key>     the fzf action a key runs in a view (list)
  --help, -h             this text

Keys: 1-9 / Enter / o  the sheet   j k  move   /  search (Esc: leave the box, clear, quit)
  b  hub Projects tab   n  new project   d  show/hide drafts   a  its agents (agent panel)
  g  its repo's session   c  new Claude in a fresh worktree   s  set stage   x  archive
  ctrl-/  preview below, hidden, back   q / Esc  quit
";
const HEADER: &str = "1-9/o sheet  b board  a agents  g repo\nc claude  n new  s stage  x archive  d drafts\n/ search  ctrl-/ layout  q quit  !N urgent";
const KEYS: [&str; 23] = [
    "j", "k", "/", "1", "2", "3", "4", "5", "6", "7", "8", "9", "o", "b", "a", "g", "c", "q", "n",
    "s", "x", "d", "esc",
];

pub fn cli(args: &[String]) -> i32 {
    panel::ensure_local_bin();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let get = |i: usize| a.get(i).copied().unwrap_or("");
    let need = |i: usize, what: &str| -> Result<&str, i32> {
        a.get(i)
            .copied()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| panel::fail("projects-finder", &format!("{}: {what} missing", get(0))))
    };
    let r = (|| -> Result<i32, i32> {
        Ok(match get(0) {
            "" => pick(),
            "--list" => {
                fleet_base::out(&list(get(1) == "--drafts"));
                0
            }
            "--preview" => preview(need(1, "profile")?, need(2, "name")?),
            "--open" => open(need(1, "profile")?, need(2, "name")?, get(3)),
            "--board" => board(need(1, "profile")?, need(2, "name")?),
            "--repo" => match repo(need(1, "name")?) {
                Some(d) => {
                    println!("{d}");
                    0
                }
                None => 1,
            },
            "--key" => {
                // set-by: fzf, for each bound command (FZF_INPUT_STATE, FZF_PROMPT, FZF_QUERY)
                let typing = fleet_base::var("FZF_INPUT_STATE") == "enabled";
                let drafts = fleet_base::var("FZF_PROMPT").starts_with("all");
                let query = !fleet_base::var("FZF_QUERY").is_empty();
                let (v, k) = (need(1, "view")?, need(2, "key")?);
                println!("{}", key(v, k, typing, query, drafts, &panel::me(PANEL)));
                0
            }
            "--layout" => {
                println!("{}", panel::layout_next(PANEL));
                0
            }
            "--new" => new(),
            "--stage" => stage(need(1, "profile")?, need(2, "name")?),
            "--archive" => archive(need(1, "profile")?, need(2, "name")?),
            "-h" | "--help" => {
                fleet_base::out(USAGE);
                0
            }
            v => panel::fail(
                "projects-finder",
                &format!("unknown verb: {v} (try --help)"),
            ),
        })
    })();
    r.unwrap_or_else(|rc| rc)
}

/// The first of `cmds` not on PATH, said.
fn need_all(cmds: &[&str]) -> Result<(), i32> {
    match cmds.iter().find(|c| fleet_base::which(c).is_none()) {
        Some(c) => Err(panel::fail(
            "projects-finder",
            &format!("{c} is not on PATH"),
        )),
        None => Ok(()),
    }
}

/// The ladder, least to most real: notes-cli's one definition.
fn stages() -> String {
    let mut cmd = Command::new("notes");
    cmd.args(["projects", "--stages"]).stderr(Stdio::null());
    fleet_base::code_and_out(&mut cmd).1.trim().to_string()
}

fn stdout_or_empty(args: &[&str]) -> String {
    let mut cmd = Command::new(args[0]);
    cmd.args(&args[1..]);
    fleet_base::code_and_out(&mut cmd).1
}

fn list(drafts: bool) -> String {
    let stats = stdout_or_empty(&["notes", "projects", "--stats"]);
    rows(&stats, &stages(), drafts, &panel::palette())
}

/// The rows from `notes projects --stats`: most real stage first, then no stage, then draft; ties
/// by open count, most first. A row is the summary (number, name, stage, open, urgent); the rest is
/// the preview's, so the widest row fits the side layout's list.
fn rows(stats: &str, ladder: &str, drafts: bool, p: &panel::Palette) -> String {
    let rows = sorted(stats, ladder, drafts);
    let w = rows
        .iter()
        .map(|r| fleet_base::field(r, 1).chars().count())
        .max()
        .unwrap_or(0);
    let (head, acc) = if p.off.is_empty() {
        ("", "")
    } else {
        ("\x1b[1;37m", "\x1b[1;34m")
    };
    let mut out = String::new();
    for (i, r) in rows.iter().enumerate() {
        let n = if i < 9 {
            (i + 1).to_string()
        } else {
            " ".into()
        };
        let mut c = if count(fleet_base::field(r, 4)) > 0 {
            format!("{} open", count(fleet_base::field(r, 4)))
        } else {
            format!("{}clear{}", p.dim, p.off)
        };
        if count(fleet_base::field(r, 5)) > 0 {
            c += &format!("  {}!{}{}", p.err, count(fleet_base::field(r, 5)), p.off);
        }
        let col = if fleet_base::field(r, 2) == "draft" {
            p.dim
        } else {
            head
        };
        out += &format!(
            "{}\t{}\t{}\t{n} {col}{:<w$}{}\t {acc}{:<5}{}  {c}\n",
            fleet_base::field(r, 0),
            fleet_base::field(r, 1),
            fleet_base::field(r, 10),
            fleet_base::field(r, 1),
            p.off,
            fleet_base::field(r, 2),
            p.off
        );
    }
    out
}

/// A count field: what does not parse is 0.
fn count(s: &str) -> i64 {
    s.trim().parse::<i64>().unwrap_or(0)
}

/// The stats rows, drafts dropped unless asked, in the panel's order.
fn sorted<'a>(stats: &'a str, ladder: &str, drafts: bool) -> Vec<&'a str> {
    let l: Vec<&str> = ladder.split_whitespace().collect();
    let n = l.len();
    let rank = |s: &str| match l.iter().position(|x| *x == s) {
        _ if s == "draft" => n,
        Some(i) => n - 1 - i,
        None => n.saturating_sub(1),
    };
    let mut rows: Vec<&str> = stats
        .lines()
        .filter(|r| !r.is_empty() && (drafts || fleet_base::field(r, 2) != "draft"))
        .collect();
    rows.sort_by(|a, b| {
        (
            rank(fleet_base::field(a, 2)),
            -count(fleet_base::field(a, 4)),
            *a,
        )
            .cmp(&(
                rank(fleet_base::field(b, 2)),
                -count(fleet_base::field(b, 4)),
                *b,
            ))
    });
    rows
}

/// The hub Projects tab's text for one project, at the preview's width; without hub it says so.
fn preview(profile: &str, name: &str) -> i32 {
    if fleet_base::which("hub").is_none() {
        let p = panel::palette();
        println!("{}  hub not on PATH: no card to show{}", p.dim, p.off);
        return 0;
    }
    let cols = fleet_base::env_set("FZF_PREVIEW_COLUMNS").unwrap_or_else(|| "80".into());
    let mut cmd = Command::new("hub");
    cmd.env("COLUMNS", cols)
        .args(["--once", "--tab", &format!("projects {profile}/{name}")]);
    fleet_base::status(&mut cmd).map_or(1, fleet_base::rc_of)
}

/// The fzf action for `k` in `view`, for a `transform:` bind. While the input shows a printable
/// key types itself; otherwise it is a hotkey. The placeholders stay for fzf to fill and quote.
fn key(view: &str, k: &str, typing: bool, query: bool, drafts: bool, q: &str) -> String {
    let relist = format!(
        "reload({q} --list{})",
        if drafts { " --drafts" } else { "" }
    );
    // Esc steps out one layer at a time: the search box (keeping its results, so a hotkey acts on
    // the row searched for), then the filter, then the view. See binds for the split.
    match (k, typing) {
        ("esc", true) | ("esc-after", true) => return "hide-input".into(),
        ("esc", false) if query => return "show-input".into(),
        ("esc", false) => return "abort".into(),
        ("esc-after", false) => return "ignore".into(),
        ("enter", _) => return "print(enter)+accept".into(),
        (_, true) => return format!("put({k})"),
        _ => {}
    }
    match (view, k) {
        (_, "j") => "down".into(),
        (_, "k") => "up".into(),
        (_, "/") => "show-input".into(),
        ("list", d) if d.len() == 1 && ('1'..='9').contains(&d.chars().next().unwrap_or('0')) => {
            format!("pos({d})+print(enter)+accept")
        }
        ("list", "o") => "print(enter)+accept".into(),
        ("list", "b") => "print(board)+accept".into(),
        ("list", "a") => "print(agents)+accept".into(),
        ("list", "g") => "print(repo)+accept".into(),
        ("list", "c") => "print(claude)+accept".into(),
        ("list", "q") => "abort".into(),
        ("list", "n") => format!("execute({q} --new)+{relist}"),
        ("list", "s") => format!("execute({q} --stage {{1}} {{2}})+{relist}"),
        ("list", "x") => format!("execute({q} --archive {{1}} {{2}})+{relist}"),
        ("list", "d") if drafts => format!("change-prompt(projects> )+reload({q} --list)"),
        ("list", "d") => format!("change-prompt(all projects> )+reload({q} --list --drafts)"),
        _ => "ignore".into(),
    }
}

/// The --bind arguments routing each key through `key`. Esc is a chain, not one transform: fzf
/// 0.74 ignores a query edit while the input is hidden and applies a transform's answer as one
/// batch, so the transform shows the input when there is a filter, the bare clear-query runs,
/// and esc-after hides it again.
fn binds(view: &str) -> Vec<String> {
    let q = panel::me(PANEL);
    KEYS.iter()
        .chain(["enter"].iter())
        .map(|k| match *k {
            "esc" => format!(
                "--bind=esc:transform({q} --key {view} esc)+clear-query+transform({q} --key {view} esc-after)"
            ),
            k => format!("--bind={k}:transform:{q} --key {view} {}", shell_word(k)),
        })
        .collect()
}

/// Run a `notes` write; on failure show why and wait, so it is read before the list redraws.
fn write(args: &[&str]) -> i32 {
    let mut cmd = Command::new(args[0]);
    cmd.args(&args[1..]).stdin(Stdio::null());
    match fleet_base::output(&mut cmd) {
        Ok(o) if o.status.success() => 0,
        o => {
            let why = o.map_or_else(
                |e| e.to_string(),
                |o| String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned(),
            );
            println!("{}\n{}", args.join(" "), why.trim_end());
            press_key("press a key ");
            1
        }
    }
}

/// One key from the terminal, unechoed, as `read -rsn1 -p` took it.
fn press_key(prompt: &str) {
    eprint!("{prompt}");
    let stty = |a: &[&str]| fleet_base::status(Command::new("stty").args(a).stderr(Stdio::null()));
    let _ = stty(&["-icanon", "-echo", "min", "1"]);
    let _ = std::io::Read::read(&mut std::io::stdin(), &mut [0u8; 1]);
    let _ = stty(&["icanon", "echo"]);
}

/// A line from the terminal after `prompt`, trimmed.
fn ask(prompt: &str) -> String {
    eprint!("{prompt}");
    let mut a = String::new();
    let _ = std::io::stdin().read_line(&mut a);
    a.trim().to_string()
}

/// The one of `choices` picked in fzf, None on abort.
fn choose(prompt: &str, choices: &str) -> Option<String> {
    let mut cmd = Command::new("fzf");
    cmd.args(&panel::FZF_BASE[..4])
        .args(["--no-sort", &format!("--prompt={prompt}")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let mut child = fleet_base::spawn(&mut cmd).ok()?;
    if let Some(mut w) = child.stdin.take() {
        let list: Vec<&str> = choices.split_whitespace().collect();
        let _ = std::io::Write::write_all(&mut w, format!("{}\n", list.join("\n")).as_bytes());
    }
    let o = child.wait_with_output().ok()?;
    let pick = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !pick.is_empty()).then_some(pick)
}

fn new() -> i32 {
    let Some(profile) = choose(
        "new project in > ",
        &stdout_or_empty(&["notes", "config", "--profiles"]),
    ) else {
        return 0;
    };
    let name = ask(&format!("{profile} project name: "));
    if name.is_empty() {
        return 0;
    }
    write(&["notes", "--profile", &profile, "projects", "--new", &name])
}

fn stage(profile: &str, name: &str) -> i32 {
    match choose(&format!("{name} stage > "), &stages()) {
        Some(s) => write(&[
            "notes",
            "--profile",
            profile,
            "projects",
            "--stage",
            name,
            "--set",
            &s,
        ]),
        None => 0,
    }
}

fn archive(profile: &str, name: &str) -> i32 {
    if !fleet_base::tty::yes(&format!("archive {profile}/{name}?")) {
        return 0;
    }
    write(&["notes", "--profile", profile, "projects", "--archive", name])
}

fn run(args: &[&str]) -> i32 {
    fleet_base::status(Command::new(args[0]).args(&args[1..])).map_or(1, fleet_base::rc_of)
}

/// The hub's Projects tab on the project's rows: `hub tab` reaches a running hub over its socket,
/// else the next hub to start takes the request.
fn board(profile: &str, name: &str) -> i32 {
    if let Err(rc) = need_all(&["hub", "tmx"]) {
        return rc;
    }
    match run(&["hub", "tab", "projects", &format!("{profile}/{name}")]) {
        0 => run(&["tmx", "goto", "hub", "hub:board"]),
        rc => rc,
    }
}

/// Enter: the sheet in the hub notes editor and the Projects tab set to the same project; the tab
/// request never blocks the sheet. A project with no sheet file goes to its board instead.
fn open(profile: &str, name: &str, sheet: &str) -> i32 {
    if sheet.is_empty() || !std::path::Path::new(sheet).is_file() {
        return board(profile, name);
    }
    if let Err(rc) = need_all(&["hub", "tmx"]) {
        return rc;
    }
    run(&["hub", "tab", "projects", &format!("{profile}/{name}")]);
    run(&["tmx", "open", "hub", sheet, "1"])
}

/// The checkout a project lives in (trackers.<p>.repo, then its paths), when it is a directory.
fn repo(name: &str) -> Option<String> {
    let reg = crate::registry()?;
    let dir = reg.repo_path(name)?;
    std::path::Path::new(dir).is_dir().then(|| dir.to_string())
}

/// What a, g and c do once a project is picked. A notes-only project says so and goes back to the
/// list, so the press is never lost.
fn to_repo(act: &str, name: &str) -> i32 {
    let Some(dir) = repo(name) else {
        let p = panel::palette();
        println!(
            "{}  {name} has no repo in project-map.json (trackers.{name}.repo or paths){}",
            p.dim, p.off
        );
        press_key("  press a key ");
        return pick();
    };
    match act {
        // The panel searches this directory's basename, leading dot stripped (agent-panel search.rs).
        "agents" => {
            let base = dir.rsplit('/').next().unwrap_or(&dir);
            need_all(&["agent-panel"]).map_or_else(
                |rc| rc,
                |()| {
                    run(&[
                        "agent-panel",
                        "--query",
                        &format!("'{}", base.trim_start_matches('.')),
                    ])
                },
            )
        }
        "repo" => run(&["tmx", "sessionize", &dir]),
        _ => need_all(&["wt"]).map_or_else(
            |rc| rc,
            |()| {
                let mut cmd = Command::new("wt");
                cmd.args(["new", "--claude", "-c", &dir])
                    .stdout(Stdio::null());
                fleet_base::status(&mut cmd).map_or(1, fleet_base::rc_of)
            },
        ),
    }
}

/// The picker. No --no-sort: a search ranks by match, ties keep row order. No --wrap: a project is
/// one row. Search reads the label alone (--nth=1 of the shown fields, the tab drawn as one space).
fn pick() -> i32 {
    if let Err(rc) = need_all(&["fzf", "notes"]) {
        return rc;
    }
    let q = panel::me(PANEL);
    let layout = match panel::layout_args(PANEL, "side", &format!("{q} --layout")) {
        Ok(l) => l,
        Err(e) => return panel::fail("projects-finder", &e),
    };
    let mut cmd = Command::new("fzf");
    cmd.args(&panel::FZF_BASE[..5])
        .args([
            "--tiebreak=index",
            "--delimiter=\t",
            "--no-input",
            "--with-nth=4,5",
        ])
        .args(["--nth=1", "--tabstop=1", "--prompt=projects> "])
        .arg(format!("--header={HEADER}"))
        .args(layout)
        .arg(format!("--preview={q} --preview {{1}} {{2}}"))
        .args(binds("list"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let Ok(mut child) = fleet_base::spawn(&mut cmd) else {
        return panel::fail("projects-finder", "fzf would not start");
    };
    if let Some(mut w) = child.stdin.take() {
        let _ = std::io::Write::write_all(&mut w, list(false).as_bytes());
    }
    let Ok(o) = child.wait_with_output() else {
        return 0;
    };
    if !o.status.success() {
        return 0;
    }
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    let (act, row) = out.split_once('\n').unwrap_or((&out, ""));
    let f = |i| fleet_base::field(row.trim_end_matches('\n'), i);
    match act {
        "enter" => open(f(0), f(1), f(2)),
        "board" => board(f(0), f(1)),
        "agents" | "repo" | "claude" => to_repo(act, f(1)),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Five projects across three profiles: one per stage plus an unstaged one, and a draft. Two
    // alphas with different open counts pin the tie-break.
    const STATS: &str = "bnb\tsmall-alpha\talpha\tv1.0.0\t2\t0\t2\t0\t0\t0\t/v/small/README.md
bnb\tbig-alpha\talpha\tv1.0.0\t9\t1\t5\t3\t4\t7\t/v/big/README.md
personal\tidea\tdraft\tv0.0.1\t1\t0\t1\t0\t0\t0\t/v/idea/README.md
longprofilename\twork\t\tv0.0.1\t3\t0\t3\t0\t0\t0\t/v/work/README.md
personal\tsite\tprod\tv2.0.0\t0\t0\t0\t0\t0\t0\t/v/site/README.md
";
    const LADDER: &str = "draft dev alpha beta prod";

    fn col(out: &str, i: usize) -> Vec<String> {
        out.lines()
            .map(|l| fleet_base::field(l, i).to_string())
            .collect()
    }

    #[test]
    fn list_sorts_by_stage_then_open_and_hides_drafts() {
        let p = panel::palette();
        let r = rows(STATS, LADDER, false, &p);
        assert_eq!(col(&r, 1), ["site", "big-alpha", "small-alpha", "work"]);
        let dev =
            format!("{STATS}personal\tbuild\tdev\tv0.1.0\t50\t0\t0\t0\t0\t0\t/v/b/README.md\n");
        let r = rows(&dev, LADDER, false, &p);
        assert_eq!(
            col(&r, 1),
            ["site", "big-alpha", "small-alpha", "build", "work"]
        );
        let r = rows(STATS, LADDER, true, &p);
        assert_eq!(col(&r, 1).last().map(String::as_str), Some("idea"));
    }

    #[test]
    fn a_row_is_the_summary_with_machine_columns_first() {
        let plain = panel::Palette {
            sel: "",
            inp: "",
            err: "",
            dim: "",
            bold: "",
            faint: "",
            off: "",
        };
        let r = rows(STATS, LADDER, false, &plain);
        let l: Vec<&str> = r.lines().collect();
        assert!(l.iter().all(|l| l.split('\t').count() == 5));
        assert_eq!(
            l[1].split('\t').take(3).collect::<Vec<_>>(),
            ["bnb", "big-alpha", "/v/big/README.md"]
        );
        assert_eq!(fleet_base::field(l[1], 4), " alpha  9 open  !1");
        assert_eq!(fleet_base::field(l[2], 4), " alpha  2 open");
        assert_eq!(fleet_base::field(l[0], 4), " prod   clear");
        assert_eq!(fleet_base::field(l[3], 4), "        3 open");
        assert_eq!(fleet_base::field(l[0], 3).trim_end(), "1 site");
        assert_eq!(fleet_base::field(l[3], 3).trim_end(), "4 work");
        assert_eq!(fleet_base::field(l[3], 0), "longprofilename");
    }

    fn key_in(input: &str, query: &str, prompt: &str, k: &str) -> String {
        let all = prompt.starts_with("all");
        key("list", k, input == "enabled", !query.is_empty(), all, "pf")
    }

    #[test]
    fn keys_are_hotkeys_browsing_and_type_themselves_searching() {
        assert_eq!(key_in("", "", "", "j"), "down");
        assert_eq!(key_in("enabled", "", "", "j"), "put(j)");
        assert_eq!(key_in("enabled", "", "", "c"), "put(c)");
        assert_eq!(key_in("", "", "", "3"), "pos(3)+print(enter)+accept");
        assert_eq!(key_in("", "", "", "enter"), "print(enter)+accept");
        assert_eq!(key_in("", "", "", "o"), "print(enter)+accept");
        assert_eq!(key_in("", "", "", "b"), "print(board)+accept");
        assert_eq!(key_in("", "", "", "a"), "print(agents)+accept");
        assert_eq!(key_in("", "", "", "g"), "print(repo)+accept");
        assert_eq!(key_in("", "", "", "c"), "print(claude)+accept");
        assert_eq!(key_in("", "", "", "e"), "ignore");
        assert_eq!(key_in("", "", "", "z"), "ignore");
        assert!(key_in("", "", "", "d").contains("change-prompt(all projects> )"));
        assert!(key_in("", "", "", "d").ends_with("--list --drafts)"));
        let back = key_in("", "", "all projects> ", "d");
        assert!(back.contains("change-prompt(projects> )") && !back.contains("--drafts"));
    }

    #[test]
    fn esc_steps_out_one_layer() {
        assert_eq!(key_in("enabled", "manor", "", "esc"), "hide-input");
        assert_eq!(key_in("hidden", "manor", "", "esc"), "show-input");
        assert_eq!(key_in("enabled", "", "", "esc-after"), "hide-input");
        assert_eq!(key_in("hidden", "", "", "esc-after"), "ignore");
        assert_eq!(key_in("hidden", "", "", "esc"), "abort");
    }
}
