#!/usr/bin/env bash
# Copyright 2026 Iron Dunes contributors. GPL v3 or later with additional
# terms; see LICENSE.md.
#
# save_roundtrip.sh BIN REPLAY OUTDIR F1 [F2 ...]
#
# Checks that saving and loading the logic changes nothing. BIN is
# iron-dunes-tools; the environment is the replay command's
# (IRON_DUNES_INSTALL, IRON_DUNES_REPLAY_CORPUS, IRON_DUNES_MOD_DIR, ...).
#
# 1. A reference run prints the logic CRC of every frame.
# 2. A reload run saves and loads the logic back into the same game before
#    each of F1, F2, ... (IRON_DUNES_REPLAY_RELOAD_AT). Its CRCs must equal
#    the reference's on every frame.
# 3. For each F, one process saves the logic before frame F to a file
#    (IRON_DUNES_REPLAY_SAVE_AT) and stops; a new process starts the
#    replay's game, loads the file (IRON_DUNES_REPLAY_LOAD) and runs on. Its
#    CRCs from F on must equal the reference's.
#
# Prints one line per check, "ok" or the first frame whose CRC differs, and
# exits 1 if any check fails.
set -u
BIN=$1 REPLAY=$2 OUT=$3
shift 3
mkdir -p "$OUT"
export IRON_DUNES_REPLAY_CRC_EVERY_FRAME=1 IRON_DUNES_REPLAY_PRINT_CRCS=1
export IRON_DUNES_REPLAY_CONTINUE_ON_CRC_MISMATCH=1

crcs() { # crcs LOG: the "crc FRAME VALUE" lines as "FRAME VALUE"
  awk '/^crc [0-9]+ /{print $2, $3}' "$1"
}

# first_diff REF NEW FROM: the first frame >= FROM where NEW differs from or
# lacks REF's CRC, or "ok".
first_diff() {
  awk -v from="$3" '
    NR == FNR { if ($1 >= from) ref[$1] = $2; next }
    { got[$1] = $2 }
    END {
      n = asorti(ref, frames, "@ind_num_asc")
      for (i = 1; i <= n; i++) {
        f = frames[i]
        if (!(f in got)) { print "frame " f " missing"; exit }
        if (got[f] != ref[f]) { print "frame " f " " ref[f] " -> " got[f]; exit }
      }
      print "ok"
    }' "$1" "$2"
}

fail=0
"$BIN" replay "$REPLAY" > "$OUT/ref.out" 2> "$OUT/ref.log"
crcs "$OUT/ref.log" > "$OUT/ref.crc"
last=$(tail -1 "$OUT/ref.crc" | cut -d' ' -f1)
echo "reference: $(wc -l < "$OUT/ref.crc") frames to ${last:-none}"

frames=$(IFS=,; echo "$*")
IRON_DUNES_REPLAY_RELOAD_AT=$frames "$BIN" replay "$REPLAY" > "$OUT/reload.out" 2> "$OUT/reload.log"
crcs "$OUT/reload.log" > "$OUT/reload.crc"
r=$(first_diff "$OUT/ref.crc" "$OUT/reload.crc" 0)
grep -m1 -E "^(save|load|snapshot|reload).*(fail|error|without)" "$OUT/reload.log"
echo "reload at $frames: $r"
[ "$r" = ok ] || fail=1

for f in "$@"; do
  save=$OUT/save-$f.bin
  # The save is written before frame F runs, inside the run's last update.
  IRON_DUNES_REPLAY_SAVE_AT=$f:$save IRON_DUNES_REPLAY_FRAMES=$((f + 1)) \
    "$BIN" replay "$REPLAY" > /dev/null 2> "$OUT/save-$f.log"
  if [ ! -s "$save" ]; then
    echo "load at $f: no save written"; fail=1; continue
  fi
  IRON_DUNES_REPLAY_LOAD=$save "$BIN" replay "$REPLAY" > "$OUT/load-$f.out" 2> "$OUT/load-$f.log"
  crcs "$OUT/load-$f.log" > "$OUT/load-$f.crc"
  r=$(first_diff "$OUT/ref.crc" "$OUT/load-$f.crc" "$f")
  grep -m1 -E "^load: [0-9]+ module" "$OUT/load-$f.log"
  echo "load at $f ($(stat -c %s "$save") bytes): $r"
  [ "$r" = ok ] || fail=1
  rm -f "$save"
done
exit $fail
