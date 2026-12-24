"""Verify 5-language parity, links, anchors, assets, and code fences for MateDive docs."""
from pathlib import Path
import re
from urllib.parse import unquote, urlsplit

DOCS = Path(__file__).resolve().parent
LANGUAGES = ("en", "zh-CN", "ja", "es", "ko")


def articles(lang):
    folder = DOCS / "content" / lang
    return {p.relative_to(folder): p for p in folder.rglob("*.md")}


def headings(path):
    return re.findall(r"^## (.+)$", path.read_text(encoding="utf-8"), re.M)


def anchors(path):
    for heading in re.findall(r"^#{1,6} (.+)$", path.read_text(encoding="utf-8"), re.M):
        yield re.sub(r"[^\w -]", "", heading.lower()).replace(" ", "-")


def check():
    errors = []
    reference = articles("en")
    if not reference:
        raise SystemExit("No English docs found under docs/content/en/")

    pages = []
    for lang in LANGUAGES:
        translated = articles(lang)
        pages.extend(translated.values())
        for key in sorted(reference.keys() ^ translated.keys()):
            errors.append(f"{lang}: article mismatch {key}")
        for key in sorted(reference.keys() & translated.keys()):
            ref_h = len(headings(reference[key]))
            got_h = len(headings(translated[key]))
            if ref_h != got_h:
                errors.append(f"{lang}: section count mismatch in {key} ({got_h} != {ref_h})")

    for page in pages:
        fenced = False
        for number, line in enumerate(page.read_text(encoding="utf-8").splitlines(), 1):
            if line.lstrip().startswith("```"):
                fenced = not fenced
            if fenced:
                continue
            for href in re.findall(r"\]\(([^)\s]+)\)", line):
                url = urlsplit(href)
                if url.scheme or url.netloc:
                    continue
                target = page.parent / unquote(url.path) if url.path else page
                if not target.exists():
                    errors.append(f"{page.relative_to(DOCS)}:{number}: missing target {href}")
                elif url.fragment and target.suffix == ".md":
                    frag = unquote(url.fragment)
                    if frag not in set(anchors(target)):
                        errors.append(f"{page.relative_to(DOCS)}:{number}: missing anchor #{frag} in {url.path}")
        if fenced:
            errors.append(f"{page.relative_to(DOCS)}: unclosed code block")

    if errors:
        raise SystemExit("\n".join(errors))
    print(f"Checked {len(pages)} Markdown articles across {len(LANGUAGES)} languages ({len(reference)} topics).")


if __name__ == "__main__":
    check()
