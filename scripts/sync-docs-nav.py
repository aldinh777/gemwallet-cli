"""Refresh or check the shared navigation for public and developer guides."""

import argparse
import os
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"
DEVELOPMENT = DOCS / "development"
LINK = re.compile(r"\[([^\]]+)\]\(([^)]+)\)")
START = "<!-- nav:start -->"
END = "<!-- nav:end -->"


def read_menu(directory):
    template = directory / "_nav.md"
    rows = []
    targets = set()
    for row in template.read_text().strip().split("\n\n"):
        links = []
        for item in row.split(" · "):
            match = LINK.fullmatch(item)
            if not match:
                sys.exit(f"Invalid navigation link in {template.relative_to(ROOT)}: {item}")
            label, path = match.groups()
            target = (directory / path).resolve()
            if ROOT not in target.parents or target.suffix != ".md" or not target.is_file():
                sys.exit(f"Expected a Markdown file in this repository: {path}")
            if target in targets:
                sys.exit(f"Duplicate navigation target: {path}")
            targets.add(target)
            links.append((target, label))
        rows.append(links)
    return rows


def render(page, links):
    items = []
    for target, label in links:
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

    public = read_menu(DOCS)
    developer = read_menu(DEVELOPMENT)
    targets = {target for row in public + developer for target, _ in row}
    pages = targets | set(ROOT.glob("*.md")) | set(DOCS.rglob("*.md"))
    updates = {}
    for page in sorted(pages):
        if page.name == "_nav.md" or page.is_symlink():
            continue
        menu = developer if DEVELOPMENT in page.parents else public
        text = page.read_text()
        lines = text.splitlines(keepends=True)
        markers = [i for i, line in enumerate(lines) if line.rstrip("\n") in (START, END)]
        if not markers and page not in targets and page.parent == ROOT:
            continue
        if [lines[i].rstrip("\n") for i in markers] != [START, END]:
            sys.exit(f"Expected one ordered navigation marker pair in {page.relative_to(ROOT)}")
        start, end = markers
        navigation = "\n\n".join(render(page, row) for row in menu)
        lines[start + 1:end] = ["\n", navigation + "\n"]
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
