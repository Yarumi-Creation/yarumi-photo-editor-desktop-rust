#!/usr/bin/env python3
"""Writes THIRD_PARTY_LICENSES.html: the licence texts of every crate the program is built from, taken from the crates
themselves. The packaging scripts run it; `cargo fetch` must have been done."""
import collections, html, json, pathlib, subprocess, sys

root = pathlib.Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"], cwd=root))
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
packages = {p["id"]: p for p in meta["packages"]}

# What the program's and the installer's code is made of: normal dependencies, on every platform.
todo, used = [i for i in meta["workspace_members"]], set()
while todo:
    i = todo.pop()
    if i not in used:
        used.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
used -= set(meta["workspace_members"])

texts, bare = collections.defaultdict(list), []
for p in sorted((packages[i] for i in used), key=lambda p: (p["name"], p["version"])):
    folder = pathlib.Path(p["manifest_path"]).parent
    name = f'{p["name"]} {p["version"]}'
    found = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.upper().startswith(("LICEN", "COPYING", "NOTICE", "UNLICENSE"))]
    found += [f for f in sorted((folder / "LICENSES").glob("*")) if f.is_file()] if (folder / "LICENSES").is_dir() else []
    for f in found:
        texts[f.read_text(encoding="utf-8", errors="replace").strip()].append(name)
    if not found:
        bare.append(p)

e = html.escape
out = ["<!DOCTYPE html><html lang=en><meta charset=utf-8><title>Yarumi Photo: third-party licences</title>",
       "<style>body{font:15px sans-serif;max-width:60em;margin:2em auto;padding:0 1em}pre{white-space:pre-wrap;background:#8881;padding:1em}</style>",
       "<h1>Third-party licences</h1><h2>Crates</h2><ul>"]
for i in sorted(used, key=lambda i: packages[i]["name"]):
    p = packages[i]
    out.append(f'<li>{e(p["name"])} {e(p["version"])}: {e(p["license"] or "see its licence file")} {e(p["repository"] or "")}</li>')
out.append("</ul><h2>Texts</h2>")
for t, names in sorted(texts.items(), key=lambda x: -len(x[1])):
    out.append(f"<h3>{e(', '.join(sorted(set(names))))}</h3><pre>{e(t)}</pre>")
if bare:
    out.append("<h2>Crates without a licence file</h2><p>These name their licence only in their manifest.</p><ul>")
    out += [f'<li>{e(p["name"])} {e(p["version"])}: {e(p["license"] or "?")}; {e(", ".join(p["authors"]))}</li>' for p in bare]
    out.append("</ul>")
(root / "THIRD_PARTY_LICENSES.html").write_text("\n".join(out), encoding="utf-8")
print(f"{len(used)} crates, {len(texts)} texts, {len(bare)} without a file", file=sys.stderr)
