#!/usr/bin/env python3
"""Builds the Signals website into one folder of plain files.

    python3 website/build.py [folder]      (website/dist by default)
    python3 website/build.py folder --few  the module pictures in one script,
                                           for hosts that take few files

What it is made from:
  src/           the pages: index.html, home.html, resources.html, the guide
                 in Markdown, style.css and the scripts
  words.py       what the module reference says about modules and knobs
  data.json, static/img/modules
                 the modules themselves, written by the app:
                 cargo run --release -p sat-ui --example site_data -- <folder>
  ../docs/shortcuts.md   the keys and mouse page
"""
import base64
import html
import json
import re
import shutil
import struct
import sys
from pathlib import Path

from words import KNOBS, MODULES, SERIES

HERE = Path(__file__).parent
FEW = "--few" in sys.argv
OUT = Path(next((a for a in sys.argv[1:] if a[0] != "-"), HERE / "dist"))
esc = lambda s: html.escape(str(s), quote=True)
slug = lambda s: re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")
data = json.loads((HERE / "data.json").read_text())
KINDS = {m["kind"]: m for f in data["folders"] for m in f["modules"]}


def size(path):
    """Width and height of a lossless WebP."""
    b = path.read_bytes()[:40]
    i = b.index(b"VP8L")
    n = struct.unpack("<I", b[i + 9 : i + 13])[0]
    return (n & 0x3FFF) + 1, (n >> 14 & 0x3FFF) + 1


def picture(name, alt, cls=""):
    """A picture in light and dark; the style shows the one that fits."""
    w, h = size(HERE / f"static/img/{name}-light.webp")
    one = lambda look: (
        f'<img class="only-{look}" src="img/{name}-{look}.webp" alt="{esc(alt)}" width="{w // 2}" height="{h // 2}" loading="lazy">'
    )
    return f'<span class="pic {cls}" style="--w:{w // 2}px">{one("light")}{one("dark")}</span>'


def inline(s):
    code = []
    keep = lambda m: code.append(f"<code>{esc(m[1])}</code>") or f"\0{len(code) - 1}\0"
    s = esc(re.sub(r"`([^`]+)`", keep, s)).replace("&#x27;", "'").replace("&quot;", '"')
    s = re.sub(r"\[([^\]]+)\]\(([^)]+)\)", lambda m: f'<a href="{m[2].replace("_", "-") if m[2][0] == "#" else m[2]}">{m[1]}</a>', s)
    s = re.sub(r"\*\*([^*]+)\*\*", r"<strong>\1</strong>", s)
    return re.sub("\0(\\d+)\0", lambda m: code[int(m[1])], s)


def markdown(text, prefix):
    """The little Markdown the guide uses. Returns the HTML and its headings."""
    out, heads = [], []
    for block in re.split(r"\n\s*\n", text.strip()):
        lines = block.split("\n")
        if m := re.match(r"(##+) (.*)", block):
            at = f"{prefix}-{slug(m[2])}"
            heads.append((m[2], at))
            out.append(f'<h2 id="{at}">{inline(m[2])}</h2>')
        elif m := re.match(r"!\[(.*)\]\((.*)\)", block):
            out.append(f"<figure>{picture(m[2], m[1])}<figcaption>{esc(m[1])}</figcaption></figure>")
        elif block.startswith("|"):
            rows = [[c.strip() for c in re.split(r"(?<!\\)\|", l.strip()[1:-1])] for l in lines]
            row = lambda r, t: "<tr>" + "".join(f"<{t}>{inline(c)}</{t}>" for c in r) + "</tr>"
            body = "".join(row(r, "td") for r in rows[2:])
            out.append(f'<div class="wide"><table><thead>{row(rows[0], "th")}</thead><tbody>{body}</tbody></table></div>')
        elif re.match(r"(-|\d+\.) ", block):
            tag = "ul" if block[0] == "-" else "ol"
            items = re.split(r"\n(?=- |\d+\. )", block)
            items = "".join(f"<li>{inline(re.sub(r'^(-|[0-9]+[.]) ', '', i).replace(chr(10), ' '))}</li>" for i in items)
            out.append(f"<{tag}>{items}</{tag}>")
        else:
            out.append(f"<p>{inline(' '.join(lines))}</p>")
    return "\n".join(out), heads


def knob_rows(m):
    kind = m["kind"]
    rows, series = [], SERIES.get(kind)
    for k in m["knobs"]:
        own = KNOBS.get(f"{kind}.{k['key']}")
        text = own or KNOBS.get(k["key"])
        part = re.match(r"(c|s|lo|hi)\d+$|b\d+\.", k["key"]) and series
        if part:
            if series:
                first = k
                name, text, series = series[0], series[1], None
                if kind == "parametric_eq":
                    span = "20 Hz to 20 kHz, ±18 dB"
                else:
                    span = f"{first['read'][0]} to {first['read'][1]}"
                rows.append((name, text, span, ""))
            continue
        if k["unit"] == "Choice" and k["key"] in ("share", "key"):
            span, start = "song, a named one, custom", k["read"][2]
            if kind == "piano_roll":
                span += ", off"
        elif k["unit"] == "Choice":
            span, start = ", ".join(k["choices"]), k["read"][2]
        else:
            tidy = lambda s: s.replace("+0 ", "0 ") if s.startswith("+0") else s
            span, start = f"{tidy(k['read'][0])} to {tidy(k['read'][1])}", tidy(k["read"][2])
        rows.append((k["label"] or "sync", text, span, start))
    return rows


def port(p):
    audio = p.startswith("~")
    return f'<li class="{"audio" if audio else "signal"}">{esc(p.lstrip("~"))}</li>'


def module_article(m, folder, before, after):
    kind = m["kind"]
    ports = lambda ps, none: f'<ul class="ports">{"".join(map(port, ps))}</ul>' if ps else f"<p>{none}</p>"
    rows = "".join(
        f"<tr><th>{esc(n)}</th><td>{esc(t)}</td><td class=num>{esc(s)}</td><td class=num>{esc(d)}</td></tr>"
        for n, t, s, d in knob_rows(m)
    )
    knobs = (
        f'<h2>Knobs</h2><div class="wide"><table class="knobs"><thead><tr><th>Knob</th><th>What it does</th>'
        f"<th>Range</th><th>Starts at</th></tr></thead><tbody>{rows}</tbody></table></div>"
        if rows
        else ""
    )
    settings = "".join(f"<li>{esc(s)}</li>" for s in m["settings"])
    settings = f'<h2>Ready-made settings</h2><ul class="tags">{settings}</ul>' if settings else ""
    link = lambda k, rel, t: f'<a rel="{rel}" href="#module-{slug(k)}"><small>{t}</small>{esc(KINDS[k]["label"])}</a>' if k else "<span></span>"
    return f"""<article class="module z-{m['zone']}" id="module-{slug(kind)}" data-title="{esc(m['label'])}">
<p class="crumb"><a href="#modules">Modules</a> / {esc(folder)}</p>
<h1>{esc(m['label'])}</h1>
<p class="lead">{esc(MODULES[kind])}</p>
<div class="bench">{picture('modules/' + kind, 'The ' + m['label'] + ' module')}</div>
<div class="io"><div><h2>In</h2>{ports(m['in'], 'Nothing goes in.')}</div><div><h2>Out</h2>{ports(m['out'], 'Nothing comes out.')}</div></div>
{knobs}{settings}
<nav class="turn" aria-label="More modules">{link(before, 'prev', 'Previous')}{link(after, 'next', 'Next')}</nav>
</article>"""


def build():
    page = (HERE / "src/index.html").read_text()
    home = (HERE / "src/home.html").read_text()
    search = []

    # the guide
    chapters = []
    for f in sorted((HERE / "src/guide").glob("*.md")):
        title, rest = f.read_text().split("\n", 1)
        lead, body = re.match(r"> (.*)\n([\s\S]*)", rest).groups()
        at = "guide-" + f.stem.split("-", 1)[1]
        text, heads = markdown(body, at)
        chapters.append((at, title[2:], lead, text, heads))
    guide, toc = [], []
    for i, (at, title, lead, text, heads) in enumerate(chapters):
        search.append([title, at, "Guide", lead])
        search += [[h, a, title, ""] for h, a in heads]
        sub = "".join(f'<li><a href="#{a}">{esc(h)}</a></li>' for h, a in heads)
        toc.append(f'<li data-at="{at}"><a href="#{at}">{esc(title)}</a><ul>{sub}</ul></li>')
        link = lambda j, rel, t: (
            f'<a rel="{rel}" href="#{chapters[j][0]}"><small>{t}</small>{esc(chapters[j][1])}</a>' if 0 <= j < len(chapters) else "<span></span>"
        )
        guide.append(
            f'<article class="prose" id="{at}" data-title="{esc(title)}"><h1>{esc(title)}</h1><p class="lead">{esc(lead)}</p>{text}'
            f'<nav class="turn" aria-label="More chapters">{link(i - 1, "prev", "Previous")}{link(i + 1, "next", "Next")}</nav></article>'
        )
    contents = "".join(
        f'<li><a href="#{at}"><strong>{esc(t)}</strong><span>{esc(l)}</span></a></li>' for at, t, l, _, _ in chapters
    )

    # the modules
    flat = [(f["name"], m) for f in data["folders"] for m in f["modules"]]
    articles, tree, wall = [], [], []
    for i, (folder, m) in enumerate(flat):
        k = lambda j: flat[j][1]["kind"] if 0 <= j < len(flat) else None
        articles.append(module_article(m, folder, k(i - 1), k(i + 1)))
        search.append([m["label"], "module-" + slug(m["kind"]), folder, MODULES[m["kind"]]])
    for f in data["folders"]:
        items = "".join(
            f'<li><a class="z-{m["zone"]}" href="#module-{slug(m["kind"])}">{esc(m["label"])}</a></li>' for m in f["modules"]
        )
        tree.append(f'<li><span>{esc(f["name"])}</span><ul>{items}</ul></li>')
        cards = "".join(
            f'<a class="card" href="#module-{slug(m["kind"])}" data-words="{esc((m["label"] + " " + f["name"] + " " + MODULES[m["kind"]]).lower())}">'
            f'{picture("modules/" + m["kind"], m["label"])}</a>'
            for m in f["modules"]
        )
        wall.append(f'<section class="shelf"><h2>{esc(f["name"])} <small>{len(f["modules"])}</small></h2><div class="cards">{cards}</div></section>')
    names = "".join(
        f'<div><h3>{esc(f["name"])}</h3><ul>'
        + "".join(f'<li><a class="z-{m["zone"]}" href="#module-{slug(m["kind"])}">{esc(m["label"])}</a></li>' for m in f["modules"])
        + "</ul></div>"
        for f in data["folders"]
    )

    # sounds
    kind_of = {}
    for s in data["sounds"]:
        kind_of.setdefault(s["tags"][0], []).append(s)
    by_label = {}
    for m in KINDS.values():
        by_label.setdefault(m["label"], slug(m["kind"]))
    made = lambda s: ", ".join(f'<a href="#module-{by_label[x]}">{esc(x)}</a>' for x in dict.fromkeys(s["made"]))
    sounds = "".join(
        f'<tr><th>{esc(s["name"])}</th><td>{esc(t)}</td><td>{esc(", ".join("recorded" if x == "real" and "guitar" not in s["made"] else "modelled" if x == "real" else x for x in s["tags"][1:]))}</td><td>{made(s)}</td></tr>'
        for t, ss in kind_of.items()
        for s in ss
    )
    patterns = "".join(
        f'<tr><th>{esc(p["name"])}</th><td>{esc(p["tags"][0])}</td><td>{esc(", ".join(p["tags"][1:]))}</td>'
        f'<td><a href="#module-{by_label[p["by"]]}">{esc(p["by"])}</a>, {p["bars"]} bar{"s" * (p["bars"] > 1)}</td></tr>'
        for p in data["patterns"]
    )
    search += [[s["name"], "sounds", "Sound", " ".join(s["tags"])] for s in data["sounds"]]

    # keys
    keys = (HERE / "../docs/shortcuts.md").read_text().split("\n", 1)[1]
    keys = keys.replace(" Back to the [readme](../README.md).", "").replace("\nBack to the [readme](../README.md).", "")
    keys = re.sub(r"\(see\s+\[blocks\]\(#blocks\)\)", "(see [blocks](#keys-blocks))", keys)
    keys, key_heads = markdown(keys, "keys")
    search += [[h, a, "Keys and mouse", ""] for h, a in key_heads]
    key_toc = "".join(f'<li><a href="#{a}">{esc(h)}</a></li>' for h, a in key_heads)
    search += [["Who can use it", "resources", "Resources", "access download vonnue closed source"], ["Credits", "credits", "Resources", "licence recordings"]]

    fill = {
        "home": home,
        "resources": (HERE / "src/resources.html").read_text(),
        "guide-toc": "".join(toc),
        "guide-contents": contents,
        "guide": "\n".join(guide),
        "module-tree": "".join(tree),
        "module-wall": "".join(wall),
        "modules": "\n".join(articles),
        "module-names": names,
        "sounds": sounds,
        "patterns": patterns,
        "keys": keys,
        "keys-toc": key_toc,
        "module-count": len(flat),
        "sound-count": len(data["sounds"]),
        "setting-count": sum(len(m["settings"]) for _, m in flat),
    }
    for _ in range(2):
        page = re.sub(r"\{\{([a-z-]+)\}\}", lambda m: str(fill[m[1]]), page)
    page = re.sub(r"\{\{pic ([^|}]+)\|([^}]+)\}\}", lambda m: picture(m[1], m[2]), page)

    if OUT.exists():
        shutil.rmtree(OUT)
    shutil.copytree(HERE / "static", OUT)
    (OUT / "index.html").write_text(page)
    for f in ("style.css", "site.js", "patch.js"):
        shutil.copy(HERE / "src" / f, OUT / f)
    peaks = (HERE / "peaks.json").read_text().strip()
    (OUT / "data.js").write_text(f"window.SEARCH = {json.dumps(search)};\nwindow.PEAKS = {peaks};\n")
    check(page)
    if FEW:
        few(page)


def few(page):
    """Puts the module pictures into one script instead of a file each."""
    pics = {f"img/modules/{f.name}": base64.b64encode(f.read_bytes()).decode() for f in (OUT / "img/modules").iterdir()}
    page = page.replace(' src="img/modules/', ' data-src="img/modules/')
    page = page.replace('<script src="data.js">', '<script src="pictures.js" defer></script>\n<script src="data.js">')
    show = "for (const i of document.querySelectorAll('img[data-src]')) i.src = 'data:image/webp;base64,' + PICTURES[i.dataset.src];"
    (OUT / "pictures.js").write_text(f"const PICTURES = {json.dumps(pics)};\n{show}\n")
    (OUT / "index.html").write_text(page)
    shutil.rmtree(OUT / "img/modules")


def check(page):
    """Every link inside the site must lead somewhere."""
    ids = set(re.findall(r'\bid="([^"]+)"', page)) | set(re.findall(r'data-page="([^"]+)"', page))
    lost = {h for h in re.findall(r'href="#([^"]*)"', page) if h not in ids}
    missing = {s for s in re.findall(r'src="([^"]+)"', page) if not (OUT / s).exists()}
    if lost or missing:
        sys.exit(f"links to nowhere: {sorted(lost)}; missing files: {sorted(missing)}")
    print(f"built {OUT}: {len(page) // 1024} KB of HTML")


build()
