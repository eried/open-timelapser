"""Packs app/build/icon/*.png into the Windows icon. PNG entries, standard library only."""
import struct, sys
from pathlib import Path

src = Path(sys.argv[1] if len(sys.argv) > 1 else "app/build/icon")
dst = Path(sys.argv[2] if len(sys.argv) > 2 else "app/windows/runner/resources/app_icon.ico")
sizes = sorted(int(p.stem) for p in src.glob("*.png"))
blobs = [(src / f"{s}.png").read_bytes() for s in sizes]
head = struct.pack("<HHH", 0, 1, len(sizes))
offset = 6 + 16 * len(sizes)
entries = b""
for s, b in zip(sizes, blobs):
    entries += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(b), offset)
    offset += len(b)
dst.write_bytes(head + entries + b"".join(blobs))
print(f"{dst}: {sizes}")
