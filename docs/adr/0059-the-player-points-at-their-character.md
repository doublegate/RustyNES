# ADR 0059: The player points at their character, and clicks decide the map

## Status

Accepted (maintainer, 2026-12-26; v3.8.2). Builds on
[ADR 0057](0057-an-unknown-player-is-not-drawn.md) and
[ADR 0058](0058-the-player-says-which-character-is-theirs.md), which stand.

## Context

"Find my character" (ADR 0058) goes by what the buttons steer. In 13 of the 40 games it was
tested on it found nobody, and for those the only way left was to write a ghost map by hand:
the sprites, the RAM addresses, the camera. That is work for somebody with a debugger.

The player knows what the search has to guess: where they are. A few clicks say so.

## Decision

1. **"Mark my character" shows frames of a recording one after another, and the player
   clicks the character in each.** Four clicks are asked for; three are enough when the
   recording has no more frames to show. Each frame is chosen when the last one is answered:
   the one in which the character and the camera are furthest from where they were. A frame
   can be skipped, or answered with "I am not on this frame", and the last answer can be
   taken back.
2. **A rule has to explain every answer.** It draws the character at each click and nobody
   where the player says they are not. One that contradicts an answer is not used. When
   several rules are left and they draw different things, one more frame is asked about, in
   which they differ; at most six. When none is left, but one would be without a single
   answer, that frame is asked about again. Otherwise the window says that nothing fits.
3. **The result is the same map that "Find my character" makes**, a `[[player]]` part of
   format 2, not a kind of its own. So it is drawn, checked, kept and taken back by the same
   code, "That's not me" works on it, and a map the player put there is never written over.
   Where the player has a map of their own, marking is not offered, and the window says
   which button changes that.
4. **It is shown outlined in the recording's frames before it is kept.** If it contradicts
   the answer the game has, it takes that one's place, and the window says so before. If it
   does not, but the map has no room for it, nothing is changed, and the window says that.
5. **It does not look for the bytes that say which scene it is, or that nobody is to be
   drawn.** A handful of frames cannot decide them: with 2,048 bytes and six frames,
   hundreds of bytes are alike in some of them and different in the others, and one picked
   among them would hide the ghost at random. The rule does without. It shows nobody where
   the character's sprites are not at the place, and nobody where the two consoles'
   backgrounds do not agree. A map written by hand can have `scene` and `hidden_when`.
6. **The frame that is clicked is the console's own picture**, 256 by 240 pixels, drawn by
   the window. Crop, aspect correction, filters and HD packs change the game's picture and
   not this one, so none of them can move a click.
7. A `[[player]]` part may leave out `ram` for both coordinates: in some games the character
   is always at one place of the screen and the world goes by.

## Consequences

- A character drawn as background cannot be marked, and the window says so at the click.
- What the clicks led to is right for the frames that were clicked. Elsewhere it can be
  hidden, or in rare frames be somebody else who looks the same at the same place: the
  measurements are in [ghost-racing.md](../ghost-racing.md#mark-my-character).
- A cutscene, a menu or a second character with the player's own sprites at the place can
  show a ghost there, because nothing says that it is one.
- A player who marks an enemy gets the enemy. The outlined frames are there to see it, and
  "That's not me" takes it back.
