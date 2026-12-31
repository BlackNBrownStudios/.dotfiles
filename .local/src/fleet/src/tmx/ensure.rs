//! `tmx ensure`: boot what a world's manifest declares and is missing, and the landing page: the
//! session `root` attaches to, its own window, and putting its page back.

use super::{tm, worlds};

/// The world that declares `sess` (of `sess[:window]`), else `srv`: a session has one home, so naming
/// it on the wrong world still reaches that home.
pub fn declared_world(srv: &str, sess: &str) -> String {
    worlds::of_session(sess.split(':').next().unwrap_or("")).unwrap_or_else(|| srv.into())
}

/// ensure <world> [<session>]: create every session in the manifest that is not already there.
/// Idempotent and additive: it never renames, moves or kills an existing session, so running it
/// against a live world is safe and is also how you repair one. A `?name` is ON DEMAND: declared (so
/// Prefix+f still routes its directory here) but created only when `want` names it, so closing it
/// sticks; a `?session:window` line likewise, so a headless host never starts an app nobody watches.
/// Returns the summary line, or None when the world has no manifest and got one default session.
pub fn ensure(srv: &str, want: &str) -> Option<String> {
    let srv = if want.is_empty() {
        srv.to_string()
    } else {
        declared_world(srv, want)
    };
    let manifest = worlds::manifest(&srv);
    if std::fs::File::open(&manifest).is_err() {
        // No manifest is not an error: an ad-hoc server just gets its default session.
        let home = fleet_base::var("HOME");
        tm::ok(&srv, &["new-session", "-A", "-d", "-s", &srv, "-c", &home]);
        eprintln!(
            "tmx: {srv} has no manifest ({}); booted a single \"{srv}\" session",
            manifest.display()
        );
        return None;
    }
    let mut n = [0; 4];
    let want_sess = want.split(':').next().unwrap_or("");
    for (name, dir, cmd) in worlds::entries(&manifest) {
        if dir.is_empty() {
            continue;
        }
        // A declared dir that does not exist means "this session does not belong on this
        // machine", so a manifest can stay identical on every machine; it is counted, so a typo'd
        // path still surfaces in the summary.
        let dir = worlds::expand(&dir);
        let (name, ondemand) = match name.strip_prefix('?') {
            Some(n) => (n.to_string(), true),
            None => (name, false),
        };
        let line = Line {
            dir: &dir,
            cmd: &cmd,
            have_dir: std::path::Path::new(&dir).is_dir(),
        };
        let got = match name.split_once(':') {
            Some((sess, win)) => line.window(&srv, sess, win, ondemand && name != want),
            None => line.session(&srv, &name, ondemand && name != want_sess),
        };
        if let Some(i) = got {
            n[i as usize] += 1;
        }
    }
    let [made, kept, skipped, deferred] = n;
    Some(format!(
        "tmx: {srv} \u{2014} {made} created, {kept} already up, {skipped} skipped (no dir), {deferred} on demand"
    ))
}

/// What one manifest line came to, the summary's four counts in order.
#[derive(Clone, Copy)]
enum Got {
    Made,
    Kept,
    Skipped,
    Deferred,
}

/// One manifest line: its expanded dir and startup command.
struct Line<'a> {
    dir: &'a str,
    cmd: &'a str,
    have_dir: bool,
}

impl Line<'_> {
    /// A `session:window` line: a window of a session declared above; it never creates the
    /// session. `defer` when it is on demand and not the one asked for. None on a tmux failure.
    fn window(&self, srv: &str, sess: &str, win: &str, defer: bool) -> Option<Got> {
        if !tm::has(srv, sess) || !self.have_dir {
            return Some(Got::Skipped);
        }
        // Found by @tmx_window, not by name: the zsh prompt hook renames windows to the git
        // branch. The name is the fallback for windows made before the tag.
        let wins = tm::out(
            srv,
            &[
                "list-windows",
                "-t",
                &format!("={sess}"),
                "-F",
                "#{?@tmx_window,#{@tmx_window},#{window_name}}",
            ],
        );
        if wins.lines().any(|l| l == win) {
            return Some(Got::Kept);
        }
        if defer {
            return Some(Got::Deferred);
        }
        let new = [
            "new-window",
            "-d",
            "-P",
            "-F",
            "#{window_id}",
            "-t",
            &format!("{sess}:"),
            "-n",
            win,
            "-c",
            self.dir,
        ];
        let wid = tm::on(srv, &new)?;
        let wid = wid.trim();
        // Before the startup command, so the shell's first prompt already sees it.
        tm::ok(srv, &["set-option", "-w", "-t", wid, "@tmx_window", win]);
        if !self.cmd.is_empty() {
            tm::ok(srv, &["send-keys", "-t", wid, self.cmd, "Enter"]);
        }
        Some(Got::Made)
    }

    /// A session line. `defer` as for [`Line::window`].
    fn session(&self, srv: &str, name: &str, defer: bool) -> Option<Got> {
        if tm::has(srv, name) {
            return Some(Got::Kept);
        }
        if defer {
            return Some(Got::Deferred);
        }
        if !self.have_dir {
            return Some(Got::Skipped);
        }
        // -d so ensure never steals the terminal.
        if !tm::ok(srv, &["new-session", "-d", "-s", name, "-c", self.dir]) {
            return None;
        }
        // Keystrokes, not `new-session <cmd>`: quitting the editor lands back in a shell. The target
        // is "name:", since `=` is only valid for a SESSION target.
        if !self.cmd.is_empty() {
            tm::ok(
                srv,
                &["send-keys", "-t", &format!("{name}:"), self.cmd, "Enter"],
            );
        }
        Some(Got::Made)
    }
}

/// [`ensure`] as the verb: its summary on stdout.
pub fn cmd(srv: &str, want: &str) -> i32 {
    if srv.is_empty() {
        return super::die("ensure needs a server name");
    }
    if let Some(line) = ensure(srv, want) {
        println!("{line}");
    }
    0
}

fn manifest_lines(srv: &str) -> Vec<String> {
    std::fs::read_to_string(worlds::manifest(srv))
        .unwrap_or_default()
        .lines()
        .map(String::from)
        .collect()
}

/// The world's landing session: the FIRST booted entry in its manifest. `root` attaches to it and
/// resume excludes it. An on-demand `?name` is never one, so a world whose manifest opens with one
/// has none and its root resumes instead.
pub fn landing(srv: &str) -> String {
    manifest_lines(srv)
        .iter()
        .find_map(|l| {
            let t = l.trim_start();
            let w = t.split_whitespace().next()?;
            (!t.starts_with(['#', '@', '?'])).then(|| w.to_string())
        })
        .unwrap_or_default()
}

/// The landing session's OWN window: the first one that is not a declared board (`hub:board` is a
/// window of the landing session, and a session remembers its last-selected window).
pub fn landing_window(srv: &str, sess: &str) -> String {
    let boards: Vec<String> = manifest_lines(srv)
        .iter()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_whitespace().next())
        .map(|n| n.strip_prefix('?').unwrap_or(n).to_string())
        .collect();
    let wins = tm::out(
        srv,
        &[
            "list-windows",
            "-t",
            &format!("={sess}"),
            "-F",
            "#{window_index} #{?@tmx_window,#{@tmx_window},#{window_name}}",
        ],
    );
    wins.lines()
        .find_map(|l| {
            let (i, name) = l.split_once(' ').unwrap_or((l, ""));
            (!boards.contains(&format!("{sess}:{name}"))).then(|| i.to_string())
        })
        .unwrap_or_default()
}

/// The manifest's startup command for one session, its words joined by one space (awk's $0 rebuilt).
fn startup_cmd(srv: &str, sess: &str) -> String {
    manifest_lines(srv)
        .iter()
        .filter(|l| !l.trim_start().starts_with('#'))
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|w| w.first() == Some(&sess))
        .map(|w| w.iter().skip(2).copied().collect::<Vec<_>>().join(" "))
        .unwrap_or_default()
}

/// The FILE a world's startup command opens, resolved now (hub's is the date-derived `nvim "$(notes
/// path)"`), or "" when it opens no single file. Expanding it is no more trust than the manifest
/// already gets: the shell case sends the whole line to a shell.
fn startup_page(srv: &str, sess: &str) -> String {
    let startup = startup_cmd(srv, sess);
    let Some(at) = startup.rfind("nvim ") else {
        return String::new();
    };
    let arg = &startup[at + 5..];
    if arg.starts_with('-') {
        return String::new();
    }
    let mut c = std::process::Command::new("bash");
    c.args(["-c", &format!("printf '%s' {arg}")])
        .stderr(std::process::Stdio::null());
    fleet_base::output(&mut c)
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// `root` means "take me to the top of this world", so it puts the page back: at a SHELL, re-run the
/// startup command; under nvim, `:e` the world's page (nvim refuses `:e` on a modified buffer, which
/// keeps unsaved work). `page` keeps the note that is open.
pub fn refresh_landing(srv: &str, sess: &str, mode: &str) {
    let pane = tm::out(srv, &["list-panes", "-t", sess, "-F", "#{pane_id}"]);
    let Some(pane) = pane.lines().next().filter(|p| !p.is_empty()) else {
        return;
    };
    let cmd = tm::out(
        srv,
        &[
            "display-message",
            "-p",
            "-t",
            pane,
            "#{pane_current_command}",
        ],
    );
    let target = format!("{sess}:");
    match cmd.trim() {
        "sh" | "bash" | "zsh" | "fish" => {
            let startup = startup_cmd(srv, sess);
            if !startup.is_empty() {
                type_keys(srv, &target, &[&startup, "Enter"]);
            }
        }
        "nvim" if mode != "page" => {
            let page = startup_page(srv, sess);
            if !page.is_empty() && std::path::Path::new(&page).exists() {
                vim_edit(srv, &target, &page, "");
            }
        }
        _ => {}
    }
}

/// `:e` a file in the nvim at `t`, its spaces backslash-escaped: at vim's command line a bare space
/// splits one path into two, and quotes would be part of the name.
pub fn vim_edit(srv: &str, t: &str, file: &str, line: &str) -> bool {
    if !type_keys(srv, t, &["Escape"]) {
        return false;
    }
    let at = if line.is_empty() {
        String::new()
    } else {
        format!("+{line} ")
    };
    tm::ok(
        srv,
        &[
            "send-keys",
            "-t",
            t,
            &format!(":e {at}{}", file.replace(' ', "\\ ")),
            "Enter",
        ],
    )
}

/// send-keys into a pane that already exists, out of any tmux mode first; a pane that will not leave
/// one gets nothing typed.
pub fn type_keys(srv: &str, t: &str, keys: &[&str]) -> bool {
    if !tm::leave_mode(srv, t) {
        eprintln!("tmx: {t} is stuck in a tmux mode, or its mode cannot be read; typed nothing");
        return false;
    }
    let mut a = vec!["send-keys", "-t", t];
    a.extend(keys);
    tm::ok(srv, &a)
}

/// open <world> <file> [line]: show a file in the world's landing editor and go there (the projects
/// popup's `e`). The landing window is named explicitly: "sess:" is the CURRENT window, the board
/// whenever the board was the last thing looked at.
pub fn open(srv: &str, file: &str, line: &str) -> i32 {
    if srv.is_empty() || file.is_empty() {
        return super::die("open needs a server name and a file");
    }
    let line = if line.is_empty() { "1" } else { line };
    // Named, not a path, so a worker's hop hands it over without expanding `notes path` there.
    let file = if file == "@projects-index" {
        let p = fleet_base::output(std::process::Command::new("notes").args(["path", "projects"]))
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        let parent = std::path::Path::new(&p)
            .parent()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|| ".".into());
        format!("{parent}/index.md")
    } else {
        file.to_string()
    };
    if !std::path::Path::new(&file).exists() {
        return super::die(&format!("no such file: {file}"));
    }
    ensure(srv, "");
    let landing = landing(srv);
    let lwin = landing_window(srv, &landing);
    if landing.is_empty() || lwin.is_empty() {
        return super::die(&format!("{srv} has no landing window"));
    }
    let t = format!("{landing}:{lwin}");
    let cmd = tm::out(
        srv,
        &["display-message", "-p", "-t", &t, "#{pane_current_command}"],
    );
    match cmd.trim() {
        "nvim" => {
            vim_edit(srv, &t, &file, line);
        }
        "sh" | "bash" | "zsh" | "fish" => {
            type_keys(
                srv,
                &t,
                &[
                    &format!("nvim +{line} {}", agent_core::conf::shell_quote(&file)),
                    "Enter",
                ],
            );
        }
        c => {
            let c = if c.is_empty() { "nothing" } else { c };
            return super::die(&format!("{t} is running {c}, not nvim or a shell"));
        }
    }
    super::land::enter(srv, &t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{calls::Script, write, Scratch};

    fn hub(s: &Script, d: &Scratch) {
        s.env("TMUX_SERVERS_DIR", &d.0.join("m").display().to_string())
            .env("HOME", &d.0.display().to_string());
        std::fs::create_dir_all(d.0.join("notes")).unwrap();
        write(&d.0.join("m/hub.conf"), "# x\n?od ~/notes\nhub ~/notes  nvim   \"$X\"\nhub:board ~/notes exec hub\n?hub:extra ~/notes\ngone ~/nowhere\n");
    }

    #[test]
    fn ensure_boots_the_missing_skips_the_absent_and_defers_on_demand() {
        let (s, d) = (Script::new(), Scratch::new("e"));
        hub(&s, &d);
        s.on("has-session -t =hub", 1, "", "")
            .on("has-session -t =hub", 0, "", "")
            .ok("new-session -d -s hub", "")
            .ok("send-keys -t hub:", "")
            .ok("list-windows", "main\n")
            .ok("new-window", "@4\n")
            .ok("set-option", "")
            .ok("send-keys -t @4", "")
            .on("has-session", 1, "", "");
        let line = ensure("hub", "").unwrap();
        assert_eq!(
            line,
            "tmx: hub \u{2014} 2 created, 0 already up, 1 skipped (no dir), 2 on demand"
        );
        assert!(
            s.log()
                .iter()
                .any(|l| l.ends_with("send-keys -t hub: nvim   \"$X\" Enter")),
            "{:?}",
            s.log()
        );
        assert!(s
            .log()
            .iter()
            .any(|l| l.contains("set-option -w -t @4 @tmx_window board")));
    }

    #[test]
    fn a_world_with_no_manifest_gets_one_session() {
        let (s, d) = (Script::new(), Scratch::new("n"));
        hub(&s, &d);
        s.ok("new-session -A -d -s adhoc", "");
        assert!(ensure("adhoc", "").is_none());
    }

    #[test]
    fn the_landing_is_the_first_booted_entry_and_its_window_is_not_the_board() {
        let (s, d) = (Script::new(), Scratch::new("l"));
        hub(&s, &d);
        assert_eq!(landing("hub"), "hub");
        s.ok("list-windows -t =hub", "3 board\n4 main\n");
        assert_eq!(landing_window("hub", "hub"), "4");
        assert_eq!(startup_cmd("hub", "hub"), "nvim \"$X\"");
    }

    #[test]
    fn typing_into_a_pane_stuck_in_a_mode_sends_nothing() {
        let s = Script::new();
        s.ok("copy-mode", "").ok("pane_in_mode", "1\n");
        assert!(!type_keys("hub", "hub:", &["x"]));
        assert_eq!(s.count("send-keys"), 0);
        let s = Script::new();
        s.ok("copy-mode", "")
            .ok("pane_in_mode", "0\n")
            .ok("send-keys", "");
        assert!(vim_edit("hub", "hub:1", "/a b", "3"));
        assert!(s
            .log()
            .iter()
            .any(|l| l.ends_with(r"send-keys -t hub:1 :e +3 /a\ b Enter")));
    }
}
