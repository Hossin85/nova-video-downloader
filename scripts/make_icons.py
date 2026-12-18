#!/usr/bin/env python3
"""Generate NOVA Video Downloader icons from the uploaded artwork.

Produces every icon Tauri needs on Windows (and the Linux PNG set):
  src-tauri/icons/icon.ico          (16,24,32,48,64,128,256)
  src-tauri/icons/icon.png          (512)
  src-tauri/icons/32x32.png
  src-tauri/icons/128x128.png
  src-tauri/icons/128x128@2x.png    (256)
  src/assets/logo.png               (128, for the UI title bar)
"""
import os
import sys
from PIL import Image

# Source artwork ships inside the repository (design/logo-source.png).
SRC = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "design", "logo-source.png")
PROJECT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
ICONS = os.path.join(PROJECT, "src-tauri", "icons")
ASSETS = os.path.join(PROJECT, "src", "assets")


def load_square(path: str) -> Image.Image:
    im = Image.open(path).convert("RGBA")
    w, h = im.size
    side = min(w, h)
    # center-crop to a square
    left = (w - side) // 2
    top = (h - side) // 2
    im = im.crop((left, top, left + side, top + side))
    return im


def main() -> int:
    os.makedirs(ICONS, exist_ok=True)
    os.makedirs(ASSETS, exist_ok=True)

    base = load_square(SRC)
    if base.size[0] != 1024:
        base = base.resize((1024, 1024), Image.LANCZOS)

    # --- PNG set ---
    base.resize((512, 512), Image.LANCZOS).save(os.path.join(ICONS, "icon.png"))
    base.resize((256, 256), Image.LANCZOS).save(os.path.join(ICONS, "128x128@2x.png"))
    base.resize((128, 128), Image.LANCZOS).save(os.path.join(ICONS, "128x128.png"))
    base.resize((32, 32), Image.LANCZOS).save(os.path.join(ICONS, "32x32.png"))
    base.resize((128, 128), Image.LANCZOS).save(os.path.join(ASSETS, "logo.png"))

    # --- Windows ICO (multi-resolution, embedded by the installer/EXE) ---
    ico_sizes = [16, 24, 32, 48, 64, 128, 256]
    base.resize((256, 256), Image.LANCZOS).save(
        os.path.join(ICONS, "icon.ico"),
        format="ICO",
        sizes=[(s, s) for s in ico_sizes],
    )

    # verify
    for name in ["icon.ico", "icon.png", "32x32.png", "128x128.png", "128x128@2x.png"]:
        p = os.path.join(ICONS, name)
        assert os.path.getsize(p) > 0, p
        if name.endswith(".ico"):
            ico = Image.open(p)
            print(f"{name}: format={ico.format} sizes={ico.info.get('sizes')}")
        else:
            with Image.open(p) as im:
                print(f"{name}: {im.size} {os.path.getsize(p)} bytes")
    print("logo.png:", os.path.getsize(os.path.join(ASSETS, "logo.png")), "bytes")
    print("OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
