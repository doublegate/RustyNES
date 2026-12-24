# ADR 0056: A ghost runs on its own thread, and the race never waits for it

## Status

Accepted (v3.8.2, 2026-12-23). Replaces one consequence of
[ADR 0053](0053-a-ghost-is-checked-not-refused.md): how the ghost's console is
scheduled. What makes a ghost trustworthy, the checkpoints, is unchanged.

## Context

A ghost is a second console. Until v3.8.2 it ran after the player's, on the
emulation thread and under the emulator lock, once per frame of the race. On a
Core i9-10850K a race frame cost 10.4 ms of the 16.6 there are, against 5.0 for
one console. That held full speed on a quiet machine. With other programs keeping
every core busy, a frame cost 18.4 ms and the race lost time at almost every frame
until they stopped. Plain play under the same load recovered in about five seconds,
because the run-ahead throttle drops work it can do without. A race had nothing to
drop. The maintainer reported ghost racing as slow throughout.

The ghost shares nothing with the player's console. It reads a recording, and the
only thing the race takes from it is the player's sprites of each frame.

## Decision

1. **The ghost's console runs on a worker thread**, as fast as it can, and hands over
   finished frames in blocks through a bounded queue, at most four blocks (two
   seconds) ahead of the race.
2. **Only confirmed frames are handed over.** With a record a block ends at a
   checkpoint that matched (ADR 0053). A block that did not match is never sent; the
   queue then says so, and the race shows it when it gets there.
3. **The race never waits for the worker, and never under the lock.** A frame that is
   not there in time is skipped: the ghost is not drawn, the panel says so, and the
   ghost is back at the race's own frame once the worker has caught up. A late frame
   is never drawn on another one.
4. **Before the race** the game is held, picture dimmed, until the first block is
   there, for two seconds at most. One frame advance at that moment is the exception to
   rule 3: the game is paused and the player asked for exactly that frame, so it waits
   for the block there and then, under the lock, with the same limit.
5. **Priority.** Where the machine has eight or more hardware threads the worker asks for
   a priority just below the emulation thread's (on Linux; elsewhere the normal one is
   the next below), so that other programs do not starve it and the player's console
   wins wherever the two must share a core. It works without a pause until its queue is
   full, about 0.6 s at the start of a race, so a smaller machine is not asked for it. It
   sleeps for a moment after every frame, because Linux kills a process whose real-time
   thread runs on past `RLIMIT_RTTIME` without a blocking call.
6. **A race that ends stops its worker within a frame**, so starting again and again
   does not pile workers up.

## Consequences

- A race frame costs the emulation thread one console and the drawing of a few
  hundred pixels.
- **What is drawn can now depend on the machine**, in one way: a ghost frame can be
  missing. It can never be wrong. The player's run, its recording, its attestation
  and its result do not depend on the ghost at all, and never did.
- A test asks the queue to wait (`Ghost::patient`), so that it sees every frame
  whatever the machine is doing.
- A worker that panics ends the ghost, and not the race.
- A race needs a second processor core to keep its ghost. On one core the ghost may
  be late all the time; the race is then the plain game.

## Alternatives rejected

- **Prepare the whole ghost before the race.** Minutes of waiting for a long run, and
  memory without a bound.
- **Wait a little for a late frame.** Any wait is held under the emulator lock and
  is time taken from the player's game, which is the fault being removed.
- **Draw the last frame there is.** It is a wrong ghost.
