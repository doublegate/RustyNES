# How the figures in this directory were made

## `mobile-bridge-light.svg` and `mobile-bridge-dark.svg`

Graphviz: `python3 ../../render_graphs.py` (`dot -Tsvg mobile-bridge.dot`, then the palette's
dark mapping for the dark twin). The
crate edges are the normal dependencies `cargo metadata --no-deps` reported at
v3.8.0 for `rustynes-android`, `rustynes-ios`, `rustynes-mobile` and the crates
under them; the header of `mobile-bridge.dot` says what the non-crate edges are.

## `shared-core.svg`

Drawn by agy (print mode, `--mode accept-edits`)
on 2026-12-20 from `src/shared-core-FACTS.md` only, a fact sheet written from
the code (`crates/*/Cargo.toml`, `crates/rustynes-mobile/src/lib.rs`,
`android/app/build.gradle.kts`, `ios/project.yml`) and `docs/STATUS.md`. The
prompt asked for a hand-written SVG with real `<text>` labels in the style of
`images/src/RustyNES_Arch-Blueprint_1-v2.svg`, the fact sheet's labels and
nothing else, arrows pointing from a part to the part it uses, no arrow or
line crossing any text, and no logos or game art. The output was used as
drawn: every label was read against the fact sheet, and the drawing was
rendered at full size (1600 x 1000) and at 900 px and checked for crossed or
touching text; none needed a change. One simplification against the crate
graph: the drawing omits `rustynes-hdpack -> rustynes-ppu` and `rustynes-core
-> rustynes-ppu` (the fact sheet names the chip crates in the core's box
instead); `mobile-bridge-light.svg` has every edge.
