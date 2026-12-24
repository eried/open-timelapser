"""Store package logos from the Windows icon. Needs Pillow."""
import sys
from pathlib import Path
from PIL import Image

src, out = Path(sys.argv[1]), Path(sys.argv[2])


def icon(s):
    """As the icon holds it, or else made smaller from its largest."""
    i = Image.open(src)
    has = (s, s) in i.info["sizes"]
    i.size = (s, s) if has else (256, 256)
    i = i.convert("RGBA")
    return i if has else i.resize((s, s), Image.LANCZOS)


for name, s in {"StoreLogo": 50, "Square44x44Logo": 44, "Square150x150Logo": 150}.items():
    icon(s).save(out / f"{name}.png")
# For the taskbar and the lists of apps, on dark and on light ones. Without "unplated" Windows
# puts the icon small on a coloured square.
for s in (16, 24, 32, 48, 256):
    for kind in ("", "_altform-unplated", "_altform-lightunplated"):
        icon(s).save(out / f"Square44x44Logo.targetsize-{s}{kind}.png")
