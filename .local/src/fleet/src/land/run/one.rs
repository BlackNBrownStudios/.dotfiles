//! `store gate NAME`: one gate on its own, over a landing given as JSON on stdin. A test runs a gate through it against
//! a real checkout, so nothing a gate decides is stubbed. It never merges, and it records a failed gate as a landing does
//! only when the landing says `"dry": false`.

use super::{args, place, submodules, Knobs};
use crate::land::gate::{ctx::Ctx, ledger, overlay, pin, quarantine, tree, Gate};
use fleet_base::call::Call;
use fleet_base::json::{self, Value};

/// The gates it runs, with the words each takes after its name.
const GATES: &[(&str, usize)] = &[
    ("dups", 0),
    ("ledger", 2),
    ("merge-method", 0),
    ("overlay", 0),
    ("pin", 0),
    ("quarantine", 0),
    ("submodules", 1),
];

/// The landing fields of WANT over C.
fn over(c: &mut Ctx, want: &Value) {
    let set = |k: &str, to: &mut String| {
        if let Some(v) = want.get(k) {
            *to = v.text();
        }
    };
    set("pr", &mut c.pr);
    set("pr_ref", &mut c.pr_ref);
    set("project", &mut c.project);
    set("item", &mut c.item);
    set("base", &mut c.base);
    set("head", &mut c.head);
    set("done_as", &mut c.done_as);
    set("stowed", &mut c.stowed[0]);
    set("stowed_private", &mut c.stowed[1]);
    c.partial = want.at("partial") == &Value::Bool(true);
    c.clone = want.at("clone") == &Value::Bool(true);
    c.it = want.at("it").clone();
    c.dry = want.at("dry") != &Value::Bool(false);
}

fn gate(c: &Ctx, words: &[String]) -> Gate {
    match words[0].as_str() {
        "dups" => tree::dups(c),
        "merge-method" => tree::merge_method(c).map(|m| println!("method {m}")),
        "overlay" => overlay::gate(c),
        "pin" => pin::gate(c),
        "quarantine" => quarantine::gate(c),
        "submodules" => {
            submodules::follow(&words[1])
                .iter()
                .for_each(|l| println!("{l}"));
            Ok(())
        }
        _ => {
            (if words[1] == "listed" {
                ledger::listed
            } else {
                ledger::unlisted
            })(&words[2]);
            Ok(())
        }
    }
}

pub fn dispatch(call: &Call) -> Result<i32, String> {
    let known = call
        .words
        .split_first()
        .is_some_and(|(name, rest)| GATES.contains(&(name.as_str(), rest.len())));
    let ledger = call.words.first().is_some_and(|w| w == "ledger");
    if !known || (ledger && !["listed", "unlisted"].contains(&call.words[1].as_str())) {
        return Err(format!("no gate {:?}", call.words.join(" ")));
    }
    let said = call.stdin_text()?;
    let want = json::parse(&said).filter(|v| matches!(v, Value::Obj(_)));
    let want = want.ok_or_else(|| {
        format!(
            "gate {}: the landing on stdin is no JSON object",
            call.words[0]
        )
    })?;
    let k = Knobs::new();
    let mut c = args::places(&args::Args::default(), k.queue_tries)?;
    over(&mut c, &want);
    c.scratch = place::scratch().ok_or("no scratch dir")?;
    let done = gate(&c, &call.words);
    let _ = std::fs::remove_dir_all(&c.scratch);
    Ok(done.map_or_else(|stop| c.stopped(stop), |()| 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_landing_on_stdin_fills_the_fields_it_names_and_is_dry_unless_told() {
        let mut c = Ctx {
            base: "main".into(),
            ..Ctx::default()
        };
        over(
            &mut c,
            &json::parse(r#"{"pr":"42","partial":true,"it":{"row":"a:b-1"},"stowed":"/s"}"#)
                .unwrap(),
        );
        assert_eq!(
            (c.pr.as_str(), c.base.as_str(), c.stowed[0].as_str()),
            ("42", "main", "/s")
        );
        assert!(c.partial && c.dry);
        assert_eq!(c.of("row"), "a:b-1");
        over(&mut c, &json::parse(r#"{"dry":false}"#).unwrap());
        assert!(!c.dry && !c.partial);
    }

    #[test]
    fn a_gate_it_does_not_know_never_passes() {
        for words in [
            &["gate", "--", "bogus"][..],
            &["gate", "--", "pin", "x"],
            &["gate", "--", "ledger", "maybe", "k"],
            &["gate"],
        ] {
            let call = Call::parse(&fleet_base::call::strs(words), &[]).unwrap();
            assert!(dispatch(&call).is_err(), "{words:?}");
        }
    }
}
