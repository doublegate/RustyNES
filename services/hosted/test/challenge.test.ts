// SPDX-License-Identifier: GPL-3.0-or-later
//
// Same-seed races and the daily challenge (T-GHOST-RACE): the routes, every
// bound, the sweep and the kill switch. The limits are the test values in
// vitest.config.ts (3 runs and 2 new races per address per hour, 12 reads per
// address per minute, 1 MiB stored); wrangler.jsonc holds the deployed ones.

import { env, exports } from "cloudflare:workers";
import { runDurableObjectAlarm, runInDurableObject } from "cloudflare:test";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../src/index";
import type { Budget } from "../src/budget";
import { BOARD_BYTES, BOARD_SIZE, ChallengeBoard, KEEP_MS, MAX_MOVIE, MAX_RACE_BODY, NAME, checkMovie, declaresHelp, handleChallenge } from "../src/challenge";
import type { Env } from "../src/env";
import declared from "./vectors/declared.json";
import run from "./vectors/run.json";
import { sleep, slowDigests } from "./helpers";

const ROM = "ab".repeat(32);
const RULES = { rom: ROM, epoch: 14, goal: "0xH0015=1", limit: 3600 };
const stub = () => env.BUDGET.getByName("challenge");

let ipSeq = 0;
const freshIp = () => `198.51.${100 + Math.floor(++ipSeq / 250)}.${ipSeq % 250}`;

/**
 * A well-shaped power-on movie of `frames` frames (its input is all zeros):
 * header, options, input, events and re-record count, and nothing after. The
 * options are zeros but for the CPU speed, whose stock value is 1.
 */
function movie(
  frames: number,
  o: { rom?: string; epoch?: number; flags?: number; options?: number; events?: number; extra?: number } = {},
): Uint8Array {
  const options = o.options ?? 62;
  const events = o.events ?? 4;
  const b = new Uint8Array(53 + 4 + options + frames * 5 + 4 + events + 4 + (o.extra ?? 0));
  const v = new DataView(b.buffer);
  v.setUint32(53, options, true);
  v.setUint32(53 + 4 + options + frames * 5, events, true);
  b.set(new TextEncoder().encode("RNESMOV1"));
  v.setUint16(8, 10, true);
  v.setUint32(10, o.epoch ?? RULES.epoch, true);
  b[15] = o.flags ?? 2;
  const rom = o.rom ?? ROM;
  for (let i = 0; i < 32; i++) b[16 + i] = Number.parseInt(rom.slice(i * 2, i * 2 + 2), 16);
  v.setUint32(48, frames, true);
  b[52] = 5;
  if (options > 16) b[57 + 16] = 1;
  return b;
}

/** `m` with another format version in its header. */
const formatted = (version: number, m: Uint8Array): Uint8Array => {
  new DataView(m.buffer).setUint16(8, version, true);
  return m;
};

const url = (path: string, query: Record<string, string | number> = {}) => {
  const u = new URL(`https://hosted.test/challenge/${path}`);
  for (const [k, v] of Object.entries(query)) u.searchParams.set(k, String(v));
  return u.toString();
};
const get = (path: string, query = {}, ip = freshIp()) =>
  exports.default.fetch(url(path, query), { headers: { "CF-Connecting-IP": ip } });
const create = (body: unknown, ip = freshIp()) =>
  exports.default.fetch(url("races"), {
    method: "POST",
    headers: { "CF-Connecting-IP": ip },
    body: typeof body === "string" ? body : JSON.stringify(body),
  });
const submit = (id: string, frames: number, o: { name?: string; body?: BodyInit; ip?: string; rules?: object } = {}) =>
  exports.default.fetch(url("results", { id, ...RULES, ...o.rules, name: o.name ?? "Ada", frames }), {
    method: "POST",
    headers: { "CF-Connecting-IP": o.ip ?? freshIp() },
    body: o.body ?? movie(frames),
  });
// biome-ignore lint: the tests read fields of known answers
const body = async (r: Response): Promise<any> => r.json();
const daily = async (): Promise<string> => (await body(await get("daily"))).id;
const board = async (id: string, rules = {}) => body(await get("results", { id, ...RULES, ...rules }));
// Ten years ahead: an alarm set from a mocked clock in the past would be due at
// once, and the runtime would run it in the middle of the test.
const at = (ms: number) => vi.spyOn(Date, "now").mockReturnValue(ms);
const inStore = <T>(f: (b: Budget, s: DurableObjectState) => Promise<T> | T) => runInDurableObject(stub(), f);
const count = (table: string) =>
  inStore((_b, s) => s.storage.sql.exec<{ n: number }>(`SELECT COUNT(*) AS n FROM ${table}`).one().n);

/** Make the object open its tables again, as a new one would. */
const reopen = (b: Budget) => {
  (b as unknown as { challengeBoard?: unknown }).challengeBoard = undefined;
};

/** Run `f` with some of the object's vars changed, as a new deployment would. */
async function withEnv(vars: Partial<Env>, f: () => Promise<void>): Promise<void> {
  const set = (e: Env) =>
    inStore((b) => {
      (b as unknown as { env: Env }).env = e;
      reopen(b);
    });
  await set({ ...(env as unknown as Env), ...vars });
  try {
    await f();
  } finally {
    await set(env as unknown as Env);
  }
}

beforeEach(async () => {
  await inStore(async (b, s) => {
    await s.storage.deleteAll();
    await s.storage.deleteAlarm();
    reopen(b);
    // The in-memory read counter would otherwise carry over.
    const reads = b as unknown as { challengeReads?: unknown; challengeNetReads?: unknown };
    reads.challengeReads = undefined;
    reads.challengeNetReads = undefined;
  });
});
afterEach(() => vi.restoreAllMocks());

describe("daily challenge", () => {
  it("gives everyone the same id and seed for a UTC day, and another the next", async () => {
    const clock = at(Date.UTC(2036, 11, 18, 12));
    const a = await body(await get("daily"));
    const b = await body(await get("daily"));
    expect(a).toEqual(b);
    expect(a.id).toBe("d-20361218");
    expect(a.seed).toMatch(/^[0-9a-f]{16}$/);
    // An hour past midnight, so a run begun at 23:55 can still be sent.
    expect(a.closesAt).toBe(Date.UTC(2036, 11, 19, 1) / 1000);
    clock.mockReturnValue(Date.UTC(2036, 11, 19, 0, 0, 1));
    const next = await body(await get("daily"));
    expect(next.id).toBe("d-20361219");
    expect(next.seed).not.toBe(a.seed);
  });

  it("is swept even if nobody sends a run: the first read arms the alarm", async () => {
    expect(await inStore((_b, s) => s.storage.getAlarm())).toBeNull();
    const before = Date.now();
    await daily();
    const alarm = await inStore((_b, s) => s.storage.getAlarm());
    expect(alarm).toBeGreaterThanOrEqual(before + 3_600_000);
    expect(alarm).toBeLessThanOrEqual(Date.now() + 3_600_000);
  });

  it("takes yesterday's runs for an hour after midnight, then closes", async () => {
    const clock = at(Date.UTC(2036, 11, 18, 23, 55));
    const id = await daily();
    clock.mockReturnValue(Date.UTC(2036, 11, 19, 0, 59));
    expect((await submit(id, 100)).status).toBe(200);
    clock.mockReturnValue(Date.UTC(2036, 11, 19, 1));
    const late = await submit(id, 90);
    expect([late.status, (await body(late)).error]).toEqual([403, "closed"]);
    expect((await board(id)).results).toHaveLength(1);
  });
});

describe("shared races", () => {
  it("creates a race anyone with the id can fetch, with a server-drawn seed", async () => {
    const made = await body(await create(RULES));
    expect(made.id).toMatch(/^r-[A-Z2-9]{8}$/);
    const race = await body(await get(`races/${made.id}`));
    expect(made).toEqual(race);
    expect((await board(made.id)).seed).toBe(race.seed);
    expect(race).toMatchObject({ id: made.id, ...RULES });
    expect(race.seed).toMatch(/^[0-9a-f]{16}$/);
    expect(await body(await get(`races/${made.id}`))).toEqual(race);
  });

  it("keeps a race's rules: another ROM, epoch, goal or limit has no board there", async () => {
    const { id } = await body(await create(RULES));
    expect((await submit(id, 100)).status).toBe(200);
    for (const rules of [{ rom: "cd".repeat(32) }, { epoch: 15 }, { goal: "0xH0000=0" }, { limit: 3599 }]) {
      const o = { rules, body: movie(100, rules) };
      expect((await submit(id, 100, o)).status, JSON.stringify(rules)).toBe(404);
      expect((await get("results", { id, ...RULES, ...rules })).status).toBe(404);
    }
  });

  it("keeps a race's machine, and the races and boards of versions that name none", async () => {
    const machine = "0f".repeat(16);
    const made = await body(await create({ ...RULES, machine }));
    expect(made).toMatchObject({ ...RULES, machine });
    expect(await body(await get(`races/${made.id}`))).toMatchObject({ machine });
    // Its board is asked for with it, and is no other's.
    for (const rules of [{}, { machine: "1f".repeat(16) }]) {
      expect((await submit(made.id, 100, { rules })).status).toBe(404);
      expect((await get("results", { id: made.id, ...RULES, ...rules })).status).toBe(404);
    }
    expect((await submit(made.id, 100, { rules: { machine } })).status).toBe(200);
    expect((await board(made.id, { machine })).results).toHaveLength(1);

    const old = await body(await create(RULES));
    expect(old).not.toHaveProperty("machine");
    expect((await submit(old.id, 100)).status).toBe(200);
    expect((await submit(old.id, 100, { rules: { machine } })).status).toBe(404);

    // The daily has a board for each.
    const day = await daily();
    await submit(day, 100);
    await submit(day, 90, { rules: { machine } });
    expect((await board(day)).results.map((r: { frames: number }) => r.frames)).toEqual([100]);
    expect((await board(day, { machine })).results.map((r: { frames: number }) => r.frames)).toEqual([90]);

    for (const bad of ["", "0F".repeat(16), "0f".repeat(15), 7, null]) {
      const status = (await create({ ...RULES, machine: bad })).status;
      expect(status, JSON.stringify(bad)).toBe(bad === null ? 200 : 400);
    }
  });

  it("adds the machine to a table from before, whose races go on", async () => {
    const id = "r-OLDRACE2";
    await runInDurableObject(env.BUDGET.getByName("old-table"), async (_o, state) => {
      const sql = state.storage.sql;
      sql.exec(`CREATE TABLE challenges (
        id TEXT PRIMARY KEY, seed TEXT NOT NULL, rom TEXT, epoch INTEGER, goal TEXT, frames INTEGER,
        closes INTEGER NOT NULL, expires INTEGER NOT NULL, salt TEXT)`);
      const now = Date.now();
      const { rom, epoch, goal, limit } = RULES;
      sql.exec("INSERT INTO challenges VALUES (?, '07', ?, ?, ?, ?, ?, ?, 's')", id, rom, epoch, goal, limit, now + 1e6, now + 1e7);
      for (let i = 0; i < 2; i++) {
        const challenges = new ChallengeBoard(sql, env).open();
        const race = challenges.race(id, now);
        expect(race).toMatchObject({ ok: true, ...RULES });
        expect(race).not.toHaveProperty("machine");
        expect(challenges.results({ id, ...RULES }, now).ok).toBe(true);
      }
    });
  });

  it("refuses a malformed race", async () => {
    for (const bad of [
      "not json",
      "null",
      "[]",
      {},
      { ...RULES, rom: "AB".repeat(32) },
      { ...RULES, rom: ROM.slice(1) },
      { ...RULES, epoch: -1 },
      { ...RULES, epoch: 1.5 },
      { ...RULES, goal: "" },
      { ...RULES, goal: "a b" },
      { ...RULES, goal: "x".repeat(257) },
      { ...RULES, goal: ["0xH0000=1"] },
      { ...RULES, limit: 0 },
      { ...RULES, limit: 36001 },
      { ...RULES, limit: "1e3" },
    ]) {
      expect((await create(bad)).status, JSON.stringify(bad)).toBe(400);
    }
    expect((await create(JSON.stringify(RULES).padEnd(MAX_RACE_BODY + 1))).status).toBe(413);
    expect((await get("races/r-00000000")).status).toBe(400);
    expect((await get("races/r-ABCDEFGH")).status).toBe(404);
    // The daily challenge is not a race with rules of its own.
    expect((await get(`races/${await daily()}`)).status).toBe(404);
  });
});

describe("results", () => {
  it("lists a board fastest first, says it is unverified, and serves the exact run", async () => {
    const id = await daily();
    const run = movie(90);
    run[60] = 0x81;
    for (const [name, frames] of [["Slow", 120], ["Fast", 90], ["Mid_1", 100]] as const) {
      expect((await submit(id, frames, { name, body: frames === 90 ? run : movie(frames) })).status).toBe(200);
    }
    const b = await board(id);
    expect(b.verified).toBe(false);
    expect(b.results.map((r: { name: string }) => r.name)).toEqual(["Fast", "Mid_1", "Slow"]);
    // Nothing about the sender leaves the service.
    expect(Object.keys(b.results[0]).sort()).toEqual(["frames", "id", "name"]);
    const got = await get(`movies/${b.results[0].id}`);
    expect(got.headers.get("Content-Type")).toBe("application/octet-stream");
    expect(got.headers.get("X-Content-Type-Options")).toBe("nosniff");
    expect(got.headers.get("Content-Disposition")).toContain("attachment");
    expect(new Uint8Array(await got.arrayBuffer())).toEqual(run);
    expect((await get(`movies/${"0".repeat(32)}`)).status).toBe(404);
    expect((await get("movies/nope")).status).toBe(400);
  });

  it("keeps boards of different rules apart", async () => {
    const id = await daily();
    await submit(id, 100);
    const other = "cd".repeat(32);
    await submit(id, 50, { rules: { rom: other }, body: movie(50, { rom: other }) });
    expect((await board(id)).results).toHaveLength(1);
    expect((await board(id, { rom: other })).results[0].frames).toBe(50);
    expect((await board(id, { goal: "0xH0000=0" })).results).toHaveLength(0);
  });

  it("stores no address beside a result", async () => {
    await submit(await daily(), 100, { ip: "198.51.100.251" });
    const cols = await inStore((_b, s) => s.storage.sql.exec("SELECT * FROM results").columnNames);
    expect(cols).toEqual(["id", "board", "name", "frames", "at", "size", "expires", "movie"]);
  });

  it("accepts only display names that are safe to show anywhere", async () => {
    for (const ok of ["A", "Ada", "a b", "x_-9", "1234567890123456"]) expect(NAME.test(ok), ok).toBe(true);
    const id = await daily();
    for (const bad of ["", " a", "a ", "12345678901234567", "<b>", "a\nb", "a\u202eb", "Аda", "a&b", "a'--", "\u{1F600}"]) {
      const r = await submit(id, 100, { name: bad });
      expect([r.status, (await body(r)).error], JSON.stringify(bad)).toEqual([400, "bad-name"]);
    }
    expect((await board(id)).results).toHaveLength(0);
  });

  it("treats a goal as data, not as SQL", async () => {
    const goal = "0xH0000=1');DROP/**/TABLE/**/results;--";
    const { id } = await body(await create({ ...RULES, goal }));
    expect((await submit(id, 100, { rules: { goal } })).status).toBe(200);
    expect((await board(id, { goal })).results).toHaveLength(1);
  });

  it("takes what RustyNES writes (its tests keep vectors/run.json)", async () => {
    const bytes = Uint8Array.from(run.movie.match(/../g) ?? [], (h) => Number.parseInt(h, 16));
    const rules = { rom: run.rom, epoch: run.epoch };
    const r = await submit(await daily(), run.frames, { rules, body: bytes });
    expect(r.status).toBe(200);
  });

  it("refuses a run that declares codes, an overclock or extra scanlines (RustyNES's tests keep vectors/declared.json)", async () => {
    const rules = { rom: declared.rom, epoch: declared.epoch };
    const id = await daily();
    let taken = 0;
    for (const { declares, taken: ok, movie: hex } of declared.runs) {
      const bytes = Uint8Array.from(hex.match(/../g) ?? [], (h) => Number.parseInt(h, 16));
      expect(checkMovie(bytes, declared.rom, declared.epoch, declared.frames), declares).toBe(true);
      const r = await submit(id, declared.frames, { rules, body: bytes });
      if (ok) {
        taken++;
        expect(r.status, declares).toBe(200);
      } else {
        const { error, message } = await body(r);
        expect([r.status, error], declares).toEqual([400, "not-stock"]);
        expect(message).toMatch(/Game Genie/);
      }
    }
    // A speed of 0 is no speed, and a file cut short declares nothing.
    const stopped = movie(100);
    expect(declaresHelp(stopped)).toBe(false);
    stopped[57 + 16] = 0;
    expect(declaresHelp(stopped)).toBe(true);
    expect(declaresHelp(stopped.slice(0, 60))).toBe(true);
    expect(taken).toBeGreaterThan(0);
    expect(declared.runs.length).toBeGreaterThan(taken);
    expect(await count("results")).toBe(taken);
  });

  it("says that a run in an older file format is from an older version", async () => {
    const id = await daily();
    // What v3.7.6 writes: format 9, whose options are two bytes shorter.
    for (const old of [formatted(9, movie(100, { options: 60 })), formatted(9, movie(100, { options: 60, epoch: 13 }))]) {
      const r = await submit(id, 100, { body: old });
      const { error, message } = await body(r);
      expect([r.status, error]).toEqual([400, "old-version"]);
      expect(message).toMatch(/older version/);
    }
    expect((await submit(id, 100)).status).toBe(200);
  });

  it("refuses a body that is not a run of the stated ROM, epoch and length", async () => {
    const good = movie(100);
    expect(checkMovie(good, ROM, RULES.epoch, 100)).toBe(true);
    expect(checkMovie(movie(100, { options: 4096, events: 32 * 1024 }), ROM, RULES.epoch, 100)).toBe(true);
    const poke = (i: number, v: number) => {
      const b = movie(100);
      b[i] = v;
      return b;
    };
    const bad: Array<[string, Uint8Array]> = [
      ["empty", new Uint8Array(0)],
      ["magic", poke(0, 0x52 ^ 1)],
      ["epoch", movie(100, { epoch: 12 })],
      ["a later file format", formatted(11, movie(100))],
      ["rom", movie(100, { rom: "cd".repeat(32) })],
      ["save state", movie(100, { flags: 3 })],
      ["unknown flag", movie(100, { flags: 4 })],
      ["length", movie(99, { extra: 5 })],
      ["frame width", poke(52, 3)],
      ["truncated", good.slice(0, -1)],
      ["one byte over", movie(100, { extra: 1 })],
      ["a passenger", movie(100, { extra: 5000 })],
      ["no options", movie(100, { options: 0 })],
      ["options cut short", movie(100, { options: 31 })],
      ["oversized options", movie(100, { options: 4097 })],
      ["oversized events", movie(100, { events: 32 * 1024 + 1 })],
      ["options past the end", movie(100, { options: 0 }).map((x, i) => (i === 53 ? 255 : x))],
    ];
    const id = await daily();
    for (const [what, b] of bad) {
      const r = await submit(id, 100, { body: b as BodyInit });
      expect([r.status, (await body(r)).error], what).toEqual([400, "bad-movie"]);
    }
    for (const frames of [0, -1, 1.5, RULES.limit + 1]) {
      expect((await submit(id, frames, { body: good as BodyInit })).status, String(frames)).toBe(400);
    }
    expect((await submit("d-20200101", 100)).status).toBe(404);
    expect(await count("results")).toBe(0);
  });
});

describe("bounds", () => {
  it("refuses an oversized run, with or without a declared length", async () => {
    const id = await daily();
    const big = movie(100, { extra: MAX_MOVIE });
    expect((await submit(id, 100, { body: big as BodyInit })).status).toBe(413);
    let sent = 0;
    const endless = new ReadableStream<Uint8Array>({
      pull(c) {
        sent += 64 * 1024;
        // Bounded, in case the limit under test is missing.
        if (sent > 8 * MAX_MOVIE) c.close();
        else c.enqueue(new Uint8Array(64 * 1024));
      },
    });
    const req = new Request(url("results", { id, ...RULES, name: "Ada", frames: 100 }), { method: "POST", body: endless });
    expect(req.headers.get("Content-Length")).toBeNull();
    const r = await handleChallenge(req, env as unknown as Env, freshIp(), undefined, new URL(req.url));
    expect(r.status).toBe(413);
    expect(sent).toBeLessThan(2 * MAX_MOVIE);
  });

  it("limits runs per address per hour, and frees the address after it", async () => {
    const t0 = Date.UTC(2036, 11, 18, 3);
    const clock = at(t0);
    const id = await daily();
    const ip = freshIp();
    for (let i = 0; i < 3; i++) expect((await submit(id, 100 + i, { ip })).status).toBe(200);
    const over = await submit(id, 50, { ip });
    expect([over.status, (await body(over)).error]).toEqual([429, "rate-limited"]);
    expect(Number(over.headers.get("Retry-After"))).toBe(3600);
    expect((await submit(id, 50)).status).toBe(200);
    clock.mockReturnValue(t0 + 3_600_000);
    expect((await submit(id, 49, { ip })).status).toBe(200);
  });

  it("caps runs per UTC day across every address", async () => {
    const id = await daily();
    await inStore((b) => {
      const o = b as unknown as { env: Env };
      o.env = { ...o.env, CHALLENGE_DAILY_RESULTS: "2" };
    });
    expect((await submit(id, 100)).status).toBe(200);
    expect((await submit(id, 101)).status).toBe(200);
    const over = await submit(id, 102);
    expect([over.status, (await body(over)).error]).toEqual([503, "daily-cap"]);
    await inStore((b) => {
      (b as unknown as { env: Env }).env = env as unknown as Env;
    });
  });

  it("limits the requests of one IPv6 /48, however many /64s they come from", async () => {
    const from = (n: number) => `2001:db8:77:${n.toString(16)}::1`;
    const codes: number[] = [];
    await withEnv({ CHALLENGE_READS_PER_V6_NET_PER_MINUTE: "24" }, async () => {
      for (let n = 0; n < 25; n++) codes.push((await get("daily", {}, from(n))).status);
      expect(codes).toEqual([...Array(24).fill(200), 429]);
      expect((await get("daily", {}, "2001:db8:78::1")).status).toBe(200);
      expect((await get("daily")).status).toBe(200);
    });
    // "0" is off, as for the other limits on a /48.
    await withEnv({ CHALLENGE_READS_PER_V6_NET_PER_MINUTE: "0" }, async () => {
      expect((await get("daily", {}, from(99))).status).toBe(200);
    });
  });

  it("counts a refused race request as a request, in memory", async () => {
    const ip = freshIp();
    for (let i = 0; i < 12; i++) await create(RULES, ip);
    const r = await get("daily", {}, ip);
    expect([r.status, r.headers.get("Retry-After")]).toEqual([429, "60"]);
  });

  it("limits new races per address and per day", async () => {
    const ip = freshIp();
    expect((await create(RULES, ip)).status).toBe(200);
    expect((await create(RULES, ip)).status).toBe(200);
    expect((await create(RULES, ip)).status).toBe(429);
    expect(await count("challenges")).toBe(2);
    await inStore((b) => {
      const o = b as unknown as { env: Env };
      o.env = { ...o.env, CHALLENGE_DAILY_RACES: "2" };
    });
    expect((await create(RULES)).status).toBe(503);
    await inStore((b) => {
      (b as unknown as { env: Env }).env = env as unknown as Env;
    });
  });

  it("limits reads per address per minute, on every read route", async () => {
    const t0 = Date.UTC(2036, 11, 18, 3);
    const clock = at(t0);
    const ip = freshIp();
    const id = (await body(await get("daily", {}, ip))).id;
    for (let i = 1; i < 12; i++) expect((await get("results", { id, ...RULES }, ip)).status).toBe(200);
    for (const [path, q] of [
      ["daily", {}],
      ["races/r-ABCDEFGH", {}],
      ["results", { id, ...RULES }],
      [`movies/${"0".repeat(32)}`, {}],
    ] as const) {
      expect((await get(path, q, ip)).status, path).toBe(429);
    }
    expect((await submit(id, 100, { ip })).status).toBe(429);
    expect((await get("daily")).status).toBe(200);
    clock.mockReturnValue(t0 + 60_000);
    expect((await get("daily", {}, ip)).status).toBe(200);
  });

  it("keeps the best of a board and refuses a run that could not be listed", async () => {
    const id = await daily();
    const key = { id, ...RULES };
    await inStore((b) => {
      const store = (b as unknown as { board: () => import("../src/challenge").ChallengeBoard }).board();
      for (let i = 0; i < BOARD_SIZE; i++) {
        const frames = 200 + i;
        expect(store.submit(key, "Bot", frames, movie(frames), `who-${i}`, Date.now()).ok).toBe(true);
      }
    });
    const slow = await submit(id, 200 + BOARD_SIZE - 1);
    expect([slow.status, (await body(slow)).error]).toEqual([409, "not-faster"]);
    // Refused before it was counted: no hourly window was written.
    const windows = await inStore(async (_b, s) => (await s.storage.list({ prefix: "ch-ip:" })).size);
    expect(windows).toBe(0);
    expect((await submit(id, 150, { name: "Ada" })).status).toBe(200);
    expect(await count("results")).toBe(BOARD_SIZE);
    const b = await board(id);
    expect(b.results[0].name).toBe("Ada");
    expect(b.results.at(-1).frames).toBe(200 + BOARD_SIZE - 2);
  });

  it("one source cannot fill a board with invented times, whatever address it sends from", async () => {
    const id = await daily();
    const limits = { CHALLENGE_RESULTS_PER_IP_PER_HOUR: "1000", CHALLENGE_RESULTS_PER_NET_PER_DAY: "1000" };
    await withEnv(limits, async () => {
      for (let i = 0; i < BOARD_SIZE + 5; i++) {
        // A new /64 of the same /48 each time, and an impossible time.
        await submit(id, 1 + (i % 3), { name: "Bot", ip: `2001:db8:1:${i.toString(16)}::1` });
      }
      expect((await board(id)).results).toHaveLength(3);
      expect((await submit(id, 3000, { name: "Ada" })).status).toBe(200);
      expect((await board(id)).results.at(-1).name).toBe("Ada");
      // Its own places it may still improve, and only those.
      const worse = await submit(id, 3, { ip: "2001:db8:1:ffff::1" });
      expect([worse.status, (await body(worse)).error]).toEqual([409, "not-faster"]);
    });
  });

  it("a better run takes the submitter's own slowest place", async () => {
    const id = await daily();
    const ip = freshIp();
    for (const n of [300, 310, 320]) expect((await submit(id, n, { ip })).status).toBe(200);
    await withEnv({ CHALLENGE_RESULTS_PER_IP_PER_HOUR: "100" }, async () => {
      expect((await submit(id, 305, { ip })).status).toBe(200);
    });
    expect((await board(id)).results.map((r: { frames: number }) => r.frames)).toEqual([300, 305, 310]);
  });

  it("a full board makes room from whoever holds the most, not from the slowest", async () => {
    const id = await daily();
    const key = { id, ...RULES };
    await inStore((b) => {
      const store = (b as unknown as { board: () => import("../src/challenge").ChallengeBoard }).board();
      // 24 sources with two invented times each, and two honest single runs.
      for (let i = 0; i < 24; i++) for (const f of [1, 2]) store.submit(key, "Bot", f, movie(f), `bot-${i}`, Date.now());
      for (const f of [2000, 2001]) store.submit(key, "Honest", f, movie(f), `honest-${f}`, Date.now());
    });
    expect((await submit(id, 3000, { name: "Late" })).status).toBe(200);
    const names = (await board(id)).results.map((r: { name: string }) => r.name);
    expect(names).toHaveLength(BOARD_SIZE);
    expect(names.filter((n: string) => n === "Honest")).toHaveLength(2);
    expect(names).toContain("Late");
  });

  it("a source that has a place cannot take another source's only one", async () => {
    const id = await daily();
    const key = { id, ...RULES };
    await inStore((b) => {
      const store = (b as unknown as { board: () => import("../src/challenge").ChallengeBoard }).board();
      for (let i = 0; i < BOARD_SIZE; i++) {
        expect(store.submit(key, "One", 2000 + i, movie(2000 + i), `who-${i}`, Date.now()).ok).toBe(true);
      }
    });
    const ip = freshIp();
    const codes = [];
    for (const frames of [3, 2, 1]) codes.push((await submit(id, frames, { name: "Bot", ip })).status);
    expect(codes).toEqual([200, 200, 200]); // each replaces its own last
    const after = (await board(id)).results as Array<{ name: string; frames: number }>;
    expect(after.filter((r) => r.name === "One")).toHaveLength(BOARD_SIZE - 1);
    expect(after.filter((r) => r.name === "Bot").map((r) => r.frames)).toEqual([1]);
    // A worse time than its own buys nothing at all.
    await withEnv({ CHALLENGE_RESULTS_PER_IP_PER_HOUR: "100" }, async () => {
      expect((await submit(id, 2, { name: "Bot", ip })).status).toBe(409);
    });
  });

  it("a run replaces one of the sender's own at most, however large it is", async () => {
    const key = { id: await daily(), ...RULES, limit: 36_000 };
    await withEnv({ CHALLENGE_MAX_STORED_MIB: "64" }, () => inStore((b) => {
      const store = (b as unknown as { board: () => import("../src/challenge").ChallengeBoard }).board();
      const send = (who: string, frames: number, run = movie(frames)) =>
        store.submit(key, "Any", frames, run, who, Date.now()).ok;
      const mine = () => store.results(key, Date.now());
      const held = () => {
        const r = mine();
        return r.ok ? r.results.map((x) => x.frames) : [];
      };
      for (const n of [110, 111]) expect(send("me", n)).toBe(true);
      // Fill the board up to about 7 kB from its limit.
      let room = BOARD_BYTES - movie(110).byteLength - movie(111).byteLength;
      for (let i = 0; room > 7_200; i++) {
        const n = Math.min(35_000, Math.floor((room - 7_172) / 5));
        const run = movie(n);
        expect(send(`other-${i}`, n, run)).toBe(true);
        room -= run.byteLength;
      }
      const before = held();
      const large = movie(100, { events: room + 100 });
      expect(large.byteLength).toBeGreaterThan(room + movie(111).byteLength);
      expect(large.byteLength).toBeLessThan(room + movie(110).byteLength + movie(111).byteLength);
      expect(send("me", 100, large)).toBe(false);
      expect(held()).toEqual(before);
      // One that fits in the place of the slowest alone goes in.
      expect(send("me", 100, movie(100, { events: room - 100 }))).toBe(true);
      expect(held()).toContain(110);
      expect(held()).not.toContain(111);
    }));
  });

  it("a padded run cannot push out two sources for the bytes it needs", async () => {
    const key = { id: await daily(), ...RULES, limit: 36_000 };
    await withEnv({ CHALLENGE_MAX_STORED_MIB: "64" }, async () => {
      const [sent, left] = await inStore((b, s) => {
        const store = (b as unknown as { board: () => import("../src/challenge").ChallengeBoard }).board();
        const send = (who: string, frames: number, run = movie(frames)) =>
          store.submit(key, "Any", frames, run, who, Date.now()).ok;
        // 24 sources with one run each, and about 21 kB to spare on the board.
        for (let i = 0; i < 23; i++) send(`long-${i}`, 35_000);
        send("shorter", 29_000);
        const padded = movie(34_000, { options: 4096, events: 32 * 1024 });
        const sent = send("padded", 34_000, padded);
        return [sent, s.storage.sql.exec<{ n: number }>("SELECT COUNT(*) AS n FROM holders WHERE who LIKE 'long-%'").one().n];
      });
      expect([sent, left]).toEqual([false, 23]);
    });
  });

  it("looks at one board, not at every stored run, until a run has been counted", async () => {
    const key = { id: await daily(), ...RULES };
    const asked = await inStore((_b, s) => {
      const asked: string[] = [];
      const sql = {
        exec: (q: string, ...v: unknown[]) => {
          asked.push(q);
          return s.storage.sql.exec(q, ...(v as SqlStorageValue[]));
        },
      } as unknown as SqlStorage;
      new ChallengeBoard(sql, env as unknown as Env).precheck(key, 100, 600, "who", Date.now());
      return asked;
    });
    expect(asked.length).toBeGreaterThan(0);
    for (const q of asked) expect(q).toMatch(/WHERE (r\.board|id) = \?/);
  });

  it("a source with one place gets no second from sources that hold two", async () => {
    const key = { id: await daily(), ...RULES };
    const codes = await inStore((b) => {
      const store = (b as unknown as { board: () => import("../src/challenge").ChallengeBoard }).board();
      const send = (who: string, frames: number) => store.submit(key, "Any", frames, movie(frames), who, Date.now()).ok;
      for (let i = 0; i < 24; i++) for (const f of [2000, 2001]) send(`two-${i}`, f);
      send("none", 2500);
      send("one", 900);
      // Full. With a second place "one" would hold as many as anyone.
      return [send("one", 901), send("one", 899), send("new", 3000)];
    });
    expect(codes).toEqual([false, true, true]);
    const left = (await board(key.id)).results.map((r: { frames: number }) => r.frames);
    expect(left.filter((f: number) => f < 1000)).toEqual([899]);
  });

  it("never costs a source its only place so that another may hold two, in any order", async () => {
    const id = await daily();
    const rules = { limit: 36_000 };
    const key = { id, ...RULES, ...rules };
    // A small seeded generator, so a failure can be replayed.
    let state = 0x2545f491;
    const random = (n: number) => {
      state ^= state << 13;
      state ^= state >>> 17;
      state ^= state << 5;
      return (state >>> 0) % n;
    };
    await withEnv({ CHALLENGE_MAX_STORED_MIB: "64" }, async () => {
      const seen = await inStore((b, s) => {
        const store = (b as unknown as { board: () => import("../src/challenge").ChallengeBoard }).board();
        const holding = () => {
          const rows = s.storage.sql.exec<{ who: string; n: number }>("SELECT who, COUNT(*) AS n FROM holders GROUP BY who");
          return new Map(rows.toArray().map((r) => [r.who, r.n]));
        };
        const seen = { lastLost: 0, secondWon: 0, byBytes: 0 };
        for (let i = 0; i < 1600; i++) {
          // Two boards: short runs, which meet the place limit, then long ones,
          // which meet the byte limit first. On each, first many sources, so the board fills with single places; then a
          // few busy ones.
          const long = i >= 1000;
          if (i === 1000) s.storage.sql.exec("DELETE FROM results; DELETE FROM holders;");
          const who = `s${random((long ? i - 1000 : i) < 300 ? 90 : 12 + random(80))}`;
          const frames = long ? 20_000 + random(16_000) : 1 + random(3000);
          const before = holding();
          // Padding, so that a faster run is not always a smaller one.
          const run = movie(frames, { events: long ? random(32 * 1024) : 4 });
          const ok = store.submit(key, "Any", frames, run, who, i).ok;
          const now = holding();
          const total = [...now.values()].reduce((a, n) => a + n, 0);
          expect(total).toBeLessThanOrEqual(BOARD_SIZE);
          expect(Math.max(0, ...now.values())).toBeLessThanOrEqual(3);
          if (!ok) expect(now).toEqual(before);
          let lost = 0;
          const had = before.get(who) ?? 0;
          const has = now.get(who) ?? 0;
          if (has === 2 && had === 1) seen.secondWon += 1;
          for (const [other, n] of before) {
            if (other === who) continue;
            const left = now.get(other) ?? 0;
            lost += n - left;
            if (left === 0 && n === 1) seen.lastLost += 1;
          }
          // One place at most, and only for a source that had none.
          expect(lost, `step ${i}`).toBeLessThanOrEqual(had === 0 && ok ? 1 : 0);
          if (long && ok && total <= [...before.values()].reduce((a, n) => a + n, 0)) seen.byBytes += 1;
        }
        return seen;
      });
      // It went through each case the rule is about.
      expect(seen.lastLost).toBeGreaterThan(10);
      expect(seen.secondWon).toBeGreaterThan(10);
      expect(seen.byBytes).toBeGreaterThan(10);
    });
  });

  it("bounds the bytes of one board, by the same rule", async () => {
    const id = await daily();
    const rules = { limit: 36_000 };
    const key = { id, ...RULES, ...rules };
    await inStore((b) => {
      const big = movie(35_000);
      // Stored directly, with room in the global cap, until the board is full.
      const o = b as unknown as { env: Env };
      o.env = { ...o.env, CHALLENGE_MAX_STORED_MIB: "64" };
      reopen(b);
      const roomy = (b as unknown as { board: () => import("../src/challenge").ChallengeBoard }).board();
      for (let i = 0; i < 40; i++) roomy.submit(key, "Bot", 35_000, big, `bot-${i}`, Date.now());
      o.env = env as unknown as Env;
      reopen(b);
    });
    const bytes = await inStore((_b, s) => s.storage.sql.exec<{ n: number }>("SELECT SUM(size) AS n FROM results").one().n);
    expect(bytes).toBeLessThanOrEqual(4096 * 1024);
    expect(bytes).toBeGreaterThan(3500 * 1024);
  });

  it("limits one wider network per day, in runs, bytes and races", async () => {
    const id = await daily();
    const limits = { CHALLENGE_RESULTS_PER_IP_PER_HOUR: "100", CHALLENGE_RACES_PER_IP_PER_HOUR: "100" };
    const from = (i: number) => `2001:db8:7:${i.toString(16)}::1`;
    await withEnv({ ...limits, CHALLENGE_RESULTS_PER_NET_PER_DAY: "4", CHALLENGE_RACES_PER_NET_PER_DAY: "2" }, async () => {
      for (let i = 0; i < 4; i++) {
        const rules = { goal: `0xH000${i}=1` };
        expect((await submit(id, 100, { ip: from(i), rules })).status).toBe(200);
      }
      const over = await submit(id, 99, { ip: from(9) });
      expect([over.status, (await body(over)).error]).toEqual([429, "rate-limited"]);
      expect(Number(over.headers.get("Retry-After"))).toBeGreaterThan(0);
      expect((await submit(id, 99, { ip: "2001:db8:8::1" })).status).toBe(200);
      for (let i = 0; i < 2; i++) expect((await create(RULES, from(i))).status).toBe(200);
      expect((await create(RULES, from(9))).status).toBe(429);
    });
    await withEnv({ ...limits, CHALLENGE_KIB_PER_NET_PER_DAY: "1" }, async () => {
      const rules = { goal: "0xH0009=1" };
      const ip = "192.0.2.77";
      expect((await submit(id, 100, { ip, rules })).status).toBe(200);
      const over = await submit(id, 99, { ip, rules });
      expect([over.status, (await body(over)).error]).toEqual([429, "rate-limited"]);
    });
  });

  it("keeps who holds a place apart from the results, tells nobody, and forgets it when the board closes", async () => {
    const t0 = Date.UTC(2036, 11, 18, 3);
    const clock = at(t0);
    const id = await daily();
    const ip = "198.51.100.252";
    const sent = await body(await submit(id, 100, { ip }));
    const { id: race } = await body(await create(RULES));
    await submit(race, 100, { ip });
    const holders = () => inStore((_b, s) => s.storage.sql.exec<{ who: string }>("SELECT who FROM holders").toArray());
    const held = await holders();
    expect(held).toHaveLength(2);
    // Not linkable from one challenge to another, and not any key used elsewhere.
    expect(held[0].who).not.toBe(held[1].who);
    const stored = await inStore(async (_b, s) => JSON.stringify([...(await s.storage.list())]));
    for (const { who } of held) expect(stored).not.toContain(who);
    const answers = [
      JSON.stringify(sent),
      JSON.stringify(await board(id)),
      JSON.stringify(await body(await get(`races/${race}`))),
      JSON.stringify(await body(await get("daily"))),
      await (await get(`movies/${sent.id}`)).text(),
    ].join();
    for (const { who } of held) expect(answers).not.toContain(who);
    expect(answers).not.toContain("salt");
    clock.mockReturnValue(Date.UTC(2036, 11, 19, 1));
    await runDurableObjectAlarm(stub());
    expect(await holders()).toHaveLength(1);
    const salts = await inStore((_b, s) =>
      s.storage.sql.exec<{ salt: string | null }>("SELECT salt FROM challenges WHERE id = ?", id).one().salt,
    );
    expect(salts).toBeNull();
    expect((await board(id)).results).toHaveLength(1);
  });

  it("caps the bytes stored in all", async () => {
    const id = await daily();
    // 1 MiB in the tests: five runs of 175 kB, then no more.
    const rules = { limit: 36_000 };
    for (let i = 0; i < 5; i++) expect((await submit(id, 35_000 + i, { rules })).status).toBe(200);
    const over = await submit(id, 34_999, { rules });
    expect([over.status, (await body(over)).error]).toEqual([503, "full"]);
    expect((await submit(id, 50, { rules })).status).toBe(200);
  });

  it("takes nothing from a board that closes while a submission is under way", async () => {
    const closes = Date.UTC(2036, 11, 19, 1);
    const digest = crypto.subtle.digest.bind(crypto.subtle);
    let paused = 0;
    // Stop the submission at each of its digests in turn, the one place where
    // the object serves something else, and let the alarm close the board there.
    for (let stop = 1; ; stop++) {
      await inStore((b, s) => {
        (b as unknown as { challengeReads?: unknown }).challengeReads = undefined;
        reopen(b);
        return s.storage.deleteAll();
      });
      const clock = at(closes - 7_200_000);
      const id = await daily();
      for (let i = 0; i < 5; i++) expect((await submit(id, 100 + i)).status).toBe(200);
      const before = (await board(id)).results;
      clock.mockReturnValue(closes - 1);
      let calls = 0;
      // Flags and not promises: one object may not settle another's promise.
      let there = false;
      let go = false;
      let done = false;
      const spy = vi.spyOn(crypto.subtle, "digest").mockImplementation(async (algorithm, data) => {
        if (++calls === stop) {
          there = true;
          while (!go) await sleep(1);
        }
        return digest(algorithm, data);
      });
      const sent = submit(id, 50).finally(() => (done = true));
      while (!there && !done) await sleep(1);
      const hit = there;
      if (hit) {
        paused += 1;
        clock.mockReturnValue(closes);
        await runDurableObjectAlarm(stub());
        expect(await count("holders")).toBe(0);
        go = true;
      }
      const r = await sent;
      spy.mockRestore();
      if (!hit) break;
      expect([r.status, (await body(r)).error], `digest ${stop}`).toEqual([403, "closed"]);
      expect((await board(id)).results, `digest ${stop}`).toEqual(before);
      expect(await count("holders"), `digest ${stop}`).toBe(0);
      vi.restoreAllMocks();
    }
    expect(paused).toBeGreaterThan(0);
  });

  it("gives a source that has a place nothing of anyone else's", async () => {
    const id = await daily();
    const key = { id, ...RULES, limit: 36_000 };
    await withEnv({ CHALLENGE_MAX_STORED_MIB: "64" }, async () => {
      await inStore((b) => {
        const store = (b as unknown as { board: () => ChallengeBoard }).board();
        const send = (who: string, frames: number, run = movie(frames)) =>
          store.submit(key, "Any", frames, run, who, Date.now()).ok;
        // 16 sources with three places and one with two: a full board.
        for (let i = 0; i < 50; i++) expect(send(`s${Math.floor(i / 3)}`, 1000 + i)).toBe(true);
        expect(send("new", 100)).toBe(true); // a newcomer takes one place
        expect(send("new", 101)).toBe(false); // and no second, slower or faster
        expect(send("new", 99)).toBe(true); // only its own again
        const own = store.results(key, Date.now());
        expect(own.ok && own.results.filter((r) => r.frames < 1000).length).toBe(1);
      });
    });
  });

  it("takes one place from others at most, also when bytes are short", async () => {
    const id = await daily();
    const key = { id, ...RULES, limit: 36_000 };
    await withEnv({ CHALLENGE_MAX_STORED_MIB: "64" }, async () => {
      const left = await inStore((b, s) => {
        const store = (b as unknown as { board: () => ChallengeBoard }).board();
        const send = (who: string, frames: number, run = movie(frames)) =>
          store.submit(key, "Any", frames, run, who, Date.now()).ok;
        for (let i = 0; i < 23; i++) expect(send(`long-${i}`, 36_000 - i)).toBe(true);
        for (const f of [100, 101, 102]) expect(send("short", f)).toBe(true);
        expect(send("padded", 30_000, movie(30_000, { options: 4096, events: 32 * 1024 }))).toBe(false);
        return s.storage.sql.exec<{ n: number }>("SELECT COUNT(*) AS n FROM results").one().n;
      });
      expect(left).toBe(26);
    });
  });

  it("does not make a race under the id of one that has not been swept yet", async () => {
    // Eight characters, all the first of the alphabet, twice.
    vi.spyOn(crypto, "getRandomValues").mockImplementation((a) => a);
    const made = await inStore((b) => {
      const store = (b as unknown as { board: () => ChallengeBoard }).board();
      const rules = { rom: ROM, epoch: 14, goal: "0xH0015=1", limit: 600 };
      const then = Date.UTC(2036, 0, 1);
      return [store.create(rules, then), store.create(rules, then + 30 * 86_400_000)];
    });
    expect(made).toMatchObject([
      { ok: true, id: "r-AAAAAAAA" },
      { ok: false, status: 503, error: "full" },
    ]);
  });

  it("takes the place of the slowest run when several sources hold as many", async () => {
    const id = await daily();
    const rules = { limit: 36_000 };
    await withEnv({ CHALLENGE_RESULTS_PER_IP_PER_HOUR: "10", CHALLENGE_MAX_STORED_MIB: "64" }, async () => {
      const left = await inStore((b, s) => {
        const store = (b as unknown as { board: () => ChallengeBoard }).board();
        const key = { id, ...RULES, ...rules };
        const send = (who: string, frames: number) =>
          store.submit(key, "Any", frames, movie(frames), who, Date.now()).ok;
        // 25 sources with two places each fill the board; source 0 is fastest.
        for (let i = 0; i < 25; i++) for (const n of [100, 101]) expect(send(`s${i}`, i * 10 + n)).toBe(true);
        expect(send("new", 5000)).toBe(true);
        return s.storage.sql
          .exec<{ who: string; n: number }>("SELECT who, COUNT(*) AS n FROM holders GROUP BY who HAVING n = 1")
          .toArray();
      });
      expect(left.map((r) => r.who).sort()).toEqual(["new", "s24"]);
    });
  });

  it("counts the bytes a run gives up when it replaces another in a full store", async () => {
    const id = await daily();
    const rules = { limit: 36_000 };
    const ip = freshIp();
    await withEnv({ CHALLENGE_RESULTS_PER_IP_PER_HOUR: "10" }, async () => {
      for (let i = 0; i < 3; i++) expect((await submit(id, 35_000 + i, { rules, ip })).status).toBe(200);
      for (let i = 0; i < 2; i++) expect((await submit(id, 35_010 + i, { rules })).status).toBe(200);
      expect((await submit(id, 34_999, { rules })).status).toBe(503);
      // The same size, but from a source that gives up its own slowest place.
      expect((await submit(id, 34_999, { rules, ip })).status).toBe(200);
      expect(await count("results")).toBe(5);
    });
  });

  it("deletes everything a week after the board closes, then stops its alarm", async () => {
    const t0 = Date.UTC(2036, 11, 18, 3);
    const clock = at(t0);
    const id = await daily();
    await submit(id, 100);
    const race = await body(await create(RULES));
    const closes = Date.UTC(2036, 11, 19, 1);
    clock.mockReturnValue(closes + KEEP_MS - 1);
    await runDurableObjectAlarm(stub());
    expect(await count("results")).toBe(1);
    clock.mockReturnValue(closes + KEEP_MS);
    // Expired is gone for readers even before the sweep runs.
    expect((await get("results", { id, ...RULES })).status).toBe(404);
    await runDurableObjectAlarm(stub());
    expect(await count("results")).toBe(0);
    expect(await count("challenges")).toBe(1);
    clock.mockReturnValue(t0 + 14 * 86_400_000);
    expect((await get(`races/${race.id}`)).status).toBe(404);
    await runDurableObjectAlarm(stub());
    expect(await count("challenges")).toBe(0);
    await runDurableObjectAlarm(stub());
    const left = await inStore(async (_b, s) => [...(await s.storage.list()).keys()]);
    expect(left).toEqual(["ip-salt"]);
    expect(await inStore((_b, s) => s.storage.getAlarm())).toBeNull();
  });

  it("creates no challenge table in the objects that guard the other services", async () => {
    await runInDurableObject(env.BUDGET.getByName("global"), async (b: Budget, s) => {
      await b.admitTurn(freshIp());
      await b.alarm();
      const t = s.storage.sql.exec("SELECT name FROM sqlite_master WHERE name IN ('challenges', 'results')").toArray();
      expect(t).toEqual([]);
    });
  });
});

describe("concurrent requests", () => {
  // Only storage operations hold an object's input gate shut, so a crypto call
  // between reading a window and writing it lets another request read it too.
  beforeEach(slowDigests);

  it("admit exactly the limit of runs, from one address and from one network", async () => {
    const id = await daily();
    const limits = { CHALLENGE_READS_PER_IP_PER_MINUTE: "1000", CHALLENGE_RESULTS_PER_IP_PER_HOUR: "7" };
    const send = (i: number, ip: string) => submit(id, 100 + i, { ip, rules: { goal: `0xH0000=${i}` } });
    await withEnv(limits, async () => {
      const one = await Promise.all(Array.from({ length: 40 }, (_, i) => send(i, "198.51.100.253")));
      expect(one.filter((r) => r.status === 200)).toHaveLength(7);
    });
    await withEnv({ ...limits, CHALLENGE_RESULTS_PER_NET_PER_DAY: "9" }, async () => {
      const net = await Promise.all(Array.from({ length: 40 }, (_, i) => send(i, `2001:db8:9:${i.toString(16)}::1`)));
      expect(net.filter((r) => r.status === 200)).toHaveLength(9);
    });
    expect(await count("results")).toBe(16);
  });

  it("admit exactly the limit of new races, and the day's cap", async () => {
    await withEnv({ CHALLENGE_DAILY_RACES: "11", CHALLENGE_RACES_PER_IP_PER_HOUR: "4" }, async () => {
      const one = await Promise.all(Array.from({ length: 30 }, () => create(RULES, "198.51.100.254")));
      expect(one.filter((r) => r.status === 200)).toHaveLength(4);
      const all = await Promise.all(Array.from({ length: 30 }, () => create(RULES)));
      expect(all.filter((r) => r.status === 200)).toHaveLength(7);
    });
  });
});

describe("operation", () => {
  it("the kill switch refuses every route and method before a Durable Object is reached", async () => {
    const reached = vi.fn(() => {
      throw new Error("a Durable Object was reached");
    });
    for (const value of ["false", "", undefined, "TRUE"]) {
      const off = { ...env, CHALLENGE_ENABLED: value, BUDGET: { getByName: reached } } as unknown as Env;
      for (const [method, path] of [
        ["GET", "daily"],
        ["POST", "races"],
        ["GET", "races/r-ABCDEFGH"],
        ["GET", "results"],
        ["POST", "results"],
        ["GET", `movies/${"0".repeat(32)}`],
      ]) {
        // On, the same request gets as far as the object (or a 400).
        const req = new Request(url(path), { method, body: method === "POST" ? "{}" : undefined });
        const r = await handleChallenge(req, off, freshIp(), undefined, new URL(req.url));
        expect([r.status, (await body(r)).error], `${method} ${path}`).toEqual([503, "disabled"]);
      }
    }
    expect(reached).not.toHaveBeenCalled();
  });

  it("removes a result the operator names, which frees its place", async () => {
    const id = await daily();
    const key = { id, ...RULES };
    const ids = await inStore((b) => {
      const store = (b as unknown as { board: () => import("../src/challenge").ChallengeBoard }).board();
      return Array.from({ length: BOARD_SIZE }, (_, i) => {
        const r = store.submit(key, "Bot", 1 + i, movie(1 + i), `who-${i}`, Date.now());
        return r.ok ? r.id : "";
      });
    });
    const shut = await submit(id, 2000, { name: "Ada" });
    expect((await body(shut)).error).toBe("not-faster");
    await withEnv({ CHALLENGE_HIDDEN: `x, ${ids[0]},${ids[7]}` }, async () => {
      expect((await submit(id, 2000, { name: "Ada" })).status).toBe(200);
      const b = await board(id);
      expect(b.results).toHaveLength(BOARD_SIZE - 1);
      expect(b.results.at(-1).name).toBe("Ada");
      expect((await get(`movies/${ids[0]}`)).status).toBe(404);
    });
    expect(await count("holders")).toBe(BOARD_SIZE - 1);
  });

  it("refuses other pages and unknown routes, and answers the site's preflight", async () => {
    const evil = await exports.default.fetch(url("daily"), { headers: { Origin: "https://evil.example" } });
    expect(evil.status).toBe(403);
    const pre = await exports.default.fetch(url("results"), {
      method: "OPTIONS",
      headers: { Origin: "https://doublegate.github.io" },
    });
    expect(pre.status).toBe(204);
    expect(pre.headers.get("Access-Control-Allow-Origin")).toBe("https://doublegate.github.io");
    for (const path of ["", "nope", "daily/x", "movies/"]) {
      expect((await get(path)).status, path).toBeGreaterThanOrEqual(400);
    }
    const wrong = await exports.default.fetch(url("daily"), { method: "DELETE" });
    expect(wrong.status).toBe(404);
  });
});
