#!/usr/bin/env python3
"""Which harness the image bakes, and which harness upstream is actually shipping.

Dunebot's container carries four coding agents inside it — OpenCode, OhMyPi (`omp`), Codex and
DeepSeek Harness (`dsh`) — pinned by `ARG *_VERSION` in `deploy/docker/Dockerfile.full`, each with a
checksum beside it where the pin is a release download. A pin without a check is a pin that quietly
becomes a year old: the harnesses move fast, and a bot that cannot use a model its agent supports is
the owner's problem, not upstream's.

This asks upstream what the current versions are and prints the drift. It changes nothing.

    python3 Tools/release/check_harness_pins.py          # human summary, exit 1 on drift
    python3 Tools/release/check_harness_pins.py --json   # for a cron to diff

Upstream sources: the same two GitHub repos the Dockerfile downloads from, plus the npm registry for
the three npm packages (`@openai/codex`, its `codex-acp` adapter and `@deepseek-ai/dsh`) — those are
what the image installs, so npm is where their truth lives.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import urllib.error
import urllib.request
from pathlib import Path

DOCKERFILE = Path(__file__).resolve().parent.parent.parent / "deploy" / "docker" / "Dockerfile.full"

#: Where each harness really comes from. `github` releases are what the Dockerfile fetches; `npm` is
#: what the Codex stage installs.
SOURCES = {
    "OPENCODE_VERSION": ("github", "anomalyco/opencode"),
    "OMP_VERSION": ("github", "can1357/oh-my-pi"),
    "CODEX_VERSION": ("npm", "@openai/codex"),
    "CODEX_ACP_VERSION": ("npm", "@agentclientprotocol/codex-acp"),
    "DSH_VERSION": ("npm", "@deepseek-ai/dsh"),
}


def pinned() -> dict[str, str]:
    text = DOCKERFILE.read_text()
    found: dict[str, str] = {}
    for arg in SOURCES:
        match = re.search(rf"^ARG {arg}=([^\s]+)$", text, re.MULTILINE)
        if match:
            found[arg] = match.group(1).strip('"')
    return found


def _get(url: str) -> object:
    request = urllib.request.Request(url, headers={"User-Agent": "dunebot-pin-check"})
    with urllib.request.urlopen(request, timeout=25) as response:
        return json.loads(response.read().decode())


def upstream(kind: str, target: str) -> str:
    if kind == "github":
        latest = _get(f"https://api.github.com/repos/{target}/releases/latest")
        tag = str(latest.get("tag_name") or "").lstrip("v")
        if not tag:
            raise RuntimeError(f"{target}: no tag_name in the latest release")
        return tag
    meta = _get(f"https://registry.npmjs.org/{target}/latest")
    version = str(meta.get("version") or "")
    if not version:
        raise RuntimeError(f"{target}: no version on npm")
    return version


def _key(version: str) -> tuple[int, ...]:
    """A comparable form of a version string, because `2.4.3` and `1.19.6` must not compare as text."""
    parts = re.split(r"[.+-]", version)
    numbers = []
    for part in parts:
        if part.isdigit():
            numbers.append(int(part))
        else:
            break
    return tuple(numbers) or (0,)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json", action="store_true", help="machine-readable output")
    args = parser.parse_args()

    have = pinned()
    rows = []
    drift = False
    for arg, (kind, target) in SOURCES.items():
        ours = have.get(arg)
        try:
            theirs = upstream(kind, target)
        except (urllib.error.URLError, RuntimeError, ValueError) as failure:
            rows.append({"harness": arg, "pinned": ours, "upstream": None, "error": str(failure)})
            continue
        same = ours == theirs
        # A pin newer than the published release means the Dockerfile points at a repo whose tags
        # are not the ones upstream publishes — worth a look, but it is not a missed upgrade.
        ahead = bool(ours and _key(ours) > _key(theirs))
        drift = drift or (not same and not ahead)
        rows.append({"harness": arg, "pinned": ours, "upstream": theirs, "same": same,
                     "ahead": ahead})

    if args.json:
        print(json.dumps({"drift": drift, "rows": rows}, indent=2))
        return 1 if drift else 0

    for row in rows:
        if row.get("error"):
            print(f"{row['harness']:20} pinned {row['pinned']:>10}  upstream unreadable: {row['error']}")
        elif row["same"]:
            print(f"{row['harness']:20} pinned {row['pinned']:>10}  upstream {row['upstream']:>10}  in step")
        elif row["ahead"]:
            print(f"{row['harness']:20} pinned {row['pinned']:>10}  upstream {row['upstream']:>10}  "
                  "pinned is NEWER than the published release — check the source repo")
        else:
            print(f"{row['harness']:20} pinned {row['pinned']:>10}  upstream {row['upstream']:>10}  DRIFT")
    if drift:
        print("\nUpdate the pin (and the checksum beside it) in deploy/docker/Dockerfile.full, then "
              "rebuild the full image and re-run `duned harness probe` for that driver.")
    return 1 if drift else 0


if __name__ == "__main__":
    sys.exit(main())
