"""Judge one stress trial: did the turn finish, who finished it, do the hidden acceptance tests
pass, was anything defined twice, and did anything present at the cut go missing at the end.

usage: python3 -I analyze.py <trial_dir> <hidden_tests_dir>
Prints one JSON line.
"""
import ast
import json
import pathlib
import subprocess
import sys


def defs(root):
    """Every function, class and method name per .py file, with how often each is defined."""
    out = {}
    for path in sorted(pathlib.Path(root).rglob("*.py")):
        if "__pycache__" in path.parts or ".kael" in path.parts:
            continue
        rel = str(path.relative_to(root))
        try:
            tree = ast.parse(path.read_text())
        except SyntaxError:
            out[rel] = {"<syntax error>": 1}
            continue
        names = {}

        def walk(body, prefix):
            for node in body:
                if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                    key = prefix + node.name
                    names[key] = names.get(key, 0) + 1
                    if isinstance(node, ast.ClassDef):
                        walk(node.body, key + ".")

        walk(tree.body, "")
        out[rel] = names
    return out


def main():
    trial, hidden = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    work, snap = trial / "work", trial / "snap"
    result = {"trial": trial.name}
    cut = trial / "mark.cut"
    result["cut"] = cut.read_text().strip() if cut.exists() else "never-started"
    try:
        out = json.loads((trial / "out.json").read_text())
        result["status"] = out.get("status")
        result["model"] = out.get("model")
        result["changed"] = out.get("changed_files") or out.get("changes")
    except Exception as e:
        result["status"] = f"no json ({type(e).__name__})"
    result["exit"] = (trial / "exit").read_text().strip() if (trial / "exit").exists() else "?"

    end = defs(work)
    result["duplicates"] = [f"{f}:{n}x{c}" for f, names in end.items() for n, c in names.items() if c > 1]
    if snap.exists():
        at_cut = defs(snap)
        missing = []
        for f, names in at_cut.items():
            for n in names:
                if n not in end.get(f, {}):
                    missing.append(f"{f}:{n}")
        result["reverted"] = missing
        result["files_at_cut"] = sorted(at_cut)
    else:
        result["reverted"] = []

    run = subprocess.run([sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", str(hidden / "test_acceptance.py"), "--rootdir", str(work)],
                         cwd=work, capture_output=True, text=True, timeout=120, env={"PATH": "/usr/bin:/bin", "PYTHONPATH": str(work), "PYTHONDONTWRITEBYTECODE": "1"})
    result["acceptance"] = run.stdout.strip().splitlines()[-1] if run.stdout.strip() else run.stderr.strip()[-200:]
    own = subprocess.run([sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider"], cwd=work, capture_output=True, text=True, timeout=120,
                         env={"PATH": "/usr/bin:/bin", "PYTHONPATH": str(work), "PYTHONDONTWRITEBYTECODE": "1"})
    result["own_tests"] = own.stdout.strip().splitlines()[-1] if own.stdout.strip() else own.stderr.strip()[-200:]
    print(json.dumps(result))


main()
