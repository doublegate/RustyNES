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
import { BOARD_SIZE, KEEP_MS, MAX_MOVIE, MAX_RACE_BODY, NAME, checkMovie, handleChallenge } from "../src/challenge";
import type { Env } from "../src/env";

const ROM = "ab".repeat(32);
const RULES = { rom: ROM, epoch: 13, goal: "0xH0015=1", limit: 3600 };
const stub = () => env.BUDGET.getByName("challenge");

let ipSeq = 0;
const freshIp = () => `198.51.${100 + Math.floor(++ipSeq / 250)}.${ipSeq % 250}`;

/** A well-shaped power-on movie of `frames` frames (its input is all zeros). */
function movie(frames: number, o: { rom?: string; epoch?: number; flags?: number; extra?: number } = {}): Uint8Array {
  const b = new Uint8Array(53 + 4 + frames * 5 + 4 + (o.extra ?? 0));
  const v = new DataView(b.buffer);
  b.set(new TextEncoder().encode("RNESMOV1"));
  v.setUint16(8, 9, true);
  v.setUint32(10, o.epoch ?? RULES.epoch, true);
  b[15] = o.flags ?? 2;
  const rom = o.rom ?? ROM;
  for (let i = 0; i < 32; i++) b[16 + i] = Number.parseInt(rom.slice(i * 2, i * 2 + 2), 16);
  v.setUint32(48, frames, true);
  b[52] = 5;
  return b;
}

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
const at = (ms: number) => vi.spyOn(Date, "now").mockReturnValue(ms);
const inStore = <T>(f: (b: Budget, s: DurableObjectState) => Promise<T> | T) => runInDurableObject(stub(), f);
const count = (table: string) =>
  inStore((_b, s) => s.storage.sql.exec<{ n: number }>(`SELECT COUNT(*) AS n FROM ${table}`).one().n);

beforeEach(async () => {
  await inStore(async (b, s) => {
    await s.storage.deleteAll();
    await s.storage.deleteAlarm();
    // The in-memory read counter would otherwise carry over.
    (b as unknown as { challengeReads?: unknown }).challengeReads = undefined;
  });
});
afterEach(() => vi.restoreAllMocks());

describe("daily challenge", () => {
  it("gives everyone the same id and seed for a UTC day, and another the next", async () => {
    const clock = at(Date.UTC(2026, 11, 18, 12));
    const a = await body(await get("daily"));
    const b = await body(await get("daily"));
    expect(a).toEqual(b);
    expect(a.id).toBe("d-20261218");
    expect(a.seed).toMatch(/^[0-9a-f]{16}$/);
    // An hour past midnight, so a run begun at 23:55 can still be sent.
    expect(a.closesAt).toBe(Date.UTC(2026, 11, 19, 1) / 1000);
    clock.mockReturnValue(Date.UTC(2026, 11, 19, 0, 0, 1));
    const next = await body(await get("daily"));
    expect(next.id).toBe("d-20261219");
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
    const clock = at(Date.UTC(2026, 11, 18, 23, 55));
    const id = await daily();
    clock.mockReturnValue(Date.UTC(2026, 11, 19, 0, 59));
    expect((await submit(id, 100)).status).toBe(200);
    clock.mockReturnValue(Date.UTC(2026, 11, 19, 1));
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
    expect(race).toMatchObject({ id: made.id, ...RULES });
    expect(race.seed).toMatch(/^[0-9a-f]{16}$/);
    expect(await body(await get(`races/${made.id}`))).toEqual(race);
  });

  it("keeps a race's rules: another ROM, epoch, goal or limit has no board there", async () => {
    const { id } = await body(await create(RULES));
    expect((await submit(id, 100)).status).toBe(200);
    for (const rules of [{ rom: "cd".repeat(32) }, { epoch: 14 }, { goal: "0xH0000=0" }, { limit: 3599 }]) {
      const o = { rules, body: movie(100, rules) };
      expect((await submit(id, 100, o)).status, JSON.stringify(rules)).toBe(404);
      expect((await get("results", { id, ...RULES, ...rules })).status).toBe(404);
    }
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
    for (const bad of ["", " a", "a ", "12345678901234567", "<b>", "a\nb", "a\u202eb", "Аda", "a&b", "a'--", "😀"]) {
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

  it("refuses a body that is not a run of the stated ROM, epoch and length", async () => {
    const good = movie(100);
    expect(checkMovie(good, ROM, RULES.epoch, 100)).toBe(true);
    const poke = (i: number, v: number) => {
      const b = movie(100);
      b[i] = v;
      return b;
    };
    const bad: Array<[string, Uint8Array]> = [
      ["empty", new Uint8Array(0)],
      ["magic", poke(0, 0x52 ^ 1)],
      ["epoch", movie(100, { epoch: 12 })],
      ["rom", movie(100, { rom: "cd".repeat(32) })],
      ["save state", movie(100, { flags: 3 })],
      ["unknown flag", movie(100, { flags: 4 })],
      ["length", movie(99, { extra: 5 })],
      ["frame width", poke(52, 3)],
      ["truncated", good.slice(0, -1)],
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
    const t0 = Date.UTC(2026, 11, 18, 3);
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
    const t0 = Date.UTC(2026, 11, 18, 3);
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
        expect(store.submit(key, "Bot", frames, movie(frames), Date.now()).ok).toBe(true);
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

  it("caps the bytes stored in all", async () => {
    const id = await daily();
    // 1 MiB in the tests: four runs of a quarter MiB less a little, then no more.
    const size = { extra: 250_000 };
    for (let i = 0; i < 4; i++) expect((await submit(id, 100 + i, { body: movie(100 + i, size) as BodyInit })).status).toBe(200);
    const over = await submit(id, 50, { body: movie(50, size) as BodyInit });
    expect([over.status, (await body(over)).error]).toEqual([503, "full"]);
    expect((await submit(id, 50)).status).toBe(200);
  });

  it("deletes everything a week after the board closes, then stops its alarm", async () => {
    const t0 = Date.UTC(2026, 11, 18, 3);
    const clock = at(t0);
    const id = await daily();
    await submit(id, 100);
    const race = await body(await create(RULES));
    const closes = Date.UTC(2026, 11, 19, 1);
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

  it("hides a result the operator names, from its board and from download", async () => {
    const id = await daily();
    const { id: run } = await body(await submit(id, 100));
    await submit(id, 101, { name: "Other" });
    await inStore((b) => {
      const o = b as unknown as { env: Env };
      o.env = { ...o.env, CHALLENGE_HIDDEN: `x, ${run}` };
    });
    expect((await board(id)).results.map((r: { name: string }) => r.name)).toEqual(["Other"]);
    expect((await get(`movies/${run}`)).status).toBe(404);
    await inStore((b) => {
      (b as unknown as { env: Env }).env = env as unknown as Env;
    });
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
