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

## Running the tests with sanitizers

Some of these defects show only under a sanitizer. This compiles the C with the
address, leak and undefined-behaviour ones and runs the crate's tests (bash,
x86-64 Linux with glibc, GCC and its `libasan` and `libubsan`), from the
repository root:

```bash
T=X86_64_UNKNOWN_LINUX_GNU
LIBS="$(gcc -print-file-name=libasan.so):$(gcc -print-file-name=libubsan.so)"
env CC=gcc \
  CFLAGS="-fsanitize=address,undefined,float-cast-overflow -fno-omit-frame-pointer -g" \
  "CARGO_TARGET_${T}_RUSTFLAGS=-Clinker=gcc -Clink-arg=-Wl,--no-as-needed -Clink-arg=-lasan -Clink-arg=-lubsan" \
  "CARGO_TARGET_${T}_RUNNER=env LD_PRELOAD=$LIBS" \
  UBSAN_OPTIONS=halt_on_error=1 \
  cargo test -p rustynes-cheevos --lib --target x86_64-unknown-linux-gnu \
  --target-dir target/cheevos-sanitizers
```

The first report ends the run. To see what a test reports without its patch, undo
that patch (`git apply -R --directory=crates/rustynes-cheevos/vendor/rcheevos`)
and name the test after `--lib`.

## Adding a patch

1. Edit `rcheevos/`, as little as possible, with the marker comment at each
   place.
2. From inside `rcheevos/`, save the output of
   `git diff --relative --no-color --abbrev=12` as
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

### 0004-rcheevos-568-memref-capacity-overflow.patch

- **Upstream:**
  [#568](https://github.com/RetroAchievements/rcheevos/pull/568), commit
  `6d897b4`, by Jamiras: "prevent overflow if more than 65000 memrefs are
  needed".
- **Files:** `src/rcheevos/alloc.c`
- **Why:** a list's capacity has 16 bits. For more than 32,768 new addresses
  it was rounded up to 65,536 and stored as 0, and the records were then
  written past the end of a heap buffer. Needs 0003, which introduced the
  error reporting it uses. One difference from upstream: the list header is
  freed when the size is refused, which upstream leaks. Upstream also raised
  the smallest size of the second list from 8 to 16; that is not part of the
  fix and is left out.
- **Test:** `src/regressions.rs`: `a_definition_with_33000_addresses_loads`.
- **Drop it when:** the release contains the commit.

### 0005-rustynes-null-definition-guard.patch

- **Source:** RustyNES, not upstream. Worth reporting to them: their
  development branch (`5af87f6`) crashes the same way.
- **Files:** `src/rc_client.c`
- **Why:** 0003 and 0004 make `rc_preparse_reserve_memrefs` report a failure
  through the parse state. `runtime.c` checks for it; the two places in
  `rc_client.c` that load a game's achievements and leaderboards do not, and
  parse the definition into a null pointer. So a definition with more than
  65,535 addresses went from a heap overflow to a crash. The guard skips the
  parse, and the existing error branch after it marks the item as unsupported.
  The same guard covers a failed `rc_buffer_reserve` at those places. Offered
  under the same MIT licence as the file it changes.
- **Test:** `src/regressions.rs`:
  `a_definition_with_65600_addresses_is_unsupported_not_a_crash`.
- **Drop it when:** upstream checks the parse state there itself.

### 0006-rcheevos-570-null-checks.patch

- **Upstream:**
  [#570](https://github.com/RetroAchievements/rcheevos/pull/570), commit
  `db8ca2e`, by Jamiras: "add null checks to rc_client functions".
- **Files:** `src/rc_client.c`
- **Why:** the reply to the last unlock of a set looked the set up in
  `client->game`, which is null if the game was closed in the meantime: a
  crash. The other parts are failed allocations, a leaked record when a
  leaderboard request cannot be built, a size counted too large (harmless),
  and an error reported through a load record that was already freed. That
  last one needs a second failure while the session request is in flight; no
  way to cause it from outside was found.
- **Test:** `src/regressions.rs`:
  `the_last_unlock_may_be_confirmed_after_the_game_is_closed`.
- **Drop it when:** the release contains the commit.

### 0007-rcheevos-577-null-strings-and-json-depth.patch

- **Upstream:**
  [#577](https://github.com/RetroAchievements/rcheevos/pull/577), commit
  `8409479`, by Jamiras: "don't accept null when looking for required string
  in JSON response".
- **Files:** `src/rapi/rc_api_common.c`, `rc_api_common.h`, `rc_api_editor.c`,
  `rc_api_info.c`, `rc_api_runtime.c`
- **Why:** a `null` title or definition counted as present and reached
  `strlen`; and the parser recursed without limit, so a deeply nested reply
  exhausted the stack (the limit is 32 levels now). The fields that may be
  null, such as a deleted user's name, stay accepted.
- **Test:** `src/regressions.rs`: `a_null_title_or_definition_is_refused`,
  `a_null_author_still_loads`, `a_deeply_nested_reply_is_refused`.
- **Drop it when:** the release contains the commit.

### 0008-rcheevos-569-unknown-macro-bound.patch

- **Upstream:**
  [#569](https://github.com/RetroAchievements/rcheevos/pull/569), commit
  `cab7f7f`, by Jamiras: "keep lookup tree semi-balanced while building".
- **Files:** `src/rcheevos/richpresence.c`
- **Why:** one hunk of that commit. A rich presence script that uses an
  undefined macro with a long name copied up to the caller's buffer size from
  a 256-byte array on the stack. Every caller in this project, and the
  library's ping, passes 256 bytes, which hides it. The rest of the commit
  builds the lookup tables in another way, for speed, and is not taken: the
  time to load a script grows with the square of its lookup lines, which is a
  cost (seconds at 30,000 lines) and not a memory error.
- **Test:** `src/regressions.rs`:
  `a_long_unknown_macro_name_does_not_copy_the_stack`.
- **Drop it when:** the release contains the commit.

### 0009-rcheevos-581-free-award-and-submit-responses.patch

- **Upstream:**
  [#581](https://github.com/RetroAchievements/rcheevos/pull/581), commit
  `f4abfca`, by Jamiras: "destroy api responses in award_achievement and
  submit_leaderboard_entry callbacks".
- **Files:** `src/rc_client.c`
- **Why:** the parsed reply to an unlock or a leaderboard entry was never
  freed. A reply that fits the record's own buffer costs nothing; a longer one
  leaked.
- **Test:** `src/regressions.rs`: `replies_to_unlocks_are_freed` (glibc only;
  the leaderboard half has no test).
- **Drop it when:** the release contains the commit.

### 0010-rcheevos-584-free-ping-and-avatar-requests.patch

- **Upstream:**
  [#584](https://github.com/RetroAchievements/rcheevos/pull/584), commit
  `094616b`, by Wonseok Oh: "destroy ping and avatar url requests after use".
- **Files:** `src/rapi/rc_api_common.c`, `src/rc_client.c`
- **Why:** the request of the ping, sent every two minutes of play, and the
  one that builds an avatar address were never freed. As in 0009, only a
  request longer than the record's own buffer leaked, which a ping with a rich
  presence text can be.
- **Test:** none: the ping runs on a two-minute clock. Checked with a leak
  sanitizer: 20 pings leaked 20 buffers before, and none after.
- **Drop it when:** the release contains the commit.

### 0011-rcheevos-582-negative-float-to-unsigned.patch

- **Upstream:**
  [#582](https://github.com/RetroAchievements/rcheevos/pull/582), commit
  `d3c55b9`, by Eric Warmenhoven: "Convert float to unsigned through int64_t
  so negative values wrap on ARM".
- **Files:** `src/rcheevos/value.c`
- **Why:** converting a negative floating point number straight to an unsigned
  one is undefined in C. x86-64 wraps; 64-bit ARM, so Apple silicon and
  phones, gives 0, and the same definition decided differently there.
- **Test:** `src/regressions.rs`:
  `a_negative_float_wraps_when_read_as_unsigned` (it can fail only on ARM, or
  with `-fsanitize=float-cast-overflow`).
- **Drop it when:** the release contains the commit.

### 0012-rcheevos-586-chain-values-after-restore.patch

- **Upstream:**
  [#586](https://github.com/RetroAchievements/rcheevos/pull/586), commit
  `d4e50f2`, by Wes Copeland: "fix addsource/subsource chain values after
  deserializing progress".
- **Files:** `src/rcheevos/runtime_progress.c`
- **Why:** after a restore, the value of an `AddSource`/`SubSource` chain was
  recomputed without its earlier terms, so the next frame compared a wrong
  number. That could award an achievement that was not earned, and send it.
- **Test:** `src/regressions.rs`:
  `restored_progress_does_not_award_a_chained_condition`.
- **Drop it when:** the release contains the commit.

### 0013-rcheevos-588-hex-operand-overread.patch

- **Upstream:**
  [#588](https://github.com/RetroAchievements/rcheevos/pull/588), commit
  `1d15e5c`, by Riley Nielsen: "fix operant overread, add test cases".
- **Files:** `src/rcheevos/operand.c`
- **Why:** a definition that ends in a bare `h` was read one byte past its
  end.
- **Test:** `src/regressions.rs`:
  `a_definition_ending_in_a_hex_marker_is_refused` (it can fail only with an
  address sanitizer).
- **Drop it when:** the release contains the commit.

### 0014-rcheevos-595-function-operands.patch

- **Upstream:**
  [#595](https://github.com/RetroAchievements/rcheevos/pull/595), commit
  `5af87f6`, by Jamiras: "don't try to parse func references. feature was
  never finished".
- **Files:** `src/rcheevos/operand.c`
- **Why:** `@name` parsed into an operand whose value was never set, and two
  of them were compared through that uninitialised pointer. It is a parse
  error now, so such an achievement shows as unsupported; it could never
  trigger before.
- **Test:** `src/regressions.rs`: `a_function_reference_is_unsupported`.
- **Drop it when:** the release contains the commit.

### 0015-rustynes-retry-record-leak.patch

- **Source:** RustyNES, not upstream. Worth reporting to them: upstream's
  `5af87f6` has the same leak in both functions.
- **Files:** `src/rc_client.c`
- **Why:** an unlock or a leaderboard entry that waits to be sent again owns the
  record that scheduled it. If the next request cannot be built, which happens
  when the user has logged out in the meantime, the data was freed (the
  leaderboard half since 0006) and the record was not.
- **Test:** `src/regressions.rs`: `a_retry_after_logout_is_dropped` (the leak
  itself shows only under a leak sanitizer).
- **Drop it when:** upstream frees the record there itself.

### 0016-rustynes-copy-memrefs-error-check.patch

- **Source:** RustyNES, not upstream. It completes 0003 in one function.
- **Files:** `src/rcheevos/alloc.c`
- **Why:** while the addresses of a rich presence macro are copied, a failed
  allocation of a combined address was used as the base of a member access, and
  the loop went on to the next one. The member is the first, so the result was
  another null pointer and nothing was written through it; it is undefined all
  the same.
- **Test:** none in the crate, as for 0003. The harness of 0003, given macros that
  combine six addresses, reported it at 36 of 1,094 allocations before and at
  none after.
- **Drop it when:** upstream checks both places itself.

### 0017-rustynes-float-out-of-range.patch

- **Source:** RustyNES, not upstream. It completes 0011.
- **Files:** `src/rcheevos/value.c`
- **Why:** 0011 defines the conversion of negative numbers. NaN, infinity and
  numbers beyond 64 bits were still undefined, and the signed conversion beyond
  32 bits too. A definition can read four bytes of RAM as a floating point
  number, so a game can produce them. x86-64 and 64-bit ARM differ; both now give
  what x86-64 gave, so nothing changes on a PC.
- **Test:** `src/regressions.rs`:
  `a_float_no_integer_can_hold_reads_the_same_everywhere` and the last rows of
  `a_negative_float_wraps_when_read_as_unsigned` (they can fail only on ARM, or
  with `-fsanitize=float-cast-overflow`).
- **Drop it when:** upstream defines these conversions itself.

## Every upstream commit since v12.5.0

All 44 commits on upstream's `develop` branch after v12.5.0, read on 2026-12-24
at `5af87f6`. "Compiled" is whether `build.rs` compiles code the commit changes;
"reachable" is whether a client for NES and FDS games, used as RustyNES uses it,
can run it. Upstream had no newer release on that date.

| Commit | What it changes | Compiled | Reachable | Decision |
| --- | --- | --- | --- | --- |
| `e904fc4` #548 | libretro helper: a core that exposes part of a memory region | no (not vendored) | no | leave |
| `ea43799` #549 | compatibility shims for Wii, Vita, Switch | yes | no | leave: other platforms |
| `ca7746b` #532 | rename: core/unofficial to promoted/unpromoted | yes | yes | leave: rename |
| `e3f7b7d` #538 | memory callback type inside the runtime | yes | yes | leave: restructuring |
| `f06b14a` #544 | unpromoted leaderboards | yes | yes | leave: new feature |
| `f87c0de` #547 | rename: softcore to casual | yes | yes | leave: rename, and players see it |
| `e9a6d58` #554 | bounds on progress data | yes | yes | **take**, 0001 |
| `c0a3ebd` #553 | arrays of primitives in replies | yes | yes | **take**, 0002 |
| `683197d` #552 | moves the source folders | yes | yes | leave: restructuring |
| `aed817f` #557 | makes the runtime's types internal | yes | yes | leave: restructuring |
| `23bcf47` #556 | Visual Studio projects | no | no | leave |
| `116d018` #560 | a check script for the moved folders | no | no | leave |
| `e3e7e86` #559 | failed allocations while parsing | yes | only when memory runs out; part of 0004 and 0005 | **take**, 0003 |
| `c3ada94` #555 | size overflow in disc hashing | no (`RC_HASH_NO_DISC`) | no: FDS images are hashed from memory, by `hash_rom.c` | leave |
| `dfdc64e` #561 | warnings with `-ffast-math` | yes | no: we do not build with it | leave |
| `bbc79b5` #563 | splits `rc_client.c` | yes | yes | leave: restructuring |
| `ce4b22c` #565 | PlayStation 3 mutexes | yes | no | leave |
| `47719d3` #566 | FM Towns | yes | no | leave: new console |
| `6d897b4` #568 | more than 65,535 addresses | yes | yes | **take**, 0004; needs 0003, and 0005 of ours |
| `cab7f7f` #569 | lookup tables built balanced; one bound | yes | the bound: latent | **take one hunk**, 0008; the rest is speed |
| `db8ca2e` #570 | null checks in `rc_client` | yes | yes | **take**, 0006 |
| `918ba6d` #572 | overflow in `rc_client_get_user_agent_clause` | no: the lines are inside `RC_CLIENT_SUPPORTS_EXTERNAL` | no, and RustyNES never calls the function | leave |
| `0aea57b` | a define in disc hashing | no | no | leave |
| `284de96` #573 | unlock times in Encore mode | yes | no: Encore is off and RustyNES has no switch for it | leave; take it if Encore is ever offered |
| `50de7c6` #576 | bounds in CD hashing | no (`RC_HASH_NO_DISC`) | no | leave |
| `8409479` #577 | null strings, nesting depth | yes | yes | **take**, 0007 |
| `8ffa4bc` #578 | challenge sets were called bonus sets | yes | no: RustyNES does not read a set's type | leave |
| `523497c` #575 | Atari 5200 | yes | no | leave: new console |
| `eea6461` #574 | shows "0/10" where progress is zero | yes | yes | leave: a change of display, not a defect |
| `2b51845` #564 | Zeebo | no | no | leave: new console |
| `a1ba160` #579 | a false warning of the definition checker | yes | no: only authoring tools call it | leave |
| `f4abfca` #581 | leaks in two replies | yes | yes | **take**, 0009 |
| `d3c55b9` #582 | negative float to unsigned | yes | yes, on ARM | **take**, 0011 |
| `5286827` | comment and casts after #582, tests | yes | yes | leave: no change of behaviour |
| `094616b` #584 | leaks in two requests | yes | yes | **take**, 0010 |
| `d4e50f2` #586 | chained conditions after a restore | yes | yes | **take**, 0012 |
| `5a109c7` | comments | yes | no | leave |
| `7bf24a8` #592 | byte order on big-endian hosts, in code of #538 | no: v12.5.0 does not have it | no | leave |
| `9b76564` #587 | unpromoted leaderboards when they are off | no: needs #544 | no | leave |
| `1d15e5c` #588 | one-byte read past a definition | yes | yes | **take**, 0013 |
| `14c0278` #590 | error fields of replies in one place, new error codes | yes | yes | leave: restructuring |
| `1376722` #591 | hashing by algorithm instead of console | yes | yes | leave: restructuring; the NES and FDS hash is the same |
| `cc50faf` #593 | big-endian CI | no | no | leave |
| `5af87f6` #595 | unfinished function operands | yes | yes | **take**, 0014 |
