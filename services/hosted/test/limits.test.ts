// SPDX-License-Identifier: GPL-3.0-or-later
//
// The in-memory WindowLimiter's retention, which PRIVACY.md states ("within
// two minutes while the lobby is in use"): an expired entry must be gone by
// the first prune that comes a full window after the previous one, i.e. less
// than two windows after the entry was created.

import { describe, expect, it } from "vitest";
import { WindowLimiter, hostOf, ipKey, netLimit, networkOf } from "../src/limits";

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

describe("networkOf", () => {
  it("leaves an IPv4 address as it is, however it is written", () => {
    expect(networkOf("198.51.100.7")).toEqual({ host: "198.51.100.7", net: "198.51.100.7", v6: false });
    for (const mapped of ["::ffff:198.51.100.7", "::FFFF:198.51.100.7", "::ffff:c633:6407", "0:0:0:0:0:ffff:c633:6407"]) {
      expect(networkOf(mapped), mapped).toEqual(networkOf("198.51.100.7"));
    }
  });

  it("takes an IPv6 address to its /64, and its wider network to the /48", () => {
    const a = networkOf("2001:db8:1:2::1");
    expect(a).toEqual({ host: "2001:db8:1:2::/64", net: "2001:db8:1::/48", v6: true });
    for (const same of ["2001:db8:1:2:ffff:ffff:ffff:ffff", "2001:0DB8:0001:0002:0:0:0:9", "2001:db8:1:2:a:b:192.0.2.1"]) {
      expect(networkOf(same), same).toEqual(a);
    }
    expect(networkOf("2001:db8:1:3::1").host).not.toBe(a.host);
    expect(networkOf("2001:db8:1:3::1").net).toBe(a.net);
    expect(networkOf("2001:db8:2:2::1").net).not.toBe(a.net);
    expect(networkOf("::1").host).toBe("0:0:0:0::/64");
  });

  it("keeps anything else whole rather than guess", () => {
    for (const odd of ["unknown", "", "1:2:3", "1::2::3", "12345::", "g::1", "::ffff:999.1.1.1", "::ffff:1.1.1.999", "1:2:3:4:5:6:7:8:9"]) {
      expect(networkOf(odd), odd).toEqual({ host: odd, net: odd, v6: false });
    }
  });

  it("keeps the key an IPv4 caller has always had, so a deploy resets nobody's window", async () => {
    const old = await crypto.subtle.digest("SHA-256", new TextEncoder().encode("salt|198.51.100.7"));
    const hex = [...new Uint8Array(old).slice(0, 16)].map((b) => b.toString(16).padStart(2, "0")).join("");
    expect(await ipKey("198.51.100.7", "salt")).toBe(hex);
  });

  it("gives two addresses in one /64 one key, in every limiter that uses ipKey", async () => {
    expect(await ipKey("2001:db8:1:2::1", "s")).toBe(await ipKey("2001:db8:1:2:9:9:9:9", "s"));
    expect(await ipKey("2001:db8:1:2::1", "s")).not.toBe(await ipKey("2001:db8:1:3::1", "s"));
    expect(await ipKey("2001:db8:1:2::1", "s")).not.toBe(await ipKey("2001:db8:1:2::1", "t"));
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

describe("netLimit", () => {
  it("is off only for a plain 0, and safe for anything that is not a number", () => {
    expect(netLimit("0", 128, 1000)).toBe(0);
    expect(netLimit(" 0 ", 128, 1000)).toBe(0);
    expect(netLimit("16", 128, 1000)).toBe(16);
    expect(netLimit("5000", 128, 1000)).toBe(1000);
    for (const bad of [undefined, "", " ", "off", "false", "-1", "-0", "0x10", "0.5", "00", "1e3", "12abc", "NaN", "99999999999"]) {
      expect(netLimit(bad, 128, 1000), String(bad)).toBe(128);
    }
  });
});
