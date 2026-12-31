//! `agent-core prompt expand|sha|vars|render FILE`: the prompt renderer ([`crate::prompt`]) for the
//! bash callers that make a model call. `expand` prints the file with its includes in place, `sha`
//! its prompt version, `vars` the names it uses one per line (none: plain text), and `render` the
//! template filled from `name=value` records on stdin, each ended by a NUL. Values come on stdin
//! because a board's open rows outgrow the kernel's cap on one argument or variable (E2BIG). A
//! fault is said on stderr and exits 1, so no caller sends a half-filled prompt.

use super::usage;
use crate::prompt;
use std::io::{Read, Write};
use std::path::Path;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let [verb, file] = a.as_slice() else {
        return usage("prompt: expand|sha|vars|render FILE");
    };
    let f = Path::new(file);
    let got = match *verb {
        "expand" => prompt::expand(f),
        "sha" => prompt::sha(f).map(|s| format!("{s}\n").into_bytes()),
        "vars" => prompt::expand(f).map(|t| {
            prompt::vars(&t)
                .iter()
                .flat_map(|n| format!("{n}\n").into_bytes())
                .collect()
        }),
        "render" => {
            let mut input = Vec::new();
            if let Err(e) = std::io::stdin().read_to_end(&mut input) {
                eprintln!("agent-core prompt: stdin: {e}");
                return 1;
            }
            let vals = prompt::values(&input);
            prompt::render(f, |n| vals.iter().find(|(k, _)| *k == n).map(|(_, v)| *v))
        }
        v => return usage(&format!("prompt: unknown verb '{v}'")),
    };
    match got {
        Ok(b) => {
            let _ = std::io::stdout().lock().write_all(&b);
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_and_a_missing_file_fails() {
        assert_eq!(code(&[]), fleet_base::EX_USAGE);
        assert_eq!(code(&["sha"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["fill", "f"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["sha", "/nonexistent/prompt.md"]), 1);
    }
}
