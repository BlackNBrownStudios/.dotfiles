use super::*;
use fleet_base::test_util::{write, Scratch};
use std::process::Command;

/// The harness and entry patterns tests/pick.sh hands the judge (test-pick.sh).
const HARNESS: &[u8] = br"^tests/(helpers/(sandbox|suite_home)\.bash$|helpers/fn-trace/|vendor/|fixtures/basic/|Makefile$|run-bats\.sh$)";
const ENTRY: &[u8] = br"^\.local/src/([^/]+)/\1$";

/// A fixture repo: files written under a scratch dir, committed with `commit`, judged with `picks`.
struct Fx {
    dir: Scratch,
    base: Vec<u8>,
    hot: i64,
    hop_max: u64,
}

impl Fx {
    /// An empty dir, no git: the judge reads files and finds no base, as a test's own fixture tree.
    fn plain(name: &str) -> Fx {
        Fx {
            dir: Scratch::new(name),
            base: vec![],
            hot: 40,
            hop_max: 1 << 20,
        }
    }

    /// A git repo with one commit of `files`, whose head is the base.
    fn git(name: &str, files: &[(&str, &str)]) -> Fx {
        let mut f = Fx::plain(name);
        f.run(&["init", "-q"]);
        f.files(files);
        f.base = f.commit("base");
        f
    }

    fn path(&self, p: &str) -> std::path::PathBuf {
        self.dir.0.join(p)
    }

    fn files(&self, files: &[(&str, &str)]) {
        for (p, body) in files {
            write(&self.path(p), body);
        }
    }

    fn run(&self, args: &[&str]) -> Vec<u8> {
        let o = fleet_base::output(
            Command::new("git")
                .arg("-C")
                .arg(&self.dir.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args),
        )
        .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        o.stdout
    }

    /// Commits every change and returns the new head.
    fn commit(&self, msg: &str) -> Vec<u8> {
        self.run(&["add", "-A"]);
        self.run(&["commit", "-qm", msg]);
        let mut h = self.run(&["rev-parse", "HEAD"]);
        h.retain(|c| !c.is_ascii_whitespace());
        h
    }

    /// The judge for `changed` (paths, one a line).
    fn judge(&self, changed: &str) -> Judge {
        let cfg = Config {
            base: &self.base,
            hot: Some(self.hot),
            hop_max: self.hop_max,
            harness: HARNESS,
            entry: ENTRY,
        };
        let root = self.dir.0.to_str().unwrap();
        crate::core_cli::pick::with_repo(root, |r| {
            Judge::new(r, &self.dir.0, &cfg, changed.as_bytes())
        })
    }

    /// Whether a change to `changed` picks the test at `test` whose text is `text`, read as a bats
    /// here-string (`<<<text`) is: with a trailing newline.
    fn picks(&self, changed: &str, test: &str, text: &str) -> bool {
        self.judge(changed)
            .picked(test.as_bytes(), format!("{text}\n").as_bytes())
    }

    /// A file of raw bytes (a binary, a Latin-1 byte), which `files` cannot carry.
    fn bytes(&self, p: &str, body: &[u8]) {
        std::fs::create_dir_all(self.path(p).parent().unwrap()).unwrap();
        std::fs::write(self.path(p), body).unwrap();
    }

    /// The file written as `lines`, one a line (bash `printf '%s\n' lines... >file`).
    fn write_lines(&self, p: &str, l: &[&str]) {
        self.files(&[(p, &lines(l))]);
    }

    /// `lines` appended to the file, which may not exist yet (`printf '%s\n' ... >>file`).
    fn append_lines(&self, p: &str, l: &[&str]) {
        let old = std::fs::read_to_string(self.path(p)).unwrap_or_default();
        self.files(&[(p, &(old + &lines(l)))]);
    }

    /// Runs the sed `script` on the file in place, without a commit.
    fn edit(&self, p: &str, script: &str) {
        let st = fleet_base::status(Command::new("sed").arg("-i").arg(script).arg(self.path(p)))
            .unwrap();
        assert!(st.success(), "sed {script}");
    }

    /// Commits the tracked files' changes (git commit -a), which leaves a new file out.
    fn commit_tracked(&self, msg: &str) {
        self.run(&["commit", "-qam", msg]);
    }

    /// Runs the sed `script` on the file and commits it (bats `_file_change`).
    fn change(&self, p: &str, script: &str) {
        self.edit(p, script);
        self.commit_tracked("change");
    }

    /// A temp repo with a lib: l.sh defines l_one and l_two; alpha-tool calls l_one, beta-tool l_two,
    /// gamma-tool calls m_wrap from m.sh (which sources l.sh and calls l_two), delta-tool sources l.sh
    /// and calls neither. The base is the first commit; each case commits changes on top (`_lib_repo`).
    fn lib_repo() -> Fx {
        let l = lines(&[
            "# l.sh: two functions",
            "l_one() {",
            "  cat <<EOF",
            "one",
            "# data",
            "EOF",
            "}",
            "l_two() {",
            "  echo two",
            "}",
        ]);
        let m = lines(&[r#". "$D/l.sh""#, "m_wrap() {", "  l_two", "}"]);
        let tool = |call: &str, lib: &str| lines(&[&format!(r#". "$D/../lib/{lib}.sh""#), call]);
        let (alpha, beta) = (tool("l_one", "l"), tool("l_two", "l"));
        let (gamma, delta) = (tool("m_wrap", "m"), tool("echo plain", "l"));
        Fx::git(
            "lib",
            &[
                (".local/lib/l.sh", &l),
                (".local/lib/m.sh", &m),
                (".local/bin/alpha-tool", &alpha),
                (".local/bin/beta-tool", &beta),
                (".local/bin/gamma-tool", &gamma),
                (".local/bin/delta-tool", &delta),
            ],
        )
    }

    /// Appends `l` to the file, commits it and makes that the base (`_lib_add`).
    fn lib_add(&mut self, p: &str, l: &[&str]) {
        self.append_lines(p, l);
        self.base = self.commit("add");
    }

    /// Applies the sed `script` to l.sh and commits it (`_lib_change`).
    fn lib_change(&self, script: &str) {
        self.change(".local/lib/l.sh", script);
    }

    /// The tools whose run picks a test, for a change to l.sh, one a line (`_lib_picks`).
    fn lib_picks(&self, tools: &[&str]) -> String {
        let hit = |t: &str| self.picks(".local/lib/l.sh", "tests/x.bats", &format!("run {t}"));
        let hits: Vec<&str> = tools.iter().copied().filter(|t| hit(t)).collect();
        hits.join("\n")
    }

    /// `lib_picks` over the four tools of `lib_repo`.
    fn lib_picks_all(&self) -> String {
        self.lib_picks(&LIB_TOOLS)
    }

    /// `lib_repo` plus the tool dd, a verb dispatcher: `dd record` reaches cmd_record, `dd status`
    /// cmd_status. The base is that commit (`_disp_repo`).
    fn disp_repo() -> Fx {
        let mut fx = Fx::lib_repo();
        fx.write_lines(
            ".local/src/dd/lib/core.sh",
            &[
                "main() {",
                r#"  case "${1:-}" in"#,
                r#"    record) cmd_record "$@" ;;"#,
                "    status | st) cmd_status ;;",
                "  esac",
                "}",
            ],
        );
        fx.write_lines(
            ".local/src/dd/lib/verbs.sh",
            &[
                "cmd_record() {",
                "  echo rec",
                "}",
                "cmd_status() {",
                "  echo st",
                "}",
            ],
        );
        fx.write_lines(
            ".local/src/dd/dd",
            &[
                "#!/usr/bin/env bash",
                r#". "$D/lib/core.sh""#,
                r#". "$D/lib/verbs.sh""#,
                r#"if [ "${BASH_SOURCE[0]}" = "$0" ]; then main "$@"; fi"#,
            ],
        );
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            fx.path(".local/src/dd/dd"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        fx.base = fx.commit("dd");
        fx
    }
}

/// The four tools of `Fx::lib_repo`.
const LIB_TOOLS: [&str; 4] = ["alpha-tool", "beta-tool", "gamma-tool", "delta-tool"];

/// `printf '%s\n' l...`: each a line, a newline after the last.
fn lines(l: &[&str]) -> String {
    l.iter().map(|x| format!("{x}\n")).collect()
}

/// The hop's reading of a script is kept for one judge (one change list); a new judge reads it again.
#[test]
fn hop_keeps_a_scripts_text_for_one_change_list() {
    let fx = Fx::plain("hop-cache");
    let t = r#"run "$REPO_ROOT/scripts/tool.sh""#;
    fx.files(&[("scripts/tool.sh", "x .local/src/tmux/worktree.sh\n")]);
    let j = fx.judge(".local/src/tmux/worktree.sh");
    assert!(j.picked(b"tests/x.bats", t.as_bytes()));
    std::fs::remove_file(fx.path("scripts/tool.sh")).unwrap();
    assert!(
        j.picked(b"tests/y.bats", t.as_bytes()),
        "the kept text, not the file"
    );
    assert!(
        !fx.picks(".local/src/tmux/worktree.sh", "tests/x.bats", t),
        "a new list reads again"
    );
}

/// A link resolves through the file system, a dangling one by its text; a file is no link.
#[test]
fn bin_links_resolve_each_link_to_its_repo_path() {
    let d = std::env::temp_dir().join(format!("pick-bin-links-{}", std::process::id()));
    let bin = d.join(".local/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(d.join(".local/src/x")).unwrap();
    std::fs::write(d.join(".local/src/x/x"), "").unwrap();
    std::os::unix::fs::symlink("../src/x/x", bin.join("x")).unwrap();
    std::os::unix::fs::symlink("../src/gone/gone", bin.join("gone")).unwrap();
    std::fs::write(bin.join("plain"), "").unwrap();
    let got = bin_links(&d);
    std::fs::remove_dir_all(&d).unwrap();
    let want: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (
            b".local/bin/gone".to_vec(),
            b".local/src/gone/gone".to_vec(),
        ),
        (b".local/bin/x".to_vec(), b".local/src/x/x".to_vec()),
    ];
    assert_eq!(got, want);
}

const T: &str = "tests/x.bats";

/// sandbox.bash points agent-core settings at the registry fixture for every test, so a change to
/// it picks a test that runs `agent-core settings`, by any path, or reads `$SETTINGS_REGISTRY`,
/// itself or in a helper it loads, without naming the fixture (ar-10904); another fixture's change,
/// or the command only in a comment, does not.
#[test]
fn a_settings_fixture_change_picks_a_test_that_runs_agent_core_settings() {
    let fx = Fx::plain("settings-reader");
    let reg = "tests/fixtures/settings/settings.json";
    let runs = r#"[ "$(agent-core settings keys | wc -l)" -eq 3 ]"#;
    assert!(fx.picks(reg, T, runs));
    assert!(fx.picks(reg, T, "run agent-core settings default x"));
    assert!(fx.picks(&format!("{reg}\nother/file.sh"), T, runs));
    assert!(!fx.picks("tests/fixtures/admission/admission.json", T, runs));
    assert!(!fx.picks(reg, T, "# agent-core settings keys\nrun true"));
    assert!(!fx.picks(reg, T, "run my-agent-core settings keys"));
    let by_path = r#"[ "$("$BATS_TEST_DIRNAME/../../.local/bin/agent-core" settings get x)" = y ]"#;
    assert!(fx.picks(reg, T, by_path));
    assert!(fx.picks(reg, T, r#"jq 'del(.x)' "$SETTINGS_REGISTRY" > r.json"#));
    assert!(fx.picks(reg, T, r#"jq . "${SETTINGS_REGISTRY}""#));
    assert!(!fx.picks(reg, T, "echo $SETTINGS_REGISTRY_X"));
    fx.files(&[(
        "tests/helpers/seed.bash",
        "seed() { jq -r .x \"$SETTINGS_REGISTRY\"; }\n",
    )]);
    assert!(fx.picks(reg, T, "load '../helpers/seed'\nrun seed"));
    assert!(!fx.picks(
        "tests/fixtures/admission/admission.json",
        T,
        "load '../helpers/seed'"
    ));
}

/// A file a test loads picks it, with or without .bash, and so does a file that one loads.
#[test]
fn a_file_a_test_loads_picks_it_with_or_without_bash_and_so_does_a_file_that_one_loads() {
    let fx = Fx::plain("load-chain");
    fx.files(&[
        ("tests/unit/lib/outer.bash", "load 'lib/inner'\n"),
        // a cycle ends
        ("tests/unit/lib/inner.bash", "load 'lib/outer'\n"),
        ("tests/unit/lib/plain", "run fleet-dispatch\n"),
    ]);
    for t in [
        "load 'lib/outer'",
        "load 'lib/outer.bash'",
        "load lib/outer",
    ] {
        assert!(
            fx.picks("tests/unit/lib/inner.bash", "tests/unit/x.bats", t),
            "{t}"
        );
    }
    assert!(fx.picks(
        "tests/unit/lib/plain",
        "tests/unit/x.bats",
        "load 'lib/plain'"
    ));
    assert!(fx.picks(
        ".local/bin/fleet-dispatch",
        "tests/unit/x.bats",
        "load 'lib/plain'"
    ));
    // Negative controls: a file the test does not load, and a load of another directory's file.
    assert!(
        !fx.picks(
            "tests/unit/lib/inner.bash",
            "tests/unit/x.bats",
            "load 'lib/plain'"
        ),
        "a file the test does not load"
    );
    assert!(
        !fx.picks(
            "tests/unit/lib/inner.bash",
            "tests/integ/x.bats",
            "load 'lib/outer'"
        ),
        "another directory's file"
    );
}

/// A script the test runs by path is read one level down for the repo paths it names. A fixture
/// repo, so the controls do not ride on what a live hook happens to say. The real chain #2127 broke
/// (worktree_create_hook.bats -> worktree-remove.sh -> worktree.sh) stays in bats.
#[test]
fn a_script_the_test_runs_by_path_is_read_one_level_down_for_the_repo_paths_it_names() {
    let fx = Fx::plain("hop-one-level");
    let hook = r#"bash "$REPO_ROOT/hooks/remove.sh""#;
    fx.write_lines(
        "hooks/remove.sh",
        &[
            "# .local/src/tmux/fleet.sh is only named in a comment",
            r#"jq -r . "$1""#,
            "wt list",
            r#""$(dirname "$0")/../.local/src/tmux/worktree.sh" remove "$1""#,
        ],
    );
    assert!(fx.picks(".local/src/tmux/worktree.sh", T, hook));
    // Negative controls: a path only its comments name, and commands it runs by bare name.
    assert!(!fx.picks(".local/src/tmux/fleet.sh", T, hook), "a comment");
    assert!(!fx.picks(".local/bin/jq", T, hook), "a bare name");
    assert!(!fx.picks(".local/bin/wt", T, hook), "a bare name");
}

/// A script the test runs by path names a sibling through its own directory, `$(dirname "$0")` or
/// `$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")`: that is the sibling's repo path (ar-10641:
/// dotfiles-drift runs dotfiles-autopull so, and #6419's autopull change picked no dotfiles_drift.bats).
#[test]
fn the_one_level_hop_reads_a_script_s_own_directory_as_its_repo_directory() {
    let fx = Fx::plain("hop-own-dir");
    let t = r#"run "$REPO_ROOT/.local/bin/drift""#;
    fx.write_lines(
        ".local/bin/drift",
        &[
            r#"secs="$("$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/autopull" --flight-secs)""#,
            r#""$(dirname "$0")/pager" "$secs""#,
            r#""$(dirname "$HOME/x")/other" run"#,
            // A dirname left open by a continuation stays, and the scan goes on past it.
            r#"x=$(dirname "$0" \"#,
            r#"  )"#,
            r#""$(dirname "$0")/later""#,
            // A nested dirname is the parent; one past the repo top stays as written.
            r#""$(dirname "$(dirname "$0")")/share/helper""#,
            r#""$(dirname "$(dirname "$(dirname "$(dirname "$0")")")")/.local/bin/top""#,
        ],
    );
    assert!(fx.picks(".local/bin/later", T, t), "after an open dirname");
    assert!(fx.picks(".local/share/helper", T, t), "a nested dirname");
    assert!(
        !fx.picks(".local/bin/share/helper", T, t),
        "not its own directory"
    );
    assert!(fx.picks(".local/bin/top", T, t), "past the top, as written");
    assert!(fx.picks(".local/bin/autopull", T, t));
    assert!(fx.picks(".local/bin/pager", T, t));
    // Negative controls: the same name in another directory, and a dirname of anything but itself.
    assert!(!fx.picks(".local/lib/autopull", T, t), "another directory");
    assert!(!fx.picks(".local/bin/other", T, t), "not its own directory");
    // A link: readlink -f and realpath read the directory it resolves to, $0 the one it was run from.
    fx.write_lines(
        ".local/src/tool/tool",
        &[
            r#""$(dirname "$(realpath "${BASH_SOURCE[0]}")")/part""#,
            r#""$(dirname "$0")/peer""#,
        ],
    );
    std::fs::create_dir_all(fx.path(".local/bin")).unwrap();
    std::os::unix::fs::symlink("../src/tool/tool", fx.path(".local/bin/tool")).unwrap();
    let t = r#"run "$REPO_ROOT/.local/bin/tool""#;
    assert!(fx.picks(".local/src/tool/part", T, t));
    assert!(
        !fx.picks(".local/bin/part", T, t),
        "realpath resolves the link"
    );
    assert!(fx.picks(".local/bin/peer", T, t));
}

/// ar-6686: pick.sh ui ran 8h41m in uncomment's per-character awk on a built binary a test names.
#[test]
fn the_one_level_hop_skips_a_binary_or_an_oversized_file_a_test_names() {
    let mut fx = Fx::plain("hop-binary");
    let t = r#"run "$REPO_ROOT/target/tool""#;
    let ch = ".local/src/tmux/worktree.sh";
    // A binary that names the changed path, and a text file over the cap that does: neither is read.
    fx.bytes("target/tool", b"x\0 .local/src/tmux/worktree.sh\n");
    assert!(!fx.picks(ch, T, t), "a binary is not read");
    // Positive controls: the same text without the NUL is read, and so is one with a Latin-1 byte.
    fx.bytes("target/tool", b"x .local/src/tmux/worktree.sh\n");
    assert!(fx.picks(ch, T, t));
    fx.bytes("target/tool", b"\xe9 .local/src/tmux/worktree.sh\n");
    assert!(fx.picks(ch, T, t), "a Latin-1 byte is text");
    fx.hop_max = 10;
    assert!(!fx.picks(ch, T, t), "a file over the cap is not read");
}

/// A miss main paid for (ar-4674): agent_web_queue.bats runs node tests from tests/agent-web, and
/// readers.test.mjs reads .local/src/agent-web/src/, so #3200's change there was not picked. The
/// real change #3200 made stays in bats.
#[test]
fn a_node_test_the_bats_file_runs_from_a_sibling_test_directory_counts_for_its_directories() {
    let fx = Fx::plain("node-test");
    let t = r#"run node --test "$BATS_TEST_DIRNAME/../web/r.test.mjs""#;
    fx.write_lines(
        "tests/web/r.test.mjs",
        &[
            r#"const dir = new URL("../../src/web/", import.meta.url);"#,
            r#"run("agent-ask list")"#,
        ],
    );
    assert!(fx.picks("src/web/live.rs", "tests/unit/x.bats", t));
    assert!(fx.picks("tests/web/r.test.mjs", "tests/unit/x.bats", t));
    // Negative controls: a word only the node test quotes, and a directory it does not name.
    assert!(
        !fx.picks(".local/bin/agent-ask", "tests/unit/x.bats", t),
        "a word only the node test quotes"
    );
    assert!(
        !fx.picks("src/other/live.rs", "tests/unit/x.bats", t),
        "a directory it does not name"
    );
}

/// ar-7129: a lib change picks the scripts that call a function it touched, through other libs too.
#[test]
fn a_lib_change_picks_the_scripts_that_call_a_function_it_touched_through_other_libs_too() {
    let fx = Fx::lib_repo();
    fx.lib_change("s/echo two/echo TWO/");
    assert_eq!(fx.lib_picks_all(), "beta-tool\ngamma-tool");
    // delta-tool sources l.sh: a test that runs it picks only when it calls l_two itself.
    assert!(fx.picks(".local/lib/l.sh", T, "run delta-tool\nl_two"));
    assert!(
        !fx.picks(".local/lib/l.sh", T, "run delta-tool\nl_one"),
        "l_one is not the touched function"
    );
}

/// ar-7129: a call through a default, a built name, a top-level line or a file two sources away is a call.
#[test]
fn a_call_through_a_default_a_built_name_a_top_level_line_or_a_file_two_sources_away_is_a_call() {
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".local/bin/eps-tool",
        &[r#". "$D/../lib/l.sh""#, r#""${FN:-l_two}""#],
    );
    fx.lib_add(
        ".local/lib/k.sh",
        &["k_wrap() {", "  l_two", "}", "cmd_go() {", "  l_two", "}"],
    );
    fx.lib_add(
        ".local/bin/zeta-tool",
        &[
            r#". "$D/../lib/l.sh""#,
            r#". "$D/../lib/k.sh""#,
            r#""cmd_$1""#,
        ],
    );
    fx.lib_add(".local/lib/n.sh", &[r#". "$D/k.sh""#]);
    fx.lib_add(
        ".local/bin/eta-tool",
        &[r#". "$D/../lib/l.sh""#, r#". "$D/../lib/n.sh""#, "k_wrap"],
    );
    fx.lib_add(".local/lib/p.sh", &[r#". "$D/l.sh""#, "P_X=$(l_two)"]);
    fx.lib_add(
        ".local/bin/theta-tool",
        &[r#". "$D/../lib/p.sh""#, "echo plain"],
    );
    fx.lib_change("s/echo two/echo TWO/");
    assert_eq!(
        fx.lib_picks(&[
            "eps-tool",
            "zeta-tool",
            "eta-tool",
            "theta-tool",
            "delta-tool"
        ]),
        "eps-tool\nzeta-tool\neta-tool\ntheta-tool"
    );
}

/// ar-7129: a comment-only lib change picks no script; a top-level change or no base picks every one.
#[test]
fn a_comment_only_lib_change_picks_no_script_a_top_level_change_or_no_base_picks_every_one() {
    let fx = Fx::lib_repo();
    fx.lib_change("s/two functions/both functions/");
    assert_eq!(fx.lib_picks_all(), "");
    fx.lib_change("1a L_X=1");
    assert_eq!(fx.lib_picks_all(), LIB_TOOLS.join("\n"));
    let mut fx = Fx::lib_repo();
    fx.base = vec![];
    assert_eq!(fx.lib_picks_all(), LIB_TOOLS.join("\n"), "no base");
}

/// A lazy_lib line, in `{a,b}.sh` groups and on `\`-continued lines, is a source line (ar-10305);
/// bash agent-queue was its one user until P94 made it Rust, and a cleanup item retires the form.
#[test]
fn a_lib_that_lazy_lib_loads_in_a_group_or_on_a_continued_line_is_sourced_by_its_tool() {
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".local/bin/iota-tool",
        &[r#"lazy_lib "$D"/../lib/{m,l}.sh"#, "l_two"],
    );
    fx.lib_add(
        ".local/bin/kappa-tool",
        &[
            r#"lazy_lib "$D/../lib/m.sh" \"#,
            r#"  "$D/../lib/l.sh""#,
            "l_two",
        ],
    );
    fx.lib_add(
        ".local/bin/lambda-tool",
        &[r#"lazy_lib "$D"/../lib/{m,l}.sh"#, "l_one"],
    );
    // A `\` line that sources nothing does not make its next line a source line.
    fx.lib_add(
        ".local/bin/mu-tool",
        &["echo \\", r#"  "$D/../lib/l.sh""#, "l_two"],
    );
    fx.lib_change("s/echo two/echo TWO/");
    assert_eq!(
        fx.lib_picks(&["iota-tool", "kappa-tool", "lambda-tool", "mu-tool"]),
        "iota-tool\nkappa-tool"
    );
}

/// ar-7129: a '#' line inside a heredoc is data, so changing it touches its function.
#[test]
fn a_hash_line_inside_a_heredoc_is_data_so_changing_it_touches_its_function() {
    let fx = Fx::lib_repo();
    fx.lib_change("s/^# data/# other data/");
    assert_eq!(fx.lib_picks_all(), "alpha-tool");
}

/// ar-7129: a '#' or blank line inside a quote is data; a quote left open or two heredocs on a line
/// read as the whole lib.
#[test]
fn a_hash_or_blank_line_inside_a_quote_is_data_a_quote_left_open_or_two_heredocs_read_as_the_whole_lib(
) {
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".local/lib/l.sh",
        &[
            "l_three() {",
            "  echo \"it's",
            "# title",
            "",
            "\" | sed 's/x/y/'",
            "}",
        ],
    );
    fx.lib_add(".local/bin/eps-tool", &[r#". "$D/../lib/l.sh""#, "l_three"]);
    fx.lib_change("s/^# title/# heading/");
    assert_eq!(fx.lib_picks(&["eps-tool", "beta-tool"]), "eps-tool");
    fx.lib_change("/^# heading/{n;s/^$/x/}");
    assert_eq!(fx.lib_picks(&["eps-tool", "beta-tool"]), "eps-tool");
    fx.lib_add(".local/lib/l.sh", &["l_open() {", "  echo \"open", "}"]);
    fx.lib_change("s/echo two/echo TWO/");
    assert_eq!(
        fx.lib_picks_all(),
        LIB_TOOLS.join("\n"),
        "a quote left open"
    );
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".local/lib/l.sh",
        &["l_cat() {", "  cat <<A <<B", "a", "A", "b", "B", "}"],
    );
    fx.lib_change("s/echo two/echo TWO/");
    assert_eq!(
        fx.lib_picks_all(),
        LIB_TOOLS.join("\n"),
        "two heredocs on a line"
    );
}

/// ar-7619: a source line names the lib by its path, so a lib another tool folder shares a basename
/// with picks only its own tool.
#[test]
fn a_source_line_names_the_lib_by_its_path_so_a_shared_basename_picks_only_its_own_tool() {
    let mut fx = Fx::lib_repo();
    fx.lib_add(".local/src/aa/lib/s.sh", &["s_go() {", "  echo a", "}"]);
    fx.lib_add(".local/src/aa/aa", &[r#". "$D/lib/s.sh""#, "s_go"]);
    fx.lib_add(".local/src/bb/lib/s.sh", &["s_go() {", "  echo b", "}"]);
    fx.lib_add(".local/src/bb/bb", &[r#". "$D/lib/s.sh""#, "s_go"]);
    fx.change(".local/src/aa/lib/s.sh", "s/echo a/echo A/");
    assert!(fx.picks(".local/src/aa/lib/s.sh", T, "run aa"));
    assert!(
        !fx.picks(".local/src/aa/lib/s.sh", T, "run bb"),
        "bb sources its own s.sh"
    );
}

/// #4622 moved one comment in .config/shared-hooks/project-name.sh, a lib outside .local/lib that
/// scripts source by path or through PROJECT_NAME_LIB, and picked 140 unit files (ar-7619).
/// A lib repo with a hook lib outside the lib folders, pn.sh, and the tools that load it: iota by
/// path, kappa through a variable, mu through a second one, lambda not at all.
fn pn_repo() -> Fx {
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".config/hooks/pn.sh",
        &[
            "# pn.sh: a hook lib",
            "pn_one() {",
            "  echo one",
            "}",
            "pn_two() {",
            "  echo two",
            "}",
        ],
    );
    fx.lib_add(
        ".local/bin/iota-tool",
        &[r#". "$HOME/.config/hooks/pn.sh""#, "pn_one"],
    );
    fx.lib_add(
        ".local/bin/kappa-tool",
        &[
            r#"PN_LIB="${PN_LIB:-$HOME/.config/hooks/pn.sh}""#,
            r#". "$PN_LIB""#,
            "pn_two",
        ],
    );
    fx.lib_add(
        ".local/bin/mu-tool",
        &[
            r#"L="$HOME/.config/hooks/pn.sh""#,
            r#"PN_LIB="${PN_LIB:-$L}""#,
            r#". "$PN_LIB""#,
            "pn_two",
        ],
    );
    fx.lib_add(".local/bin/lambda-tool", &["pn_two"]);
    fx
}

#[test]
fn a_lib_outside_the_lib_folders_is_narrowed_too_through_a_variable_and_a_tests_pointer_at_it() {
    let fx = pn_repo();
    let pn = ".config/hooks/pn.sh";
    let hop = r#"run "$REPO_ROOT/.local/bin/kappa-tool""#;
    let ptr = "export PN_LIB=\"$REPO_ROOT/.config/hooks/pn.sh\"\nrun kappa-tool";
    fx.change(pn, "s/a hook lib/the hook lib/");
    for t in ["run iota-tool", hop, ptr] {
        assert!(!fx.picks(pn, T, t), "a comment change picks nothing: {t}");
    }
    fx.change(pn, "s/echo two/echo TWO/");
    for t in [hop, ptr] {
        assert!(fx.picks(pn, T, t), "{t}");
    }
    // mu-tool names the lib in a second variable; lambda-tool calls pn_two but never loads the lib.
    assert!(fx.picks(pn, T, "run mu-tool"));
    for t in [
        "run iota-tool",
        r#"run "$REPO_ROOT/.local/bin/lambda-tool""#,
    ] {
        assert!(!fx.picks(pn, T, t), "{t}");
    }
    // A test that uses the pointer's variable itself keeps the line.
    assert!(fx.picks(
        pn,
        T,
        "export PN_LIB=\"$REPO_ROOT/.config/hooks/pn.sh\"\n. \"$PN_LIB\""
    ));
}

/// A changed script nothing sources runs as a command: one function changed in it still picks a test
/// that runs a script which runs it by path (worktree-remove.sh runs worktree.sh, ar-4309; ar-7619).
#[test]
fn a_function_change_in_a_script_run_by_path_not_sourced_still_picks_through_the_one_level_hop() {
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".local/src/tt/tt.sh",
        &["t_go() {", "  echo a", "}", r#""$@""#],
    );
    fx.lib_add(
        ".local/bin/runner",
        &[r#""$HOME/.local/src/tt/tt.sh" "$@""#],
    );
    fx.change(".local/src/tt/tt.sh", "s/echo a/echo A/");
    assert!(fx.picks(
        ".local/src/tt/tt.sh",
        T,
        r#"run "$REPO_ROOT/.local/bin/runner""#
    ));
}

/// #4692 changed forge_marked in origin-repo.sh and picked 218 of 347 unit files (ar-8039). Three
/// causes: a name a script defines is read as one function across every script (two tools' `main`),
/// a word in a trailing comment is read as a call, and a lib 124 files source is followed through
/// every caller of every caller. This is the trailing comment.
#[test]
fn a_trailing_comment_that_names_a_touched_function_is_not_a_call_the_same_word_as_code_is() {
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".local/lib/q.sh",
        &[
            r#". "$D/l.sh""#,
            "q_note() {",
            "  echo hi   # same as l_two",
            "}",
        ],
    );
    fx.lib_add(".local/bin/iota-tool", &[r#". "$D/../lib/q.sh""#, "q_note"]);
    fx.lib_add(
        ".local/lib/u.sh",
        &[r#". "$D/l.sh""#, "u_call() {", "  echo hi && l_two", "}"],
    );
    fx.lib_add(
        ".local/bin/kappa-tool",
        &[r#". "$D/../lib/u.sh""#, "u_call"],
    );
    fx.lib_change("s/echo two/echo TWO/");
    assert_eq!(fx.lib_picks(&["iota-tool", "kappa-tool"]), "kappa-tool");
}

/// ar-8039: two scripts that each define main are two functions; a call in one does not touch the other.
#[test]
fn two_scripts_that_each_define_main_are_two_functions_a_call_in_one_does_not_touch_the_other() {
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".local/bin/lam-tool",
        &[r#". "$D/../lib/l.sh""#, "main() {", "  l_two", "}", "main"],
    );
    fx.lib_add(
        ".local/bin/mu-tool",
        &[
            r#". "$D/../lib/l.sh""#,
            "main() {",
            "  echo plain",
            "}",
            "main",
        ],
    );
    fx.lib_change("s/echo two/echo TWO/");
    assert_eq!(fx.lib_picks(&["lam-tool", "mu-tool"]), "lam-tool");
    assert!(!fx.picks(".local/lib/l.sh", T, "run mu-tool"));
}

/// A lib more than _TEST_PICK_HOT files source is followed to its direct callers only: gamma-tool
/// reaches l_two through m_wrap, one hop further than beta-tool, and the same change with the limit
/// raised picks it (the ar-7129 case above). ar-8039.
#[test]
fn a_lib_many_files_source_is_followed_to_its_direct_callers_a_lib_few_files_source_to_every_depth()
{
    let mut fx = Fx::lib_repo();
    fx.lib_change("s/echo two/echo TWO/");
    fx.hot = 1;
    assert_eq!(fx.lib_picks(&["beta-tool", "gamma-tool"]), "beta-tool");
    fx.hot = 40;
    assert_eq!(
        fx.lib_picks(&["beta-tool", "gamma-tool"]),
        "beta-tool\ngamma-tool"
    );
}

/// ar-8039: a tool lib of a lib many files source reaching a touched function picks that tool's own tests.
#[test]
fn a_tool_lib_of_a_lib_many_files_source_reaching_a_touched_function_picks_that_tools_own_tests() {
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".local/src/my-tool/lib/w.sh",
        &[r#". "$D/../../../lib/l.sh""#, "w_run() {", "  l_two", "}"],
    );
    fx.lib_add(
        ".local/src/my-tool/my-tool",
        &[r#". "$D/lib/w.sh""#, "w_run"],
    );
    fx.lib_change("s/echo two/echo TWO/");
    fx.hot = 1;
    assert!(fx.picks(".local/lib/l.sh", "tests/unit/my_tool/x.bats", "run plain"));
    assert!(
        !fx.picks(
            ".local/lib/l.sh",
            "tests/unit/other_tool/x.bats",
            "run plain"
        ),
        "another tool's tests"
    );
    fx.hot = 40;
    assert!(
        !fx.picks(".local/lib/l.sh", "tests/unit/my_tool/x.bats", "run plain"),
        "a lib few files source is followed by its calls, not by the tool folder"
    );
}

/// nocomment() is hand-rolled: a `#` inside a quote, after a backslash, in `$#` or `${#a[@]}` is not a
/// comment, so the call after it is still a call (ar-8039).
#[test]
fn a_hash_that_is_not_a_comment_start_does_not_hide_the_call_after_it() {
    let mut fx = Fx::lib_repo();
    fx.lib_add(
        ".local/lib/v.sh",
        &[
            r#". "$D/l.sh""#,
            "v_a() {",
            r#"  echo "a # b" && l_two"#,
            "}",
            "v_b() {",
            r"  echo $# ${#x[@]} \# && l_two",
            "}",
            "v_c() {",
            r#"  echo "it's" # l_two"#,
            "}",
        ],
    );
    for (t, f) in [("nu-tool", "v_a"), ("xi-tool", "v_b"), ("omi-tool", "v_c")] {
        fx.lib_add(&format!(".local/bin/{t}"), &[r#". "$D/../lib/v.sh""#, f]);
    }
    fx.lib_change("s/echo two/echo TWO/");
    assert_eq!(
        fx.lib_picks(&["nu-tool", "xi-tool", "omi-tool"]),
        "nu-tool\nxi-tool"
    );
}

/// A word a line only carries as data is no call (ar-9354): a jq program in a single quote, a
/// multi-word string, the names after local or read, the arguments of a hyphenated command, a case
/// label. Under the same words as code (a quote a shell runs, a `$(`, a one-word quote, the code
/// after the closing quote, an arm's body) a call is still a call. Each data word put an edge to
/// `gate` in fleet-dispatch's closure and picked most fleet_dispatch files.
#[test]
fn a_touched_name_carried_as_data_is_not_a_call_the_same_name_as_code_is() {
    let mut fx = Fx::lib_repo();
    // Each body is one function, called by one tool.
    let data = [
        "jq -r '\n  .a | l_two\n' f",
        "jq -c '\n  l_two\n' f",
        r#"echo "then l_two runs""#,
        "local a l_two",
        "read -r l_two",
        "git-thing l_two",
        "case $1 in\n  l_two) echo x ;;\nesac",
    ];
    let code = [
        "bash -c '\n  l_two\n'",
        "flock -w 1 f -c '\n  l_two\n'",
        r#"echo "got $(l_two)""#,
        r#""l_two""#,
        r#"git-thing "$(l_two)""#,
        "jq -r '\n  .a\n' f; l_two",
        "case $1 in\n  go) l_two ;;\nesac",
    ];
    let mut names = vec![];
    for (i, f) in data.iter().chain(code.iter()).enumerate() {
        let (i, p) = (i + 1, if i < data.len() { "d" } else { "c" });
        let t = format!("{p}{i}-tool");
        fx.lib_add(
            &format!(".local/lib/{p}{i}.sh"),
            &[r#". "$D/l.sh""#, &format!("{p}{i}() {{"), f, "}"],
        );
        fx.lib_add(
            &format!(".local/bin/{t}"),
            &[&format!(r#". "$D/../lib/{p}{i}.sh""#), &format!("{p}{i}")],
        );
        names.push(t);
    }
    fx.lib_change("s/echo two/echo TWO/");
    let all: Vec<&str> = names.iter().map(String::as_str).collect();
    let want = names[data.len()..].join("\n");
    assert_eq!(fx.lib_picks(&all), want);
}

/// The shapes the data rules must not swallow: a shell run on a line with a `$(`, a quote reopened as
/// shell code, a `-c` on a continuation line, a call that closes a subshell. Its own case: one more
/// sourcer would make l.sh hot (_TEST_PICK_HOT) and cut the depth the case above needs (ar-9354).
#[test]
fn a_quote_a_shell_runs_or_a_call_that_closes_a_subshell_stays_a_call() {
    let mut fx = Fx::lib_repo();
    let code = [
        "x=$(date); bash -c 'l_two a'",
        "jq -n '\n  .a\n' | bash -c '\n  l_two\n'",
        "flock -w 1 f \\\n  -c '\n  l_two\n'",
        "(\n  cd /tmp\n  l_two)",
    ];
    let mut names = vec![];
    for (i, f) in code.iter().enumerate() {
        let (i, t) = (i + 1, format!("c{}-tool", i + 1));
        fx.lib_add(
            &format!(".local/lib/c{i}.sh"),
            &[r#". "$D/l.sh""#, &format!("c{i}() {{"), f, "}"],
        );
        fx.lib_add(
            &format!(".local/bin/{t}"),
            &[&format!(r#". "$D/../lib/c{i}.sh""#), &format!("c{i}")],
        );
        names.push(t);
    }
    fx.lib_change("s/echo two/echo TWO/");
    let all: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(fx.lib_picks(&all), names.join("\n"));
}

/// The test text is read through code() too (ar-10059): a touched name a test only carries as data (a
/// JSON object in a single quote with no blank, escaped quotes, a heredoc line led by `{"`, a
/// multi-word string) calls nothing; the same name run, in a `$(` inside JSON, as a one-word quote or
/// after a glob case arm (`[nN]*)`, no JSON lead) is still a call. delta-tool sources l.sh and calls
/// nothing, so only the test's own call picks it.
#[test]
fn a_touched_name_in_a_tests_json_or_string_is_no_call_the_same_name_as_code_is() {
    let fx = Fx::lib_repo();
    fx.lib_change("s/echo two/echo TWO/");
    let data = [
        r#"assert_equal "$out" '{"l_two":"","n":1}'"#,
        r#"echo "{\"k\":\"l_two\"}""#,
        r#"  {"name":"l_two","n":1}]},"#,
        r#"echo "then l_two runs""#,
    ];
    for t in data {
        let text = format!("run delta-tool\n{t}");
        assert!(!fx.picks(".local/lib/l.sh", T, &text), "data: {t}");
    }
    let code = [
        "l_two",
        "x=$(l_two)",
        r#""l_two""#,
        r#"echo "{\"k\":\"$(l_two)\"}""#,
        "  [nN]*) l_two ;;",
    ];
    for t in code {
        let text = format!("run delta-tool\n{t}");
        assert!(fx.picks(".local/lib/l.sh", T, &text), "code: {t}");
    }
}

/// A lib in the change that few files source keeps the whole closure, even next to a hot one (ar-8039).
#[test]
fn one_small_lib_among_the_changed_libs_keeps_every_depth() {
    let mut fx = Fx::lib_repo();
    fx.lib_add(".local/lib/z.sh", &["z_one() {", "  echo z", "}"]);
    fx.lib_add(".local/bin/pi-tool", &[r#". "$D/../lib/z.sh""#, "z_one"]);
    fx.edit(".local/lib/l.sh", "s/echo two/echo TWO/");
    fx.edit(".local/lib/z.sh", "s/echo z/echo Z/");
    fx.commit_tracked("change");
    fx.hot = 1;
    assert!(fx.picks(".local/lib/l.sh\n.local/lib/z.sh", T, "run gamma-tool"));
    assert!(
        !fx.picks(".local/lib/l.sh", T, "run gamma-tool"),
        "the hot lib alone is followed to its direct callers"
    );
}

/// A tool whose main is a verb dispatcher: `dd record` reaches cmd_record, `dd status` cmd_status. A
/// change to cmd_record picked every test that names dd, 99 of the 112 fleet_dispatch files (ar-8506).
#[test]
fn a_change_a_dispatcher_verb_reaches_picks_the_tests_that_run_that_verb_not_another() {
    let fx = Fx::disp_repo();
    let verbs = ".local/src/dd/lib/verbs.sh";
    fx.change(verbs, "s/echo rec/echo REC/");
    assert!(fx.picks(verbs, T, "run dd record"));
    assert!(!fx.picks(verbs, T, "run dd status"), "another verb");
    assert!(!fx.picks(verbs, T, "run dd st"), "another verb's alias");
}

/// ar-8506: a run the picker cannot read as a verb stays picked.
#[test]
fn a_run_of_the_tool_the_picker_cannot_read_as_a_verb_stays_picked() {
    let fx = Fx::disp_repo();
    let verbs = ".local/src/dd/lib/verbs.sh";
    fx.change(verbs, "s/echo rec/echo REC/");
    assert!(fx.picks(verbs, T, r#"run dd "$verb""#));
    assert!(fx.picks(verbs, T, "run dd"));
    assert!(fx.picks(verbs, T, "run dd newverb"));
}

/// ar-8506: a change to a function every verb reaches picks every test that runs the tool.
#[test]
fn a_change_to_a_function_every_verb_reaches_picks_every_test_that_runs_the_tool() {
    let mut fx = Fx::disp_repo();
    let verbs = ".local/src/dd/lib/verbs.sh";
    fx.append_lines(verbs, &["shared() {", "  echo s", "}"]);
    fx.edit(verbs, "s/echo rec/shared/; s/echo st$/shared/");
    fx.base = fx.commit("shared");
    fx.change(verbs, "s/echo s$/echo S/");
    assert!(fx.picks(verbs, T, "run dd record"));
    assert!(fx.picks(verbs, T, "run dd status"));
}

/// ar-8506: a test that only sources a guarded tool runs no verb, and one that calls the touched
/// function is picked.
#[test]
fn a_test_that_only_sources_a_guarded_tool_runs_no_verb_one_that_calls_the_touched_function_is_picked(
) {
    let fx = Fx::disp_repo();
    let verbs = ".local/src/dd/lib/verbs.sh";
    fx.change(verbs, "s/echo rec/echo REC/");
    assert!(!fx.picks(verbs, T, r#". "$ROOT/.local/src/dd/dd"; cmd_status"#));
    assert!(fx.picks(verbs, T, r#". "$ROOT/.local/src/dd/dd"; cmd_record"#));
}

/// ar-8506: a helper function that names the tool is read only when the test calls it.
#[test]
fn a_helper_function_that_names_the_tool_is_read_only_when_the_test_calls_it() {
    let fx = Fx::disp_repo();
    let verbs = ".local/src/dd/lib/verbs.sh";
    fx.change(verbs, "s/echo rec/echo REC/");
    fx.write_lines(
        "tests/helper.bash",
        &[
            "setup() {",
            "  :",
            "}",
            "rec_it() {",
            "  dd record",
            "}",
            "st_it() {",
            "  dd status",
            "}",
        ],
    );
    assert!(
        !fx.picks(verbs, T, "load helper\n@test \"a\" {\n  st_it\n}"),
        "st_it runs another verb"
    );
    assert!(fx.picks(verbs, T, "load helper\n@test \"a\" {\n  rec_it\n}"));
}

/// ar-8506: a change that is only a trailing comment on a code line touches nothing; a changed code line does.
#[test]
fn a_change_that_is_only_a_trailing_comment_on_a_code_line_touches_nothing_a_changed_code_line_does(
) {
    let fx = Fx::lib_repo();
    fx.change(".local/lib/l.sh", "s/^  echo two$/  echo two # a note/");
    assert_eq!(fx.lib_picks_all(), "");
    fx.lib_change("s/echo two # a note/echo TWO # a note/");
    assert_eq!(fx.lib_picks(&["beta-tool", "alpha-tool"]), "beta-tool");
}

/// ar-8506: a directory named only in a comment of a loaded helper is not a reference to it; named in
/// code it is.
#[test]
fn a_directory_named_only_in_a_comment_of_a_loaded_helper_is_not_a_reference_named_in_code_it_is() {
    let mut fx = Fx::lib_repo();
    fx.write_lines(
        "tests/unit/yy/common.bash",
        &["# shared by tests/unit/zz/*.bats", "zz_help() { :; }"],
    );
    std::fs::create_dir_all(fx.path("tests/unit/zz")).unwrap();
    fx.base = fx.commit("zz");
    let t = "load common\n@test \"a\" {\n  zz_help\n}";
    let (ch, test) = ("tests/unit/zz/changed.bats", "tests/unit/yy/other.bats");
    assert!(!fx.picks(ch, test, t), "the directory is only in a comment");
    fx.append_lines(
        "tests/unit/yy/common.bash",
        &["zz_dir() { ls tests/unit/zz/; }"],
    );
    assert!(fx.picks(ch, test, t), "named in code");
}

/// agent-queue's entry has no main: a top-level `case` whose one arm lists most verbs and calls "cmd_$v".
/// A change to cmd_move in a lib, and only a comment in the entry, picked no test that ran
/// `agent-queue move` (ar-8506).
#[test]
fn an_entry_with_a_top_level_case_and_a_computed_call_keeps_every_verb_of_that_arm_and_drops_the_other_arms(
) {
    let mut fx = Fx::lib_repo();
    fx.write_lines(
        ".local/src/ee/lib/verbs.sh",
        &[
            "cmd_move() {",
            "  echo mv",
            "}",
            "cmd_list() {",
            "  echo ls",
            "}",
            "cmd_add() {",
            "  echo add",
            "}",
        ],
    );
    fx.write_lines(
        ".local/src/ee/ee",
        &[
            "#!/usr/bin/env bash",
            "# the entry",
            r#". "$D/lib/verbs.sh""#,
            r#"case "${1:-}" in"#,
            r#"  add) shift; cmd_add "$@" ;;"#,
            r#"  list | move) v="$1"; shift; "cmd_$v" "$@" ;;"#,
            "esac",
        ],
    );
    fx.base = fx.commit("ee");
    fx.edit(".local/src/ee/ee", "s/^# the entry$/# the entry, a note/");
    fx.edit(".local/src/ee/lib/verbs.sh", "s/echo mv/echo MV/");
    fx.commit_tracked("change");
    let ch = ".local/src/ee/ee\n.local/src/ee/lib/verbs.sh";
    assert!(fx.picks(ch, T, "run ee move a"));
    assert!(fx.picks(ch, T, "run ee list"));
    assert!(!fx.picks(ch, T, "run ee add"), "another arm");
}

/// fleet-dispatch's entry has its own `case` for a few verbs (run | kick | hosts | record) that sets a
/// bound and falls through to main, whose arm for record calls the touched cmd_record. The entry's arm
/// reaches nothing, so reading each dispatcher alone dropped `fleet-dispatch record`, the run of the
/// test that failed on main (ar-8506).
#[test]
fn a_verb_one_dispatcher_of_the_tool_reaches_stays_picked_though_another_lists_it_and_reaches_nothing(
) {
    let mut fx = Fx::disp_repo();
    fx.write_lines(
        ".local/src/dd/dd",
        &[
            "#!/usr/bin/env bash",
            r#". "$D/lib/core.sh""#,
            r#". "$D/lib/verbs.sh""#,
            r#"case "${1:-}" in"#,
            "  run | record) bound=1 ;;",
            "esac",
            r#"if [ "${BASH_SOURCE[0]}" = "$0" ]; then main "$@"; fi"#,
        ],
    );
    fx.base = fx.commit("entry");
    let verbs = ".local/src/dd/lib/verbs.sh";
    fx.change(verbs, "s/echo rec/echo REC/");
    assert!(fx.picks(verbs, T, "run dd record"));
    assert!(
        !fx.picks(verbs, T, "run dd run"),
        "the entry's arm reaches nothing"
    );
}

/// ar-8506: a comment-only change to the entry does not hide a verb a changed lib reaches through main.
#[test]
fn a_comment_only_change_to_the_entry_does_not_hide_a_verb_a_changed_lib_reaches_through_main() {
    let fx = Fx::disp_repo();
    fx.edit(
        ".local/src/dd/dd",
        r"s/^#!\/usr\/bin\/env bash$/&\n# the entry, a note/",
    );
    fx.change(".local/src/dd/lib/verbs.sh", "s/echo rec/echo REC/");
    let both = ".local/src/dd/dd\n.local/src/dd/lib/verbs.sh";
    assert!(fx.picks(both, T, "run dd record"));
    assert!(!fx.picks(both, T, "run dd status"), "another verb");
    assert!(
        !fx.picks(".local/src/dd/dd", T, "run dd record"),
        "the entry's comment alone picks no run"
    );
}

/// ar-10272: #6056 gave kept.sh a top-level line, so it read whole, and the fleet-bench entry beside it
/// a comment; the entry read as run by no verb and fleet_bench_kpi.bats was not picked. An entry that
/// sources a lib read whole is run by every verb, its own comment or not.
#[test]
fn a_comment_only_change_to_the_entry_does_not_hide_a_lib_it_sources_read_whole() {
    let fx = Fx::disp_repo();
    fx.edit(
        ".local/src/dd/dd",
        r"s/^#!\/usr\/bin\/env bash$/&\n# the entry, a note/",
    );
    fx.change(".local/src/dd/lib/verbs.sh", r#"1i : "${DD_X:=1}""#);
    let both = ".local/src/dd/dd\n.local/src/dd/lib/verbs.sh";
    assert!(fx.picks(both, T, "run dd record"));
    assert!(fx.picks(both, T, "run dd status"), "every verb");
    assert!(
        !fx.picks(both, T, "run other-tool"),
        "a tool that sources no part of it"
    );
}

/// ar-8506: a comment-only change to the entry still picks a test that reads the entry with sed or grep.
#[test]
fn a_comment_only_change_to_the_entry_still_picks_a_test_that_reads_the_entry_with_sed_or_grep() {
    let fx = Fx::disp_repo();
    fx.change(
        ".local/src/dd/dd",
        r"s/^#!\/usr\/bin\/env bash$/&\n# the entry, a note/",
    );
    let dd = ".local/src/dd/dd";
    assert!(fx.picks(dd, T, r#"run grep -c main "$ROOT/.local/src/dd/dd""#));
    assert!(fx.picks(dd, T, r#"run sed -n 1p "$ROOT/.local/src/dd/dd""#));
    assert!(!fx.picks(dd, T, "run dd status"), "a run of a verb");
}

/// ar-8506: an entry arm that rewrites the arguments hides no verb, and a word like --case in an arm
/// is no case.
#[test]
fn an_entry_arm_that_rewrites_the_arguments_hides_no_verb_and_a_word_like_dash_case_in_an_arm_is_no_case(
) {
    let mut fx = Fx::disp_repo();
    fx.edit(
        ".local/src/dd/dd",
        r#"s/^if \[ "\${BASH_SOURCE/case "${1:-}" in kick) set -- record ;; esac\n&/"#,
    );
    fx.commit_tracked("alias");
    fx.base = fx.run(&["rev-parse", "HEAD"]);
    fx.base.retain(|c| !c.is_ascii_whitespace());
    let verbs = ".local/src/dd/lib/verbs.sh";
    fx.change(verbs, "s/echo rec/echo REC/");
    assert!(fx.picks(verbs, T, "run dd kick"));
    assert!(!fx.picks(verbs, T, "run dd status"));
    fx.edit(
        ".local/src/dd/lib/core.sh",
        r"s/^    status | st) cmd_status ;;$/    list) ls .\/case.d --case-x ;;\n&/",
    );
    fx.commit_tracked("flag");
    assert!(!fx.picks(verbs, T, "run dd status"));
    assert!(fx.picks(verbs, T, "run dd record"));
}
