#!/usr/bin/env python3
"""craft_compare.py <oracle-crcs.txt> <port-crcs.txt>

Compare per-frame full logic CRCs of one replay: the oracle's ("frame CRC"
lines from tools/craft_oracle.sh) against the port's (the `crc N VALUE`
lines `iron-dunes-tools replay` prints on stderr with
IRON_DUNES_REPLAY_CRC_EVERY_FRAME=1 IRON_DUNES_REPLAY_PRINT_CRCS=1, with the
leading "crc" dropped). Prints the frames both logged, the last frame of
each, and the first frame whose CRC differs (or "match").
"""
import sys


def load(path):
    crcs = {}
    with open(path) as f:
        for line in f:
            parts = line.split()
            if len(parts) >= 2 and parts[0].isdigit():
                crcs[int(parts[0])] = parts[1].upper()
    return crcs


def main():
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    oracle, port = load(sys.argv[1]), load(sys.argv[2])
    common = sorted(set(oracle) & set(port))
    first = next((f for f in common if oracle[f] != port[f]), None)
    print(f"oracle frames {len(oracle)} (last {max(oracle, default=0)})")
    print(f"port frames {len(port)} (last {max(port, default=0)})")
    print(f"compared {len(common)}")
    if first is None and max(port, default=0) < max(oracle, default=0):
        # An empty or cut-short port run is not a match.
        print(f"first divergence: port stopped at frame {max(port, default=0)}")
        raise SystemExit(1)
    if first is None:
        print("first divergence: none (match)")
    else:
        print(f"first divergence: frame {first} oracle {oracle[first]} port {port[first]}")


if __name__ == "__main__":
    main()
