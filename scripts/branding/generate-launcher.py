"""Rebuild Mana Moe's V2 launcher and widget artwork offline using Python and Pillow."""
import hashlib
import json
import math
from pathlib import Path

from PIL import Image, ImageDraw
from render_layout import render_layout


ROOT = Path(__file__).resolve().parents[2]
BRAND = ROOT / "assets" / "branding"
RES = ROOT / "android/app/src/main/res"
DENSITIES = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}
START, END = (44, 54, 63), (9, 14, 18)
ARTWORK = BRAND / "foreground-source.png"
VECTOR = BRAND / "main.svg"
MASCOT = BRAND / "personal-mascot-logo-1024.png"
LAYOUT = BRAND / "launcher-layout.json"


def background(size):
    # Family reference: 1024px sRGB master. Select the source texel at each
    # target pixel's centre, matching the family Android xxxhdpi PNG.
    rows = []
    for y in range(size):
        source_y = int((y + 0.5) * 1024 / size)
        t = min(1, max(0, (source_y - 1024 / 6) / (1024 * 2 / 3)))
        rows.append(tuple(math.floor(a + (b - a) * t + 0.5) for a, b in zip(START, END)))
    image = Image.new("RGB", (1, size))
    image.putdata(rows)
    return image.resize((size, size), Image.Resampling.NEAREST)


def visible_tile(composite, size):
    n = composite.width
    return composite.resize((size, size), Image.Resampling.LANCZOS,
                            box=(n / 6, n / 6, n * 5 / 6, n * 5 / 6))


def circle_mask(size):
    n = size * 4
    mask = Image.new("L", (n, n))
    ImageDraw.Draw(mask).ellipse((0, 0, n - 1, n - 1), fill=255)
    return mask.resize((size, size), Image.Resampling.LANCZOS)


def main():
    layout = json.loads(LAYOUT.read_text(encoding="utf-8"))
    with Image.open(ARTWORK) as image, Image.open(MASCOT) as mascot:
        front = render_layout(image, mascot, layout)
        detail = render_layout(image, mascot, layout, resolution=4)
    raw = RES / "drawable-nodpi"
    outputs = [VECTOR, ARTWORK, MASCOT, LAYOUT,
               Path(__file__).resolve(), Path(__file__).with_name("render_layout.py").resolve(),
               RES / "mipmap-anydpi-v26/ic_launcher.xml", RES / "mipmap-anydpi-v26/ic_launcher_round.xml",
               RES / "drawable/ic_launcher_background.xml",
               RES / "drawable/ic_launcher_foreground.xml",
               RES / "drawable/ic_launcher_monochrome.xml"]

    def write_png(image, path):
        path.parent.mkdir(parents=True, exist_ok=True)
        image.save(path, format="PNG")
        outputs.append(path)

    write_png(front, BRAND / "foreground.png")
    write_png(front, raw / "launcher_foreground_image.png")
    launcher_background = background(front.width).convert("RGBA")
    write_png(launcher_background, raw / "launcher_background_image.png")
    composite = Image.alpha_composite(launcher_background, front)
    detail_background = launcher_background.resize(detail.size, Image.Resampling.BICUBIC)
    detail = Image.alpha_composite(detail_background, detail)
    write_png(visible_tile(detail, 1024), BRAND / "mana-moe-icon-source.png")
    write_png(visible_tile(detail, 512).convert("RGB"), raw / "brand_app_icon.png")
    for density, size in DENSITIES.items():
        tile = visible_tile(composite, size)
        directory = RES / ("mipmap-" + density)
        write_png(tile.convert("RGB"), directory / "ic_launcher.png")
        tile.putalpha(circle_mask(size))
        write_png(tile, directory / "ic_launcher_round.png")

    paths = {str(p.relative_to(ROOT)).replace("/", "\\"): hashlib.sha256(p.read_bytes()).hexdigest()
             for p in outputs}
    sample_xy = (launcher_background.width // 2, launcher_background.height // 2)
    sample_hex = "#" + "".join(f"{channel:02X}" for channel in launcher_background.getpixel(sample_xy)[:3])
    manifest = {
        "app": "Mana Moe", "edition": layout["edition"], "bg_color_sampled": sample_hex,
        "bg_sample_xy_432": list(sample_xy),
        "background": {"canvas_dp": 108, "axis": "top-to-bottom", "stops_dp": [18, 90],
                       "colors_srgb": ["#2C363F", "#090E12"], "outside": "clamp"},
        "artwork": {"illustration": "assets/branding/mana-moe-icon-source.png",
                    "vector": "assets/branding/main.svg", "transparent_source": "assets/branding/foreground-source.png",
                    "main_master_px": 2048, "badge_source": "assets/branding/personal-mascot-logo-1024.png",
                    "layout": "assets/branding/launcher-layout.json"},
        "assets": paths
    }
    (BRAND / "asset-manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n",
                                               encoding="utf-8")


if __name__ == "__main__":
    main()
