# The lab of "Find my character"

Measures how well RustyNES finds the player's character
([ADR 0058](../../docs/adr/0058-the-player-says-which-character-is-theirs.md),
[ghost-racing.md](../../docs/ghost-racing.md#find-my-character)) on games you have.
It runs the code the program ships, from
`crates/rustynes-frontend/examples/finder_lab.rs`, and is in no shipped build.

```bash
bash scripts/race/finder-lab.sh record labs/games.txt labs/rec-a 1      # play each game once
bash scripts/race/finder-lab.sh record labs/games.txt labs/rec-b 7      # and otherwise
bash scripts/race/finder-lab.sh find   labs/rec-a labs/found            # search them
bash scripts/race/finder-lab.sh clicks labs/rec-a labs/clicked          # mark them by clicks
bash scripts/race/finder-lab.sh apply  labs/found labs/rec-b labs/other # rules on others
bash scripts/race/finder-lab.sh race   labs/games.txt labs/found labs/race
```

`labs/games.txt` is a list of your own, one ROM path a line. Results are named after the
line number. Keep the list, the recordings (20 MB each) and the pictures out of the
repository: `labs/` at its top is ignored for that.

| Step | Writes, for each game | Says |
| --- | --- | --- |
| `record` | `NNN.rec`: a minute of play as the search reads it, with every button test | frames and tests |
| `find` | `NNN.png`: a row for each answer, in the order the player would be asked. `NNN.toml`: the ghost map of a player who says yes to the first answer of every round | answers, their rounds, and the part of the frames the map draws in |
| `clicks` | `NNN.png`: four frames with what the clicks led to | "Mark my character" ([ADR 0059](../../docs/adr/0059-the-player-points-at-their-character.md)) by somebody who clicks whom `find` marks, a few pixels off: how much of the recording is drawn, and in how many frames somebody else than `find` marks |
| `apply` | `NNN.png`: above, what the rule marks; below, what the recording's own search does | how often the two agree |
| `race` | `NNN.png`: 24 frames of a race with the ghost in it | how often the ghost is drawn |

`results.txt` in the output folder has a line for each game of this run, and says which
were left out and why. The script fails if a game did, or if there was nothing to run.

With no recording given, a game is played blind: START and A through the menus, then
about at random. Many games never begin that way and nothing is found in them. For one
game, your own recording is better:

```bash
cargo run --release -p rustynes-frontend --example finder_lab -- \
  record game.nes game.rec my-run.rnm
```

## Reading a result

- **Look at the pictures.** No number here knows who the player is. "Shown 90%" can be
  90% of the frames with the outline on an enemy.
- A game used to change the search is no test of it afterwards. The 40-game test that
  decided ADR 0058 was drawn, and its rules written down, before anything was run, and
  used once.
- The answer for one recording is always the same. A difference after a change to
  `race::search` is the change.
