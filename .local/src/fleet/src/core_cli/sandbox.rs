//! `sandbox <verb>`: the lane sandbox of `crate::sandbox`, for the bash of agent-run and
//! fleet-dispatch. A `load` or `refuse` that refuses says why on stderr and exits 78; a harness
//! verb that cannot hold the profile prints why on stdout and exits 1, for SANDBOX_WHY.

use std::path::Path;

use crate::call::emit;
use crate::sandbox;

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

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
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

pub(super) fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return super::usage(USAGE);
    };
    let here = Path::new(".");
    let profile = |file: &str, then: &dyn Fn(crate::json::Value) -> i32| match sandbox::read(file) {
        Some(p) => then(p),
        None => why(&format!("{file} is not a valid sandbox profile")),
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
        ("claude-settings", [file]) => profile(file, &|p| match sandbox::claude_refusal() {
            Some(text) => why(&text),
            None => {
                emit(sandbox::claude_settings(&p, here).to_json());
                0
            }
        }),
        ("codex-refusal", [file]) => profile(file, &|p| match sandbox::codex_refusal(&p) {
            Some(text) => why(&text),
            None => 0,
        }),
        ("codex-flags", [file, codex]) => {
            profile(file, &|p| match sandbox::codex_version_refusal(codex) {
                Some(text) => why(&text),
                None => super::print_lines(sandbox::codex_flags(&p, here)),
            })
        }
        ("srt-settings", [file, mounts @ ..]) => {
            let (mut ro, mut rw) = (Vec::new(), Vec::new());
            let mut mounts = mounts;
            while let [flag, path, tail @ ..] = mounts {
                match flag.as_str() {
                    "--ro" => ro.push(path.clone()),
                    "--rw" => rw.push(path.clone()),
                    _ => return super::usage(USAGE),
                }
                mounts = tail;
            }
            if !mounts.is_empty() {
                return super::usage(USAGE);
            }
            profile(file, &|p| match sandbox::srt_refusal() {
                Some(text) => why(&text),
                None => {
                    emit(sandbox::srt_settings(&p, here, &ro, &rw).to_json());
                    0
                }
            })
        }
        ("agy-bin", []) => {
            emit(sandbox::agy_bin());
            0
        }
        ("agy-settings", [file, tmp]) => profile(file, &|p| {
            if let Some(text) = sandbox::srt_refusal() {
                return why(&format!("srt cannot hold it: {text}"));
            }
            match sandbox::agy_settings(&p, here, tmp) {
                Some(s) => {
                    emit(s.to_json());
                    0
                }
                None => why(&format!(
                    "its srt settings did not build (is {} on PATH?)",
                    sandbox::agy_bin()
                )),
            }
        }),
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
        _ => super::usage(USAGE),
    }
}
