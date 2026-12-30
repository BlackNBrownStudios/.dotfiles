"""The one Rust text scanner the tree's Python lints share, read by tests/lint-dead-code.py (callers of a pub fn) and
tests/lint-layers.py (imports between the fleet tools): Rust with its comments and literals blanked, so a name in a
comment or a string is neither code nor an import. Block comments nest, as Rust's do. A lint reads one file several
times (its imports, its spawns, its test modules), so each text is scanned once per process and its result kept."""
import functools
import re

RAW = re.compile(r'b?r(#*)"')
# Every place a span can start; the bytes between two of them are code, skipped in C, not one at a time (ar-12203).
OPENS = re.compile(r'//|/\*|b?r#*"|"|\'')
NOT_NL = re.compile(r'[^\n]')


@functools.cache
def rust_spans(text):
    """(start, end, kind) per comment ('comment'), string literal ('string') and char literal ('char') of the text,
    in order; what lies between them is code."""
    return tuple(_spans(text))


def _spans(text):
    i, n = 0, len(text)
    while i < n:
        nxt = OPENS.search(text, i)
        if not nxt:
            return
        i = nxt.start()
        c = text[i]
        two = text[i:i + 2]
        start = i
        if two == "//":
            i = text.find("\n", i)
            i = n if i < 0 else i
            kind = "comment"
        elif two == "/*":
            depth, i = 1, i + 2
            while i < n and depth:
                if text.startswith("/*", i):
                    depth, i = depth + 1, i + 2
                elif text.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    i += 1
            kind = "comment"
        elif (m := RAW.match(text, i)) and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            end = text.find('"' + m.group(1), m.end())
            i = n if end < 0 else end + 1 + len(m.group(1))
            kind = "string"
        elif c == '"':
            i += 1
            while i < n and text[i] != '"':
                i += 2 if text[i] == "\\" else 1
            i += 1
            kind = "string"
        elif c == "'" and i + 1 < n and text[i + 1] == "\\":
            end = text.find("'", i + 3)
            i = n if end < 0 else end + 1
            kind = "char"
        elif c == "'" and i + 2 < n and text[i + 2] == "'":
            i += 3
            kind = "char"
        else:
            i += 1
            continue
        yield start, i, kind


@functools.cache
def rust_code(text):
    """(code, words): text with every comment and string or char literal blanked, which brace matching
    reads, and text with only its comments blanked, which callers are counted from. A name in a string is
    a caller: serde's `serialize_with = "crate::display::as_text_opt"` calls that fn."""
    out, kept, at = [], [], 0
    for start, end, kind in rust_spans(text):
        out.append(text[at:start])
        kept.append(text[at:start])
        gone = NOT_NL.sub(' ', text[start:end])
        out.append(gone)
        kept.append(gone if kind == "comment" else text[start:end])
        at = end
    out.append(text[at:])
    kept.append(text[at:])
    return "".join(out), "".join(kept)


def rust_strings(text):
    """(offset, body) per string literal, its prefix and quotes cut and its escapes left as written."""
    for start, end, kind in rust_spans(text):
        if kind == "string":
            m = re.match(r'b?r?(#*)"(.*)"\1$', text[start:end], re.S)
            if m:
                yield start, m.group(2)
