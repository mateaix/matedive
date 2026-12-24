"""Verify 5-language parity, links, anchors, assets, and code fences for MateDive docs."""
from pathlib import Path
import re
import unicodedata
from urllib.parse import unquote, urlsplit

DOCS = Path(__file__).resolve().parent
LANGUAGES = ("en", "zh-CN", "ja", "es", "ko")
FENCE_RE = re.compile(r"^\s*(`{3,}|~{3,})")
INLINE_CODE_RE = re.compile(r"`[^`]*`")
LINK_RE = re.compile(r"\]\(([^)\s]+)\)")


def articles(lang):
    folder = DOCS / "content" / lang
    return {p.relative_to(folder): p for p in folder.rglob("*.md")}


def slug(heading):
    normalized = unicodedata.normalize("NFC", heading).lower()
    chars = [
        ch
        for ch in normalized
        if ch in ("_", " ", "-") or unicodedata.category(ch)[0] in ("L", "M", "N")
    ]
    return "".join(chars).replace(" ", "-")


def scan_lines(path):
    """Yield (line_no, line, is_prose) tracking backtick/tilde fences and lengths."""
    fence = None
    for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        m = FENCE_RE.match(line)
        if m:
            marker = m.group(1)
            if fence is None:
                fence = (marker[0], len(marker))
                yield number, line, False
                continue
            if marker[0] == fence[0] and len(marker) >= fence[1] and re.match(r"^\s*(?:`{3,}|~{3,})\s*$", line):
                fence = None
                yield number, line, False
                continue
        yield number, line, fence is None
    if fence is not None:
        yield -1, "", False


def parse_structure(path):
    h1s = []
    h2s = []
    anchor_list = []
    unclosed = False
    for number, line, is_prose in scan_lines(path):
        if number == -1:
            unclosed = True
            continue
        if not is_prose:
            continue
        m = re.match(r"^(#{1,6}) (.+)$", line)
        if m:
            level, text = len(m.group(1)), m.group(2).strip()
            if level == 1:
                h1s.append(text)
            elif level == 2:
                h2s.append(text)
            anchor_list.append(slug(text))
    return h1s, h2s, anchor_list, unclosed


def topics_from_catalog():
    catalog = (DOCS / "src" / "catalog-data.js").read_text(encoding="utf-8")
    pattern = r"\['([\w-]+)',\s*'([\w-]+)'(?:,\s*'([\w.-]+)')?\]"
    return {
        Path(folder) / (fname if fname else f"{tid}.md")
        for tid, folder, fname in re.findall(pattern, catalog)
    }


def is_release_file(rel_path):
    return (
        len(rel_path.parts) == 2
        and rel_path.parts[0] == "changelog"
        and re.match(r"^v\d+\.\d+\.\d+(?:-[\w.]+)?\.md$", rel_path.parts[1]) is not None
    )


def check():
    errors = []
    reference = articles("en")
    if not reference:
        raise SystemExit("No English docs found under docs/content/en/")

    catalog_topics = topics_from_catalog()
    non_release = {k for k in reference if not is_release_file(k)}
    for extra in sorted(non_release - catalog_topics):
        errors.append(f"en: {extra} is missing from topicsMeta in docs/src/catalog-data.js")
    for missing in sorted(catalog_topics - non_release):
        errors.append(f"catalog-data.js: topicsMeta references missing file en/{missing}")

    pages = []
    for lang in LANGUAGES:
        translated = articles(lang)
        pages.extend(translated.values())
        for key in sorted(reference.keys() ^ translated.keys()):
            errors.append(f"{lang}: article mismatch {key}")
        for key in sorted(reference.keys() & translated.keys()):
            _, ref_h2, _, _ = parse_structure(reference[key])
            _, got_h2, _, _ = parse_structure(translated[key])
            if len(ref_h2) != len(got_h2):
                errors.append(f"{lang}: section count mismatch in {key} ({len(got_h2)} != {len(ref_h2)})")

    for page in pages:
        rel = page.relative_to(DOCS)
        h1s, _, anchor_list, unclosed = parse_structure(page)
        if unclosed:
            errors.append(f"{rel}: unclosed code block")
        if len(h1s) != 1:
            errors.append(f"{rel}: expected exactly 1 H1 heading, found {len(h1s)}")
        seen = set()
        for anc in anchor_list:
            if anc in seen:
                errors.append(f"{rel}: duplicate heading anchor #{anc}")
            seen.add(anc)

        for number, line, is_prose in scan_lines(page):
            if number == -1 or not is_prose:
                continue
            stripped = INLINE_CODE_RE.sub("", line)
            for href in LINK_RE.findall(stripped):
                url = urlsplit(href)
                if url.scheme or url.netloc:
                    continue
                target = page.parent / unquote(url.path) if url.path else page
                if not target.exists():
                    errors.append(f"{rel}:{number}: missing target {href}")
                elif url.fragment and target.suffix == ".md":
                    frag = unicodedata.normalize("NFC", unquote(url.fragment))
                    _, _, target_anchors, _ = parse_structure(target)
                    if frag not in set(target_anchors):
                        errors.append(f"{rel}:{number}: missing anchor #{frag} in {url.path}")

    if errors:
        raise SystemExit("\n".join(errors))
    print(f"Checked {len(pages)} Markdown articles across {len(LANGUAGES)} languages ({len(reference)} topics).")


if __name__ == "__main__":
    check()
