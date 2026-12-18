//! The one typed tree `kblab` routes, helps and completes from: nouns, each with its verbs, each
//! verb a leaf. A leaf is an action table row (`hub_core::action_table`), placed by the row's own
//! audit noun and verb, or a backend: a verb another tool still owns, run as that tool's argv.
//! The grammar and its rules: `~/.local/src/docs/cli.md`.

use std::collections::BTreeMap;

use hub_core::action_table::{self, Confirm, Def};

/// A verb another tool still owns: `kblab <noun> <verb> <rest>` execs `bin argv <rest>`.
pub struct Backend {
    pub noun: &'static str,
    pub verb: &'static str,
    pub bin: &'static str,
    pub argv: &'static [&'static str],
    /// What follows the verb, as the tool's own help words it.
    pub usage: &'static str,
    pub describe: &'static str,
}

/// The words kblab answers itself, ahead of the tree; no noun may take one.
pub const BUILTINS: &[(&str, &str)] = &[
    ("help", "list the nouns and their verbs"),
    ("completion", "print the zsh completion"),
];

/// agentctl's runner verbs a person runs. Its start, stop, restart, reload and budget raise are
/// action rows (confirmed and audited), so they are not here; `report`, `enabled` and
/// `stage-free` are a runner's and its unit's own calls, so they stay agentctl-only. Each entry
/// is transitional: it goes when its verb becomes an action row.
pub const BACKENDS: &[Backend] = &[
    Backend {
        noun: "runner",
        verb: "status",
        bin: "agentctl",
        argv: &["status"],
        usage: "<name>",
        describe: "Detailed status for one runner.",
    },
    Backend {
        noun: "runner",
        verb: "logs",
        bin: "agentctl",
        argv: &["logs"],
        usage: "<name> [-f]",
        describe: "Tail a runner's merged stdout, stderr and inbox; -f follows.",
    },
    Backend {
        noun: "runner",
        verb: "enable",
        bin: "agentctl",
        argv: &["enable"],
        usage: "<name>",
        describe: "Set its runner.<name>.ENABLED setting to yes and reload, which arms its timer.",
    },
    Backend {
        noun: "runner",
        verb: "disable",
        bin: "agentctl",
        argv: &["disable"],
        usage: "<name>",
        describe:
            "Set its runner.<name>.ENABLED setting to no and reload; the conf stays as it is.",
    },
    Backend {
        noun: "runner",
        verb: "skill",
        bin: "agentctl",
        argv: &["skill"],
        usage: "<name> | --dangling",
        describe: "The skill its conf names (SKILL=); --dangling lists those that name nothing.",
    },
    Backend {
        noun: "runners",
        verb: "list",
        bin: "agentctl",
        argv: &["list"],
        usage: "[--md | --rows | --json]",
        describe: "Runners grouped by lane: state, last verdict and age, next run, purpose.",
    },
    Backend {
        noun: "runners",
        verb: "liveness",
        bin: "agentctl",
        argv: &["liveness"],
        usage: "[--peek]",
        describe: "Exit 1 naming each runner not running at its times (the fleet-liveness probe).",
    },
    Backend {
        noun: "budget",
        verb: "list",
        bin: "agentctl",
        argv: &["budget"],
        usage: "",
        describe: "Spend against each runner's caps today.",
    },
];

pub enum Leaf {
    Row(Def),
    Backend(&'static Backend),
}

impl Leaf {
    pub fn describe(&self) -> &'static str {
        match self {
            Leaf::Row(d) => d.describe,
            Leaf::Backend(b) => b.describe,
        }
    }

    /// What follows `kblab <noun> <verb>`: a row's params (`target` as a bare word) and its
    /// confirm, or the backend's own usage.
    pub fn usage(&self) -> String {
        match self {
            Leaf::Backend(b) => b.usage.to_string(),
            Leaf::Row(d) => {
                let mut w: Vec<String> = d
                    .params
                    .iter()
                    .map(|p| {
                        let one = match p.name {
                            "target" => "<target>".to_string(),
                            n => format!("{n}="),
                        };
                        if p.required {
                            one
                        } else {
                            format!("[{one}]")
                        }
                    })
                    .collect();
                if d.confirm != Confirm::No {
                    w.push("[--yes]".into());
                }
                w.join(" ")
            }
        }
    }
}

pub struct Verb {
    pub word: String,
    pub leaf: Leaf,
}

pub struct Noun {
    pub word: String,
    pub verbs: Vec<Verb>,
}

impl Noun {
    pub fn verb(&self, word: &str) -> Option<&Verb> {
        self.verbs.iter().find(|v| v.word == word)
    }

    pub fn words(&self) -> Vec<&str> {
        self.verbs.iter().map(|v| v.word.as_str()).collect()
    }
}

pub struct Tree {
    pub nouns: Vec<Noun>,
}

impl Tree {
    pub fn build() -> Tree {
        Tree::from(action_table::table(), BACKENDS)
    }

    /// The rows under their audit noun, each at its verb less any `<noun>-` (`intake-apply` on
    /// `intake` is `apply`). Two rows on one noun and verb (`hold set` for any resource and for an
    /// item's repo) each take the row name less `<noun>-`, a row named for its noun keeping its
    /// verb. Then the backends. A word placed twice is left for the tree test to name, never
    /// dropped.
    pub fn from(rows: Vec<Def>, backends: &'static [Backend]) -> Tree {
        let less = |noun: &str, w: &'static str| -> &'static str {
            w.strip_prefix(noun)
                .and_then(|r| r.strip_prefix('-'))
                .unwrap_or(w)
        };
        let mut shared: BTreeMap<(&str, &str), usize> = BTreeMap::new();
        for d in &rows {
            *shared.entry((d.noun, d.verb)).or_default() += 1;
        }
        let mut nouns: BTreeMap<String, Vec<Verb>> = BTreeMap::new();
        for d in rows {
            let word = if shared[&(d.noun, d.verb)] > 1 && d.name != d.noun {
                less(d.noun, d.name)
            } else {
                less(d.noun, d.verb)
            };
            nouns.entry(d.noun.to_string()).or_default().push(Verb {
                word: word.to_string(),
                leaf: Leaf::Row(d),
            });
        }
        for b in backends {
            nouns.entry(b.noun.to_string()).or_default().push(Verb {
                word: b.verb.to_string(),
                leaf: Leaf::Backend(b),
            });
        }
        Tree {
            nouns: nouns
                .into_iter()
                .map(|(word, mut verbs)| {
                    verbs.sort_by(|a, b| a.word.cmp(&b.word));
                    Noun { word, verbs }
                })
                .collect(),
        }
    }

    pub fn noun(&self, word: &str) -> Option<&Noun> {
        self.nouns.iter().find(|n| n.word == word)
    }

    pub fn words(&self) -> Vec<&str> {
        self.nouns.iter().map(|n| n.word.as_str()).collect()
    }

    /// Every noun and verb placed twice, as `noun verb`; the tree test names each.
    #[cfg(test)]
    pub fn duplicates(&self) -> Vec<String> {
        let mut out = Vec::new();
        for n in &self.nouns {
            for w in n.verbs.windows(2) {
                if w[0].word == w[1].word {
                    out.push(format!("{} {}", n.word, w[0].word));
                }
            }
        }
        out
    }
}

/// The first sentence of a describe, for a one-line list.
pub fn gist(s: &str) -> &str {
    s.split_once(". ")
        .map_or(s, |(a, _)| a)
        .trim_end_matches('.')
}

/// `kblab help`: the grammar line, then each noun and its verbs.
pub fn help(t: &Tree) -> String {
    let mut out = vec![
        "usage: kblab <noun> <verb> [target] [key=value ...] [--yes] [--json] [--dry-run]"
            .to_string(),
        "       kblab <noun> [<verb>] --help | kblab completion zsh | kblab --version".to_string(),
        String::new(),
    ];
    let wide = t.nouns.iter().map(|n| n.word.len()).max().unwrap_or(0);
    out.extend(
        t.nouns
            .iter()
            .map(|n| format!("  {:<wide$}  {}", n.word, n.words().join(" "))),
    );
    out.push(String::new());
    out.push("The grammar: ~/.local/src/docs/cli.md".into());
    out.join("\n")
}

/// `kblab <noun> --help`: each verb, its usage and what it does.
pub fn noun_help(n: &Noun) -> String {
    let mut out = vec![format!("kblab {} <verb>:", n.word)];
    let wide = n.verbs.iter().map(|v| v.word.len()).max().unwrap_or(0);
    out.extend(
        n.verbs
            .iter()
            .map(|v| format!("  {:<wide$}  {}", v.word, gist(v.leaf.describe()))),
    );
    out.join("\n")
}

/// `kblab <noun> <verb> --help`: one leaf whole.
pub fn verb_help(n: &Noun, v: &Verb) -> String {
    let usage = format!("usage: kblab {} {} {}", n.word, v.word, v.leaf.usage());
    let mut out = vec![v.leaf.describe().to_string(), usage.trim_end().to_string()];
    match &v.leaf {
        Leaf::Row(d) => {
            out.push(format!(
                "action row {} ({} on {})",
                d.name,
                d.kind(),
                d.on.name()
            ));
            if d.confirm != Confirm::No {
                let times = if d.confirm == Confirm::Twice {
                    "twice"
                } else {
                    "once"
                };
                out.push(format!("asks for a confirm ({times}); --yes gives it"));
            }
            if !d.cli.is_empty() {
                out.push(format!("stands for: {}", d.cli.join(", ")));
            }
        }
        Leaf::Backend(b) => out.push(format!("runs: {} {}", b.bin, b.argv.join(" "))),
    }
    out.join("\n")
}

/// A word for a zsh `_describe` spec: `:` and `'` escaped.
fn zq(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('\'', "'\\''")
}

/// The zsh completion, generated from the tree: nouns, then a noun's verbs, then a row's
/// `key=` params and the flags. Sourced after compinit (`source <(kblab completion zsh)`).
pub fn zsh(t: &Tree) -> String {
    let spec = |w: &str, d: &str| format!("'{}:{}'", zq(w), zq(gist(d)));
    let mut s = String::from("#compdef kblab\n# Generated by `kblab completion zsh` from its tree; do not edit.\n_kblab() {\n  local -a items\n  if (( CURRENT == 2 )); then\n    items=(\n");
    for n in &t.nouns {
        s += &format!("      {}\n", spec(&n.word, &n.words().join(" ")));
    }
    for (w, d) in BUILTINS {
        s += &format!("      {}\n", spec(w, d));
    }
    s += "    )\n    _describe noun items\n    return\n  fi\n  case $words[2] in\n";
    for n in &t.nouns {
        s += &format!(
            "  {})\n    if (( CURRENT == 3 )); then\n      items=(\n",
            n.word
        );
        for v in &n.verbs {
            s += &format!("        {}\n", spec(&v.word, v.leaf.describe()));
        }
        s += "      )\n      _describe verb items\n      return\n    fi\n    case $words[3] in\n";
        for v in &n.verbs {
            let mut words: Vec<String> = vec!["--help".into(), "--dry-run".into()];
            if let Leaf::Row(d) = &v.leaf {
                words.push("--json".into());
                if d.confirm != Confirm::No {
                    words.push("--yes".into());
                }
                words.extend(
                    d.params
                        .iter()
                        .filter(|p| p.name != "target")
                        .map(|p| format!("{}=", p.name)),
                );
            }
            s += &format!("    {}) compadd -S '' -- {} ;;\n", v.word, words.join(" "));
        }
        s += "    esac ;;\n";
    }
    s += "  completion) (( CURRENT == 3 )) && compadd zsh ;;\n  esac\n}\ncompdef _kblab kblab\n";
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tools a backend may name, each one we ship, with its source in this repo. A bin not
    /// here is unresolved until it is added with where it ships from.
    const SHIPPED: &[(&str, &str)] = &[("agentctl", "../../bin/agentctl")];

    /// Every leaf that does not resolve: a word placed twice, a row the table lacks, a backend
    /// bin we do not ship or a subcommand its dispatch does not have, a noun hiding a built-in.
    fn unresolved(t: &Tree) -> Vec<String> {
        let mut bad = t.duplicates();
        for n in &t.nouns {
            if BUILTINS.iter().any(|(w, _)| *w == n.word) {
                bad.push(format!("noun {} hides kblab's own", n.word));
            }
            for v in &n.verbs {
                let at = format!("kblab {} {}", n.word, v.word);
                match &v.leaf {
                    Leaf::Row(d) if action_table::find(d.name).is_none() => {
                        bad.push(format!("{at} names row {}, which the table lacks", d.name))
                    }
                    Leaf::Row(_) => {}
                    Leaf::Backend(b) => {
                        let Some((_, path)) = SHIPPED.iter().find(|(bin, _)| *bin == b.bin) else {
                            bad.push(format!("{at} runs {}, not a tool we ship", b.bin));
                            continue;
                        };
                        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
                        let text = std::fs::read_to_string(&src).unwrap_or_default();
                        let arm = format!("{})", b.argv[0]);
                        if !text.lines().any(|l| l.trim_start().starts_with(&arm)) {
                            bad.push(format!("{at}: {} has no {} arm", src.display(), b.argv[0]));
                        }
                    }
                }
            }
        }
        bad
    }

    #[test]
    fn every_leaf_resolves() {
        let bad = unresolved(&Tree::build());
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn a_leaf_naming_a_missing_row_or_subcommand_fails_the_check() {
        let mut fake = action_table::find("flush").unwrap();
        fake.name = "no-such-row";
        const GONE: &[Backend] = &[Backend {
            noun: "runner",
            verb: "nosuch",
            bin: "agentctl",
            argv: &["nosuch"],
            usage: "",
            describe: "",
        }];
        let bad = unresolved(&Tree::from(vec![fake], GONE));
        assert_eq!(bad.len(), 2, "{bad:#?}");
        assert!(
            bad[0].contains("kblab pager flush names row no-such-row"),
            "{bad:#?}"
        );
        assert!(bad[1].contains("has no nosuch arm"), "{bad:#?}");
    }

    #[test]
    fn every_row_is_in_the_tree_once() {
        let t = Tree::build();
        let placed: Vec<&str> = t
            .nouns
            .iter()
            .flat_map(|n| n.verbs.iter())
            .filter_map(|v| match &v.leaf {
                Leaf::Row(d) => Some(d.name),
                Leaf::Backend(_) => None,
            })
            .collect();
        let rows = action_table::table();
        assert_eq!(placed.len(), rows.len());
        for d in rows {
            assert!(placed.contains(&d.name), "row {} has no leaf", d.name);
        }
    }

    #[test]
    fn a_shared_noun_and_verb_takes_the_row_name() {
        let mut a = action_table::find("flush").unwrap();
        let mut b = a;
        a.name = "pager-flush";
        b.name = "pager-all";
        let t = Tree::from(vec![a, b], &[]);
        assert_eq!(t.noun("pager").unwrap().words(), ["all", "flush"]);
        assert!(t.duplicates().is_empty());
        let hold = Tree::build();
        let hold = hold.noun("hold").unwrap();
        assert!(
            hold.verb("set").is_some() && hold.verb("repo").is_some(),
            "{:?}",
            hold.words()
        );
    }

    #[test]
    fn the_runner_verbs_are_the_plans() {
        let t = Tree::build();
        let runner = t.noun("runner").unwrap();
        for w in [
            "status", "start", "stop", "restart", "logs", "enable", "disable", "skill",
        ] {
            assert!(
                runner.verb(w).is_some(),
                "kblab runner {w}: {:?}",
                runner.words()
            );
        }
        assert!(t.noun("runners").unwrap().verb("reload").is_some());
        assert!(t.noun("budget").unwrap().verb("raise").is_some());
    }

    #[test]
    fn help_and_completion_come_from_the_tree() {
        let t = Tree::build();
        let h = help(&t);
        let z = zsh(&t);
        for n in &t.nouns {
            assert!(h.contains(&format!("  {} ", n.word)), "{h}");
            assert!(z.contains(&format!("  {})\n", n.word)), "{z}");
        }
        assert!(z.starts_with("#compdef kblab") && z.ends_with("compdef _kblab kblab\n"));
        let session = t.noun("session").unwrap();
        let stop = session.verb("stop").unwrap();
        let vh = verb_help(session, stop);
        assert!(
            vh.contains("usage: kblab session stop <target> [--yes]"),
            "{vh}"
        );
        assert!(vh.contains("asks for a confirm (twice)"), "{vh}");
        assert_eq!(zq("a:b'c"), "a\\:b'\\''c");
    }
}
