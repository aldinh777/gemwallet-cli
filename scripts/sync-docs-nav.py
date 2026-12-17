"""Refresh or check the shared navigation defined in docs/_nav.md."""

import argparse
import os
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
TEMPLATE = ROOT / "docs/_nav.md"
START = "<!-- nav:start -->"
END = "<!-- nav:end -->"


def read_links():
    links = {}
    for item in TEMPLATE.read_text().strip().split(" · "):
        match = re.fullmatch(r"\[([^\]]+)\]\(([^)]+)\)", item)
        if not match:
            sys.exit(f"Invalid navigation link in docs/_nav.md: {item}")
        label, path = match.groups()
        target = (TEMPLATE.parent / path).resolve()
        if ROOT not in target.parents or target.suffix != ".md" or not target.is_file():
            sys.exit(f"Expected a Markdown file in this repository: {path}")
        if target in links:
            sys.exit(f"Duplicate navigation target: {path}")
        links[target] = label
    return links


def render(page, links):
    items = []
    for target, label in links.items():
        if page == target:
            items.append(f"**{label}**")
        else:
            path = Path(os.path.relpath(target, page.parent)).as_posix()
            items.append(f"[{label}]({path})")
    return " · ".join(items)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="report stale pages without writing")
    args = parser.parse_args()

    links = read_links()
    pages = set(links) | set(ROOT.glob("*.md")) | set(TEMPLATE.parent.glob("*.md"))
    updates = {}
    for page in sorted(pages):
        text = page.read_text()
        lines = text.splitlines(keepends=True)
        markers = [i for i, line in enumerate(lines) if line.rstrip("\n") in (START, END)]
        if not markers and page not in links:
            continue
        if [lines[i].rstrip("\n") for i in markers] != [START, END]:
            sys.exit(f"Expected one ordered navigation marker pair in {page.relative_to(ROOT)}")
        start, end = markers
        lines[start + 1:end] = ["\n", render(page, links) + "\n"]
        updated = "".join(lines)
        if updated != text:
            updates[page] = updated

    for page, updated in updates.items():
        if not args.check:
            page.write_text(updated)
        print("Stale" if args.check else "Updated", page.relative_to(ROOT))
    if args.check and updates:
        sys.exit("Run 'just sync-docs' to refresh the navigation.")


if __name__ == "__main__":
    main()
