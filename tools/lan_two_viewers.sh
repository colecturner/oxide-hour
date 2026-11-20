#!/bin/bash
. "$(dirname "${BASH_SOURCE[0]}")/env_compat.sh"
# Two real viewer processes play a LAN game over loopback through the shell:
# main menu, LAN lobby, game options (the host picks the map through the
# map select and, with LAN_AI, adds a computer; both sides chat), start
# (`--lan-auto host|join`), the host played by the bot (`--lan-auto-bot`),
# the joiner idle by default. Each writes a report; the script checks that
# both games ended, saw no desync, agree on every CRC frame they both ran
# and started the same slots, and that each side's lobby and in-game chat
# line reached the other.
#
#   tools/lan_two_viewers.sh [outdir] [max frames] [map]
#     (defaults: target/lan-two-viewers 30000 "Tournament Desert")
#
# Two humans and a hard computer (the map needs three seats):
#   LAN_AI=hard tools/lan_two_viewers.sh target/lan-ai 12000 "Tournament Island"
#
# Environment:
#   OXIDE_HOUR_INSTALL, OXIDE_HOUR_BASE_INSTALL, OXIDE_HOUR_TOOLCHAIN as in
#   skirmish_matrix.sh; CARGO_TARGET_DIR (default target/lan-viewers).
#   LAN_VIEWER_BIN: a built viewer, to skip the build.
#   LAN_HEADLESS=0 shows two small windows on the desktop; by default the
#   viewers run inside a headless cage compositor when cage is installed.
#   LAN_SPEED (default 4): the network clock's speed-up (--lan-speed).
#   LAN_TIMEOUT (default 1800): seconds before both viewers are killed.
#   LAN_AI (default none): easy, medium or hard puts that computer in the
#   host's first open slot (--lan-auto-ai).
#   LAN_CHAT (default "gl hf"; none for no chat): the line each side sends
#   in the game options and in the game (--lan-auto-chat).
#   LAN_BOT_HOST, LAN_BOT_JOIN (default 0 and none): the bots' levels
#   (0-2); "none" leaves that player idle. Bot against bot has stalled to
#   the frame cap (40000 frames) in every trial; a bot against an idle
#   player ended in victory and defeat at frames 12518 and 21519.
#   LAN_RETAIL=1: both viewers pass --lan-retail, so the game plays the
#   retail network profile; by default the two port viewers negotiate the
#   enhanced profile with rejoin, and the script checks which was played.
#   LAN_KILL_JOIN_AT=frame: the joiner freezes at that logic frame
#   (--lan-auto-hang-at) and is killed with SIGKILL there, as a crash; a new
#   joiner process is launched with --lan-auto rejoin, rejoins from the
#   lobby's "Rejoin last game" (the record the dead process left in its
#   config dir) and plays on to the end. The reports must then show the
#   rejoin on both sides, and every CRC (the rejoiner's re-simulated ones
#   too) must match. Needs the enhanced profile (rejoin).
#   LAN_REJOIN_DELAY (default 2): seconds the joiner stays dead before the
#   relaunch; over 5 the host shows its disconnect screen first, and the
#   host report must then hold DisconnectScreenOn.
#   LAN_CASH=amount: the host picks that starting cash (--lan-auto-cash; one
#   of Multiplayer.ini's amounts). Every report must show it as the game's
#   cash and as each player's money on the first frame.
#   LAN_SUPERWEAPONS=1: the host checks "Limit Superweapons"
#   (--lan-auto-superweapons); every report must show restriction 1 in the
#   game and in the logic (0 without it).
#   LAN_OBSERVER=1: a third viewer (127.0.0.3, "Watcher") joins and picks
#   "Observer" (--lan-auto-observer); the host waits for three humans
#   (--lan-auto-humans 3). The map needs a third seat for the observer to
#   join before it gives its seat up, e.g. "Tournament Island". The
#   observer's report must match the host's CRCs, slots and decided frame,
#   and no report may show a command executed for the observer's slot.
#   LAN_SURRENDER_AT=frame: the joiner surrenders at that frame
#   (--lan-surrender-at), so the game ends in its defeat and the host's
#   victory.
#   LAN_DIRECT=1: both viewers send no broadcasts (--lan-no-broadcast) and
#   meet through Direct Connect (--lan-auto-direct): the host hosts there
#   and the joiner joins 127.0.0.1 by address.
#   LAN_NET_OVERLAY=1: both viewers show the in-game network panel (F11,
#   OXIDE_HOUR_NET_OVERLAY); LAN_NET_OVERLAY_SHOT=frame also saves each
#   side's window with the panel to $OUT/<tag>-net-overlay.png at that frame
#   (OXIDE_HOUR_NET_OVERLAY_SHOT).
#   LAN_SAVED=1: keep each side's config dir from the previous run into the
#   same outdir and pass no --lan-auto-ai, --lan-auto-cash or
#   --lan-auto-superweapons: the host's Network.ini (last game's computer
#   slots, cash and superweapon limit) must bring them back. LAN_AI,
#   LAN_CASH and LAN_SUPERWEAPONS then only name what the reports must show.
#
#   LAN_OBSERVER=1 LAN_CASH=50000 LAN_SUPERWEAPONS=1 \
#     tools/lan_two_viewers.sh target/lan-obs 6000 "Tournament Island"
#
#   LAN_JOINERS=n (default 1): n joiners, join and join2 to join<n>, on
#   127.0.0.2 to 127.0.0.<n+1> (the observer after them), each played by
#   LAN_BOT_JOIN's bot; the host waits for all of them, and every joiner's
#   CRCs must match the host's. The map needs a seat for each.
#
#   LAN_UI_DUMP=1: each side writes its interface state to $OUT/<tag>.ui
#   (OXIDE_HOUR_UI_DUMP; LAN_UI_DUMP_EVERY frames apart, default 30), for
#   tools/lan_ui_compare.sh.
#
#   OXIDE_HOUR_LAN_PERTURB=slot:frame (passed through): that slot's logic
#   draws an extra random number at that frame, a deliberate desync. The
#   enhanced profile recovers it from the host's state, and each report
#   then holds "resynced_at <frame>": CRC frames are compared only after the
#   last such frame of any report (a mismatch after it still fails). A
#   desync never recovered leaves "desync <frame>" (and "resync_failed")
#   and fails; OXIDE_HOUR_LAN_FAIL_RESTORE=slot makes that slot's restore
#   fail, to prove it:
#
#   OXIDE_HOUR_LAN_PERTURB=1:900 tools/lan_two_viewers.sh target/lan-resync 2500
#
# Each side keeps its Options.ini and rejoin record in its own config dir,
# $OUT/config-host and $OUT/config-join (OXIDE_HOUR_CONFIG_DIR).
set -u
cd "$(dirname "$0")/.."
OUT=${1:-$PWD/target/lan-two-viewers}; FRAMES=${2:-30000}; MAP=${3:-Tournament Desert}
mkdir -p "$OUT" target/tmp
OUT=$(cd "$OUT" && pwd)
: "${OXIDE_HOUR_INSTALL:?set OXIDE_HOUR_INSTALL to the Zero Hour installation}"
export OXIDE_HOUR_BASE_INSTALL=${OXIDE_HOUR_BASE_INSTALL:-$OXIDE_HOUR_INSTALL/ZH_Generals}
if [ -n "${OXIDE_HOUR_TOOLCHAIN:-}" ]; then
  export CARGO_HOME=$OXIDE_HOUR_TOOLCHAIN/cargo RUSTUP_HOME=$OXIDE_HOUR_TOOLCHAIN/rustup
  export PATH=$OXIDE_HOUR_TOOLCHAIN/cargo/bin:$PATH
fi
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-$PWD/target/lan-viewers} TMPDIR=${TMPDIR:-$PWD/target/tmp}
SPEED=${LAN_SPEED:-4}; TIMEOUT=${LAN_TIMEOUT:-1800}
AI=${LAN_AI:-none}; CHAT=${LAN_CHAT:-gl hf}
KILL_AT=${LAN_KILL_JOIN_AT:-}; RETAIL=${LAN_RETAIL:-0}
CASH=${LAN_CASH:-}; SUPERWEAPONS=${LAN_SUPERWEAPONS:-0}; OBSERVER=${LAN_OBSERVER:-0}
SURRENDER_AT=${LAN_SURRENDER_AT:-}; DIRECT=${LAN_DIRECT:-0}
NET_OVERLAY=${LAN_NET_OVERLAY:-0}; NET_OVERLAY_SHOT=${LAN_NET_OVERLAY_SHOT:-}
JOINERS=${LAN_JOINERS:-1}
EXTRA_JOINERS=()
for ((k = 2; k <= JOINERS; k++)); do EXTRA_JOINERS+=("join$k"); done
ROLES=(host join "${EXTRA_JOINERS[@]}"); [ "$OBSERVER" != 0 ] && ROLES+=(obs)
HUMANS=$((1 + JOINERS)); [ "$OBSERVER" != 0 ] && HUMANS=$((HUMANS + 1))
if [ -n "$KILL_AT" ] && [ "$RETAIL" != 0 ]; then
  echo "LAN_KILL_JOIN_AT needs the enhanced profile (rejoin); unset LAN_RETAIL"; exit 1
fi
BIN=${LAN_VIEWER_BIN:-}
if [ -z "$BIN" ]; then
  cargo build --release -p oxide-hour-viewer > "$OUT/build.log" 2>&1 || { echo "BUILD FAILED (see $OUT/build.log)"; exit 1; }
  BIN=$CARGO_TARGET_DIR/release/oxide-hour-viewer
fi
rm -f "$OUT/host.report" "$OUT/join.report" "$OUT/obs.report" "$OUT/join-killed.log"
SAVED=${LAN_SAVED:-0}
[ "$SAVED" = 0 ] && rm -rf "$OUT/config-host" "$OUT/config-join" "$OUT/config-obs"
mkdir -p "$OUT/config-host" "$OUT/config-join" "$OUT/config-obs"
for r in "${EXTRA_JOINERS[@]}"; do
  rm -f "$OUT/$r.report"
  [ "$SAVED" = 0 ] && rm -rf "$OUT/config-$r"
  mkdir -p "$OUT/config-$r"
done

# Leftovers of an earlier run hold the lobby's and the game's ports.
pkill -f -- '--lan-auto (host|join|rejoin)' 2>/dev/null; sleep 0.5

WRAP=()
if [ "${LAN_HEADLESS:-1}" != 0 ] && command -v cage > /dev/null; then
  # A compositor with no outputs on screen: nothing shows on the desktop.
  WRAP=(env WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER_ALLOW_SOFTWARE=1 cage --)
fi
run() { # tag (host or join) auto-role ip name bot-level [more flags]
  local tag=$1 role=$2 ip=$3 name=$4 level=$5; shift 5
  local bot=(--lan-auto-bot "$level"); [ "$level" = none ] && bot=()
  local extra=("$@")
  [ "$CHAT" != none ] && extra+=(--lan-auto-chat "$CHAT")
  if [ "$SAVED" = 0 ]; then
    [ "$tag" = host ] && [ "$AI" != none ] && extra+=(--lan-auto-ai "$AI")
    [ "$tag" = host ] && [ -n "$CASH" ] && extra+=(--lan-auto-cash "$CASH")
    [ "$tag" = host ] && [ "$SUPERWEAPONS" != 0 ] && extra+=(--lan-auto-superweapons)
  fi
  [ "$tag" = host ] && [ "$HUMANS" -gt 2 ] && extra+=(--lan-auto-humans "$HUMANS")
  [ "$tag" = obs ] && extra+=(--lan-auto-observer)
  [ "$RETAIL" != 0 ] && extra+=(--lan-retail)
  [ "$tag" = join ] && [ -n "$SURRENDER_AT" ] && extra+=(--lan-surrender-at "$SURRENDER_AT")
  if [ "$DIRECT" != 0 ]; then
    extra+=(--lan-no-broadcast --lan-auto-direct)
    [ "$tag" != host ] && extra+=(127.0.0.1)
  fi
  local overlay=()
  [ "$NET_OVERLAY" != 0 ] && overlay+=(OXIDE_HOUR_NET_OVERLAY=1)
  [ -n "$NET_OVERLAY_SHOT" ] && overlay+=("OXIDE_HOUR_NET_OVERLAY_SHOT=$NET_OVERLAY_SHOT:$OUT/$tag-net-overlay.png")
  [ "${LAN_UI_DUMP:-0}" != 0 ] && overlay+=("OXIDE_HOUR_UI_DUMP=$OUT/$tag.ui" "OXIDE_HOUR_UI_DUMP_EVERY=${LAN_UI_DUMP_EVERY:-30}")
  env "${overlay[@]}" OXIDE_HOUR_CONFIG_DIR="$OUT/config-$tag" \
  timeout -k 10 "$TIMEOUT" "${WRAP[@]}" "$BIN" play --no-audio --no-music \
    --lan-loopback --lan-ip "$ip" --lan-name "$name" --lan-window 640x400 \
    --lan-auto "$role" "${bot[@]}" "${extra[@]}" --lan-auto-map "$MAP" \
    --lan-max-frames "$FRAMES" --lan-speed "$SPEED" --lan-report "$OUT/$tag.report" \
    > "$OUT/$tag.log" 2>&1
}
start=$(date +%s)
run host host 127.0.0.1 Host "${LAN_BOT_HOST:-0}" & HOST=$!
sleep 2
OBS=; EXTRA_PIDS=()
trap 'kill $HOST $JOIN $OBS "${EXTRA_PIDS[@]}" 2>/dev/null; pkill -f -- "--lan-auto (host|join|rejoin)" 2>/dev/null' EXIT
if [ -n "$KILL_AT" ]; then
  run join join 127.0.0.2 Joiner "${LAN_BOT_JOIN:-none}" --lan-auto-hang-at "$KILL_AT" & JOIN=$!
  # The joiner says when it froze; it dies there, as a crash.
  until grep -q 'lan-auto: hanging at frame' "$OUT/join.log" 2>/dev/null; do
    if ! kill -0 $JOIN 2>/dev/null; then echo "THE JOINER ENDED BEFORE FRAME $KILL_AT"; exit 1; fi
    sleep 0.2
  done
  pkill -KILL -f -- '--lan-auto join' 2>/dev/null
  wait $JOIN 2>/dev/null
  mv "$OUT/join.log" "$OUT/join-killed.log"
  echo "joiner killed at $(grep -o 'hanging at frame [0-9]*' "$OUT/join-killed.log"), $(( $(date +%s) - start ))s in"
  [ -s "$OUT/config-join/LanRejoin.txt" ] || { echo "THE DEAD JOINER LEFT NO REJOIN RECORD"; exit 1; }
  sleep "${LAN_REJOIN_DELAY:-2}"
  run join rejoin 127.0.0.2 Joiner "${LAN_BOT_JOIN:-none}" & JOIN=$!
else
  run join join 127.0.0.2 Joiner "${LAN_BOT_JOIN:-none}" & JOIN=$!
fi
for ((k = 2; k <= JOINERS; k++)); do
  # Each joiner after the one before, so they take the slots in order.
  sleep 2
  run "join$k" join "127.0.0.$((k + 1))" "Joiner$k" "${LAN_BOT_JOIN:-none}" & EXTRA_PIDS+=($!)
done
if [ "$OBSERVER" != 0 ]; then
  # The observer joins after the joiners, so they keep their slots.
  sleep 2
  run obs join "127.0.0.$((JOINERS + 2))" Watcher none & OBS=$!
fi
wait $HOST; HS=$?; wait $JOIN; JS=$?
for pid in "${EXTRA_PIDS[@]}"; do wait "$pid"; JS="$JS,$?"; done
OS=; [ -n "$OBS" ] && { wait $OBS; OS=", observer exit $?"; }
echo "host exit $HS, join exit $JS$OS, $(( $(date +%s) - start ))s wall"

fail=0
for r in "${ROLES[@]}"; do
  if [ ! -s "$OUT/$r.report" ]; then echo "$r: NO REPORT (see $OUT/$r.log)"; fail=1; continue; fi
  echo "$r: $(grep -E '^(slots|outcome|decided_frame|frames_run|wall_secs|desync|crc_checks|stop)' "$OUT/$r.report" | tr '\n' ' ')"
  grep -q '^desync none' "$OUT/$r.report" || { echo "$r: DESYNC"; fail=1; }
  grep -q '^stop ' "$OUT/$r.report" && { echo "$r: THE LOGIC STOPPED"; fail=1; }
  grep -q '^resync_failed ' "$OUT/$r.report" && { echo "$r: A RESYNC FAILED: $(grep '^resync_failed' "$OUT/$r.report" | tr '\n' ' ')"; fail=1; }
  grep -qE '^outcome (victory|defeat|draw|frame-cap|observed)' "$OUT/$r.report" || { echo "$r: THE GAME DID NOT END"; fail=1; }
  # A normal end deletes the rejoin record.
  [ -e "$OUT/config-$r/LanRejoin.txt" ] && { echo "$r: THE REJOIN RECORD WAS LEFT BEHIND"; fail=1; }
done
# The profile both played: enhanced between two port viewers, retail with
# LAN_RETAIL.
want_profile=Enhanced; [ "$RETAIL" != 0 ] && want_profile=Retail
for r in "${ROLES[@]}"; do
  [ -s "$OUT/$r.report" ] || continue
  grep -q "^net_profile $want_profile\$" "$OUT/$r.report" \
    || { echo "$r: NOT THE $want_profile PROFILE: $(grep '^net_profile' "$OUT/$r.report")"; fail=1; }
done
if [ -n "$KILL_AT" ]; then
  grep -q 'RejoinedGame' "$OUT/join.report" || { echo "join: NO RejoinedGame EVENT"; fail=1; }
  grep -q 'PlayerRejoined' "$OUT/host.report" || { echo "host: NO PlayerRejoined EVENT"; fail=1; }
  if [ "${LAN_REJOIN_DELAY:-2}" -gt 5 ]; then
    grep -q 'DisconnectScreenOn' "$OUT/host.report" || { echo "host: NO DisconnectScreenOn EVENT"; fail=1; }
  fi
  echo "rejoin: $(grep -h '^net_event' "$OUT/host.report" "$OUT/join.report" | tr '\n' ';')"
fi
[ $fail = 0 ] || { echo "LAN TWO VIEWERS FAILED"; exit 1; }

# The CRC frames both ran must carry the same CRCs, after the last desync
# recovery if there was one: before it the logic had diverged (the CRC at the
# barrier frame itself is the pre-restore one).
resynced=$(for r in "${ROLES[@]}"; do sed -n 's/^resynced_at //p' "$OUT/$r.report"; done | sort -n | tail -1)
after=${resynced:--1}
crcs() { grep '^crc ' "$1" | awk -v a="$after" '$2 > a' | sort; }
crcs "$OUT/host.report" > "$OUT/host.crcs"
crcs "$OUT/join.report" > "$OUT/join.crcs"
comm -12 <(awk '{print $2}' "$OUT/host.crcs" | sort) <(awk '{print $2}' "$OUT/join.crcs" | sort) | sort -n > "$OUT/common.frames"
common=$(wc -l < "$OUT/common.frames"); last=$(tail -1 "$OUT/common.frames")
join -1 2 -2 2 <(sort -k2,2 "$OUT/host.crcs") <(sort -k2,2 "$OUT/join.crcs") | awk '$3 != $5 {print "CRC MISMATCH at frame " $1 ": " $3 " vs " $5; bad=1} END {exit bad}' || fail=1
[ "$common" -gt 0 ] || { echo "NO COMMON CRC FRAMES"; fail=1; }
for r in "${EXTRA_JOINERS[@]}"; do
  crcs "$OUT/$r.report" > "$OUT/$r.crcs"
  join -1 2 -2 2 <(sort -k2,2 "$OUT/host.crcs") <(sort -k2,2 "$OUT/$r.crcs") > "$OUT/$r.common"
  awk -v r="$r" '$3 != $5 {print r " CRC MISMATCH at frame " $1 ": " $3 " vs " $5; bad=1} END {exit bad}' "$OUT/$r.common" || fail=1
  [ -s "$OUT/$r.common" ] || { echo "$r: NO CRC FRAMES IN COMMON WITH THE HOST"; fail=1; }
done
ho=$(sed -n 's/^outcome //p' "$OUT/host.report"); jo=$(sed -n 's/^outcome //p' "$OUT/join.report")
hd=$(sed -n 's/^decided_frame //p' "$OUT/host.report"); jd=$(sed -n 's/^decided_frame //p' "$OUT/join.report")
case "$ho/$jo" in
  victory/defeat|defeat/victory|draw/draw|frame-cap/frame-cap) ;;
  *) echo "OUTCOMES DISAGREE: host $ho, join $jo"; fail=1 ;;
esac
[ "$hd" = "$jd" ] || { echo "DECIDED ON DIFFERENT FRAMES: $hd vs $jd"; fail=1; }
hs=$(sed -n 's/^slots //p' "$OUT/host.report")

# The observer: every CRC frame it shares with the host matches, it saw
# the game decided on the same frame (or capped with the others), and no
# report shows a command executed for its slot.
obs_note=; oslot=x
if [ "$OBSERVER" != 0 ]; then
  crcs "$OUT/obs.report" > "$OUT/obs.crcs"
  join -1 2 -2 2 <(sort -k2,2 "$OUT/host.crcs") <(sort -k2,2 "$OUT/obs.crcs") | awk '$3 != $5 {print "OBSERVER CRC MISMATCH at frame " $1 ": " $3 " vs " $5; bad=1} END {exit bad}' || fail=1
  ocommon=$(join -1 2 -2 2 <(sort -k2,2 "$OUT/host.crcs") <(sort -k2,2 "$OUT/obs.crcs") | wc -l)
  [ "$ocommon" -gt 0 ] || { echo "NO CRC FRAMES COMMON TO HOST AND OBSERVER"; fail=1; }
  grep -q '^observer true' "$OUT/obs.report" || { echo "obs: NOT AN OBSERVER"; fail=1; }
  oo=$(sed -n 's/^outcome //p' "$OUT/obs.report"); od=$(sed -n 's/^decided_frame //p' "$OUT/obs.report")
  case "$ho/$oo" in
    frame-cap/frame-cap|victory/observed|defeat/observed|draw/observed) ;;
    *) echo "OBSERVER OUTCOME DISAGREES: host $ho, observer $oo"; fail=1 ;;
  esac
  [ "$od" = "$hd" ] || { echo "OBSERVER DECIDED ON ANOTHER FRAME: $od vs $hd"; fail=1; }
  oslot=$(sed -n 's/^slot //p' "$OUT/obs.report")
  for r in "${ROLES[@]}"; do
    n=$(sed -n 's/^slot_commands //p' "$OUT/$r.report" | tr ' ' '\n' | sed -n "s/^$oslot://p")
    [ "$n" = 0 ] || { echo "$r: THE OBSERVER'S SLOT $oslot EXECUTED ${n:-unknown} COMMANDS"; fail=1; }
  done
  os=$(sed -n 's/^slots //p' "$OUT/obs.report")
  [ "$os" = "$hs" ] || { echo "SLOTS DIFFER: host $hs, observer $os"; fail=1; }
  obs_note="; observer in slot $oslot matched $ocommon CRC frames ($oo)"
fi

# The host's game settings reached every game and its logic.
want_sr=0; [ "$SUPERWEAPONS" != 0 ] && want_sr=1
for r in "${ROLES[@]}"; do
  if [ -n "$CASH" ]; then
    grep -q "^starting_cash $CASH\$" "$OUT/$r.report" || { echo "$r: NOT THE STARTING CASH $CASH: $(grep '^starting_cash' "$OUT/$r.report")"; fail=1; }
    # Each player's money on the first frame (an observer's aside).
    sed -n 's/^start_money //p' "$OUT/$r.report" | tr ' ' '\n' | grep -v "^$oslot:" \
      | awk -F: -v c="$CASH" '$2 != c {bad=1} END {exit bad}' \
      || { echo "$r: A PLAYER STARTED WITHOUT $CASH: $(grep '^start_money' "$OUT/$r.report")"; fail=1; }
  fi
  grep -q "^superweapon_restriction $want_sr\$" "$OUT/$r.report" || { echo "$r: NOT SUPERWEAPON RESTRICTION $want_sr"; fail=1; }
  grep -q "^logic_superweapon_restriction $want_sr\$" "$OUT/$r.report" || { echo "$r: THE LOGIC'S RESTRICTION IS NOT $want_sr"; fail=1; }
done
settings_note="; superweapon restriction $want_sr"
[ -n "$CASH" ] && settings_note="$settings_note; cash $CASH"

# Both started the same slots, with the computer when one was asked for.
js=$(sed -n 's/^slots //p' "$OUT/join.report")
[ "$hs" = "$js" ] || { echo "SLOTS DIFFER: host $hs, join $js"; fail=1; }
case "$AI" in
  easy) want=EasyAi ;; medium) want=MedAi ;; hard) want=BrutalAi ;; *) want= ;;
esac
if [ -n "$want" ]; then
  echo "$hs" | grep -q ":$want" || { echo "NO $want SLOT: $hs"; fail=1; }
fi

# Each side's lobby and in-game chat line reached the other.
name_of() { [ "$1" = host ] && echo Host || echo Joiner; }
if [ "$CHAT" != none ]; then
  pairs=("host join" "join host")
  # The rejoined joiner is a new process: the host's lines reached the dead
  # one.
  [ -n "$KILL_AT" ] && pairs=("host join")
  for pair in "${pairs[@]}"; do
    read -r to from <<< "$pair"
    grep -qF "lobby_chat [$(name_of "$from")] $CHAT ($from)" "$OUT/$to.report" \
      || { echo "$to DID NOT GET $from'S LOBBY CHAT"; fail=1; }
    grep -qF "game_chat [$(name_of "$from")] $CHAT ($from) in game" "$OUT/$to.report" \
      || { echo "$to DID NOT GET $from'S IN-GAME CHAT"; fail=1; }
  done
fi
[ $fail = 0 ] || { echo "LAN TWO VIEWERS FAILED"; exit 1; }
rejoined=; [ -n "$KILL_AT" ] && rejoined="; joiner killed at $KILL_AT and rejoined"
resync_note=; [ -n "$resynced" ] && resync_note="; resynced (last at frame $resynced, CRCs compared after it)"
echo "LAN TWO VIEWERS OK: host $ho, join $jo at frame $hd; $common common CRC frames match (last $last); slots $hs; profile $want_profile$rejoined$settings_note$obs_note$resync_note"
