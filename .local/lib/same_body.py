"""The same function under another name, for shape-grow: `body_key` is a function's text with its name, its
visibility and its parameters' names taken out, so two functions share a key only when they do the same thing to the
same types. Literals stay: two bodies that differ in a string are two functions."""
import re

MIN_CHARS = 40  # of the key after the signature: a shorter body (a getter, `Value::Num(n)`) says nothing on its own

LEAD = re.compile(r'^(?:pub(?:\([^)]*\))?|export|default|async|function)\s+')
PARAM = {
    'rs': re.compile(r'(?:^|[(,])\s*(?:mut\s+)?(\w+)\s*:(?!:)'),
    'py': re.compile(r'(?:^|[(,])\s*\*{0,2}(\w+)\s*(?=[:=,)]|$)'),
    'x': re.compile(r'(?:^|[(,])\s*(?:\.\.\.)?(\w+)\??\s*(?=[:=,)]|$)'),
}


def signature_end(text):
    """The index after the `)` that closes the parameter list, 0 with none."""
    depth = 0
    for i, c in enumerate(text):
        depth += (c == '(') - (c == ')')
        if c == ')' and depth == 0:
            return i + 1
    return 0


def body_key(lang, name, lines):
    """The key of the function whose code lines (comments and blanks out) are `lines`, None when its body is short."""
    text = ' '.join(lines)
    while (m := LEAD.match(text)):
        text = text[m.end():]
    text = text.replace(name, '@', 1)
    text = re.sub(rf'(?<![\w.:"\'-]){re.escape(name)}(?=\()', '@', text)  # it calling itself, no string that spells it
    if lang == 'sh':
        body = text[text.find('{') + 1:]
    else:
        end = signature_end(text)
        for n, param in enumerate(dict.fromkeys(PARAM[lang].findall(text[:end]))):
            text = re.sub(rf'(?<![\w.]){re.escape(param)}\b(?![\'"])', f'${n}', text)
        body = text[signature_end(text):]
    squeezed = re.sub(r'\s+', '', body)
    return re.sub(r'\s+', ' ', text) if len(squeezed) >= MIN_CHARS else None


def body_keys(lang, functions):
    """name -> (line, key) per (name, line, code lines) whose body is long enough to compare."""
    found = ((name, line, body_key(lang, name, lines)) for name, line, lines in functions)
    return {name: (line, key) for name, line, key in found if key}


def sites_by_key(tops):
    """(lang, key) -> its sites (path, line, name), from {(lang, path): body_keys}, in path order."""
    out = {}
    for (lang, path), found in sorted(tops.items()):
        for name, (line, key) in found.items():
            out.setdefault((lang, key), []).append((path, line, name))
    return out


def renamed_copies(was, now, tree_tops):
    """The hits of a change: a key more functions of the changed files hold at the head than did at the base (so one
    moved or renamed is none), whose new holder has the body of a function of another name in the tree. <was> and <now>
    are {(lang, path): body_keys} of those files at each side, <was> under each one's head path (a deleted one's own);
    <tree_tops> answers that for the whole head tree, read only when something is new."""
    held, holds = sites_by_key(was), sites_by_key(now)
    added = {k: sites for k, sites in holds.items() if len(sites) > len(held.get(k, ()))}
    if not added:
        return []
    where, hits = sites_by_key(tree_tops()), []
    for k, sites in added.items():
        before = {(path, name) for path, _, name in held.get(k, ())}
        for path, line, name in sites:
            other = next((s for s in where[k] if s[2] != name), None)
            if other and (path, name) not in before:
                hits.append(('Dup', name, f'{path}:{line} copy function {name}, the same body as {other[2]} at {other[0]}:{other[1]}'))
    return hits


def same_bodies(tops):
    """The groups of sites that share a key under two or more names."""
    return [g for g in sites_by_key(tops).values() if len({name for _, _, name in g}) > 1]
