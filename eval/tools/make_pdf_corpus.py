"""Renders the Markdown sample corpus as PDF, for the PDF comparison in eval/pdf_comparison.md.

    python eval/tools/make_pdf_corpus.py eval/corpus data/pdf/outline --outline
    python eval/tools/make_pdf_corpus.py eval/corpus data/pdf/no-outline

Needs reportlab, and Arial and Consolas from a Windows installation (set FONT_DIR to change).
Every page gets a running header and a page number, as real documents do. Markdown headings
become headings in a larger bold font and, with --outline, PDF bookmarks. Front-matter `acl:`
groups become `<name>.pdf.acl` files; a root `.acl` file grants `public` to the rest. Files that
are not Markdown are copied unchanged.
"""

import argparse
import os
import re
import shutil
from pathlib import Path
from xml.sax.saxutils import escape

from reportlab.lib.pagesizes import A4
from reportlab.lib.styles import ParagraphStyle
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont
from reportlab.platypus import BaseDocTemplate, Flowable, Frame, PageTemplate, Paragraph, XPreformatted

FONT_DIR = Path(os.environ.get("FONT_DIR", r"C:\Windows\Fonts"))
for name, file in [("Body", "arial.ttf"), ("Bold", "arialbd.ttf"), ("Mono", "consola.ttf")]:
    pdfmetrics.registerFont(TTFont(name, str(FONT_DIR / file)))

BODY = ParagraphStyle("body", fontName="Body", fontSize=10.5, leading=14, spaceAfter=7)
CODE = ParagraphStyle("code", fontName="Mono", fontSize=8.5, leading=11, spaceBefore=3, spaceAfter=9)
HEADINGS = {
    level: ParagraphStyle(f"h{level}", fontName="Bold", fontSize=size, leading=size * 1.25,
                          spaceBefore=12, spaceAfter=8, keepWithNext=1)
    for level, size in {1: 18, 2: 15, 3: 13, 4: 12, 5: 11.5, 6: 11.5}.items()
}


class Bookmark(Flowable):
    def __init__(self, key, title, level):
        super().__init__()
        self.key, self.title, self.level = key, title, level
        self.keepWithNext = 1

    def wrap(self, *_):
        return 0, 0

    def draw(self):
        x, y = self.canv.absolutePosition(0, 0)
        self.canv.bookmarkPage(self.key, fit="XYZ", left=0, top=y)
        self.canv.addOutlineEntry(self.title, self.key, self.level)


def plain(text):
    """Heading text without Markdown markup, the way a Markdown parser reads it."""
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    text = re.sub(r"\[([^\]]*)\]\[[^\]]*\]", r"\1", text)
    return re.sub(r"[`*]", "", text).strip()


def split_front_matter(text):
    match = re.match(r"---\n(.*?)\n---\n", text, re.S)
    if not match:
        return {}, text
    fields = dict(line.split(":", 1) for line in match.group(1).splitlines() if ":" in line)
    return {k.strip(): v.strip().strip("\"'") for k, v in fields.items()}, text[match.end():]


def blocks(body):
    """(kind, level, text) for headings, fenced code and paragraphs or list items."""
    paragraph, code, fence = [], [], None
    for line in body.split("\n"):
        if fence:
            if line.strip().startswith(fence):
                yield "code", 0, "\n".join(code)
                code, fence = [], None
            else:
                code.append(line)
            continue
        opening = re.match(r"\s*(```+|~~~+)", line)
        heading = re.match(r"(#{1,6})\s+(.*)", line)
        item = re.match(r"\s*([-*+]|\d+\.)\s+", line)
        if (opening or heading or item or not line.strip()) and paragraph:
            yield "text", 0, " ".join(paragraph)
            paragraph = []
        if opening:
            fence = opening.group(1)
        elif heading:
            yield "heading", len(heading.group(1)), heading.group(2)
        elif line.strip():
            paragraph.append(line.strip())
    if code:
        yield "code", 0, "\n".join(code)
    if paragraph:
        yield "text", 0, " ".join(paragraph)


def render(source, target, outline):
    front, body = split_front_matter(source.read_text(encoding="utf-8").replace("\r\n", "\n"))
    story, open_levels, count, title = [], [], 0, front.get("title")
    for kind, level, text in blocks(body):
        if kind == "heading":
            heading = plain(text)
            title = title or (heading if level == 1 else None)
            if outline:
                # Nest by the enclosing headings; reportlab refuses to skip outline levels.
                while open_levels and open_levels[-1] >= level:
                    open_levels.pop()
                depth = len(open_levels)
                open_levels.append(level)
                count += 1
                story.append(Bookmark(f"h{count}", heading, depth))
            story.append(Paragraph(escape(heading), HEADINGS[level]))
        elif kind == "code":
            story.append(XPreformatted(escape(text), CODE))
        else:
            story.append(Paragraph(escape(text), BODY))
    title = title or source.stem

    def decorate(canvas, doc):
        canvas.setFont("Body", 8)
        canvas.drawString(56, A4[1] - 32, f"Sample corpus - {title}")
        canvas.drawCentredString(A4[0] / 2, 30, f"Page {doc.page}")

    target.parent.mkdir(parents=True, exist_ok=True)
    doc = BaseDocTemplate(str(target), pagesize=A4, title=title)
    frame = Frame(56, 52, A4[0] - 112, A4[1] - 104)
    doc.addPageTemplates([PageTemplate(id="page", frames=[frame], onPage=decorate)])
    doc.build(story)
    groups = front.get("acl") or front.get("acl_groups")
    if groups:
        Path(f"{target}.acl").write_text(groups.strip("[]") + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("corpus", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--outline", action="store_true")
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / ".acl").write_text("public\n", encoding="utf-8")
    rendered = copied = 0
    for source in sorted(p for p in args.corpus.rglob("*") if p.is_file()):
        relative = source.relative_to(args.corpus)
        if source.suffix.lower() == ".md":
            render(source, args.out / relative.with_suffix(".pdf"), args.outline)
            rendered += 1
        else:
            (args.out / relative).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, args.out / relative)
            copied += 1
    print(f"rendered {rendered} PDFs, copied {copied} other files to {args.out}")


if __name__ == "__main__":
    main()
