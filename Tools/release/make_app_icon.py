#!/usr/bin/env python3
"""Install the approved Dunebot app icon from `docs/brand/icons/` into both asset catalogues.

This used to *draw* the icon: a bot face modelled on `Sources/HermeyUI/BotSilhouette.swift`, with
its own palette and geometry. The brand replaced that face with the dune mark, and the drawing
script was left behind — running it silently put the retired artwork back into both catalogues and
into the two release icons. It is a copier now, and a copier cannot disagree with the approved
renders because it copies their bytes.

The mapping is the catalogues' own contract (`Contents.json`), not a resize: every target is an
exact approved size at the exact scale it is declared for, so `icon_128x128@2x.png` is the approved
256 px render, not a 256 px file that happens to sit beside a 128 pt entry.

Usage:
    python3 Tools/release/make_app_icon.py                 # install into the repo
    python3 Tools/release/make_app_icon.py --check         # exit 1 if anything would change
    python3 Tools/release/make_app_icon.py --out-root DIR  # write the same tree under DIR (tests)

Writes (relative to --out-root, default the repo root):
    Apps/HermesMobile/Assets.xcassets/AppIcon.appiconset/icon-1024.png
    Apps/HermesMac/Assets.xcassets/AppIcon.appiconset/icon_<side>x<side>[@2x].png
    icon-512.png
    Tools/release/app-icon-512.png
"""

from __future__ import annotations

import argparse
import hashlib
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BRAND = ROOT / "docs" / "brand" / "icons"
IOS_ICON_SET = Path("Apps/HermesMobile/Assets.xcassets/AppIcon.appiconset")
MAC_ICON_SET = Path("Apps/HermesMac/Assets.xcassets/AppIcon.appiconset")

#: (approved render, every target that must carry those exact bytes). The macOS set repeats some
#: renders at both scales on purpose — 16@2x and 32 are the same 32 px picture, per Contents.json.
PLAN: dict[str, tuple[str, ...]] = {
    "icon-16.png": (str(MAC_ICON_SET / "icon_16x16.png"),),
    "icon-32.png": (str(MAC_ICON_SET / "icon_16x16@2x.png"),
                    str(MAC_ICON_SET / "icon_32x32.png")),
    "icon-64.png": (str(MAC_ICON_SET / "icon_32x32@2x.png"),),
    "icon-128.png": (str(MAC_ICON_SET / "icon_128x128.png"),),
    "icon-256.png": (str(MAC_ICON_SET / "icon_128x128@2x.png"),
                     str(MAC_ICON_SET / "icon_256x256.png")),
    "icon-512.png": (str(MAC_ICON_SET / "icon_256x256@2x.png"),
                     str(MAC_ICON_SET / "icon_512x512.png"),
                     "icon-512.png",
                     "Tools/release/app-icon-512.png"),
    "icon-1024.png": (str(MAC_ICON_SET / "icon_512x512@2x.png"),
                      str(IOS_ICON_SET / "icon-1024.png")),
}


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def install(out_root: Path, check: bool) -> int:
    """Copy every approved render to its targets; `--check` compares instead of writing."""
    missing = [name for name in PLAN if not (BRAND / name).is_file()]
    if missing:
        print(f"brand renders missing from {BRAND}: {', '.join(missing)}", file=sys.stderr)
        return 1

    changed: list[Path] = []
    for render, targets in PLAN.items():
        source = BRAND / render
        for relative in targets:
            target = out_root / relative
            if check:
                if not target.is_file() or digest(target) != digest(source):
                    changed.append(target)
                continue
            target.parent.mkdir(parents=True, exist_ok=True)
            if target.is_file() and digest(target) == digest(source):
                continue
            shutil.copyfile(source, target)
            changed.append(target)

    if check:
        for target in changed:
            print(f"differs {target}")
        if changed:
            print(f"{len(changed)} icon(s) differ from docs/brand/icons", file=sys.stderr)
            return 1
        print(f"all {sum(len(t) for t in PLAN.values())} icon targets match docs/brand/icons")
        return 0

    for target in changed:
        print(f"wrote {target}")
    if not changed:
        print("already up to date")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out-root", type=Path, default=ROOT,
                        help="write the catalogue tree under this directory (default: the repo)")
    parser.add_argument("--check", action="store_true",
                        help="write nothing; exit 1 if any target differs from docs/brand/icons")
    args = parser.parse_args(argv)
    return install(args.out_root.resolve(), args.check)


if __name__ == "__main__":
    sys.exit(main())
