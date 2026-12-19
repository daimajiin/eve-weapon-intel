#!/usr/bin/env python3
"""Build a compact localized-to-English type-name lookup from CCP's SDE.

Use --download (GitHub CI), or --types/--groups with JSONL files from an SDE zip.
Only public static game data is used; local Gamelogs and character settings
are not read. No third-party Python packages are needed.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urljoin, urlparse

ROOT = Path(__file__).resolve().parents[1]
# EVE inventory categories: ship, module, charge, entity (NPC), drone, fighter.
CATEGORIES = {6, 7, 8, 11, 18, 87}
# Standard gun and precursor turret inventory groups; exclude drones, charges
# and missile launchers even when their logs contain "Hits".
TURRET_GROUPS = {53, 55, 74, 1986}
SDE_ROOT = "https://sde.evetech.net/tranquility/latest/"


def records(path):
    with open(path, encoding="utf-8-sig") as file:
        for line in file:
            if line.strip():
                yield json.loads(line)


def download_tables(directory):
    manifest = directory / "manifest.json"
    # The final URL is the exact current release, not a moving "latest" link.
    resolved = subprocess.check_output(
        ["curl", "--fail", "--silent", "--show-error", "--location", "--compressed",
         "--retry", "1", "--connect-timeout", "15", "--max-time", "50",
         "--output", str(manifest), "--write-out", "%{url_effective}", SDE_ROOT],
        text=True,
    ).strip()
    doc = json.loads(manifest.read_text())
    tables = doc.get("tables", {})
    paths = []
    for name in ("types", "groups"):
        # The SDE documentation defines <table>.jsonl relative to the release.
        table = tables.get(name, {}) if isinstance(tables, dict) else {}
        entry = table.get("jsonl", {}) if isinstance(table, dict) else {}
        url = entry.get("url") if isinstance(entry, dict) else None
        release = doc.get("release")
        base_url = resolved.rstrip("/") + "/"
        if "/latest/" in base_url and isinstance(release, str) and release:
            base_url = urljoin(SDE_ROOT, "../" + release + "/")
        url = urljoin(base_url, url or f"{name}.jsonl")
        parsed = urlparse(url)
        if parsed.scheme != "https" or parsed.hostname != "sde.evetech.net":
            raise ValueError(f"Unexpected SDE URL: {url}")
        path = directory / f"{name}.jsonl"
        subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location",
                        "--compressed", "--retry", "1", "--connect-timeout", "15",
                        "--max-time", "150", "--output", str(path), url], check=True)
        paths.append(path)
    return paths


def build(types_path, groups_path):
    groups = {
        row.get("groupID", row.get("_key")): row.get("categoryID")
        for row in records(groups_path)
        if row.get("categoryID") in CATEGORIES
    }
    groups.pop(None, None)
    if not groups:
        raise ValueError("SDE group schema was not recognized")
    ships = set()
    turrets = set()
    npc_names = set()
    candidates = {}
    collisions = set()
    for row in records(types_path):
        group_id = row.get("groupID")
        category = groups.get(group_id)
        if category is None:
            continue
        names = row.get("name")
        if not isinstance(names, dict):
            continue
        canonical = names.get("en")
        if not isinstance(canonical, str) or not canonical.strip():
            continue
        for translated in names.values():
            if not isinstance(translated, str) or not translated.strip():
                continue
            key = translated.strip().lower()
            if category == 6:
                ships.add(key)
                continue
            if category == 11:
                npc_names.add(key)
                continue
            if category == 7 and group_id in TURRET_GROUPS:
                turrets.add(key)
            if key in candidates and candidates[key] != canonical:
                collisions.add(key)
            candidates[key] = canonical
    for key in collisions:
        candidates.pop(key, None)
        turrets.discard(key)
    if not candidates:
        raise ValueError("SDE types contained no recognized localized names")
    # A name shared with a player hull is ambiguous when the log only
    # supplies a bare name. Keep such sources visible.
    npc_names.difference_update(ships)
    return {"aliases": candidates, "ships": sorted(ships), "turrets": sorted(turrets),
            "npc_names": sorted(npc_names)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--download", action="store_true")
    parser.add_argument("--types", type=Path)
    parser.add_argument("--groups", type=Path)
    parser.add_argument("--output", type=Path, default=ROOT / "data/type_catalog.json")
    args = parser.parse_args()
    if args.download == bool(args.types or args.groups) or (not args.download and not (args.types and args.groups)):
        parser.error("Provide either --download or both --types and --groups")
    if args.download:
        with tempfile.TemporaryDirectory() as temp:
            values = build(*download_tables(Path(temp)))
        # Guard against an unexpected partial or incompatible API reply.
        if len(values["aliases"]) < 1000 or not values["ships"] or len(values["npc_names"]) < 100:
            raise ValueError(f"SDE catalog suspiciously small: {len(values['aliases'])} aliases, {len(values['npc_names'])} NPC names")
    else:
        values = build(args.types, args.groups)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    temporary = args.output.with_suffix(".tmp")
    temporary.write_text(json.dumps(values, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n", encoding="utf-8")
    temporary.replace(args.output)
    print(f"Wrote {len(values['aliases'])} item aliases, {len(values['ships'])} ship names and {len(values['turrets'])} turret names, and {len(values['npc_names'])} NPC names to {args.output}")


if __name__ == "__main__":
    main()
