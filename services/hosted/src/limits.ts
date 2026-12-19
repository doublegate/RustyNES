// SPDX-License-Identifier: GPL-3.0-or-later
//
// Small, allocation-light limiters shared by the two Durable Objects, plus the
// helpers that turn a client IP into a pseudonymous key and read numeric vars.
//
// Every limiter here lives in ONE Durable Object instance (the lobby, or the
// budget), so its counts are global for the deployment rather than per edge
// isolate: a plain Worker's memory is per isolate and per location, which
// would let a caller multiply any limit by the number of places it can reach.

/**
 * A fixed-window counter per key: at most `limit` events per `windowMs`.
 *
 * Fixed windows allow a burst of up to 2x `limit` across a window boundary;
 * that is accepted here because every limit is a spend or abuse bound with
 * headroom, not a precise quota.
 *
 * Expired keys are pruned lazily, at most once per window, by `hit` and by
 * `prune` (which the lobby also calls on every message, so any activity
 * prunes). An entry therefore outlives its window by less than one more
 * window while its owner is active: PRIVACY.md's "within two minutes" for the
 * lobby's one-minute windows, pinned by test/limits.test.ts. With no activity
 * at all nothing prunes, and the entries go when the runtime unloads the idle
 * object from memory (they are never written to storage).
 */
export class WindowLimiter {
  private windows = new Map<string, { start: number; count: number }>();
  private lastPrune = 0;

  constructor(
    private readonly limit: number,
    private readonly windowMs: number,
  ) {}

  /**
   * Count one event for `key`; `false` (and no count) when over the limit.
   *
   * A counted hit is never refunded. The lobby's `connects` limit counts
   * attempts, including one then refused as "lobby full", because it bounds
   * how often one address may try; `roomCreates` is hit only when the room
   * does not exist yet, where `Relay.handle` cannot refuse the join. (An
   * unused `refund` was removed for that reason: Antigravity on #613.)
   */
  hit(key: string, now: number): boolean {
    this.prune(now);
    const w = this.windows.get(key);
    if (!w || now - w.start >= this.windowMs) {
      if (this.limit < 1) return false;
      this.windows.set(key, { start: now, count: 1 });
      return true;
    }
    if (w.count >= this.limit) return false;
    w.count += 1;
    return true;
  }

  /** Drop expired keys, at most once per window (cheap to call often). */
  prune(now: number): void {
    if (now - this.lastPrune < this.windowMs) return;
    this.lastPrune = now;
    for (const [k, w] of this.windows) if (now - w.start >= this.windowMs) this.windows.delete(k);
  }

  /** Keys held (for the retention tests). */
  get size(): number {
    return this.windows.size;
  }
}

/**
 * A token bucket: `burst` tokens, refilled at `perSecond`. Used per signalling
 * socket, where a steady trickle (ICE candidates) is normal and a flood is not.
 */
export class TokenBucket {
  private tokens: number;
  private last: number;

  constructor(
    private readonly burst: number,
    private readonly perSecond: number,
    now: number,
  ) {
    this.tokens = burst;
    this.last = now;
  }

  take(now: number): boolean {
    this.tokens = Math.min(this.burst, this.tokens + ((now - this.last) / 1000) * this.perSecond);
    this.last = now;
    if (this.tokens < 1) return false;
    this.tokens -= 1;
    return true;
  }
}

/** Parse an integer var, falling back to `def` and clamping into `[min, max]`. */
export function intVar(raw: string | undefined, def: number, min: number, max: number): number {
  const n = raw === undefined || raw.trim() === "" ? def : Number.parseInt(raw, 10);
  if (!Number.isFinite(n)) return def;
  return Math.min(max, Math.max(min, n));
}

/**
 * A limit on one IPv6 /48. Only a plain "0" switches it off: a missing or
 * malformed value gives `def`, so a typo never removes a limit (`intVar` would
 * read "-1", "0.5" or "0x10" as 0).
 */
export function netLimit(raw: string | undefined, def: number, max: number): number {
  const text = (raw ?? "").trim();
  return /^(0|[1-9]\d{0,8})$/.test(text) ? Math.min(max, Number(text)) : def;
}

/** Whom an address counts as, for the limits. */
export interface Network {
  /** The caller: an IPv4 address, or an IPv6 /64. */
  host: string;
  /** The wider network it can move about in: the same IPv4 address, or the /48. */
  net: string;
  v6: boolean;
}

/** The eight groups of an IPv6 address, or undefined if it is not one. */
function ipv6Groups(text: string): number[] | undefined {
  let s = text;
  // A dotted tail (::ffff:192.0.2.1) is the last two groups.
  const dotted = /^(.*:)(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(s);
  if (dotted) {
    const [a, b, c, d] = dotted.slice(2).map(Number);
    if (Math.max(a, b, c, d) > 255) return undefined;
    s = `${dotted[1]}${(a * 256 + b).toString(16)}:${(c * 256 + d).toString(16)}`;
  }
  const halves = s.split("::");
  if (halves.length > 2) return undefined;
  const parse = (h: string) => (h === "" ? [] : h.split(":"));
  const head = parse(halves[0]);
  const tail = halves.length === 2 ? parse(halves[1]) : [];
  const missing = 8 - head.length - tail.length;
  if (halves.length === 2 ? missing < 1 : missing !== 0) return undefined;
  const all = [...head, ...Array<string>(missing).fill("0"), ...tail];
  if (!all.every((g) => /^[0-9A-Fa-f]{1,4}$/.test(g))) return undefined;
  return all.map((g) => Number.parseInt(g, 16));
}

/**
 * Whom `ip` counts as. An IPv6 customer is given at least a /64, 2^64
 * addresses, so a limit on the full address is no limit: until #779 (after
 * v3.7.6) every limiter here keyed on it. An IPv4-mapped address is the IPv4 one. Anything
 * that is not an address is kept whole.
 */
export function networkOf(ip: string): Network {
  const g = ip.includes(":") ? ipv6Groups(ip) : undefined;
  if (!g) return { host: ip, net: ip, v6: false };
  if (g.slice(0, 5).every((x) => x === 0) && g[5] === 0xffff) {
    const v4 = [g[6] >> 8, g[6] & 255, g[7] >> 8, g[7] & 255].join(".");
    return { host: v4, net: v4, v6: false };
  }
  const prefix = (n: number) => g.slice(0, n).map((x) => x.toString(16)).join(":");
  return { host: `${prefix(4)}::/64`, net: `${prefix(3)}::/48`, v6: true };
}

/** The caller `ip` counts as ({@link Network.host}). */
export function hostOf(ip: string): string {
  return networkOf(ip).host;
}

/**
 * A salted SHA-256 of the client's address (an IPv6 one cut to its /64), hex, truncated to 128 bits.
 *
 * The services never need the IP itself, only "is this the same caller", so
 * the Durable Objects keep this key and not the address. The salt is random
 * per Durable Object and kept in its storage; without it, an IPv4 hash could be
 * reversed by trying all 2^32 addresses. Not anonymisation in the legal sense
 * (the key still singles one caller out while the salt exists), which is why
 * PRIVACY.md calls it pseudonymous and states how long it lives.
 */
export function ipKey(ip: string, salt: string): Promise<string> {
  return saltedKey(hostOf(ip), salt);
}

/** The same for the wider network ({@link Network.net}). */
export function netKey(ip: string, salt: string): Promise<string> {
  return saltedKey(`net ${networkOf(ip).net}`, salt);
}

async function saltedKey(text: string, salt: string): Promise<string> {
  const data = new TextEncoder().encode(`${salt}|${text}`);
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", data));
  let hex = "";
  for (let i = 0; i < 16; i++) hex += digest[i].toString(16).padStart(2, "0");
  return hex;
}

/**
 * A request's body, or undefined as soon as it passes `max` bytes. Read by
 * hand: `arrayBuffer()` would hold all of a chunked body, which declares no
 * length, before its size could be checked.
 */
export async function readBounded(request: Request, max: number): Promise<Uint8Array | undefined> {
  if (!request.body) return new Uint8Array(0);
  const chunks: Uint8Array[] = [];
  let total = 0;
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

/** Load (or create once) a Durable Object's random salt. */
export async function loadSalt(storage: DurableObjectStorage): Promise<string> {
  const existing = await storage.get<string>("ip-salt");
  if (existing) return existing;
  const salt = freshSalt();
  await storage.put("ip-salt", salt);
  return salt;
}

/** 32 random bytes as hex: a new address salt, not yet stored. */
export function freshSalt(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");
}
