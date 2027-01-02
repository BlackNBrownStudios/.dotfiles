//! The one typed tree `kblab` routes, helps and completes from: nouns, each with its verbs, each
//! verb a leaf. A leaf is an action table row (`hub_core::action_table`), placed by the row's own
//! audit noun and verb, or a backend: a verb another tool still owns, run as that tool's argv.
//! The grammar and its rules: `~/.local/src/docs/cli.md`.

use std::collections::BTreeMap;

use hub_core::action_table::{self, Confirm, Def};

/// What `--json` does on a backend leaf (`docs/cli.md` rule 7).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Json {
    /// The tool takes `--json` itself; it passes through with the rest.
    Pass,
    /// With `--json`, run this argv in place of the leaf's (`day-log json` for `day show`).
    Swap(&'static [&'static str]),
    /// The tool prints JSON and nothing else; `--json` is accepted and left out of its argv.
    Always,
    /// A read with no JSON form yet: `--json` exits 2 naming the gap, and `kblab gaps` lists it.
    Gap,
    /// Not a read: the words pass as given.
    No,
}

/// The argv slot the first word after the verb fills, for a tool that takes its target before
/// its own verb (`kblab board list agent-runtime` runs `notes ptask agent-runtime list`).
pub const TARGET: &str = "{target}";

/// A verb another tool still owns: `kblab <noun> <verb> <rest>` execs `bin argv <rest>`.
#[derive(Clone, Copy)]
pub struct Backend {
    pub noun: &'static str,
    pub verb: &'static str,
    /// A command on PATH, or `<repo>:<path>`: a script inside the checkout project-map names for
    /// repo key `<repo>` (home-config's host scripts stay in home-config).
    pub bin: &'static str,
    /// The tool's own words; a [`TARGET`] entry takes the first word after the verb.
    pub argv: &'static [&'static str],
    /// What follows the verb, as the tool's own help words it.
    pub usage: &'static str,
    pub describe: &'static str,
    pub json: Json,
    /// How hard kblab asks before it runs the tool, as for a row; `--yes` gives it.
    pub confirm: Confirm,
}

type W = &'static str;

/// One backend leaf, in `Backend`'s field order, asking for no confirm.
pub const fn backend(
    noun: W,
    verb: W,
    bin: W,
    argv: &'static [W],
    usage: W,
    describe: W,
    json: Json,
) -> Backend {
    Backend {
        noun,
        verb,
        bin,
        argv,
        usage,
        describe,
        json,
        confirm: Confirm::No,
    }
}

impl Backend {
    /// The command this leaf runs: its bin and argv.
    pub fn runs(&self) -> String {
        [&[self.bin][..], self.argv].concat().join(" ")
    }

    /// Whether `leaf` is the row of this noun and verb and its `cli` names the command this one runs.
    fn stands_in_for(&self, leaf: &Leaf) -> bool {
        matches!(leaf, Leaf::Row(d) if (d.noun, d.verb) == (self.noun, self.verb)
            && d.cli.contains(&self.runs().as_str()))
    }

    /// The `key=value` keys of the row this leaf takes the place of: the row's form, refused here,
    /// since the tool would read each as plain text (`task=` words as an item's title).
    pub fn row_keys(&self) -> Vec<&'static str> {
        action_table::table()
            .into_iter()
            .filter(|d| self.stands_in_for(&Leaf::Row(*d)))
            .flat_map(|d| d.params.iter().map(|p| p.name))
            .collect()
    }

    /// This leaf asking for `confirm` before it runs.
    pub const fn asks(self, confirm: Confirm) -> Backend {
        Backend { confirm, ..self }
    }
}

/// The words kblab answers itself, ahead of the tree; no noun may take one.
pub const BUILTINS: &[(&str, &str)] = &[
    ("help", "list the nouns and their verbs"),
    ("completion", "print the zsh completion"),
    ("gaps", "list the reads whose tool has no --json yet"),
];

/// agentctl's runner verbs a person runs. Its start, stop, restart, reload and budget raise are
/// action rows (confirmed and audited), so they are not here; `report` and `enabled`
/// are a runner's and its unit's own calls, so they stay agentctl-only. Each entry
/// is transitional: it goes when its verb becomes an action row.
pub const BACKENDS: &[Backend] = &[
    Backend {
        noun: "runner",
        verb: "status",
        bin: "agentctl",
        argv: &["status"],
        usage: "<name>",
        describe: "Detailed status for one runner.",
        json: Json::Gap,
        confirm: Confirm::No,
    },
    Backend {
        noun: "runner",
        verb: "logs",
        bin: "agentctl",
        argv: &["logs"],
        usage: "<name> [-f]",
        describe: "Tail a runner's merged stdout, stderr and inbox; -f follows.",
        json: Json::No,
        confirm: Confirm::No,
    },
    Backend {
        noun: "runner",
        verb: "enable",
        bin: "agentctl",
        argv: &["enable"],
        usage: "<name>",
        describe: "Set its runner.<name>.ENABLED setting to yes and reload, which arms its timer.",
        json: Json::No,
        confirm: Confirm::No,
    },
    Backend {
        noun: "runner",
        verb: "disable",
        bin: "agentctl",
        argv: &["disable"],
        usage: "<name>",
        describe:
            "Set its runner.<name>.ENABLED setting to no and reload; the conf stays as it is.",
        json: Json::No,
        confirm: Confirm::No,
    },
    Backend {
        noun: "runner",
        verb: "skill",
        bin: "agentctl",
        argv: &["skill"],
        usage: "<name> | --dangling",
        describe: "The skill its conf names (SKILL=); --dangling lists those that name nothing.",
        json: Json::Gap,
        confirm: Confirm::No,
    },
    Backend {
        noun: "runners",
        verb: "list",
        bin: "agentctl",
        argv: &["list"],
        usage: "[--md | --rows | --json]",
        describe: "Runners grouped by lane: state, last verdict and age, next run, purpose.",
        json: Json::Pass,
        confirm: Confirm::No,
    },
    Backend {
        noun: "runners",
        verb: "liveness",
        bin: "agentctl",
        argv: &["liveness"],
        usage: "[--peek]",
        describe: "Exit 1 naming each runner not running at its times (the fleet-liveness probe).",
        json: Json::Gap,
        confirm: Confirm::No,
    },
    Backend {
        noun: "budget",
        verb: "list",
        bin: "agentctl",
        argv: &["budget"],
        usage: "",
        describe: "Spend against each runner's caps today.",
        json: Json::Gap,
        confirm: Confirm::No,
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
            Leaf::Backend(b) if b.confirm != Confirm::No => format!("{} [--yes]", b.usage),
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
        Tree::from(
            action_table::table(),
            &[BACKENDS, crate::fleet::FLEET, crate::lab::LAB],
        )
    }

    /// The rows under their audit noun, each at its verb less any `<noun>-` (`intake-apply` on
    /// `intake` is `apply`). Two rows on one noun and verb (`hold set` for any resource and for an
    /// item's repo) each take the row name less `<noun>-`, a row named for its noun keeping its
    /// verb. Then the backends: one at a row's place that runs the command the row's `cli` names
    /// takes that place, so the terminal has the tool's own flags and the row stays the hub's and
    /// agent-web's. Any other word placed twice is left for the tree test to name, never dropped.
    pub fn from(rows: Vec<Def>, backends: &[&'static [Backend]]) -> Tree {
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
        for b in backends.iter().flat_map(|bs| bs.iter()) {
            let verbs = nouns.entry(b.noun.to_string()).or_default();
            verbs.retain(|v| v.word != b.verb || !b.stands_in_for(&v.leaf));
            verbs.push(Verb {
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

    /// The backend reads with no `--json` yet (`Json::Gap`), as `(noun, verb, leaf)`: the list the
    /// port closes.
    pub fn gaps(&self) -> Vec<(&str, &str, &'static Backend)> {
        self.nouns
            .iter()
            .flat_map(|n| n.verbs.iter().map(move |v| (n, v)))
            .filter_map(|(n, v)| match &v.leaf {
                Leaf::Backend(b) if b.json == Json::Gap => {
                    Some((n.word.as_str(), v.word.as_str(), *b))
                }
                _ => None,
            })
            .collect()
    }

    /// The old command each leaf stands for and its kblab form, `<old> TAB kblab <noun> <verb>` a
    /// line, sorted: a backend's bin and argv (a target slot as `{target}`) and each command a row's
    /// `cli` names. A `<repo>:<path>` script has no old name a doc teaches. The docs lint
    /// (`tests/lint-old-names.py`) reads it as `tests/fixtures/kblab-routes.tsv`.
    #[cfg(test)]
    pub fn routes(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        for n in &self.nouns {
            for v in &n.verbs {
                let olds: Vec<String> = match &v.leaf {
                    Leaf::Backend(b) if b.bin.contains(':') => Vec::new(),
                    Leaf::Backend(b) => vec![b.runs()],
                    Leaf::Row(d) => d.cli.iter().map(|c| c.to_string()).collect(),
                };
                for old in olds {
                    lines.push(format!("{old}\tkblab {} {}\n", n.word, v.word));
                }
            }
        }
        lines.sort();
        lines.dedup();
        lines.concat()
    }

    /// Every leaf and whose words it takes, `<noun> <verb> TAB row|tool` a line, sorted: a row takes
    /// `key=value`, a tool its own flags, and a tool in a row's place then names the row's keys it
    /// refuses (`tool project task`). The docs lint reads it as `tests/fixtures/kblab-verbs.tsv`
    /// and fails a doc that teaches a form the grammar refuses.
    #[cfg(test)]
    pub fn verbs(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        for n in &self.nouns {
            for v in &n.verbs {
                let takes = match v.leaf {
                    Leaf::Row(_) => "row".to_string(),
                    Leaf::Backend(b) => [vec!["tool"], b.row_keys()].concat().join(" "),
                };
                lines.push(format!("{} {}\t{takes}\n", n.word, v.word));
            }
        }
        lines.sort();
        lines.concat()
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
                out.push(confirm_line(d.confirm));
            }
            if !d.cli.is_empty() {
                out.push(format!("stands for: {}", d.cli.join(", ")));
            }
        }
        Leaf::Backend(b) => {
            out.push(format!("runs: {}", b.runs()));
            out.push(match b.json {
                Json::Pass => "--json: the tool's own".to_string(),
                Json::Always => "--json: the tool prints only JSON".to_string(),
                Json::Swap(argv) => format!("--json: runs {} {}", b.bin, argv.join(" ")),
                Json::Gap => "--json: none yet, a gap (kblab gaps)".to_string(),
                Json::No => "--json: not a read".to_string(),
            });
            if b.confirm != Confirm::No {
                out.push(confirm_line(b.confirm));
            }
        }
    }
    out.join("\n")
}

/// The help line for a leaf that asks before it runs.
fn confirm_line(c: Confirm) -> String {
    let times = if c == Confirm::Twice { "twice" } else { "once" };
    format!("asks for a confirm ({times}); --yes gives it")
}

/// `kblab gaps`: each backend read with no `--json` yet, and what it runs.
pub fn gaps(t: &Tree, json: bool) -> String {
    let g = t.gaps();
    if json {
        let rows: Vec<serde_json::Value> = g
            .iter()
            .map(|(n, v, b)| {
                let runs = [&[b.bin][..], b.argv].concat();
                serde_json::json!({"noun": n, "verb": v, "runs": runs})
            })
            .collect();
        return serde_json::Value::from(rows).to_string();
    }
    g.iter()
        .map(|(n, v, b)| format!("kblab {n} {v}\t{}", b.runs()))
        .collect::<Vec<_>>()
        .join("\n")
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
            if let Leaf::Backend(b) = &v.leaf {
                if !matches!(b.json, Json::Gap | Json::No) {
                    words.push("--json".into());
                }
                if b.confirm != Confirm::No {
                    words.push("--yes".into());
                }
            }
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
    s += "  completion) (( CURRENT == 3 )) && compadd zsh ;;\n  gaps) (( CURRENT == 3 )) && compadd -- --json ;;\n  esac\n}\ncompdef _kblab kblab\n";
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tools a backend may name, each one we ship, with the sources in this repo that list
    /// its subcommands (its usage text, its case arms, a Rust front's verb table). No source: the
    /// private overlay ships it, so CI cannot read its verbs. A bin not here is unresolved until
    /// it is added with where it ships from.
    const SHIPPED: &[(&str, &[&str])] = &[
        ("agentctl", &["../fleet/src/agentctl/help.txt"]),
        (
            "agent-queue",
            &[
                "../fleet-store/src/queue/usage.txt",
                "../fleet-store/src/queue/front.rs",
            ],
        ),
        ("agent-ask", &["../fleet/src/ask/usage.txt"]),
        ("agent-propose", &["../fleet/src/propose.rs"]),
        ("agent-request", &["../fleet/src/request/usage.txt"]),
        ("agent-hold", &["../fleet/src/hold/usage.txt"]),
        ("fleet-sessions", &["../fleet/src/sessions/usage.txt"]),
        ("sessions", &["../fleet/src/session_registry/mod.rs"]),
        ("fleet-dispatch", &["../fleet/src/dispatch/usage.txt"]),
        ("fleet-shepherd", &["../fleet/src/shepherd/usage.txt"]),
        ("fleet-triage", &["../fleet/src/triage/usage.txt"]),
        ("fleet-bench", &["../fleet/src/bench/usage.txt"]),
        ("agent-usage", &["../fleet/src/usage/usage.txt"]),
        ("claude-acct", &["../fleet/src/acct/usage.txt"]),
        ("agent-land", &["../fleet/src/land/usage.txt"]),
        ("fleet-lease", &["../fleet/src/lease/usage.txt"]),
        ("watch-companion-loop", &[]),
        ("agent-notify", &[]),
        ("release-state", &["../fleet/src/release_state/usage.txt"]),
        ("settings", &["../fleet/src/settings_cli/usage.txt"]),
        ("agent-core", &["../fleet/src/core_cli/mod.rs"]),
        ("machine-mode", &["../fleet/src/machine_mode_cli/usage.txt"]),
        ("lessons", &["../fleet/src/lessons/usage.txt"]),
        ("mem0", &["../fleet/src/mem0/usage.txt"]),
        ("claude-recall", &["../claude-recall/claude-recall"]),
        ("day-log", &["../fleet/src/day_log/verbs.rs"]),
        (
            "notes",
            &[
                "../notes-cli/src/cli.rs",
                "../notes-cli/src/ingest_cmd.rs",
                "../notes-cli/src/outbox_cmd.rs",
            ],
        ),
        ("ticket", &[]),
        ("work-update", &["../../bin/work-update"]),
        ("work-deploy", &["../../bin/work-deploy"]),
        ("kblab-app", &["../../bin/kblab-app"]),
        ("kblab-menu", &["../../bin/kblab-menu"]),
    ];

    /// Whether `text` lists `word` as a subcommand of `bin`: a usage line that starts with it
    /// (`  list ...`, `#   bin list ...`), a shell case arm (`list)`,
    /// `a|list)`), a Rust verb table entry (`("list", ...)`) or match arm (`"list" =>`) or a clap derive variant (`List {`,
    /// `PrLine(..)`, `Epics,`).
    fn lists(text: &str, bin: &str, word: &str) -> bool {
        let ends = |r: &str| r.is_empty() || r.starts_with([' ', '|', ')', '\t']);
        let variant: String = word
            .split('-')
            .map(|p| p[..1].to_uppercase() + &p[1..])
            .collect();
        text.lines().any(|line| {
            let l = line.trim_start_matches([' ', '\t', '#']);
            let l = l.strip_prefix(bin).map_or(l, str::trim_start);
            l.strip_prefix(word).is_some_and(ends)
                || line.contains(&format!("|{word})"))
                || line.contains(&format!("(\"{word}\","))
                || l.starts_with(&format!("\"{word}\" =>"))
                || line
                    .trim_start()
                    .strip_prefix(&variant)
                    .is_some_and(|r| r.starts_with([' ', '(', ',']))
        })
    }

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
                        // A script in another repo's checkout ships with that repo: CI cannot
                        // read it, and `program` resolves it at run time.
                        if b.bin.contains(':') {
                            continue;
                        }
                        let Some((_, paths)) = SHIPPED.iter().find(|(bin, _)| *bin == b.bin) else {
                            bad.push(format!("{at} runs {}, not a tool we ship", b.bin));
                            continue;
                        };
                        if matches!(v.word.as_str(), "list" | "show") && b.json == Json::No {
                            bad.push(format!(
                                "{at} is a read: its json is Pass, Swap, Always or Gap"
                            ));
                        }
                        if paths.is_empty() {
                            continue;
                        }
                        // Its subcommand, and the verb after a target slot (`ptask <project> list`).
                        let words = b.argv.iter().filter(|w| !w.starts_with('-'));
                        let subs: Vec<&str> = words
                            .clone()
                            .take(1)
                            .chain(words.skip_while(|w| **w != TARGET).skip(1).take(1))
                            .copied()
                            .collect();
                        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
                        let texts: Vec<String> = paths
                            .iter()
                            .map(|p| std::fs::read_to_string(dir.join(p)).unwrap_or_default())
                            .collect();
                        for sub in subs {
                            if !texts.iter().any(|t| lists(t, b.bin, sub)) {
                                bad.push(format!("{at}: {} has no {sub} arm", paths.join(", ")));
                            }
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
        const GONE: &[Backend] = &[
            backend(
                "runner",
                "nosuch",
                "agentctl",
                &["nosuch"],
                "",
                "",
                Json::No,
            ),
            backend("item", "list", "agent-queue", &["list"], "", "", Json::No),
            backend(
                "board",
                "list",
                "notes",
                &["ptask", TARGET, "nolist"],
                "",
                "",
                Json::Gap,
            ),
        ];
        let bad = unresolved(&Tree::from(vec![fake], &[GONE]));
        assert_eq!(bad.len(), 4, "{bad:#?}");
        assert!(bad[0].contains("has no nolist arm"), "{bad:#?}");
        assert!(bad[1].contains("kblab item list is a read"), "{bad:#?}");
        assert!(
            bad[2].contains("kblab pager flush names row no-such-row"),
            "{bad:#?}"
        );
        assert!(bad[3].contains("has no nosuch arm"), "{bad:#?}");
    }

    #[test]
    fn every_row_is_in_the_tree_once_or_its_command_is() {
        let t = Tree::build();
        for d in action_table::table() {
            let at: Vec<&str> = t
                .nouns
                .iter()
                .flat_map(|n| n.verbs.iter())
                .filter(|v| match &v.leaf {
                    Leaf::Row(r) => r.name == d.name,
                    Leaf::Backend(b) => b.stands_in_for(&Leaf::Row(d)),
                })
                .map(|v| v.word.as_str())
                .collect();
            assert_eq!(at.len(), 1, "row {} is at {at:?}", d.name);
        }
    }

    #[test]
    fn a_backend_takes_the_place_of_the_row_it_runs_and_of_no_other() {
        const OWN: &[Backend] = &[backend(
            "pager",
            "flush",
            "agent-notify",
            &["flush"],
            "",
            "",
            Json::No,
        )];
        const OTHER: &[Backend] = &[backend(
            "pager",
            "flush",
            "agent-notify",
            &["open"],
            "",
            "",
            Json::No,
        )];
        let flush = action_table::find("flush").unwrap();
        let own = Tree::from(vec![flush], &[OWN]);
        assert!(own.duplicates().is_empty());
        let verbs = own.verbs();
        assert!(verbs.starts_with("pager flush\ttool"), "{verbs}");
        let other = Tree::from(vec![flush], &[OTHER]);
        assert_eq!(other.duplicates(), ["pager flush"]);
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
    fn the_lab_nouns_are_the_plans() {
        let t = Tree::build();
        for noun in ["board", "inbox", "knowledge", "work", "ops", "site"] {
            assert!(t.noun(noun).is_some(), "kblab {noun}: {:?}", t.words());
        }
        let power = t.noun("ops").unwrap().verb("power").unwrap();
        match &power.leaf {
            Leaf::Backend(b) => {
                assert_eq!(b.confirm, Confirm::Twice);
                assert!(b.bin.starts_with("home-config:scripts/hosts/"), "{}", b.bin);
            }
            Leaf::Row(_) => panic!("ops power is home-config's host-power.py"),
        }
        let site = t.noun("site").unwrap();
        let open = site.verb("open").unwrap();
        assert!(verb_help(site, open).contains("runs: kblab-app section"));
        let vh = verb_help(t.noun("ops").unwrap(), power);
        assert!(
            vh.contains("[--yes]") && vh.contains("asks for a confirm (twice)"),
            "{vh}"
        );
    }

    #[test]
    fn lists_reads_usage_lines_case_arms_and_verb_tables() {
        assert!(lists("  list [--json]", "x", "list"));
        assert!(lists("  fleet-bench eta [--json]", "fleet-bench", "eta"));
        assert!(!lists("  improve [--json] | list [--json]", "x", "list"));
        assert!(lists("    a|move)", "x", "move"));
        assert!(lists("    (\"show\", f),", "x", "show"));
        assert!(!lists("  listing things", "x", "list"));
        assert!(!lists("  shown", "x", "show"));
        assert!(lists("    List {", "x", "list"));
        assert!(lists("        \"list\" => list::run(rest),", "x", "list"));
        assert!(lists("    Split(project_tasks::SplitArgs),", "x", "split"));
        assert!(lists("    Epics,", "x", "epics"));
        assert!(lists("    PrLine(Args),", "x", "pr-line"));
        assert!(!lists("    Listing {", "x", "list"));
    }

    #[test]
    fn the_fleet_nouns_are_the_plans() {
        let t = Tree::build();
        for noun in [
            "item", "ask", "hold", "session", "dispatch", "shepherd", "triage", "bench", "usage",
            "acct", "land", "lease", "watch", "notify", "release", "factory", "setting", "lessons",
            "memory", "recall", "day",
        ] {
            assert!(t.noun(noun).is_some(), "kblab {noun}: {:?}", t.words());
        }
        let show = t.noun("session").unwrap().verb("show").unwrap();
        match &show.leaf {
            Leaf::Backend(b) => assert_eq!((b.bin, b.argv), ("fleet-sessions", &["explain"][..])),
            Leaf::Row(_) => panic!("session show is fleet-sessions explain"),
        }
    }

    #[test]
    fn the_gap_list_is_the_reads_with_no_json() {
        let t = Tree::build();
        let g = gaps(&t, false);
        assert!(g.contains("kblab hold list\tagent-hold list"), "{g}");
        assert!(!g.contains("kblab item list"), "{g}");
        let j: serde_json::Value = serde_json::from_str(&gaps(&t, true)).unwrap();
        assert_eq!(j.as_array().unwrap().len(), t.gaps().len());
        assert!(t.gaps().iter().all(|(_, _, b)| b.json == Json::Gap));
    }

    /// The docs lint's two lists are the tree's: a leaf added, moved or dropped without them fails
    /// here. `KBLAB_ROUTES_WRITE=1 cargo test fixtures` writes them.
    #[test]
    fn the_docs_lint_fixtures_are_the_trees() {
        let t = Tree::build();
        let (routes, verbs) = (t.routes(), t.verbs());
        for (list, line) in [
            (&routes, "agent-queue list\tkblab item list\n"),
            (&routes, "notes ptask {target} list\tkblab board list\n"),
            (&routes, "agentctl stop\tkblab runner stop\n"),
            (&verbs, "item add\ttool project "),
            (&verbs, "item bump\trow\n"),
        ] {
            assert!(list.contains(line), "no {line:?} in {list}");
        }
        for (name, want) in [("kblab-routes.tsv", routes), ("kblab-verbs.tsv", verbs)] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../tests/fixtures")
                .join(name);
            if std::env::var_os("KBLAB_ROUTES_WRITE").is_some() {
                std::fs::write(&path, &want).unwrap();
            }
            let got = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(
                got == want,
                "tests/fixtures/{name} is not the tree's; run KBLAB_ROUTES_WRITE=1 cargo test fixtures in .local/src/kblab"
            );
        }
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
