#!/usr/bin/env python3
"""Write apps/ghalbol/resources/licences/third-party.txt: the licence texts of everything the
app is built from. The file is inside every package (the `resources` folder), because most of
these licences ask for their text to travel with the program.

  scripts/third_party_licences.py           write the file
  scripts/third_party_licences.py --check   fail when it does not match Cargo.lock
"""
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "apps/ghalbol/resources/licences/third-party.txt"
APP = "ghalbol_app"
TARGETS = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-gnu", "aarch64-linux-android"]
NAMES = re.compile(r"^(licen[cs]e|copying|copyright|notice|unlicense)([-_. ].*)?$", re.I)
# Not in Cargo.lock: fonts in the packages, and the C code inside a crate.
EXTRA = [
    ("Noto Sans, Noto Color Emoji (fonts)", "OFL-1.1", "https://github.com/notofonts"),
    ("LXGW WenKai (font)", "OFL-1.1", "https://github.com/lxgw/LxgwWenKai"),
    ("IBM Plex Sans (font)", "OFL-1.1", "https://github.com/IBM/plex"),
    ("Inter, Roboto Flex, JetBrains Mono, Liberation Mono (fonts)", "OFL-1.1",
     "https://openfontlicense.org"),
    ("New Computer Modern Math (font)", "GUST Font License (LPPL-1.3c)",
     "https://ctan.org/pkg/newcomputermodern"),
    ("Font Awesome Free 6 (font)", "OFL-1.1", "https://fontawesome.com/license/free"),
]


def packages():
    found = {}
    for target in TARGETS:
        meta = json.loads(subprocess.run(
            ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target],
            cwd=ROOT, check=True, capture_output=True, text=True).stdout)
        by_id = {p["id"]: p for p in meta["packages"]}
        nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
        todo = [i for i, p in by_id.items() if p["name"] == APP]
        seen = set()
        while todo:
            node = todo.pop()
            if node in seen:
                continue
            seen.add(node)
            # Build scripts and tests are not in the app.
            todo += [d["pkg"] for d in nodes[node]["deps"]
                     if any(k["kind"] is None for k in d["dep_kinds"])]
        for node in seen:
            p = by_id[node]
            if p["source"]:
                found[(p["name"], p["version"])] = p
    return [found[k] for k in sorted(found)]


def licence_files(package):
    """Own licence files; for a crate inside a bigger git repository, the nearest folder up."""
    folder = pathlib.Path(package["manifest_path"]).parent
    for place in [folder, *folder.parents][:4]:
        files = sorted(f for f in place.iterdir() if f.is_file() and NAMES.match(f.name))
        if files:
            return files
        if (place / ".git").exists() or "registry" in place.parent.parts[-2:]:
            break
    # C code that comes with the crate (OpenH264, WebRTC parts) keeps its licence further down.
    return sorted(f for f in folder.rglob("*") if f.is_file() and NAMES.match(f.name))


def label(package):
    return f"{package['name']} {package['version']}"


def render(found):
    lines = ["Ghal Bol is built with the work of many people. Thank you.",
             "Below: every part, its licence, then the licence texts.", ""]
    for p in found:
        kind = p["license"] or ("MIT OR Apache-2.0" if "makepad" in (p["source"] or "") else "see text")
        lines.append(f"{label(p)} — {kind} — {p['repository'] or p['source'].split('?')[0]}")
    lines += [f"{name} — {kind} — {where}" for name, kind, where in EXTRA]
    texts = {}
    for p in found:
        for f in licence_files(p):
            text = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            key = re.sub(r"\s+", " ", text)
            texts.setdefault(key, (text, []))[1].append(label(p))
    for font in sorted(OUT.parent.glob("font-*.txt")):
        text = font.read_text(encoding="utf-8").strip()
        texts.setdefault(re.sub(r"\s+", " ", text), (text, []))[1].append(font.stem)
    for text, owners in texts.values():
        lines += ["", "=" * 78, ", ".join(dict.fromkeys(owners)), "", text]
    return "\n".join(lines) + "\n"


def main():
    found = packages()
    if "--check" in sys.argv[1:]:
        have = OUT.read_text(encoding="utf-8") if OUT.exists() else ""
        missing = [label(p) for p in found if f"\n{label(p)} — " not in have]
        if missing:
            sys.exit("third-party licences are out of date (run scripts/third_party_licences.py): "
                     + ", ".join(missing[:10]))
        return
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(render(found), encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}: {len(found)} packages, {OUT.stat().st_size // 1024} KB")
    bare = [label(p) for p in found if not licence_files(p)]
    print(f"no licence file in the package, named by its licence only ({len(bare)}): " + ", ".join(bare))


if __name__ == "__main__":
    main()
