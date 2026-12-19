// SPDX-License-Identifier: GPL-3.0-or-later
//
// Same-seed races and the daily challenge (v3.8.0, T-GHOST-RACE, ADR 0053).
//
//   GET  /challenge/daily             today's id, seed and closing time
//   POST /challenge/races             create a race: {"rom","epoch","goal","limit"}
//   GET  /challenge/races/<id>        a race someone shared
//   GET  /challenge/results?<board>   the fastest results of one board
//   POST /challenge/results?<board>&name=&frames=   submit a run (.rnm body)
//   GET  /challenge/movies/<result>   one result's run
//
// where <board> is id, rom, epoch, goal and limit: two results are only ever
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

import { corsHeaders, json } from "./cors";
import type { Env } from "./env";
import { intVar } from "./limits";

/** Largest accepted run, in bytes: ten minutes is 180,000 bytes of input. */
export const MAX_MOVIE = 256 * 1024;
/** Largest accepted JSON body of a new race. */
export const MAX_RACE_BODY = 1024;
/** Longest run a board may allow, in frames (ten minutes at 60 Hz). */
export const MAX_LIMIT_FRAMES = 36_000;
/** Results kept and listed per board. */
export const BOARD_SIZE = 50;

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

/** The ROM, epoch, goal and limit of a board, from untrusted values. */
function parseRules(get: (k: string) => unknown): Omit<BoardKey, "id"> | undefined {
  const rom = get("rom");
  const goal = get("goal");
  const epoch = int(get("epoch"), 1, 1_000_000);
  const limit = int(get("limit"), 1, MAX_LIMIT_FRAMES);
  if (typeof rom !== "string" || !ROM.test(rom)) return undefined;
  if (typeof goal !== "string" || !GOAL.test(goal)) return undefined;
  if (epoch === undefined || limit === undefined) return undefined;
  return { rom, epoch, goal, limit };
}

/**
 * Whether `bytes` has the shape of a power-on `.rnm` of `frames` frames for
 * this ROM and epoch: the fixed header of the movie format
 * (crates/rustynes-core/src/movie.rs, "On-wire layout") and a body long enough
 * to hold the input it declares. Not whether it replays.
 */
export function checkMovie(bytes: Uint8Array, rom: string, epoch: number, frames: number): boolean {
  const HEADER = 53;
  if (bytes.byteLength < HEADER + 4 + frames * 5 + 4) return false;
  const v = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const magic = "RNESMOV1";
  for (let i = 0; i < magic.length; i++) if (bytes[i] !== magic.charCodeAt(i)) return false;
  if (v.getUint32(10, true) !== epoch) return false;
  // Flags: bit 0 is an embedded save state, which a seed challenge never has;
  // bit 1 is the board description.
  if ((bytes[15] & ~0x02) !== 0) return false;
  let sha = "";
  for (let i = 16; i < 48; i++) sha += bytes[i].toString(16).padStart(2, "0");
  return sha === rom && v.getUint32(48, true) === frames && bytes[52] === 5;
}

/** The body, or undefined as soon as it passes `max` bytes. */
async function readBounded(request: Request, max: number): Promise<Uint8Array | undefined> {
  if (!request.body) return new Uint8Array(0);
  const chunks: Uint8Array[] = [];
  let total = 0;
  // Read by hand: `arrayBuffer()` would hold all of a chunked body, which
  // declares no length, before its size could be checked.
  const reader = request.body.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > max) {
      await reader.cancel();
      return undefined;
    }
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let at = 0;
  for (const c of chunks) {
    out.set(c, at);
    at += c.byteLength;
  }
  return out;
}

const MESSAGES: Record<string, string> = {
  disabled: "Online challenges are switched off. Races you already have still work.",
  "bad-request": "The request is not a valid challenge request.",
  "bad-name": "A display name is 1-16 letters, digits, spaces, _ and -.",
  "bad-movie": "That file is not a RustyNES run of this challenge.",
  "too-large": "The run is too large.",
  unknown: "That challenge or run does not exist, or has expired.",
  closed: "This challenge is closed.",
  "not-faster": "The board is full of faster runs.",
  full: "The challenge service is full; try again later.",
  "rate-limited": "Too many requests from this address; try again later.",
  "daily-cap": "Today's limit is used up; try again after 00:00 UTC.",
};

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
    if (!checkMovie(movie, key.rom, key.epoch, frames)) return answer(refuse(400, "bad-movie"));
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

const randomHex = (n: number): string =>
  [...crypto.getRandomValues(new Uint8Array(n))].map((b) => b.toString(16).padStart(2, "0")).join("");

/** `r-` and 8 of 32 unambiguous characters: 40 random bits. */
function raceId(): string {
  const alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
  return `r-${[...crypto.getRandomValues(new Uint8Array(8))].map((b) => alphabet[b & 31]).join("")}`;
}

const boardOf = (k: BoardKey): string => `${k.id} ${k.rom} ${k.epoch} ${k.limit} ${k.goal}`;

interface ChallengeRow extends Record<string, SqlStorageValue> {
  id: string;
  seed: string;
  rom: string | null;
  epoch: number | null;
  goal: string | null;
  frames: number | null;
  closes: number;
}

/**
 * The tables, inside the Budget object named "challenge". Every method is
 * synchronous, so a check and the write it guards cannot be interleaved with
 * another request; every value reaches SQL as a bound parameter.
 */
export class ChallengeBoard {
  constructor(
    private readonly sql: SqlStorage,
    private readonly env: Env,
  ) {}

  /** Whether this object holds challenge tables (the other instances do not). */
  static exists(sql: SqlStorage): boolean {
    return sql.exec("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'challenges'").toArray().length > 0;
  }

  /** Create the tables on first use. */
  open(): this {
    this.sql.exec(
      `CREATE TABLE IF NOT EXISTS challenges (
         id TEXT PRIMARY KEY, seed TEXT NOT NULL, rom TEXT, epoch INTEGER, goal TEXT, frames INTEGER,
         closes INTEGER NOT NULL, expires INTEGER NOT NULL);
       CREATE TABLE IF NOT EXISTS results (
         id TEXT PRIMARY KEY, board TEXT NOT NULL, name TEXT NOT NULL, frames INTEGER NOT NULL,
         at INTEGER NOT NULL, size INTEGER NOT NULL, expires INTEGER NOT NULL, movie BLOB NOT NULL);
       CREATE INDEX IF NOT EXISTS results_board ON results (board, frames, at);`,
    );
    return this;
  }

  private find(id: string, now: number): ChallengeRow | undefined {
    return this.sql
      .exec<ChallengeRow>(
        "SELECT id, seed, rom, epoch, goal, frames, closes FROM challenges WHERE id = ? AND expires > ?",
        id,
        now,
      )
      .toArray()[0];
  }

  private insert(id: string, rules: Omit<BoardKey, "id"> | undefined, closes: number): void {
    this.sql.exec(
      "INSERT INTO challenges (id, seed, rom, epoch, goal, frames, closes, expires) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
      id,
      randomHex(8),
      rules?.rom ?? null,
      rules?.epoch ?? null,
      rules?.goal ?? null,
      rules?.limit ?? null,
      closes,
      closes + KEEP_MS,
    );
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

  create(rules: Omit<BoardKey, "id">, now: number): Reply<{ id: string }> {
    const id = raceId();
    if (this.find(id, now)) return refuse(503, "full"); // one in 2^40
    this.insert(id, rules, now + RACE_OPEN_MS);
    return { ok: true, id };
  }

  race(
    id: string,
    now: number,
  ): Reply<{ id: string; seed: string; rom: string; epoch: number; goal: string; limit: number; closesAt: number }> {
    const r = this.find(id, now);
    if (!r || r.rom === null || r.epoch === null || r.goal === null || r.frames === null) return refuse(404, "unknown");
    const closesAt = Math.floor(r.closes / 1000);
    return { ok: true, id, seed: r.seed, rom: r.rom, epoch: r.epoch, goal: r.goal, limit: r.frames, closesAt };
  }

  /** The challenge `key` names, if it exists and (for a race) has these rules. */
  private board(key: BoardKey, now: number): ChallengeRow | undefined {
    const r = this.find(key.id, now);
    if (!r) return undefined;
    const open = r.rom === null;
    const same = r.rom === key.rom && r.epoch === key.epoch && r.goal === key.goal && r.frames === key.limit;
    return open || same ? r : undefined;
  }

  /** Results an operator has hidden (CHALLENGE_HIDDEN: ids, comma-separated). */
  private hidden(id: string): boolean {
    return (this.env.CHALLENGE_HIDDEN ?? "").split(",").some((h) => h.trim() === id);
  }

  results(
    key: BoardKey,
    now: number,
  ): Reply<{ verified: false; closesAt: number; results: Array<{ id: string; name: string; frames: number }> }> {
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
    return { ok: true, verified: false, closesAt, results: rows.filter((r) => !this.hidden(r.id)) };
  }

  /** Why a submission would be refused now, if it would. */
  precheck(key: BoardKey, frames: number, size: number, now: number): Refusal | undefined {
    const c = this.board(key, now);
    if (!c) return refuse(404, "unknown");
    if (now >= c.closes) return refuse(403, "closed");
    const slowest = this.sql
      .exec<{ frames: number }>(
        "SELECT frames FROM results WHERE board = ? ORDER BY frames, at LIMIT 1 OFFSET ?",
        boardOf(key),
        BOARD_SIZE - 1,
      )
      .toArray()[0];
    if (slowest && frames >= slowest.frames) return refuse(409, "not-faster");
    const used = this.sql.exec<{ n: number }>("SELECT COALESCE(SUM(size), 0) AS n FROM results").one().n;
    const cap = intVar(this.env.CHALLENGE_MAX_STORED_MIB, 64, 0, 4096) * 1024 * 1024;
    if (used + size > cap) return refuse(503, "full");
    return undefined;
  }

  submit(key: BoardKey, name: string, frames: number, movie: Uint8Array, now: number): Reply<{ id: string }> {
    const why = this.precheck(key, frames, movie.byteLength, now);
    if (why) return why;
    const closes = this.board(key, now)?.closes ?? now;
    const id = randomHex(16);
    const board = boardOf(key);
    this.sql.exec(
      "INSERT INTO results (id, board, name, frames, at, size, expires, movie) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
      id,
      board,
      name,
      frames,
      now,
      movie.byteLength,
      closes + KEEP_MS,
      movie,
    );
    this.sql.exec(
      "DELETE FROM results WHERE id IN (SELECT id FROM results WHERE board = ? ORDER BY frames, at LIMIT -1 OFFSET ?)",
      board,
      BOARD_SIZE,
    );
    return { ok: true, id };
  }

  movie(id: string, now: number): Reply<{ movie: ArrayBuffer }> {
    const row = this.sql
      .exec<{ movie: ArrayBuffer }>("SELECT movie FROM results WHERE id = ? AND expires > ?", id, now)
      .toArray()[0];
    return row && !this.hidden(id) ? { ok: true, movie: row.movie } : refuse(404, "unknown");
  }

  /** Delete what has expired; returns how many rows are left. */
  sweep(now: number): number {
    this.sql.exec("DELETE FROM results WHERE expires <= ?", now);
    this.sql.exec("DELETE FROM challenges WHERE expires <= ?", now);
    return this.sql
      .exec<{ n: number }>("SELECT (SELECT COUNT(*) FROM challenges) + (SELECT COUNT(*) FROM results) AS n")
      .one().n;
  }
}
