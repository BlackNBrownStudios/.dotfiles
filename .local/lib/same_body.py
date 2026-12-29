"""The same function under another name, for shape-grow: `body_key` is a function's text with its name, its
visibility and its parameters' names taken out, so two functions share a key only when they do the same thing to the
same types. Literals, field names and keyword arguments stay: two bodies that differ in one are two functions."""
import re
from difflib import SequenceMatcher

MIN_CHARS = 40  # of the key after the signature: a shorter body (a getter, `Value::Num(n)`) says nothing on its own
STOCK_SIM = 0.85

LEAD = re.compile(r'^(?:pub(?:\([^)]*\))?|export|default|async|function)\s+')
PARAM = {
    'rs': re.compile(r'(?:^|[(,])\s*(?:mut\s+)?(\w+)\s*:(?!:)'),
    'py': re.compile(r'(?:^|[(,])\s*\*{0,2}(\w+)\s*(?=[:=,)]|$)'),
    'x': re.compile(r'(?:^|[(,])\s*(?:\.\.\.)?(\w+)\??\s*(?=[:=,)]|$)'),
}
STRING = {
    'rs': r'b?r(?P<h>#*)".*?"(?P=h)|b?"(?:\\.|[^"\\])*"|b?\'(?:\\[^\']+|[^\\\'])\'',
    'py': r'[rbufRBUF]{0,2}(?:""".*?"""|\'\'\'.*?\'\'\'|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\')',
    'x': r'"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'|`(?:\\.|[^`\\])*`',
}
TOKEN = {lang: re.compile(rf'(?P<str>{s})|(?P<word>\w+)|(?P<open>[(\[{{])|(?P<close>[)\]}}])', re.S) for lang, s in STRING.items()}
HOLE = {'rs': re.compile(r'(?<!\{)\{(\w+)(?=[:}])'), 'py': re.compile(r'(?<!\{)\{([^{}]+)(?=\})'), 'x': re.compile(r'\$\{([^{}]+)(?=\})')}
OBJECT = {'rs': re.compile(r'\b[A-Z]\w*$'), 'py': re.compile(r'(?!)'), 'x': re.compile(r'(?:[(=:,\[?&|]|\breturn)$')}


def alike(a, b):
    """Whether two bodies are STOCK_SIM alike (difflib ratio, its two cheap upper bounds first)."""
    sm = SequenceMatcher(None, a, b, autojunk=False)
    return sm.real_quick_ratio() >= STOCK_SIM and sm.quick_ratio() >= STOCK_SIM and sm.ratio() >= STOCK_SIM


def signature_end(text):
    """The index after the `)` that closes the parameter list, 0 with none."""
    depth = 0
    for i, c in enumerate(text):
        depth += (c == '(') - (c == ')')
        if c == ')' and depth == 0:
            return i + 1
    return 0


def parameters(lang, signature):
    """The names of the parameters, in order: what sits deeper than the list itself (a type, a default) names none."""
    flat, depth = '', 0
    for c in signature:
        depth -= c in ')]}'
        flat += c if depth <= 1 else ' '
        depth += c in '([{'
    return list(dict.fromkeys(PARAM[lang].findall(flat)))


def is_label(lang, before, after, within):
    """Whether a word names a field, a keyword argument or a path, not the parameter it is spelled like."""
    if before.endswith('::') or after.startswith('::') or (before.endswith('.') and not before.endswith('..')):
        return True
    if lang == 'py':
        return within == '(' and after.startswith('=') and not after.startswith('==')
    return within == 'object' and before[-1:] in ('{', ',') and after[:1] in (',', '}', ':')


def in_string(lang, text, names):
    """A string literal with the parameters it formats renamed (`{name}`, `${name}`), its other words as they are."""
    if lang == 'py' and 'f' not in re.match(r'\w*', text).group().lower() or lang == 'x' and text[0] != '`':
        return text
    return HOLE[lang].sub(lambda m: m.group().replace(m.group(1), renamed(lang, m.group(1), names)), text)


def renamed(lang, text, names, sig_end=0):
    """<text> with each use of a word of <names> replaced; the signature ends at <sig_end>."""
    out, at, stack = [], 0, []
    for m in TOKEN[lang].finditer(text):
        before, new = text[max(0, m.start() - 80):m.start()].rstrip(), m.group()
        if m['str']:
            new = in_string(lang, new, names)
        elif m['open']:
            stack.append('object' if new == '{' and OBJECT[lang].search(before) else new)
        elif m['close']:
            stack = stack[:-1]
        elif new in names:
            declared = m.end() <= sig_end and stack == ['(']
            after = text[m.end():m.end() + 80].lstrip()
            if not is_label(lang, before, after, '' if declared else stack[-1] if stack else ''):
                new = names[new]
        out += [text[at:m.start()], new]
        at = m.end()
    return ''.join(out) + text[at:]


def body_key(lang, name, lines):
    """The key of the function whose code lines (comments and blanks out) are `lines`, None when its body is short."""
    text = ' '.join(lines)
    while (m := LEAD.match(text)):
        text = text[m.end():]
    text = re.sub(rf'(?<![\w-]){re.escape(name)}(?![\w-])', '@', text, count=1)
    text = re.sub(rf'(?<![\w.:"\'-]){re.escape(name)}(?=\()', '@', text)  # it calling itself, no string that spells it
    if lang == 'sh':
        body = text[text.find('{') + 1:]
    else:
        end = signature_end(text)
        text = renamed(lang, text, {p: f'${n}' for n, p in enumerate(parameters(lang, text[:end]))}, end)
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
    moved or renamed is none), whose new holder has the body of a function of another name in the tree. Two that shared a
    body at the base and are edited alike are the old pair, not a new copy. <was> and <now>
    are {(lang, path): body_keys} of those files at each side, <was> under each one's head path (a deleted one's own);
    <tree_tops> answers that for the whole head tree, read only when something is new."""
    held, holds = sites_by_key(was), sites_by_key(now)
    added = {k: sites for k, sites in holds.items() if len(sites) > len(held.get(k, ()))}
    if not added:
        return []
    pairs = {(path, name): {(p, n) for p, _, n in sites} for sites in held.values() for path, _, name in sites}
    where, hits = sites_by_key(tree_tops()), []
    for k, sites in added.items():
        before = {(path, name) for path, _, name in held.get(k, ())}
        for path, line, name in sites:
            other = next((s for s in where[k] if s[2] != name and (s[0], s[2]) not in pairs.get((path, name), ())), None)
            if other and (path, name) not in before:
                hits.append(('Dup', name, f'{path}:{line} copy function {name}, the same body as {other[2]} at {other[0]}:{other[1]}'))
    return hits


def same_bodies(tops):
    """The groups of sites that share a key under two or more names."""
    return [g for g in sites_by_key(tops).values() if len({name for _, _, name in g}) > 1]
