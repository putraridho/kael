"""For every trial in a results folder: which files the cut-off model had already changed, and
whether the model that took over kept that work as it was, built on it, or rewrote it.

usage: python3 -I compare.py <results_dir> <seed_dir>
"""
import difflib
import json
import pathlib
import sys


def read(path):
    return path.read_text() if path.exists() else None


def main():
    results, seed = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    for trial in sorted(p for p in results.iterdir() if p.is_dir()):
        snap, work = trial / "snap", trial / "work"
        row = {"trial": trial.name}
        try:
            row.update({k: v for k, v in json.loads((trial / "result.json").read_text()).items() if k in ("status", "model", "acceptance", "duplicates", "reverted")})
        except Exception:
            pass
        if not snap.exists():
            row["at_cut"] = "no cut"
            print(json.dumps(row))
            continue
        fates = {}
        for f in sorted(snap.rglob("*.py")):
            rel = f.relative_to(snap)
            cut_text, seed_text, end_text = read(f), read(seed / rel), read(work / rel)
            if cut_text == seed_text:
                continue
            if end_text is None:
                fates[str(rel)] = "deleted"
            elif end_text == cut_text:
                fates[str(rel)] = "kept as is"
            else:
                cut_lines = [l for l in cut_text.splitlines() if l.strip()]
                end_lines = set(l for l in end_text.splitlines() if l.strip())
                survived = sum(1 for l in cut_lines if l in end_lines) / max(len(cut_lines), 1)
                fates[str(rel)] = f"built on ({survived:.0%} of its lines survive)" if survived >= 0.6 else f"rewritten ({survived:.0%} of its lines survive)"
        row["at_cut"] = fates or "nothing changed yet"
        print(json.dumps(row))


main()
