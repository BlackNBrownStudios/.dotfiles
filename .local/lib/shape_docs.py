"""The doc caps of shape-grow: a Markdown doc over its word cap, or with paragraphs over their cap, may
shrink and never grow, and a new one must fit. The caps are DOCS_CONF, read at the base commit. The words
and paragraphs are counted as the game repos' ci/check-docs.py counts them (unity-core docs/writing-docs.md)."""

import fnmatch
import re

from shape_conf import cap_for, conf_lines

DOCS_CONF = '.config/shape-grow/docs.conf'
FENCE = re.compile(r'^\s*(```|~~~)')
ITEM = re.compile(r'^\s*(?:[-*+]|\d+[.)])\s')


def parse_docs_conf(text):
    """DOCS_CONF -> {'docs': [((words, paragraph words), [glob])], 'skip': [glob]}, in file order. A line is
    `docs <words> <paragraph words> <glob>...` or `skip <glob>...` (docs held to no cap); `#` starts a comment."""
    conf = {'docs': [], 'skip': []}
    for n, raw, line in conf_lines(text):
        if line[0] == 'docs' and len(line) >= 4 and all(w.isdigit() and int(w) > 0 for w in line[1:3]):
            conf['docs'].append(((int(line[1]), int(line[2])), line[3:]))
        elif line[0] == 'skip' and len(line) >= 2:
            conf['skip'] += line[1:]
        else:
            raise ValueError(f'{DOCS_CONF}:{n}: not "docs <words> <paragraph words> <glob>..." or "skip <glob>...": {raw.strip()}')
    return conf


def doc_caps(conf, path):
    """(words, paragraph words) for a Markdown path, else None: another file, a skipped one or one no line matches."""
    if not path.endswith('.md') or any(fnmatch.fnmatchcase(path, g) for g in conf['skip']):
        return None
    return cap_for(conf['docs'], path)


def paragraphs(text):
    """(line, words) per paragraph or list item; headings, tables, comments and fenced code are none."""
    out, fenced, open_ = [], False, False
    for n, line in enumerate(text.splitlines(), 1):
        if FENCE.match(line):
            fenced, open_ = not fenced, False
            continue
        s = line.strip()
        if fenced or not s or s.startswith(('#', '|', '<!--')):
            open_ = False
            continue
        if ITEM.match(line) or not open_:
            out.append([n, 0])
            open_ = True
        out[-1][1] += len(s.split())
    return [tuple(p) for p in out]


def doc_size(text, para_cap):
    """(words, words past the paragraph cap summed over every paragraph, line of the longest paragraph)."""
    paras = paragraphs(text)
    past = sum(max(0, n - para_cap) for _, n in paras)
    return len(text.split()), past, max(paras, key=lambda p: p[1])[0] if paras else 0


def doc_hits(files, base, head, cwd, blob):
    """The Doc hits of the changed (path at base, path at head) pairs, under the caps at <base>. The sum over
    paragraphs is what may not grow, so a long one beside a longer one is seen too."""
    conf = parse_docs_conf(blob(base, DOCS_CONF, cwd))
    hits = []
    for was_path, path in files:
        caps = doc_caps(conf, path)
        if caps is None:
            continue
        words, past, line = doc_size(blob(head, path, cwd), caps[1])
        was_words, was_past, _ = doc_size(blob(base, was_path, cwd), caps[1])
        if words > caps[0] and words > was_words:
            hits.append(('Doc', path, f'{path} doc {was_words}->{words} words, over {caps[0]}: cut as much as the change adds, '
                         'or move a topic to its own doc and link it'))
        if past > was_past:
            hits.append(('Doc', path, f'{path}:{line} doc {was_past}->{past} words in paragraphs past {caps[1]}: '
                         'split the paragraph into a list, or cut it'))
    return hits


def over_docs(ref, cwd, git, blob):
    """(words, words past the paragraph cap, path) per doc over a cap at <ref>, longest first: what a cleanup cuts next."""
    conf = parse_docs_conf(blob(ref, DOCS_CONF, cwd))
    r = git(['ls-tree', '-r', '-z', '--name-only', '--full-tree', ref], cwd)
    if r.returncode != 0:
        raise RuntimeError(f'git ls-tree {ref}: {r.stderr.strip()}')
    out = []
    for path in r.stdout.split('\0'):
        caps = doc_caps(conf, path)
        if caps:
            words, past, _ = doc_size(blob(ref, path, cwd), caps[1])
            if words > caps[0] or past:
                out.append((words, past, path))
    return sorted(out, key=lambda o: (-o[0], o[2]))
