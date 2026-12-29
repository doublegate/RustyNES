// SPDX-License-Identifier: GPL-3.0-or-later
//
// Same-seed races and the daily challenge (v3.8.0, T-GHOST-RACE, ADR 0053).
//
//   GET  /challenge/daily             today's id, seed and closing time
//   POST /challenge/races             create a race: {"rom","epoch","goal","limit","machine"}
//   GET  /challenge/races/<id>        a race someone shared
//   GET  /challenge/results?<board>   the fastest results of one board
//   POST /challenge/results?<board>&name=&frames=   submit a run (.rnm body)
//   GET  /challenge/movies/<result>   one result's run
//
// where <board> is id, rom, epoch, goal, limit and machine (which may be left
// out, as every version before v3.8.3 does): two results are only ever
// listed together when they are runs of the same thing.
//
// # What the service checks, and what it cannot
//
// It has no ROM, and never receives one, so it CANNOT replay a run. It checks
// that a submission has the shape of a RustyNES power-on movie for the stated
// ROM, epoch and length (`checkMovie`), and nothing about what the movie does.
// Every list therefore says `"verified": false`. The client is where a run is
// verified: it downloads the movie and replays it on the player's own copy of
// the game (crates/rustynes-frontend/src/race/challenge.rs, `verify_run`).
//
// # Where the data lives, and why not in a class of its own
//
// In one named instance ("challenge") of the existing Budget class. A new
// Durable Object class needs a migration, and Cloudflare refuses to roll a
// Worker back past one ("Rollbacks", developers.cloudflare.com/workers/
// versions-and-deployments/rollbacks/, read 2026-12-18), so a separate class
// would have cost the netplay lobby its way back from a bad deploy. This one
// also needs exactly what Budget has: the per-address windows, the daily caps
// and the alarm that sweeps them.
//
// # Bounds
//
// Nothing here is authenticated, so everything is bounded: every input by
// size and shape, submissions and new races per address per hour and per day
// for everyone, reads per address per minute, the results kept per board, the
// bytes kept in all, and the life of every row. README.md, "Challenges", has
// the numbers. Addresses are only ever held as the salted key the other
// limits use, and never beside a result.
//
// # A claimed time buys little
//
// The service cannot tell a real time from an invented one, so claiming a time
// takes as little as possible from anyone else. One source (an IPv4 address, or an
// IPv6 /48) holds at most PLACES_PER_SOURCE places on a board, and a better
// run replaces its own slowest. When a board is full:
//
//   1. a sender that already has a place may only replace its own slowest run,
//      with a faster one;
//   2. otherwise the source with the most places gives up its slowest, if it has
//      more than one;
//   3. otherwise (every source has one) the slowest run goes, if the new one is
//      faster.
//
// The invariant: a run takes at most one place from others, and only for a sender
// that had none. So no source loses its only place so that another can hold more
// than one, and a source takes one place by claiming times, however many runs it
// sends and however large they are. Who holds a place is a key made with a salt of that one
// challenge, kept in a table apart from the results, returned by no route, and
// deleted with its salt when the board closes ("holders").

import { corsHeaders, json } from "./cors";
import type { Env } from "./env";
import { intVar, readBounded } from "./limits";

/** Largest accepted JSON body of a new race. */
export const MAX_RACE_BODY = 1024;
/** Longest run a board may allow, in frames (ten minutes at 60 Hz). */
export const MAX_LIMIT_FRAMES = 36_000;
/** Largest OPTIONS and INPUT EVENTS blocks of a run. Real ones are under 100 B. */
const MAX_OPTIONS = 4 * 1024;
const MAX_EVENTS = 32 * 1024;
/** Largest accepted run: ten minutes of input and the blocks around it. */
export const MAX_MOVIE = 53 + 4 + MAX_OPTIONS + MAX_LIMIT_FRAMES * 5 + 4 + MAX_EVENTS + 4;
/** Results kept and listed per board. */
export const BOARD_SIZE = 50;
/** Places one source may hold on a board. */
export const PLACES_PER_SOURCE = 3;
/** Bytes of runs kept per board. */
export const BOARD_BYTES = 4 * 1024 * 1024;

const DAY_MS = 86_400_000;
const HOUR_MS = 3_600_000;
/** A daily board takes results for an hour past midnight, for a run begun before it. */
const DAILY_GRACE_MS = HOUR_MS;
/** A race is open for a week. */
const RACE_OPEN_MS = 7 * DAY_MS;
/** Everything is deleted a week after its board closes. */
export const KEEP_MS = 7 * DAY_MS;

const CHALLENGE_ID = /^(?:d-\d{8}|r-[A-Z2-9]{8})$/;
const RESULT_ID = /^[0-9a-f]{32}$/;
const ROM = /^[0-9a-f]{64}$/;
/** The print of a machine (Challenge::print in race/challenge.rs): a name, not a proof. */
const MACHINE = /^[0-9a-f]{32}$/;
/** Printable ASCII without spaces; the client checks the grammar. */
const GOAL = /^[!-~]{1,256}$/;
/**
 * A display name: 1-16 of A-Z a-z 0-9 space _ and -, not starting or ending
 * with a space. Plain ASCII, so it cannot carry markup, a control character, a
 * direction override or a look-alike letter into anyone's window.
 */
export const NAME = /^[A-Za-z0-9_-](?:[A-Za-z0-9 _-]{0,14}[A-Za-z0-9_-])?$/;

/** What a board is a ranking of. */
export interface BoardKey {
  id: string;
  rom: string;
  epoch: number;
  goal: string;
  limit: number;
  /** v3.8.3: which machine it is run on. A ROM's hash leaves its header out, and two
   * copies with different headers make two machines. Absent in what an older RustyNES
   * sends, whose races and boards stay as they were. */
  machine?: string;
}

export type Refusal = { ok: false; status: number; error: string; retryAfter?: number };
export type Reply<T> = ({ ok: true } & T) | Refusal;

const refuse = (status: number, error: string): Refusal => ({ ok: false, status, error });

/** A plain decimal integer in range, or undefined. */
function int(raw: unknown, min: number, max: number): number | undefined {
  const text = typeof raw === "number" ? String(raw) : raw;
  if (typeof text !== "string" || !/^\d{1,9}$/.test(text)) return undefined;
  const n = Number(text);
  return n >= min && n <= max ? n : undefined;
}

/** The ROM, epoch, goal, limit and machine of a board, from untrusted values. */
function parseRules(get: (k: string) => unknown): Omit<BoardKey, "id"> | undefined {
  const rom = get("rom");
  const goal = get("goal");
  const epoch = int(get("epoch"), 1, 1_000_000);
  const limit = int(get("limit"), 1, MAX_LIMIT_FRAMES);
  if (typeof rom !== "string" || !ROM.test(rom)) return undefined;
  if (typeof goal !== "string" || !GOAL.test(goal)) return undefined;
  if (epoch === undefined || limit === undefined) return undefined;
  const machine = get("machine") ?? undefined;
  if (machine === undefined) return { rom, epoch, goal, limit };
  if (typeof machine !== "string" || !MACHINE.test(machine)) return undefined;
  return { rom, epoch, goal, limit, machine };
}

/** The movie format this service reads: `MOVIE_FORMAT_VERSION` in movie.rs. */
const MOVIE_FORMAT = 10;

/** The movie header, up to and with the frame width. */
const HEADER = 53;
/** Where a run's options start: after the header and their own length. */
const OPTIONS_AT = HEADER + 4;
/**
 * The shortest options: every fixed field and no Game Genie code. The board
 * description, when the run has one, follows them in the same block.
 */
const MIN_OPTIONS = 32;

/**
 * Whether `bytes` is a movie in a format from before {@link MOVIE_FORMAT}. It is
 * refused with that reason: a challenge is played on the current version, and
 * the other players could not check the run.
 */
export function isOldMovie(bytes: Uint8Array): boolean {
  if (bytes.byteLength < 10 || new TextDecoder().decode(bytes.subarray(0, 8)) !== "RNESMOV1") return false;
  return bytes[8] + bytes[9] * 256 < MOVIE_FORMAT;
}

/**
 * Whether `bytes` has the shape of a power-on `.rnm` of `frames` frames for
 * this ROM and epoch: the header of the movie format
 * (crates/rustynes-core/src/movie.rs, "On-wire layout"), the two
 * length-prefixed blocks within their limits, and a body that ends exactly
 * where those lengths say, so nothing can ride along after the run. Not
 * whether it replays.
 */
export function checkMovie(bytes: Uint8Array, rom: string, epoch: number, frames: number): boolean {
  if (bytes.byteLength < OPTIONS_AT) return false;
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const magic = "RNESMOV1";
  for (let i = 0; i < magic.length; i++) if (bytes[i] !== magic.charCodeAt(i)) return false;
  // The offsets below are format 10's, so another format cannot be checked.
  // (Format 9 had the same ones: its options were two bytes shorter, and they
  // are skipped by their stated length.)
  if (v.getUint16(8, true) !== MOVIE_FORMAT || v.getUint32(10, true) !== epoch) return false;
  // Flags: bit 0 is an embedded save state, which a seed challenge never has;
  // bit 1 is the board description.
  if ((bytes[15] & ~0x02) !== 0) return false;
  let sha = "";
  for (let i = 16; i < 48; i++) sha += bytes[i].toString(16).padStart(2, "0");
  if (sha !== rom || v.getUint32(48, true) !== frames || bytes[52] !== 5) return false;
  const options = v.getUint32(HEADER, true);
  const events = OPTIONS_AT + options + frames * 5;
  if (options < MIN_OPTIONS || options > MAX_OPTIONS || events + 4 > bytes.byteLength) return false;
  const length = v.getUint32(events, true);
  // After the events, only the re-record count. The optional attestation is
  // not sent: a run is checked by replaying it.
  return length <= MAX_EVENTS && events + 4 + length + 4 === bytes.byteLength;
}

const MESSAGES: Record<string, string> = {
  disabled: "Online challenges are switched off. Races you already have still work.",
  "bad-request": "The request is not a valid challenge request.",
  "bad-name": "A display name is 1-16 letters, digits, spaces, _ and -.",
  "bad-movie": "That file is not a RustyNES run of this challenge.",
  "old-version": "That run was recorded by an older version of RustyNES. Run the challenge again on this one.",
  "not-stock":
    "That run was made with Game Genie codes, a CPU overclock or extra scanlines. Online races are run on the stock console: switch them off and run it again.",
  "too-large": "The run is too large.",
  unknown: "That challenge or run does not exist, or has expired.",
  closed: "This challenge is closed.",
  "not-faster": "That run would not take a place: yours there are faster, or the board is full.",
  full: "The challenge service is full; try again later.",
  "rate-limited": "Too many requests from this address; try again later.",
  "daily-cap": "Today's limit is used up; try again after 00:00 UTC.",
};

/**
 * Whether a run that passed {@link checkMovie} declares help that nobody else in
 * the race has: Game Genie codes, a CPU overclock or extra scanlines. A race is
 * run on the stock console, and RustyNES itself refuses the same three
 * (`not_for_a_challenge` in crates/rustynes-frontend/src/race/challenge.rs).
 *
 * The places are those of `HardwareOptions::write_to` in movie format 10. The
 * runs in test/vectors/declared.json, which RustyNES's own tests write, hold
 * them to it. This reads what a run says of itself, so it stops a run made with
 * help by an honest program, not a file edited to hide it: whoever replays that
 * one finds that it does not reach the goal.
 */
export function declaresHelp(movie: Uint8Array): boolean {
  if (movie.byteLength < OPTIONS_AT + MIN_OPTIONS) return true;
  const extraScanlines = movie[OPTIONS_AT + 14] | movie[OPTIONS_AT + 15];
  const overclock = movie[OPTIONS_AT + 16];
  const codes = movie[OPTIONS_AT + 25];
  return extraScanlines !== 0 || overclock !== 1 || codes !== 0;
}

export async function handleChallenge(
  request: Request,
  env: Env,
  ip: string,
  cors: string | undefined,
  url: URL,
): Promise<Response> {
  const h = corsHeaders(cors, "GET, POST, OPTIONS");
  const answer = (r: Reply<object>): Response => {
    if (r.ok) {
      const { ok: _, ...body } = r;
      return json(200, body, h);
    }
    const extra: Record<string, string> = r.retryAfter ? { "Retry-After": String(r.retryAfter) } : {};
    return json(r.status, { error: r.error, message: MESSAGES[r.error] ?? "Refused." }, { ...h, ...extra });
  };
  if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: h });
  // The kill switch, before anything is read or any Durable Object reached.
  if (env.CHALLENGE_ENABLED !== "true") return answer(refuse(503, "disabled"));

  const path = url.pathname.slice("/challenge/".length);
  const store = env.BUDGET.getByName("challenge");
  const q = (k: string) => url.searchParams.get(k);
  const get = request.method === "GET";
  const post = request.method === "POST";

  if (path === "daily" && get) return answer(await store.challengeDaily(ip));

  if (path === "races" && post) {
    const body = await readBounded(request, MAX_RACE_BODY);
    if (!body) return answer(refuse(413, "too-large"));
    let raw: unknown;
    try {
      raw = JSON.parse(new TextDecoder().decode(body));
    } catch {
      raw = undefined;
    }
    const rules = raw && typeof raw === "object" ? parseRules((k) => (raw as Record<string, unknown>)[k]) : undefined;
    return answer(rules ? await store.challengeCreate(ip, rules) : refuse(400, "bad-request"));
  }

  if (path.startsWith("races/") && get) {
    const id = path.slice("races/".length);
    return answer(CHALLENGE_ID.test(id) ? await store.challengeRace(ip, id) : refuse(400, "bad-request"));
  }

  if (path === "results" && (get || post)) {
    const rules = parseRules(q);
    const id = q("id") ?? "";
    if (!rules || !CHALLENGE_ID.test(id)) return answer(refuse(400, "bad-request"));
    const key: BoardKey = { id, ...rules };
    if (get) return answer(await store.challengeResults(ip, key));
    const name = q("name") ?? "";
    if (!NAME.test(name)) return answer(refuse(400, "bad-name"));
    const frames = int(q("frames"), 1, key.limit);
    if (frames === undefined) return answer(refuse(400, "bad-request"));
    const movie = await readBounded(request, MAX_MOVIE);
    if (!movie) return answer(refuse(413, "too-large"));
    if (isOldMovie(movie)) return answer(refuse(400, "old-version"));
    if (!checkMovie(movie, key.rom, key.epoch, frames)) return answer(refuse(400, "bad-movie"));
    if (declaresHelp(movie)) return answer(refuse(400, "not-stock"));
    return answer(await store.challengeSubmit(ip, key, name, frames, movie));
  }

  if (path.startsWith("movies/") && get) {
    const id = path.slice("movies/".length);
    if (!RESULT_ID.test(id)) return answer(refuse(400, "bad-request"));
    const r = await store.challengeMovie(ip, id);
    if (!r.ok) return answer(r);
    return new Response(r.movie, {
      headers: {
        "Content-Type": "application/octet-stream",
        // Never rendered as a page, whatever its bytes.
        "X-Content-Type-Options": "nosniff",
        "Content-Disposition": "attachment; filename=run.rnm",
        "Cache-Control": "no-store",
        ...h,
      },
    });
  }
  return answer(refuse(404, "unknown"));
}

/** A race as it is given to a player. */
export type SharedRace = BoardKey & { seed: string; closesAt: number };

const randomHex = (n: number): string =>
  [...crypto.getRandomValues(new Uint8Array(n))].map((b) => b.toString(16).padStart(2, "0")).join("");

/** `r-` and 8 of 32 unambiguous characters: 40 random bits. */
function raceId(): string {
  const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
  return `r-${[...crypto.getRandomValues(new Uint8Array(8))].map((b) => alphabet[b & 31]).join("")}`;
}

/** A goal has no spaces, so a machine after it cannot be taken for a part of one. */
const boardOf = (k: BoardKey): string =>
  `${k.id} ${k.rom} ${k.epoch} ${k.limit} ${k.goal}${k.machine === undefined ? "" : ` ${k.machine}`}`;

interface ChallengeRow extends Record<string, SqlStorageValue> {
  id: string;
  seed: string;
  rom: string | null;
  epoch: number | null;
  goal: string | null;
  frames: number | null;
  closes: number;
  salt: string | null;
  machine: string | null;
}

interface Place extends Record<string, SqlStorageValue> {
  id: string;
  frames: number;
  size: number;
  who: string | null;
}

/**
 * The tables, inside the Budget object named "challenge". Every method is
 * synchronous, so a check and the write it guards cannot be interleaved with
 * another request; every value reaches SQL as a bound parameter.
 */
export class ChallengeBoard {
  private opened = false;

  constructor(
    private readonly sql: SqlStorage,
    private readonly env: Env,
  ) {}

  /** Whether this object holds challenge tables (the other instances do not). */
  static exists(sql: SqlStorage): boolean {
    return sql.exec("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'challenges'").toArray().length > 0;
  }

  /**
   * Create the tables on first use, and drop what the operator has hidden. Every
   * request passes here, and one time in an object's life is enough: a changed
   * setting is a new deployment, which starts the object again.
   */
  open(): this {
    if (this.opened) return this;
    this.sql.exec(
      `CREATE TABLE IF NOT EXISTS challenges (
         id TEXT PRIMARY KEY, seed TEXT NOT NULL, rom TEXT, epoch INTEGER, goal TEXT, frames INTEGER,
         closes INTEGER NOT NULL, expires INTEGER NOT NULL, salt TEXT, machine TEXT);
       CREATE TABLE IF NOT EXISTS results (
         id TEXT PRIMARY KEY, board TEXT NOT NULL, name TEXT NOT NULL, frames INTEGER NOT NULL,
         at INTEGER NOT NULL, size INTEGER NOT NULL, expires INTEGER NOT NULL, movie BLOB NOT NULL);
       CREATE TABLE IF NOT EXISTS holders (result TEXT PRIMARY KEY, challenge TEXT NOT NULL, who TEXT NOT NULL);
       CREATE INDEX IF NOT EXISTS results_board ON results (board, frames, at);`,
    );
    // A table from before v3.8.3 has no `machine`. Its races keep none.
    const known = this.sql.exec("SELECT 1 FROM pragma_table_info('challenges') WHERE name = 'machine'").toArray();
    if (known.length === 0) this.sql.exec("ALTER TABLE challenges ADD COLUMN machine TEXT");
    // CHALLENGE_HIDDEN: result ids, comma-separated. Deleted, not filtered, so
    // that hiding a run also frees its place and its bytes.
    for (const id of (this.env.CHALLENGE_HIDDEN ?? "").split(",").map((h) => h.trim())) {
      if (RESULT_ID.test(id)) this.drop(id);
    }
    this.opened = true;
    return this;
  }

  private drop(id: string): void {
    this.sql.exec("DELETE FROM results WHERE id = ?", id);
    this.sql.exec("DELETE FROM holders WHERE result = ?", id);
  }

  private find(id: string, now: number): ChallengeRow | undefined {
    return this.sql
      .exec<ChallengeRow>(
        "SELECT id, seed, rom, epoch, goal, frames, closes, salt, machine FROM challenges WHERE id = ? AND expires > ?",
        id,
        now,
      )
      .toArray()[0];
  }

  private insert(id: string, rules: Omit<BoardKey, "id"> | undefined, closes: number): void {
    this.sql.exec(
      `INSERT INTO challenges (id, seed, rom, epoch, goal, frames, closes, expires, salt, machine)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      id,
      randomHex(8),
      rules?.rom ?? null,
      rules?.epoch ?? null,
      rules?.goal ?? null,
      rules?.limit ?? null,
      closes,
      closes + KEEP_MS,
      randomHex(16),
      rules?.machine ?? null,
    );
  }

  /** The salt that names the holders of one challenge's places, while it is open. */
  salt(id: string, now: number): string | undefined {
    const c = this.find(id, now);
    return c && now < c.closes ? (c.salt ?? undefined) : undefined;
  }

  /** Today's challenge; its seed is drawn when the first player asks for it. */
  daily(now: number): Reply<{ id: string; seed: string; closesAt: number }> {
    const day = new Date(now).toISOString().slice(0, 10);
    const id = `d-${day.replaceAll("-", "")}`;
    if (!this.find(id, now)) this.insert(id, undefined, Date.parse(`${day}T00:00:00Z`) + DAY_MS + DAILY_GRACE_MS);
    const row = this.find(id, now);
    if (!row) return refuse(503, "full");
    return { ok: true, id, seed: row.seed, closesAt: Math.floor(row.closes / 1000) };
  }

  create(rules: Omit<BoardKey, "id">, now: number): Reply<SharedRace> {
    const id = raceId();
    // One in 2^40, and a row that has expired but is not swept yet counts too.
    if (this.find(id, 0)) return refuse(503, "full");
    this.insert(id, rules, now + RACE_OPEN_MS);
    // Whole, so that the creator needs no second request, which could be refused.
    return this.race(id, now);
  }

  race(id: string, now: number): Reply<SharedRace> {
    const r = this.find(id, now);
    if (!r || r.rom === null || r.epoch === null || r.goal === null || r.frames === null) return refuse(404, "unknown");
    const closesAt = Math.floor(r.closes / 1000);
    const race = { id, seed: r.seed, rom: r.rom, epoch: r.epoch, goal: r.goal, limit: r.frames, closesAt };
    return { ok: true, ...race, ...(r.machine === null ? {} : { machine: r.machine }) };
  }

  /** The challenge `key` names, if it exists and (for a race) has these rules. */
  private board(key: BoardKey, now: number): ChallengeRow | undefined {
    const r = this.find(key.id, now);
    if (!r) return undefined;
    const open = r.rom === null;
    const same =
      r.rom === key.rom &&
      r.epoch === key.epoch &&
      r.goal === key.goal &&
      r.frames === key.limit &&
      r.machine === (key.machine ?? null);
    return open || same ? r : undefined;
  }

  results(
    key: BoardKey,
    now: number,
  ): Reply<{ verified: false; seed: string; closesAt: number; results: Array<{ id: string; name: string; frames: number }> }> {
    const c = this.board(key, now);
    if (!c) return refuse(404, "unknown");
    const rows = this.sql
      .exec<{ id: string; name: string; frames: number }>(
        "SELECT id, name, frames FROM results WHERE board = ? AND expires > ? ORDER BY frames, at LIMIT ?",
        boardOf(key),
        now,
        BOARD_SIZE,
      )
      .toArray();
    const closesAt = Math.floor(c.closes / 1000);
    return { ok: true, verified: false, seed: c.seed, closesAt, results: rows };
  }

  /**
   * The places to clear so that `who` can add a run of `frames` frames and
   * `size` bytes, or undefined when there is no place for it. The rules and the
   * invariant they keep are in "A claimed time buys little", above.
   */
  private makeRoom(board: string, who: string, frames: number, size: number): Place[] | undefined {
    let places = this.sql
      .exec<Place>(
        `SELECT r.id, r.frames, r.size, h.who FROM results r LEFT JOIN holders h ON h.result = r.id
         WHERE r.board = ? ORDER BY r.frames, r.at`,
        board,
      )
      .toArray();
    const cleared: Place[] = [];
    const clear = (p: Place) => {
      cleared.push(p);
      places = places.filter((q) => q !== p);
    };
    const of = (w: string | null) => places.filter((p) => p.who === w);
    /** Give up the sender's own slowest place, if the new run is faster. */
    const replaceOwn = (): boolean => {
      const own = of(who).at(-1);
      // One for one: two runs for a larger one is not a better run.
      if (cleared.length > 0 || !own || frames >= own.frames) return false;
      clear(own);
      return true;
    };
    const hadPlace = of(who).length > 0;
    let tookOne = false;
    if (of(who).length >= PLACES_PER_SOURCE && !replaceOwn()) return undefined;
    const bytes = () => places.reduce((n, p) => n + p.size, 0);
    while (places.length >= BOARD_SIZE || bytes() + size > BOARD_BYTES) {
      if (hadPlace) {
        // `hadPlace`, not whether one is left: a sender that has just given its
        // own up must not then take someone else's.
        if (!replaceOwn()) return undefined;
        continue;
      }
      // One place from others, whichever it is and whatever is short.
      if (tookOne) return undefined;
      tookOne = true;
      // The source with the most places; among equals, the one whose slowest
      // run is the slowest (`places` is fastest first, so the last one seen).
      const most = places.reduce<Place[]>((a, p) => (of(p.who).length >= a.length ? of(p.who) : a), []);
      const last = most[most.length - 1];
      if (most.length === 1 && frames >= last.frames) return undefined;
      clear(last);
    }
    return cleared;
  }

  /**
   * Why a submission would be refused now, if it would. Anyone can make this
   * run as often as they like, so it reads one board and never every result;
   * the check of the space used in all is in `submit`, which is counted.
   */
  precheck(key: BoardKey, frames: number, size: number, who: string, now: number): Refusal | undefined {
    const place = this.place(key, frames, size, who, now);
    return "cleared" in place ? undefined : place;
  }

  /** The places a run would clear, and when its board closes; or why it is refused. */
  private place(
    key: BoardKey,
    frames: number,
    size: number,
    who: string,
    now: number,
  ): Refusal | { cleared: Place[]; closes: number } {
    const c = this.board(key, now);
    if (!c) return refuse(404, "unknown");
    // With no salt the holders' names are gone, and every place would seem to be
    // one source's.
    if (now >= c.closes || c.salt === null) return refuse(403, "closed");
    const cleared = this.makeRoom(boardOf(key), who, frames, size);
    return cleared ? { cleared, closes: c.closes } : refuse(409, "not-faster");
  }

  submit(
    key: BoardKey,
    name: string,
    frames: number,
    movie: Uint8Array,
    who: string,
    now: number,
  ): Reply<{ id: string }> {
    const place = this.place(key, frames, movie.byteLength, who, now);
    if (!("cleared" in place)) return place;
    const { cleared, closes } = place;
    const used =
      this.sql.exec<{ n: number }>("SELECT COALESCE(SUM(size), 0) AS n FROM results").one().n -
      cleared.reduce((n, p) => n + p.size, 0);
    const cap = intVar(this.env.CHALLENGE_MAX_STORED_MIB, 256, 0, 4096) * 1024 * 1024;
    if (used + movie.byteLength > cap) return refuse(503, "full");
    for (const old of cleared) this.drop(old.id);
    const id = randomHex(16);
    this.sql.exec(
      "INSERT INTO results (id, board, name, frames, at, size, expires, movie) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
      id,
      boardOf(key),
      name,
      frames,
      now,
      movie.byteLength,
      closes + KEEP_MS,
      movie,
    );
    this.sql.exec("INSERT INTO holders (result, challenge, who) VALUES (?, ?, ?)", id, key.id, who);
    return { ok: true, id };
  }

  movie(id: string, now: number): Reply<{ movie: ArrayBuffer }> {
    const row = this.sql
      .exec<{ movie: ArrayBuffer }>("SELECT movie FROM results WHERE id = ? AND expires > ?", id, now)
      .toArray()[0];
    return row ? { ok: true, movie: row.movie } : refuse(404, "unknown");
  }

  /**
   * Forget who holds the places of every closed board, with the salt that
   * named them, and delete what has expired. Returns how many rows are left.
   */
  sweep(now: number): number {
    this.sql.exec("DELETE FROM holders WHERE challenge IN (SELECT id FROM challenges WHERE closes <= ?)", now);
    this.sql.exec("UPDATE challenges SET salt = NULL WHERE closes <= ? AND salt IS NOT NULL", now);
    this.sql.exec("DELETE FROM results WHERE expires <= ?", now);
    this.sql.exec("DELETE FROM challenges WHERE expires <= ?", now);
    return this.sql
      .exec<{ n: number }>("SELECT (SELECT COUNT(*) FROM challenges) + (SELECT COUNT(*) FROM results) AS n")
      .one().n;
  }
}
