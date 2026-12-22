// SPDX-License-Identifier: GPL-3.0-or-later
//
// RustyNES hosted services: the request router (since v3.4.0; /spectate
// joined in v3.7.0 and /challenge in v3.8.0, the package version).
//
//   GET  /signal (or /)        WebSocket upgrade -> the netplay lobby (lobby.ts)
//   POST /turn-credentials     short-lived TURN ICE servers (turn.ts; GET is
//                              refused, see its "Why POST only")
//   POST /ra/dorequest.php     the browser RetroAchievements proxy (ra.ts)
//   GET  /spectate/<match>     WebSocket upgrade -> that match's edge relay
//                              (spectate.ts; ?role=publish&key=... or
//                              ?role=view), confirmed inputs only
//   *    /challenge/...        same-seed races and the daily challenge
//                              (challenge.ts)
//   GET  /healthz              liveness, for the runbook's checks
//
// Every route applies the same Origin rule first (cors.ts): a browser page
// that is not the RustyNES site (or localhost, in development) is refused.
// The client IP Cloudflare reports (`CF-Connecting-IP`) is passed to the
// Durable Objects for their per-IP limits, which hash it immediately; the
// Worker itself neither logs nor stores it.

import { handleChallenge } from "./challenge";
import { allowedOrigin, corsHeaders, json } from "./cors";
import { CLIENT_IP_HEADER, type Env } from "./env";
import { handleRa } from "./ra";
import { MATCH_ID } from "./spectate";
import { handleTurn } from "./turn";

export { Budget } from "./budget";
export { Lobby } from "./lobby";
export { Spectate } from "./spectate";

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    const path = url.pathname;
    const origin = request.headers.get("Origin");
    const cors = origin === null ? undefined : allowedOrigin(origin, env);
    if (origin !== null && cors === undefined) {
      return json(403, { error: "origin", message: "This origin may not use the RustyNES services." });
    }
    const ip = request.headers.get("CF-Connecting-IP") ?? "unknown";

    if (path === "/signal" || path === "/") {
      if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
        return new Response("RustyNES netplay lobby: connect with a WebSocket.\n", {
          status: path === "/" ? 200 : 426,
          headers: { "Content-Type": "text/plain" },
        });
      }
      // Re-issue the request with the IP header set by US (a client-sent
      // copy is overwritten, so it cannot pick its own rate-limit key).
      const headers = new Headers(request.headers);
      headers.set(CLIENT_IP_HEADER, ip);
      return env.LOBBY.getByName("lobby").fetch(new Request(request.url, { headers }));
    }

    if (path.startsWith("/spectate/")) {
      const match = path.slice("/spectate/".length);
      if (!MATCH_ID.test(match)) return json(400, { error: "match", message: "A match id is 1-32 of A-Z a-z 0-9 _ -." });
      // The kill switch, checked here too so a switched-off relay costs no
      // Durable Object request.
      if (env.SPECTATE_ENABLED !== "true") {
        return json(503, { error: "disabled", message: "Spectating is switched off." });
      }
      if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
        return new Response("RustyNES spectate relay: connect with a WebSocket.\n", {
          status: 426,
          headers: { "Content-Type": "text/plain" },
        });
      }
      const headers = new Headers(request.headers);
      headers.set(CLIENT_IP_HEADER, ip);
      return env.SPECTATE.getByName(`match:${match}`).fetch(new Request(request.url, { headers }));
    }

    if (path === "/turn-credentials") {
      if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: corsHeaders(cors, "POST, OPTIONS") });
      return handleTurn(request, env, ip, cors);
    }

    if (path === "/ra/dorequest.php") {
      if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: corsHeaders(cors, "POST, OPTIONS") });
      return handleRa(request, env, ip, cors);
    }

    if (path.startsWith("/challenge/")) return handleChallenge(request, env, ip, cors, url);

    if (path === "/healthz") return new Response("ok\n", { headers: { "Content-Type": "text/plain" } });
    return json(404, { error: "not-found" });
  },
} satisfies ExportedHandler<Env>;
