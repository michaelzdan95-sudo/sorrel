#!/usr/bin/env python3
"""Build the book as one HTML page: book/dist/index.html.

Usage: python3 book/build.py

Reads the chapters in the order book/src/SUMMARY.md lists them and turns
their Markdown into HTML, with no libraries needed. It understands the
Markdown the book uses: headings, paragraphs, lists, tables, block quotes,
links, emphasis, inline code and fenced code blocks, including the
```sorrel block flags described in tests/book.rs.
"""

import html
import pathlib
import re

root = pathlib.Path(__file__).resolve().parent
src = root / "src"
out = root / "dist" / "index.html"

KEYWORDS = {
    "fn", "let", "var", "const", "if", "else", "while", "for", "in", "loop", "break",
    "continue", "return", "match", "struct", "enum", "impl", "trait", "use", "and", "or",
    "not", "self", "Self",
}
LITERALS = {"true", "false", "None", "Some", "Ok", "Err"}
TYPES = {"int", "float", "str", "bool", "List", "Map", "Option", "Result"}
TOKEN = re.compile(
    r'(?P<comment>//[^\n]*)'
    r'|(?P<attr>#\[[a-z]+\])'
    r'|(?P<raw>r(?P<h>#*)"[\s\S]*?"(?P=h))'
    r'|(?P<str>"(?:\\.|[^"\\])*")'
    r'|(?P<num>\b\d[\d_]*(?:\.\d+)?(?:e-?\d+)?\b)'
    r'|(?P<word>[A-Za-z_][A-Za-z0-9_]*)'
)


def esc(s):
    return html.escape(s, quote=False)


def highlight_str(s):
    """A string literal, with its {interpolations} highlighted as code."""
    out, i = [], 0
    while i < len(s):
        if s[i] == "\\" and i + 1 < len(s):
            out.append(esc(s[i:i + 2]))
            i += 2
        elif s[i] == "{":
            depth, j = 1, i + 1
            while j < len(s) and depth:
                depth += {"{": 1, "}": -1}.get(s[j], 0)
                j += 1
            out.append(f'<span class="in">{{{highlight(s[i + 1:j - 1])}}}</span>')
            i = j
        else:
            out.append(esc(s[i]))
            i += 1
    return f'<span class="s">{"".join(out)}</span>'


def highlight(code):
    out, pos = [], 0
    for m in TOKEN.finditer(code):
        out.append(esc(code[pos:m.start()]))
        pos = m.end()
        kind, text = m.lastgroup, m.group()
        if kind == "comment":
            out.append(f'<span class="c">{esc(text)}</span>')
        elif kind == "attr":
            out.append(f'<span class="a">{esc(text)}</span>')
        elif kind == "str":
            out.append(highlight_str(text))
        elif kind == "raw":
            out.append(f'<span class="s">{esc(text)}</span>')
        elif kind == "num":
            out.append(f'<span class="n">{text}</span>')
        elif text in KEYWORDS:
            out.append(f'<span class="k">{text}</span>')
        elif text in LITERALS:
            out.append(f'<span class="l">{text}</span>')
        elif text in TYPES or text[0].isupper():
            out.append(f'<span class="t">{text}</span>')
        else:
            out.append(text)
    out.append(esc(code[pos:]))
    return "".join(out)


def color_output(text):
    """Diagnostics in output blocks, colored the way a terminal shows them."""
    lines = []
    for line in text.split("\n"):
        e = esc(line)
        if re.match(r"(runtime )?error\b", line):
            e = f'<span class="oe">{e}</span>'
        elif re.match(r"\s*= help:", line):
            e = f'<span class="oh">{e}</span>'
        elif re.match(r"\s*= note:", line):
            e = f'<span class="on">{e}</span>'
        elif re.match(r"\s*(\d+ )?\|.*\^", line) or re.match(r"\s*-->|\s*:::", line):
            e = re.sub(r"(\^+|-{2,}(?= ))", r'<span class="oe">\1</span>', e)
            e = f'<span class="og">{e}</span>' if "-->" in line or ":::" in line else e
        elif line.startswith("test ") and line.endswith("FAILED"):
            e = f'<span class="oe">{e}</span>'
        elif line.startswith("test ") and line.endswith(" ok"):
            e = f'<span class="oh">{e}</span>'
        lines.append(e)
    return "\n".join(lines)


def inline(text, chapter_ids):
    """Inline Markdown: code spans, links, bold and italics."""
    parts = re.split(r"(`[^`]+`)", text)
    out = []
    for p in parts:
        if p.startswith("`") and p.endswith("`") and len(p) > 1:
            out.append(f"<code>{esc(p[1:-1])}</code>")
            continue
        p = esc(p)
        p = p.replace("\\|", "|")

        def link(m):
            label, href = m.group(1), m.group(2)
            target, _, frag = href.partition("#")
            if target.endswith(".md"):
                cid = chapter_ids.get(target, target[:-3])
                href = f"#{cid}-{frag}" if frag else f"#{cid}"
                return f'<a href="{href}">{label}</a>'
            return f'<a href="{href}" rel="noopener">{label}</a>'

        p = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", link, p)
        p = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", p)
        p = re.sub(r"(?<![\w*])\*(?!\s)(.+?)(?<!\s)\*(?!\w)", r"<em>\1</em>", p)
        out.append(p)
    return "".join(out)


def slug(text):
    s = re.sub(r"<[^>]+>", "", text).lower()
    s = re.sub(r"[^a-z0-9]+", "-", s).strip("-")
    return s or "section"


def split_cells(row):
    cells = re.split(r"(?<!\\)\|", row.strip())
    if cells and cells[0] == "":
        cells = cells[1:]
    if cells and cells[-1] == "":
        cells = cells[:-1]
    return [c.strip() for c in cells]


def code_block(info, code, nxt):
    """One fenced block. `nxt` is the following block, for run output."""
    lang, *flags = [x.strip() for x in info.split(",")] if info else [""]
    opts = dict(f.split("=", 1) for f in flags if "=" in f)
    flags = {f for f in flags if "=" not in f}
    code = code.rstrip("\n")
    if lang == "output":
        return f'<div class="out"><div class="lab">Output</div><pre>{color_output(code)}</pre></div>'
    if lang in ("console", "sh"):
        return f'<div class="sh"><pre>{color_output(code)}</pre></div>'
    if lang == "rust":
        return f'<div class="code rust"><div class="lab"><span class="file">Rust</span></div><pre>{esc(code)}</pre></div>'
    if lang != "sorrel":
        return f'<div class="code"><pre>{esc(code)}</pre></div>'
    if "hide" in flags:
        cmd = "sorrel test" if "test" in flags else "sorrel"
        args = (" " + opts["args"]) if opts.get("args") else ""
        line = f"$ {cmd} {opts.get('name', 'main.sor')}{args}"
        return f'<div class="sh run"><pre>{esc(line)}</pre></div>'
    label = ""
    if "file" in opts:
        label = f'<span class="file">{esc(opts["file"])}</span>'
    elif "error" in flags:
        label = '<span class="bad">Stops with an error</span>'
    elif "test" in flags:
        label = '<span>Run with <code>sorrel test</code></span>'
    elif "ignore" in flags:
        label = '<span>Not run on its own</span>'
    elif "args" in opts:
        label = f'<span>Run with arguments: <code>{esc(opts["args"])}</code></span>'
    cls = "code bad" if "error" in flags else "code"
    copy = '<button class="copy" type="button">Copy</button>'
    return f'<div class="{cls}"><div class="lab">{label}{copy}</div><pre>{highlight(code)}</pre></div>'


def convert(text, chapter_id, number, chapter_ids):
    """One chapter's Markdown as HTML, and its (id, title) for each `##`."""
    lines = text.split("\n")
    html_parts, toc = [], []
    i = 0
    para = []
    used = set()

    def flush():
        if para:
            html_parts.append(f"<p>{inline(' '.join(para), chapter_ids)}</p>")
            para.clear()

    # Collect fenced blocks first so a hidden run can take its output along.
    while i < len(lines):
        line = lines[i]
        if line.startswith("```"):
            flush()
            info = line[3:].strip()
            j = i + 1
            body = []
            while j < len(lines) and not lines[j].startswith("```"):
                body.append(lines[j])
                j += 1
            code = "\n".join(body)
            block = code_block(info, code, None)
            # A hidden run shows its command and output together.
            if ",hide" in info:
                k = j + 1
                while k < len(lines) and lines[k].strip() == "":
                    k += 1
                if k < len(lines) and lines[k].startswith("```output"):
                    m = k + 1
                    out_lines = []
                    while m < len(lines) and not lines[m].startswith("```"):
                        out_lines.append(lines[m])
                        m += 1
                    cmd = re.search(r"<pre>(.*)</pre>", block).group(1)
                    body_html = color_output("\n".join(out_lines).rstrip("\n"))
                    block = f'<div class="sh run"><pre><span class="p">{cmd}</span>\n{body_html}</pre></div>'
                    j = m
            html_parts.append(block)
            i = j + 1
            continue
        m = re.match(r"(#{1,6}) (.*)", line)
        if m:
            flush()
            level = len(m.group(1))
            title = inline(m.group(2), chapter_ids)
            if level == 1:
                num = f'<span class="num">Chapter {number}</span>' if number else ""
                html_parts.append(f'<h1 id="{chapter_id}">{num}{title}</h1>')
            else:
                hid = f"{chapter_id}-{slug(title)}"
                while hid in used:
                    hid += "-x"
                used.add(hid)
                html_parts.append(f'<h{level} id="{hid}">{title}</h{level}>')
                if level == 2:
                    toc.append((hid, re.sub(r"<[^>]+>", "", title)))
            i += 1
            continue
        if line.startswith("|") and i + 1 < len(lines) and re.match(r"\|[-:| ]+\|", lines[i + 1]):
            flush()
            head = split_cells(line)
            rows = []
            i += 2
            while i < len(lines) and lines[i].startswith("|"):
                rows.append(split_cells(lines[i]))
                i += 1
            th = "".join(f"<th>{inline(c, chapter_ids)}</th>" for c in head)
            trs = "".join(
                "<tr>" + "".join(f"<td>{inline(c, chapter_ids)}</td>" for c in r) + "</tr>" for r in rows
            )
            cls = ' class="stack"' if len(head) > 2 else ""
            html_parts.append(f'<div class="scroll"><table{cls}><thead><tr>{th}</tr></thead><tbody>{trs}</tbody></table></div>')
            continue
        if line.startswith("> "):
            flush()
            quote = []
            while i < len(lines) and lines[i].startswith(">"):
                quote.append(lines[i][1:].strip())
                i += 1
            html_parts.append(f"<blockquote><p>{inline(' '.join(quote), chapter_ids)}</p></blockquote>")
            continue
        lm = re.match(r"(- |\d+\. )(.*)", line)
        if lm:
            flush()
            ordered = lm.group(1)[0].isdigit()
            items = []
            while i < len(lines):
                m2 = re.match(r"(- |\d+\. )(.*)", lines[i])
                if m2:
                    items.append([m2.group(2)])
                elif lines[i].startswith("  ") and lines[i].strip() and items:
                    items[-1].append(lines[i].strip())
                else:
                    break
                i += 1
            tag = "ol" if ordered else "ul"
            lis = "".join(f"<li>{inline(' '.join(it), chapter_ids)}</li>" for it in items)
            html_parts.append(f"<{tag}>{lis}</{tag}>")
            continue
        if line.strip() == "---":
            flush()
            i += 1
            continue
        if line.strip() == "":
            flush()
        else:
            para.append(line.strip())
        i += 1
    flush()
    return "\n".join(html_parts), toc


def main():
    summary = (src / "SUMMARY.md").read_text()
    entries = re.findall(r"\[([^\]]+)\]\(([^)]+\.md)\)", summary)
    chapter_ids = {f: f[:-3] for _, f in entries}
    sections, nav = [], []
    number = 0
    for title, f in entries:
        text = (src / f).read_text()
        is_chapter = f.startswith("ch")
        if is_chapter:
            number += 1
        cid = chapter_ids[f]
        body, toc = convert(text, cid, str(number) if is_chapter else "", chapter_ids)
        sections.append(f'<section class="chapter" data-id="{cid}">{body}</section>')
        label = f'<span class="n">{number}</span>' if is_chapter else ""
        subs = "".join(f'<li><a href="#{h}">{esc(t)}</a></li>' for h, t in toc)
        nav.append(
            f'<li data-id="{cid}"><a href="#{cid}">{label}{esc(title)}</a>'
            + (f"<ul>{subs}</ul>" if subs else "")
            + "</li>"
        )
    template = (root / "template.html").read_text()
    page = template.replace("{{NAV}}", "\n".join(nav)).replace("{{CHAPTERS}}", "\n".join(sections))
    out.parent.mkdir(exist_ok=True)
    out.write_text(page)
    print(f"wrote {out.relative_to(root.parent)} ({len(page) // 1024} KB, {len(entries)} sections)")


if __name__ == "__main__":
    main()
