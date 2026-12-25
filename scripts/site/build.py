#!/usr/bin/env python3
"""Build gittem.com: the files in site/ as they are, and docs/ rendered under /docs/.

Each page in docs/SUMMARY.md becomes /docs/<path>/ and is also served as Markdown at
/docs/<path>.md, so agents read the same text. The build adds /llms.txt, /docs/llms-full.txt,
a search index, a sitemap and 404.html.

    python3 scripts/site/build.py OUT                    write the site to OUT
    python3 scripts/site/build.py --check [--gm GM]     check links, anchors and the GUI's docs links; with --gm,
                                                         that the reference covers every command,
                                                         MCP tool and hub route, and that the commands
                                                         and flags the docs mention exist. Exits 1 on a problem.

Python 3 standard library only.
"""

import argparse
import hashlib
import html
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import md

ROOT = Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs"
SITE = ROOT / "site"
HERE = Path(__file__).resolve().parent
ORIGIN = "https://gittem.com"
REPO = "https://github.com/picolayer/gittem"
LINK = re.compile(r"(!?\[(?:[^\]\[]|\[[^\]]*\])*\]\()([^)\s]+)((?:\s+\"[^\"]*\")?\))")


def nav():
    """The sidebar: [(section, [(title, path)])], from docs/SUMMARY.md."""
    sections = []
    for line in (DOCS / "SUMMARY.md").read_text().splitlines():
        if line.startswith("## "):
            sections.append((line[3:].strip(), []))
        m = re.match(r"^- \[(.+)\]\((.+\.md)\)$", line.strip())
        if m and sections:
            sections[-1][1].append((m.group(1), m.group(2)))
    return sections


def url_of(path):
    return "/docs/" if path == "README.md" else "/docs/" + path[: -len(".md")] + "/"


def resolve(page, href, pages, markdown=False):
    """Where a link in docs/<page> points on the site. Markdown copies keep relative links
    between published pages, which resolve the same next to each other."""
    if re.match(r"^[a-z][a-z0-9+.-]*:", href) or href.startswith(("#", "/")):
        return href
    path, _, anchor = href.partition("#")
    frag = "#" + anchor if anchor else ""
    target = os.path.normpath(os.path.join(os.path.dirname(page), path))
    if not target.startswith(".."):
        if target in pages:
            return href if markdown else url_of(target) + frag
        if target.startswith("images/"):
            return "/docs/" + target
        kind = "tree" if (DOCS / target).is_dir() else "blob"
        return f"{REPO}/{kind}/main/docs/{target}{frag}"
    repo_path = os.path.normpath(os.path.join("docs", target))
    if repo_path.startswith("site/"):
        rest = repo_path[len("site/") :]
        if rest == "index.html" or rest.endswith("/index.html"):
            rest = rest[: -len("index.html")]
        return "/" + rest + frag
    kind = "tree" if (ROOT / repo_path).is_dir() else "blob"
    return f"{REPO}/{kind}/main/{repo_path}{frag}"


def outside_code(text, fn):
    """Apply fn to the parts of a Markdown text outside fenced code blocks."""
    out, buf, fence = [], [], None
    for line in text.split("\n"):
        m = re.match(r"^\s*(`{3,}|~{3,})", line)
        if fence is None and m:
            out.append(fn("\n".join(buf)))
            buf, fence = [line], m.group(1)
            continue
        if fence is not None:
            buf.append(line)
            if re.match(r"^\s*" + re.escape(fence[0]) + "{" + str(len(fence)) + r",}\s*$", line) and len(buf) > 1:
                out.append("\n".join(buf))
                buf, fence = [], None
            continue
        buf.append(line)
    out.append(("\n".join(buf)) if fence is not None else fn("\n".join(buf)))
    return "\n".join(out)


def markdown_copy(page, text, pages):
    """The page's Markdown as served at /docs/<path>.md: links that leave the docs made absolute."""

    def fix(part):
        def one(m):
            href = resolve(page, m.group(2), pages, markdown=True)
            if href.startswith("/"):
                href = ORIGIN + href
            return m.group(1) + href + m.group(3)

        return LINK.sub(one, part)

    return outside_code(text, fix)


def release():
    """The latest release in CHANGELOG.md, as (version, date), and how many entries wait for the next."""
    m = re.search(r"^## \[?v?(\d+\.\d+\.\d+)\]?.*?(\d{4}-\d{2}-\d{2})", (ROOT / "CHANGELOG.md").read_text(), re.M)
    return (m.groups() if m else None), len(list((ROOT / ".gittem/changes").glob("*.md")))


def release_note():
    """What the docs home says about the version these pages describe."""
    latest, waiting = release()
    if not latest or not waiting:
        return ""
    return (
        f"> **Which version is this?** These pages follow the `main` branch. The latest release is {latest[0]} "
        f"({latest[1]}), and `main` has {waiting} changes since. If a tool answers differently from its page, compare "
        f"`gm --version`, and see [what is new since the release]({REPO}/tree/main/.gittem/changes).\n\n"
    )


class Page:
    def __init__(self, path, title, section):
        self.path, self.nav_title, self.section = path, title, section
        self.text = (DOCS / path).read_text()
        if path == "README.md":
            self.text = self.text.replace("\n## ", "\n" + release_note() + "## ", 1)
        self.links = []
        self.body, self.headings = md.render(self.text, self._link)
        h1 = [h for h in self.headings if h[0] == 1]
        self.title = h1[0][1] if h1 else title
        first = re.search(r"<p>(.*?)</p>", self.body, re.S)
        desc = md.plain(first.group(1)) if first else ""
        desc = re.sub(r"\s+", " ", desc).strip()
        self.description = desc if len(desc) <= 220 else desc[:217].rsplit(" ", 1)[0] + "…"
        self.ids = {h[2] for h in self.headings} | set(re.findall(r'\sid="([^"]+)"', self.body))

    def _link(self, href):
        self.links.append(href)
        return resolve(self.path, href, PAGES)

    @property
    def url(self):
        return url_of(self.path)


PAGES = {}


def load():
    sections = nav()
    for section, items in sections:
        for title, path in items:
            PAGES[path] = None
    for section, items in sections:
        for title, path in items:
            if not (DOCS / path).is_file():
                continue
            PAGES[path] = Page(path, title, section)
    return sections


def sidebar(sections, current):
    out = []
    for section, items in sections:
        out.append(f'<p class="group">{html.escape(section)}</p><ul>')
        for title, path in items:
            here = ' aria-current="page"' if path == current else ""
            out.append(f'<li><a href="{url_of(path)}"{here}>{html.escape(title)}</a></li>')
        out.append("</ul>")
    return "\n".join(out)


def toc(page):
    hs = [h for h in page.headings if h[0] in (2, 3)]
    if len(hs) < 2:
        return ""
    items = "".join(f'<li class="l{lv}"><a href="#{hid}">{html.escape(t)}</a></li>' for lv, t, hid in hs)
    return f'<p class="label">On this page</p><ol>{items}</ol>'


def pager(order, i):
    out = []
    if i > 0:
        p = PAGES[order[i - 1]]
        out.append(f'<a class="prev" href="{p.url}"><span>Previous</span>{html.escape(p.nav_title)}</a>')
    if i + 1 < len(order):
        n = PAGES[order[i + 1]]
        out.append(f'<a class="next" href="{n.url}"><span>Next</span>{html.escape(n.nav_title)}</a>')
    return "".join(out)


def build(out, draft=False):
    sections = load()
    missing = [p for p, v in PAGES.items() if v is None]
    if missing and not draft:
        sys.exit(f"docs/SUMMARY.md lists pages that don't exist: {', '.join(missing)}")
    if missing:
        print(f"draft: leaving out {', '.join(missing)}", file=sys.stderr)
        sections = [(s, [(t, p) for t, p in items if PAGES[p]]) for s, items in sections]
        for p in missing:
            del PAGES[p]
    order = [path for _, items in sections for _, path in items]
    css = (HERE / "docs.css").read_text()
    js = (HERE / "docs.js").read_text()
    version = hashlib.sha256((css + js).encode()).hexdigest()[:10]
    template = (HERE / "page.html").read_text()

    if out.exists():
        shutil.rmtree(out)
    shutil.copytree(SITE, out)
    docs = out / "docs"
    docs.mkdir(exist_ok=True)
    shutil.copytree(DOCS / "images", docs / "images")
    (docs / "docs.css").write_text(css)
    (docs / "docs.js").write_text(js)

    def render(fill):
        return re.sub(r"\{\{(\w+)\}\}", lambda m: fill[m.group(1)], template)

    index, full = [], []
    for i, path in enumerate(order):
        page = PAGES[path]
        raw = markdown_copy(path, page.text, PAGES)
        fill = {
            "title": html.escape(f"{page.title} · gittem docs" if path != "README.md" else "gittem docs"),
            "og_title": html.escape(page.title),
            "description": html.escape(page.description, quote=True),
            "canonical": ORIGIN + page.url,
            "markdown": "/docs/" + path,
            "version": version,
            "nav": sidebar(sections, path),
            "section": html.escape(page.section),
            "body": page.body,
            "edit": f"{REPO}/edit/main/docs/{path}",
            "pager": pager(order, i),
            "toc": toc(page),
        }
        text = render(fill)
        dest = docs / page.url[len("/docs/") :] / "index.html"
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(text)
        (docs / path).parent.mkdir(parents=True, exist_ok=True)
        (docs / path).write_text(raw)
        index.append(
            {
                "t": page.nav_title,
                "u": page.url,
                "s": page.section,
                "d": page.description,
                "h": [[t, hid] for lv, t, hid in page.headings if lv in (2, 3)],
            }
        )
        full.append(f"<!-- {ORIGIN}/docs/{path} -->\n\n{raw.strip()}\n")
    lost = render(not_found(sections, version))
    # No Markdown copy, and nothing to edit.
    lost = re.sub(r'\n\s*<div class="page-actions">.*?</div>', "", lost, flags=re.S)
    (out / "404.html").write_text(lost)
    (docs / "search.json").write_text(json.dumps(index, ensure_ascii=False, separators=(",", ":")))
    (docs / "llms-full.txt").write_text("\n\n---\n\n".join(full))
    (out / "llms.txt").write_text(llms_txt(sections))
    urls = ["/", "/benchmarks/"] + [PAGES[p].url for p in order]
    (out / "sitemap.xml").write_text(
        '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n'
        + "".join(f"  <url><loc>{ORIGIN}{u}</loc></url>\n" for u in urls)
        + "</urlset>\n"
    )
    latest, waiting = release()
    print(f"built {len(order)} docs pages into {out}")
    print(f"{waiting} changelog entries since release {latest[0] if latest else '(none)'}: the docs describe them, an install doesn't have them")


def not_found(sections, version):
    """404.html, which GitHub Pages serves for any address it doesn't know: the docs layout, with search."""
    return {
        "title": "Page not found · gittem",
        "og_title": "Page not found",
        "description": "There is no page at this address.",
        "canonical": ORIGIN + "/404.html",
        "markdown": "/llms.txt",
        "version": version,
        "nav": sidebar(sections, None),
        "section": "Not found",
        "body": (
            "<h1>Page not found</h1><p>There is no page at this address. Search the docs, pick a page from the menu, "
            'or start from <a href="/docs/">the docs home</a> or <a href="/">gittem.com</a>.</p>'
        ),
        "edit": f"{REPO}/tree/main/docs",
        "pager": "",
        "toc": "",
    }


def llms_txt(sections):
    lines = [
        "# gittem",
        "",
        "> gittem is an open-source git platform built for coding agents first: a hub that indexes your repositories and watches the work in flight, an MCP server and a CLI that give agents its tools, and a web GUI that shows people the same things.",
        "",
        "Every docs page below is Markdown at the URL shown; drop `.md` for the HTML page. To set gittem up in a repository, follow https://gittem.com/setup.md. All pages in one file: https://gittem.com/docs/llms-full.txt",
        "",
    ]
    for section, items in sections:
        lines.append(f"## {section}")
        lines.append("")
        for title, path in items:
            lines.append(f"- [{title}]({ORIGIN}/docs/{path}): {PAGES[path].description}")
        lines.append("")
    lines += ["## Optional", "", f"- [Benchmarks]({ORIGIN}/benchmarks/): gittem's tools measured against the alternatives, on public repositories", f"- [Source]({REPO}): the code, MIT", ""]
    return "\n".join(lines)


# ---- checks


def check(gm):
    problems = []
    sections = load()
    for path, page in PAGES.items():
        if page is None:
            problems.append(f"docs/SUMMARY.md: {path} doesn't exist")
    for path, page in PAGES.items():
        if page is None:
            continue
        for href in page.links:
            if re.match(r"^[a-z][a-z0-9+.-]*:", href) or href.startswith("/"):
                continue
            p, _, anchor = href.partition("#")
            if not p:
                if anchor and anchor not in page.ids:
                    problems.append(f"docs/{path}: no heading #{anchor} on this page")
                continue
            target = os.path.normpath(os.path.join(os.path.dirname(path), p))
            on_disk = (DOCS / target) if not target.startswith("..") else ROOT / os.path.normpath(os.path.join("docs", target))
            if not on_disk.exists():
                problems.append(f"docs/{path}: link to {href}: no such file")
                continue
            if anchor and target in PAGES and PAGES[target] is not None and anchor not in PAGES[target].ids:
                problems.append(f"docs/{path}: link to {href}: {target} has no heading #{anchor}")
    linked = {p for _, items in sections for _, p in items}
    for f in sorted(DOCS.glob("*/*.md")) + sorted(DOCS.glob("*.md")):
        rel = f.relative_to(DOCS).as_posix()
        if rel.startswith(("guide/", "reference/", "walkthroughs/")) and rel not in linked:
            problems.append(f"docs/{rel}: not in docs/SUMMARY.md, so the site doesn't publish it")
    problems += gui_links()
    problems += site_meta()
    problems += repeated_ids()
    problems += disagreeing_stories()
    if gm:
        problems += coverage(gm)
    for p in problems:
        print(p)
    print(f"docs: {len(problems)} problem(s) in {sum(1 for p in PAGES.values() if p)} pages")
    return 1 if problems else 0


def repeated_ids():
    """Ids of stories and roadmap items that a document gives to two rows, so a link to one is unclear."""
    problems = []
    for d in ("spec", "ux"):
        for f in sorted((DOCS / d).rglob("*.md")):
            seen = set()
            for i in re.findall(r"^\| ([A-Z]{1,3}\d+) \|", f.read_text(), re.M):
                if i in seen:
                    problems.append(f"{f.relative_to(ROOT)}: two rows have the id {i}")
                seen.add(i)
    return problems


def disagreeing_stories():
    """Agent stories and the roadmap items they name (`built (R3)`), where only one is still planned."""
    roadmap = {}
    for row in re.findall(r"^\| [A-Z]+\d+ \|.*\|$", (DOCS / "spec/09-roadmap.md").read_text(), re.M):
        cells = [c.strip() for c in row.strip("|").split("|")]
        roadmap[cells[0]] = cells[-1]
    problems = []
    stories = (DOCS / "ux/agent-stories.md").read_text()
    for story, status, item in re.findall(r"^\| (AS\d+) \|.*\| ([a-z ]+) \(([A-Z]+\d+)\) \|$", stories, re.M):
        if item not in roadmap:
            problems.append(f"docs/ux/agent-stories.md: {story} names {item}, which the roadmap doesn't have")
        elif (status == "planned") != roadmap[item].startswith(("planned", "open")):
            problems.append(f"docs/ux/agent-stories.md: {story} is {status}, but {item} on the roadmap is {roadmap[item]}")
    return problems


def site_meta():
    """What a shared link and a crawler need: a card image, a canonical address, robots.txt."""
    problems = []
    for f in (SITE / "index.html", SITE / "benchmarks" / "index.html", HERE / "page.html"):
        text = f.read_text()
        for what in ('property="og:image"', 'name="twitter:card"', 'rel="canonical"'):
            if what not in text:
                problems.append(f"{f.relative_to(ROOT)}: no {what}")
    card = SITE / "og.png"
    size = card.read_bytes()[16:24] if card.is_file() else b""
    if size != (1200).to_bytes(4, "big") + (630).to_bytes(4, "big"):
        problems.append("site/og.png: missing, or not 1200 x 630 (scripts/site/media/card.mjs draws it)")
    robots = SITE / "robots.txt"
    if not robots.is_file() or f"Sitemap: {ORIGIN}/sitemap.xml" not in robots.read_text():
        problems.append("site/robots.txt: missing, or doesn't name the sitemap")
    return problems


def gui_links():
    """The GUI links to docs pages by path (`DocsLink path=`, `docsUrl(...)`): each must be published."""
    problems = []
    for f in sorted((ROOT / "web" / "src").rglob("*.ts*")):
        for m in re.finditer(r'(?:path=|docsUrl\()"([\w./-]+\.md)(?:#([\w-]+))?"', f.read_text()):
            target, anchor = m.group(1), m.group(2)
            where = f"{f.relative_to(ROOT)}: docs link {m.group(1)}{'#' + anchor if anchor else ''}"
            if PAGES.get(target) is None:
                problems.append(f"{where}: the site doesn't publish {target}")
            elif anchor and anchor not in PAGES[target].ids:
                problems.append(f"{where}: {target} has no heading #{anchor}")
    return problems


def run(gm, *args):
    env = dict(os.environ, GITTEM_HUB="http://127.0.0.1:9", GITTEM_FETCH="off")
    return subprocess.run([gm, *args], capture_output=True, text=True, env=env).stdout


def all_commands(help_text):
    """The commands `gm --help` lists, in groups, before its options."""
    listed = help_text.split("\nOptions:")[0]
    return re.findall(r"^  ([a-z][a-z-]*) ", listed, re.M)


def commands(help_text):
    names, on = [], False
    for line in help_text.splitlines():
        if line.startswith("Commands:"):
            on = True
            continue
        if on:
            if not line.strip():
                break
            name = line.split()[0]
            if name != "help":
                names.append(name)
    return names


def documented(text):
    """What a page says to type: (line, the words after `gm`), from code spans and code blocks."""
    fenced = False
    for n, line in enumerate(text.splitlines(), 1):
        if line.lstrip().startswith("```"):
            fenced = not fenced
            continue
        if fenced:
            found = re.findall(r"^\s*(?:\$ )?gm (.*)", line)
        else:
            found = re.findall(r"`(?:\$ )?gm ([^`]*)`", line)
        for cmd in found:
            # Quoted text is a message or a question, not flags.
            cmd = re.sub(r"\"[^\"]*\"|'[^']*'", "TEXT", cmd)
            # Up to a comment, the next command of the line, or another program's arguments.
            yield n, re.split(r"\s+(?:#|&&|\|\||\||;|--)(?:\s|$)|\s{2,}", cmd)[0].split()


def takes_argument(help_text):
    """Whether a command with subcommands also takes a word that isn't one."""
    usage = re.search(r"^Usage: .*$", help_text, re.M)
    return bool(usage and re.search(r"[\[<](?!OPTIONS|COMMAND)[A-Z_]+[\]>]", usage[0]))


def unknown_commands(gm):
    """Commands, subcommands and long flags that the docs mention and gm doesn't have."""
    helps = {}

    def text(*path):
        if path not in helps:
            helps[path] = run(gm, "help", *path)
        return helps[path]

    tops = set(all_commands(run(gm, "--help"))) | {"help"}
    pages = [p for d in ("guide", "reference", "walkthroughs") for p in sorted((DOCS / d).rglob("*.md"))]
    problems = []
    for page in [ROOT / "README.md", DOCS / "README.md", *pages]:
        for n, words in documented(page.read_text()):
            # `gm test: 4 passed` is output, `gm <command>` a placeholder.
            if not words or (words[0] not in tops and not re.fullmatch(r"[a-z][a-z-]*", words[0])):
                continue
            where = f"{page.relative_to(ROOT)}:{n}"
            # The list of commands leaves out aliases, such as `gm wt`.
            if words[0] not in tops and not text(words[0]):
                problems.append(f"{where}: `gm {words[0]}` doesn't exist")
                continue
            path = [words[0]]
            if words[0] == "help":
                continue
            subs = commands(text(*path))
            if subs and len(words) > 1 and re.fullmatch(r"[a-z][a-z-]*", words[1]):
                if words[1] in subs:
                    path.append(words[1])
                elif not takes_argument(text(*path)):
                    problems.append(f"{where}: `gm {words[0]} {words[1]}` doesn't exist")
                    continue
                # A subcommand's own: `gm hub key add`.
                if len(path) == 2 and len(words) > 2 and words[2] in commands(text(*path)):
                    path.append(words[2])
            # What follows is the command line of another program.
            if path in (["run"], ["ext", "run"]):
                continue
            known = set(re.findall(r"--[a-z][a-z-]*", " ".join(text(*path[: i + 1]) for i in range(len(path)))))
            for w in words[1:]:
                flag = re.match(r"\[?(--[a-z][a-z-]*)", w)
                if flag and flag[1] not in known:
                    problems.append(f"{where}: `gm {' '.join(path)}` has no {flag[1]}")
    return problems


def coverage(gm):
    """Every command, MCP tool and hub route is in the reference."""
    problems = []
    cli = (DOCS / "reference/cli.md").read_text()
    for c in all_commands(run(gm, "--help")):
        head = re.search(rf"^## `gm {c}`.*$", cli, re.M)
        if not head:
            problems.append(f"docs/reference/cli.md: no section for `gm {c}`")
            continue
        nxt = re.search(r"^## ", cli[head.end() :], re.M)
        section = cli[head.start() : head.end() + (nxt.start() if nxt else len(cli))]
        for s in commands(run(gm, "help", c)):
            # `gm c s`, or s in the section's usage line (`[s]`, `s|t`) or a table cell (`s`).
            if not re.search(rf"gm {c} \[?{s}\b|`{s}\b|[\[|]{s}[\]|]", section):
                problems.append(f"docs/reference/cli.md: the `gm {c}` section doesn't mention `{s}`")
    mcp = (DOCS / "reference/mcp.md").read_text()
    for line in run(gm, "tool").splitlines():
        if not line.strip():
            break
        t = line.split()[0]
        if not re.search(rf"^#+ `{t}`|\[`{t}`\]\(#", mcp, re.M):
            problems.append(f"docs/reference/mcp.md: no section or row for the `{t}` tool")
    problems += unknown_commands(gm)
    api = (DOCS / "reference/api.md").read_text()
    routes = set()
    for f in (ROOT / "crates/gm/src/hub").rglob("*.rs"):
        if f.name == "tests.rs" or "tests" in f.parts:
            continue
        routes.update(re.findall(r'\.route\(\s*"([^"]+)"', f.read_text()))
    for r in sorted(routes):
        if r == "/":
            continue
        parts = [re.escape(s) if not s.startswith(("{", ":")) else r"[^/\s`|?)]+" for s in r.strip("/").split("/")]
        if not re.search(r"/" + "/".join(parts) + r"(?![\w-])", api):
            problems.append(f"docs/reference/api.md: the route {r} isn't documented")
    return problems


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("out", nargs="?", type=Path, help="folder to write the site to")
    ap.add_argument("--check", action="store_true", help="check links, anchors and coverage; write nothing")
    ap.add_argument("--gm", help="a gm binary, to check that the reference covers it")
    ap.add_argument("--draft", action="store_true", help="build without the pages that don't exist yet")
    a = ap.parse_args()
    if a.check:
        sys.exit(check(a.gm))
    if not a.out:
        ap.error("give a folder to write the site to, or --check")
    build(a.out.resolve(), a.draft)


if __name__ == "__main__":
    main()
