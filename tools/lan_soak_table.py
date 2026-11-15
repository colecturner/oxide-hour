#!/usr/bin/env python3
"""Tabulate lan_soak_matrix.sh output, optionally against an earlier run.

    tools/lan_soak_table.py NEW_DIR [OLD_DIR]

Reads NEW_DIR/summary.txt (and OLD_DIR/summary.txt): one row per run with
ok, min fps, cmd ms p50/p95, start max, max and mean run-ahead, the worst
peer's command wait, stalls, desyncs and rejoin. With OLD_DIR each number
shows as "old -> new", and runs that regressed on min fps, p95 cmd ms or
the worst command wait (beyond noise) are listed at the end.
"""
import sys

FIELDS = [
    ("ok", "ok"),
    ("min_fps", "min fps"),
    ("p50_cmd_ms", "cmd p50"),
    ("p95_cmd_ms", "cmd p95"),
    ("start_max_cmd_ms", "start max"),
    ("max_run_ahead", "max RA"),
    ("mean_run_ahead", "mean RA"),
    ("worst_cmd_wait_s", "cmd wait s"),
    ("stalls_ms", "stalls ms"),
    ("desyncs", "desyncs"),
    ("rejoin", "rejoin"),
]


def load(directory):
    rows = {}
    for line in open(f"{directory}/summary.txt"):
        parts = line.split()
        if len(parts) < 2 or parts[1] != "SOAK":
            continue
        rows[parts[0]] = dict(p.split("=", 1) for p in parts[2:] if "=" in p)
    return rows


def main():
    new = load(sys.argv[1])
    old = load(sys.argv[2]) if len(sys.argv) > 2 else {}
    print("| run | " + " | ".join(label for _, label in FIELDS) + " |")
    print("|---" * (len(FIELDS) + 1) + "|")
    regressions = []
    for name in sorted(new):
        cells = []
        for key, _ in FIELDS:
            value = new[name].get(key, "-")
            before = old.get(name, {}).get(key)
            cells.append(f"{before} → {value}" if before is not None and before != value else value)
        print(f"| {name} | " + " | ".join(cells) + " |")
        if name in old:
            o, n = old[name], new[name]

            def num(row, key):
                try:
                    return float(row[key])
                except (KeyError, ValueError):
                    return None

            checks = [
                ("min_fps", lambda a, b: b < a - 0.3),
                ("p95_cmd_ms", lambda a, b: b > a * 1.1 + 20),
                ("worst_cmd_wait_s", lambda a, b: b > a * 1.25 + 0.5),
            ]
            for key, worse in checks:
                a, b = num(o, key), num(n, key)
                if a is not None and b is not None and worse(a, b):
                    regressions.append(f"{name}: {key} {a:g} -> {b:g}")
            if n.get("ok") != "true":
                regressions.append(f"{name}: not ok")
    missing = sorted(set(old) - set(new))
    if missing:
        print("\nmissing runs: " + ", ".join(missing))
    if old:
        print("\nregressions: " + ("none" if not regressions else ""))
        for r in regressions:
            print(f"- {r}")


if __name__ == "__main__":
    main()
