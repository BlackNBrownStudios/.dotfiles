//! judge-eval's reads, ported from its bash entry (`.local/src/judge-eval/judge-eval`): the runner
//! confs a lane is read from, where a lane's calls are made (its lease) and this machine's calls of
//! some lanes, and each lane's prompt files with their includes in place and their sha. `prompts`
//! prints what each lane is told and held to; the scoring verbs stay bash until they move.
//! The standard, each lane's truth and the formulas: ~/.local/src/docs/judges.md.

pub mod cli;
mod prompts;

use fleet_base::ere::Ere;
use crate::hosts::lease_holder;
use fleet_base::json::Value;
use agent_core::conf::{Assigned, Conf};
use agent_core::pick::graph::find;
use std::path::{Path, PathBuf};

pub const TOOL: &str = "judge-eval";

/// How deep `{{> path}}` includes nest before a file is refused as a cycle (prompt-render.sh's
/// PROMPT_INCLUDE_DEPTH, which agentctl-run renders with: the same file must expand the same here).
const INCLUDE_DEPTH: usize = 8; // mechanism: prompt-render.sh's limit, so both read one file alike

/// The runner confs: AGENTCTL_CONF_DIR, else ~/.config/agentctl/agents. A conf is read as it is
/// sourced (agent_core::conf), a later line winning.
pub(crate) struct Confs {
    dir: PathBuf,
    home: String,
}

impl Confs {
    pub fn from_env() -> Confs {
        let home = agent_core::session::home();
        let set = fleet_base::var("AGENTCTL_CONF_DIR");
        let dir = if set.is_empty() {
            home.join(".config/agentctl/agents")
        } else {
            PathBuf::from(set)
        };
        Confs {
            dir,
            home: home.to_string_lossy().into_owned(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn path(&self, lane: &str) -> PathBuf {
        self.dir.join(format!("{lane}.conf"))
    }

    /// A conf of this name exists (`[ -f ]`).
    pub fn has(&self, lane: &str) -> bool {
        self.path(lane).is_file()
    }

    /// One variable of a lane's conf as sourcing it sets it, a `$NAME` the conf does not set filled
    /// from the environment; empty when unset or there is no conf. Err names a conf that does not
    /// read, or that only a shell can evaluate (the value, or a command that may set any key), so no
    /// lane is read by a value it does not have.
    pub fn var(&self, lane: &str, key: &str) -> Result<String, String> {
        let refuse = |why: String| Err(format!("{key} in {lane}.conf cannot be read: {why}"));
        let conf = match self.text(lane) {
            Ok(text) => self.read(&text),
            Err(e) => return refuse(e.to_string()),
        };
        if let Some(line) = conf.command {
            return refuse(format!(
                "line {line} is a command, which only a shell can run"
            ));
        }
        match conf.set.into_iter().rev().find(|a| a.key == key) {
            Some(Assigned {
                unread: Some(why), ..
            }) => refuse(why),
            set => Ok(set.map(|a| a.value).unwrap_or_default()),
        }
    }

    /// Whether a lane's conf sets `key` to more than nothing, a value that does not read included. In a
    /// conf that holds a command any line may be the one that sets it, so one that assigns it in any
    /// form, or sources a file that may, counts: `var` then refuses it. Any other command does not.
    pub fn sets(&self, lane: &str, key: &str) -> bool {
        let Ok(text) = self.text(lane) else {
            return true;
        };
        let conf = self.read(&text);
        if conf.command.is_some() {
            let value = r#"([^[:space:];"']|"([^"]|$)|'([^']|$))"#; // more than an empty quote
            let sets = Ere::new(&format!("(^|[^A-Za-z0-9_]){key}[+:]?={value}"));
            let sources = Ere::new("(^|[;&|{(]|then|else|do)[[:space:]]*([.]|source)[[:space:]]");
            let mut code = text.lines().filter(|l| !l.trim_start().starts_with('#'));
            return code.any(|l| sets.is_match(l) || sources.is_match(l));
        }
        let last = conf.set.iter().rev().find(|a| a.key == key);
        last.is_some_and(|a| a.unread.is_some() || !a.value.is_empty())
    }

    /// A lane's conf as it stands; empty when there is none.
    fn text(&self, lane: &str) -> std::io::Result<String> {
        match std::fs::read(self.path(lane)) {
            Ok(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e),
        }
    }

    fn read(&self, text: &str) -> Conf {
        let known = |n: &str| match n {
            "HOME" => Some(self.home.clone()),
            _ => std::env::var(n).ok(),
        };
        agent_core::conf::read(text, &known)
    }

    /// The confs' lane names in the shell's glob order.
    pub fn lanes(&self) -> Vec<String> {
        let mut out: Vec<String> = std::fs::read_dir(&self.dir)
            .map(|d| {
                d.flatten()
                    .filter(|e| e.path().is_file())
                    .filter_map(|e| {
                        e.file_name()
                            .to_str()
                            .and_then(|n| n.strip_suffix(".conf"))
                            .filter(|n| !n.is_empty())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by(|a, b| fleet_base::ere::collate(&format!("{a}.conf"), &format!("{b}.conf")));
        out
    }

    /// The PROMPT files of a lane's conf, colon-separated, as `IFS=: read -a` splits them.
    pub fn prompt_files(&self, lane: &str) -> Result<Vec<String>, String> {
        Ok(colon_list(&self.var(lane, "PROMPT")?))
    }
}

/// A colon list as `IFS=: read -ra` splits it: its first line, an empty field kept but a trailing one dropped.
pub(crate) fn colon_list(s: &str) -> Vec<String> {
    let line = s.lines().next().unwrap_or("");
    let mut out: Vec<String> = line.split(':').map(str::to_string).collect();
    if out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out
}

/// The lease a lane's calls are made under; None when every machine makes its own. A KIND=call
/// lane runs inline wherever its CALLER runs (QUEUE.md, "Scope is content"), so the caller's conf
/// decides, and a caller with no conf (agent-ask, a script on every machine) makes it every-node;
/// any other lane is its own SCOPE, singleton when unset as agentctl reads it, under LEASE (fleet).
pub(crate) fn lane_lease(confs: &Confs, lane: &str) -> Result<Option<String>, String> {
    if !confs.has(lane) {
        return Ok(None);
    }
    let mut from = lane.to_string();
    if confs.var(lane, "KIND")? == "call" {
        from = confs.var(lane, "CALLER")?;
        if from.is_empty() || !confs.has(&from) {
            return Ok(None);
        }
    }
    let or = |k: &str, unset: &str| {
        let v = confs.var(&from, k)?;
        Ok::<_, String>(if v.is_empty() { unset.into() } else { v })
    };
    if or("SCOPE", "singleton")? != "singleton" {
        return Ok(None);
    }
    or("LEASE", "fleet").map(Some)
}

/// A lease another machine holds: (holder, lease, its lanes).
pub(crate) type Held = (String, String, Vec<String>);

/// Each lease of `lanes` another machine holds. Those lanes' calls
/// are in the holder's calls.jsonl, and this machine's copy is its own last tenure's, or none. A
/// lease no machine is known to hold reads here, and `say` is told so.
pub(crate) fn calls_where(
    confs: &Confs,
    lanes: &[String],
    holder: impl Fn(&str) -> Option<String>,
    say: &mut dyn FnMut(String),
) -> Result<Vec<Held>, String> {
    let mut by: Vec<(String, Vec<String>)> = Vec::new();
    for a in lanes {
        let Some(l) = lane_lease(confs, a)? else {
            continue;
        };
        match by.iter_mut().find(|(k, _)| *k == l) {
            Some((_, v)) => v.push(a.clone()),
            None => by.push((l, vec![a.clone()])),
        }
    }
    let mut out = Vec::new();
    for (l, ls) in by {
        match holder(&l) {
            None => say(format!(
                "no machine is known to hold the {l} lease (fleet-lease status --lease {l}), so the calls of {} are this machine's own",
                ls.join(" ")
            )),
            Some(h) if h.is_empty() => {} // this machine
            Some(h) => out.push((h, l, ls)),
        }
    }
    Ok(out)
}

/// `calls_where` against the lease record this machine holds.
pub(crate) fn calls_where_here(confs: &Confs, lanes: &[String]) -> Result<Vec<Held>, String> {
    calls_where(confs, lanes, lease_holder, &mut |m| {
        fleet_base::call::say(TOOL, &m)
    })
}

/// Those of `lanes` no lease holds: every machine makes their calls.
pub(crate) fn every_node(confs: &Confs, lanes: &[String]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for a in lanes {
        if lane_lease(confs, a)?.is_none() {
            out.push(a.clone());
        }
    }
    Ok(out)
}

/// The calls of `lanes` in `text` (the call log's lines), each with only the fields the scoring
/// reads, as one JSON array: its prompt and raw text are most of the file. A line that is not a
/// JSON object is skipped and counted.
pub(crate) fn calls_of(text: &str, lanes: &[String]) -> (Value, usize) {
    let mut bad = 0;
    let mut out = Vec::new();
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        let Some(v @ Value::Obj(_)) = fleet_base::json::parse(l) else {
            bad += 1;
            continue;
        };
        if !v
            .at("agent")
            .as_str()
            .is_some_and(|a| lanes.iter().any(|x| x == a))
        {
            continue;
        }
        let keys = [
            "id",
            "agent",
            "at",
            "prompt_sha",
            "duration_ms",
            "cost_usd",
            "exit",
            "is_error",
        ];
        out.push(Value::obj(
            keys.iter().map(|k| (*k, v.at(k).clone())).collect(),
        ));
    }
    (Value::Arr(out), bad)
}

/// This machine's calls of `lanes` as one compact JSON array, from the call log and its rotations;
/// lines that are not JSON are said on stderr, never dropped unsaid. Err when a file of the log does
/// not read: fewer calls would score as if they were all.
pub(crate) fn calls_json(lanes: &[String]) -> Result<String, String> {
    let log = crate::calls::path();
    let (text, unread) = crate::calls::text(&log);
    if let Some(why) = unread {
        return Err(format!("the call log does not read whole: {why}"));
    }
    let (v, bad) = calls_of(&text, lanes);
    if bad > 0 {
        fleet_base::call::say(
            TOOL,
            &format!(
                "{bad} lines of {}* are not JSON objects, so they were skipped",
                log.display()
            ),
        );
    }
    Ok(v.to_json())
}

/// A prompt file's bytes with each `{{> path}}` replaced by that file's text, relative to the file
/// and its trailing newlines dropped (prompt-render.sh's prompt_expand, which agentctl-run renders
/// with). Err says why: not a readable file, an unclosed include, or nesting past INCLUDE_DEPTH.
pub(crate) fn expand(file: &Path, depth: usize) -> Result<Vec<u8>, String> {
    let shown = file.display();
    if !file.is_file() {
        return Err(format!("prompt: {shown} is not a readable file"));
    }
    if depth > INCLUDE_DEPTH {
        return Err(format!(
            "prompt: {shown}: includes nest past {INCLUDE_DEPTH} (a cycle?)"
        ));
    }
    let mut t: &[u8] =
        &std::fs::read(file).map_err(|_| format!("prompt: {shown} is not a readable file"))?;
    let owned;
    // bash cannot hold a NUL: its read stops at the first one
    if let Some(nul) = t.iter().position(|b| *b == 0) {
        owned = t[..nul].to_vec();
        t = &owned;
    }
    let mut out = Vec::new();
    while let Some(at) = find(t, b"{{>") {
        out.extend_from_slice(&t[..at]);
        let rest = &t[at + 3..];
        let Some(end) = find(rest, b"}}") else {
            return Err(format!(
                "prompt: {shown}: an include is not closed with }}}}"
            ));
        };
        let inc = String::from_utf8_lossy(&rest[..end]);
        let dir = file.parent().unwrap_or(Path::new(""));
        let mut body = expand(&dir.join(inc.trim()), depth + 1)?;
        while body.last() == Some(&b'\n') {
            body.pop();
        }
        out.extend_from_slice(&body);
        t = &rest[end + 2..];
    }
    out.extend_from_slice(t);
    Ok(out)
}

/// The prompt version judge-eval scores a lane by (judges.md): the git blob hash of the file with
/// its includes in place, as `git hash-object` hashes a file with none.
pub(crate) fn blob_sha(bytes: &[u8]) -> String {
    let mut b = format!("blob {}\0", bytes.len()).into_bytes();
    b.extend_from_slice(bytes);
    fleet_base::sha1::hex(&b)
}

/// `{lane: [the sha of each file its PROMPT names now]}`, one key per lane in `lanes`: what
/// agentctl-run records on a call. A lane that runs several passes has one prompt per pass, and a
/// file that does not expand has no sha.
pub(crate) fn lane_shas(confs: &Confs, lanes: &[String]) -> Result<Value, String> {
    let mut out = Vec::new();
    for a in lanes {
        let shas = confs
            .prompt_files(a)?
            .iter()
            .filter_map(|p| expand(Path::new(p), 0).ok())
            .map(|b| Value::Str(blob_sha(&b)))
            .collect();
        out.push((a.clone(), Value::Arr(shas)));
    }
    Ok(Value::Obj(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn confs(dir: &Path) -> Confs {
        Confs {
            dir: dir.to_path_buf(),
            home: "/h".into(),
        }
    }

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn a_lease_is_the_lanes_own_scope_or_its_callers_for_a_call_lane() {
        let t = Scratch::new("je-lease");
        let c = confs(&t.0);
        write(&t.0.join("solo.conf"), "NAME=solo\n");
        write(&t.0.join("tooly.conf"), "SCOPE=singleton\nLEASE=tools\n");
        write(&t.0.join("everywhere.conf"), "SCOPE=every-node\n");
        write(&t.0.join("j1.conf"), "KIND=call\nCALLER=solo\n");
        write(&t.0.join("j2.conf"), "KIND=call\nCALLER=agent-ask\n");
        write(&t.0.join("j3.conf"), "KIND=call\nCALLER=everywhere\n");
        assert_eq!(lane_lease(&c, "solo").unwrap().as_deref(), Some("fleet"));
        assert_eq!(lane_lease(&c, "tooly").unwrap().as_deref(), Some("tools"));
        assert_eq!(lane_lease(&c, "everywhere").unwrap(), None);
        assert_eq!(lane_lease(&c, "j1").unwrap().as_deref(), Some("fleet"));
        assert_eq!(
            lane_lease(&c, "j2").unwrap(),
            None,
            "a caller with no conf is every-node"
        );
        assert_eq!(lane_lease(&c, "j3").unwrap(), None);
        assert_eq!(lane_lease(&c, "no-conf").unwrap(), None);
        assert_eq!(
            every_node(&c, &s(&["solo", "j2", "everywhere", "no-conf"])).unwrap(),
            s(&["j2", "everywhere", "no-conf"])
        );
    }

    #[test]
    fn calls_where_names_another_holder_and_says_an_unknown_one() {
        let t = Scratch::new("je-where");
        let c = confs(&t.0);
        write(&t.0.join("a.conf"), "NAME=a\n");
        write(&t.0.join("b.conf"), "NAME=b\n");
        write(&t.0.join("t.conf"), "LEASE=tools\n");
        write(&t.0.join("e.conf"), "SCOPE=every-node\n");
        let lanes = s(&["a", "e", "t", "b"]);
        let mut said = Vec::new();
        let got = calls_where(
            &c,
            &lanes,
            |l| match l {
                "fleet" => Some("box".into()),
                _ => None,
            },
            &mut |m| said.push(m),
        );
        assert_eq!(
            got.unwrap(),
            vec![("box".into(), "fleet".into(), s(&["a", "b"]))]
        );
        assert_eq!(said.len(), 1);
        assert!(
            said[0].contains("the tools lease") && said[0].contains("calls of t are"),
            "{said:?}"
        );
        // negative control: a lease this machine holds reads here, unsaid
        let mut said = Vec::new();
        assert!(
            calls_where(&c, &lanes, |_| Some(String::new()), &mut |m| said.push(m))
                .unwrap()
                .is_empty()
        );
        assert!(said.is_empty());
    }

    #[test]
    fn calls_of_keeps_the_scored_fields_of_the_lanes_asked() {
        let text = concat!(
            r#"{"id":"c1","agent":"ask-judge","at":5,"prompt_sha":"p","raw":"big","cost_usd":0.10,"exit":0}"#,
            "\n",
            r#"{"id":"c2","agent":"other","at":6}"#,
            "\n",
            "torn {\"id\n",
            r#"["not","an","object"]"#,
            "\n\n",
        );
        let (v, bad) = calls_of(text, &s(&["ask-judge"]));
        assert_eq!(
            v.to_json(),
            r#"[{"id":"c1","agent":"ask-judge","at":5,"prompt_sha":"p","duration_ms":null,"cost_usd":0.10,"exit":0,"is_error":null}]"#
        );
        assert_eq!(bad, 2);
        assert_eq!(calls_of(text, &[]).0.to_json(), "[]");
    }

    #[test]
    fn expand_puts_includes_in_place_and_hashes_as_git_does() {
        let t = Scratch::new("je-expand");
        write(&t.0.join("rules/one.md"), "rule one\n\n");
        write(&t.0.join("route.md"), "head\n{{> rules/one.md }}\ntail\n");
        let got = expand(&t.0.join("route.md"), 0).unwrap();
        assert_eq!(got, b"head\nrule one\ntail\n");
        // `printf 'head\nrule one\ntail\n' | git hash-object --stdin`
        assert_eq!(blob_sha(&got), "54dd74099173031ef58ba675f873297493abb5aa");
        assert_eq!(blob_sha(b""), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
        assert_eq!(
            blob_sha(b"hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        write(&t.0.join("open.md"), "a {{> rules/one.md");
        assert!(expand(&t.0.join("open.md"), 0)
            .unwrap_err()
            .contains("not closed"));
        write(&t.0.join("loop.md"), "{{> loop.md}}");
        assert!(expand(&t.0.join("loop.md"), 0)
            .unwrap_err()
            .contains("nest past 8"));
        assert!(expand(&t.0.join("gone.md"), 0)
            .unwrap_err()
            .contains("not a readable file"));
    }

    #[test]
    fn lane_shas_has_every_lane_and_skips_a_file_that_does_not_expand() {
        let t = Scratch::new("je-shas");
        let c = confs(&t.0);
        write(&t.0.join("p.md"), "hello\n");
        let p = t.0.join("p.md").display().to_string();
        write(&t.0.join("two.conf"), &format!("PROMPT=\"{p}:{p}.gone\"\n"));
        write(&t.0.join("none.conf"), "SCORE=x\n");
        assert_eq!(
            lane_shas(&c, &s(&["two", "none"])).unwrap().to_json(),
            r#"{"two":["ce013625030ba8dba906f756967f9e9ca394464a"],"none":[]}"#
        );
    }

    #[test]
    fn a_conf_reads_as_sourced_and_a_value_only_a_shell_can_evaluate_is_refused() {
        let t = Scratch::new("je-conf");
        let c = confs(&t.0);
        let p = t.0.join("p.md").display().to_string();
        write(&t.0.join("p.md"), "hello\n");
        write(
            &t.0.join("noted.conf"),
            &format!(
                "SCOPE=singleton # one\nLEASE=\"tools\" # t\nD=\"{p}\"\nPROMPT=\"$D\" # note\n"
            ),
        );
        assert_eq!(lane_lease(&c, "noted").unwrap().as_deref(), Some("tools"));
        assert!(every_node(&c, &s(&["noted"])).unwrap().is_empty());
        assert_eq!(
            lane_shas(&c, &s(&["noted"])).unwrap().to_json(),
            r#"{"noted":["ce013625030ba8dba906f756967f9e9ca394464a"]}"#
        );
        write(
            &t.0.join("sub.conf"),
            "SCOPE=$(echo every-node)\nPROMPT=\"$(ls)\"\n",
        );
        let bad = s(&["noted", "sub"]);
        let e = every_node(&c, &bad).unwrap_err();
        assert!(e.contains("SCOPE in sub.conf cannot be read"), "{e}");
        assert!(calls_where(&c, &bad, |_| Some(String::new()), &mut |_| ()).is_err());
        let e = lane_shas(&c, &bad).unwrap_err();
        assert!(e.contains("PROMPT in sub.conf cannot be read"), "{e}");
        // a command may set any key, so the conf is refused whole
        write(
            &t.0.join("sub.conf"),
            "if false; then\n  SCOPE=every-node\nfi\n",
        );
        let e = every_node(&c, &bad).unwrap_err();
        assert!(e.contains("line 1 is a command"), "{e}");
        // negative control: a key no read asks for costs nothing
        write(&t.0.join("sub.conf"), "NOTE=$(ls)\nSCOPE=every-node\n");
        assert_eq!(every_node(&c, &bad).unwrap(), s(&["sub"]));
    }

    #[test]
    fn a_conf_sets_a_key_only_when_it_names_it() {
        let t = Scratch::new("je-sets");
        let c = confs(&t.0);
        for (text, want) in [
            ("[ -d /opt/x ] && WORKDIR=/opt/x\n", false),
            ("[ -d . ] && WORKDIR=.\n", false),
            ("ls\n# PROMPT=x\nMY_PROMPT=x\nPROMPT=\n", false),
            ("NAME=x\nPROMPT=\"\"\n", false),
            ("ls\nPROMPT=\"\"\n", false),
            ("ls\nPROMPT=\"\nx\"\n", true),
            ("PROMPT=x\nPROMPT=\n", false),
            ("PROMPT=x\n", true),
            ("export PROMPT=x NAME\n", true),
            ("PROMPT=$(ls)\n", true),
            // a command may skip the line, so the lane is named and its read refused
            ("[ -d /opt/x ] && PROMPT=x\n", true),
            ("if true; then\n  PROMPT+=x\nfi\n", true),
            ("[ $# -eq 0 ] && PROMPT=x\n", true),
            (": \"${PROMPT:=x}\"\n", true),
            ("NAME=x\n. other.conf\n", true),
            ("[ -f o ] && source o\n", true),
        ] {
            write(&t.0.join("a.conf"), text);
            assert_eq!(c.sets("a", "PROMPT"), want, "{text}");
        }
        assert!(!c.sets("no-conf", "PROMPT"));
    }

    #[test]
    fn a_colon_list_reads_as_bash_splits_it() {
        assert_eq!(colon_list("a:b"), s(&["a", "b"]));
        assert_eq!(colon_list("a::b:"), s(&["a", "", "b"]));
        assert!(colon_list("").is_empty());
    }
}
