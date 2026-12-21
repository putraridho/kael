"""An example Kael side panel: workers first, the one that asks you on top, then plans
and context.

Kael runs this with the panel's facts as one JSON object on stdin and shows what it
prints. Copy the folder to ~/.config/kael/panels/workers-first and pick it with
`/panel workers-first`. Only the standard library is used.
"""

import json
import sys

snap = json.loads(sys.stdin.buffer.read().decode("utf-8"))
color = snap.get("color", True)


def paint(code, text):
    return f"\033[{code}m{text}\033[0m" if color else text


def bold(text):
    return paint("1", text)


def faint(text):
    return paint("2", text)


def clock(seconds):
    minutes, seconds = divmod(int(seconds or 0), 60)
    return f"{minutes}:{seconds:02d}"


MARKS = {"starting": "▷", "running": "▶", "done": "◆", "failed": "✗", "stopped": "■"}
lines = []

ORDER = {"failed": 1, "running": 2, "starting": 2, "done": 3, "stopped": 4}


def first(w):
    return 0 if w.get("asks") else ORDER.get(w.get("state"), 5)


workers = sorted(snap.get("workers", []), key=first)
if workers:
    lines.append(bold(f"WORKERS {len(workers)}"))
    for w in workers:
        mark = "?" if w.get("asks") else MARKS.get(w.get("state"), "·")
        what = w.get("part") or w.get("model") or ""
        row = "  ".join(x for x in (f"{mark} {w['id']} {w.get('provider', '')}", what, clock(w.get("seconds"))) if x)
        if w.get("asks"):
            row = paint("33", row)
        elif w.get("state") == "failed":
            row = paint("31", row)
        lines.append(row)
        if w.get("doing") and w.get("state") in ("starting", "running"):
            lines.append(faint("  " + w["doing"]))
elif snap.get("turn"):
    turn = snap["turn"]
    lines.append(bold("NOW") + f"  {turn.get('label', '')}  {clock(turn.get('seconds'))}")
    if turn.get("doing"):
        lines.append(faint("  " + turn["doing"]))
elif snap.get("last_turn"):
    last = snap["last_turn"]
    mark = "✓" if last.get("ok") else "✗"
    lines.append(f"{mark} {last.get('provider', '')} {last.get('model', '')}  {last.get('seconds', 0):.0f}s")
else:
    lines.append(faint("no turn yet"))

plans = [p for p in snap.get("plans", []) if p.get("used_percent") is not None or p.get("cooling")]
if plans:
    lines.append("")
    lines.append(bold("PLANS"))
    for p in plans:
        if p.get("cooling"):
            lines.append(paint("31", f"{p['provider']}  waits {p['cooling']}"))
            continue
        used = p["used_percent"]
        code = "31" if used >= 80 else "33" if used >= 50 else "0"
        row = f"{p['provider']}  {used}% {p.get('window') or ''}".rstrip()
        other = p.get("other")
        if other:
            row += f" · {other['used_percent']}% {other['window']}"
        lines.append(paint(code, row))

context = snap.get("context")
if context and context.get("percent") is not None:
    lines.append("")
    tokens = context.get("tokens")
    size = f" · {tokens // 1000}k tokens" if tokens else ""
    lines.append(bold("CONTEXT") + f"  {context['percent']}%{size}")

sys.stdout.buffer.write(("\n".join(lines) + "\n").encode("utf-8"))
