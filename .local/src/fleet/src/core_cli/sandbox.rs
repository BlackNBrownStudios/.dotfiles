//! `sandbox <verb>`: the lane sandbox of `crate::sandbox`, for the bash of agent-run and
//! fleet-dispatch. A `load` or `refuse` that refuses says why on stderr and exits 78; a harness
//! verb that cannot hold the profile prints why on stdout and exits 1, for SANDBOX_WHY.

use std::path::Path;

use crate::call::emit;
use crate::json::Value;
use crate::{sandbox, var};

const USAGE: &str = "sandbox load|refuse <why> [--name N --role R --harness H] | claude-settings FILE | \
codex-refusal FILE | codex-flags FILE BIN | srt-settings FILE [--ro P]... [--rw P]... | agy-bin | agy-settings FILE TMP | \
env-clear | env-keep | masks-home NAME | hold CMD... | commondir-release COMMON LOCK";

/// Who a refusal is recorded for.
#[derive(Default)]
struct Lane<'a> {
    name: &'a str,
    role: &'a str,
    harness: &'a str,
}

impl<'a> Lane<'a> {
    fn parse(mut args: &'a [String]) -> Option<Lane<'a>> {
        let mut lane = Lane::default();
        while let [flag, value, rest @ ..] = args {
            match flag.as_str() {
                "--name" => lane.name = value,
                "--role" => lane.role = value,
                "--harness" => lane.harness = value,
                _ => return None,
            }
            args = rest;
        }
        args.is_empty().then_some(lane)
    }

    /// Refuse the run, recording it first for a named call.
    fn refuse(&self, why: &str) -> i32 {
        sandbox::record_refusal(self.name, self.role, self.harness, why);
        eprintln!("agentctl-run: {why}");
        sandbox::EX_CONFIG
    }
}

/// The profile file of SANDBOX_PROFILE, printed empty for an unsandboxed lane, after the checks of
/// the lane's GH_TOKEN_FILE.
fn load(lane: &Lane) -> i32 {
    let name = var("SANDBOX_PROFILE");
    let mut file = String::new();
    if !name.is_empty() {
        match sandbox::load(&name, Path::new(".")) {
            Ok((path, _)) => file = path,
            Err(why) => return lane.refuse(&why),
        }
    }
    let token = var("GH_TOKEN_FILE");
    if !token.is_empty() {
        if let Some(why) = sandbox::token_refusal(&token) {
            return lane.refuse(&why);
        }
    }
    emit(file);
    0
}

fn why(text: &str) -> i32 {
    emit(text);
    1
}

/// A harness verb's answer: the lines it prints, or why it cannot hold the profile.
type Answer = Result<Vec<String>, String>;

/// `then` over the profile in `file`, and its answer printed.
fn over(file: &str, then: impl FnOnce(&Value) -> Answer) -> i32 {
    let answer = match sandbox::read(file) {
        Some(profile) => then(&profile),
        None => Err(format!("{file} is not a valid sandbox profile")),
    };
    match answer {
        Ok(lines) => super::print_lines(lines),
        Err(text) => why(&text),
    }
}

/// `text` as a refusal when there is one.
fn refused(text: Option<String>) -> Result<(), String> {
    text.map_or(Ok(()), Err)
}

/// `[--ro P]... [--rw P]...` as the two lists; None on anything else.
fn mounts(mut args: &[String]) -> Option<(Vec<String>, Vec<String>)> {
    let (mut ro, mut rw) = (Vec::new(), Vec::new());
    while let [flag, path, rest @ ..] = args {
        match flag.as_str() {
            "--ro" => ro.push(path.clone()),
            "--rw" => rw.push(path.clone()),
            _ => return None,
        }
        args = rest;
    }
    args.is_empty().then_some((ro, rw))
}

fn agy_settings(profile: &Value, tmp: &str) -> Answer {
    refused(sandbox::srt_refusal().map(|w| format!("srt cannot hold it: {w}")))?;
    match sandbox::agy_settings(profile, Path::new("."), tmp) {
        Some(s) => Ok(vec![s.to_json()]),
        None => Err(format!(
            "its srt settings did not build (is {} on PATH?)",
            sandbox::agy_bin()
        )),
    }
}

/// The verbs that answer a harness about one profile file; None when `verb` is none of them.
fn harness_verb(verb: &str, args: &[String]) -> Option<i32> {
    let here = Path::new(".");
    Some(match (verb, args) {
        ("claude-settings", [file]) => over(file, |p| {
            refused(sandbox::claude_refusal())?;
            Ok(vec![sandbox::claude_settings(p, here).to_json()])
        }),
        ("codex-refusal", [file]) => over(file, |p| {
            refused(sandbox::codex_refusal(p))?;
            Ok(Vec::new())
        }),
        ("codex-flags", [file, codex]) => over(file, |p| {
            refused(sandbox::codex_version_refusal(codex))?;
            Ok(sandbox::codex_flags(p, here).into())
        }),
        ("srt-settings", [file, rest @ ..]) => {
            let (ro, rw) = mounts(rest)?;
            over(file, |p| {
                refused(sandbox::srt_refusal())?;
                Ok(vec![sandbox::srt_settings(p, here, &ro, &rw).to_json()])
            })
        }
        ("agy-settings", [file, tmp]) => over(file, |p| agy_settings(p, tmp)),
        _ => return None,
    })
}

pub(super) fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return super::usage(USAGE);
    };
    match (verb.as_str(), rest) {
        ("load", flags) => match Lane::parse(flags) {
            Some(lane) => load(&lane),
            None => super::usage(USAGE),
        },
        ("refuse", [text, flags @ ..]) => match Lane::parse(flags) {
            Some(lane) => lane.refuse(text),
            None => super::usage(USAGE),
        },
        ("agy-bin", []) => {
            emit(sandbox::agy_bin());
            0
        }
        ("env-clear", []) => {
            emit(sandbox::env_clear());
            0
        }
        ("env-keep", []) => {
            emit(sandbox::ENV_KEEP);
            0
        }
        ("masks-home", [name]) => i32::from(!sandbox::masks_home(name)),
        ("hold", cmd) => sandbox::hold(cmd),
        ("commondir-release", [common, lock]) => {
            sandbox::commondir_release(common, lock);
            0
        }
        (verb, rest) => harness_verb(verb, rest).unwrap_or_else(|| super::usage(USAGE)),
    }
}
