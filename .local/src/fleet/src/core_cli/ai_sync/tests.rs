//! The sync against a scratch home: rulesync and codex are stubs, the splice script the real one.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use agent_core::exec_stub::write_exec;
use fleet_base::json::{self, Value};
use fleet_base::test_util::Scratch;

use super::*;

/// The public checkout this crate is built from: the real splice script is there.
const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");

/// A rulesync stub writing AGENTS.md "rules", an empty opencode.jsonc and a config.toml with one
/// MCP server whose env subtable has its own `type`.
const RULESYNC: &str = "#!/bin/sh
mkdir -p .codex
echo rules > AGENTS.md
echo '{}' > opencode.jsonc
cat > .codex/config.toml <<'T'
[mcp_servers.ctx]
description = \"Docs\"
type = \"stdio\"
command = \"npx\"

[mcp_servers.ctx.env]
type = \"kept: inside env it is the server's own variable\"
T
";

struct Home {
    t: Scratch,
    vars: HashMap<String, String>,
}

impl Home {
    fn new(name: &str) -> Home {
        let t = Scratch::new(name);
        let at = |rel: &str| t.join(rel).to_string_lossy().into_owned();
        let mut vars = HashMap::new();
        for (k, rel) in [
            ("HOME", "home"),
            ("CODEX_HOME", "home/.codex"),
            ("CLAUDE_HOME", "home/.claude"),
            ("GEMINI_HOME", "home/.gemini"),
            ("OPENCODE_HOME", "home/.opencode"),
            ("RULESYNC_ROOT", "rulesync"),
            ("RULESYNC_BIN", "bin/rulesync"),
            ("RULES_CLAUDE_MD", "CLAUDE.md"),
            ("CODEX_HOOKS_SRC", "hooks.json"),
            ("CODEX_OWNED_TOML", "owned.toml"),
            ("CODEX_BIN", "bin/codex"),
        ] {
            vars.insert(k.to_string(), at(rel));
        }
        vars.insert("DOTFILES".into(), REPO.into());
        let h = Home { t, vars };
        h.write("rulesync/.rulesync/rules/overview.md", "# rules\n");
        h.write(
            "owned.toml",
            "# owned\nmodel = \"gpt-owned\"\nproject_doc_fallback_filenames = [\"CLAUDE.md\"]\n",
        );
        h.write("home/hooks/pre.sh", "");
        h.write("home/hooks/guard.py", "");
        h.write(
            "hooks.json",
            r#"{"hooks": {"SessionStart": [{"matcher": "startup", "hooks": [{"type": "command", "command": "bash $HOME/hooks/pre.sh", "timeout": 30}]}],
           "PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "python3 $HOME/hooks/guard.py || true", "timeout": 10}]}]}}"#,
        );
        h.rulesync(RULESYNC);
        fs::create_dir_all(h.p("home/.codex")).unwrap();
        h
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.t.join(rel)
    }

    fn write(&self, rel: &str, body: &str) {
        let f = self.p(rel);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, body).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.p(rel)).unwrap_or_default()
    }

    fn json(&self, rel: &str) -> Value {
        json::parse(&self.read(rel)).unwrap_or_default()
    }

    fn rulesync(&self, body: &str) {
        write_exec(&self.p("bin/rulesync"), body);
    }

    fn codex(&self, rc: i32) {
        write_exec(&self.p("bin/codex"), &format!("#!/bin/sh\nexit {rc}\n"));
    }

    fn set(&mut self, k: &str, v: &str) {
        self.vars.insert(k.into(), v.into());
    }

    fn paths(&self) -> Paths {
        Paths::from(&|k| self.vars.get(k).cloned())
    }

    fn rules(&self) -> Said {
        let mut s = Said::default();
        rules::sync(&self.paths(), false, &mut s);
        s
    }

    fn codex_part(&self) -> Said {
        let mut s = Said::default();
        codex::sync(&self.paths(), &mut s);
        s
    }

    fn opencode(&self) -> Said {
        let mut s = Said::default();
        opencode::sync(&self.paths(), &mut s);
        s
    }

    /// Claude settings whose permissions.deny is `deny`.
    fn deny(&self, deny: &[&str]) {
        let list = Value::Arr(deny.iter().map(|d| Value::Str(d.to_string())).collect());
        let v = Value::obj(vec![("permissions", Value::obj(vec![("deny", list)]))]);
        self.write("home/.claude/settings.json", &v.to_json());
    }
}

fn text(s: &Said) -> String {
    s.lines.iter().map(|(_, l)| format!("{l}\n")).collect()
}

/// A clean run: nothing failed, and its lines on failure.
fn ok(s: Said) -> Said {
    assert!(!s.failed, "failed:\n{}", text(&s));
    s
}

/// `v` with every object's keys sorted, compact: Python's `json.dumps(sort_keys=True)` order.
fn sorted(v: &Value) -> String {
    fn sort(v: &Value) -> Value {
        match v {
            Value::Obj(kv) => {
                let mut kv: Vec<(String, Value)> =
                    kv.iter().map(|(k, x)| (k.clone(), sort(x))).collect();
                kv.sort_by(|a, b| a.0.cmp(&b.0));
                Value::Obj(kv)
            }
            Value::Arr(a) => Value::Arr(a.iter().map(sort).collect()),
            x => x.clone(),
        }
    }
    sort(v).to_json()
}

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.entries().iter().map(|(k, _)| k.clone()).collect();
    k.sort();
    k
}

// -- rules: Codex config.toml

#[test]
fn owned_keys_lead_and_replace_the_humans_copies_their_tables_stay() {
    let h = Home::new("owned");
    h.write(
        "home/.codex/config.toml",
        "personality = \"pragmatic\"\nmodel = \"gpt-5.6-sol\"\n\n[projects.\"/x\"]\ntrust_level = \"trusted\"\nmodel = \"a table's own key, not the top-level one\"\n",
    );
    ok(h.rules());
    let toml = h.read("home/.codex/config.toml");
    let head: Vec<&str> = toml.lines().take(4).collect();
    assert_eq!(
        head,
        [
            "# >>> dotfiles codex owned keys start >>>",
            "model = \"gpt-owned\"",
            "project_doc_fallback_filenames = [\"CLAUDE.md\"]",
            "# <<< dotfiles codex owned keys end <<<"
        ]
    );
    assert_eq!(
        toml.lines()
            .filter(|l| l.starts_with("model = \"gpt-"))
            .count(),
        1
    );
    assert!(toml.contains("\npersonality = \"pragmatic\"\n"));
    assert!(toml.contains("\nmodel = \"a table's own key"));
}

#[test]
fn servers_lose_type_and_description_their_env_keeps_them_and_a_rerun_changes_nothing() {
    let h = Home::new("servers");
    ok(h.rules());
    let first = h.read("home/.codex/config.toml");
    let typed: Vec<&str> = first
        .lines()
        .filter(|l| l.starts_with("type = ") || l.starts_with("description = "))
        .collect();
    assert_eq!(
        typed,
        ["type = \"kept: inside env it is the server's own variable\""]
    );
    assert!(first.ends_with("[analytics]\nenabled = false\n# <<< dotfiles codex managed end <<<\n"));
    ok(h.rules());
    assert_eq!(h.read("home/.codex/config.toml"), first);
}

#[test]
fn a_spread_owned_key_goes_whole_and_an_owned_file_with_no_keys_takes_none() {
    let human =
        "project_doc_fallback_filenames = [\n  \"NOTES.md\",\n]\npersonality = \"pragmatic\"\n";
    let out = rules::merge_config(
        human,
        "model = \"m\"\nproject_doc_fallback_filenames = []\n",
        "",
    );
    assert!(
        !out.contains("NOTES.md") && !out.lines().any(|l| l == "]"),
        "{out}"
    );
    assert_eq!(
        out.lines()
            .filter(|l| *l == "personality = \"pragmatic\"")
            .count(),
        1
    );
    let out = rules::merge_config(human, "# nothing owned\n", "");
    assert!(
        out.contains("\n  \"NOTES.md\",\n]\npersonality = \"pragmatic\"\n"),
        "{out}"
    );
}

#[test]
fn old_managed_tables_and_dead_feature_keys_go_the_humans_features_stay() {
    let human = "a = 1\n\n# >>> dotfiles codex managed start >>>\n[mcp_servers.old]\ncommand = \"x\"\n# <<< dotfiles codex managed end <<<\n[features]\nrmcp_client = true\ncodex_hooks = true\nmine = true\n[mcp_servers.hand]\ncommand = \"y\"\n[analytics]\nenabled = true\n\n\n";
    let out = rules::merge_config(human, "", "[mcp_servers.new]\ncommand = \"n\"\n");
    assert_eq!(
        out,
        "# >>> dotfiles codex owned keys start >>>\n# <<< dotfiles codex owned keys end <<<\n\na = 1\n\n[features]\nmine = true\n\n# >>> dotfiles codex managed start >>>\n[mcp_servers.new]\ncommand = \"n\"\n\n[analytics]\nenabled = false\n# <<< dotfiles codex managed end <<<\n"
    );
}

#[test]
fn a_config_toml_or_owned_file_that_cannot_be_read_fails_and_config_toml_is_left_as_it_is() {
    for bad in ["home/.codex/config.toml", "owned.toml"] {
        let h = Home::new("unreadable");
        h.write("home/.codex/config.toml", "mine = 1\n");
        fs::write(h.p(bad), b"mine = \"\xff\"\n").unwrap();
        let was = fs::read(h.p("home/.codex/config.toml")).unwrap();
        let s = h.rules();
        assert!(s.failed, "{bad}");
        assert!(s.first_err().contains("unreadable"), "{}", text(&s));
        assert_eq!(fs::read(h.p("home/.codex/config.toml")).unwrap(), was);
    }
}

// -- rules: opencode

#[test]
fn opencode_v1_mcp_lands_as_v2_servers_other_keys_stay_and_a_v2_stage_passes() {
    let h = Home::new("opencode-mcp");
    h.rulesync("#!/bin/sh\nmkdir -p .codex\necho rules > AGENTS.md\necho '{\"mcp\": {\"ctx\": {\"type\": \"local\", \"command\": [\"npx\"], \"enabled\": true, \"timeout\": 9000}, \"off\": {\"type\": \"remote\", \"url\": \"https://x\", \"enabled\": false}}}' > opencode.jsonc\n: > .codex/config.toml\n");
    h.write(
        "home/.opencode/opencode.json",
        r#"{"model": "litellm/m", "mcp": {"servers": {"gone": {"type": "local", "command": ["x"]}}}}"#,
    );
    ok(h.rules());
    let v = h.json("home/.opencode/opencode.json");
    assert_eq!(v.str_at("model"), "litellm/m");
    assert_eq!(
        sorted(v.at("mcp")),
        r#"{"servers":{"ctx":{"command":["npx"],"disabled":false,"timeout":{"execution":9000},"type":"local"},"off":{"disabled":true,"type":"remote","url":"https://x"}}}"#
    );
    h.rulesync("#!/bin/sh\nmkdir -p .codex\necho rules > AGENTS.md\necho '{\"mcp\": {\"servers\": {\"ctx\": {\"type\": \"local\", \"command\": [\"npx\"], \"disabled\": false}, \"off\": {\"type\": \"remote\", \"url\": \"https://x\"}}}}' > opencode.jsonc\n: > .codex/config.toml\n");
    ok(h.rules());
    assert_eq!(
        sorted(h.json("home/.opencode/opencode.json").at("mcp")),
        r#"{"servers":{"ctx":{"command":["npx"],"disabled":false,"type":"local"},"off":{"type":"remote","url":"https://x"}}}"#
    );
}

/// OPENCODE_HOME as deployed: a link to a subdirectory of the private checkout, whose root is
/// named apart, so a check that mixes the resolved root with the link path breaks here.
fn opencode_repo(h: &Home, tracked: &str) -> PathBuf {
    use agent_core::git_fixture::git;
    let repo = h.p("private-overlay");
    h.write(
        "private-overlay/.config/opencode/AGENTS.md",
        &format!("{tracked}\n"),
    );
    git(&repo, &["init", "-q"]);
    git(&repo, &["add", ".config/opencode/AGENTS.md"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    std::os::unix::fs::symlink(repo.join(".config/opencode"), h.p("home/.opencode")).unwrap();
    repo
}

#[test]
fn a_regenerated_agents_md_unlike_the_tracked_one_names_the_repo_and_still_syncs() {
    let h = Home::new("dirty");
    let repo = opencode_repo(&h, "old tracked rules");
    let s = ok(h.rules());
    let home = h.p("home/.opencode");
    assert!(
        text(&s).contains(&format!(
            "note: {}/AGENTS.md changed and left {} dirty",
            home.display(),
            repo.display()
        )),
        "{}",
        text(&s)
    );
    assert!(text(&s).contains("agent-land cannot otherwise"));
    // Written through the link, into the tracked file.
    assert_eq!(
        h.read("private-overlay/.config/opencode/AGENTS.md"),
        "rules\n"
    );
    assert!(fs::symlink_metadata(&home)
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn a_regenerated_agents_md_like_the_tracked_one_or_outside_git_stays_quiet() {
    let h = Home::new("clean");
    opencode_repo(&h, "rules");
    assert!(!text(&ok(h.rules())).contains("AGENTS.md changed"));
    let h = Home::new("nogit");
    assert!(!text(&ok(h.rules())).contains("AGENTS.md changed"));
}

#[test]
fn a_linked_agents_md_and_opencode_json_are_written_through_their_links() {
    let h = Home::new("through");
    h.write("private/AGENTS.md", "old\n");
    h.write("private/opencode.json", r#"{"model": "m"}"#);
    fs::create_dir_all(h.p("home/.opencode")).unwrap();
    for f in ["AGENTS.md", "opencode.json"] {
        std::os::unix::fs::symlink(
            h.p(&format!("private/{f}")),
            h.p(&format!("home/.opencode/{f}")),
        )
        .unwrap();
    }
    ok(h.rules());
    assert_eq!(h.read("private/AGENTS.md"), "rules\n");
    assert_eq!(h.json("private/opencode.json").str_at("model"), "m");
    assert!(fs::symlink_metadata(h.p("home/.opencode/opencode.json"))
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn an_autopull_run_leaves_opencodes_linked_files_to_the_pull_and_the_checkout_clean() {
    use agent_core::git_fixture::git;
    let h = Home::new("auto-linked");
    let repo = opencode_repo(&h, "tracked rules");
    let mut s = Said::default();
    rules::sync(&h.paths(), true, &mut s);
    let s = ok(s);
    assert_eq!(
        h.read("private-overlay/.config/opencode/AGENTS.md"),
        "tracked rules\n"
    );
    assert!(!repo.join(".config/opencode/opencode.json").exists());
    assert!(text(&s).contains("came with the private checkout's pull"));
    git(&repo, &["diff", "--exit-code"]);
    assert_eq!(h.read("home/.codex/AGENTS.md"), "rules\n");
}

// -- rules: codex's config.toml

#[test]
fn the_codex_config_is_written_for_its_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new("private-config");
    ok(h.rules());
    let m = fs::metadata(h.p("home/.codex/config.toml")).unwrap();
    assert_eq!(m.permissions().mode() & 0o777, 0o600);
}

// -- modes

#[test]
fn a_file_that_can_hold_a_token_is_owner_only_whether_it_was_there_or_is_new() {
    use std::os::unix::fs::PermissionsExt;
    let files = [
        "home/.codex/config.toml",
        "home/.codex/hooks.json",
        "home/.gemini/config/mcp_config.json",
        "home/.gemini/config/skills.json",
        "home/.gemini/antigravity-cli/settings.json",
        "home/.opencode/opencode.json",
    ];
    // The mode each file has before the sync; None is no file.
    for before in [Some(0o600), Some(0o644), None] {
        let was = before.map_or("no file".into(), |m| format!("{m:o}"));
        let h = Home::new("modes");
        h.write(
            "rulesync/.rulesync/mcp.json",
            r#"{"mcpServers": {"web": {"url": "https://x/mcp", "headers": {"A": "token"}}}}"#,
        );
        h.deny(&["Bash(rm:*)"]);
        if let Some(mode) = before {
            for f in files {
                h.write(f, if f.ends_with(".toml") { "" } else { "{}" });
                fs::set_permissions(h.p(f), fs::Permissions::from_mode(mode)).unwrap();
            }
        }
        ok(h.rules());
        h.codex_part();
        for f in files {
            assert!(!["", "{}"].contains(&h.read(f).as_str()), "{f} not written");
            let mode = fs::metadata(h.p(f)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{f} is {mode:o}, before: {was}");
        }
    }
}

// -- rules: agy

#[test]
fn agy_takes_the_shared_servers_in_its_shape_beside_the_humans_and_a_dropped_one_goes() {
    let h = Home::new("agy-mcp");
    h.write(
        "rulesync/.rulesync/mcp.json",
        r#"{"mcpServers": {
  "ctx": {"description": "Docs", "type": "stdio", "command": "npx", "args": ["-y", "c7"], "env": {}},
  "web": {"type": "http", "url": "https://x/mcp", "headers": {"A": "b"}},
  "old": {"type": "stdio", "command": "old-mcp"}}}"#,
    );
    h.write(
        "home/.gemini/config/mcp_config.json",
        r#"{"mcpServers": {"unityMCP": {"serverUrl": "http://localhost:8080/mcp", "disabled": false}}}"#,
    );
    ok(h.rules());
    assert_eq!(
        sorted(&h.json("home/.gemini/config/mcp_config.json")),
        r#"{"mcpServers":{"ctx":{"args":["-y","c7"],"command":"npx","disabled":false},"old":{"command":"old-mcp","disabled":false},"unityMCP":{"disabled":false,"serverUrl":"http://localhost:8080/mcp"},"web":{"disabled":false,"headers":{"A":"b"},"serverUrl":"https://x/mcp"}}}"#
    );
    assert_eq!(
        h.read("home/.gemini/config/mcp_config.managed"),
        "ctx\nold\nweb\n"
    );
    h.write(
        "rulesync/.rulesync/mcp.json",
        r#"{"mcpServers": {"ctx": {"command": "npx"}, "web": {"url": "https://x/mcp"}}}"#,
    );
    ok(h.rules());
    assert_eq!(
        keys(
            h.json("home/.gemini/config/mcp_config.json")
                .at("mcpServers")
        ),
        ["ctx", "unityMCP", "web"]
    );
}

#[test]
fn agy_stops_on_a_managed_list_it_cannot_read_and_takes_a_missing_one_as_empty() {
    let h = Home::new("agy-managed");
    let config = "home/.gemini/config/mcp_config.json";
    let managed = "home/.gemini/config/mcp_config.managed";
    let before = r#"{"mcpServers": {"mine": {"command": "x", "disabled": false}}}"#;
    h.write(config, before);
    h.write(
        "rulesync/.rulesync/mcp.json",
        r#"{"mcpServers": {"ctx": {"command": "npx"}}}"#,
    );
    // A directory, not a mode: root reads past a mode.
    fs::create_dir(h.p(managed)).unwrap();
    let s = h.rules();
    assert!(s.failed);
    assert!(
        s.first_err().contains("mcp_config.managed: unreadable"),
        "{}",
        text(&s)
    );
    assert_eq!(h.read(config), before);
    fs::remove_dir(h.p(managed)).unwrap();
    ok(h.rules());
    assert_eq!(keys(h.json(config).at("mcpServers")), ["ctx", "mine"]);
    assert_eq!(h.read(managed), "ctx\n");
}

#[test]
fn agy_with_no_shared_mcp_json_keeps_its_file_as_it_was() {
    let h = Home::new("agy-none");
    let before = r#"{"mcpServers": {"mine": {"command": "x", "disabled": false}}}"#;
    h.write("home/.gemini/config/mcp_config.json", before);
    ok(h.rules());
    assert_eq!(h.read("home/.gemini/config/mcp_config.json"), before);
}

#[test]
fn agy_leaves_out_a_server_with_no_url_or_command_and_the_rest_syncs() {
    let h = Home::new("agy-odd");
    h.write(
        "rulesync/.rulesync/mcp.json",
        r#"{"mcpServers": {"odd": {"type": "sse"}, "ctx": {"command": "npx"}}}"#,
    );
    let s = ok(h.rules());
    assert!(text(&s).contains("MCP server odd has no url or command"));
    assert_eq!(
        keys(
            h.json("home/.gemini/config/mcp_config.json")
                .at("mcpServers")
        ),
        ["ctx"]
    );
    assert!(h.p("home/.opencode/opencode.json").is_file());
}

#[test]
fn agy_gets_the_shared_rules_as_an_always_on_rule() {
    let h = Home::new("agy-rules");
    ok(h.rules());
    assert_eq!(
        h.read("home/.gemini/config/rules/fleet.md"),
        "---\ntrigger: always_on\n---\n\nrules\n"
    );
}

#[test]
fn agy_skills_json_names_the_corpus_once_and_keeps_the_humans_entries() {
    let h = Home::new("agy-skills");
    h.write(
        "home/.gemini/config/skills.json",
        r#"{"entries": [{"path": "~/mine"}], "inherits": [{"path": "/x.json"}]}"#,
    );
    ok(h.rules());
    ok(h.rules());
    let corpus = h.p("home/.claude/skills");
    assert_eq!(
        h.json("home/.gemini/config/skills.json").to_json(),
        format!(
            r#"{{"entries":[{{"path":"~/mine"}},{{"path":"{}"}}],"inherits":[{{"path":"/x.json"}}]}}"#,
            corpus.display()
        )
    );
}

#[test]
fn agy_skills_json_that_is_not_json_fails_and_is_left_as_it_is() {
    let h = Home::new("agy-skills-bad");
    h.write("home/.gemini/config/skills.json", "not json");
    let s = h.rules();
    assert!(s.failed);
    assert!(text(&s).contains("fix it by hand"));
    assert_eq!(h.read("home/.gemini/config/skills.json"), "not json");
    // The rest still synced.
    assert_eq!(h.read("home/.codex/AGENTS.md"), "rules\n");
}

#[test]
fn agy_settings_take_claudes_bash_denies_and_the_credentials_and_keep_the_humans() {
    let h = Home::new("agy-deny");
    h.write(
        "home/.gemini/antigravity-cli/settings.json",
        r#"{"trustedWorkspaces": ["/w"], "permissions": {"ask": ["command(x)"], "deny": ["command(mine)"]}}"#,
    );
    h.deny(&[
        "Bash(sudo *)",
        "Bash(git push --force*)",
        "Bash(curl * | sh)",
        "Read(**/.env)",
    ]);
    ok(h.rules());
    let s = ok(h.rules());
    let v = h.json("home/.gemini/antigravity-cli/settings.json");
    assert_eq!(v.at("trustedWorkspaces").to_json(), r#"["/w"]"#);
    assert_eq!(
        v.dig(&["permissions", "ask"]).to_json(),
        r#"["command(x)"]"#
    );
    let deny: Vec<&str> = v
        .dig(&["permissions", "deny"])
        .items()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let commands: Vec<&str> = deny
        .iter()
        .copied()
        .filter(|d| d.starts_with("command("))
        .collect();
    assert_eq!(
        commands,
        [
            "command(git push --force)",
            "command(mine)",
            "command(sudo)"
        ]
    );
    assert!(deny.contains(&format!("write_file({}/.ssh)", h.p("home").display()).as_str()));
    assert!(!deny.iter().any(|d| d.contains(".env")));
    assert!(text(&s).contains(&format!("({} deny rules)", deny.len())));
}

#[test]
fn agy_settings_that_are_not_json_stay_and_the_sync_still_finishes() {
    let h = Home::new("agy-deny-bad");
    h.write("home/.gemini/antigravity-cli/settings.json", "not json");
    let s = ok(h.rules());
    assert_eq!(
        h.read("home/.gemini/antigravity-cli/settings.json"),
        "not json"
    );
    assert!(text(&s).contains("(not written deny rules)"));
}

// -- rules: the run's own guards

#[test]
fn no_rulesync_fails_a_hand_run_and_is_one_line_in_an_autopull_one() {
    let mut h = Home::new("no-rulesync");
    let gone = h.p("bin/none").to_string_lossy().into_owned();
    h.set("RULESYNC_BIN", &gone);
    h.set("HOME", &h.p("empty").to_string_lossy());
    if fleet_base::which("rulesync").is_some() {
        return; // a host with rulesync on PATH cannot show this
    }
    assert!(h.rules().failed);
    let mut s = Said::default();
    rules::sync(&h.paths(), true, &mut s);
    assert!(!s.failed, "{}", text(&s));
    assert!(text(&s).contains("no rulesync on this host"));
}

#[test]
fn an_absent_rulesync_source_is_skipped_and_a_linked_one_is_staged_through_its_links() {
    let mut h = Home::new("source");
    h.set("RULESYNC_ROOT", &h.p("nowhere").to_string_lossy());
    let s = ok(h.rules());
    assert!(text(&s).contains("absent - skipping"));
    assert!(!h.p("home/.codex/AGENTS.md").exists());
    // A stow --no-folding root: each file a relative link into another tree.
    h.write("private/rules/overview.md", "# linked rules\n");
    fs::create_dir_all(h.p("linked/.rulesync/rules")).unwrap();
    std::os::unix::fs::symlink(
        "../../../private/rules/overview.md",
        h.p("linked/.rulesync/rules/overview.md"),
    )
    .unwrap();
    h.set("RULESYNC_ROOT", &h.p("linked").to_string_lossy());
    h.rulesync("#!/bin/sh\nmkdir -p .codex\ncp .rulesync/rules/overview.md AGENTS.md\necho '{}' > opencode.jsonc\n: > .codex/config.toml\n");
    ok(h.rules());
    assert_eq!(h.read("home/.codex/AGENTS.md"), "# linked rules\n");
}

#[test]
fn an_empty_staged_overview_fails_before_anything_is_written() {
    let h = Home::new("empty-overview");
    h.write("rulesync/.rulesync/rules/overview.md", "");
    let s = h.rules();
    assert!(s.failed);
    assert!(s.first_err().contains("missing or empty"));
    assert!(!h.p("home/.codex/AGENTS.md").exists());
}

#[test]
fn the_page_quotes_the_first_failure_and_not_an_earlier_note() {
    let mut s = Said::default();
    s.err("note: rulesync emitted no Gemini output");
    s.fail("could not write x: denied");
    s.fail("a later failure");
    assert_eq!(s.first_err(), "could not write x: denied");
}

// -- codex: skills, hooks, rules

fn skills(h: &Home) {
    for s in ["alpha", "beta"] {
        h.write(
            &format!("home/.claude/skills/{s}/SKILL.md"),
            &format!("---\nname: {s}\n---\n"),
        );
    }
    fs::create_dir_all(h.p("home/.claude/skills/notaskill")).unwrap();
    fs::create_dir_all(h.p("home/.codex/skills/.system")).unwrap();
}

#[test]
fn skills_get_one_link_each_stale_ones_ours_are_pruned_and_codexs_and_foreign_ones_stay() {
    let h = Home::new("skills");
    skills(&h);
    let dst = h.p("home/.codex/skills");
    let src = h.p("home/.claude/skills");
    let link = |to: &Path, name: &str| std::os::unix::fs::symlink(to, dst.join(name)).unwrap();
    link(&h.p("dots/.config/codex/skills/old-copy"), "old-copy");
    link(&src.join("gone"), "gone");
    link(Path::new("/elsewhere/theirs"), "theirs");
    fs::create_dir_all(dst.join("beta")).unwrap();
    let s = h.codex_part();
    let line = format!("  Codex skills: 1 linked from {}, 2 pruned", src.display());
    assert!(text(&s).lines().any(|l| l == line), "{}", text(&s));
    assert_eq!(fs::read_link(dst.join("alpha")).unwrap(), src.join("alpha"));
    assert!(!fs::symlink_metadata(dst.join("beta"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(!dst.join("notaskill").exists());
    for gone in ["old-copy", "gone"] {
        assert!(fs::symlink_metadata(dst.join(gone)).is_err(), "{gone}");
    }
    assert!(fs::symlink_metadata(dst.join("theirs")).is_ok() && dst.join(".system").is_dir());
    let s = h.codex_part();
    let line = format!("  Codex skills: 1 linked from {}, 0 pruned", src.display());
    assert!(text(&s).lines().any(|l| l == line), "{}", text(&s));
}

#[test]
fn hooks_are_rendered_with_home_filled_in() {
    let h = Home::new("hooks");
    let s = h.codex_part();
    let home = h.p("home");
    let v = h.json("home/.codex/hooks.json");
    let commands: Vec<String> = v
        .at("hooks")
        .entries()
        .iter()
        .flat_map(|(_, g)| g.items())
        .flat_map(|g| g.at("hooks").items())
        .map(|x| x.str_at("command").to_string())
        .collect();
    assert_eq!(
        commands,
        [
            format!("bash {}/hooks/pre.sh", home.display()),
            format!("python3 {}/hooks/guard.py || true", home.display())
        ]
    );
    assert!(text(&s).contains("hooks.json (PreToolUse, SessionStart)"));
}

#[test]
fn a_hook_naming_a_missing_script_fails_and_leaves_the_old_hooks_json() {
    let h = Home::new("hooks-missing");
    h.write("home/.codex/hooks.json", r#"{"old": true}"#);
    fs::remove_file(h.p("home/hooks/guard.py")).unwrap();
    let s = h.codex_part();
    assert!(s.failed);
    assert!(text(&s).contains(&format!("  {}/hooks/guard.py", h.p("home").display())));
    assert_eq!(h.read("home/.codex/hooks.json"), r#"{"old": true}"#);
}

#[test]
fn a_hook_commands_scripts_are_each_run_from_its_first_slash_to_its_last_extension() {
    assert_eq!(codex::scripts("bash /a/b.sh x"), ["/a/b.sh"]);
    assert_eq!(codex::scripts("python3 /x/g.py || true"), ["/x/g.py"]);
    assert_eq!(
        codex::scripts("env A=/x.sh.d/run.py.sh"),
        ["/x.sh.d/run.py.sh"]
    );
    assert!(codex::scripts("/usr/bin/sessions stop").is_empty());
    assert!(codex::scripts("x /.sh").is_empty());
}

#[test]
fn rules_forbid_each_whole_word_deny_narrow_a_glued_glob_and_skip_the_rest() {
    let h = Home::new("rules");
    h.codex(0);
    h.deny(&[
        "Bash(git push --force*)",
        "Bash(git push --force-with-lease*)",
        "Bash(sudo *)",
        "Bash(git push -f*)",
        "Bash(curl * | sh)",
        "Bash(rm -rf ~)",
        "Bash(rm -rf /*)",
        "Bash(mkfs.* *)",
        "Read(./.env)",
        "Bash(sudo:*)",
    ]);
    let s = ok(h.codex_part());
    let f = h.p("home/.codex/rules/claude-deny.rules");
    assert!(text(&s).contains(&format!(
        "  Codex rules: {} (4 forbidden, 3 narrowed, 5 skipped;",
        f.display()
    )));
    assert!(!fs::symlink_metadata(&f).unwrap().file_type().is_symlink());
    let body = h.read("home/.codex/rules/claude-deny.rules");
    for p in [
        r#"["git","push","--force"]"#,
        r#"["git","push","--force-with-lease"]"#,
        r#"["git","push","-f"]"#,
        r#"["sudo"]"#,
    ] {
        assert!(
            body.contains(&format!("prefix_rule(pattern={p}, decision=\"forbidden\"")),
            "{p}"
        );
    }
    assert!(!body.contains("Read(") && !body.contains(r#""/""#));
    for l in [
        "# narrowed: Bash(git push --force*) is forbidden only as git push --force; a longer word passes",
        "# skipped: Bash(curl * | sh) is not a whole-word prefix",
        "# skipped: Bash(rm -rf ~) is not a whole-word prefix",
        "# skipped: Bash(rm -rf /*) is not a whole-word prefix",
        "# skipped: Bash(mkfs.* *) is not a whole-word prefix",
    ] {
        assert!(body.lines().any(|x| x == l), "{l}");
    }
    assert!(!body
        .lines()
        .any(|l| l.starts_with('#') && l.contains("Bash(sudo *)")));
}

#[test]
fn deny_rules_list_skips_then_narrowings_then_one_rule_per_pattern_sorted() {
    let deny: Vec<Value> = ["Bash(sudo *)", "Bash(sudo*)", "Bash(a | b)", "Bash(git x*)"]
        .iter()
        .map(|d| Value::Str(d.to_string()))
        .collect();
    let rules = codex::deny_rules(&deny);
    assert_eq!(
        rules[0],
        "# skipped: Bash(a | b) is not a whole-word prefix"
    );
    assert!(rules[1].starts_with("# narrowed: Bash(sudo*)"));
    assert!(rules[2].starts_with("# narrowed: Bash(git x*)"));
    assert_eq!(
        rules[3..],
        [
            r#"prefix_rule(pattern=["git","x"], decision="forbidden", justification="Claude denies Bash(git x*) in ~/.claude/settings.json")"#,
            r#"prefix_rule(pattern=["sudo"], decision="forbidden", justification="Claude denies Bash(sudo *) in ~/.claude/settings.json")"#,
        ]
    );
}

#[test]
fn with_no_codex_to_check_them_no_rules_file_is_written() {
    let mut h = Home::new("rules-nocodex");
    h.set("CODEX_BIN", "/nonexistent/codex");
    h.deny(&["Bash(sudo *)"]);
    let s = ok(h.codex_part());
    assert!(text(&s).contains("no /nonexistent/codex to check them with, not written"));
    assert!(!h.p("home/.codex/rules/claude-deny.rules").exists());
}

#[test]
fn rules_codex_rejects_leave_the_old_file_and_an_accepting_codex_replaces_it() {
    let h = Home::new("rules-reject");
    h.write("home/.codex/rules/claude-deny.rules", "# old\n");
    h.codex(1);
    h.deny(&["Bash(sudo *)"]);
    let s = h.codex_part();
    assert!(s.failed);
    assert!(text(&s).contains("execpolicy rejects the rendered rules"));
    assert_eq!(h.read("home/.codex/rules/claude-deny.rules"), "# old\n");
    assert!(!h.p("home/.codex/rules/claude-deny.rules.tmp").exists());
    h.codex(0);
    ok(h.codex_part());
    let body = h.read("home/.codex/rules/claude-deny.rules");
    assert_eq!(
        body.lines()
            .filter(|l| l.starts_with("prefix_rule"))
            .count(),
        1
    );
}

// -- opencode: the agents and commands mirror

/// ~/.claude as stow deploys it: each agent and command a link into one of two trees.
fn claude_links(h: &Home) {
    h.write(
        "pub/agents/pub.md",
        "---\nname: pub\ndescription: Public one\ntools: Read\n---\nbody pub\n",
    );
    h.write(
        "priv/agents/priv.md",
        "---\ndescription: Private one\n---\nbody priv\n",
    );
    h.write(
        "priv/commands/remember.md",
        "---\ndescription: Remember\n---\nremember body\n",
    );
    for (to, at) in [
        ("pub/agents/pub.md", "home/.claude/agents/pub.md"),
        ("priv/agents/priv.md", "home/.claude/agents/priv.md"),
        (
            "priv/commands/remember.md",
            "home/.claude/commands/remember.md",
        ),
    ] {
        fs::create_dir_all(h.p(at).parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(h.p(to), h.p(at)).unwrap();
    }
}

#[test]
fn public_and_private_agents_and_commands_both_land() {
    let h = Home::new("oc-both");
    claude_links(&h);
    let s = ok(h.opencode());
    assert!(text(&s).contains("2 agents, 1 commands"));
    assert_eq!(
        h.read("home/.opencode/agents/priv.md"),
        "---\ndescription: Private one\nmode: subagent\n---\n\nbody priv\n"
    );
    assert_eq!(
        h.read("home/.opencode/agents/pub.md"),
        "---\ndescription: Public one\nmode: subagent\n---\n\nbody pub\n"
    );
    assert_eq!(
        h.read("home/.opencode/commands/remember.md"),
        "---\ndescription: Remember\n---\n\nremember body\n"
    );
}

#[test]
fn a_command_dir_stow_folded_into_a_link_is_mirrored_its_path_kept() {
    let h = Home::new("oc-folded");
    claude_links(&h);
    h.write(
        "pub/commands/ns/foo.md",
        "---\ndescription: Foo\n---\nfoo body\n",
    );
    std::os::unix::fs::symlink(h.p("pub/commands/ns"), h.p("home/.claude/commands/ns")).unwrap();
    ok(h.opencode());
    assert!(h.p("home/.opencode/commands/ns/foo.md").is_file());
}

#[test]
fn no_agents_or_commands_fails_and_leaves_the_mirror() {
    let h = Home::new("oc-none");
    claude_links(&h);
    ok(h.opencode());
    for f in ["agents/pub.md", "agents/priv.md", "commands/remember.md"] {
        fs::remove_file(h.p(&format!("home/.claude/{f}"))).unwrap();
    }
    let s = h.opencode();
    assert!(s.failed && text(&s).contains("has stow run?"));
    assert!(h.p("home/.opencode/agents/priv.md").is_file());
}

#[test]
fn a_broken_link_fails_before_anything_is_deleted() {
    let h = Home::new("oc-broken");
    claude_links(&h);
    ok(h.opencode());
    fs::remove_file(h.p("priv/agents/priv.md")).unwrap();
    let s = h.opencode();
    assert!(s.failed && text(&s).contains("Broken links"));
    assert!(h.p("home/.opencode/agents/priv.md").is_file());
}

#[test]
fn a_rerun_drops_the_copy_of_a_removed_source_and_never_opencodes_own() {
    let h = Home::new("oc-rerun");
    claude_links(&h);
    h.write("home/.opencode/agents/native.md", "mine\n");
    ok(h.opencode());
    fs::remove_file(h.p("home/.claude/agents/pub.md")).unwrap();
    ok(h.opencode());
    assert!(!h.p("home/.opencode/agents/pub.md").exists());
    assert_eq!(h.read("home/.opencode/agents/native.md"), "mine\n");
}

#[test]
fn frontmatter_splits_at_its_closing_line_and_bad_yaml_keeps_the_whole_text() {
    let (fm, body) = opencode::split_frontmatter("---\ndescription: d\n---\nbody\n");
    assert!(fm.is_some());
    assert_eq!(body, "body\n");
    let (fm, body) = opencode::split_frontmatter("no frontmatter\n");
    assert!(fm.is_none() && body == "no frontmatter\n");
    let bad = "---\n: [\n---\nbody\n";
    let (fm, body) = opencode::split_frontmatter(bad);
    assert!(fm.is_none() && body == bad);
}

#[test]
fn a_description_yaml_must_quote_stays_one_value() {
    let h = Home::new("oc-quote");
    h.write(
        "home/.claude/agents/q.md",
        "---\ndescription: \"Use for: a, b # c\"\n---\nq\n",
    );
    ok(h.opencode());
    let out = h.read("home/.opencode/agents/q.md");
    let (fm, _) = opencode::split_frontmatter(&out);
    let fm = fm.unwrap();
    assert_eq!(
        fm.get(&yaml_rust2::Yaml::String("description".into()))
            .and_then(|y| y.as_str()),
        Some("Use for: a, b # c")
    );
}

// -- the autopull trigger

#[test]
fn the_fingerprint_moves_with_an_input_and_if_changed_runs_once_per_change() {
    let h = Home::new("stamp");
    claude_links(&h);
    let p = h.paths();
    let a = fingerprint(&p);
    assert_eq!(a, fingerprint(&p));
    h.write("rulesync/.rulesync/rules/overview.md", "# changed\n");
    assert_ne!(a, fingerprint(&p));
    let stamp = h.p("cache/ai-sync.stamp");
    // Only Codex has a home here: the autopull run writes no other tool's files, nor its home.
    let said = if_changed(&p, &stamp).expect("a first run syncs");
    assert!(!said.failed, "{}", text(&said));
    assert!(h.p("home/.codex/AGENTS.md").is_file());
    assert!(!h.p("home/.opencode").exists());
    assert!(!h.p("home/.gemini").exists());
    assert!(text(&said).contains("OpenCode: skipped (no "));
    assert!(said.ran);
    assert!(if_changed(&p, &stamp).is_none());
    h.deny(&["Bash(sudo *)"]);
    assert!(if_changed(&p, &stamp).is_some());
}

#[test]
fn an_autopull_run_with_no_tool_home_runs_no_part_and_says_nothing() {
    let h = Home::new("no-homes");
    fs::remove_dir_all(h.p("home/.codex")).unwrap();
    let s = sync(&h.paths(), true);
    assert!(!s.ran && !s.failed && s.lines.is_empty(), "{}", text(&s));
    assert!(!h.p("home/.codex").exists());
}

#[test]
fn a_bad_call_is_the_usage_error() {
    assert_eq!(run(&[]), fleet_base::EX_USAGE);
    assert_eq!(run(&["nope".to_string()]), fleet_base::EX_USAGE);
}
