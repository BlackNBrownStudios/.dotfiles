//! A shell conf (`KEY=value` lines agentctl sources) read without a shell, a value quoted for one
//! (`shell_quote`), and the one link built from one: the Langfuse sessions page. hub-core's fleet tab
//! and `agent-ask trace` read them here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// `s` trimmed, with one level of matching `"` or `'` quotes removed.
pub fn unquote(s: &str) -> &str {
    let s = s.trim();
    s.strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
        .unwrap_or(s)
}

/// `s` as one shell word for a line a shell reads, `printf %q` style: bare when every byte is safe,
/// else backslashed, or `$'...'` when it holds a control character.
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    // `#` and `~` are special only as a word's first byte, as bash's %q has them.
    let safe = |i: usize, c: char| {
        c.is_ascii_alphanumeric()
            || "_./-,:=+@%".contains(c)
            || !c.is_ascii()
            || (i > 0 && (c == '#' || c == '~'))
    };
    if s.chars().any(|c| c.is_control()) {
        let mut out = String::from("$'");
        for c in s.chars() {
            match c {
                '\'' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                c if c.is_control() => out.push_str(&format!("\\{:03o}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('\'');
        return out;
    }
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        if !safe(i, c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// One `KEY=value` a conf sets, as the shell that sources it reads it.
#[derive(Debug, PartialEq)]
pub struct Assigned {
    pub key: String,
    /// The value; where `unread` is set, the text the shell would have evaluated is left in it.
    pub value: String,
    /// Why the value is not what the shell would set (`$(...)`, a variable nothing sets). A reader
    /// that acts on the value refuses it; one that shows it shows the text.
    pub unread: Option<String>,
}

/// A conf as `read` has it.
#[derive(Debug, Default)]
pub struct Conf {
    pub set: Vec<Assigned>,
    /// The number of the first line that is more than assignments (`if ...`, `[ x ] && A=1`,
    /// `. other.conf`, a quote no line closes). It may set or skip any key, so a reader that acts on
    /// a value refuses the conf. Never its text, which may hold a secret and ends in a page's errors.
    pub command: Option<usize>,
}

/// Whether a conf key names a value no page may show.
pub fn secret(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    k.contains("SECRET")
        || k.contains("PASSWORD")
        || k == "TOKEN"
        || k.ends_with("_TOKEN")
        || k.ends_with("_KEY")
}

/// What a name holds, and why that is not what the shell has.
type Held = (String, Option<String>);

/// A conf's (or a role's) assignments as the shell sources them, in file order, with no shell: quotes
/// and backslashes undone, a trailing comment dropped, a quoted value read on to the line that
/// closes it, `~`, `$NAME` and `${NAME}` filled from the lines above, else from `var`. What only a
/// shell can evaluate is marked `unread`, and so is a value built from one, never guessed. A quote no
/// later line closes costs only its own line. A line that is not an assignment is skipped, and the
/// first one that is a command is kept as `command`.
pub fn read(text: &str, var: &dyn Fn(&str) -> Option<String>) -> Conf {
    read_filling(text, var, |_| true)
}

/// `read`, where a name `fills` refuses is left in the value as its text, as one nothing sets is.
fn read_filling(text: &str, var: &dyn Fn(&str) -> Option<String>, fills: fn(&str) -> bool) -> Conf {
    let mut out: Vec<Assigned> = vec![];
    let mut command: Option<usize> = None;
    let mut rest = text;
    // the first assignment of the simple command being read: a command word after it unsets them all
    let mut cmd = 0;
    let mut exporting = false; // that command is `export`, whose bare names are no command word
    while !rest.is_empty() {
        let l = rest.trim_start();
        let (line, below) = l.split_once('\n').unwrap_or((l, ""));
        let line_no = 1 + text[..text.len() - l.len()].matches('\n').count();
        let exported = after_export(l).filter(|_| cmd == out.len());
        exporting = exported.is_some() || (exporting && cmd < out.len());
        let l = exported.map_or(l, |names| past_names(names));
        if exported.is_some() && (l.is_empty() || l.starts_with(['\n', '#', ';'])) {
            rest = l.strip_prefix(';').unwrap_or(l);
            continue;
        }
        let Some((key, append, at)) = assigned_name(l) else {
            if !line.is_empty() && !line.starts_with('#') {
                command.get_or_insert(line_no);
            }
            rest = below;
            cmd = out.len();
            continue;
        };
        let known = |n: &str| held(n, &out, var).filter(|_| fills(n));
        let mut w = word(at, &known);
        if let Some((v, why)) = known(key).filter(|_| append) {
            w.value = v + &w.value;
            w.unread = why.or(w.unread);
        }
        if w.open {
            command.get_or_insert(line_no);
        }
        let mut after = blanks(w.rest);
        if exporting {
            after = past_names(after);
        }
        rest = after;
        out.push(Assigned {
            key: key.to_string(),
            value: w.value,
            unread: w.unread,
        });
        if after.is_empty() || after.starts_with(['\n', '#']) {
            cmd = out.len();
        } else if let Some(next) = after.strip_prefix(';') {
            rest = next;
            cmd = out.len();
        } else if assigned_name(after).is_none() {
            command.get_or_insert(line_no);
            rest = run_with(&mut out[cmd..], at);
            cmd = out.len();
        }
    }
    Conf { set: out, command }
}

/// What `name` holds: its last value in `above`, else what `var` knows of it.
fn held(name: &str, above: &[Assigned], var: &dyn Fn(&str) -> Option<String>) -> Option<Held> {
    let last = above.iter().rev().find(|a| a.key == name);
    last.map(|a| (a.value.clone(), a.unread.clone()))
        .or_else(|| var(name).map(|v| (v, None)))
}

/// `s` past its leading blanks, a line continuation (`\` at a line's end) being one.
fn blanks(s: &str) -> &str {
    let mut s = s;
    loop {
        s = s.trim_start_matches([' ', '\t', '\r']);
        match s.strip_prefix("\\\n") {
            Some(next) => s = next,
            None => return s,
        }
    }
}

/// The text after an `export` that `l` starts with, a blank or a line continuation between.
fn after_export(l: &str) -> Option<&str> {
    let after = l.strip_prefix("export")?;
    let next = blanks(after);
    (next.len() < after.len()).then_some(next)
}

/// `s` past the bare names it starts with (`B C` in `export A=1 B C`), which `export` hands on and
/// sets nothing for.
fn past_names(s: &str) -> &str {
    let mut s = s;
    loop {
        let next = s.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        let ends = next.is_empty()
            || next.starts_with(|c: char| c == ';' || c.is_ascii_whitespace())
            || next.starts_with("\\\n");
        if next.len() == s.len() || !ends {
            return s;
        }
        s = blanks(next);
    }
}

/// `A=x word`: the shell runs `word` with `set` for it alone, so each is unread and the last keeps
/// its whole line, `at` being the text after its `=`. The text after that line.
fn run_with<'a>(set: &mut [Assigned], at: &'a str) -> &'a str {
    let (line, next) = at.split_once('\n').unwrap_or((at, ""));
    if let Some(last) = set.last_mut() {
        last.value = line.trim().to_string();
    }
    for a in set {
        a.unread
            .get_or_insert("the shell reads more than an assignment on its line".into());
    }
    next
}

/// `NAME=` or `NAME+=` at the start of `l`: the name, whether it appends, and the text after the `=`.
fn assigned_name(l: &str) -> Option<(&str, bool, &str)> {
    let (k, v) = l.split_once('=')?;
    let name = k.strip_suffix('+').unwrap_or(k);
    let is_name = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    is_name.then_some((name, name.len() < k.len(), v))
}

/// A value's one shell word, why it is not evaluated whole, and the text after it.
struct Word<'a> {
    value: String,
    unread: Option<String>,
    rest: &'a str,
    /// It opens a quote no line closes, so it is only the rest of its line.
    open: bool,
}

/// The shell word `s` starts with, its variables filled from `var`.
fn word<'a>(s: &'a str, var: &dyn Fn(&str) -> Option<Held>) -> Word<'a> {
    let mut w = Word {
        value: String::new(),
        unread: None,
        rest: s,
        open: false,
    };
    let mut quote: Option<char> = None;
    let mut tilde = true; // an unquoted `~` here names a home: the value's start, or after a `:`
    while let Some(c) = w.rest.chars().next() {
        let at = w.rest;
        w.rest = &at[c.len_utf8()..];
        let home = std::mem::replace(&mut tilde, quote.is_none() && c == ':');
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some('\''), _) => w.value.push(c),
            (None, '"' | '\'') => quote = Some(c),
            (_, '\\') => w.escape(quote.is_some()),
            (_, '$') => w.dollar(quote.is_some(), var),
            (_, '`') => {
                w.keep(c, "only a shell can run its backticks");
                w.take(closed(w.rest, 0, b'`').unwrap_or(0));
            }
            (None, '~') if home => w.home(var),
            (None, _) if ends_word(c) => {
                w.rest = at;
                break;
            }
            _ => w.value.push(c),
        }
    }
    if quote.is_some() {
        let (line, next) = s.split_once('\n').unwrap_or((s, ""));
        w = Word {
            value: line.trim().to_string(),
            unread: Some("it opens a quote no line closes".into()),
            rest: next,
            open: true,
        };
    }
    w
}

/// The special characters of a word, each read with `rest` just past it.
impl Word<'_> {
    /// `c` as it stands, and why the word is not what the shell would set (the first reason stays).
    fn keep(&mut self, c: char, why: &str) {
        self.value.push(c);
        self.unread.get_or_insert_with(|| why.into());
    }

    /// The next `n` bytes as they stand.
    fn take(&mut self, n: usize) {
        let (as_is, rest) = self.rest.split_at(n);
        self.value.push_str(as_is);
        self.rest = rest;
    }

    /// What `name` holds, and that it is not what the shell has when `name` itself is not.
    fn fill(&mut self, name: &str, (value, why): Held) {
        self.value.push_str(&value);
        if let Some(why) = why {
            self.unread
                .get_or_insert_with(|| format!("${name} cannot be read: {why}"));
        }
    }

    /// A backslash: the next character bare, or both where double quotes leave them.
    fn escape(&mut self, quoted: bool) {
        let Some(n) = self.rest.chars().next() else {
            self.value.push('\\');
            return;
        };
        self.rest = &self.rest[n.len_utf8()..];
        if quoted && !"$`\"\\\n".contains(n) {
            self.value.push('\\');
        }
        if n != '\n' {
            self.value.push(n);
        }
    }

    /// A `$`: the variable it names, else the `$` itself, marked when a shell would evaluate it.
    fn dollar(&mut self, quoted: bool, var: &dyn Fn(&str) -> Option<Held>) {
        let (name, after) = var_name(self.rest);
        let Some(name) = name else {
            let special = |n: char| "({@*#?$!-0123456789".contains(n);
            let ansi = |n: char| !quoted && (n == '"' || n == '\'');
            if self.rest.starts_with(|n| special(n) || ansi(n)) {
                self.keep('$', "only a shell can evaluate its `$`");
                self.take(group(self.rest));
            } else {
                self.value.push('$');
            }
            return;
        };
        if let Some(held) = var(name) {
            self.fill(name, held);
        } else {
            self.keep('$', &format!("${name} is not set"));
            self.take(self.rest.len() - after.len());
        }
        self.rest = after;
    }

    /// A `~` where a home may stand: the home when it is the whole name, as in `~/x`.
    fn home(&mut self, var: &dyn Fn(&str) -> Option<Held>) {
        let next = self.rest.chars().next();
        let whole = next.is_none_or(|n| n == '/' || n == ':' || ends_word(n));
        match var("HOME").filter(|_| whole) {
            Some(h) => self.fill("HOME", h),
            None => self.keep('~', "its `~` names no home known here"),
        }
    }
}

/// The length of the `(...)`, `{...}` or `'...'` (of a `$'...'`) that `s` opens with; 0 when it opens none or never closes it. A shell reads it as one part of the word, spaces and all.
fn group(s: &str) -> usize {
    let end = match s.as_bytes().first() {
        Some(b'(') => closed(s, 1, b')'),
        Some(b'{') => closed(s, 1, b'}'),
        Some(b'\'') => closed(s, 1, b'\''),
        _ => None,
    };
    end.unwrap_or(0)
}

/// Just past the `close` that ends the part of `s` read from `i`; None when nothing does. One that is
/// escaped, quoted or in a part nested in this one ends nothing. A `'` quotes in a `${...}` that
/// stands in double quotes too, and is a plain character only straight in them. In a `(...)`, a comment
/// is passed over and a `)` in a `case` ends its pattern.
fn closed(s: &str, mut i: usize, close: u8) -> Option<usize> {
    let b = s.as_bytes();
    let shell = close == b')';
    let mut cases = 0;
    while let Some(&c) = b.get(i) {
        i += 1;
        match c {
            _ if c == close && cases == 0 => return Some(i),
            b'\\' => i += 1,
            // these end at the next bare one, whatever is between
            _ if close == b'`' || close == b'\'' => {}
            b'#' if shell && b" \t\n(;&|".contains(&b[i - 2]) => i += s[i..].find('\n')?,
            b'c' if shell && runs(s, i - 1, "case") => cases += 1,
            b'e' if cases > 0 && runs(s, i - 1, "esac") => cases -= 1,
            b'\'' if close != b'"' => i += s[i..].find('\'')? + 1,
            b'"' | b'`' => i = closed(s, i, c)?,
            b'$' if b
                .get(i)
                .is_some_and(|n| b"({".contains(n) || (*n == b'\'' && close != b'"')) =>
            {
                i += group(&s[i..]).max(1)
            }
            b'(' if shell => i = closed(s, i, close)?,
            _ => {}
        }
    }
    None
}

/// Whether the command word `word` stands at `i` of `s`: a command starts there and it is the whole word.
fn runs(s: &str, i: usize, word: &str) -> bool {
    let whole = s.as_bytes()[i..]
        .strip_prefix(word.as_bytes())
        .is_some_and(|next| next.first().is_none_or(|&n| ends_word(n.into())));
    let before = s.as_bytes()[..i].trim_ascii_end();
    whole
        && (s.as_bytes()[before.len()..i].contains(&b'\n')
            || matches!(before.last(), Some(b'(' | b')' | b';' | b'|' | b'&')))
}

/// Whether an unquoted `c` ends a shell word.
fn ends_word(c: char) -> bool {
    c.is_ascii_whitespace() || ";&|<>()".contains(c)
}

/// The variable a `$` names, `NAME` or `{NAME}`, and the text after it; None for any other `$`.
fn var_name(s: &str) -> (Option<&str>, &str) {
    let braced = s.strip_prefix('{');
    let t = braced.unwrap_or(s);
    let end = t
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(t.len());
    let (name, after) = t.split_at(end);
    let after = match braced {
        Some(_) => after.strip_prefix('}'),
        None => Some(after),
    };
    match after {
        Some(a) if !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) => {
            (Some(name), a)
        }
        _ => (None, s),
    }
}

/// `read` for a reader that shows the values or takes them as text: each key and value in file order,
/// `$HOME` the one variable known from outside the file. A page masks a `secret` by its key alone, so
/// one that another value names stays `$NAME` there.
pub fn assignments(text: &str, home: &str) -> Vec<(String, String)> {
    let var = |n: &str| (n == "HOME").then(|| home.to_string());
    read_filling(text, &var, |n| !secret(n))
        .set
        .into_iter()
        .map(|a| (a.key, a.value))
        .collect()
}

/// The `assignments` for the keys asked for; a later line wins, as in the shell.
pub fn kv(text: &str, keys: &[&str], home: &str) -> HashMap<String, String> {
    assignments(text, home)
        .into_iter()
        .filter(|(k, _)| keys.contains(&k.as_str()))
        .collect()
}

/// The runner confs: `$AGENTCTL_CONF_DIR`, else `~/.config/agentctl/agents`.
pub fn runner_dir() -> PathBuf {
    crate::paths::env_path("AGENTCTL_CONF_DIR")
        .unwrap_or_else(|| crate::session::home().join(".config/agentctl/agents"))
}

/// `name` in runner `id`'s conf (`<runner_dir>/<id>.conf`), read as sourcing it sets it, a later
/// line winning. The conf line is a runner tunable's one home, changed by a PR to it. Err names the
/// file, so a missing conf or line never becomes a value the reader made up.
pub fn runner_value(id: &str, name: &str) -> Result<String, String> {
    runner_value_in(&runner_dir(), id, name)
}

/// `runner_value` over the confs in `dir`.
pub fn runner_value_in(dir: &Path, id: &str, name: &str) -> Result<String, String> {
    let path = dir.join(format!("{id}.conf"));
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let home = crate::session::home();
    kv(&text, &[name], &home.to_string_lossy())
        .remove(name)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("{} sets no {name}", path.display()))
}

/// `<SO_LF_URL>/project/<SO_LF_PROJECT>/sessions/` from nightly-measure.conf; empty when either
/// is unset. A session's page is this plus its id.
pub fn langfuse_sessions(conf: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let text = std::fs::read_to_string(conf).unwrap_or_default();
    let kv = kv(&text, &["SO_LF_URL", "SO_LF_PROJECT"], &home);
    match (kv.get("SO_LF_URL"), kv.get("SO_LF_PROJECT")) {
        (Some(u), Some(p)) if !u.is_empty() && !p.is_empty() => {
            format!("{}/project/{p}/sessions/", u.trim_end_matches('/'))
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_line_wins_and_quotes_and_home_are_read() {
        let t = "# c\nexport A=\"$HOME/x\"\nB='y'\nA=${HOME}/z\nnot a name=1\n";
        let kv = kv(t, &["A", "B"], "/h");
        assert_eq!(kv["A"], "/h/z");
        assert_eq!(kv["B"], "y");
        assert_eq!(assignments(t, "/h").len(), 3);
    }

    #[test]
    fn a_quoted_value_wrapped_over_lines_reads_whole() {
        let t = "A=\"a@repo=0\n  b@repo=0\"\nB=1\nC='x\ny'\nD=\"one\"\n";
        let kv = kv(t, &["A", "B", "C", "D"], "/h");
        assert_eq!(kv["A"], "a@repo=0\n  b@repo=0");
        assert_eq!(kv["B"], "1");
        assert_eq!(kv["C"], "x\ny");
        assert_eq!(kv["D"], "one");
        // negative control: a value the line closes takes no next line
        assert_eq!(assignments("A=\"x\"\nB=\"y\"\n", "/h").len(), 2);
    }

    #[test]
    fn a_quote_no_line_closes_costs_only_its_own_key() {
        let t = "D=\"oops\nBUDGET_DAY_USD=5\nMAX_CALLS_HOUR=10\n";
        let kv = kv(t, &["D", "BUDGET_DAY_USD", "MAX_CALLS_HOUR"], "/h");
        assert_eq!(kv["BUDGET_DAY_USD"], "5");
        assert_eq!(kv["MAX_CALLS_HOUR"], "10");
        // an escaped quote does not close a double-quoted value; the next plain one does
        let kv = kv_of("A=\"a \\\" b\nc\"\nB=1\n");
        assert_eq!(kv["A"], "a \" b\nc");
        assert_eq!(kv["B"], "1");
    }

    #[test]
    fn a_runner_value_is_its_conf_line_and_a_missing_one_names_the_file() {
        let dir = std::env::temp_dir().join(format!("conf-runner-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("shepherd.conf"), "X=1\nX='60'\nE=\n").unwrap();
        assert_eq!(runner_value_in(&dir, "shepherd", "X").unwrap(), "60");
        // negative controls: no line, an empty line and no conf are errors naming the file
        let e = runner_value_in(&dir, "shepherd", "Y").unwrap_err();
        assert!(
            e.contains("shepherd.conf") && e.contains("sets no Y"),
            "{e}"
        );
        assert!(runner_value_in(&dir, "shepherd", "E").is_err());
        assert!(runner_value_in(&dir, "gone", "X")
            .unwrap_err()
            .contains("gone.conf"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn kv_of(t: &str) -> HashMap<String, String> {
        kv(t, &["A", "B"], "/h")
    }

    /// Each value as `read` has it, HOME=/h and E=env known outside the text; Err is why it is unread.
    fn vals(t: &str) -> Vec<(String, Result<String, String>)> {
        let var = |n: &str| match n {
            "HOME" => Some("/h".to_string()),
            "E" => Some("env".to_string()),
            _ => None,
        };
        let one = |a: Assigned| (a.key, a.unread.map_or(Ok(a.value), Err));
        read(t, &var).set.into_iter().map(one).collect()
    }

    #[test]
    fn a_value_reads_as_the_shell_that_sources_it_has_it() {
        // each want is what `bash -c '. <file>; printf %s "$A"'` prints for the text
        for (t, want) in [
            ("A=singleton # one", "singleton"),
            ("A=\"tools\" # t", "tools"),
            ("A='p.md'\t# note", "p.md"),
            ("A=a#b", "a#b"),
            ("A=", ""),
            ("A= # none", ""),
            ("A=\"a # b\"", "a # b"),
            ("A=\"a\"'b'c", "abc"),
            ("A=a\\ b", "a b"),
            ("A=\"x\\y \\$E\"", "x\\y $E"),
            ("A=a\\\nb", "ab"),
            ("B=/x\nA=\"$B/y:${B}z\"", "/x/y:/xz"),
            ("A=$E", "env"),
            ("A='$E'", "$E"),
            ("A=~/p:~/q", "/h/p:/h/q"),
            ("A=\"~/p\"", "~/p"),
            ("A=\"5$\"", "5$"),
            ("A=x; B=y", "x"),
            ("B=y A=x", "x"),
            ("export  A=x", "x"),
            ("A=x\nA+=\" y\"", "x y"),
            ("A=it\\'s", "it's"),
            ("A=x \\\nB=y", "x"),
            ("B=y \\\n  A=x", "x"),
            ("A=x\nexport A", "x"),
            ("export A=x B", "x"),
            ("export\tA=x\tB", "x"),
            ("export \\\n A=x", "x"),
            ("export B A=x C # c", "x"),
            ("export A=x B; B=y", "x"),
            ("export B \\\n A=x", "x"),
        ] {
            let got = vals(t).into_iter().rev().find(|(k, _)| k == "A");
            assert_eq!(got.unwrap().1.as_deref(), Ok(want), "{t}");
        }
    }

    #[test]
    fn a_value_only_a_shell_can_evaluate_is_marked_and_its_text_kept() {
        for (t, why, text) in [
            ("A=$(date +%s)", "its `$`", "$(date +%s)"),
            ("A=\"$(date)\"", "its `$`", "$(date)"),
            ("A=\"${E:-x}\"", "its `$`", "${E:-x}"),
            ("A=`date +%s`/x", "backticks", "`date +%s`/x"),
            ("A=$(a $(b c)) # d", "its `$`", "$(a $(b c))"),
            ("A=\"$(a \"b c\")/d\"", "its `$`", "$(a \"b c\")/d"),
            ("A=${E:-a b}/x", "its `$`", "${E:-a b}/x"),
            // a bracket that is quoted, escaped or in a nested part closes nothing
            ("A=$(echo \")\")", "its `$`", "$(echo \")\")"),
            ("A=$(echo ')' \\) x)/d", "its `$`", "$(echo ')' \\) x)/d"),
            (
                "A=\"$(a \"$(b \")\")\")/d\"",
                "its `$`",
                "$(a \"$(b \")\")\")/d",
            ),
            ("A=$(a `b ')'`)/d", "its `$`", "$(a `b ')'`)/d"),
            ("A=$((1 + (2)))", "its `$`", "$((1 + (2)))"),
            ("A=${E:-\"}\"}", "its `$`", "${E:-\"}\"}"),
            ("A=${E:-'} x'}/d", "its `$`", "${E:-'} x'}/d"),
            ("A=\"${E:-'}'} b\"", "its `$`", "${E:-'}'} b"),
            ("A=\"${E:-$(a '}')} b\"", "its `$`", "${E:-$(a '}')} b"),
            ("A=`a \\`b\\` c`/d", "backticks", "`a \\`b\\` c`/d"),
            ("A=\"$NOPE/x\"", "$NOPE is not set", "$NOPE/x"),
            ("A=$'a'", "its `$`", "$'a'"),
            ("A=$'a\\'b c'/d", "its `$`", "$'a\\'b c'/d"),
            ("A=$(a $'b\\')' c)/d", "its `$`", "$(a $'b\\')' c)/d"),
            ("A=$(a # don't )\n)/d", "its `$`", "$(a # don't )\n)/d"),
            ("A=$(a b#c ')')/d", "its `$`", "$(a b#c ')')/d"),
            (
                "A=$(case x in y) a;; (x) b $(case z in z) c;; esac);; esac; a case)/d",
                "its `$`",
                "$(case x in y) a;; (x) b $(case z in z) c;; esac);; esac; a case)/d",
            ),
            ("A=~bob/x", "names no home", "~bob/x"),
            ("A=some words", "more than an assignment", "some words"),
            ("A=(x y)", "more than an assignment", "(x y)"),
            ("A=\"open", "no line closes", "\"open"),
            // built from one above it, by name or by an append
            ("A=$(ls)\nA=\"$A/p\"", "$A cannot be read", "$(ls)/p"),
            ("A=$(ls)\nA+=/p", "its `$`", "$(ls)/p"),
        ] {
            let mut got = vals(&format!("{t}\nB=1\n"));
            // negative control: the line after it still reads
            assert_eq!(got.pop(), Some(("B".into(), Ok("1".into()))), "{t}");
            let a = got.pop().unwrap().1;
            assert!(a.as_ref().is_err_and(|e| e.contains(why)), "{t}: {a:?}");
            assert_eq!(assignments(t, "/h").pop().unwrap().1, text, "{t}");
        }
    }

    #[test]
    fn a_conf_that_is_more_than_assignments_names_its_first_commands_line() {
        let command = |t: &str| read(t, &|_| None).command;
        for (t, want) in [
            ("A=1\nif false; then\n  A=2\nfi\n", 2),
            ("[ -n \"$E\" ] && A=1", 1),
            ("\n# c\n: \"${A:=1}\"", 3),
            ("A=1\nunset A\n", 2),
            (". other.conf\nA=1", 1),
            ("A=1 && B=2", 1),
            ("A=1; ls", 1),
            ("A=1 \\\n ls", 1),
            ("export A; ls", 1),
            ("export -f f", 1),
            ("exported A=1", 1),
            ("export A=1 B && C=2", 1),
            ("export A=1 B; ls", 1),
            ("export A=1\nB C=2", 2),
            ("A=1 B", 1),
            ("B=\"a\nb\"\nA=\"open\nC=1", 3),
        ] {
            assert_eq!(command(t), Some(want), "{t}");
        }
        // negative control: comments, blank lines and any form of assignment are no command
        let plain = "# c\n\nA=1 # one\nexport B=\"a\n  b\"\n  C=$(ls -l)/`date +%s`; D=2 E=3\n\
                     export A B # both\nexport A=1 B C=2 D\nexport A; B=$(echo \")\")\nF=1 \\\n  G=2\n";
        assert_eq!(command(plain), None);
    }

    #[test]
    fn a_value_shown_never_holds_a_secret_named_beside_it() {
        let t = "API_TOKEN=abc\nH=\"Bearer $API_TOKEN\"\nV=${API_TOKEN}/$H\nH+=\" $API_TOKEN\"\nU=u\nW=$U\n";
        let shown = kv(t, &["H", "V", "W"], "/h");
        assert_eq!(shown["H"], "Bearer $API_TOKEN $API_TOKEN");
        assert_eq!(shown["V"], "${API_TOKEN}/Bearer $API_TOKEN");
        assert_eq!(shown["W"], "u", "a plain name is filled");
        // negative control: a reader that acts on the value has it as the shell does
        let acted = vals(t).into_iter().rev().find(|(k, _)| k == "H");
        assert_eq!(acted.unwrap().1.as_deref(), Ok("Bearer abc abc"));
    }

    #[test]
    fn a_trailing_comment_is_no_part_of_a_shown_value() {
        let t = "A=24  # one day\nB=\"x=1 # y\" # note\nC=o/r#1\nD= # none\nE='it # s'\nF=\"5\\\" disk #2\" # c\nG='a\\' # c\n";
        let got: Vec<String> = assignments(t, "/h").into_iter().map(|(_, v)| v).collect();
        assert_eq!(
            got,
            ["24", "x=1 # y", "o/r#1", "", "it # s", "5\" disk #2", "a\\"]
        );
    }

    #[test]
    fn shell_quote_is_one_word() {
        assert_eq!(shell_quote("/h/.claude-b"), "/h/.claude-b");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("a b'c"), "a\\ b\\'c");
        assert_eq!(shell_quote("~x"), "\\~x");
        assert_eq!(shell_quote("o/r#1"), "o/r#1");
        assert_eq!(shell_quote("#x"), "\\#x");
        assert_eq!(shell_quote("a~b"), "a~b");
        assert_eq!(shell_quote("a\nb"), "$'a\\012b'");
    }
}
