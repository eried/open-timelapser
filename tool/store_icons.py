"""Store package logos from the Windows icon. Needs Pillow."""
import sys
from pathlib import Path
from PIL import Image

src, out = Image.open(sys.argv[1]), Path(sys.argv[2])
src.size = (256, 256)
big = src.convert("RGBA")
sizes = {"StoreLogo": 50, "Square44x44Logo": 44, "Square150x150Logo": 150}
for name, s in sizes.items():
    big.resize((s, s), Image.LANCZOS).save(out / f"{name}.png")
