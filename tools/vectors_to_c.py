"""Turns test-vectors/*.json into a C header for c/tests/test_vectors.c.

Usage: python tools/vectors_to_c.py test-vectors c/tests/vectors.h
"""

import json
import sys
from pathlib import Path


def c_str(s):
    return "NULL" if s is None else json.dumps(s)


def c_array(lines, kind, name, items):
    if not items:
        return "NULL"
    lines.append(f"static {kind} {name}[] = {{")
    lines.extend(f"    {item}," for item in items)
    lines.append("};")
    return name


def c_flag(value):
    return ("1", str(value)) if isinstance(value, int) else ("0", "0")


def vector(lines, n, name, v):
    reg, e = v["registry"], v["expect"]
    p = f"v{n}"
    order = c_array(lines, "const char *const", f"{p}_order", [c_str(s) for s in reg.get("order", [])])
    widgets = []
    for k, (wid, w) in enumerate(reg.get("widgets", {}).items()):
        records = []
        for mon, r in w.get("monitors", {}).items():
            hw, want = c_flag(r.get("want"))
            hm, mn = c_flag(r.get("min"))
            records.append(f"{{{c_str(mon)}, {hw}, {hm}, {want}u, {mn}u}}")
        recs = c_array(lines, "const tbw_record", f"{p}_w{k}", records)
        hh, hidden = c_flag(w.get("hidden"))
        alive = 1 if w["alive"] else 0
        widgets.append(f"{{{c_str(wid)}, {alive}, {hh}, {hidden}u, {recs}, {len(records)}}}")
    wids = c_array(lines, "const tbw_entry", f"{p}_widgets", widgets)
    reserved = reg.get("reserved", {})
    spaces = [f"{{{c_str(m)}, {s}u, {reserved.get(m, 0)}u}}" for m, s in reg.get("spaces", {}).items()]
    sp = c_array(lines, "const tbw_space", f"{p}_spaces", spaces)
    live = c_array(lines, "const char *const", f"{p}_live", [c_str(s) for s in e["live"]])
    squeezed = c_array(lines, "const char *const", f"{p}_squeezed", [c_str(s) for s in e["squeezed"]])
    slots = e["slots"] or []
    items = [f'{{{c_str(s["id"])}, {s["offset"]}u, {s["width"]}u, {s["left"]}, {s["right"]}}}' for s in slots]
    sl = c_array(lines, "const struct expect_slot", f"{p}_slots", items)
    input_ = f"{{{order}, {len(reg.get('order', []))}, {wids}, {len(widgets)}, {sp}, {len(spaces)}}}"
    return (
        f"{{{c_str(name)}, {c_str(v['monitor'])}, {v['dpi']}u, {v['trayLeft']}, {input_}, "
        f"{c_str(e['leader'])}, {live}, {len(e['live'])}, {0 if e['slots'] is None else 1}, {sl}, {len(slots)}, "
        f"{squeezed}, {len(e['squeezed'])}}}"
    )


def main():
    src, dst = Path(sys.argv[1]), Path(sys.argv[2])
    lines = [f"/* Made by tools/vectors_to_c.py from the files in {src.name}. Do not edit. */", ""]
    entries = []
    for n, path in enumerate(sorted(src.glob("*.json"))):
        entries.append(vector(lines, n, path.stem, json.loads(path.read_text(encoding="utf-8"))))
    lines.append("static const struct vector vectors[] = {")
    lines.extend(f"    {e}," for e in entries)
    lines.append("};")
    dst.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
