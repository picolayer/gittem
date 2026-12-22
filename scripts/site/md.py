"""A small GitHub-flavored Markdown renderer for gittem's docs.

It covers what the docs use: ATX headings with GitHub's anchor ids, paragraphs, fenced code,
pipe tables, nested lists, block quotes, rules, and inline code, links, emphasis and bare URLs.
Raw HTML is escaped, except a few inline tags. `render(text, link)` returns the HTML and the
headings; `link(href)` rewrites each link target.
"""

import html
import re

FENCE = re.compile(r"^( {0,3})(`{3,}|~{3,})\s*([^`\s]*)[^`]*$")
HEADING = re.compile(r"^ {0,3}(#{1,6})(?:\s+(.*?))?(?:\s+#+)?\s*$")
RULE = re.compile(r"^ {0,3}([-*_])(?:\s*\1){2,}\s*$")
ITEM = re.compile(r"^( {0,3})([-*+]|\d{1,9}[.)])(\s+|$)(.*)$")
TABLE_SEP = re.compile(r"^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$")
INLINE_TAGS = {"br", "kbd", "sub", "sup", "b", "i", "em", "strong", "code", "s"}


def slug(text, seen):
    """GitHub's anchor for a heading: lower case, punctuation dropped, spaces to hyphens."""
    s = re.sub(r"[^\w\- ]", "", text.strip().lower()).replace(" ", "-")
    n = seen.get(s, 0)
    seen[s] = n + 1
    return s if n == 0 else f"{s}-{n}"


def picture(src, alt, title=""):
    """An image. A screenshot is `NAME-light.webp`, with its dark twin beside it: the page's theme picks."""
    img = f'<img src="{html.escape(src)}" alt="{html.escape(alt)}"{title} />'
    if not src.endswith("-light.webp"):
        return img
    dark = html.escape(src[: -len("-light.webp")] + "-dark.webp")
    img = img[:-2] + 'width="1280" height="800" loading="lazy" />'
    return f'<picture class="shot"><source srcset="{dark}" media="(prefers-color-scheme: dark)" />{img}</picture>'


def plain(inline_html):
    return html.unescape(re.sub(r"<[^>]+>", "", inline_html))


class Renderer:
    def __init__(self, link=lambda href: href):
        self.link = link
        self.seen = {}
        self.headings = []

    # ---- blocks

    def blocks(self, lines):
        out = []
        i, n = 0, len(lines)
        while i < n:
            line = lines[i]
            if not line.strip():
                i += 1
                continue
            m = FENCE.match(line)
            if m:
                indent, fence, lang = len(m.group(1)), m.group(2), m.group(3)
                body = []
                i += 1
                while i < n and not re.match(r"^ {0,3}" + re.escape(fence[0]) + "{" + str(len(fence)) + r",}\s*$", lines[i]):
                    body.append(lines[i][indent:] if lines[i][:indent].strip() == "" else lines[i].lstrip())
                    i += 1
                i += 1
                out.append(self.code(lang, "\n".join(body)))
                continue
            m = HEADING.match(line)
            if m:
                out.append(self.heading(len(m.group(1)), m.group(2) or ""))
                i += 1
                continue
            if RULE.match(line):
                out.append("<hr />")
                i += 1
                continue
            if line.lstrip().startswith(">"):
                body = []
                while i < n and lines[i].strip():
                    s = lines[i].lstrip()
                    body.append(s[1:][1:] if s[1:2] == " " else s[1:] if s.startswith(">") else s)
                    i += 1
                out.append("<blockquote>\n" + "\n".join(self.blocks(body)) + "\n</blockquote>")
                continue
            if "|" in line and i + 1 < n and TABLE_SEP.match(lines[i + 1]) and "|" in lines[i + 1]:
                rows = [line, lines[i + 1]]
                i += 2
                while i < n and lines[i].strip() and "|" in lines[i]:
                    rows.append(lines[i])
                    i += 1
                out.append(self.table(rows))
                continue
            m = ITEM.match(line)
            if m:
                i = self.list_block(lines, i, out)
                continue
            body = []
            while i < n and lines[i].strip() and not self.interrupts(lines, i, bool(body)):
                body.append(lines[i].strip())
                i += 1
            out.append("<p>" + self.inline("\n".join(body)) + "</p>")
        return out

    def interrupts(self, lines, i, started):
        line = lines[i]
        if not started:
            return False
        if FENCE.match(line) or HEADING.match(line) or RULE.match(line) or line.lstrip().startswith(">"):
            return True
        if "|" in line and i + 1 < len(lines) and TABLE_SEP.match(lines[i + 1]) and "|" in lines[i + 1]:
            return True
        m = ITEM.match(line)
        return bool(m and m.group(4).strip() and (not m.group(2)[0].isdigit() or m.group(2)[:-1] == "1"))

    def list_block(self, lines, i, out):
        n = len(lines)
        first = ITEM.match(lines[i])
        ordered = first.group(2)[0].isdigit()
        start = int(first.group(2)[:-1]) if ordered else 1
        kind = first.group(2)[-1]
        items, loose = [], False
        while i < n:
            m = ITEM.match(lines[i])
            if not m or m.group(2)[0].isdigit() != ordered or m.group(2)[-1] != kind:
                break
            width = len(m.group(1)) + len(m.group(2)) + (len(m.group(3)) if m.group(4) else 1)
            if len(m.group(3)) > 4 and m.group(4):
                width = len(m.group(1)) + len(m.group(2)) + 1
            body = [m.group(4)]
            i += 1
            blank = False
            while i < n:
                line = lines[i]
                if not line.strip():
                    blank = True
                    body.append("")
                    i += 1
                    continue
                indent = len(line) - len(line.lstrip(" "))
                if indent >= width:
                    if blank and any(b.strip() for b in body[:-1]):
                        loose = True  # a blank line between two blocks of one item
                    body.append(line[width:])
                    blank = False
                    i += 1
                    continue
                if blank:
                    break
                if ITEM.match(line) or FENCE.match(line) or HEADING.match(line) or RULE.match(line):
                    break
                body.append(line.strip())  # lazy continuation
                i += 1
            while body and not body[-1].strip():
                body.pop()
            items.append(body)
            if blank and i < n and ITEM.match(lines[i]):
                nxt = ITEM.match(lines[i])
                if nxt.group(2)[0].isdigit() == ordered and nxt.group(2)[-1] == kind:
                    loose = True
            if blank and not (i < n and ITEM.match(lines[i])):
                break
        rendered = []
        for body in items:
            parts = self.blocks(body)
            if not loose:
                parts = [p[3:-4] if p.startswith("<p>") and p.endswith("</p>") else p for p in parts]
            rendered.append("<li>" + "\n".join(parts) + "</li>")
        tag = "ol" if ordered else "ul"
        attr = f' start="{start}"' if ordered and start != 1 else ""
        out.append(f"<{tag}{attr}>\n" + "\n".join(rendered) + f"\n</{tag}>")
        return i

    def heading(self, level, text):
        inner = self.inline(text)
        hid = slug(plain(inner), self.seen)
        self.headings.append((level, plain(inner), hid))
        if level == 1:
            return f'<h1 id="{hid}">{inner}</h1>'
        return f'<h{level} id="{hid}"><a class="anchor" href="#{hid}" aria-hidden="true" tabindex="-1">#</a>{inner}</h{level}>'

    def code(self, lang, text):
        cls = f' class="language-{html.escape(lang)}"' if lang else ""
        body = html.escape(text)
        if lang in ("", "sh", "shell", "console", "text", "bash"):
            body = re.sub(r"(?m)^\$(?= )", '<span class="prompt">$</span>', body)
        # `diagram`: a picture drawn in text, with no copy button. `prompt`: prose to paste into
        # an agent, wrapped like a paragraph.
        kind = {"diagram": "code diagram", "prompt": "code wrap"}.get(lang, "code")
        return f'<div class="{kind}"><pre><code{cls}>{body}</code></pre></div>'

    def table(self, rows):
        def cells(row):
            row = row.strip()
            if row.startswith("|"):
                row = row[1:]
            if row.endswith("|") and not row.endswith("\\|"):
                row = row[:-1]
            parts, cur, i, tick = [], "", 0, 0
            while i < len(row):
                c = row[i]
                if c == "\\" and i + 1 < len(row) and row[i + 1] == "|":
                    cur += "|"
                    i += 2
                    continue
                if c == "|":
                    parts.append(cur.strip())
                    cur = ""
                else:
                    cur += c
                i += 1
            parts.append(cur.strip())
            return parts

        head = cells(rows[0])
        aligns = []
        for c in cells(rows[1]):
            left, right = c.startswith(":"), c.endswith(":")
            aligns.append("center" if left and right else "right" if right else "left" if left else "")
        out = ['<div class="table"><table>']
        if any(head):  # a table with an empty header row is a list of label: value rows
            out.append("<thead><tr>")
            for j, c in enumerate(head):
                a = f' style="text-align:{aligns[j]}"' if j < len(aligns) and aligns[j] else ""
                out.append(f"<th{a}>{self.inline(c)}</th>")
            out.append("</tr></thead>")
        out.append("<tbody>")
        for r in rows[2:]:
            cs = cells(r)
            out.append("<tr>")
            for j in range(len(head)):
                c = cs[j] if j < len(cs) else ""
                a = f' style="text-align:{aligns[j]}"' if j < len(aligns) and aligns[j] else ""
                out.append(f"<td{a}>{self.inline(c)}</td>")
            out.append("</tr>")
        out.append("</tbody></table></div>")
        return "".join(out)

    # ---- inline

    def inline(self, text):
        keep = []

        def hold(s):
            keep.append(s)
            return f"\x00{len(keep) - 1}\x00"

        out, i, n = [], 0, len(text)
        while i < n:
            c = text[i]
            if c == "\\" and i + 1 < n and text[i + 1] in "\\`*_{}[]()#+-.!|<>~\"'":
                out.append(hold(html.escape(text[i + 1])))
                i += 2
                continue
            if c == "\\" and i + 1 < n and text[i + 1] == "\n":
                out.append(hold("<br />"))
                i += 2
                continue
            if c == "`":
                run = len(text[i:]) - len(text[i:].lstrip("`"))
                j = text.find("`" * run, i + run)
                while j != -1 and (text[j + run : j + run + 1] == "`" or text[j - 1] == "`"):
                    j = text.find("`" * run, j + 1)
                if j != -1:
                    body = text[i + run : j].replace("\n", " ")
                    if body.startswith(" ") and body.endswith(" ") and body.strip():
                        body = body[1:-1]
                    out.append(hold(f"<code>{html.escape(body)}</code>"))
                    i = j + run
                    continue
                out.append(hold("`" * run))
                i += run
                continue
            if c == "<":
                m = re.match(r"<((?:https?|mailto):[^\s<>]+)>", text[i:])
                if m:
                    out.append(hold(f'<a href="{html.escape(self.link(m.group(1)))}">{html.escape(m.group(1))}</a>'))
                    i += m.end()
                    continue
                m = re.match(r"</?([a-z]+)\s*/?>", text[i:])
                if m and m.group(1) in INLINE_TAGS:
                    out.append(hold(m.group(0)))
                    i += m.end()
                    continue
            if c == "!" and text[i + 1 : i + 2] == "[":
                got = self.bracket(text, i + 1)
                if got:
                    label, href, title, end = got
                    t = f' title="{html.escape(title)}"' if title else ""
                    out.append(hold(picture(self.link(href), plain(self.inline(label)), t)))
                    i = end
                    continue
            if c == "[":
                got = self.bracket(text, i)
                if got:
                    label, href, title, end = got
                    t = f' title="{html.escape(title)}"' if title else ""
                    out.append(hold(f'<a href="{html.escape(self.link(href))}"{t}>{self.inline(label)}</a>'))
                    i = end
                    continue
            if c in "hw" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] in "/\"'=")):
                m = re.match(r"(?:https?://|www\.)[^\s<]*[^\s<.,:;\"')\]*_]", text[i:])
                if m:
                    url = m.group(0)
                    href = url if url.startswith("http") else "https://" + url
                    out.append(hold(f'<a href="{html.escape(href)}">{html.escape(url)}</a>'))
                    i += m.end()
                    continue
            out.append(c)
            i += 1
        s = html.escape("".join(out), quote=False)
        s = re.sub(r"\*\*(?=\S)(.+?)(?<=\S)\*\*", r"<strong>\1</strong>", s)
        s = re.sub(r"(?<![\w*])__(?=\S)(.+?)(?<=\S)__(?![\w*])", r"<strong>\1</strong>", s)
        s = re.sub(r"(?<![\w*])\*(?=[^\s*])(.+?)(?<=[^\s*])\*(?![\w*])", r"<em>\1</em>", s)
        s = re.sub(r"(?<![\w])_(?=[^\s_])(.+?)(?<=[^\s_])_(?![\w])", r"<em>\1</em>", s)
        s = re.sub(r"~~(?=\S)(.+?)(?<=\S)~~", r"<del>\1</del>", s)
        s = re.sub(r" {2,}\n", "<br />\n", s)
        while "\x00" in s:
            s = re.sub(r"\x00(\d+)\x00", lambda m: keep[int(m.group(1))], s)
        return s

    def bracket(self, text, i):
        """`[label](href "title")` starting at text[i] == '[': (label, href, title, end) or None."""
        depth, j = 0, i
        while j < len(text):
            if text[j] == "\\":
                j += 2
                continue
            if text[j] == "`":
                k = text.find("`", j + 1)
                j = k + 1 if k != -1 else j + 1
                continue
            if text[j] == "[":
                depth += 1
            elif text[j] == "]":
                depth -= 1
                if depth == 0:
                    break
            j += 1
        else:
            return None
        if text[j + 1 : j + 2] != "(":
            return None
        k, depth = j + 2, 1
        while k < len(text) and depth:
            if text[k] == "(":
                depth += 1
            elif text[k] == ")":
                depth -= 1
            k += 1
        if depth:
            return None
        inside = text[j + 2 : k - 1].strip()
        m = re.match(r'^<?([^\s>]*)>?(?:\s+"(.*)")?$', inside)
        if not m:
            return None
        return text[i + 1 : j], m.group(1), m.group(2), k


def render(text, link=lambda href: href):
    """HTML for a Markdown document, and its headings as (level, text, id)."""
    r = Renderer(link)
    lines = text.replace("\r\n", "\n").replace("\t", "    ").split("\n")
    body = "\n".join(r.blocks(lines))
    return body, r.headings
