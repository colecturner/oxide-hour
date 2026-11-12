#!/usr/bin/env python3
"""Diff a retail DEBUG_RANDOM_LOGIC log against the port's `replay --rng-log`.

Usage:
    tools/rng_trace_diff.py <retail DebugLogFile> <port rng log>

Both files contain lines in the community build's format::

    <frame>: GetGameLogicRandomValue = <rval> (<lo> - <hi>), <file> line <line>
    <frame>: GetGameLogicRandomValueReal = <rval>, <file> line <line>

The two draw sequences are aligned by draw index (one entry per logic RNG
call).  The script prints per-frame draw counts, and on a mismatch the first
divergent draw with ten lines of context from each side, including the
original file:line.  Exit status is 0 for a match, 1 for a difference and 2
when either file has no parsable draws.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from dataclasses import dataclass

DRAW_RE = re.compile(
    r"^(?P<frame>\d+): GetGameLogicRandomValue(?P<real>Real)? = "
    r"(?P<value>.*?)"
    r"(?: \((?P<lo>-?\d+) - (?P<hi>-?\d+)\))?"
    r", (?P<file>.*) line (?P<line>\d+)$"
)


@dataclass(frozen=True)
class Draw:
    frame: int
    kind: str
    value: str
    lo: int | None
    hi: int | None
    file: str
    line: int

    def token(self) -> tuple[int, str, str, int | None, int | None]:
        """The fields that must agree between retail and the port."""
        return (self.frame, self.kind, self.value, self.lo, self.hi)

    def matches(self, other: "Draw") -> bool:
        """Whether two draws agree. A real is printed with six decimals, and
        retail's printf rounds an exact tie away from zero where the port
        rounds it to even (153.9765625 prints as ...563 and ...562), so reals
        one unit apart in the last printed digit count as equal."""
        if self.token() == other.token():
            return True
        if self.kind != "real" or other.kind != "real" or self.frame != other.frame:
            return False
        try:
            return abs(float(self.value) - float(other.value)) < 1.5e-6
        except ValueError:
            return False

    def describe(self, side: str) -> str:
        if self.kind == "real":
            bounds = ""
        else:
            bounds = f" ({self.lo} - {self.hi})"
        return (
            f"{side} frame {self.frame} {self.kind} {self.value}{bounds} "
            f"{self.file}:{self.line}"
        )


def parse(path: str) -> list[Draw]:
    draws: list[Draw] = []
    with open(path, "r", encoding="utf-8", errors="replace") as handle:
        for raw in handle:
            match = DRAW_RE.match(raw.strip())
            if match is None:
                continue
            real = match.group("real") is not None
            draws.append(
                Draw(
                    frame=int(match.group("frame")),
                    kind="real" if real else "int",
                    value=match.group("value"),
                    lo=None if real else int(match.group("lo")),
                    hi=None if real else int(match.group("hi")),
                    file=match.group("file"),
                    line=int(match.group("line")),
                )
            )
    return draws


def frame_counts(draws: list[Draw]) -> dict[int, int]:
    counts: dict[int, int] = {}
    for draw in draws:
        counts[draw.frame] = counts.get(draw.frame, 0) + 1
    return counts


def print_frame_counts(retail: list[Draw], port: list[Draw]) -> None:
    retail_counts = frame_counts(retail)
    port_counts = frame_counts(port)
    # A trace cut off with `--until` has no entries after its last frame;
    # comparing those frames against a full retail log would only report the
    # cut-off, not a behavioural difference.
    last_frame = min(max(retail_counts), max(port_counts))
    frames = sorted(
        frame
        for frame in set(retail_counts) | set(port_counts)
        if frame <= last_frame
    )
    differing = [
        frame
        for frame in frames
        if retail_counts.get(frame, 0) != port_counts.get(frame, 0)
    ]
    print(
        f"draws: retail {len(retail)} on {len(retail_counts)} frames, "
        f"port {len(port)} on {len(port_counts)} frames; "
        f"comparing frames 0-{last_frame}"
    )
    if not differing:
        print("per-frame draw counts MATCH")
        return
    print("per-frame draw-count differences:")
    for frame in differing:
        print(
            f"  frame {frame}: retail {retail_counts.get(frame, 0)} "
            f"port {port_counts.get(frame, 0)}"
        )


def context(draws: list[Draw], center: int, side: str, radius: int = 10) -> None:
    start = max(0, center - radius)
    end = min(len(draws), center + radius + 1)
    for index in range(start, end):
        marker = ">>" if index == center else "  "
        print(f"{marker} {index + 1:6} {draws[index].describe(side)}")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("retail", help="retail DebugLogFile with DEBUG_RANDOM_LOGIC")
    parser.add_argument("port", help="port --rng-log file")
    args = parser.parse_args(argv)

    try:
        retail = parse(args.retail)
        port = parse(args.port)
    except OSError as error:
        print(error, file=sys.stderr)
        return 2
    if not retail:
        print(f"{args.retail}: no logic random draws", file=sys.stderr)
        return 2
    if not port:
        print(f"{args.port}: no logic random draws", file=sys.stderr)
        return 2

    print_frame_counts(retail, port)

    limit = min(len(retail), len(port))
    for index in range(limit):
        if not retail[index].matches(port[index]):
            print(f"first divergence at draw {index + 1}")
            print("retail context:")
            context(retail, index, "R")
            print("port context:")
            context(port, index, "P")
            return 1

    if len(retail) != len(port):
        longer, side = (retail, "retail") if len(retail) > len(port) else (port, "port")
        print(
            f"sequences match for {limit} draws; {side} has "
            f"{len(longer) - limit} extra draw(s)"
        )
        for index in range(limit, min(len(longer), limit + 20)):
            print(f"  {index + 1:6} {longer[index].describe(side[:1])}")
        if len(longer) - limit > 20:
            print(f"  ... {len(longer) - limit - 20} more")
        return 1

    print(f"MATCH: {len(retail)} logic random draws")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except BrokenPipeError:
        # A caller such as `head` closed stdout; nothing useful is left to do.
        try:
            sys.stdout.close()
        finally:
            os._exit(0)
