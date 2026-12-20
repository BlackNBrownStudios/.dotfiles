//! `fleet-dispatch store <op> ...`: the door the bash entry and its libs call for a function that
//! moved to Rust. Not a user verb. Exit 64 (EX_USAGE) is a call the op table does not know, which
//! is also what a build older than the bash that calls an op answers, so the caller stops loud.
//! An item op reads the item's JSON on stdin; empty stdin is null, as the bash's `${1:-null}` was.
//!
//! claude-effort                          ` --effort <level>` of an item, or nothing; exit 2 refuses an unknown level (launch.sh)
//! claude-context [--sandbox P]           the launch flags of an item's `context:`; exit 2 refuses an unknown one, or any under lane sandbox P (launch.sh)
//! claude-pin                             the model a claude item no start ran names, or nothing (launch.sh, ladder.sh)
//! claude-only                            exit 0 when every start candidate on stdin is claude, else 1 (launch.sh)
//! harness-key-file --harnesses F H       the key file harness H spends, from the harness map F; exit 1 for none (launch.sh, hosts.sh)
//! newest-owner ID                        the item back when Claude ID is its newest session, else nothing (restore.sh)
//! item-comments                          the comments left on an item since its run began, under their header (start.sh)
//! handoff-line | salvage-line | lost-line   the brief line of an item's handoff, salvaged branch or lost run, or nothing (start.sh)
//! start-routed HARNESS                   the `routed:` a start on HARNESS records (start.sh)
//! item-points                            an item's points, from its row or its task's #pts/N, or nothing (trainee.sh)
//! trainee-kind-ok --kinds F KIND         exit 0 when the kind registry F lets a trainee take KIND, else 1 (trainee.sh)
//! no-diff-kind FILE                      the kind of no-diff FILE's first line declares, the file then removed; nothing with no file (trainee.sh)

use super::{launch, restore, say, start, trainee};
use crate::call::{emit, front, Call};
use crate::json::{self, Value};

/// The item's JSON on stdin: empty stdin is null; a text that does not parse refuses the call.
fn item(c: &Call) -> Result<Value, String> {
    let text = c.stdin_text()?;
    let text = text.trim();
    if text.is_empty() {
        return Ok(Value::Null);
    }
    json::parse(text).ok_or_else(|| format!("{}: stdin is no JSON value", c.op))
}

/// Refuse a flag outside `known` and more words than `words`.
fn takes(c: &Call, known: &[&str], words: usize) -> Result<(), String> {
    c.refuse_unless(|k| known.contains(&k))?;
    match c.words.get(words) {
        Some(w) => Err(format!("{}: no word {w}", c.op)),
        None => Ok(()),
    }
}

/// Print a text unless it is empty: an empty answer is nothing on stdout, as the bash's was.
fn say_text(s: &str) {
    if !s.is_empty() {
        emit(s);
    }
}

/// A launch flag's answer: the flags on stdout, or the refusal said and exit 2 (the start stops).
fn flags(r: Result<String, String>) -> i32 {
    match r {
        Ok(s) => {
            say_text(&s);
            0
        }
        Err(why) => {
            say(&why);
            2
        }
    }
}

fn line(l: Option<String>) -> i32 {
    say_text(&l.unwrap_or_default());
    0
}

fn dispatch(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "claude-effort" => {
            takes(c, &[], 0)?;
            Ok(flags(launch::effort(&item(c)?)))
        }
        "claude-context" => {
            takes(c, &["--sandbox"], 0)?;
            Ok(flags(launch::context(
                &item(c)?,
                c.flag("--sandbox").unwrap_or(""),
            )))
        }
        "claude-pin" => {
            takes(c, &[], 0)?;
            say_text(&launch::pin(&item(c)?));
            Ok(0)
        }
        "claude-only" => {
            takes(c, &[], 0)?;
            // jq -e read a text that is no JSON, or none, as false
            let text = c.stdin_text()?;
            let only = json::parse(text.trim()).is_some_and(|v| launch::claude_only(&v));
            Ok(if only { 0 } else { 1 })
        }
        "harness-key-file" => {
            takes(c, &["--harnesses"], 1)?;
            let h = c.word(0, "a harness")?;
            let f = c
                .flag("--harnesses")
                .ok_or("harness-key-file needs --harnesses")?;
            let map = match std::fs::read_to_string(f).map(|t| json::parse(t.trim())) {
                Ok(Some(m)) => m,
                Ok(None) => return Err(format!("harness-key-file: {f} is no JSON value")),
                Err(e) => return Err(format!("harness-key-file: {f}: {e}")),
            };
            let home = std::env::var("HOME").unwrap_or_default();
            Ok(match launch::key_file(&map, h, &home) {
                Some(p) => {
                    emit(p);
                    0
                }
                None => 1,
            })
        }
        "newest-owner" => {
            takes(c, &[], 1)?;
            let id = c.word(0, "a claude id")?;
            // jq's errors went to /dev/null: a text that is no JSON owns nothing
            let text = c.stdin_text()?;
            if let Some(it) = json::parse(text.trim()).filter(|it| restore::newest_owner(it, id)) {
                emit(it.to_json());
            }
            Ok(0)
        }
        "item-comments" => {
            takes(c, &[], 0)?;
            say_text(&start::comments(&item(c)?).join("\n"));
            Ok(0)
        }
        "handoff-line" => {
            takes(c, &[], 0)?;
            Ok(line(start::handoff_line(&item(c)?)))
        }
        "salvage-line" => {
            takes(c, &[], 0)?;
            Ok(line(start::salvage_line(&item(c)?)))
        }
        "lost-line" => {
            takes(c, &[], 0)?;
            Ok(line(start::lost_line(&item(c)?)))
        }
        "start-routed" => {
            takes(c, &[], 1)?;
            let h = c.word(0, "a harness")?;
            say_text(&start::routed(&item(c)?, h));
            Ok(0)
        }
        "item-points" => {
            takes(c, &[], 0)?;
            Ok(line(trainee::points(&item(c)?)))
        }
        "trainee-kind-ok" => {
            takes(c, &["--kinds"], 1)?;
            let kind = c.words.first().map_or("", String::as_str);
            // a registry that cannot be opened passes, as `[ -r ]` let it; one that opens but does not read refuses
            let text = match std::fs::File::open(c.flag("--kinds").unwrap_or("")) {
                Ok(mut f) => {
                    let mut t = String::new();
                    Some(std::io::Read::read_to_string(&mut f, &mut t).map_or(String::new(), |_| t))
                }
                Err(_) => None,
            };
            Ok(if trainee::kind_ok(text.as_deref(), kind) {
                0
            } else {
                1
            })
        }
        "no-diff-kind" => {
            takes(c, &[], 1)?;
            let f = std::path::Path::new(c.word(0, "a file")?);
            if !f.is_file() {
                return Ok(0);
            }
            let text = std::fs::read(f).unwrap_or_default();
            let first = text.split(|b| *b == b'\n').next().unwrap_or(&[]);
            // removed before the diff is saved, so it never counts as the run's diff
            let _ = std::fs::remove_file(f);
            emit(trainee::no_diff_kind(first));
            Ok(0)
        }
        _ => Err(format!("no op {}", c.op)),
    }
}

pub fn run(args: &[String]) -> i32 {
    front("fleet-dispatch", args, &[], dispatch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_op_the_table_lacks_is_refused_with_usage_not_answered_as_no() {
        assert_eq!(run(&args(&["bogus"])), 64);
        assert_eq!(run(&args(&["bogus", "--flag", "v", "--", "w"])), 64);
        // NEGATIVE CONTROL: a call with no op at all is refused the same way, never run as one
        assert_eq!(run(&args(&[])), 64);
        assert_eq!(
            dispatch(&Call::parse(&args(&["pick"]), &[]).unwrap()),
            Err("no op pick".to_string())
        );
    }

    #[test]
    fn an_op_refuses_a_flag_or_word_it_does_not_take() {
        assert_eq!(run(&args(&["claude-pin", "--x", "1"])), 64);
        assert_eq!(run(&args(&["item-points", "extra"])), 64);
        assert_eq!(
            run(&args(&["harness-key-file", "--harnesses", "/nonexistent"])),
            64
        );
        assert_eq!(run(&args(&["start-routed"])), 64);
    }

    #[test]
    fn harness_key_file_reads_the_map_and_answers_1_for_none() {
        let s = Scratch::new("dispatch-keyfile");
        let map = s.0.join("h.json");
        write(&map, r#"{"harnesses":{"a":{"key_file":"/k/a"}}}"#);
        let m = map.to_str().unwrap();
        assert_eq!(run(&args(&["harness-key-file", "--harnesses", m, "a"])), 0);
        // NEGATIVE CONTROL: a harness with no key and no gateway, a missing map
        assert_eq!(run(&args(&["harness-key-file", "--harnesses", m, "b"])), 1);
        assert_eq!(
            run(&args(&[
                "harness-key-file",
                "--harnesses",
                &s.0.join("no.json").to_string_lossy(),
                "a"
            ])),
            64
        );
    }

    #[test]
    fn trainee_kind_ok_passes_with_no_registry_and_refuses_a_broken_one() {
        let s = Scratch::new("dispatch-kinds");
        let k = s.0.join("kinds.json");
        write(&k, r#"{"ops":{"human_only":true},"fix":{}}"#);
        let kp = k.to_str().unwrap();
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, "fix"])), 0);
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, ""])), 0);
        assert_eq!(
            run(&args(&[
                "trainee-kind-ok",
                "--kinds",
                "/nonexistent",
                "ops"
            ])),
            0
        );
        // NEGATIVE CONTROL: human_only, and a registry that does not parse, refuse
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, "ops"])), 1);
        write(&k, "{broken");
        assert_eq!(run(&args(&["trainee-kind-ok", "--kinds", kp, "fix"])), 1);
    }

    #[test]
    fn no_diff_kind_removes_the_file_and_says_nothing_with_none() {
        let s = Scratch::new("dispatch-nodiff");
        let f = s.0.join(".no-diff");
        write(&f, "blocked: the gate\nmore\n");
        assert_eq!(run(&args(&["no-diff-kind", f.to_str().unwrap()])), 0);
        assert!(!f.exists());
        // NEGATIVE CONTROL: no file is no answer, and no error
        assert_eq!(run(&args(&["no-diff-kind", f.to_str().unwrap()])), 0);
    }
}
