# SPDX-License-Identifier: GPL-3.0-only
# Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
"""Makes the Microsoft Store package's icons from app/src-tauri/icons/icon.svg.

    python .github/scripts/msix_icons.py      (or `npm run icons` in app/)

Windows picks a package's icons by file-name qualifiers: `scale-200` for
display scaling, `targetsize-24` for the taskbar and Start, and
`altform-unplated` / `altform-lightunplated` for the same icon drawn without
a plate, on dark and light taskbars. Without the unplated ones Windows puts
the icon, shrunk, on a plate in the accent colour, which is why it looked
small. The files go to app/src-tauri/icons/msix/; package_msix.py copies
them into the package and indexes them in resources.pri.

Needs Node with the app's dependencies (`npm ci` in app/): the PNGs are drawn
by `tauri icon`, like the app's other icons.
"""

import shutil
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ICONS = ROOT / "app" / "src-tauri" / "icons"
SOURCE = ICONS / "icon.svg"
OUT = ICONS / "msix"

SCALES = {100: 1.0, 125: 1.25, 150: 1.5, 200: 2.0, 400: 4.0}
# Microsoft's list for the app icon (Square44x44Logo); 256 for large views.
TARGET_SIZES = [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256]
# Logos the manifest names, with their size at scale 100.
LOGOS = {"Square44x44Logo": 44, "Square150x150Logo": 150, "StoreLogo": 50}


def icon_files() -> dict[str, int]:
    """Every file to make: its name and its width (= height) in pixels.

    >>> files = icon_files()
    >>> files["Square44x44Logo.scale-200.png"], files["StoreLogo.scale-125.png"]
    (88, 63)
    >>> files["Square44x44Logo.targetsize-24_altform-unplated.png"]
    24
    >>> len(files)
    57
    """
    files = {}
    for logo, size in LOGOS.items():
        for scale, factor in SCALES.items():
            # Half a pixel rounds up, as in Microsoft's tables (62.5 → 63).
            files[f"{logo}.scale-{scale}.png"] = int(size * factor + 0.5)
    for size in TARGET_SIZES:
        for form in ["", "_altform-unplated", "_altform-lightunplated"]:
            files[f"Square44x44Logo.targetsize-{size}{form}.png"] = size
    return files


def png_size(path: Path) -> tuple[int, int]:
    """Width and height from a PNG's header."""
    with path.open("rb") as f:
        head = f.read(24)
    if head[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path}: not a PNG")
    return struct.unpack(">II", head[16:24])


def make(out: Path = OUT) -> None:
    """Draws every size once with `tauri icon` and copies it to each name."""
    files = icon_files()
    sizes = sorted(set(files.values()))
    with tempfile.TemporaryDirectory() as tmp:
        args = ["npx", "tauri", "icon", str(SOURCE), "-o", tmp]
        for size in sizes:
            args += ["-p", str(size)]
        subprocess.run(args, cwd=ROOT / "app", check=True, shell=sys.platform == "win32")
        if out.exists():
            shutil.rmtree(out)
        out.mkdir(parents=True)
        for name, size in files.items():
            shutil.copy2(Path(tmp) / f"{size}x{size}.png", out / name)


if __name__ == "__main__":
    make()
    print(f"{len(icon_files())} icons in {OUT.relative_to(ROOT)}")
