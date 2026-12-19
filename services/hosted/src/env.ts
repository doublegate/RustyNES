// SPDX-License-Identifier: GPL-3.0-or-later
//
// The Worker's bindings, mirroring wrangler.jsonc. Every var is a string (that
// is how Workers delivers them); `limits.ts`'s `intVar` parses and clamps the
// numeric ones so a typo in the dashboard degrades to the default rather than
// to "no limit".

import type { Budget } from "./budget";
import type { Lobby } from "./lobby";
import type { Spectate } from "./spectate";

export interface Env {
  LOBBY: DurableObjectNamespace<Lobby>;
  BUDGET: DurableObjectNamespace<Budget>;
  SPECTATE: DurableObjectNamespace<Spectate>;

  ALLOWED_ORIGINS?: string;
  ALLOW_LOCALHOST?: string;
  V6_NET_DAILY_PERCENT?: string;

  TURN_ENABLED?: string;
  TURN_TTL_SECONDS?: string;
  TURN_DAILY_CAP?: string;
  TURN_PER_IP_PER_HOUR?: string;
  /** Secret: the Realtime TURN key id. */
  TURN_KEY_ID?: string;
  /** Secret: the Realtime TURN key's API token. */
  TURN_KEY_API_TOKEN?: string;

  LOBBY_MAX_CONNECTIONS?: string;
  LOBBY_MAX_CONNECTIONS_PER_IP?: string;
  LOBBY_MAX_CONNECTIONS_PER_V6_NET?: string;
  LOBBY_CONNECTS_PER_IP_PER_MINUTE?: string;
  LOBBY_ROOMS_PER_IP_PER_MINUTE?: string;

  SPECTATE_ENABLED?: string;
  SPECTATE_MAX_VIEWERS?: string;
  SPECTATE_MAX_VIEWERS_PER_IP?: string;
  SPECTATE_MAX_VIEWERS_PER_V6_NET?: string;
  SPECTATE_CONNECTS_PER_IP_PER_MINUTE?: string;
  SPECTATE_MATCHES_PER_IP_PER_HOUR?: string;
  SPECTATE_DAILY_MATCHES?: string;
  SPECTATE_MAX_FRAMES?: string;
  SPECTATE_IDLE_SECONDS?: string;

  CHALLENGE_ENABLED?: string;
  CHALLENGE_RESULTS_PER_IP_PER_HOUR?: string;
  CHALLENGE_RESULTS_PER_NET_PER_DAY?: string;
  CHALLENGE_KIB_PER_NET_PER_DAY?: string;
  CHALLENGE_DAILY_RESULTS?: string;
  CHALLENGE_RACES_PER_IP_PER_HOUR?: string;
  CHALLENGE_RACES_PER_NET_PER_DAY?: string;
  CHALLENGE_DAILY_RACES?: string;
  CHALLENGE_READS_PER_IP_PER_MINUTE?: string;
  CHALLENGE_READS_PER_V6_NET_PER_MINUTE?: string;
  CHALLENGE_MAX_STORED_MIB?: string;
  CHALLENGE_HIDDEN?: string;

  RA_ENABLED?: string;
  RA_UPSTREAM?: string;
  RA_USER_AGENT?: string;
  RA_PER_IP_PER_HOUR?: string;
  RA_LOGINS_PER_IP_PER_HOUR?: string;
  RA_DAILY_CAP?: string;
}

/** Internal header carrying the client IP from the Worker to a Durable Object. */
export const CLIENT_IP_HEADER = "x-rustynes-client-ip";
