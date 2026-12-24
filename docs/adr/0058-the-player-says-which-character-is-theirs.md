# ADR 0058: RustyNES suggests the player's character, and the player confirms it

## Status

Accepted (maintainer, 2026-12-24; v3.8.2). Builds on
[ADR 0057](0057-an-unknown-player-is-not-drawn.md), which stands: with no confirmed
character and no map, no ghost is drawn.

## Context

A ghost needs to know which sprites are the player. A detector was written that
replays a recording, holds a different button for a few frames at many points, and
looks for work RAM and sprites that go the way that was held.

It was to be used without asking only if, on 40 games it had never seen, it found the
player in at least 25 and never marked anything else. It was frozen and tested once.
It failed: 16 to 18 found, and one wrong mark, a word on the screen. Tuning since then
marks something in 27 of those 40 games and has stopped gaining. An enemy that
follows the player also goes the way the player is steered, so no test of this kind
can rule out every wrong mark.

What it finds does hold. Learned from one recording of a game and applied, as a fixed
rule and with no further button tests, to another recording with other play, it agreed
with a fresh detection on all but 1.2 percent of the frames of 48 games. Those frames
are in two games. In one, both mark the same character. In the other the rule was
right and the fresh detection had marked an enemy.

## Decision

1. **The detector only suggests.** It shows a few frames of the recording with the
   character outlined and asks "Is this you?".
2. **Nothing it finds is used before the player says yes.** "No" offers the next
   candidate, if there is one, and otherwise leaves the race without a ghost.
3. **The answer is kept as that game's ghost map**, tied to the ROM's hash, and asked
   once per game. It can be removed and asked again. A map the player installed is
   never replaced.
4. The map stores the rule, not the pictures: the two RAM bytes that hold the place,
   how they are read, the offset to the sprites, and the kinds of sprite (tile and
   palette) that are the player's. A frame where the rule does not hold shows no ghost.
5. **"That's not me" is always one click away** while a ghost drawn from a confirmed
   suggestion is on, and after the race. It hides the ghost at once, takes the saved
   answer back, and offers to look again. The race and its result are not affected.
6. The search runs on a background thread, on a copy of the console, and can be
   cancelled. It never touches the running game or the recording.

## Consequences

- A game the detector cannot read stays without a ghost until someone makes a map.
- A player who picks another character later may see no ghost for it. They can ask for
  a new suggestion, which adds to the map.
- The detector's failed test is published with the feature, not left out.
- A confirmed answer can still be wrong in a later recording. Checking it against each
  new recording with button tests was tried and left out: it kept every rule that was
  right or, with fewer tests, dropped a few of them, and an enemy that follows the
  player passes it. The button is the answer to that case.
- Automatic use without a question would need a new decision and a new test on games
  not used so far.
