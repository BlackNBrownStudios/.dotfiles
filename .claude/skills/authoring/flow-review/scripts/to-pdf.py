#!/usr/bin/env python3
"""Render a flow-review README.md to report.pdf beside it.

Usage: to-pdf.py <report-dir>

Handles only the markdown the flow-review template produces (headings,
paragraphs, bullets, bold, inline code, links, images, a --- rule), so it
needs no pandoc. It knows the template's shape: the head (context line,
title, lede, meta bullets, tally line) becomes a title block with a meta
grid and one pill per severity, each ## surface a tinted band, and each
### <n>. <step> a numbered step head. Screenshots stack one per row: a
side-by-side strip would be cropped on paper. Printing is headless Chromium.
tests/unit/flow_review_pdf.bats holds the head's shape.
"""
import html, os, re, shutil, subprocess, sys, tempfile

CSS = """
@page { size: A4; margin: 16mm 14mm; }
body { font: 11pt/1.5 system-ui, sans-serif; color: #141413; }
h1 { font-size: 22pt; line-height: 1.15; margin: 0 0 6pt; }
h2 { font-size: 14pt; margin: 22pt 0 6pt; padding: 4pt 8pt; background: #f0efe9; border-left: 3pt solid #8a877c; border-radius: 3pt; break-after: avoid; }
h3 { font-size: 12.5pt; margin: 14pt 0 2pt; padding-top: 10pt; border-top: 0.5pt solid #ddd; break-after: avoid; }
h2 + h3, h2 + p + h3 { border-top: 0; padding-top: 0; }
h3 .num { display: inline-block; min-width: 15pt; padding: 0 3pt; margin-right: 6pt; border-radius: 8pt; background: #141413; color: #fff; font: 600 9pt/15pt ui-monospace, monospace; text-align: center; vertical-align: 2pt; }
hr { border: 0; border-top: 1px solid #ddd; margin: 14pt 0; }
p { margin: 4pt 0; }
ul { padding-left: 14pt; margin: 4pt 0; }
li { margin: 3pt 0; break-inside: avoid; }
code { font: 9.5pt ui-monospace, monospace; background: #f0efe9; padding: 0 3pt; border-radius: 3pt; }
img { display: block; max-width: 100%; max-height: 150mm; margin: 6pt 0 2pt; border: 1px solid #ddd; border-radius: 4pt; break-inside: avoid; }
.cap { font: 8.5pt ui-monospace, monospace; color: #666; margin-bottom: 8pt; }
.head { padding-bottom: 10pt; margin-bottom: 4pt; border-bottom: 1px solid #ddd; }
.head .ctx { font: 9pt ui-monospace, monospace; color: #666; letter-spacing: 0.02em; margin: 0 0 4pt; }
.head .lede { font-size: 11.5pt; margin: 6pt 0 8pt; }
.meta { display: grid; grid-template-columns: max-content 1fr; gap: 2pt 12pt; margin: 8pt 0; font-size: 10pt; }
.meta dt { font-weight: 600; color: #666; }
.meta dd { margin: 0; overflow-wrap: anywhere; }
.tally { margin-top: 10pt; }
.tally .sev { display: inline-block; font: 10pt system-ui, sans-serif; padding: 2pt 9pt; border-radius: 10pt; margin-right: 6pt; }
.tally .sev b { font-size: 12pt; margin-right: 2pt; }
.sev { font: 600 8pt ui-monospace, monospace; padding: 1pt 5pt; border-radius: 3pt; margin-right: 4pt; }
.FIX { background: #fbe9e7; color: #b3261e; } .POLISH { background: #fbf1dc; color: #8a5a00; }
.VERIFY { background: #e6eef9; color: #1d4f91; } .OK { background: #e3f2e8; color: #1e6b3a; }
.other { background: #f0efe9; color: #444; }
"""

SEV = ("FIX", "POLISH", "VERIFY", "OK")
# The tally line: **10 to fix - 5 polish - 1 to verify in prod**, one count per severity.
TALLY = re.compile(r"\*\*(\d+ [^*]+?(?: - \d+ [^*]+?)*)\*\*")
# A meta bullet in the head: - **Web** <url> (or **Web**: and **Web:**).
META = re.compile(r"\*\*([^*]+?):?\*\*:? (.+)")
# The context line: one short line, <project> - <flow> review - <env>, no sentence.
CTX = re.compile(r"[^.]{1,120} - [^.]{1,120}")


def inline(s):
    s = html.escape(s, quote=False)
    s = re.sub(r"`([^`]+)`", r"<code>\1</code>", s)
    s = re.sub(r"\*\*(FIX|POLISH|VERIFY|OK)\*\*", r'<span class="sev \1">\1</span>', s)
    s = re.sub(r"\*\*(.+?)\*\*", r"<b>\1</b>", s)
    return re.sub(r"\[([^\]]+)\]\(([^)]+)\)", r'<a href="\2">\1</a>', s)


def blocks(md):
    """The template's markdown as (kind, value) blocks: h1-h3, p, ul (its items), img, hr."""
    out, items = [], None
    for line in md.splitlines():
        if line.startswith("- "):
            if items is None:
                items = []
                out.append(("ul", items))
            items.append(line[2:])
            continue
        if items is not None and line[:1].isspace() and line.strip():
            items[-1] += " " + line.strip()  # a bullet wrapped onto an indented line
            continue
        items = None
        s = line.strip()
        if not s:
            continue
        if img := re.fullmatch(r"!\[([^\]]*)\]\(([^)]+)\)", s):
            out.append(("img", img.groups()))
        elif s == "---":
            out.append(("hr", None))
        elif m := re.match(r"(#{1,3}) (.*)", line):
            out.append((f"h{len(m.group(1))}", m.group(2)))
        else:
            out.append(("p", line))
    return out


def is_tally(b):
    return b[0] == "p" and TALLY.fullmatch(b[1].strip())


def is_meta(b):
    return b[0] == "ul" and all((m := META.fullmatch(i)) and m.group(1) not in SEV for i in b[1])


def tally(s):
    pills = []
    for seg in re.split(r" - (?=\d)", TALLY.fullmatch(s.strip()).group(1)):
        n, rest = seg.split(" ", 1)
        word = re.search(r"\b(fix|polish|verify|ok)\b", rest, re.I)  # the first one: "1 to verify the fix"
        cls = word.group(1).upper() if word else "other"
        pills.append(f'<span class="sev {cls}"><b>{n}</b> {html.escape(rest, quote=False)}</span>')
    return f'<div class="tally">{"".join(pills)}</div>'


def head(title, body):
    """The report's title block: context line above the title, lede, meta grid, tally pills."""
    paras = [i for i, b in enumerate(body) if b[0] == "p" and not is_tally(b)]
    ctx = paras[0] if len(paras) > 1 and CTX.fullmatch(body[paras[0]][1].strip()) else None
    out = ['<header class="head">']
    if ctx is not None:
        out.append(f'<p class="ctx">{inline(body[ctx][1])}</p>')
    out.append(f"<h1>{inline(title)}</h1>")
    for i, b in enumerate(body):
        if i == ctx:
            continue
        if is_tally(b):
            out.append(tally(b[1]))
        elif is_meta(b):
            rows = "".join(f"<dt>{inline(m.group(1))}</dt><dd>{inline(m.group(2))}</dd>" for m in map(META.fullmatch, b[1]))
            out.append(f'<dl class="meta">{rows}</dl>')
        elif b[0] == "p":
            out.append(f'<p class="lede">{inline(b[1])}</p>')
        else:
            out.append(to_html(*b))
    out.append("</header>")
    return "\n".join(out)


def to_html(kind, val):
    if kind == "img":
        alt, src = (html.escape(v) for v in val)
        return f'<img src="{src}" alt="{alt}"><div class="cap">{alt}</div>'
    if kind == "ul":
        return "<ul>\n" + "\n".join(f"<li>{inline(i)}</li>" for i in val) + "\n</ul>"
    if kind == "hr":
        return "<hr>"
    if kind == "h3" and (m := re.fullmatch(r"(\d+)\. (.+)", val)):
        return f'<h3 class="step"><span class="num">{m.group(1)}</span>{inline(m.group(2))}</h3>'
    if kind[0] == "h":
        return f"<{kind}>{inline(val)}</{kind}>"
    return f"<p>{inline(val)}</p>"


def render(md):
    """HTML for a flow-review README. An h1 whose block holds a tally line or meta bullets is the
    report's head; any other h1 (the worked example's preamble) renders as a plain heading."""
    bs, out, i = blocks(md), [], 0
    while i < len(bs):
        j = i + 1
        if bs[i][0] == "h1":
            while j < len(bs) and bs[j][0] not in ("h1", "h2", "h3", "hr"):
                j += 1
            body = bs[i + 1:j]
            if any(is_tally(b) or is_meta(b) for b in body):
                out.append(head(bs[i][1], body))
                i = j
                continue
            j = i + 1
        out.append(to_html(*bs[i]))
        i = j
    return "\n".join(out)


def main(d):
    d = os.path.abspath(d)
    md = open(os.path.join(d, "README.md"), encoding="utf-8").read()
    title = re.search(r"^# (.*)", md, re.M)
    page = (f'<!doctype html><meta charset="utf-8"><base href="file://{d}/">'
            f"<title>{html.escape(title.group(1) if title else 'report')}</title>"
            f"<style>{CSS}</style>{render(md)}")
    browser = next((b for b in ("chromium", "google-chrome-stable", "chrome") if shutil.which(b)), None)
    if not browser:
        sys.exit("to-pdf: needs chromium on PATH")
    with tempfile.TemporaryDirectory() as tmp:
        src = os.path.join(tmp, "report.html")
        open(src, "w", encoding="utf-8").write(page)
        pdf = os.path.join(d, "report.pdf")
        subprocess.run([browser, "--headless=new", "--disable-gpu", "--no-pdf-header-footer",
                        "--allow-file-access-from-files", "--virtual-time-budget=10000",
                        f"--print-to-pdf={pdf}", f"file://{src}"],
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    print(pdf)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
