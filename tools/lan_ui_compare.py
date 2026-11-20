#!/usr/bin/env python3
"""Compare the interface dumps of a LAN game's clients.

    tools/lan_ui_compare.py DIR TAG [TAG ...]

DIR holds each client's dump, <TAG>.ui (`play` with IRON_DUNES_UI_DUMP), and
its solo reference, <TAG>-solo.ui (`oxide-hour-viewer ui-dump` of that
client's LastReplay.rep as its own slot). The checks:

- client against solo: every frame both dumped shows the same lines, so no
  interface state comes from a LAN-only path;
- each client's lines derive from its own player: its money, selection and
  name are its own player's in the `truth` line (the logic's state of every
  player), every name is the player's slot name, and no two clients have
  the same local player;
- clients against each other: the `truth` lines agree (one game);
- no draw-check violation (`dc` lines) in any dump.

Prints each problem (the first few of each kind) and exits 1 on any.
"""
import re
import sys
from collections import defaultdict


def load(path):
    """Frame -> lines, plus the dc lines."""
    blocks, dcs, frame = {}, [], None
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            line = line.rstrip("\n")
            if line.startswith("dc "):
                dcs.append(line)
            elif line.startswith("F "):
                frame = int(line.split()[1])
                blocks[frame] = [line]
            elif line.startswith("end "):
                frame = None
            elif frame is not None:
                blocks[frame].append(line)
    return blocks, dcs


def field(lines, key):
    for line in lines:
        if line.startswith(key + " ") or line == key:
            return line[len(key) + 1:]
    return None


def truth(lines):
    """Player -> (money, skill, selection hash, name)."""
    out = {}
    # " p<i>=money:skill:selection:name", the names free text (spaces too).
    parts = re.split(r" p(\d+)=", " " + (field(lines, "truth") or ""))
    for key, value in zip(parts[1::2], parts[2::2]):
        money, skill, sel, name = value.split(":", 3)
        out[int(key)] = (int(money), int(skill), sel, name)
    return out


def main():
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    root, tags = sys.argv[1], sys.argv[2:]
    problems = defaultdict(list)
    dumps = {}
    for tag in tags:
        live, dcs = load(f"{root}/{tag}.ui")
        solo, solo_dcs = load(f"{root}/{tag}-solo.ui")
        dumps[tag] = live
        for d in dcs:
            problems[f"{tag}: draw check"].append(d)
        for d in solo_dcs:
            problems[f"{tag}-solo: draw check"].append(d)
        common = sorted(set(live) & set(solo))
        if not common:
            problems[f"{tag}: no frames in common with the solo run"].append("")
        for frame in common:
            a, b = live[frame], solo[frame]
            for i in range(max(len(a), len(b))):
                la = a[i] if i < len(a) else "<none>"
                lb = b[i] if i < len(b) else "<none>"
                if la != lb:
                    kind = la.split(" ", 1)[0]
                    problems[f"{tag}: '{kind}' differs from the solo run"].append(
                        f"frame {frame}: live {la!r} solo {lb!r}"
                    )
        for frame, lines in sorted(live.items()):
            local = int(lines[0].split()[3])
            t = truth(lines)
            if local not in t:
                problems[f"{tag}: the local player is not in the game"].append(f"frame {frame}")
                continue
            money, _, sel, name = t[local]
            shown = field(lines, "money")
            if shown is not None and int(shown.split()[0]) != money:
                problems[f"{tag}: the money shown is not the local player's"].append(
                    f"frame {frame}: shown {shown.split()[0]}, player {local} has {money}"
                )
            shown_sel = (field(lines, "sel") or "").split(" ", 1)[0]
            if shown_sel != sel:
                problems[f"{tag}: the selection shown is not the local player's"].append(
                    f"frame {frame}: shown {shown_sel}, player {local}'s {sel}"
                )
            names = (field(lines, "names") or "").split("|")
            for p, (_, _, _, display) in t.items():
                if p < len(names) and names[p] != display:
                    problems[f"{tag}: a player is not named by its slot"].append(
                        f"frame {frame}: player {p} shown {names[p]!r}, slot {display!r}"
                    )
    locals_ = {}
    for tag, live in dumps.items():
        first = min(live) if live else None
        if first is not None:
            locals_[tag] = int(live[first][0].split()[3])
    seen = defaultdict(list)
    for tag, p in locals_.items():
        seen[p].append(tag)
    for p, ts in seen.items():
        if len(ts) > 1:
            problems["two clients share a local player"].append(f"player {p}: {ts}")
    base = tags[0]
    for tag in tags[1:]:
        for frame in sorted(set(dumps[base]) & set(dumps[tag])):
            ta, tb = field(dumps[base][frame], "truth"), field(dumps[tag][frame], "truth")
            if ta != tb:
                problems[f"{base} and {tag} disagree on the logic"].append(f"frame {frame}")
    frames = {tag: len(d) for tag, d in dumps.items()}
    if problems:
        for kind, items in problems.items():
            print(f"{kind}: {len(items)}")
            for item in items[:5]:
                if item:
                    print(f"  {item}")
        print(f"LAN UI COMPARE FAILED ({frames} frames dumped)")
        return 1
    print(f"LAN UI COMPARE OK: {frames} frames dumped, local players {locals_}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
