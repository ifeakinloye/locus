#!/usr/bin/env python3
"""Verify crates/locus-ai/src/builtin/catalog.rs against live Hugging Face metadata (Gate G1)."""

from __future__ import annotations

import json
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
CATALOG_PATH = REPO_ROOT / "crates" / "locus-ai" / "src" / "builtin" / "catalog.rs"

HEX40_RE = re.compile(r"^[0-9a-f]{40}$")
HEX64_RE = re.compile(r"^[0-9a-f]{64}$")

FILE_ARRAY_RE = re.compile(
    r"static\s+([A-Z0-9_]+)\s*:\s*&\[CatalogFile\]\s*=\s*&\[(.*?)\];",
    re.DOTALL,
)
CATALOG_FILE_RE = re.compile(
    r'CatalogFile\s*\{\s*name:\s*"([^"]+)"\s*,\s*bytes:\s*([0-9_]+)\s*,\s*sha256:\s*"([^"]+)"\s*,?\s*\}',
    re.DOTALL,
)
MODEL_RE = re.compile(
    r"CatalogModel\s*\{(.*?)\n\s*\}",
    re.DOTALL,
)


def field_str(block: str, name: str) -> str:
    match = re.search(rf'{name}:\s*"([^"]+)"', block)
    if not match:
        raise ValueError(f"missing string field `{name}` in CatalogModel block")
    return match.group(1)


def field_ident(block: str, name: str) -> str:
    match = re.search(rf"{name}:\s*([A-Z0-9_]+)", block)
    if not match:
        raise ValueError(f"missing ident field `{name}` in CatalogModel block")
    return match.group(1)


def parse_catalog(path: Path) -> list[dict]:
    text = path.read_text(encoding="utf-8")
    # Strip the unit tests module so test fixtures never interfere.
    code = text.split("#[cfg(test)]", 1)[0]

    file_arrays: dict[str, list[dict]] = {}
    for arr_match in FILE_ARRAY_RE.finditer(code):
        arr_name, body = arr_match.group(1), arr_match.group(2)
        files = []
        for f_match in CATALOG_FILE_RE.finditer(body):
            files.append(
                {
                    "name": f_match.group(1),
                    "bytes": int(f_match.group(2).replace("_", "")),
                    "sha256": f_match.group(3),
                }
            )
        if not files:
            raise ValueError(f"empty CatalogFile array `{arr_name}`")
        file_arrays[arr_name] = files

    catalog_match = re.search(
        r"static\s+CATALOG\s*:\s*&\[CatalogModel\]\s*=\s*&\[(.*?)\n\];",
        code,
        re.DOTALL,
    )
    if not catalog_match:
        raise ValueError("could not locate `static CATALOG: &[CatalogModel]`")

    models: list[dict] = []
    for m_match in MODEL_RE.finditer(catalog_match.group(1)):
        block = m_match.group(1)
        files_ident = field_ident(block, "files")
        if files_ident not in file_arrays:
            raise ValueError(f"unknown files array `{files_ident}`")
        models.append(
            {
                "id": field_str(block, "id"),
                "repo": field_str(block, "repo"),
                "revision": field_str(block, "revision"),
                "files": file_arrays[files_ident],
            }
        )

    if not models:
        raise ValueError("parsed zero CatalogModel entries")
    return models


def fetch_model_metadata(repo: str) -> dict:
    url = f"https://huggingface.co/api/models/{repo}?blobs=true"
    req = urllib.request.Request(
        url,
        headers={"User-Agent": "Locus-Catalog-Check/1.0"},
    )
    with urllib.request.urlopen(req, timeout=30) as resp:
        return json.loads(resp.read().decode("utf-8"))


def check_model(model: dict) -> list[str]:
    errors: list[str] = []
    mid = model["id"]
    repo = model["repo"]
    revision = model["revision"]

    if not HEX40_RE.match(revision):
        errors.append(f"invalid revision pin (expected 40 lowercase hex): {revision}")

    for f in model["files"]:
        if not HEX64_RE.match(f["sha256"]):
            errors.append(f"{f['name']}: invalid sha256 (expected 64 lowercase hex): {f['sha256']}")

    try:
        meta = fetch_model_metadata(repo)
    except urllib.error.HTTPError as exc:
        errors.append(f"HTTP {exc.code} fetching {repo}: {exc.reason}")
        return errors
    except Exception as exc:  # noqa: BLE001
        errors.append(f"error fetching {repo}: {exc}")
        return errors

    live_sha = meta.get("sha")
    if live_sha != revision:
        errors.append(f"revision mismatch: catalog={revision} live={live_sha}")

    if meta.get("gated"):
        errors.append(f"repo is gated: {meta.get('gated')}")

    siblings = {s.get("rfilename"): s for s in meta.get("siblings", []) if isinstance(s, dict)}
    for f in model["files"]:
        name = f["name"]
        sibling = siblings.get(name)
        if sibling is None:
            errors.append(f"missing file on Hugging Face: {name}")
            continue
        lfs = sibling.get("lfs") or {}
        live_bytes = sibling.get("size") if sibling.get("size") is not None else lfs.get("size")
        live_sha256 = lfs.get("sha256")
        if live_bytes != f["bytes"]:
            errors.append(f"{name}: bytes mismatch catalog={f['bytes']} live={live_bytes}")
        if live_sha256 != f["sha256"]:
            errors.append(f"{name}: sha256 mismatch catalog={f['sha256']} live={live_sha256}")

    return errors


def main() -> int:
    models = parse_catalog(CATALOG_PATH)
    print(f"Checking {len(models)} catalog entries against live Hugging Face API...")
    failures = 0
    for model in models:
        errors = check_model(model)
        if errors:
            failures += 1
            print(f"FAIL  {model['id']} ({model['repo']})")
            for err in errors:
                print(f"      - {err}")
        else:
            print(f"OK    {model['id']} ({model['repo']} @ {model['revision'][:12]}, {len(model['files'])} file(s))")

    if failures:
        print(f"\nGate G1 FAILED: {failures}/{len(models)} model(s) differed or failed to verify.")
        return 1
    print(f"\nGate G1 PASSED: all {len(models)}/{len(models)} catalog entries match live Hugging Face metadata.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
