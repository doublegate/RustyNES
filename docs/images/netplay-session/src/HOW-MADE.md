# How `rollback-spectate.svg` was made

- **Date:** 2026-12-20, for the v3.8.0 documentation pass.
- **Fact sheet:** [`FACTS.md`](FACTS.md), written from `crates/rustynes-netplay`
  (`session.rs` defaults, `edge.rs` `BATCH_FRAMES`, `message.rs` protocol and
  magic), `crates/rustynes-core/src/hardware_options.rs` (`EMULATION_EPOCH`) and
  `services/hosted/src/spectate.ts` (`SYNC_LEN`, `MAX_CONFIRMED_BATCH`,
  `SPECTATE_MAX_VIEWERS` default). agy was given this sheet and nothing else.
- **Generator:** `agy` in print mode, run in a scratch directory holding only
  the fact sheet:

  ```sh
  agy -p "<prompt>" --add-dir <scratch dir> --mode accept-edits
  ```

  The prompt asked for one SVG, 1600 x 900, in a dark-blue engineering-blueprint
  style (navy `#0f2f57`, grid, light linework, condensed sans-serif, a title
  block), with Panel A (two peers, prediction, misprediction at frame m,
  rollback and re-simulation) and Panel B (confirmed inputs to the edge relay,
  fanned out to viewers); every word from the fact sheet; real `<text>` only; no
  images, scripts, external references, logos or game art; no line or label
  crossing or touching any text.
- **agy's output** is kept as
  [`rollback-spectate.agy-original.svg`](rollback-spectate.agy-original.svg).
- **Edits by hand** (in `../rollback-spectate.svg`):
  - font sizes raised for legibility at about 900 px (`.body` and `.tb-text`
    12.5 to 14 px, `.small` 12 to 13.5, `.sub-title` 13 to 14, `.box-title`
    14 to 15, `.panel-title` 16 to 17);
  - Panel A's title "two peers (Peer A and Peer B)" changed to "rollback between
    two peers";
  - "Native datagrams after handshake sealed with a per-session key (protocol 9
    and later)" shortened to "Datagrams after the handshake: sealed with a
    per-session key (protocol 9+)", because at the larger size it touched its
    box border.
- **Review:** rendered with `rsvg-convert` at 1600 px and at 900 px and looked
  at; every label read against the fact sheet; no text crossed or touched.
  The drawing carries its own navy background, so it reads the same in light
  and dark page themes.
