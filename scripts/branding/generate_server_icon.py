"""Regenerate the Windows icon from the shared launcher artwork with Pillow."""
from pathlib import Path

from PIL import Image, ImageDraw


ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "server/crates/mana-moe/mana-moe.ico"
SIZES = [(n, n) for n in (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)]


if __name__ == "__main__":
    with Image.open(ROOT / "assets/branding/mana-moe-icon-source.png") as image:
        mask = Image.new("L", image.size)
        ImageDraw.Draw(mask).rounded_rectangle(
            (0, 0, image.width - 1, image.height - 1), radius=image.width // 5, fill=255
        )
        image.putalpha(mask)
        image.save(OUTPUT, format="ICO", sizes=SIZES)
