# 53. A ghost is a second console, checked as it plays instead of refused by epoch

## Status

Accepted, 2026-12-18. v3.8.0, `T-GHOST-RACE`. Adds one exception to
[ADR 0045](0045-a-core-timing-epoch-guards-movies-and-netplay.md), which
otherwise stands unchanged. Its fallback for a game with no ghost map was replaced by
[ADR 0057](0057-an-unknown-player-is-not-drawn.md); how a map can be made without
writing one is [ADR 0058](0058-the-player-says-which-character-is-theirs.md).

## Context

A ghost is a recorded run shown beside the player's. Four questions had more
than one reasonable answer.

1. **What is a ghost allowed to touch?** The determinism contract promises that
   a run replays bit for bit. A feature that draws on the picture during a run
   must not weaken that.
2. **What happens to a personal best when the emulation changes?** ADR 0045
   refuses a movie from another emulation epoch, because playback cannot tell
   whether the run would still come out. The epoch rises often, sometimes for
   the sound alone (for a cartridge game, epoch 13 moved no frame and no RAM
   byte). Under that rule such a release would retire every personal best.
3. **Who checks an online result?** The hosted service has no copy of any game
   and must never receive one.
4. **Where does the service keep its data?** Cloudflare refuses to roll a Worker
   back past a deploy that created a Durable Object class.

## Decision

1. **The ghost is a second `Nes`, and it meets the player's run only at the
   picture.** It runs one frame per frame of the race. Its pixels are blended
   into the presented copy of the frame after the frame's audio has been taken
   and its attestation folded. The player's console is read through the
   side-effect-free peek, never written. A race holds off run-ahead and rewind.
2. **A ghost is checked, not refused.** A run kept for racing has a *run record*
   beside its `.rnm`: the time, the epoch, the version, and a hash of work RAM
   and cartridge RAM every 30 frames and at the finish. The record has its own
   version number, and the `.rnm` format is untouched by it. The ghost runs 30 frames
   ahead and each frame is held back until the next checkpoint matches. At the
   first mismatch the ghost stops and the player is told; no unconfirmed frame
   is drawn. A run from another epoch with no record is raced only after a
   notice that nothing can check it.
   - A ghost may be a movie in format 10 (v3.8.0) or format 9 (v3.7.4 to
     v3.7.6). Format 9 lacks two hardware options, the late 2A03's unexpected
     reload DMA and the MMC5A; both are read as off, which is what those versions
     ran. Formats 5 to 8 (v3.0.0 to v3.7.3) are refused, because each leaves out
     something its versions varied or did differently (format 8 the speed of the
     open-bus decay, format 7 the coherent mid-line copy), and formats 1 to 4 do
     not say which emulation made them. A later format keeps reading the earlier
     ones down to 9 as long as it can say what they ran.
   - The exception has its own entry points, `Movie::deserialize_any_epoch` and
     `Movie::seek_to_start_any_epoch`. A test fails if anything outside
     `crates/rustynes-frontend/src/race/` uses them. Movie playback, TAStudio
     and netplay follow ADR 0045 as before.
   - A best time stays listed, with the version that made it, whether or not its
     ghost can still be raced. Runs are ranked and pruned within one epoch, so a
     newer run never displaces an older version's. The name a time is filed under
     leaves out the epoch and the movie format, and a test pins it.
   - A challenge starts, in order of preference, from a seed, from a recorded
     lead-in that is replayed and checked against a hash of the state it should
     reach, or from a save state, which another version may be unable to load. A
     lead-in carries the hardware options it was recorded with; a seed or a save
     state starts the stock console, whatever either player has configured.
3. **The client checks a result by replaying it; the service says it has not.**
   Every board carries `"verified": false`. The client downloads a run and
   replays it on the player's own ROM before calling it checked, and checks its
   own run before sending it. An online result needs one epoch on both sides.
4. **The service's tables live in a named instance of the existing `Budget`
   class**, so the deploy has no migration and can be rolled back.

## Consequences

- A ghost costs about a second console's time. A host that only just keeps up
  with one game may not keep up with a race.
- (Since v3.8.2 a game with no ghost map shows no ghost:
  [ADR 0057](0057-an-unknown-player-is-not-drawn.md).)
- (Since v3.8.2 the ghost runs on a thread of its own, and how long the race waits for
  it changed: [ADR 0056](0056-a-ghost-runs-on-its-own-thread.md).)
- The 30-frame head start adds a quarter of a second before a race starts. It is
  spread over 15 frames, because all at once it froze the picture.
- The hash is of RAM, so a change that moves work RAM without changing the run
  stops a ghost that would have been right. That is the safe side to err on.
- When a checkpoint does not match, up to 29 frames before it that were still
  right are not shown either.
- A checked result proves the input reaches the goal in that time. It does not
  prove that a person played it: a tool-assisted run passes.
- A name on a board is whatever its sender typed, and nothing stops one player
  using another's. The service cannot tell a false time from a real one, so a time
  buys little: one source holds at most three places on a board, a full board makes
  room from whoever holds the most, and no source loses its only place so that
  another can hold two. Someone with fifty networks can still fill a board.
- The `Budget` class now has two jobs.
