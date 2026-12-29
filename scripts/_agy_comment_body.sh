#!/usr/bin/env bash
#
# _agy_comment_body.sh -- the review comment's body format, as sourceable functions.
#
# Sourced by `agy-review.sh` (which uses them) and by `agy-review-selftest.sh` (which tests
# them). It exists as a separate file for one reason: `agy-review.sh` does its work at TOP
# LEVEL, so it cannot be sourced without running a review, and a test that cannot call the
# real implementation ends up reimplementing it. That failure is not hypothetical here -- the
# first version of the archive test inlined its own copy of the `awk` pipeline, so a mutation
# deleting the marker strip from the script came back NOT CAUGHT. A test that reimplements its
# subject agrees with itself forever.
#
# Defines no state and runs nothing on source.

# The sentinels delimiting the archive of earlier review rounds inside the comment body.
#
# The reviewer used to POST a fresh comment each round and DELETE the previous one. That kept
# the PR tidy and destroyed the record: a round nobody read before the next push was gone, with
# nothing on the PR indicating it had existed -- and unlike a CodeRabbit or Copilot thread, an
# unaddressed finding left no trace. Observed on a real PR where two consecutive rounds each
# raised a blocking issue and only the second survived.
#
# Now there is ONE comment per PR, edited in place: newest round on top, earlier rounds folded
# into a collapsed `<details>` below. Same tidiness, no destruction.
AGY_ARCHIVE_START='<!-- agy-archive-start -->'
AGY_ARCHIVE_END='<!-- agy-archive-end -->'

# Marks where the archive SECTION begins -- i.e. the `<details>` wrapper, which sits OUTSIDE
# the start/end sentinels.
#
# Why a third sentinel rather than reusing AGY_ARCHIVE_START for both jobs: the two boundaries
# are not the same boundary. `agy_body_head` needs "where does the newest round stop", which is
# before the wrapper; `agy_body_archive` needs "where do the accumulated rounds begin", which is
# after it. Conflating them put the wrapper inside the extracted region, so every run captured
# the previous wrapper and nested a new one around it -- the archive grew a fresh `<details>`
# layer per round and `agy_drop_oldest_round` then tore holes in it. Measured on a real PR at
# round six: seven "Earlier review rounds" wrappers, 15 `<details>` against 13 `</details>`.
AGY_ARCHIVE_SECTION='<!-- agy-archive-section -->'

# Where the archive of a comment body begins, for the three readers below: awk functions that
# take the body in `L[1..N]` and set `from`, the first line that is not the newest round, and
# `start`, the line of the start sentinel; both 0 when the body has no archive.
#
# WHOLE LINES are matched rather than a pattern, because a review body legitimately contains
# regex metacharacters, backslashes and HTML. A line alone does not make a boundary either: a
# review of this very file quoted both sentinels on lines of their own, and the finding after
# them was cut off. The real section sentinel is followed by the start sentinel, with nothing
# between the two but what agy-review.sh writes there: the note about dropped rounds, the
# opening of the <details>, and blank lines; and there is an end sentinel below it. A finding can
# quote the two together as well: where there is a choice, the archive is the one whose first line
# is a round mark. A body from before the section sentinel existed ends in the end sentinel, which
# no later one does, whatever it quotes. This is the ONE rule for where a round ends:
# agy-review.sh, pr-merge-ready.sh and pr-review-round.sh all read by it.
# shellcheck disable=SC2016 # awk's own variables
AGY_FIND_ARCHIVE='
  { sub(/\r$/, ""); L[++N] = $0 }
  function take(i, j,   k) {
    if (!from) { from = i; start = j }
    for (k = j + 1; k <= N && L[k] == ""; k++);
    if (L[k] != mark) return 0
    from = i; start = j
    return 1
  }
  function find_archive(   i, j, last, ends) {
    from = start = 0
    for (i = 1; i <= N; i++) {
      if (L[i] != "") last = L[i]
      if (L[i] == e) ends = i
    }
    for (i = 1; i <= N; i++) {
      if (L[i] != sec) continue
      for (j = i + 1; j <= N; j++)
        if (L[j] != "" && L[j] != "<details>" && L[j] !~ /^<summary>.*<\/summary>$/ \
            && L[j] !~ /^<sub>[0-9]+ earlier round\(s\) dropped/) break
      if (j < ends && L[j] == s && take(i, j)) return
    }
    if (from || last != e) return
    for (i = 1; i <= N; i++) if (L[i] == s && take(i, i)) return
  }'

# The newest round of a comment body: everything after the marker, before the archive.
#
# It stops at the SECTION sentinel, not the start sentinel: the `<details>` wrapper lives between
# the two, and capturing it here would append a stray opener to the newest round. It drops the CR
# of a body edited in a browser, or the marker's line would not be known below. It reads to the
# end of its input: `exit` would kill a writer still writing (SIGPIPE).
agy_body_head() {
  local marker="$1"
  awk -v s="$AGY_ARCHIVE_START" -v e="$AGY_ARCHIVE_END" -v sec="$AGY_ARCHIVE_SECTION" -v mark="$AGY_ROUND_MARK" "$AGY_FIND_ARCHIVE"'
      END {
        find_archive()
        for (i = 1; i <= N && (!from || i < from); i++) print L[i]
      }' \
    | grep -v -F -x "$marker" || true
}

# The archived rounds of a comment body: everything strictly between the sentinels.
#
# To the LAST end sentinel: an archived round may quote one.
agy_body_archive() {
  # Emits only whole rounds: inside the sentinels, output starts at the FIRST round mark.
  #
  # That skip is also the migration path. Bodies written before the wrapper moved out have a
  # `<details>`/`<summary>` pair and possibly a "N earlier round(s) dropped" note sitting
  # inside the sentinels ahead of the first round; starting at the round mark discards them,
  # so a corrupted archive heals on its first pass instead of needing a manual edit. The
  # matching stray `</details>` is dropped by the tail filter below for the same reason.
  awk -v s="$AGY_ARCHIVE_START" -v e="$AGY_ARCHIVE_END" -v sec="$AGY_ARCHIVE_SECTION" -v mark="$AGY_ROUND_MARK" \
      -v r="$AGY_ROUND_MARK" "$AGY_FIND_ARCHIVE"'
    END {
      find_archive()
      first = -1
      n = 0
      if (start) {
        for (stop = N; stop > start && L[stop] != e; stop--);
        if (stop == start) stop = N + 1
        for (i = start + 1; i < stop; i++) {
          buf[n++] = L[i]
          if (first < 0 && L[i] == r) first = n - 1
        }
      }
      # With round marks present, start at the first one: that discards a wrapper captured
      # by an older layout. With NONE present the archive predates round marks entirely, so
      # emit it verbatim -- dropping it would silently destroy the review history, which is
      # a worse failure than the nesting this guards against.
      at = (first >= 0) ? first : 0
      # Trim a trailing wrapper close (plus blank lines before it) ONLY when an older wrapper
      # was actually skipped above (first > 0): that is the one case with a stray close to
      # remove. The trim used to run on every archive, guarded by a whole-archive count of
      # `^<details>` opens against `</details>` closes, and a CLEAN archive whose round quotes
      # a standalone `</details>` or uses `<details open>` tipped that count and lost a
      # legitimate closing tag (agy reviews of SLAC #24 and Rusty2600 #53).
      if (first > 0) {
        while (n > at && buf[n-1] == "") n--
        if (n > at && buf[n-1] == "</details>") n--
      }
      for (i = at; i < n; i++) print buf[i]
    }' || true
}

# How many rounds earlier runs dropped to fit GitHub's comment limit, from the
# "<sub>N earlier round(s) dropped" note; 0 when there is none.
#
# The note sits between the SECTION and START sentinels, outside both regions the next run reads
# back (agy_body_head stops at the section, agy_body_archive starts after START), and the caller's
# count restarted at 0 every run -- so a later round that dropped nothing erased the disclosure
# (agy review of Rusty2600 #53). Only that one region is searched, so a note quoted inside a
# round's review text is never mistaken for the real one.
# Bodies written before the note moved out of the sentinels carry it INSIDE, between START and the
# first round mark (the preamble agy_body_archive discards). When the current location has none,
# that legacy preamble is read too -- up to the first round mark only, so a note quoted inside a
# round's text is still never counted -- or a migrated comment would lose its disclosure.
agy_body_dropped_count() {
  awk -v s="$AGY_ARCHIVE_START" -v e="$AGY_ARCHIVE_END" -v sec="$AGY_ARCHIVE_SECTION" -v mark="$AGY_ROUND_MARK" \
      -v r="$AGY_ROUND_MARK" "$AGY_FIND_ARCHIVE"'
    END {
      find_archive()
      for (i = from; from && i <= N && !(i > start && L[i] == r); i++)
        if (L[i] ~ /^<sub>[0-9]+ earlier round\(s\) dropped/) {
          n = substr(L[i], 6); sub(/[^0-9].*$/, "", n); print n + 0; exit
        }
      print 0
    }'
}

# Prefix of the hidden line that records when a review was posted. The comment head carries
# it so that, when the round is archived on the next run, the summary can say when it was
# REVIEWED; the time of archiving says nothing useful.
AGY_REVIEWED_AT_PREFIX='<!-- agy-reviewed-at: '

# Assemble the archive for the next comment: the previous head becomes the newest round,
# ahead of the rounds already archived.
#
# Args: $1 previous head, $2 previous archive (may be empty), $3 time to show when the head
# carries no reviewed-at line (labeled "archived at", because that is all it is).
#
# A previous archive with no round marker predates markers. It is wrapped as ONE round behind
# its own marker; emitted bare, the only marker would be the new round's, and trimming the
# "oldest round" cut at it and discarded the new round together with the whole legacy history.
agy_assemble_archive() {
  local head="$1" archive="$2" fallback="$3" when label
  # The line sits right under the marker, so only the first lines are read. Here-strings, not
  # `printf | ...`: the caller runs under `set -o pipefail`, and a reader that stops early makes
  # printf die of SIGPIPE on a head larger than the pipe buffer, which failed the substitution
  # and aborted the script (agy review of #6).
  when="$(awk -v p="$AGY_REVIEWED_AT_PREFIX" '
    NR > 5 { exit }
    index($0, p) == 1 { s = substr($0, length(p) + 1); sub(/ -->$/, "", s); print s; exit }' \
    <<< "$head")"
  if [ -n "$when" ]; then
    label="Round reviewed at $when"
  else
    label="Round archived at $fallback"
  fi
  printf '%s\n' "$AGY_ROUND_MARK"
  printf '<details>\n<summary>%s</summary>\n\n' "$label"
  printf '%s\n' "$head"
  printf '\n</details>\n'
  [ -n "$archive" ] || return 0
  # Here-string for the same reason: `grep -q` stops at the first match, and the resulting
  # SIGPIPE would make the test false for a large archive and wrap it again on every run.
  if grep -qxF -- "$AGY_ROUND_MARK" <<< "$archive"; then
    printf '%s\n' "$archive"
  else
    printf '%s\n' "$AGY_ROUND_MARK"
    printf '<details>\n<summary>Earlier rounds (archived before round markers)</summary>\n\n'
    printf '%s\n' "$archive"
    printf '\n</details>\n'
  fi
}

# Delimits one archived round. Emitted by the caller ahead of each round's `<details>`.
#
# A dedicated sentinel, NOT the `<details>` tag itself. Matching `/^<details>$/` looked
# equivalent and was a data-corruption bug: a review body legitimately contains `<details>`
# blocks -- folded logs, collapsed code, another bot's summary, and the archived rounds are
# themselves nested `<details>` -- so the cut could land INSIDE a round and leave torn HTML
# plus half a review. The sentinel is an HTML comment, so it is invisible when rendered and
# cannot occur by accident in prose the way a tag can. Found in review.
AGY_ROUND_MARK='<!-- agy-round -->'

# Drop the OLDEST archived round -- everything from the last round marker onward.
#
# Exits non-zero when there is no marker to cut at, so a caller trimming to a size limit
# terminates rather than spinning. That is also the fail-safe direction for an archive written
# by an older version of this script: with no markers present, nothing is dropped and the edit
# simply fails on size, rather than the archive being silently mangled.
agy_drop_oldest_round() {
  awk -v m="$AGY_ROUND_MARK" '
    $0 == m { starts[++n] = NR }
    { line[NR] = $0 }
    END {
      cut = (n > 0) ? starts[n] : 0
      if (cut == 0) exit 1
      for (i = 1; i < cut; i++) print line[i]
    }'
}

# Prefix of the hidden line that records WHICH COMMIT a round reviewed: the exact head sha the
# reviewer diffed. It sits on the line after the reviewed-at line.
#
# Why it exists: the reviewer's CI job always finishes green whatever it found, and the comment is
# edited in place every round, so "the PR has an agy review" said nothing about whether the review
# covered the commit being merged, or whether anyone read it. Agents replied to one round, pushed,
# and merged without reading the round that push triggered (an audit found 17 such merges on one
# repository, two with blocking items). The sha marker plus the `agy-review` commit status make
# "the final round reviewed THIS head and was answered" mechanically checkable.
#
# Optional on read: bodies written before it existed carry only the reviewed-at line, and every
# reader treats a missing marker as "unknown", never as a match.
AGY_REVIEWED_SHA_PREFIX='<!-- agy-reviewed-sha: '

# The value of a hidden header line of the NEWEST round (reviewed-at or reviewed-sha), from a
# whole comment body on stdin. Reads only the first lines and stops at the archive, so a header
# quoted inside an archived round is never mistaken for the current one. The rest of the input is
# read and dropped, not left unread: under pipefail that would fail the pipeline (SIGPIPE).
#
# Args: $1 the prefix (AGY_REVIEWED_AT_PREFIX or AGY_REVIEWED_SHA_PREFIX).
agy_body_header_value() {
  awk -v p="$1" -v sec="$AGY_ARCHIVE_SECTION" -v mark="$AGY_ROUND_MARK" -v s="$AGY_ARCHIVE_START" '
    done { next }
    { sub(/\r$/, "") }
    NR > 8 || $0 == sec || $0 == s { done = 1; next }
    index($0, p) == 1 { v = substr($0, length(p) + 1); if (sub(/ -->$/, "", v)) print v; done = 1 }'
}

# The reviewed head sha of the newest round, or nothing when the body predates the marker or the
# value is not a full 40-hex sha (a truncated or hand-edited marker must not match a commit).
agy_body_reviewed_sha() {
  local v
  v="$(agy_body_header_value "$AGY_REVIEWED_SHA_PREFIX")"
  [[ $v =~ ^[0-9a-f]{40}$ ]] && printf '%s\n' "$v"
  return 0
}

# Shared awk for the Blocking-section readers: heading detection with LEVELS, and fences that
# close only on the marker that opened them.
#
# A section ends only at a heading of the same or a higher level (`####` subheadings and bold item
# titles inside a `### Blocking issues` section are content, not a boundary). A bold-only line
# ("**Blocking issues**") counts as a heading only when the section itself was opened by one. A
# fence opened with ``` closes only on ``` (at least as long), and ~~~ likewise, so a review that
# quotes one kind inside the other keeps the fence state right.
# shellcheck disable=SC2016  # awk program text: its `$0` belongs to awk, not the shell
AGY_MD_AWK='
  function norm(t) { gsub(/\r/, "", t); sub(/^[ \t]+/, "", t); sub(/[ \t]+$/, "", t); return t }
  # Returns 1 when line t toggles fence state, updating the open marker.
  function fence_step(t,   m) {
    if (match(t, /^(```+|~~~+)/)) {
      m = substr(t, 1, RLENGTH)
      # A backtick fence info string cannot contain a backtick (CommonMark), so "```x``` text" is
      # an inline span, not a fence opener.
      if (fence == "") { if (substr(m, 1, 1) == "`" && index(substr(t, RLENGTH + 1), "`")) return 0; fence = m; return 1 }
      if (substr(m, 1, 1) == substr(fence, 1, 1) && length(m) >= length(fence) && t == m) { fence = ""; return 1 }
    }
    return 0
  }
  # Markdown heading level (1-6), 0 when not one.
  function hlevel(t) { if (match(t, /^#+[ \t]/) && RLENGTH - 1 <= 6) return RLENGTH - 1; return 0 }
  function is_bold_line(t) { return (t ~ /^\*\*[^*]+\*\*:?$/) }
  function words(t) {
    sub(/^#+[ \t]*/, "", t); sub(/[ \t]*#+$/, "", t); gsub(/[*_]/, "", t); sub(/[ \t]*:$/, "", t)
    return tolower(norm(t))
  }
  function is_blocking_heading(t,   w) {
    if (!(hlevel(t) > 0 || is_bold_line(t))) return 0
    w = words(t)
    return (w == "blocking issues" || w == "blocking issue" || w == "blocking")
  }
  # Does t end a section opened at level lvl (0 = opened by a bold line)?
  function ends_section(t,   l) {
    l = hlevel(t)
    if (lvl > 0) return (l > 0 && l <= lvl)
    return (l > 0 || is_bold_line(t))
  }
'

# Classify a review round's "Blocking issues" section. stdin: ONE round (the newest).
#
# Prints exactly one of:
#   none        the section exists and says only "None found." (any emphasis, bullet or period)
#   blocking N  the section lists N items (N >= 1; prose that is not "None found" counts as 1)
#   empty       the heading exists with nothing under it
#   missing     no "Blocking issues" heading at all
#
# Only `none` can pass the gate; the other three FAIL, because each means nobody can say the round
# found nothing blocking. A reviewer that changes its format therefore turns the gate red
# (visible, and `/agy-ack` clears it), never silently green.
#
# Plain POSIX awk (no interval expressions) so mawk and busybox awk agree with gawk. A fenced
# block is opaque: a heading inside one is quoted text, and fenced lines inside the section count
# as content.
agy_blocking_verdict() {
  awk "$AGY_MD_AWK"'
    BEGIN { state = 0; fence = ""; items = 0; nested = 0; other = 0; nonefound = 0; lvl = 0 }
    {
      raw = $0; gsub(/\r/, "", raw)
      t = norm($0)
      if (fence_step(t)) { if (state == 1) other++; next }
      if (fence != "") { if (state == 1) other++; next }
      if (state == 0) {
        if (is_blocking_heading(t)) { state = 1; lvl = hlevel(t) }
        next
      }
      if (state == 1) {
        if (ends_section(t)) { state = 2; next }
        if (t == "") next
        # A thematic break (---, ***, ___) is layout, not content.
        if (t ~ /^(-[ \t]*-[ \t]*-[- \t]*|\*[ \t]*\*[ \t]*\*[* \t]*|_[ \t]*_[ \t]*_[_ \t]*)$/) next
        u = t
        sub(/^([-+*]|[0-9]+[.)])[ \t]+/, "", u)
        gsub(/[*_`]/, "", u)
        u = tolower(norm(u)); sub(/\.$/, "", u)
        if (u == "none found" || u == "none") { nonefound++; next }
        # Only a top-level list item is a new item; an indented one is detail of the item above.
        if (t ~ /^([-+*]|[0-9]+[.)])[ \t]+/ && raw !~ /^[ \t]/) items++
        else if (t ~ /^([-+*]|[0-9]+[.)])[ \t]+/) nested++
        else other++
      }
    }
    END {
      if (state == 0) { print "missing"; exit }
      # Nested detail with no top-level item above it is still content (fail closed).
      if (items == 0) other += nested
      if (items == 0 && other == 0) { print (nonefound > 0 ? "none" : "empty"); exit }
      print "blocking " (items > 0 ? items : 1)
    }'
}

# How many "Blocking issues" headings a round has, outside code fences. stdin: one round. The gate
# passes only with exactly one: a second section (an injected "### Blocking issues / None found"
# after the real one, say) makes "which one counts" ambiguous, and ambiguity fails.
agy_blocking_section_count() {
  awk "$AGY_MD_AWK"'
    BEGIN { fence = ""; n = 0 }
    {
      t = norm($0)
      if (fence_step(t)) next
      if (fence != "") next
      if (is_blocking_heading(t)) n++
    }
    END { print n + 0 }'
}

# The structured verdict line. The reviewer's prompt carries a random per-run NONCE and tells the
# model to end with exactly one line `AGY-VERDICT <nonce> BLOCKING=<n>`. A PR diff can prompt-inject
# prose ("### Blocking issues / None found."), but it cannot know the nonce, which exists only in
# this run's prompt (never in a comment, a log line or the repository). So the gate's verdict comes
# from that line, cross-checked against the parsed section, never from the prose alone.
#
# Classify the line in a raw review on stdin. Args: $1 the run's nonce. Prints one of:
#   ok N        exactly one candidate line, and it is `AGY-VERDICT <nonce> BLOCKING=N`
#   missing     no candidate line
#   multiple    more than one candidate line (whatever their nonces)
#   malformed   one candidate, but a wrong nonce or a bad shape
#   nonce-leak  the line is fine but the nonce also appears elsewhere in the text
# A candidate is a line that STARTS (after blanks and an optional backtick) with "agy-verdict" in
# any case, so a near-miss counts as a line rather than escaping the count, while prose that
# merely mentions the token mid-line (a review of this very code) is neither counted nor stripped.
agy_verdict_line() {
  awk -v nonce="$1" '
    function cand(t) { t = tolower(t); gsub(/\r/, "", t); sub(/^[ \t]+/, "", t); sub(/^`/, "", t); return (t ~ /^agy-verdict([ \t`]|$)/) }
    cand($0) {
      c++
      t = $0; gsub(/\r/, "", t); sub(/^[ \t]+/, "", t); sub(/[ \t]+$/, "", t)
      if (t ~ /^`.*`$/) t = substr(t, 2, length(t) - 2)
      pre = "AGY-VERDICT " nonce " BLOCKING="
      if (length(nonce) >= 16 && index(t, pre) == 1) {
        v = substr(t, length(pre) + 1)
        # Kept as the digit string (leading zeros dropped): `v + 0` prints 1e+06 past 999999.
        if (v ~ /^[0-9]+$/) { good = 1; n = v; sub(/^0+/, "", n); if (n == "") n = "0" }
      }
      next
    }
    length(nonce) >= 16 && index($0, nonce) { leak = 1 }
    END {
      if (c == 0) print "missing"
      else if (c > 1) print "multiple"
      else if (!good) print "malformed"
      else if (leak) print "nonce-leak"
      else print "ok " n
    }'
}

# The review text without its candidate verdict line(s), and with the nonce masked wherever else it
# appears, so neither is ever posted. stdin -> stdout. Args: $1 the run's nonce.
agy_strip_verdict_lines() {
  awk -v nonce="$1" '
    function cand(t) { t = tolower(t); gsub(/\r/, "", t); sub(/^[ \t]+/, "", t); sub(/^`/, "", t); return (t ~ /^agy-verdict([ \t`]|$)/) }
    cand($0) { next }
    { if (length(nonce) >= 16) { while ((i = index($0, nonce)) > 0) $0 = substr($0, 1, i - 1) "[nonce]" substr($0, i + length(nonce)) } print }'
}

# The `agy-review` state and description for a finished round, as "state<TAB>description".
# Args: $1 the verdict-line result (agy_verdict_line), $2 the section verdict (agy_blocking_verdict),
# $3 the number of Blocking sections (agy_blocking_section_count), $4 a truncation reason or empty.
#
# `success` needs ALL of: nothing truncated, exactly one section, a valid nonce line, BLOCKING=0,
# and a section that says only "None found". Every other combination is `failure` (a human reads
# the round and clears a false failure with `/agy-ack <sha> <reason>`), or `error` for an input
# this function does not recognise. Descriptions stay under GitHub's 140 characters.
agy_gate_status() {
  local line="$1" section="$2" count="$3" trunc="$4" n
  if [ -n "$trunc" ]; then
    printf 'failure\t%s; review manually, then /agy-ack <sha> <reason>\n' "$trunc"; return 0
  fi
  case "$line" in
    ok\ *) n="${line#ok }" ;;
    missing|multiple|malformed|nonce-leak)
      printf 'failure\tno trustworthy verdict line (%s); read the round, then /agy-ack <sha> <reason>\n' "$line"; return 0 ;;
    *) printf 'error\tunrecognized verdict line result\n'; return 0 ;;
  esac
  case "$n" in ''|*[!0-9]*) printf 'error\tunrecognized verdict line result\n'; return 0 ;; esac
  if [ "$section" = missing ]; then
    printf 'failure\tno Blocking issues section in the review; read it, then /agy-ack <sha> <reason>\n'; return 0
  fi
  if [ "$count" != 1 ]; then
    printf 'failure\t%s Blocking issues sections, expected 1; read the round, then /agy-ack <sha> <reason>\n' "$count"; return 0
  fi
  case "$section" in
    none)
      if [ "$n" = 0 ]; then printf 'success\tno blocking issues in the final round\n'
      else printf 'failure\tverdict line says %s blocking but the section says none; read it, then /agy-ack <sha> <reason>\n' "$n"; fi ;;
    blocking\ *)
      if [ "$n" = 0 ]; then printf 'failure\tverdict line says 0 blocking but the section lists items; read it, then /agy-ack <sha> <reason>\n'
      else printf 'failure\t%s blocking issue(s); fix them or /agy-ack <sha> <reason>\n' "${section#blocking }"; fi ;;
    empty)   printf 'failure\tthe Blocking issues section is empty; read the round, then /agy-ack <sha> <reason>\n' ;;
    *)       printf 'error\tunrecognized review verdict\n' ;;
  esac
}
