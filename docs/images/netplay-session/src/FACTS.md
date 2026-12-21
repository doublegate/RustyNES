# Fact sheet: rollback and spectate in RustyNES netplay (the only text for agy)

Every label in the picture must come from this sheet, word for word or
shortened without changing meaning. Nothing else may be stated. No other
numbers, names, products or claims.

## Title block

- PROJECT: RustyNES
- TITLE: Netplay: rollback and edge spectating
- VERSION: v3.8.0 "Slipstream"
- DATE: 2026-12-20
- DRAWING NO: RNE-NET-001
- LICENSE: GPL-3.0-only

## Session facts (crates/rustynes-netplay)

- Netplay protocol 10, Sync magic "RN10"
- Emulation epoch 14: a peer of another epoch is refused with a reason
- 2 to 4 players (MAX_PLAYERS = 4)
- Transport: UDP on desktop and mobile, WebRTC data channels in the browser
- Every native datagram after the handshake is sealed with a per-session key (protocol 9 and later)
- Defaults: input delay 2 frames, rollback window 8 frames, a checksum every 30 frames
- Each frame entry in the rollback window: a full core snapshot (about 256 KiB) and a gameplay digest
- Determinism: same seed + ROM + inputs = bit-identical frames on every peer

## Panel A: two peers (Peer A and Peer B)

- Each peer: local input -> RollbackSession -> the emulator core
- Peers send each other their inputs every frame; un-acknowledged inputs are resent
- Prediction: a remote input not yet received is predicted
- Misprediction: a real input contradicts a prediction used at frame m
- Rollback: restore the snapshot of frame m, re-run frames m to the present, re-predicting
- Confirmation: a frame is confirmed once every player's real input for it is known; confirming re-runs nothing
- Stall: a peer too far ahead of the confirmed frame runs no frame that tick
- Timeline labels: "confirmed", "predicted", "frame m", "present"

## Panel B: edge spectating (v3.7.0, protocol 10)

- The host's EdgePublisher sends confirmed inputs only: never a frame, a sample or a state
- First message: Sync = identity (ROM, configuration, emulation epoch), 89 bytes
- Then ConfirmedInputs (tag 10) in batches of 8 frames; the relay accepts up to 64 frames per batch
- The relay: hosted service route /spectate/<match>, one Durable Object per match
- The relay keeps the log and appends a batch only if it continues the log
- Up to 200 viewers per match
- A viewer (EdgeSpectator) gets the identity, then the whole log from frame 0, then the live feed
- The viewer runs its own core from power-on; it predicts nothing and never rolls back
- Viewer: seek and rewind using a keyframe every 300 frames
