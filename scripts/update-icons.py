#!/usr/bin/env python3
"""Regenerate the checked-in native icon assets from assets/icon.png.

Requires Pillow only for maintainers changing the artwork. Cargo and the
release workflows consume the committed output files, not this script.
"""
from pathlib import Path
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / "assets"
WINDOW_SIZE = 128
ICO_SIZES = (16, 24, 32, 48, 64, 128, 256)


def main():
    with Image.open(ASSETS / "icon.png") as original:
        art = original.convert("RGBA")
    if art.size != (1024, 1024):
        raise SystemExit("assets/icon.png must be a 1024 x 1024 image")

    # Multi-resolution icon for the Windows executable's native resource.
    art.save(ASSETS / "eve-weapon-intel.ico", format="ICO",
             sizes=[(n, n) for n in ICO_SIZES], bitmap_format="bmp")
    # Standard macOS icon container, including Retina size representations.
    art.save(ASSETS / "eve-weapon-intel.icns", format="ICNS")
    # freedesktop hicolor 256x256 application icon.
    art.resize((256, 256), Image.Resampling.LANCZOS).save(
        ASSETS / "eve-weapon-intel.png", optimize=True
    )
    # Raw RGBA pixels for egui's native window icon: no runtime decoding or
    # filesystem dependency.
    window = art.resize((WINDOW_SIZE, WINDOW_SIZE), Image.Resampling.LANCZOS)
    (ASSETS / "window-icon.rgba").write_bytes(window.tobytes())
    print("Generated ICO, ICNS, desktop PNG and embedded window icon.")


if __name__ == "__main__":
    main()
