#!/usr/bin/env python3
"""Diff the community build's CRC debug frames against the port's dump.

Usage:
    tools/crc_trace_diff.py <retail-frames-dir> <port-frames-dir> [frame]

A CRC frame is a ``DebugFrame_%06d.txt`` file that contains the line
``CRC at start of frame N``.  Object lines are aligned by ``m_id``; line
numbers are ignored.  The script reports the first differing object and
field, missing/extra objects, and the section-line differences.
Exit status is 0 when the frames match, 1 when they differ.
"""

from __future__ import annotations

import argparse
import difflib
import os
import re
import sys
from collections import OrderedDict

LINE_RE = re.compile(r"^\d+:(\d+) (.*)$")
OBJECT_RE = re.compile(
    r"^CRC of Object (\d+) \((.*)\), owned by player (-?\d+), team: (-?\d+), "
    r"m_privateStatus: (.*?), getTransformMatrix\(\): (.*?), m_id: (.*?), "
    r"m_objectUpgradesCompleted: (.*?), m_experienceTracker: (.*?), "
    r"health: (.*?), m_weaponBonusCondition: (.*?), damage scalar: (.*)$"
)
WEAPON_RE = re.compile(r"^CRC of weapon (.*?): (.*)$")

OBJECT_FIELDS = [
    "m_privateStatus",
    "getTransformMatrix()",
    "m_id",
    "m_objectUpgradesCompleted",
    "m_experienceTracker",
    "health",
    "m_weaponBonusCondition",
    "damage scalar",
]


class Frame:
    def __init__(self) -> None:
        self.objects: "OrderedDict[int, dict]" = OrderedDict()
        self.sections: list[str] = []
        self.total_lines = 0


def read_text_lines(path: str) -> list[str]:
    lines = []
    with open(path, "r", encoding="utf-8", errors="replace") as handle:
        for raw in handle:
            raw = raw.rstrip("\n").rstrip("\r")
            match = LINE_RE.match(raw)
            lines.append(match.group(2) if match else raw)
    return lines


def parse_frame(path: str) -> Frame | None:
    lines = read_text_lines(path)
    start = None
    for index, line in enumerate(lines):
        if line.startswith("CRC at start of frame "):
            start = index
            break
    if start is None:
        return None

    end = len(lines) - 1
    for index in range(start, len(lines)):
        if lines[index].startswith("CRC for frame "):
            end = index
            break

    frame = Frame()
    frame.total_lines = len(lines)
    current = None
    for line in lines[start : end + 1]:
        match = OBJECT_RE.match(line)
        if match:
            object_id = int(match.group(1))
            current = {
                "name": match.group(2),
                "player": match.group(3),
                "team": match.group(4),
                "fields": dict(zip(OBJECT_FIELDS, match.groups()[4:])),
                "weapons": [],
            }
            frame.objects[object_id] = current
            continue
        match = WEAPON_RE.match(line)
        if match:
            if current is None:
                frame.sections.append(line)
            else:
                current["weapons"].append((match.group(1), match.group(2)))
            continue
        frame.sections.append(line)
    return frame


def frame_number(directory: str, frame: int) -> str:
    return os.path.join(directory, f"DebugFrame_{frame:06d}.txt")


def crc_frames(directory: str) -> list[int]:
    frames = []
    if not os.path.isdir(directory):
        return frames
    for name in os.listdir(directory):
        match = re.match(r"DebugFrame_(\d{6})\.txt$", name)
        if not match:
            continue
        if parse_frame(os.path.join(directory, name)) is not None:
            frames.append(int(match.group(1)))
    return sorted(frames)


def section_differences(retail: list[str], port: list[str]) -> list[str]:
    differences = []
    matcher = difflib.SequenceMatcher(a=retail, b=port, autojunk=False)
    for tag, i1, i2, j1, j2 in matcher.get_opcodes():
        if tag == "equal":
            continue
        if tag == "replace":
            paired = min(i2 - i1, j2 - j1)
            for offset in range(paired):
                differences.append(
                    f"section line {i1 + offset} differs: "
                    f"retail {retail[i1 + offset]!r} "
                    f"port {port[j1 + offset]!r}"
                )
            for offset in range(paired, i2 - i1):
                differences.append(
                    f"retail has an extra section line at {i1 + offset}: "
                    f"{retail[i1 + offset]!r}"
                )
            for offset in range(paired, j2 - j1):
                differences.append(
                    f"port has an extra section line at {j1 + offset}: "
                    f"{port[j1 + offset]!r}"
                )
        elif tag == "delete":
            for offset in range(i2 - i1):
                differences.append(
                    f"retail has an extra section line at {i1 + offset}: "
                    f"{retail[i1 + offset]!r}"
                )
        else:
            for offset in range(j2 - j1):
                differences.append(
                    f"port has an extra section line at {j1 + offset}: "
                    f"{port[j1 + offset]!r}"
                )
    return differences


def compare(retail: Frame, port: Frame) -> list[str]:
    problems: list[str] = []
    retail_ids = list(retail.objects)
    port_ids = list(port.objects)
    retail_set = set(retail_ids)
    port_set = set(port_ids)

    missing = sorted(retail_set - port_set)
    extra = sorted(port_set - retail_set)
    if missing:
        problems.append(f"objects missing from port ({len(missing)}): {missing}")
    if extra:
        problems.append(f"objects extra in port ({len(extra)}): {extra}")

    first_object = None
    for object_id in retail_ids:
        if object_id not in port.objects:
            continue
        expected = retail.objects[object_id]
        actual = port.objects[object_id]
        for field in ("name", "player", "team"):
            if expected[field] != actual[field]:
                first_object = (
                    f"id {object_id} header {field}: "
                    f"retail {expected[field]!r} port {actual[field]!r}"
                )
                break
        if first_object:
            break
        for field in OBJECT_FIELDS:
            if expected["fields"][field] != actual["fields"][field]:
                first_object = (
                    f"id {object_id} field {field}: "
                    f"retail {expected['fields'][field]!r} "
                    f"port {actual['fields'][field]!r}"
                )
                break
        if first_object:
            break
        if len(expected["weapons"]) != len(actual["weapons"]):
            first_object = (
                f"id {object_id} weapon count: retail {len(expected['weapons'])} "
                f"port {len(actual['weapons'])}"
            )
            break
        for weapon_index, (want, got) in enumerate(
            zip(expected["weapons"], actual["weapons"])
        ):
            if want != got:
                first_object = (
                    f"id {object_id} weapon {weapon_index} "
                    f"{want[0]}: retail {want[1]!r} port {got[1]!r}"
                )
                break
        if first_object:
            break
    if first_object:
        problems.append(f"first object difference: {first_object}")

    section_diffs = section_differences(retail.sections, port.sections)
    problems.extend(section_diffs)
    return problems


def random_seed(frame: Frame) -> str | None:
    for line in frame.sections:
        if line.startswith("RandomSeed: "):
            return line.split(": ", 1)[1]
    return None


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("retail", help="retail frames directory")
    parser.add_argument("port", help="port frames directory")
    parser.add_argument(
        "frame",
        nargs="?",
        type=int,
        help="frame to compare (default: first CRC frame in both directories)",
    )
    args = parser.parse_args(argv)

    if args.frame is not None:
        frame = args.frame
    else:
        common = sorted(set(crc_frames(args.retail)) & set(crc_frames(args.port)))
        if not common:
            print("no common CRC frame found", file=sys.stderr)
            return 2
        frame = common[0]

    retail_path = frame_number(args.retail, frame)
    port_path = frame_number(args.port, frame)
    retail = parse_frame(retail_path) if os.path.isfile(retail_path) else None
    port = parse_frame(port_path) if os.path.isfile(port_path) else None
    if retail is None:
        print(f"{retail_path}: no CRC lines", file=sys.stderr)
        return 2
    if port is None:
        print(f"{port_path}: no CRC lines", file=sys.stderr)
        return 2

    print(f"frame {frame}")
    print(
        f"retail: {len(retail.objects)} objects, {len(retail.sections)} section lines, "
        f"{retail.total_lines} lines"
    )
    print(
        f"port:   {len(port.objects)} objects, {len(port.sections)} section lines, "
        f"{port.total_lines} lines"
    )
    retail_seed = random_seed(retail)
    port_seed = random_seed(port)
    if retail_seed is not None or port_seed is not None:
        print(f"RandomSeed: retail {retail_seed} port {port_seed}")

    problems = compare(retail, port)
    if not problems:
        print("MATCH")
        return 0
    for problem in problems:
        print(problem)
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
