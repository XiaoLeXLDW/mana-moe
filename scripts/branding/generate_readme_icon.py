"""Bake rounded corners into the README icon (GitHub strips CSS, so the PNG must carry them).

Matches the family style of the sibling repo's brand_app_icon.png (transparent corners).
"""
from pathlib import Path
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "assets" / "branding" / "mana-moe-icon-source.png"
OUT = ROOT / "assets" / "branding" / "readme-icon.png"
SIZE = 256
RADIUS_RATIO = 0.229  # measured from the sibling repo icon (44 px at 192 px)
SS = 4  # supersampling for smooth anti-aliased edges


def main() -> None:
    icon = Image.open(SRC).convert("RGBA").resize((SIZE, SIZE), Image.LANCZOS)
    big = SIZE * SS
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, big - 1, big - 1), radius=int(big * RADIUS_RATIO), fill=255)
    mask = mask.resize((SIZE, SIZE), Image.LANCZOS)
    alpha = Image.composite(icon.getchannel("A"), Image.new("L", (SIZE, SIZE), 0), mask)
    icon.putalpha(alpha)
    icon.save(OUT, optimize=True)
    print(OUT, OUT.stat().st_size)


if __name__ == "__main__":
    main()
