// SPDX-License-Identifier: GPL-3.0-or-later
//
// `/turn-credentials` and its spend guards. Cloudflare's TURN API is replaced
// by a mock of `fetch` in every test, so nothing here reaches the network.
// The spend limits are the test values from vitest.config.ts (daily cap 5,
// 3 per IP per hour); wrangler.jsonc holds the deployed ones.

import { env, exports } from "cloudflare:workers";
import { runDurableObjectAlarm, runInDurableObject } from "cloudflare:test";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import "../src/index";
import { type Budget, REVOKE_GIVE_UP_MS, utcDay } from "../src/budget";
import type { Env } from "../src/env";
import { slowDigests } from "./helpers";
import { DEFAULT_TTL, TURN_API, handleTurn, sanitizeIceServers } from "../src/turn";

const UPSTREAM_OK = {
  iceServers: [
    { urls: ["stun:stun.cloudflare.com:3478", "stun:stun.cloudflare.com:53"] },
    {
      urls: [
        "turn:turn.cloudflare.com:3478?transport=udp",
        "turn:turn.cloudflare.com:53?transport=udp",
        "turn:turn.cloudflare.com:3478?transport=tcp",
        "turns:turn.cloudflare.com:5349?transport=tcp",
      ],
      username: "u-short-lived",
      credential: "c-short-lived",
    },
  ],
};

/** A STUN entry plus one TURN entry carrying the given credentials. */
const withTurnCreds = (username: string, credential: string, url = "turn:turn.cloudflare.com:3478?transport=udp") => ({
  iceServers: [UPSTREAM_OK.iceServers[0], { urls: [url], username, credential }],
});

let ipSeq = 0;
const freshIp = () => `203.0.113.${++ipSeq}`;

function mockUpstream(impl: (url: string, init: RequestInit) => Promise<Response> | Response) {
  return vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => impl(String(input instanceof Request ? input.url : input), init ?? {}));
}

// POST, as both clients send it: a GET is refused (see "a GET ... spends
// nothing" below for why).
const call = (ip: string, headers: Record<string, string> = {}) =>
  exports.default.fetch("https://hosted.test/turn-credentials", { method: "POST", headers: { "CF-Connecting-IP": ip, ...headers } });

describe("concurrent requests", () => {
  beforeEach(slowDigests);

  it("mint exactly the per-address limit, and exactly the daily cap", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const one = await Promise.all(Array.from({ length: 25 }, () => call("198.51.100.77")));
    expect(one.filter((r) => r.status === 200)).toHaveLength(3);
    const all = await Promise.all(Array.from({ length: 25 }, (_, i) => call(`203.0.113.${100 + i}`)));
    expect(all.filter((r) => r.status === 200)).toHaveLength(2);
    expect((await env.BUDGET.getByName("global").usage()).minted).toBe(5);
  });

  it("an alarm that runs past midnight keeps the new day's count", async () => {
    // Ten years ahead, so the alarm `scheduleRevoke` sets is not due for real.
    const start = Date.UTC(2036, 11, 18, 23, 59, 58);
    const clock = vi.spyOn(Date, "now").mockReturnValue(start);
    await runInDurableObject(env.BUDGET.getByName("global"), async (b: Budget) => {
      await b.scheduleRevoke(["u-late"], start);
      // The revocation takes us past midnight, and a credential is minted then.
      vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
        clock.mockReturnValue(start + 10_000);
        await b.admitTurn("198.51.100.78", start + 10_000);
        return new Response(null, { status: 204 });
      });
      await b.alarm();
      expect((await b.usage(start + 10_000)).minted).toBe(1);
    });
  });
});

describe("one IPv6 network", () => {
  it("shares a /64's window and cannot spend the whole daily cap", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const errors: Array<string | undefined> = [];
    // The test cap is 5 a day; a /48 may spend a quarter of it, rounded up.
    for (const ip of ["2001:db8:5:1::1", "2001:db8:5:2::1", "2001:db8:5:3::1", "2001:db8:5:4::1"]) {
      const r = await call(ip);
      errors.push(r.status === 200 ? undefined : ((await r.json()) as { error: string }).error);
    }
    expect(errors).toEqual([undefined, undefined, "rate-limited", "rate-limited"]);
    expect((await call("198.51.100.9")).status).toBe(200);
    expect((await call("2001:db8:6::1")).status).toBe(200);
  });

  it("has its share when the setting is missing or malformed", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const stub = env.BUDGET.getByName("global");
    for (const [i, value] of [undefined, "off", "-1", "0.5"].entries()) {
      await runInDurableObject(stub, async (b: Budget, s) => {
        await s.storage.deleteAll();
        const o = b as unknown as { env: object };
        o.env = { ...o.env, V6_NET_DAILY_PERCENT: value };
      });
      const got = [];
      for (let n = 0; n < 3; n++) got.push(await call(`2001:db8:${i}:${n}::1`));
      expect(got.map((r) => r.status), String(value)).toEqual([200, 200, 429]);
      // Refused until midnight, which the hourly limit never is for so long.
      expect(((await got[2].json()) as { error: string }).error).toBe("rate-limited");
    }
    await runInDurableObject(stub, (b: Budget) => {
      const o = b as unknown as { env: object };
      o.env = { ...o.env, V6_NET_DAILY_PERCENT: "25" };
    });
  });

  it("has no share of its own when that is switched off", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const stub = env.BUDGET.getByName("global");
    const set = (vars: object) =>
      runInDurableObject(stub, (b: Budget) => {
        const o = b as unknown as { env: object };
        o.env = { ...o.env, ...vars };
      });
    await set({ V6_NET_DAILY_PERCENT: "0" });
    for (let i = 0; i < 5; i++) expect((await call(`2001:db8:5:${i}::1`)).status).toBe(200);
    const keys = await runInDurableObject(stub, async (_b: Budget, s) => [...(await s.storage.list()).keys()]);
    expect(keys.filter((k) => k.startsWith("net:"))).toEqual([]);
    await set({ V6_NET_DAILY_PERCENT: "25" });
  });

  it("gets its share back when the mint fails", async () => {
    mockUpstream(() => new Response("", { status: 500 }));
    for (let i = 0; i < 4; i++) expect((await call(`2001:db8:5:${i}::1`)).status).toBe(502);
  });
});

const mintRequest = () => new Request("https://h/turn-credentials", { method: "POST" });

// Each test starts with an empty global budget, so the daily cap one test
// spends does not leak into the next.
beforeEach(async () => {
  await runInDurableObject(env.BUDGET.getByName("global"), async (_obj, state) => {
    await state.storage.deleteAll();
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("minting", () => {
  it("returns short-lived ICE servers and passes the TTL upstream", async () => {
    const spy = mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const before = Math.floor(Date.now() / 1000);
    const resp = await call(freshIp());
    expect(resp.status).toBe(200);
    expect(resp.headers.get("Cache-Control")).toBe("no-store");
    const body = (await resp.json()) as { iceServers: unknown[]; ttl: number; expiresAt: number };

    // The upstream call: the key id in the path, the token as a bearer, the TTL.
    expect(spy).toHaveBeenCalledTimes(1);
    const [url, init] = spy.mock.calls[0];
    expect(String(url)).toBe(`${TURN_API}/test-key-id/credentials/generate-ice-servers`);
    expect((init!.headers as Record<string, string>).Authorization).toBe("Bearer test-api-token");
    expect(JSON.parse(String(init!.body))).toEqual({ ttl: DEFAULT_TTL });

    // The answer: port-53 URLs dropped (browsers block them), TTL and expiry.
    expect(body.ttl).toBe(10800);
    expect(body.iceServers).toEqual([
      { urls: ["stun:stun.cloudflare.com:3478"] },
      {
        urls: [
          "turn:turn.cloudflare.com:3478?transport=udp",
          "turn:turn.cloudflare.com:3478?transport=tcp",
          "turns:turn.cloudflare.com:5349?transport=tcp",
        ],
        username: "u-short-lived",
        credential: "c-short-lived",
      },
    ]);
    const after = Math.floor(Date.now() / 1000);
    expect(body.expiresAt).toBeGreaterThanOrEqual(before + 10800);
    expect(body.expiresAt).toBeLessThanOrEqual(after + 10800);
  });

  it("never returns the TURN key or its token", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const text = await (await call(freshIp())).text();
    expect(text).not.toContain("test-api-token");
    expect(text).not.toContain("test-key-id");
  });

  it("clamps the configured TTL into 600..86400", async () => {
    const spy = mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    for (const [raw, want] of [
      ["30", 600],
      ["999999", 86400],
      ["not-a-number", DEFAULT_TTL],
    ] as const) {
      const e = { ...env, TURN_TTL_SECONDS: raw } as Env;
      const resp = await handleTurn(mintRequest(), e, freshIp(), undefined);
      expect(((await resp.json()) as { ttl: number }).ttl, raw).toBe(want);
      expect(JSON.parse(String(spy.mock.calls.at(-1)![1]!.body)).ttl, raw).toBe(want);
    }
  });

  it("serves CORS to the Pages origin and refuses other origins", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const ok = await call(freshIp(), { Origin: "https://doublegate.github.io" });
    expect(ok.headers.get("Access-Control-Allow-Origin")).toBe("https://doublegate.github.io");
    const bad = await call(freshIp(), { Origin: "https://evil.example" });
    expect(bad.status).toBe(403);
    const pre = await exports.default.fetch("https://hosted.test/turn-credentials", {
      method: "OPTIONS",
      headers: { Origin: "http://localhost:8080" },
    });
    expect(pre.status).toBe(204);
    expect(pre.headers.get("Access-Control-Allow-Origin")).toBe("http://localhost:8080");
  });
});

describe("failure paths", () => {
  it("the kill switch refuses without calling upstream", async () => {
    const spy = mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    for (const v of ["false", "", undefined]) {
      const e = { ...env, TURN_ENABLED: v } as Env;
      const resp = await handleTurn(mintRequest(), e, freshIp(), undefined);
      expect(resp.status).toBe(503);
      expect(((await resp.json()) as { error: string }).error).toBe("turn-disabled");
    }
    expect(spy).not.toHaveBeenCalled();
  });

  it("an unconfigured key refuses without calling upstream", async () => {
    const spy = mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const e = { ...env, TURN_KEY_API_TOKEN: undefined } as Env;
    const resp = await handleTurn(mintRequest(), e, freshIp(), undefined);
    expect(resp.status).toBe(503);
    expect(((await resp.json()) as { error: string }).error).toBe("turn-not-configured");
    expect(spy).not.toHaveBeenCalled();
  });

  for (const [name, impl] of [
    ["an upstream 500", () => new Response("boom", { status: 500 })],
    ["an upstream 401", () => Response.json({ error: "bad token" }, { status: 401 })],
    ["a network error", () => Promise.reject(new TypeError("network"))],
    ["a non-JSON body", () => new Response("<html>", { status: 201 })],
    ["a body without iceServers", () => Response.json({ servers: [] }, { status: 201 })],
    ["TURN URLs without credentials", () => Response.json({ iceServers: [{ urls: ["turn:x:3478"] }] }, { status: 201 })],
    // T-HOSTED-TURN-SANITIZE (Antigravity on #618): an empty string is a
    // string, so `typeof === "string"` alone let these through as a "usable"
    // TURN entry that every client would then fail to authenticate with.
    ["a TURN entry with an empty username", () => Response.json(withTurnCreds("", "c-short-lived"), { status: 201 })],
    ["a TURN entry with an empty credential", () => Response.json(withTurnCreds("u-short-lived", ""), { status: 201 })],
    ["a turns: entry with an empty username", () => Response.json(withTurnCreds("", "c", "turns:t:5349?transport=tcp"), { status: 201 })],
    ["a turns: entry with an empty credential", () => Response.json(withTurnCreds("u", "", "turns:t:5349?transport=tcp"), { status: 201 })],
    // What the endpoint exists for is the relay; a STUN-only answer adds
    // nothing a client does not already have, so it is an upstream failure.
    ["a STUN-only answer", () => Response.json({ iceServers: [UPSTREAM_OK.iceServers[0]] }, { status: 201 })],
  ] as Array<[string, () => Response | Promise<Response>]>) {
    it(`${name} is a 502 and does not spend the budget`, async () => {
      mockUpstream(impl);
      const before = await env.BUDGET.getByName("global").usage();
      const resp = await call(freshIp());
      expect(resp.status).toBe(502);
      const body = (await resp.json()) as { error: string; message: string };
      expect(body.error).toBe("turn-upstream");
      expect(body.message).toContain("STUN only");
      // The refund: the admission is taken before the upstream call, so an
      // unchanged `minted` count proves refundTurn gave it back; and no
      // revocation is scheduled for a credential nobody received.
      expect((await env.BUDGET.getByName("global").usage()).minted).toBe(before.minted);
      const revokes = await runInDurableObject(env.BUDGET.getByName("global"), async (_obj, state) => [
        ...(await state.storage.list({ prefix: "revoke:" })).keys(),
      ]);
      expect(revokes).toEqual([]);
    });
  }

  it("rejects methods other than POST", async () => {
    const resp = await exports.default.fetch("https://hosted.test/turn-credentials", { method: "DELETE" });
    expect(resp.status).toBe(405);
  });

  // A third-party page can make its visitors' browsers send a GET with no
  // Origin at all (`<img src>`, a no-cors fetch), and a missing Origin is how
  // the native apps look, so a GET that minted would let any page spend the
  // shared daily cap. Browsers always send Origin on a POST, so POST-only
  // leaves such a page only its own (refused) Origin.
  it("a GET with no Origin, as an <img> on another page sends it, is refused and spends nothing", async () => {
    const spy = mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const before = (await env.BUDGET.getByName("global").usage()).minted;
    const resp = await exports.default.fetch("https://hosted.test/turn-credentials", {
      headers: { "CF-Connecting-IP": freshIp() },
    });
    expect(resp.status).toBe(405);
    expect(resp.headers.get("Allow")).toBe("POST, OPTIONS");
    expect(spy).not.toHaveBeenCalled();
    expect((await env.BUDGET.getByName("global").usage()).minted).toBe(before);
  });

  it("a POST with no Origin (the native apps) still mints", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    expect((await call(freshIp())).status).toBe(200);
  });
});

describe("spend guards", () => {
  it("limits one IP with 429 and Retry-After", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const ip = freshIp();
    for (let i = 0; i < 3; i++) expect((await call(ip)).status).toBe(200);
    const limited = await call(ip);
    expect(limited.status).toBe(429);
    expect(Number(limited.headers.get("Retry-After"))).toBeGreaterThan(0);
    expect(((await limited.json()) as { error: string }).error).toBe("rate-limited");
    // A different caller is not affected by this one's limit.
    expect((await call(freshIp())).status).toBe(200);
  });

  it("caps credentials per UTC day across all callers, and resets the next day", async () => {
    const budget = env.BUDGET.getByName("cap-test");
    // 23:00 UTC on a future day (so the real-clock sweep alarm, armed an hour
    // after the first admission, cannot fire during the test), and a moment
    // after the following midnight.
    const d = new Date();
    const day1 = Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate() + 2, 23, 0, 0);
    const day2 = day1 + 3_600_001;
    for (let i = 0; i < 5; i++) expect((await budget.admitTurn(`198.18.0.${i}`, day1)).ok).toBe(true);
    const over = await budget.admitTurn("198.18.0.99", day1);
    expect(over).toMatchObject({ ok: false, status: 503, error: "daily-cap", retryAfter: 3600 });
    expect(await budget.usage(day1)).toEqual({ day: utcDay(day1), minted: 5, cap: 5 });
    expect((await budget.admitTurn("198.18.0.99", day2)).ok).toBe(true);
  });

  it("the daily cap reaches the client as a 503 with a STUN-only message", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    let last: Response | undefined;
    for (let i = 0; i < 8; i++) last = await call(freshIp());
    expect(last!.status).toBe(503);
    const body = (await last!.json()) as { error: string; message: string };
    expect(body.error).toBe("daily-cap");
    expect(body.message).toContain("STUN only");
  });

  it("keeps per-IP windows across an eviction of the budget object", async () => {
    const { evictDurableObject } = await import("cloudflare:test");
    const budget = env.BUDGET.getByName("evict-test");
    // Real time: the sweep alarm runs on the real clock, so an injected time
    // in the past would have the alarm fire at once and sweep the window.
    const t = Date.now();
    for (let i = 0; i < 3; i++) expect((await budget.admitTurn("198.18.1.1", t + i)).ok).toBe(true);
    await evictDurableObject(budget);
    expect((await budget.admitTurn("198.18.1.1", t + 10)).ok).toBe(false);
    // The window is an hour: one later it is open again.
    expect((await budget.admitTurn("198.18.1.1", t + 3_600_001)).ok).toBe(true);
  });
});

describe("sanitizeIceServers", () => {
  it("accepts a single-string urls field and rejects junk", () => {
    expect(
      sanitizeIceServers({ iceServers: [{ urls: "stun:a:3478" }, { urls: "turn:a:3478", username: "u", credential: "c" }] }),
    ).toEqual([{ urls: ["stun:a:3478"] }, { urls: ["turn:a:3478"], username: "u", credential: "c" }]);
    expect(sanitizeIceServers({ iceServers: [{ urls: ["http://x"] }] })).toBeUndefined();
    expect(sanitizeIceServers(null)).toBeUndefined();
    expect(sanitizeIceServers({ iceServers: "x" })).toBeUndefined();
  });

  it("refuses a turn:/turns: entry with an empty username or credential, field by field", () => {
    for (const url of ["turn:a:3478", "turns:a:5349?transport=tcp"]) {
      for (const [username, credential] of [
        ["", "c"],
        ["u", ""],
        ["", ""],
      ]) {
        const out = sanitizeIceServers({ iceServers: [{ urls: [url], username, credential }] });
        expect(out, `${url} u=${JSON.stringify(username)} c=${JSON.stringify(credential)}`).toBeUndefined();
      }
    }
    // A bad entry is dropped; a good one beside it survives.
    expect(
      sanitizeIceServers({
        iceServers: [
          { urls: ["turn:a:3478"], username: "", credential: "c" },
          { urls: ["turn:b:3478"], username: "u", credential: "c" },
        ],
      }),
    ).toEqual([{ urls: ["turn:b:3478"], username: "u", credential: "c" }]);
  });

  it("treats a list with no usable TURN entry as nothing usable", () => {
    expect(sanitizeIceServers({ iceServers: [{ urls: ["stun:a:3478"] }] })).toBeUndefined();
  });
});

// v3.4.1 (T-HOSTED-TURN-EXPIRY): Cloudflare kept honouring credentials past the
// TTL the Worker requested (a 3-hour credential 2 h 38 min after expiry, a
// 600 s one 6.6 min after), so the Worker revokes each one itself when its
// TTL ends, through Cloudflare's revoke endpoint, from the budget object's
// alarm.
describe("revocation", () => {
  const budget = () => env.BUDGET.getByName("global");
  const revokeUrl = (u: string) => `${TURN_API}/test-key-id/credentials/${u}/revoke`;
  const pending = () =>
    runInDurableObject(budget(), async (_obj, state) => [...(await state.storage.list({ prefix: "revoke:" })).entries()]);
  const seed = (dueMs: number, username: string, attempts = 0) =>
    runInDurableObject(budget(), async (_obj, state) => {
      await state.storage.put(`revoke:${String(dueMs).padStart(15, "0")}:${username}`, { attempts });
      // As scheduleRevoke does: the alarm must be armed for it to run. But
      // never in the past: workerd fires a past-due alarm by itself, which
      // races the test's own runDurableObjectAlarm (a red CI run on ce80d0fb:
      // the alarm had already run, so the explicit one returned false).
      // runDurableObjectAlarm runs an armed alarm at once whatever its time.
      const armAt = Math.max(dueMs, Date.now() + 60_000);
      const alarm = await state.storage.getAlarm();
      if (alarm === null || alarm > armAt) await state.storage.setAlarm(armAt);
    });

  it("minting schedules the credential's revocation at its expiry", async () => {
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    const resp = await call(freshIp());
    const body = (await resp.json()) as { expiresAt: number };
    const rows = await pending();
    expect(rows.map(([k]) => k)).toEqual([`revoke:${String(body.expiresAt * 1000).padStart(15, "0")}:u-short-lived`]);
    const alarm = await runInDurableObject(budget(), (_obj, state) => state.storage.getAlarm());
    expect(alarm).not.toBeNull();
    expect(alarm!).toBeLessThanOrEqual(body.expiresAt * 1000);
  });

  it("a failed mint schedules nothing", async () => {
    mockUpstream(() => new Response("nope", { status: 500 }));
    expect((await call(freshIp())).status).toBe(502);
    expect(await pending()).toEqual([]);
  });

  it("the alarm revokes every due credential with the key's token, and only due ones", async () => {
    const spy = mockUpstream(() => new Response(null, { status: 204 }));
    const now = Date.now();
    await seed(now - 1000, "due-a");
    await seed(now - 500, "due-b");
    await seed(now + 3_600_000, "later");
    expect(await runDurableObjectAlarm(budget())).toBe(true);
    const calls = spy.mock.calls.map(([u, i]) => [String(u), (i as RequestInit).method, ((i as RequestInit).headers as Record<string, string>).Authorization]);
    expect(calls).toEqual([
      [revokeUrl("due-a"), "POST", "Bearer test-api-token"],
      [revokeUrl("due-b"), "POST", "Bearer test-api-token"],
    ]);
    expect((await pending()).map(([k]) => k.split(":").pop())).toEqual(["later"]);
    const alarm = await runInDurableObject(budget(), (_obj, state) => state.storage.getAlarm());
    expect(alarm).toBe(now + 3_600_000);
  });

  it("a credential Cloudflare no longer knows (404) is done too", async () => {
    mockUpstream(() => new Response("not found", { status: 404 }));
    await seed(Date.now() - 1, "gone");
    await runDurableObjectAlarm(budget());
    expect(await pending()).toEqual([]);
  });

  it("a failed revocation backs off and is kept until 48 h past its expiry", async () => {
    mockUpstream(() => new Response("busy", { status: 503 }));
    const due = Date.now() - 1;
    await seed(due, "flaky");
    await runDurableObjectAlarm(budget());
    let rows = await pending();
    expect(rows.length).toBe(1);
    expect(rows[0][1]).toEqual({ attempts: 1, dueMs: due });
    // Re-keyed under the next attempt, 5 minutes on.
    const retryAt = Number(rows[0][0].split(":")[1]);
    expect(retryAt - Date.now()).toBeGreaterThan(4 * 60_000);
    expect(retryAt - Date.now()).toBeLessThanOrEqual(5 * 60_000);

    // Still failing, but not yet 48 h past expiry: kept.
    await runInDurableObject(budget(), async (_obj, state) => {
      await state.storage.deleteAll();
    });
    await seed(Date.now() - 1, "flaky");
    await runInDurableObject(budget(), async (_obj, state) => {
      const [k] = [...(await state.storage.list({ prefix: "revoke:" })).keys()];
      await state.storage.put(k, { attempts: 40, dueMs: Date.now() - REVOKE_GIVE_UP_MS + 60_000 });
    });
    await runDurableObjectAlarm(budget());
    rows = await pending();
    expect(rows.length).toBe(1);

    // Past 48 h: given up.
    await runInDurableObject(budget(), async (_obj, state) => {
      const [k] = [...(await state.storage.list({ prefix: "revoke:" })).keys()];
      await state.storage.delete(k);
    });
    await seed(Date.now() - 1, "ancient");
    await runInDurableObject(budget(), async (_obj, state) => {
      const [k] = [...(await state.storage.list({ prefix: "revoke:" })).keys()];
      await state.storage.put(k, { attempts: 3, dueMs: Date.now() - REVOKE_GIVE_UP_MS - 1 });
    });
    await runDurableObjectAlarm(budget());
    expect(await pending()).toEqual([]);
  });

  it("a refused token (401/403) is retried hourly without using up attempts", async () => {
    for (const status of [401, 403]) {
      await runInDurableObject(budget(), async (_obj, state) => {
        await state.storage.deleteAll();
      });
      vi.restoreAllMocks();
      mockUpstream(() => new Response("no", { status }));
      await seed(Date.now() - 1, "cfg");
      await runDurableObjectAlarm(budget());
      const rows = await pending();
      expect(rows.length, String(status)).toBe(1);
      expect((rows[0][1] as { attempts: number }).attempts, String(status)).toBe(0);
      const retryAt = Number(rows[0][0].split(":")[1]);
      expect(retryAt - Date.now(), String(status)).toBeGreaterThan(59 * 60_000);
    }
  });

  it("an admission arms the hourly sweep even when a revocation alarm is set hours out", async () => {
    // CodeRabbit on #618: admit() armed the sweep only when no alarm existed,
    // so a pending revocation 3 h out kept a salted IP hash past PRIVACY.md's
    // "at most two hours".
    await seed(Date.now() + 3 * 3_600_000, "later");
    mockUpstream(() => Response.json(UPSTREAM_OK, { status: 201 }));
    expect((await call(freshIp())).status).toBe(200);
    const alarm = await runInDurableObject(budget(), (_obj, state) => state.storage.getAlarm());
    expect(alarm).not.toBeNull();
    expect(alarm!).toBeLessThanOrEqual(Date.now() + 3_600_000);
  });

  it("a credential scheduled while the alarm awaits Cloudflare keeps its earlier alarm", async () => {
    const soon = Date.now() + 120_000;
    mockUpstream(async () => {
      // A mint lands while the alarm is mid-revocation.
      await budget().scheduleRevoke(["minted-meanwhile"], soon);
      return new Response(null, { status: 204 });
    });
    await seed(Date.now() - 1, "due");
    await runDurableObjectAlarm(budget());
    expect((await pending()).map(([k]) => k.split(":").pop())).toEqual(["minted-meanwhile"]);
    const alarm = await runInDurableObject(budget(), (_obj, state) => state.storage.getAlarm());
    expect(alarm).not.toBeNull();
    expect(alarm!).toBeLessThanOrEqual(soon);
  });
});
