// SPDX-License-Identifier: GPL-3.0-or-later
//
// The tests run inside workerd (the Workers runtime) through the Cloudflare
// Vitest plugin, against the real wrangler.jsonc bindings: the Durable
// Objects, hibernatable WebSockets and storage are the runtime's own, not
// mocks. Only outbound `fetch` (to Cloudflare's TURN API and to
// retroachievements.org) is replaced, per test, so nothing leaves the machine.

import { cloudflareTest } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [
    cloudflareTest({
      wrangler: { configPath: "./wrangler.jsonc" },
      miniflare: {
        bindings: {
          // Test-only secrets: placeholders, never real values.
          TURN_KEY_ID: "test-key-id",
          TURN_KEY_API_TOKEN: "test-api-token",
          // Small spend-guard limits so the tests can reach them; the deployed
          // values are the ones in wrangler.jsonc.
          TURN_DAILY_CAP: "5",
          TURN_PER_IP_PER_HOUR: "3",
          RA_PER_IP_PER_HOUR: "10",
          RA_LOGINS_PER_IP_PER_HOUR: "3",
          RA_DAILY_CAP: "15",
          // The deployed proxy is off until RetroAchievements answers the
          // integration request (wrangler.jsonc, v3.4.1); the proxy itself is
          // still under test, so the tests switch it on. ra.test.ts's
          // kill-switch case sets "false" itself.
          RA_ENABLED: "true",
          // TURN is deployed off too (wrangler.jsonc, v3.4.1); its code stays
          // under test, so the tests switch it on. The kill-switch test sets
          // "false" itself.
          TURN_ENABLED: "true",
          // v3.7.0: small spectate limits so the tests reach them.
          SPECTATE_MAX_VIEWERS_PER_IP: "3",
          SPECTATE_MATCHES_PER_IP_PER_HOUR: "3",
          // v3.8.0: small limits for one IPv6 /48 and for challenges likewise.
          // The challenge service ships switched off; the tests switch it on.
          CHALLENGE_ENABLED: "true",
          V6_NET_DAILY_PERCENT: "25",
          LOBBY_MAX_CONNECTIONS_PER_V6_NET: "16",
          SPECTATE_MAX_VIEWERS_PER_V6_NET: "5",
          CHALLENGE_RESULTS_PER_IP_PER_HOUR: "3",
          CHALLENGE_RACES_PER_IP_PER_HOUR: "2",
          CHALLENGE_READS_PER_IP_PER_MINUTE: "12",
          CHALLENGE_MAX_STORED_MIB: "1",
        },
      },
    }),
  ],
  test: {
    // Above test/helpers.ts CLOSE_BOUND_MS (15 s), with room for setup, so a
    // close that arrives late fails with waitForClose's own message instead of
    // vitest's generic 5 s test timeout (review on #728).
    testTimeout: 30_000,
  },
});
