"""Build the portable guide set and optional static site from the same Markdown."""
import argparse
import html
import os
import re
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"
GUIDES = """START-HERE desktop desktop-tuning FIRMWARE-START-HERE compatibility
camera-presence display-controls display-groups monitor-inputs linux-plasma
presence-adapters protocol presence-actions animation-presets validation releases
host-handoff hardware cli oled developer-events hdr-format""".split()
REPO = "https://github.com/JediRhymeTrix/PresSense"
LINK = re.compile(r"\]\(([^)\s]+)\)")


def guides():
    # The IDF container runs under a different owner from the Actions checkout.
    if os.environ.get("GITHUB_ACTIONS") == "true":
        revision = os.environ.get("GITHUB_SHA", "")
    else:
        revision = subprocess.check_output(["git", "rev-parse", "--verify", "HEAD"], cwd=ROOT, text=True).strip()
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("Invalid source commit")
    pages = {}
    for name in GUIDES:
        text = (DOCS / (name + ".md")).read_text(encoding="utf8")
        text = text.replace("../README.md#quick-start", "START-HERE.md")
        for link in ("getting-started.md#firmware", "../CHANGELOG.md", "../tools/bench/README.md",
                     "../tools/managed-update/REHEARSAL.md", "qa/ui-combined-acceptance.md"):
            path, sep, anchor = link.partition("#")
            source = (DOCS / path).resolve()
            if not source.is_file():
                raise ValueError(f"Missing guide reference: {link}")
            target = source.relative_to(ROOT).as_posix() + sep + anchor
            text = text.replace(f"]({link})", f"]({REPO}/blob/{revision}/{target})")
        pages[name + ".md"] = text
    for name, text in pages.items():
        for ref in LINK.findall(text):
            if ref.startswith("https://"):
                continue
            dest, _, fragment = ref.partition("#")
            target = pages.get(dest or name)
            if target is None or fragment and fragment not in {
                re.sub(r"[^\w -]", "", h.lower()).replace(" ", "-")
                for h in re.findall("^#+ (.*)$", target, re.M)
            }:
                raise ValueError(f"{name} has a broken link to {ref}")
    return pages


def site(out, pages):
    from markdown_it import MarkdownIt
    md = MarkdownIt("commonmark", {"html": False}).enable("table")
    for f in ["pressense-mark.svg", "presence-loop.svg"]:
        shutil.copyfile(DOCS / "media" / f, out / f)
    shutil.copyfile(ROOT / "site/style.css", out / "style.css")
    shell = (ROOT / "site/template.html").read_text(encoding="utf8")
    (out / ".nojekyll").touch()
    for name, text in pages.items():
        tokens = md.parse(text)
        for i, token in enumerate(tokens):
            if token.type == "heading_open":
                slug = re.sub(r"[^\w -]", "", tokens[i + 1].content.lower()).replace(" ", "-")
                token.attrSet("id", slug)
            for child in token.children or []:
                if child.type == "link_open":
                    link = child.attrGet("href")
                    if not link.startswith("https://"):
                        child.attrSet("href", link.replace(".md", ".html"))
        title = text.splitlines()[0].lstrip("# ")
        body = md.renderer.render(tokens, md.options, {})
        page = shell.replace("@title", html.escape(title)).replace("@body", body)
        (out / Path(name).with_suffix(".html")).write_bytes(page.encode())
    front = (ROOT / "site/home.html").read_text(encoding="utf8")
    (out / "index.html").write_bytes(shell.replace("@title", "Presence for your desk").replace("@body", front).encode())


def main():
    cli = argparse.ArgumentParser()
    cli.add_argument("mode", choices=["stage", "verify", "site"])
    cli.add_argument("directory", type=Path)
    args = cli.parse_args()
    pages = guides()
    out = args.directory
    if args.mode == "site":
        out.mkdir(exist_ok=True, parents=True)
        site(out, pages)
    else:
        license_file = ROOT / "desktop/vendor/eframe-0.31.1/LICENSE-MIT"
        notice = out / "eframe-LICENSE-MIT.txt"
        if args.mode == "stage":
            shutil.copyfile(license_file, notice)
        notices = [notice]
        app = out / "PresSense.app"
        if args.mode == "verify" and app.is_dir():
            notices.append(app / "Contents/Resources" / notice.name)
        for path in notices:
            if path.is_symlink() or not path.is_file() or path.read_bytes() != license_file.read_bytes():
                raise ValueError(f"Missing or changed eframe license: {path}")
        for name, text in pages.items():
            if args.mode == "stage":
                (out / name).write_bytes(text.encode())
            if (out / name).read_bytes() != text.encode():
                raise ValueError(f"Guide differs from source: {name}")
    print(args.mode, len(pages), "guides")


if __name__ == "__main__":
    main()
