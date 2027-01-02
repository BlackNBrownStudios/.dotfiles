//! agentctl-run: the ONE place an agentctl runner invokes an LLM harness.
//!
//! It resolves ROLE (what this agent may do), ROUTE (whose endpoint, model and key) and HARNESS
//! (what runs it) into an invocation that enforces the role, then execs. Every runner calls this
//! instead of starting claude or opencode headless itself: per-script flags drifted (an --mcp-config fix
//! applied to one runner vanished twice in an hour on 2026-07-28), and a restriction an unrelated
//! edit can remove is not a restriction. The role is the abstraction and claude is one
//! implementation of it. Contract: .local/src/agent-run/docs/contract.md.

use std::collections::HashMap;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

pub(crate) mod agent;
pub(crate) mod env;
pub(crate) mod harness;
pub(crate) mod role;
pub(crate) mod route;

use env::CallEnv;
use role::Role;

const USAGE: &str = "usage: agentctl-run [--agent NAME] [--role R] [--route R] [--data-class C] [--harness H]
                    [--schema FILE] [--context lean|full] [--rendered-prompt FILE] [--explain [ROLE]] [ARGS...]
       agentctl-run resolve HARNESS ROLE MODEL ROUTE";

/// How a run ends early: its exit status and the refusal to print (empty: already said).
pub(crate) struct Exit(pub i32, pub String);

/// A refusal: printed as `agentctl-run: <msg>`, exit 78 (EX_CONFIG).
pub(crate) fn die(msg: impl std::fmt::Display) -> Exit {
    Exit(crate::sandbox::EX_CONFIG, msg.to_string())
}

/// The plain assignments of a conf file (a role or route), None when it does not read. One with a
/// command or a value it cannot read without running something is refused: these files were sourced
/// by bash, and a line that only a shell can evaluate must not be read as something else.
/// `env` is what a `$NAME` in one expands from.
pub(crate) fn sourced(f: &Path, env: &CallEnv) -> Result<Option<HashMap<String, String>>, Exit> {
    let Ok(text) = std::fs::read_to_string(f) else {
        return Ok(None);
    };
    let home = agent_core::session::home().display().to_string();
    let var = |k: &str| match k {
        "HOME" => Some(home.clone()),
        _ => env.filled(k),
    };
    let conf = agent_core::conf::read(&text, &var);
    if let Some(line) = conf.command {
        return Err(die(format!(
            "{}: line {line} runs a command; a role or route file holds only assignments",
            f.display()
        )));
    }
    let mut set = HashMap::new();
    for a in conf.set {
        if let Some(u) = a.unread {
            return Err(die(format!("{}: {}: cannot read {u}", f.display(), a.key)));
        }
        set.insert(a.key, a.value);
    }
    Ok(Some(set))
}

/// `$var` when set, else `~/<rel>`.
pub(crate) fn env_dir(var: &str, rel: &str) -> PathBuf {
    crate::env_set(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| agent_core::session::home().join(rel))
}

/// The names in `dir` ending in `suffix`, sorted, each followed by a space.
pub(crate) fn listing(dir: &Path, suffix: &str) -> String {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_suffix(suffix).map(str::to_string)
        })
        .collect();
    names.sort();
    names.iter().map(|n| format!("{n} ")).collect()
}

/// The repo's agent-run dir (its scrub list and shipped routes).
pub(crate) fn lib_dir() -> Option<PathBuf> {
    fleet_base::checkout::local()
        .ok()
        .map(|l| l.join("src/agent-run"))
}

/// Whether `f` is a readable JSON file.
pub(crate) fn json_file(f: &str) -> bool {
    std::fs::read_to_string(f)
        .ok()
        .and_then(|t| fleet_base::json::parse(&t))
        .is_some()
}

pub(crate) fn stdin_tty() -> bool {
    std::io::stdin().is_terminal()
}

/// One call, as the harnesses see it.
pub(crate) struct Call {
    pub role: Role,
    pub args: Vec<String>,
    pub explain: bool,
    /// The lane's sandbox profile file, when it runs sandboxed.
    pub sandbox: Option<String>,
    /// The route it runs on, applied to `env`.
    pub route: route::Route,
    pub env: CallEnv,
    /// The names [`scrub`] took out of the environment.
    pub scrubbed: String,
}

#[derive(Default)]
struct Flags {
    agent: String,
    role: String,
    route: String,
    class: String,
    harness: String,
    schema: String,
    context: String,
    rendered: String,
    explain: bool,
    args: Vec<String>,
}

fn parse(argv: &[String]) -> Result<Flags, Exit> {
    let mut f = Flags::default();
    let mut it = argv.iter().peekable();
    while let Some(a) = it.next() {
        let mut value = |name: &str| {
            it.next()
                .filter(|v| !v.is_empty())
                .cloned()
                .ok_or_else(|| Exit(fleet_base::EX_USAGE, format!("{name} needs a value")))
        };
        match a.as_str() {
            "--agent" => f.agent = value(a)?,
            "--role" => f.role = value(a)?,
            "--route" => f.route = value(a)?,
            "--data-class" => f.class = value(a)?,
            "--harness" => f.harness = value(a)?,
            "--schema" => f.schema = value(a)?,
            "--rendered-prompt" => f.rendered = value(a)?,
            "--context" => {
                f.context = value(a)?;
                if !matches!(f.context.as_str(), "lean" | "full") {
                    return Err(die(format!(
                        "--context '{}' is not lean or full",
                        f.context
                    )));
                }
            }
            "--explain" => {
                f.explain = true;
                if let Some(r) = it.next_if(|n| !n.is_empty() && !n.starts_with('-')) {
                    f.role = r.clone();
                }
            }
            _ => f.args.push(a.clone()),
        }
    }
    Ok(f)
}

/// `-p` with no input after it takes the input from stdin, as claude's print mode does: a prompt passed
/// as an argument is capped at 128 KiB by the kernel (E2BIG), which inbox-triage's outgrew on
/// 2026-11-05.
fn stdin_prompt(args: &mut Vec<String>) {
    let Some(i) = args.iter().position(|a| a == "-p" || a == "--print") else {
        return;
    };
    let bare = args.get(i + 1).is_none_or(|v| v.starts_with('-'));
    if bare && !stdin_tty() {
        let mut text = crate::stdin();
        text.truncate(text.trim_end_matches('\n').len());
        args.insert(i + 1, text);
    }
}

/// The transport scrub: unset every name in scrub.list's [scrub] section for the call. Returns
/// the ones that were set (names only, never values; empty is the proof it ran and found none). An
/// unreadable list refuses the run: a scrub that can skip itself is silent egress.
fn scrub(env: &mut CallEnv) -> Result<String, Exit> {
    let list = crate::env_set("AGENTCTL_SCRUB_LIST")
        .map(PathBuf::from)
        .or_else(|| lib_dir().map(|d| d.join("lib/scrub.list")));
    let text = list
        .as_ref()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .ok_or_else(|| {
            die(format!(
                "the transport scrub list is unreadable: {}",
                list.map(|f| f.display().to_string()).unwrap_or_default()
            ))
        })?;
    let mut scrubbed = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line == "[scrub]";
            continue;
        }
        let name: String = line
            .split('#')
            .next()
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        // No variable can have `=` or NUL in its name, so there is none to scrub.
        if !inside || name.is_empty() || name.contains(['=', '\0']) {
            continue;
        }
        let was = env.filled(&name).is_some();
        env.unset(&name);
        if was {
            scrubbed.push(name);
        }
    }
    Ok(scrubbed.join(" "))
}

pub fn main(argv: &[String]) -> i32 {
    if argv.first().map(String::as_str) == Some("resolve") {
        return resolve(&argv[1..]);
    }
    if matches!(argv.first().map(String::as_str), Some("-h" | "--help")) {
        println!("{USAGE}");
        return 0;
    }
    match run(argv) {
        Ok(rc) => rc,
        Err(Exit(rc, msg)) => {
            if !msg.is_empty() {
                eprintln!("agentctl-run: {msg}");
            }
            rc
        }
    }
}

fn run(argv: &[String]) -> Result<i32, Exit> {
    let mut f = parse(argv)?;
    let mut env = CallEnv::default();
    let mut role_name = env
        .filled("ROLE")
        .unwrap_or_else(|| env.get("AGENTCTL_ROLE"));
    // MODEL is the conf key (environment on a supervised runner); AGENTCTL_MODEL, the per-call
    // override, wins over it.
    let mut model = env
        .filled("AGENTCTL_MODEL")
        .unwrap_or_else(|| env.get("MODEL"));
    let mut harness = [
        f.harness.clone(),
        env.get("HARNESS"),
        env.get("AGENTCTL_HARNESS"),
    ]
    .into_iter()
    .find(|h| !h.is_empty())
    .unwrap_or_else(|| "claude".into());
    stdin_prompt(&mut f.args);
    // A parent agent's, which only the agent load below may set for this call.
    env.unset("AGENT_CALL_CONTEXT");
    let loaded = load_agent(&mut f, &mut role_name, &mut model, &mut harness, &mut env)?;
    env.set("AGENTCTL_MODEL", &model);
    if !f.role.is_empty() {
        role_name = f.role.clone();
    }
    call_flags(&f, &harness, &mut env)?;
    let declared = declare_and_scrub(&mut env)?;

    let role = role::load(&role_name, &env)?;
    // The lane sandbox fails closed the same way: a named profile that does not read refuses here.
    let lane =
        crate::sandbox::load_lane(&role.sandbox_profile, &role.gh_token_file, Path::new("."))
            .map_err(|w| refuse(&env, &role.name, &harness, &w))?;
    gh_token(&role.gh_token_file, lane.is_some(), &mut env);

    let (route, class) = routed(&declared, &role.route, &harness, &mut env)?;
    harness_check(&harness, &f.agent, &env)?;
    if harness == "claude" {
        launch_env(&mut env);
    }
    let call = Call {
        role,
        args: f.args,
        explain: f.explain,
        sandbox: lane.as_ref().map(|(file, _)| file.clone()),
        route,
        env,
        scrubbed: declared.scrubbed,
    };
    let held = enforce(&harness, &call, lane.as_ref().map(|(_, p)| p))?;
    launch(&harness, call, &held, &class, &model, loaded.as_ref())
}

/// claude's launch environment (`agent-core telemetry`), for a caller that does not hold it.
fn launch_env(env: &mut CallEnv) {
    let dir = std::env::current_dir().unwrap_or_default();
    let add = crate::core_cli::telemetry::headless(
        &|k| env.var(k),
        &agent_core::session::home(),
        &dir.to_string_lossy(),
    );
    for (k, v) in add {
        env.set(&k, &v);
    }
}

/// ROUTE, then the interlock, BEFORE the harness is chosen: the harness is never invoked on a
/// refused pair. The applied route and the call's data class.
fn routed(
    declared: &Declared,
    role_route: &str,
    harness: &str,
    env: &mut CallEnv,
) -> Result<(route::Route, String), Exit> {
    let mut route = route::load(&route::resolve(&declared.route, role_route, harness), env)?;
    let class = env.get_or("AGENTCTL_DATA_CLASS", "personal");
    route.from = match declared.from {
        "" if role_route.is_empty() => "built-in default",
        "" => "role default",
        from => from,
    };
    route.check_pair(&class, harness)?;
    route.apply(env)?;
    Ok((route, class))
}

/// A refusal recorded against this call's agent, exit 78.
fn refuse(env: &CallEnv, role: &str, harness: &str, why: &str) -> Exit {
    crate::sandbox::record_refusal(&env.name(), role, harness, why);
    Exit(crate::sandbox::EX_CONFIG, why.to_string())
}

/// Contract rule 3: a harness that cannot enforce the role's denials stops the run, and one that
/// cannot hold the lane sandbox refuses rather than run it open. Returns what the sandbox holds.
fn enforce(
    harness: &str,
    call: &Call,
    lane: Option<&fleet_base::json::Value>,
) -> Result<harness::Held, Exit> {
    if let Err(why) = harness::supports(harness, call) {
        if !why.is_empty() {
            eprintln!("{why}");
        }
        return Err(die(format!("harness '{harness}' cannot enforce role '{}'. Refusing to run.\nRunning anyway would mean the role's denials silently do not apply - see\ndocs/contract.md, rule 3.", call.role.name)));
    }
    let Some(p) = lane else {
        return Ok(harness::Held::default());
    };
    harness::sandbox(harness, call, p).map_err(|w| {
        let why = if w.is_empty() { String::new() } else { format!(": {w}") };
        let profile = &call.role.sandbox_profile;
        refuse(&call.env, &call.role.name, harness, &format!("harness '{harness}' cannot enforce lane sandbox '{profile}'{why}. Refusing to run unsandboxed."))
    })
}

/// Contract rule 4, then the budget and the harness (or the audit under --explain).
fn launch(
    harness: &str,
    mut call: Call,
    held: &harness::Held,
    class: &str,
    model: &str,
    loaded: Option<&agent::Agent>,
) -> Result<i32, Exit> {
    // A role that demands model-family independence from the work's author does not run on the
    // author's family, and refuses on any doubt.
    call.role.family_check(model, &call.env)?;
    // The model the family check approved is the model the harness runs.
    let run_model = call.role.run_model(model, &call.env);
    call.env.set_some("ANTHROPIC_MODEL", &run_model);
    let caps = call.env.caps();
    let proof = call.env.proof();
    if call.explain {
        print!("{}", explain(&call, loaded, class, &run_model)?);
        println!("{}", crate::budget::explain(&proof, &caps));
        println!("{}", excludes(&call.role, &call.env));
        return harness::exec(harness, &call, held);
    }
    crate::budget::check(&proof, &caps, &[]).map_err(|line| {
        eprintln!("{line}");
        Exit(fleet_base::EX_TEMPFAIL, String::new())
    })?;
    harness::exec(harness, &call, held)
}

/// --agent: the conf is the definition. Its ROLE, MODEL, ROUTE, DATA_CLASS, SOURCE and HARNESS
/// replace whatever a parent runner's conf left in the environment; only this call's own flags
/// still win over it.
fn load_agent(
    f: &mut Flags,
    role_name: &mut String,
    model: &mut String,
    harness: &mut String,
    env: &mut CallEnv,
) -> Result<Option<agent::Agent>, Exit> {
    if f.agent.is_empty() {
        if !f.rendered.is_empty() {
            return Err(die(
                "--rendered-prompt needs --agent: the file must be one of its conf's PROMPT files",
            ));
        }
        return Ok(None);
    }
    let mut a = agent::load(&f.agent, env)?;
    if !f.explain {
        agent::enabled_check(&f.agent)?;
    }
    role_name.clone_from(&a.role);
    model.clone_from(&a.model);
    for (k, v) in [
        ("ROUTE", &a.route),
        ("DATA_CLASS", &a.data_class),
        ("SOURCE", &a.source),
    ] {
        if v.is_empty() {
            env.unset(k);
        } else {
            env.set(k, v);
        }
    }
    env.unset("AGENTCTL_ROUTE");
    env.unset("AGENTCTL_DATA_CLASS");
    if !a.harness.is_empty() && f.harness.is_empty() {
        harness.clone_from(&a.harness);
    }
    env.set("AGENTCTL_AGENT", &f.agent);
    env.set("AGENTCTL_NAME", &f.agent);
    if !f.rendered.is_empty() {
        a.rendered(&f.rendered)?;
    }
    a.prompt_check()?;
    a.export(env);
    // raw sends the PROMPT file as the system message itself
    if !f.explain && harness != "raw" {
        a.prompt_args(&mut f.args)?;
    }
    Ok(Some(a))
}

/// This call's --route, --data-class, --schema and --context, over the conf's.
fn call_flags(f: &Flags, harness: &str, env: &mut CallEnv) -> Result<(), Exit> {
    env.set_some("AGENTCTL_ROUTE", &f.route);
    env.set_some("AGENTCTL_DATA_CLASS", &f.class);
    // --schema: this call's reply shape, over the conf's SCHEMA (a caller that knows how many
    // verdicts this call must return says it here).
    if !f.schema.is_empty() {
        if !json_file(&f.schema) {
            return Err(die(format!(
                "--schema {} is not a readable JSON file",
                f.schema
            )));
        }
        env.set("AGENT_SCHEMA", &f.schema);
    }
    match f.context.as_str() {
        "lean" => env.set("AGENT_CALL_CONTEXT", "lean"),
        "full" => env.unset("AGENT_CALL_CONTEXT"),
        _ => {}
    }
    // CALL_CONTEXT=lean is expressed only as claude flags.
    if let Some(c) = env
        .filled("AGENT_CALL_CONTEXT")
        .filter(|_| harness != "claude")
    {
        let who = if f.agent.is_empty() {
            String::new()
        } else {
            format!("agent '{}' ", f.agent)
        };
        return Err(die(format!("{who}CALL_CONTEXT={c} (its conf or --context) needs the claude harness, not '{harness}'")));
    }
    Ok(())
}

/// What the call declared before the scrub, and what the scrub took.
struct Declared {
    route: String,
    /// Where the route was named, empty when nothing named one.
    from: &'static str,
    scrubbed: String,
}

/// TRANSPORT SCRUB: unconditional, and BEFORE the role loads, since the run model falls back to
/// ANTHROPIC_MODEL and an ambient model id must not satisfy the family check (contract rule 4).
/// The declaration is read first: on a supervised runner the conf arrives as environment too, and
/// where it came from is kept, so the audit line does not report every conf route as --route.
fn declare_and_scrub(env: &mut CallEnv) -> Result<Declared, Exit> {
    let (route, from) = match (env.filled("AGENTCTL_ROUTE"), env.filled("ROUTE")) {
        (Some(r), _) => (r, "--route / $AGENTCTL_ROUTE"),
        (None, Some(r)) => (r, "$ROUTE (agent .conf)"),
        (None, None) => (String::new(), ""),
    };
    let class = env
        .filled("AGENTCTL_DATA_CLASS")
        .unwrap_or_else(|| env.get("DATA_CLASS"));
    let scrubbed = scrub(env)?;
    env.set("AGENTCTL_ROUTE", &route);
    env.set("AGENTCTL_DATA_CLASS", &class);
    Ok(Declared {
        route,
        from,
        scrubbed,
    })
}

/// GH_TOKEN_FILE: the lane's own repo-scoped token. A sandboxed lane cannot read gh's login and
/// must not inherit a broad token either, so without its own file it gets none.
fn gh_token(file: &str, sandboxed: bool, env: &mut CallEnv) {
    if !file.is_empty() {
        let t = std::fs::read_to_string(file).unwrap_or_default();
        env.set("GH_TOKEN", &t.split_whitespace().collect::<String>());
        env.unset("GITHUB_TOKEN");
        env.unset("GH_TOKEN_FILE");
    } else if sandboxed {
        env.unset("GH_TOKEN");
        env.unset("GITHUB_TOKEN");
    }
}

/// A known harness, and one that can hold a reply to a schema when the call has one: elsewhere
/// the caller would parse prose.
fn harness_check(harness: &str, agent: &str, env: &CallEnv) -> Result<(), Exit> {
    if env.filled("AGENT_SCHEMA").is_some() && !matches!(harness, "claude" | "codex" | "agy") {
        return Err(die(format!("agent '{agent}' has a SCHEMA, which needs the claude, codex or agy harness, not '{harness}'")));
    }
    if !harness::NAMES.contains(&harness) {
        return Err(die(format!(
            "unknown harness '{harness}'.\nAvailable: {} ",
            harness::NAMES.join(" ")
        )));
    }
    Ok(())
}

/// The resolved invocation, `--explain`'s audit lines up to the budget.
fn explain(
    call: &Call,
    a: Option<&agent::Agent>,
    class: &str,
    model: &str,
) -> Result<String, Exit> {
    let r = &call.role;
    let or_none = |v: &str| {
        if v.is_empty() {
            "(none)".to_string()
        } else {
            v.to_string()
        }
    };
    let mut s = String::new();
    if let Some(a) = a {
        let kind = if a.kind.is_empty() { "?" } else { &a.kind };
        s += &format!("agent:       {} ({kind})\n", a.name);
        let prompt = match a.prompt.as_str() {
            "" => String::new(),
            p => format!(
                "{p}  sha {}{}",
                &a.sha[..a.sha.len().min(12)],
                if a.rendered {
                    "  (rendered by the caller)"
                } else {
                    ""
                }
            ),
        };
        s += &format!("prompt:      {prompt}\n");
        if a.prompts.len() > 1 {
            s += &format!("prompts:     {}\n", a.prompts.join(" "));
        }
        s += &format!("schema:      {}\n", or_none(&call.env.get("AGENT_SCHEMA")));
        s += &format!("delay rules: {}\n", or_none(&a.delay_rules));
        s += &format!("call log:    {}\n", crate::calls::path().display());
    }
    let pinned = if r.model.is_empty() {
        ""
    } else {
        "  (pinned by role)"
    };
    s += &format!(
        "role:        {}\ndescription: {}\nwrite:       {}\ntask:        {}\nbash:        {}\nmcp set:     {}\ndenied:      {}\nmodel:       {model}{pinned}\nfamily:      {}\n",
        r.name, r.desc, r.write, r.task, r.bash, r.mcp, r.denied_tools(), role::family_of(model)
    );
    s += &format!("env scrubbed: {}\n", or_none(&call.scrubbed));
    s += &match &call.sandbox {
        Some(file) => format!("sandbox:     {}  ({file})\n", r.sandbox_profile),
        None => "sandbox:     (none - this lane runs unsandboxed)\n".into(),
    };
    s += &call.route.explain(class, &call.env)?;
    Ok(s)
}

/// The family exclusion lines, printed even when there is none: a run WITHOUT one is visibly
/// unconstrained rather than quiet about it.
fn excludes(r: &Role, env: &CallEnv) -> String {
    let mut s = match r.family_exclude.as_str() {
        "" => "excludes:    (none - this role may run on ANY model family)".to_string(),
        "author" => format!(
            "excludes:    author -> {}",
            role::family_of(&env.get("AGENT_AUTHOR_FAMILY"))
        ),
        e => format!("excludes:    {e}"),
    };
    if r.write == "no" && r.bash == "yes" {
        s += "\nCAVEAT:      write is denied but bash is granted, and bash can still write\n             via redirection. Constrains shape, not proven harmless.";
    }
    s
}

/// `resolve HARNESS ROLE MODEL ROUTE`: one runner's resolved model, route and route keys as a JSON
/// object, for `agentctl list --json`. A role that does not load leaves its pins unknown and says
/// why in role_error, rather than guessing.
fn resolve(args: &[String]) -> i32 {
    let [harness, role_name, model, declared] = args else {
        eprintln!("{USAGE}");
        return fleet_base::EX_USAGE;
    };
    let env = CallEnv::default();
    let (role, role_error) = match role_name.as_str() {
        "" => (Role::default(), String::new()),
        n => match role::load(n, &env) {
            Ok(r) => (r, String::new()),
            Err(Exit(_, msg)) => (Role::default(), format!("agentctl-run: {msg}")),
        },
    };
    let model = [role.model.as_str(), model]
        .into_iter()
        .find(|m| !m.is_empty())
        .unwrap_or("");
    let name = route::resolve(declared, &role.route, harness);
    let r = route::read(&name, &env).ok().flatten();
    let get = |k: &str| {
        r.as_ref()
            .and_then(|r| r.set.get(k).cloned())
            .unwrap_or_default()
    };
    let rmodel = match get("ROUTE_MODEL_RAW") {
        m if m.is_empty() => get("ROUTE_MODEL_CLAUDE"),
        m => m,
    };
    let or_null = |s: &str| fleet_base::json::str_or_null(s);
    let out = fleet_base::json::Value::obj(vec![
        ("model", or_null(model)),
        ("route", fleet_base::json::Value::Str(name.clone())),
        ("route_transport", or_null(&get("ROUTE_TRANSPORT"))),
        ("route_model", or_null(&rmodel)),
        ("route_key", or_null(&get("ROUTE_KEY_SOURCE"))),
        ("route_payer", or_null(&get("ROUTE_PAYER"))),
        ("role_error", or_null(&role_error)),
    ]);
    println!("{}", out.to_json());
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use env::given;
    use fleet_base::test_util::{calls::Script, write, Scratch};

    fn s(a: &[&str]) -> Vec<String> {
        a.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn flags_are_taken_and_the_rest_passed_through() {
        let f = parse(&s(&[
            "--role",
            "build",
            "-p",
            "hi",
            "--explain",
            "observe",
            "--max-turns",
            "3",
        ]))
        .ok()
        .unwrap();
        assert_eq!(f.role, "observe");
        assert!(f.explain);
        assert_eq!(f.args, s(&["-p", "hi", "--max-turns", "3"]));
        let f = parse(&s(&["--explain", "--role", "x"])).ok().unwrap();
        assert_eq!(f.role, "x");
        assert!(matches!(
            parse(&s(&["--context", "wide"])),
            Err(Exit(78, _))
        ));
        assert!(matches!(parse(&s(&["--agent"])), Err(Exit(64, _))));
    }

    #[test]
    fn excludes_says_none_and_the_bash_caveat() {
        let r = Role {
            write: "no".into(),
            bash: "yes".into(),
            ..Role::default()
        };
        let e = excludes(&r, &CallEnv::default());
        assert!(e.starts_with("excludes:    (none"));
        assert!(e.contains("CAVEAT"));
    }

    #[test]
    fn the_scrub_names_what_was_set_and_takes_it_from_the_call() {
        let t = Script::new();
        let d = Scratch::new("run-scrub");
        let list = d.join("scrub.list");
        write(
            &list,
            "[scrub]\nRUN_T_KEY # a key\nRUN_T_NONE\n[not-transport]\nRUN_T_KEPT\n",
        );
        t.env("AGENTCTL_SCRUB_LIST", &list.display().to_string())
            .env("RUN_T_KEY", "k")
            .env("RUN_T_KEPT", "v")
            .env("ROUTE", "r1")
            .env("DATA_CLASS", "work");
        let mut env = CallEnv::default();
        let d = declare_and_scrub(&mut env).ok().unwrap();
        assert_eq!(d.scrubbed, "RUN_T_KEY");
        assert_eq!((d.route.as_str(), d.from), ("r1", "$ROUTE (agent .conf)"));
        assert_eq!(env.filled("RUN_T_KEY"), None);
        assert_eq!(env.get("RUN_T_KEPT"), "v");
        let cmd = env.command("x");
        assert_eq!(given(&cmd, "RUN_T_KEY"), Some(None));
        assert_eq!(given(&cmd, "RUN_T_NONE"), Some(None));
        assert_eq!(given(&cmd, "RUN_T_KEPT"), None);
        assert_eq!(given(&cmd, "AGENTCTL_ROUTE"), Some(Some("r1".into())));
        assert_eq!(
            given(&cmd, "AGENTCTL_DATA_CLASS"),
            Some(Some("work".into()))
        );
    }

    #[test]
    fn a_call_s_flags_win_over_what_the_environment_declares() {
        let t = Script::new();
        t.env("AGENTCTL_ROUTE", "ambient")
            .env("AGENT_CALL_CONTEXT", "");
        let f = Flags {
            route: "mine".into(),
            context: "lean".into(),
            ..Flags::default()
        };
        let mut env = CallEnv::default();
        assert!(call_flags(&f, "claude", &mut env).is_ok());
        assert_eq!(env.get("AGENTCTL_ROUTE"), "mine");
        assert_eq!(env.get("AGENT_CALL_CONTEXT"), "lean");
        assert!(call_flags(&f, "codex", &mut env).is_err());
    }

    #[test]
    fn a_lane_s_own_token_replaces_the_broad_ones() {
        let d = Scratch::new("run-gh-token");
        let file = d.join("token");
        write(&file, "ghp_x\n");
        let mut env = CallEnv::default();
        gh_token(&file.display().to_string(), true, &mut env);
        let cmd = env.command("x");
        assert_eq!(given(&cmd, "GH_TOKEN"), Some(Some("ghp_x".into())));
        assert_eq!(given(&cmd, "GITHUB_TOKEN"), Some(None));
        assert_eq!(given(&cmd, "GH_TOKEN_FILE"), Some(None));
        let mut env = CallEnv::default();
        gh_token("", true, &mut env);
        assert_eq!(given(&env.command("x"), "GH_TOKEN"), Some(None));
        let mut env = CallEnv::default();
        gh_token("", false, &mut env);
        assert_eq!(given(&env.command("x"), "GH_TOKEN"), None);
    }
}
