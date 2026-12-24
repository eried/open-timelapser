"""Writes app/assets/licences.txt: the licences of what is built into the apps, for the licence
page and for the packages. Each part has the names on top, an empty line and the licence, as in
Flutter's own list.

    cd engine && cargo fetch --locked && cd .. && python tool/licences.py
    python tool/licences.py --check      fails when a library of engine/Cargo.lock is missing there

What is no Rust library lies in tool/licences, under the name it is listed by.
"""
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "app/assets/licences.txt"
LINE = "-" * 80

# Of the licences a library offers, the first of these is the one it is used under.
KINDS = ["Apache-2.0", "MIT", "Zlib", "ISC", "BSD-2-Clause", "BSD-3-Clause", "Unicode-3.0", "MPL-2.0", "IJG"]
IJG = "This software is based in part on the work of the Independent JPEG Group."


def libraries():
    """The names and versions of all that cargo downloads for the engine."""
    lock = (ROOT / "engine/Cargo.lock").read_text(encoding="utf-8")
    return [(n, v) for n, v in re.findall(r'name = "(.+)"\nversion = "(.+)"\nsource = ', lock)]


def read(path):
    text = path.read_text(encoding="utf-8-sig").replace("\r\n", "\n").rstrip().lstrip("\n")
    # A line of its own that parts this file would end the licence there.
    return re.sub(f"(?m)^{LINE}$", LINE[1:], text)


def of_library(folder, about):
    """The licences one library is used under. `A OR B` leaves a choice, `A AND B` does not."""
    for part in re.split(r"\s+AND\s+", about["license"].replace("/", " OR ")):
        offered = {k.strip(" ()") for k in part.split(" OR ")}
        kind = next((k for k in KINDS if k in offered), None)
        if kind is None:
            raise SystemExit(f"{folder.name} is under {part}, which is new here: see whether it fits, and add it to KINDS.")
        if kind == "Apache-2.0":
            yield read(ROOT / "LICENSE")
        elif kind == "IJG":
            yield IJG
        else:
            files = sorted(f for f in folder.iterdir() if re.match(r"(?i)licen[cs]e|copying", f.name))
            own = [f for f in files if kind.split("-")[0].upper() in f.name.upper()] + files
            if own and kind == "MPL-2.0":
                yield f"Open Timelapser uses these unchanged. Their source is at {about['repository']}\n\n{read(own[0])}"
            elif own:
                yield read(own[0])
            elif kind == "MIT":
                who = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in about.get("authors", [])) or f"the authors of {about['repository']}"
                yield re.sub(r"Copyright .*", f"Copyright (c) {who}", read(ROOT / "tool/licences/rife-ncnn-vulkan.txt"), count=1)
            else:
                raise SystemExit(f"{folder.name} has no text of its licence, {kind}.")


def write():
    import tomllib

    places = list((Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/src").iterdir())
    places += [Path(p) for p in sys.argv[1:]]
    parts = {}

    def add(name, text):
        # The same licence is there once, whatever its line breaks.
        names, _ = parts.setdefault(re.sub(r"\s+", " ", text), ([], text))
        if name not in names:
            names.append(name)

    add("Open Timelapser", read(ROOT / "LICENSE"))
    add("Barlow Condensed", read(ROOT / "engine/core/assets/barlow_license.txt"))
    for f in (ROOT / "tool/licences").glob("*.txt"):
        add(f.stem, read(f))
    for name, version in libraries():
        folder = next((p / f"{name}-{version}" for p in places if (p / f"{name}-{version}").is_dir()), None)
        if folder is None:
            raise SystemExit(f"{name} {version} is not on this computer: run cargo fetch --locked in engine first.")
        about = tomllib.loads((folder / "Cargo.toml").read_text(encoding="utf-8"))["package"]
        for text in of_library(folder, about):
            add(f"{name} {version}", text)
        for f in [*folder.glob("NOTICE*"), *folder.glob("*/LICENSE*")]:
            add(f"{name} {version}" if f.parent == folder else f.parent.name, read(f))
    done = sorted(parts.values(), key=lambda p: p[0][0].lower())
    OUT.write_text(f"\n{LINE}\n".join("\n".join(names) + "\n\n" + text for names, text in done) + "\n", encoding="utf-8", newline="\n")
    print(f"{OUT}: {len(done)} licences, {OUT.stat().st_size // 1024} KB")


def check():
    have = set(OUT.read_text(encoding="utf-8").split("\n"))
    missing = [f"{n} {v}" for n, v in libraries() if f"{n} {v}" not in have]
    if missing:
        raise SystemExit(f"Not in {OUT.relative_to(ROOT)}: {', '.join(missing)}. Run tool/licences.py.")


if __name__ == "__main__":
    check() if sys.argv[1:] == ["--check"] else write()
