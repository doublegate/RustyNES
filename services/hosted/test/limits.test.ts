// SPDX-License-Identifier: GPL-3.0-or-later
//
// The in-memory WindowLimiter's retention, which PRIVACY.md states ("within
// two minutes while the lobby is in use"): an expired entry must be gone by
// the first prune that comes a full window after the previous one, i.e. less
// than two windows after the entry was created.

import { describe, expect, it } from "vitest";
import { WindowLimiter, hostOf, ipKey } from "../src/limits";

const MIN = 60_000;

describe("WindowLimiter retention", () => {
  it("an entry created just after a prune is gone within two windows", () => {
    const l = new WindowLimiter(5, MIN);
    const t0 = 1_000_000_000;
    l.prune(t0); // the lobby's first activity prunes (lastPrune was 0)
    expect(l.hit("a", t0 + 1)).toBe(true); // just after that prune
    expect(l.size).toBe(1);
    // A prune a full window after the last one, while "a" is still 1 ms short
    // of expiry, keeps it.
    l.prune(t0 + MIN);
    expect(l.size).toBe(1);
    // The next one, a window later, deletes it: age 2 windows - 1 ms.
    l.prune(t0 + 2 * MIN);
    expect(l.size).toBe(0);
  });

  it("prunes no more than once per window, however busy", () => {
    const l = new WindowLimiter(1000, MIN);
    const t0 = 1_000_000_000;
    l.prune(t0);
    l.hit("a", t0);
    for (let t = t0 + MIN; t < t0 + 2 * MIN; t += 1000) {
      l.hit("b", t);
      l.prune(t);
    }
    // "a" expired at t0 + MIN and was pruned there; "b" is live.
    expect(l.size).toBe(1);
  });
});

describe("hostOf", () => {
  it("leaves an IPv4 address as it is, however it is written", () => {
    for (const ip of ["192.0.2.1", "::ffff:192.0.2.1", "::ffff:c000:201", "0:0:0:0:0:ffff:192.0.2.1"]) {
      expect(hostOf(ip)).toBe("192.0.2.1");
    }
  });

  it("takes an IPv6 address to its /64", () => {
    for (const ip of ["2001:db8:1:2::1", "2001:0DB8:0001:0002:ffff:ffff:ffff:ffff", "2001:db8:1:2:0:0:0:0"]) {
      expect(hostOf(ip)).toBe("2001:db8:1:2::/64");
    }
    expect(hostOf("2001:db8:1:3::1")).toBe("2001:db8:1:3::/64");
    expect(hostOf("::1")).toBe("0:0:0:0::/64");
  });

  it("keeps anything else whole rather than guess", () => {
    for (const ip of ["unknown", "", "1::2::3", "2001:db8", "g::1", "::ffff:300.0.2.1", "1:2:3:4:5:6:7:8:9"]) {
      expect(hostOf(ip)).toBe(ip);
    }
  });

  it("keeps the key an IPv4 caller has always had, so a deploy resets nobody's window", async () => {
    const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode("salt|192.0.2.1"));
    const hex = [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
    expect(await ipKey("192.0.2.1", "salt")).toBe(hex.slice(0, 32));
  });

  it("gives two addresses in one /64 one key, and two /64s two", async () => {
    const key = await ipKey("2001:db8:1:2::1", "salt");
    expect(await ipKey("2001:db8:1:2:aaaa:bbbb:cccc:dddd", "salt")).toBe(key);
    expect(await ipKey("2001:db8:1:3::1", "salt")).not.toBe(key);
  });
});
