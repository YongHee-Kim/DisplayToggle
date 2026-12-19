"""Regenerate assets/icon.ico (and icon.png) from assets/icon.svg.

Renders the SVG with headless Microsoft Edge at 512 px, then downsamples to every
standard Windows icon size with Pillow.

    python assets/build_icon.py
Requires: Pillow (pip install pillow) and Microsoft Edge.
"""

import os
import subprocess
import tempfile
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent
SVG = HERE / "icon.svg"
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
RENDER = 512

EDGE_CANDIDATES = [
    Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Microsoft/Edge/Application/msedge.exe",
    Path(os.environ.get("ProgramFiles", r"C:\Program Files")) / "Microsoft/Edge/Application/msedge.exe",
]


def render_svg(out_png: Path) -> None:
    edge = next((p for p in EDGE_CANDIDATES if p.exists()), None)
    if edge is None:
        raise SystemExit("Microsoft Edge not found; needed to rasterise the SVG.")
    # Wrap in HTML so the SVG is scaled to fill the viewport exactly.
    with tempfile.TemporaryDirectory() as tmp:
        html = Path(tmp) / "icon.html"
        html.write_text(
            "<html><body style='margin:0;background:transparent'>"
            f"<img src='{SVG.as_uri()}' width='{RENDER}' height='{RENDER}' style='display:block'>"
            "</body></html>",
            encoding="utf-8",
        )
        subprocess.run(
            [
                str(edge),
                "--headless=new",
                "--disable-gpu",
                "--hide-scrollbars",
                "--allow-file-access-from-files",
                "--default-background-color=00000000",
                f"--window-size={RENDER},{RENDER}",
                f"--screenshot={out_png}",
                html.as_uri(),
            ],
            check=True,
            capture_output=True,
        )


def main() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        big_png = Path(tmp) / "render.png"
        render_svg(big_png)
        big = Image.open(big_png).convert("RGBA")

    big.resize((256, 256), Image.LANCZOS).save(HERE / "icon.png")
    frames = [big.resize((s, s), Image.LANCZOS) for s in SIZES]
    frames[-1].save(HERE / "icon.ico", format="ICO", sizes=[(s, s) for s in SIZES],
                    append_images=frames[:-1])
    print(f"wrote {HERE / 'icon.ico'} ({', '.join(map(str, SIZES))} px) and icon.png")


if __name__ == "__main__":
    main()
