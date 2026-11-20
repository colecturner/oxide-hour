#!/usr/bin/env bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# Copyright 2026 Iron Dunes contributors. GPL v3 or later with additional
# terms; see LICENSE.md.
#
# save_roundtrip.sh BIN REPLAY OUTDIR F1 [F2 ...]
#
# Checks that saving and loading the logic changes nothing. BIN is
# oxide-hour-tools; the environment is the replay command's
# (OXIDE_HOUR_INSTALL, OXIDE_HOUR_REPLAY_CORPUS, OXIDE_HOUR_MOD_DIR, ...).
#
# 1. A reference run prints the logic CRC of every frame and, on the way,
#    writes the logic before each of F1, F2, ... to a file
#    (OXIDE_HOUR_REPLAY_SAVE_AT). With ORACLE=FILE ("FRAME CRC" lines, such
#    as a crafted replay's retail CRCs) the reference run is skipped: the
#    saves come from a run that stops after the last F, and the loads are
#    compared with ORACLE.
# 2. A reload run saves and loads the logic back into the same game before
#    each F (OXIDE_HOUR_REPLAY_RELOAD_AT). Its CRCs must equal the
#    reference's on every frame. RELOAD=0 skips it.
# 3. For each F, a new process starts the replay's game, loads that frame's
#    file (OXIDE_HOUR_REPLAY_LOAD) and runs on. Its CRCs from F on must equal
#    the reference's.
#
# UNTIL=N compares frames before N only (a replay that diverges from retail
# at N), and the step 2 and 3 runs stop there. JOBS (default 3) runs that many of the step 2 and 3 runs at once.
#
# Prints one line per check, "ok" or the first frame whose CRC differs, and
# exits 1 if any check fails.
set -u
BIN=$1 REPLAY=$2 OUT=$3
shift 3
mkdir -p "$OUT"
export OXIDE_HOUR_REPLAY_CRC_EVERY_FRAME=1 OXIDE_HOUR_REPLAY_PRINT_CRCS=1
export OXIDE_HOUR_REPLAY_CONTINUE_ON_CRC_MISMATCH=1
JOBS=${JOBS:-3} UNTIL=${UNTIL:-} ORACLE=${ORACLE:-} RELOAD=${RELOAD:-1}

crcs() { # crcs LOG: the "crc FRAME VALUE" lines as "FRAME VALUE"
  awk '/^crc [0-9]+ /{print $2, $3}' "$1"
}

# first_diff REF NEW FROM: the first frame >= FROM (and < UNTIL) where NEW
# differs from or lacks REF's CRC, or "ok".
first_diff() {
  awk -v from="$3" -v until="${UNTIL:-0}" '
    NR == FNR { if ($1 >= from && (until == 0 || $1 < until)) ref[$1] = $2; next }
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

saves=$(for f in "$@"; do printf '%s:%s,' "$f" "$OUT/save-$f.bin"; done)
last=$(printf '%s\n' "$@" | sort -n | tail -1)
if [ -n "$ORACLE" ]; then
  # The saves only: the run stops after the last one.
  env -u OXIDE_HOUR_REPLAY_CRC_EVERY_FRAME -u OXIDE_HOUR_REPLAY_PRINT_CRCS \
    OXIDE_HOUR_REPLAY_SAVE_AT=$saves OXIDE_HOUR_REPLAY_FRAMES=$((last + 1)) \
    "$BIN" replay "$REPLAY" > /dev/null 2> "$OUT/save.log"
  ref=$ORACLE
  echo "reference: $ORACLE"
else
  OXIDE_HOUR_REPLAY_SAVE_AT=$saves "$BIN" replay "$REPLAY" > "$OUT/ref.out" 2> "$OUT/ref.log"
  crcs "$OUT/ref.log" > "$OUT/ref.crc"
  ref=$OUT/ref.crc
  echo "reference: $(wc -l < "$ref") frames to $(tail -1 "$ref" | cut -d' ' -f1)"
fi

# The step 2 and 3 runs, JOBS at a time; each writes its result line to
# OUT/result-NAME.
reload() {
  local frames
  frames=$(IFS=,; echo "$*")
  OXIDE_HOUR_REPLAY_RELOAD_AT=$frames "$BIN" replay "$REPLAY" > "$OUT/reload.out" 2> "$OUT/reload.log"
  crcs "$OUT/reload.log" > "$OUT/reload.crc"
  { grep -m1 -E "^(save|load|snapshot|reload).*(fail|error|without)" "$OUT/reload.log"
    echo "reload at $frames: $(first_diff "$ref" "$OUT/reload.crc" 0)"; } > "$OUT/result-0reload"
}
load() {
  local f=$1 save=$OUT/save-$1.bin
  if [ ! -s "$save" ]; then
    echo "load at $f: no save written" > "$OUT/result-load-$f"; return
  fi
  OXIDE_HOUR_REPLAY_LOAD=$save "$BIN" replay "$REPLAY" > "$OUT/load-$f.out" 2> "$OUT/load-$f.log"
  crcs "$OUT/load-$f.log" > "$OUT/load-$f.crc"
  { grep -m1 -E "^load: [0-9]+ module" "$OUT/load-$f.log"
    echo "load at $f ($(stat -c %s "$save") bytes): $(first_diff "$ref" "$OUT/load-$f.crc" "$f")"; } \
    > "$OUT/result-load-$f"
}
rm -f "$OUT"/result-*
[ -z "$UNTIL" ] || export OXIDE_HOUR_REPLAY_FRAMES=$UNTIL
throttle() { while [ "$(jobs -rp | wc -l)" -ge "$JOBS" ]; do sleep 2; done; }
[ "$RELOAD" = 0 ] || { reload "$@" & }
for f in "$@"; do throttle; load "$f" & done
wait
for f in "$@"; do rm -f "$OUT/save-$f.bin"; done
cat "$OUT"/result-*
! grep -qv -e ": ok$" -e "^load: " "$OUT"/result-*
