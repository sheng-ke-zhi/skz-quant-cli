#!/usr/bin/env python3
"""Sync public OpenAPI docs, normalizing attached JSON closing fences.

Plain json blocks must parse independently; label incomplete examples as
`json fragment` or `json placeholder` to exclude them from JSON validation.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
from pathlib import Path
from urllib.parse import urldefrag, urljoin


ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "plugin-src/books/skz-openapi/references"
ROUTES = ROOT / "tests/plugins/open_api_routes.json"
DOMAINS = ("market", "payment", "research", "strategy", "youpu")


def normalize_code_fences(text: str) -> str:
    rendered = []
    fence = None
    language = ""
    content = []
    for line in text.splitlines(keepends=True):
        if fence is None:
            opening = re.match(r"^ {0,3}(`{3,}|~{3,})([^\n]*)$", line.rstrip("\r\n"))
            if opening:
                fence, language = opening.groups()
                language = language.strip()
                content = []
        else:
            attached = re.fullmatch(r"([ \t]*[}\]])(`{3,})[ \t]*", line.rstrip("\r\n"))
            if language == "json" and attached and attached[2] == fence:
                line = attached[1] + "\n" + fence + ("\n" if line.endswith("\n") else "")
                content.append(attached[1])
                closing = True
            else:
                closing = re.fullmatch(
                    rf" {{0,3}}{re.escape(fence[0])}{{{len(fence)},}}[ \t]*",
                    line.rstrip("\r\n"),
                ) is not None
            if closing:
                if language == "json":
                    json.loads("".join(content))
                fence = None
            else:
                content.append(line)
        rendered.append(line)
    if fence is not None:
        raise ValueError(f"unclosed code fence: {fence}{language}")
    return "".join(rendered)


def route_pages(source: Path) -> list[tuple[Path, str, str]]:
    pages = []
    for path in sorted(source.rglob("*.md")):
        text = path.read_text(encoding="utf-8")
        method = re.search(r'method="(GET|POST|PUT|PATCH|DELETE)"', text)
        route = re.search(r'path="([^"]+)"', text)
        if method and route:
            pages.append((path, method.group(1), route.group(1)))
    return pages


def source_url(path: Path, source_root: Path) -> str:
    relative = path.relative_to(source_root).with_suffix("")
    return f"https://docs.shengkezhi.com/api/{relative.as_posix()}"


def rewrite_links(
    body: str,
    page_url: str,
    output: Path,
    local_pages: dict[str, Path],
) -> str:
    def replace(match: re.Match[str]) -> str:
        target = match.group("target").strip()
        if target.startswith(("http://", "https://", "mailto:", "#")):
            return match.group(0)

        absolute = urljoin(page_url, target)
        target_url, fragment = urldefrag(absolute)
        if target_url.endswith(".md"):
            target_url = target_url[:-3]
        local = local_pages.get(target_url)
        if local is None:
            rewritten = target_url
            if fragment:
                rewritten += f"#{fragment}"
        else:
            rewritten = Path(os.path.relpath(local, output.parent)).as_posix()
            if fragment:
                rewritten += f"#{fragment}"
        return f"{match.group('prefix')}{rewritten}{match.group('suffix')}"

    return re.sub(
        r"(?<!!)(?P<prefix>\[[^\]]+\]\()(?P<target>[^)]+)(?P<suffix>\))",
        replace,
        body,
    )


def render(
    path: Path,
    source_root: Path,
    output: Path,
    local_pages: dict[str, Path],
) -> str:
    text = path.read_text(encoding="utf-8")
    _, frontmatter, body = text.split("---", 2)
    title = re.search(r"^title:\s*(.+)$", frontmatter, re.MULTILINE)
    description = re.search(r"^description:\s*(.+)$", frontmatter, re.MULTILINE)
    if not title or not description:
        raise SystemExit(f"missing title or description: {path}")
    body = re.sub(r"<!--.*?-->\s*", "", body, flags=re.DOTALL)
    body = re.sub(r"import ApiDebugger from '[^']+';\s*", "", body)
    body = re.sub(r'<div className="apiRail">.*?</div>\s*', "", body, flags=re.DOTALL)
    source = source_url(path, source_root)
    try:
        body = normalize_code_fences(rewrite_links(body, source, output, local_pages))
    except ValueError as error:
        raise ValueError(f"{path}: {error}") from error
    return (
        "---\n"
        f"title: {title.group(1).strip()}\n"
        f"description: {description.group(1).strip()}\n"
        f"source: {source}\n"
        "---\n"
        + body.lstrip()
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("--emit-patches", type=Path)
    args = parser.parse_args()
    source = args.source.resolve()
    pages = route_pages(source)
    # health 允许匿名访问，不属于开发者平台的逐接口授权目录。
    routes = [f"{method} {route}" for _, method, route in pages]
    if "GET /youpu/health" not in routes:
        routes.append("GET /youpu/health")
    routes.sort()
    if len(routes) != len(set(routes)):
        raise SystemExit("source docs contain duplicate method/path routes")

    local_pages = {
        source_url(path, source): OUTPUT / path.relative_to(source)
        for path, _, _ in pages
    }
    rendered = {
        output: render(path, source, output, local_pages)
        for path, _, _ in pages
        for output in (OUTPUT / path.relative_to(source),)
    }
    route_text = json.dumps(routes, ensure_ascii=False, indent=2) + "\n"

    if args.emit_patches:
        args.emit_patches.mkdir(parents=True, exist_ok=True)
        existing = sorted(
            path
            for domain in DOMAINS
            for path in (OUTPUT / domain).rglob("*.md")
        )
        delete_lines = ["*** Begin Patch"]
        for path in existing:
            delete_lines.append(f"*** Delete File: {path.relative_to(ROOT).as_posix()}")
        if ROUTES.exists():
            delete_lines.append(f"*** Delete File: {ROUTES.relative_to(ROOT).as_posix()}")
        delete_lines.append("*** End Patch")
        (args.emit_patches / "delete.patch").write_text("\n".join(delete_lines) + "\n")

        add_lines = ["*** Begin Patch"]
        for path, content in sorted(rendered.items()):
            add_lines.append(f"*** Add File: {path.relative_to(ROOT).as_posix()}")
            add_lines.extend("+" + line for line in content.splitlines())
        add_lines.append(f"*** Add File: {ROUTES.relative_to(ROOT).as_posix()}")
        add_lines.extend("+" + line for line in route_text.splitlines())
        add_lines.append("*** End Patch")
        (args.emit_patches / "add.patch").write_text("\n".join(add_lines) + "\n")
        print(f"emitted patches for {len(routes)} OpenAPI routes")
        return

    for domain in DOMAINS:
        target = OUTPUT / domain
        if target.exists():
            shutil.rmtree(target)

    for target, content in rendered.items():
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")

    ROUTES.write_text(route_text, encoding="utf-8")
    print(f"synced {len(routes)} OpenAPI routes")


if __name__ == "__main__":
    main()
