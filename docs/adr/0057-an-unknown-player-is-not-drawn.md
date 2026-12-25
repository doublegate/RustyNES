# ADR 0057: When the player's sprites are not known, no ghost is drawn

## Status

Accepted (maintainer, 2026-12-23; v3.8.2). Replaces the fallback of
[ADR 0053](0053-a-ghost-is-checked-not-refused.md). Its checkpoint rules stand:
a ghost of a run with a record is shown only as far as a checkpoint has matched, and one
of a run without a record only after the notice that nothing can check it.
[ADR 0058](0058-the-player-says-which-character-is-theirs.md) builds on this one: RustyNES
may suggest who the player is, and until the player confirms it, this decision holds.

## Context

Nothing in the console says which of its 64 sprites are the player, or where a
game keeps its camera. A ghost map says both. Without one, v3.8.0 and v3.8.1 drew
every sprite of the ghost's screen at the ghost's screen position. That was
documented, and right for a game that does not scroll. In a game that does, as soon
as the two runs are at different places, the ghost's enemies float through the
player's level and the ghost itself is in the wrong place. No map ships for any
game, so this was what everyone saw. The maintainer reported it as a wrong ghost,
which it is.

## Decision

1. **With no map, and nothing else that knows the player, the ghost is not drawn.**
   The race runs as it always did: the clock, the finish, the result, the kept run.
   The window says why there is no ghost.
2. **The old view stays as a choice**, "Show its whole screen", off by
   default and labelled as what it is: enemies and all, right only where the screen
   does not scroll.
3. The rule for whatever finds the player later, automatic or by hand, is the same:
   **nothing rather than something wrong.**

## Consequences

- Until a map exists, a race without one is a race against the clock.
- A game that does not scroll loses its ghost until the box is ticked, or until the
  player can be found (plan rows 3.8.2-S2.3 to S2.6).
