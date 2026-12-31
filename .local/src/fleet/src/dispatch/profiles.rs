//! The run-type profiles as fleet-dispatch's bash asks them (lib/core.sh run_types_ok, lib/settle.sh
//! run_label). The rules are crate::runtypes's; these ops only print them.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! run-types-check --run-types F            exit 0 for a file every reader may use, else one `run-types: <fault>` line a fault on stderr and 1
//! run-type-of --run-types F --harnesses H AGENT   the run type that watches AGENT: its own, else its launcher's in H
//!                                          (the default type for ""); 1 with a message for one none takes or a file that fails its check

use super::ladder::harness_launcher;
use super::op::{text_out, Ops};
use crate::runtypes::{check, RunTypes};
use fleet_base::call::need;

pub(crate) const OPS: &Ops = &[
    ("run-types-check", &["--run-types"], 0, |c| {
        let faults = check::check(need(c, "--run-types")?);
        for f in &faults {
            eprintln!("run-types: {f}");
        }
        Ok(i32::from(!faults.is_empty()))
    }),
    ("run-type-of", &["--run-types", "--harnesses"], 1, |c| {
        let file = need(c, "--run-types")?;
        if !check::check(file).is_empty() {
            return Err(format!(
                "run-types: {file} fails its check (store run-types-check says why)"
            ));
        }
        let a = c.words.first().map_or("", String::as_str);
        let launcher = harness_launcher(need(c, "--harnesses")?, a);
        Ok(match RunTypes::load(file)?.watch_type_name(a, &launcher) {
            Some(t) => text_out(t),
            None => {
                eprintln!("run-types: no run type takes harness '{a}'");
                1
            }
        })
    }),
];
