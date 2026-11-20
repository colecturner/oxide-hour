# LAN and networking

Lockstep LAN play: the retail protocol, the port's Enhanced profile, rejoin
and disconnects.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

### Note 358

The Enhanced LAN profile changes timing only, never the command stream.
Between peers that all advertise it (retail peers keep the retail
profile unchanged), Enhanced:
- shows the disconnect screen after 2.5 s instead of 5 s and exchanges
  frame data 3 s into it instead of 15 s;
- relays a survivor's unconfirmed commands through a rejoined packet
  router (`finish_rejoin`, as `disconnectPlayer` does when the router
  leaves; note 468 has the rejoiner load a snapshot);
- acks a straight copy to its sender;
- takes its run-ahead from the third-largest per-second clean round
  trip over 10 s, timed end to end over the relayed path, plus a jitter
  margin capped at 100 ms.
Stall-spanning round trips, the first 90 frames and outages are left
out. The router raises the run-ahead at once and lowers it by one frame
per update. All changes go through synchronised RunAhead/frame data, so
lockstep order and CRCs are untouched: the 32-row soak matrix (2-8
peers, lan/vpn/bad links, kills, hiccups, ShockWave) has 0 desyncs.
Retail (`ConnectionManager::updateRunAhead`) sums the two largest link
latencies and counts stalls as latency, which drove run-ahead to 64 on
a one-second hiccup.

### Note 361

The Enhanced pacer slows only the peer that is ahead. Retail's
`timeForNewFrame` runs 10 % slower while the arrival cushion is under
`NetworkRunAheadSlack` percent of the run-ahead (unchanged for the
Retail profile). Enhanced slowed smoothly while the cushion was under
half the run-ahead, which on a link every peer shares slowed all of
them alike on about a quarter of the frames. It now learns the
lateness (`run_ahead - 1 - cushion`) the network gives, the 90th
percentile of the last 900 frames, and slows only by the lateness
beyond it less a frame (or by the lack of a cushion under 2 frames).
Local timing only: the soak matrix has 0 desyncs; vpn rows slow on
0.5-2.6 % of frames instead of 16-28 % and run at 29.4-30 fps
instead of 28.2-28.9.

### Note 362

An Enhanced graceful exit on a CRC frame sends that frame's CRC first.
`Network::processCommand` starts a local leave at once (`MSG_CLEAR_GAME_DATA`,
GeneralsMD Network.cpp:544-557). The leaver stays connected to its
execution frame E, leaves on E + 1, and sends nothing more:
`GetCommandsFromCommandList` sends only while `INGAME`, :468-486. So the
CRCs its logic computes on the way never go out. The others send their
CRC of a frame C on C + 1's update, to execute on
max(C + 1 + runAhead, m_lastExecutionFrame). An exit on a CRC frame's
own update (before the logic runs it, as the quit menu's click is) with
a run-ahead drop of one puts that on E. Every survivor then finds the
leaver's CRC missing, "Not enough CRCs!" (ea-GameLogic.cpp:2568), and
reports a CRC mismatch. lan_leave's Retail case failed 2 in 17 runs
this way (frames 944 and 929, CRC of 900). The Retail profile keeps
retail's behaviour. Enhanced holds the leave until the update after the
CRC frame whenever the others' CRC of it could execute by E, sending
only its CRCs meanwhile: 60/60 runs clean. Tests
`network::tests::an_enhanced_exit_on_a_crc_frame_sends_that_crc_first`,
`a_retail_exit_on_a_crc_frame_never_sends_that_crc`.

### Note 363

An Enhanced quitter's missing CRC on its last frame is excused.
`GameLogic::processCommandList` reports fewer CRCs than connected
players as a mismatch ("Not enough CRCs!", ea-GameLogic.cpp:2568).
The disconnect screen's Enhanced quit counts through its execution
frame E, the last it names in its `DisconnectPlayer`, so the survivors
run its last orders. But it never sends the CRC of a frame its logic
has not run, and after a run-ahead drop the others' CRC of that frame
executes on E. For example, held on 900 at run-ahead 44, a drop to 43
gives `max(901 + 43, 944) = 944`. Unlike the graceful exit
(note 362), the quit cannot wait for that CRC, because it comes while
the game waits on the frame. Under Enhanced the network names the
quitters whose last frame is at or before the frame being checked
(`Network::crc_excused_slots`). The logic excuses a shortfall only when
every connected slot without a CRC is one of them. Any other missing
CRC, and any two different values, are still a mismatch. A killed or
cut-off peer has no such gap: it counts only on frames whose counts it
sent, and those hold its CRC. Retail excuses none. Tests
`dispatch::misc::tests::a_quitters_missing_crc_is_excused`,
`a_missing_crc_from_a_player_not_leaving_is_a_mismatch`,
`network::tests::a_quitters_missing_crc_is_excused_from_its_last_frame`.

### Note 369

Enhanced run-ahead rounds each second and starts at 8. The router
decides once a second (retail: every NetworkRunAheadMetricsTime, 5 s)
and sends RunAhead only when its decision changes. Every peer of an
Enhanced game starts at a run-ahead of 8 instead of 30, so a LAN game's
first commands take 300 ms instead of a second; until it has timed a
frame the router only raises it, from its links' ack round trips since
the game's first round. A rise of two frames or more goes out at once,
a one-frame rise or any fall only after three rounds, a frame a round;
no round runs while the game stands still. The pacer measures the
frames scheduled before a rise against the old run-ahead. Local timing
and RunAhead commands only: the soak matrix has 0 desyncs; Retail is
unchanged.

### Note 371

Enhanced survivors resend to a rejoined packet router. When the packet
router dies and rejoins, retail only resends pending commands on the
survivor that serves the rejoin, and the rejoined router, resuming at
that survivor's frame, drops another survivor's resent command for the
frame it is still on as stale; both wait for the disconnect screen's
frame exchange (about 5.6 s, sometimes 9 s). Under Enhanced the rejoined
router sends PacketRouterAck to every peer every 250 ms for 2 s, so each
survivor runs processPacketRouterAck and resends (the ack no longer turns
the disconnect screen on while it is off), and a synchronised command
below the logic frame, still never taken locally, is relayed on to the
rest of its relay mask. The vpn router-kill sweep (8 seeds, two rounds)
goes from 4/8 runs with a wait of 5 s or more to 0/8; the soak matrix has
0 desyncs. Retail is unchanged.
(Note 468 replaces the rejoiner's replay from frame 0 with a snapshot.)

### Note 377

The Enhanced run-ahead floor is 3 frames, and a short round trip's
allowance shrinks with it.
Enhanced covered the measured crossing (half the router's figure:
the relayed frame-info round trip) plus two 16-ms send intervals
and two frames, from a floor of 6, so a LAN game ran at 6 frames
(230 ms per command). The measured round trip already holds both
ends' send intervals, so the allowance is now the smaller of that
and three quarters of the crossing again (at least a frame), from a
floor of 3; from a crossing of about 132 ms nothing changes. Two
frames left a loopback LAN of two waiting every few seconds. The
pacer's urgent cushion is at most a third of the run-ahead, so at
3-5 frames a command one frame early no longer slows the clock.
Local timing and RunAhead commands only: the soak matrix has 0
desyncs; LAN commands take 130 ms with two players and 165-220 ms
with three to eight instead of 230; Retail is unchanged.

### Note 390

An Enhanced packet router passes a quit on (port addition, Enhanced
only).
Retail's quitting player sends its DisconnectPlayer straight to
each player, and the router drops it. Under the Enhanced profile a
player the quitter cannot reach directly would wait on the
quitter's frames for ever, so the Enhanced router passes the
quitter's own DisconnectPlayer on to every other live player. A
second copy changes nothing; commands, CRCs and order are
unchanged.

### Note 391

The Enhanced mesh, opt-in (port addition, Enhanced only, CAP_MESH).
Not in retail, and off by default. When it is turned on, every
human advertised CAP_MESH and there are three or four of them, each
player sends its synchronised commands straight to every other
player and to the packet router, not through the router alone.
Frame completion counts each sender's commands against its own
FrameInfo, and a copy arriving twice is dropped by (player, id), so
the path never changes the command stream or CRCs. A direct copy
owed to a player stays queued until an ack naming that player
arrives, either straight or passed on by the router (the router
sends the sender an AckStage1 naming the player who acked its
relayed copy). An overdue copy also goes once through the router to
the overdue players, again after twice and four times the wait, up
to a second. A pair with no direct ack for max(500 ms, four hedge
waits) is routed through the router's own copy, with a direct probe
each second, until a direct ack returns. The mesh times its
run-ahead from direct copies that were not resent on their timeout
or hedged, and adds a frame. That run-ahead covers one hop, so it
is 6-7 frames shorter than the star's on a lossy link, and the
link's dropouts then stall it more: on the soak's `bad` link four
players stalled 4.2 s against 1.2 s in 9000 frames. This is why it
is off by default. Over a VPN it is better: p95 command latency 400
to 430 ms against about 530 ms.

### Note 468

A rejoining player loads the survivor's snapshot. Retail has no
mid-game rejoin: it drops a player whose process died. The port's
rejoin (Enhanced profile, `CAP_REJOIN`) used to re-simulate every
frame from 0 from the survivor's command log while every other
player waited, and that took longer the longer the game ran. Rejoin
protocol version 2 (`crates/net/src/rejoin.rs`) sends a snapshot
instead:
- The survivor that answers the request captures its logic at the
  frozen rejoin frame with the save code (the SAV1/SAV2 xfer that
  `replay --save-at` and `--resume-from` use). It offers the
  snapshot with its length, FNV-1a hash and logic CRC, then sends it
  in 64 KiB chunks on the rejoin TCP connection.
- The survivor never blocks on the transfer. It queues a few chunks
  ahead of the socket and tops the queue up on each poll, so its
  game loop keeps servicing lockstep and the disconnect screen.
  TCP's window is the flow control and its retransmission the loss
  recovery.
- The rejoiner checks the length and hash, loads the snapshot, and
  compares its logic CRC with the survivor's before it plays on.
- The CRCs the dead process had in flight are sent with the
  survivor's values, which a game in sync shares, at the execution
  frames the survivor lists.
- If a check fails, the rejoiner starts the game again and
  re-simulates from the log, as version 1 did.
- If the survivor drops mid-transfer (the connection breaks, or no
  byte comes for 20 s), the rejoiner asks the next human.
- A request of another protocol version gets `Deny(Version)`, written
  in that version's header.
Lockstep, the command stream and the rejoin point are unchanged; only
how the rejoiner reaches that frame's state is new. The others now
wait for the relaunch, the capture (11-15 ms), the transfer and the
load (20-30 ms each, 4.6-6.9 MB). In the soak, with its 3 s relaunch,
the longest stall fell:
- from 8.9 s to 3.0 s for 4 peers at frame 18000;
- from 46 s (or a watchdog hang) to 2.8 s for ShockWave on the bad
  link;
- from 27 s to 3.1 s for 8 peers at frame 20000.
The link simulator impairs only the UDP game traffic, so the soak's
lossy and VPN rows test the lockstep around the transfer, not the
transfer itself. Unit tests cover a 24 MB stream to a slow reader
with no poll blocking, a survivor that drops or stalls
mid-transfer, broken chunk streams, and the CRC check with its
fallback. Opt-in test `lan_rejoin` covers the snapshot, replay and
fallback paths with the real logic.
See also notes 476, 482 and 483 (rejoin hold, agreed point, compression)
and note 488 (the choice between snapshot and log).

### Note 476

A survivor holds a rejoin until it is stuck on the dead process.
The survivor that serves a rejoin forgets what the dead process
sent for its next frame and later, and the new process supplies
those frames. When that survivor routes the dead process's
commands, it may be stuck on another player while it already holds,
and has relayed to the others, the dead process's counts for those
frames. The others then run them with the dead process's commands
while the server and the rejoiner run the new process's. That is a
desync, or a stall that never ends, and on a loaded machine or
lossy link it is common. The survivor now holds the request
(`Network::rejoin_pending`) until it holds no count of the dead
slot for its next frame: usually at once, at most 3 s in the
harness. It refuses the request after 45 s; the rejoiner waits 60
s. The snapshot and replay paths both start from that point.
- A rejoined process sends nothing for frames before its rejoin
  point when a player behind asks (`FrameResendRequest`, or the
  disconnect screen's frame exchange). Before, it sent empty frame
  data the asker would run.
- The rejoiner gives up a snapshot transfer for the log when the
  measured rate says re-simulating at 500 frames/s would be sooner.
- After a stalled transfer, the rejoiner goes round the survivors a
  second time.
Port-only behaviour (retail has no rejoin).

### Note 482

The survivors agree the rejoin point.
A dead packet router (or, in the mesh, any dead peer) sent its own
commands to each survivor directly, so the survivors hold different
amounts of them, and one may already have run a frame past the
serving survivor's next frame with them. The point was the server's
next frame, so the rejoiner ran its own commands for frames the
others ran with the dead process's: a desync, in 9 of 60 router-
death rejoins in the fake-clock harness without load and 34 of 60
with it. The server now agrees the point first (`rejoin_cut`). It
holds its game at its next frame and probes each other survivor;
each holds at its own next frame and answers with it. The point is
the latest frame answered. Some survivor has run every frame before
it, so the disconnect screen's frame exchange brings those frames
to the rest, and nobody has run the point itself. The server sends
the point; each survivor forgets what the dead process sent for it
and later, plays on, and acks. The server serves the rejoin once it
reaches the point. The packets are unacknowledged datagrams on the
game socket, outside retail's command stream (0xFF 'I' 'D' 'C',
version 1), resent every 200 ms until answered. A request the
server gives up releases the others; a hold whose point never comes
lifts after 60 s. Harness: 0 of 60 in every sweep. Port-only
behaviour.

### Note 483

Rejoin snapshots go compressed (protocol v3).
A 3.5-7 MB snapshot took 30-55 s at 1 Mbit/s and 110-190 s at 256
kbit/s, with every survivor waiting. The survivor now sends it as a
zlib stream from the port's own DEFLATE encoder
(`formats::deflate`; the existing decoder reads it): LZ77 over a 32
KiB window, dynamic Huffman blocks. A 3.6 MB state sends as 0.17
MB, about 20 times smaller, packed in under 30 ms. The offer names
the encoding and the state's length; the hash and the logic CRC are
checked on the decoded state, so the fallback to re-simulating is
unchanged. The rejoin protocol is version 3; another version is
refused as before. Port-only behaviour.

### Note 488

A rejoiner picks snapshot or log by measured times.
Port-only (rejoin is not in retail). Rejoin protocol 4: the accept
carries the survivor's logic time for the frames before the rejoin
point (`RejoinAccept::logic_ms`, summed around each
`update_network_frame`; a rejoiner that loads a snapshot takes the
survivor's value over). The snapshot arrives on a thread while the
rejoiner loads its map, its progress counted in bytes. Once the map
is loaded, `choose_rejoin_path` decides every 20 ms: load a snapshot
that is in; re-simulate from the log when that (the survivor's time
x 1.25) is under 0.25 s, or sooner than the rest of the transfer at
its rate since it began, or after 3 s with nothing received;
otherwise wait. Nothing is re-simulated before the choice. This
replaces LAN4's single judgment 2 s into the transfer against a fixed
500 frames/s, which kept early-game rejoins on slow links waiting on
a snapshot. A survivor that stops sending is still given up for the
next one. See also note 468.

### Note 491

A port host takes a retail joiner.
A join request without a capability block is a retail peer's: it
skips the build/content checksum deny (`check_crcs`, which retail
1.04 ships commented out) and counts as matched for the start
check, so a port host no longer refuses retail players with
RET_CRC_MISMATCH. Port joiners are still checked. Verified headless
against the retail oracle both ways (about 3,100 frames, 31/31 CRC
frames agreeing on both sides, no desync in retail's recording).

### Note 533

The port's LAN disconnect handling matches retail's `DisconnectManager`
(forkLAN15; tests added, no behaviour change).

- The screen comes up after `NetworkDisconnectTime` (5000 ms) stuck on a
  frame. A dead peer is removed `NetworkPlayerTimeoutTime` (60000 ms) after
  the screen is up, because `turnOnScreen` resets the timeouts. After
  `NetworkDisconnectScreenNotifyTime` (15000 ms) peers send each other their
  current frame. A vote removes a player at once when `getNumPlayers() - 1`
  votes are cast on the current frame.
- Measured with `lan-soak` (4 peers): a 12 s freeze raises the screen on the
  other peers about 5 s in and drops it when the peer resumes; a killed peer
  is removed on all survivors 60 s after the screen, and the game runs on.
  LANSOAK1's remark that a 12 s freeze never raised the screen misread the
  soak report's "disc" column, which is `NetMeasure::wait_disconnect` (time
  held by the disconnect manager), not the screen.
- Tests in `crates/net/tests/rejoin.rs`:
  `a_dead_peer_times_out_after_the_player_timeout_and_the_game_goes_on` and
  `a_vote_drops_a_dead_peer_before_its_timeout`. `lan-soak` reports
  `disconnect screen: up N time(s), X s` per peer and takes `--map`.
