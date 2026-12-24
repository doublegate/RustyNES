# rcheevos: what we changed, and how to check it

`rcheevos/` is [RetroAchievements' rcheevos](https://github.com/RetroAchievements/rcheevos),
release **v12.5.0** (2026-09-14), MIT (`rcheevos/LICENSE`): the files the
native client compiles, in upstream's own layout. RustyNES stays on official
releases. Fixes for memory safety and correctness that upstream has made since
the release, and has not released, are applied on top of it (maintainer
decision, 2026-12-23).

The sources here have the patches **applied**. Each one is also kept as a file
in `patches/`, numbered in the order it was applied, and every place it changed
carries a comment with its number:

```c
/* RustyNES patch 0001: ... */
```

## Checking

`cargo test -p rustynes-cheevos --test vendored_tree` undoes the patches in
reverse and compares the result, file by file, with `rcheevos-v12.5.0.sha256`.
It needs no network. An edit that no patch records fails it, so do not edit
`rcheevos/` without a patch file.

To check the hash list itself against upstream:

```bash
git clone https://github.com/RetroAchievements/rcheevos && cd rcheevos
git checkout v12.5.0
sha256sum --check <this directory>/rcheevos-v12.5.0.sha256
```

## Adding a patch

1. Edit `rcheevos/`, as little as possible, with the marker comment at each
   place.
2. `git diff --relative=crates/rustynes-cheevos/vendor/rcheevos --no-color
   --abbrev=12` from that directory, saved as
   `patches/NNNN-<source>-<what>.patch`.
3. Describe it below, with a test in `src/regressions.rs` that fails without it.

## Moving to a new release

1. For each patch, look up the upstream commit in the new release
   (`git tag --contains <commit>`). A patch the release contains is dropped:
   delete its file and its section below.
2. Replace `rcheevos/` with the same files of the new tag, make the new hash
   list, and set `RELEASE` in `tests/vendored_tree.rs`.
3. Apply what is left with `git apply --directory`, renumber, and run the crate's
   tests: `src/regressions.rs` tests behaviour, not patches, so it stays.
4. Update `NOTICE`, `REUSE.toml` and `docs/originality-and-provenance.md`.

Upstream moved its source folders after v12.5.0 (`src/rcheevos/x.c` became
`src/runtime/rc_x.c`, `src/rapi/` became `src/api/`, and `rc_client.c` was split
under `src/client/`), so expect the paths to change.

## The patches


### 0001-rcheevos-554-bound-progress-chunks.patch

- **Upstream:**
  [#554](https://github.com/RetroAchievements/rcheevos/pull/554), commit
  `e9a6d58`, by Acts1631: "runtime: bound progress deserialization to each
  chunk".
- **Files:** `src/rcheevos/runtime_progress.c`
- **Why:** reads inside a chunk of a progress blob were not checked against
  the chunk or the blob, and a chunk size near 4 GiB wrapped the offset of the
  next one. The blob is a file on disk, so it can be damaged or edited; its
  checksum is an MD5 of itself and proves nothing.
- **Test:** `src/regressions.rs`:
  `a_progress_chunk_cannot_read_beyond_itself`,
  `a_huge_progress_chunk_size_is_refused`.
- **Drop it when:** the release contains the commit.


### 0002-rcheevos-553-reject-arrays-of-primitives.patch

- **Upstream:**
  [#553](https://github.com/RetroAchievements/rcheevos/pull/553), commit
  `c0a3ebd`, by Jamiras: "return RC_INVALID_VALUE if expecting array of
  objects and got array of primitives".
- **Files:** `src/rapi/rc_api_common.c`, `rc_api_editor.c`, `rc_api_info.c`,
  `rc_api_runtime.c`, `rc_api_user.c`
- **Why:** `"Achievements":[1,2]` in a reply left two records that were never
  filled in, and the caller used their null strings. Also: an empty body is
  recognised by its length instead of by reading its first byte. Our wrapper
  no longer passes an unreadable pointer for one either, so that half is a
  second guard here.
- **Test:** `src/regressions.rs`:
  `an_array_of_numbers_is_not_an_array_of_achievements`.
- **Drop it when:** the release contains the commit.


### 0003-rcheevos-559-survive-failed-allocation.patch

- **Upstream:**
  [#559](https://github.com/RetroAchievements/rcheevos/pull/559), commit
  `e3e7e86`, by scullymi: "runtime: survive a failed allocation while
  activating a set".
- **Files:** `src/rcheevos/alloc.c`, `condition.c`, `condset.c`, `lboard.c`,
  `memref.c`, `richpresence.c`, `runtime.c`, `trigger.c`, `value.c`
- **Why:** a failed allocation while a definition is parsed was used as a
  pointer, or hidden: the error is a negative number in the same variable that
  counts bytes, and later sizes were added to it. Upstream's code had changed
  shape since v12.5.0 (the allocator took a parse state instead of a pointer
  and an offset), so this one is a port: the same checks, in the old
  allocator. One line is needed only here, `int32_t used = 0;` in `rc_alloc`,
  which passed an uninitialised offset to a function that now looks at its
  sign.
- **Test:** none in the crate, because nothing a server sends can make an
  allocation fail. Checked with a harness that fails each allocation in turn
  (1,376 of them, address and undefined-behaviour sanitizers) while an
  achievement, a leaderboard and a rich presence script are activated: 1,200
  crashes before, 0 after.
- **Drop it when:** the release contains the commit.
